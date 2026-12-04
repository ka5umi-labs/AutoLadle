//! Bounded sampling and scan timing. No sleeps, global locks or timer threads.
use std::time::{Duration, Instant};

use rand::{Rng, SeedableRng, rngs::SmallRng};

use crate::{config::AntiDetect, vision::roi::Rect};

fn between(rng: &mut impl Rng, a: u64, b: u64) -> u64 {
    rng.random_range(a.min(b)..=a.max(b))
}

/// Sample two independent triangular variates inside a half-open client rect.
/// Empty rectangles have no click target. On tiny rectangles retain the center.
pub fn sample_point(rng: &mut impl Rng, rect: Rect, margin: f32) -> Option<(u32, u32)> {
    let margin = if margin.is_finite() {
        margin.clamp(0.0, 0.5)
    } else {
        0.5
    };
    let mut axis = |origin: u32, size: u32| {
        let last = origin.saturating_add(size.checked_sub(1)?);
        let span = last - origin;
        let inset = (((f64::from(span) + 1.0) * f64::from(margin)).ceil() as u32).min(span / 2);
        let range = (origin + inset)..=(last - inset);
        let a = rng.random_range(range.clone());
        let b = rng.random_range(range);
        Some(a.midpoint(b))
    };
    Some((axis(rect.x, rect.width)?, axis(rect.y, rect.height)?))
}

/// Worker-owned schedule. The caller uses `recv_timeout`, not uninterruptible sleep.
#[derive(Debug)]
pub struct ScanSchedule {
    since_break: Instant,
    rng: SmallRng,
    micro_break: bool,
}

impl ScanSchedule {
    pub fn new(now: Instant) -> Self {
        Self {
            since_break: now,
            micro_break: false,
            rng: SmallRng::from_rng(&mut rand::rng()),
        }
    }

    pub fn reset(&mut self, now: Instant) {
        self.since_break = now;
    }

    pub fn next_delay(&mut self, config: &AntiDetect, now: Instant) -> Duration {
        let base = Duration::from_millis(
            between(
                &mut self.rng,
                config.scan_interval_min_ms,
                config.scan_interval_max_ms,
            )
            .max(1),
        );
        self.micro_break = false;
        if !config.micro_break_enabled {
            self.reset(now);
        } else if now.saturating_duration_since(self.since_break)
            >= Duration::from_secs(config.micro_break_interval_secs)
        {
            self.reset(now);
            self.micro_break = true;
            return base.saturating_add(Duration::from_millis(between(
                &mut self.rng,
                config.micro_break_min_ms,
                config.micro_break_max_ms,
            )));
        }
        base
    }
    pub fn align_wake(
        &mut self,
        base: Duration,
        wake_at: Option<Instant>,
        now: Instant,
    ) -> Duration {
        let Some(at) = wake_at else {
            return base;
        };
        if self.micro_break {
            return base;
        }
        let remaining = at.saturating_duration_since(now);
        let jitter = Duration::from_millis(between(&mut self.rng, 40, 120));
        if remaining > base && remaining <= base.saturating_add(Duration::from_millis(1200)) {
            remaining
                .max(Duration::from_millis(80))
                .saturating_add(jitter)
        } else if remaining < base {
            remaining
                .max(Duration::from_millis(80))
                .saturating_add(jitter)
                .min(base)
        } else {
            base
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn samples_stay_inside_margin_and_vary_on_both_axes() {
        let mut rng = SmallRng::seed_from_u64(17);
        let mut xs = std::collections::BTreeSet::new();
        let mut ys = std::collections::BTreeSet::new();
        for _ in 0..4096 {
            let point = sample_point(
                &mut rng,
                Rect {
                    x: 10,
                    y: 20,
                    width: 80,
                    height: 40,
                },
                0.25,
            );
            assert!(point.is_some_and(|(x, y)| {
                xs.insert(x);
                ys.insert(y);
                (30..70).contains(&x) && (30..50).contains(&y)
            }));
        }
        assert!(xs.len() > 15 && ys.len() > 10);
    }

    #[test]
    fn empty_and_overflowing_boxes_are_safe() {
        let mut rng = SmallRng::seed_from_u64(4);
        let rect = Rect {
            x: u32::MAX,
            y: 7,
            width: 8,
            height: 1,
        };
        assert_eq!(
            sample_point(&mut rng, Rect { height: 0, ..rect }, 0.0),
            None
        );
        assert_eq!(sample_point(&mut rng, rect, f32::NAN), Some((u32::MAX, 7)));
    }

    #[test]
    fn deadlines_avoid_both_an_early_rescan_and_oversleep() {
        let start = Instant::now();
        let mut s = ScanSchedule::new(start);
        let ms = Duration::from_millis;
        for (remaining, lo, hi) in [
            (1600, 1640, 1720),
            (300, 340, 420),
            (0, 120, 200),
            (2300, 1000, 1000),
        ] {
            let delay = s.align_wake(ms(1000), Some(start + ms(remaining)), start);
            assert!((ms(lo)..=ms(hi)).contains(&delay));
        }
    }
    #[test]
    fn breaks_are_periodic_and_reset_on_resume() {
        let mut config = AppConfig::default().anti_detect;
        config.scan_interval_min_ms = 40;
        config.scan_interval_max_ms = 40;
        config.micro_break_enabled = true;
        config.micro_break_interval_secs = 5;
        config.micro_break_min_ms = 300;
        config.micro_break_max_ms = 300;
        let start = Instant::now();
        let due = start + Duration::from_secs(5);
        let mut schedule = ScanSchedule::new(start);
        assert_eq!(
            schedule.next_delay(&config, start),
            Duration::from_millis(40)
        );
        assert_eq!(
            schedule.next_delay(&config, due),
            Duration::from_millis(340)
        );
        assert_eq!(
            schedule.align_wake(Duration::from_millis(340), Some(due), due),
            Duration::from_millis(340)
        );
        assert_eq!(schedule.next_delay(&config, due), Duration::from_millis(40));
        schedule.reset(due + Duration::from_secs(10));
        assert_eq!(
            schedule.next_delay(&config, due + Duration::from_secs(11)),
            Duration::from_millis(40)
        );
    }
}
