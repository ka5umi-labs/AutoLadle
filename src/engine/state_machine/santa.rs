//! A round owns the modal even when automatic selection is disabled. Never
//! infer the prize from a final screenshot, or retry after an attempted pick.
use super::{Action, ActionKind, AutomationEngine, View, VisionDetector};
use crate::vision::santa::{Board, Layout, Motion, Observation};
use std::time::{Duration, Instant};

pub(in crate::engine) const ENTRY: &str = "santa_entry";
pub(super) const ENTITY: &str = "santa_entity";
pub(in crate::engine) const REWARD: &str = "santa_reward_marker";
pub(in crate::engine) const DOUBLE: &str = "santa_reward_x2";
const PICK: &str = "santa_hat";
const THREE_SWAPS: usize = 7; // three exchanges, a pause, then four in the recorded variant

#[derive(Debug, Default)]
pub(super) struct Round {
    layout: Option<Layout>,
    estimated: bool,
    motion: Option<(Motion, u8)>, // first sample and most recent phase
    observation: Option<Observation>,
    started: Option<Instant>,
    last: Option<Instant>,
    reveal: Option<usize>,
    prize: Option<usize>,
    settled: bool,
    moving: Option<(usize, usize)>,
    swaps: usize,
    glowing: bool,
    done: bool,
}

impl Round {
    #[cfg(windows)]
    pub(super) fn delay(&self) -> Option<Duration> {
        let started = self.started?;
        if self.done {
            None
        } else if self.prize.is_none() || started.elapsed() > Duration::from_secs(14) {
            Some(Duration::from_millis(65))
        } else {
            Some(Duration::from_millis(16))
        }
    }

    fn observe(&mut self, board: &Board<'_>) -> Observation {
        if let Some(layout) = self.layout {
            let obs = board.read(layout);
            if layout == Layout::Four
                && self.settled
                && obs == Observation::Unclear
                && let Some(motion) = board.four_motion()
            {
                return Observation::Shuffle(motion);
            }
            return obs;
        }
        for layout in [Layout::Three, Layout::Four] {
            let obs = board.read(layout);
            if matches!(obs, Observation::Reveal(_) | Observation::Selectable) {
                self.layout = Some(layout);
                return obs;
            }
        }
        Observation::Unclear
    }

    fn finish_motion(&mut self) {
        let Some((Motion { path, phase }, last)) = self.motion.take() else {
            return;
        };
        // For a swap the inverse is identical. For a cycle, decreasing phase
        // means the hats travelled in the opposite direction. With only one
        // sample, use the nearer starting corners as a best-effort estimate.
        if let Some(i) = self.prize {
            let reverse = if path[path[i]] == i {
                false
            } else if phase.abs_diff(last) >= 2 {
                last < phase
            } else {
                self.estimated = true;
                phase > 8
            };
            self.prize = if reverse {
                path.iter().position(|&to| to == i)
            } else {
                Some(path[i])
            };
        }
        self.swaps += 1;
    }

    fn advance(&mut self, obs: Observation, now: Instant) -> Option<usize> {
        self.observation = Some(obs);
        let start = *self.started.get_or_insert(now);
        let last = self.last.replace(now);
        if self.prize.is_some()
            && last.is_some_and(|t| now.duration_since(t) > Duration::from_millis(150))
        {
            self.estimated = true;
        }
        let glowing = std::mem::replace(&mut self.glowing, obs == Observation::Selectable);
        match obs {
            Observation::Reveal(i) if !self.settled => {
                if self.reveal.replace(i) == Some(i) {
                    self.prize = Some(i);
                }
            }
            Observation::Seated => {
                if !self.settled && self.prize.is_none() && self.reveal.is_some() {
                    self.prize = self.reveal;
                    self.estimated = true;
                }
                self.settled = self.prize.is_some();
                self.moving = None;
                self.finish_motion();
            }
            Observation::Swap(a, b) if self.settled => {
                // The landing frame between a rotation and a pair may be
                // missing. Apply the older permutation before the new swap.
                if self.motion.is_some() {
                    self.estimated = true;
                    self.finish_motion();
                }
                if self.moving != Some((a, b)) {
                    self.estimated |= self.moving.is_some();
                    self.moving = Some((a, b));
                    self.swaps += 1;
                    self.prize = match self.prize {
                        Some(i) if i == a => Some(b),
                        Some(i) if i == b => Some(a),
                        other => other,
                    };
                }
            }
            Observation::Shuffle(motion) if self.settled => {
                self.estimated |= self.moving.take().is_some();
                if let Some((first, last)) = &mut self.motion
                    && first.path == motion.path
                {
                    *last = motion.phase;
                } else {
                    self.estimated |= self.motion.is_some();
                    self.finish_motion();
                    self.motion = Some((motion, motion.phase));
                }
            }
            Observation::Selectable if glowing => {
                self.finish_motion();
                let layout = self.layout?;
                self.estimated |= self.prize.is_none()
                    || self.moving.is_some()
                    || now.duration_since(start) > Duration::from_secs(14)
                    || match layout {
                        Layout::Three => self.swaps != THREE_SWAPS,
                        // The sparse recording shows at least five distinct moves,
                        // not a known fixed count like the three-hat game.
                        Layout::Four => self.swaps < 5,
                    };
                // Late attachment: never wait for manual input, but only pick
                // inside a recognised, twice-confirmed selectable board.
                return Some(
                    self.prize
                        .unwrap_or_else(|| rand::random_range(0..layout.slots().len())),
                );
            }
            _ => {}
        }
        None
    }
}

#[cfg(windows)]
pub(in crate::engine) fn target_current(
    frame: &super::FrameBuffer,
    cache: &crate::vision::template::TemplateCache,
    cfg: &super::AppConfig,
    action: Action,
) -> bool {
    if !super::enabled(cfg, ENTRY) {
        return false;
    }
    let visible = |id: &str| cache.detect(id, frame).is_some();
    let current = || {
        cache
            .detect(action.id, frame)
            .and_then(|r| cache.action_rect(action.id, r))
            .is_some_and(|r| r.contains(action.x, action.y))
    };
    match action.id {
        PICK => Board::find(frame).is_some_and(|board| {
            [Layout::Three, Layout::Four].into_iter().any(|layout| {
                board.read(layout) == Observation::Selectable
                    && (0..layout.slots().len())
                        .any(|i| board.target(layout, i).contains(action.x, action.y))
            })
        }),
        ENTRY => current() && !visible(REWARD) && Board::find(frame).is_none(),
        ENTITY => visible(ENTRY) && current() && !visible(REWARD) && Board::find(frame).is_none(),
        DOUBLE => cfg.privileges.ad_free_pass && visible(REWARD) && current(),
        REWARD => {
            !cfg.privileges.ad_free_pass
                && action.kind == ActionKind::ClickBackdrop
                && visible(REWARD)
                && super::shaded_backdrop(frame, action.bounds, action.x, action.y)
        }
        _ => false,
    }
}

impl AutomationEngine {
    #[cfg(windows)]
    pub(in crate::engine) fn santa_trace(&self) -> Option<String> {
        let r = &self.santa;
        Some(format!(
            "santa layout={:?} observation={:?} prize={:?} swaps={} estimated={}",
            r.layout, r.observation?, r.prize, r.swaps, r.estimated
        ))
    }

    pub(super) fn santa_reward<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
    ) -> super::Result<Option<Action>> {
        self.pending = None;
        let panel = *self.open_panel(REWARD, v.now);
        if !super::enabled(v.c, ENTRY) || panel.actions != 0 || panel.closes != 0 {
            return Ok(None);
        }
        // There is no separate single-claim control in the recordings. The
        // non-ad path only dismisses the reward card via a checked dark corner.
        let action = if !v.c.privileges.ad_free_pass {
            self.dismiss(v, REWARD, None)
        } else if let Some(hit) = v.hit(DOUBLE)? {
            self.panel_click(v, REWARD, DOUBLE, hit)
        } else {
            v.wait_until(v.now + super::PANEL_SETTLE);
            None
        };
        if action.is_some() {
            // The avatar can linger under the reward animation after settlement.
            v.cooldown_on_success = Some(ENTRY);
        }
        Ok(action)
    }

    pub(super) fn santa_panel<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        board: &Board<'_>,
    ) -> Option<Action> {
        self.pending = None;
        self.panel = None;
        let round = &mut self.santa;
        if round.done {
            return None;
        }
        if !super::enabled(v.c, ENTRY) {
            round.done = true;
            v.notice(PICK, "圣诞帽自动选择已关闭，请手动完成");
            return None;
        }
        if round.started.is_none() {
            v.notice(PICK, "发现圣诞帽面板，等待礼物展示");
        }
        let before = round.prize;
        let obs = round.observe(board);
        if let Some(i) = round.advance(obs, v.now) {
            round.done = true;
            let layout = round.layout?;
            let position = match layout {
                Layout::Three => ["上方", "左下", "右下"][i],
                Layout::Four => ["左上", "右上", "左下", "右下"][i],
            };
            let basis = if round.prize.is_none() {
                "未看到礼物，随机"
            } else if round.estimated {
                "跟踪不完整，推测"
            } else {
                "跟踪完成，"
            };
            v.notice(
                PICK,
                &format!("记录到 {} 次换位，{basis}选择{position}圣诞帽", round.swaps),
            );
            Self::action(v, PICK, board.target(layout, i), ActionKind::Click)
        } else {
            if before.is_none() && round.prize.is_some() {
                v.notice(PICK, "已定位棒棒糖，正在跟踪换位");
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Observation::{Reveal, Seated, Selectable, Swap, Unclear};

    #[test]
    fn follows_pairs_instead_of_assuming_a_fixed_permutation() {
        for (start, end) in [(0, 1), (1, 0), (2, 2)] {
            let mut r = Round {
                layout: Some(Layout::Three),
                ..Round::default()
            };
            let mut now = Instant::now();
            let mut feed = |obs| {
                now += Duration::from_millis(33);
                r.advance(obs, now)
            };
            for obs in [Reveal(start), Reveal(start), Seated] {
                assert_eq!(feed(obs), None);
            }
            for pair in [
                Swap(0, 2),
                Swap(0, 2),
                Swap(1, 2),
                Swap(0, 1),
                Swap(0, 1),
                Swap(1, 2),
                Swap(0, 1),
            ] {
                for obs in [pair, Unclear, pair, Seated] {
                    assert_eq!(feed(obs), None);
                }
            }
            assert_eq!(feed(Selectable), None);
            assert_eq!(feed(Selectable), Some(end));
        }
    }

    #[test]
    fn missing_evidence_still_requires_two_glows() {
        let now = Instant::now();
        let mut r = Round {
            layout: Some(Layout::Four),
            ..Round::default()
        };
        assert_eq!(r.advance(Selectable, now), None);
        assert_eq!(r.advance(Unclear, now), None);
        assert_eq!(r.advance(Selectable, now), None);
        assert!(r.advance(Selectable, now).is_some_and(|i| i < 4));
        assert!(r.estimated);

        let mut r = Round {
            layout: Some(Layout::Three),
            ..Round::default()
        };
        for obs in [Reveal(0), Reveal(0), Seated, Swap(0, 1), Seated, Selectable] {
            assert_eq!(r.advance(obs, now), None);
        }
        assert_eq!(
            r.advance(Selectable, now + Duration::from_millis(250)),
            Some(1)
        );
        assert!(r.estimated);
    }

    #[test]
    fn three_hat_rotation_counts_once_and_preserves_order_without_a_landing_frame() {
        for (phases, expected) in [([2, 5, 8, 11, 12], 1), ([12, 11, 8, 5, 2], 0)] {
            let mut r = Round {
                layout: Some(Layout::Three),
                ..Round::default()
            };
            let now = Instant::now();
            for obs in [Reveal(1), Reveal(1), Seated, Swap(1, 2), Seated] {
                assert_eq!(r.advance(obs, now), None);
            }
            for phase in phases {
                let motion = Motion {
                    path: [2, 0, 1, 3],
                    phase,
                };
                assert_eq!(r.advance(Observation::Shuffle(motion), now), None);
                assert_eq!(r.advance(Unclear, now), None);
            }
            assert_eq!(r.advance(Seated, now), None);
            assert_eq!((r.swaps, r.prize, r.estimated), (2, Some(expected), false));
        }

        let mut r = Round {
            layout: Some(Layout::Three),
            ..Round::default()
        };
        let now = Instant::now();
        for obs in [Reveal(1), Reveal(1), Seated, Swap(1, 2)] {
            assert_eq!(r.advance(obs, now), None);
        }
        for phase in [4, 12] {
            assert_eq!(
                r.advance(
                    Observation::Shuffle(Motion {
                        path: [2, 0, 1, 3],
                        phase
                    }),
                    now
                ),
                None
            );
        }
        assert_eq!(r.advance(Swap(1, 2), now), None);
        assert_eq!(r.advance(Seated, now), None);
        assert_eq!((r.swaps, r.prize, r.estimated), (3, Some(2), true));
    }

    #[test]
    fn square_cycles_need_temporal_direction_and_count_only_once() {
        for (phases, expected) in [([3, 6, 9, 13], 0), ([13, 9, 6, 3], 3)] {
            let mut round = Round {
                layout: Some(Layout::Four),
                ..Round::default()
            };
            let now = Instant::now();
            for obs in [Reveal(2), Reveal(2), Seated] {
                assert_eq!(round.advance(obs, now), None);
            }
            for phase in phases {
                let obs = Observation::Shuffle(Motion {
                    path: [1, 3, 0, 2],
                    phase,
                });
                assert_eq!(round.advance(obs, now), None);
            }
            assert_eq!(round.advance(Seated, now), None);
            assert_eq!(round.swaps, 1);
            assert_eq!(round.prize, Some(expected));
            assert!(!round.estimated);
        }
    }
}
