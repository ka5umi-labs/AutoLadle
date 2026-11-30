//! Two-stage ZNCC. All buffers and the pitch-dependent probe offsets are built in `prepare`.
use super::{FrameBuffer, roi::Rect};
use image::GrayImage;

/// Signed center offsets and disk radius, measured from the artwork's top-left in base pixels.
#[derive(serde::Deserialize, Copy, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub(super) struct RedDot {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) radius: u32,
}
#[derive(Copy, Clone, Debug)]
pub(super) struct DotProbe {
    dx: i64,
    dy: i64,
    r: i64,
}
impl RedDot {
    pub(super) fn scaled(self, scale: f64) -> DotProbe {
        DotProbe {
            dx: (f64::from(self.x) * scale).round() as i64,
            dy: (f64::from(self.y) * scale).round() as i64,
            r: (f64::from(self.radius) * scale).round().max(1.) as i64,
        }
    }
}
impl DotProbe {
    fn passes(self, frame: &FrameBuffer, rect: Rect) -> bool {
        let cx = self.dx.saturating_add(i64::from(rect.x));
        let cy = self.dy.saturating_add(i64::from(rect.y));
        let r = self.r;
        if cx < r || cy < r || cx >= i64::from(frame.width) - r || cy >= i64::from(frame.height) - r
        {
            return false;
        }
        let mut red = 0u64;
        let mut count = 0u64;
        for y in -r..=r {
            let row = (cy + y) as usize * frame.width as usize;
            for x in -r..=r {
                if x * x > r * r - y * y {
                    continue;
                }
                count += 1;
                let i = (row + (cx + x) as usize) * 4;
                let (rr, g, b) = (frame.rgba[i], frame.rgba[i + 1], frame.rgba[i + 2]);
                // Coral-red badge (~255,115,115), not yellow gold, orange trim, pink/purple
                // decoration, or the same badge underneath a dimmed modal backdrop.
                let chroma = rr.saturating_sub(g.min(b));
                if rr >= 200
                    && rr.saturating_sub(g.max(b)) >= 65
                    && u16::from(g.abs_diff(b)) * 4 <= u16::from(chroma)
                {
                    red += 1;
                }
            }
        }
        red * 5 >= count * 2
    }
}

/// Applied to each *candidate*, before placing coarse peaks and before accepting a
/// refined match. Grey copies or a different action with equally saturated text must fail.
#[derive(serde::Deserialize, Copy, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub(super) enum ColorFilter {
    RewardGreen,
    FreeTeal,
}
impl ColorFilter {
    fn passes(self, frame: &FrameBuffer, rect: Rect) -> bool {
        // Stock reward text crops contain ~73% leaf green. White animated arrows,
        // text strokes and interpolation are allowed; a handful of green speckles is not.
        // Count exact coverage, stopping as soon as acceptance/rejection is guaranteed.
        let total = u64::from(rect.width) * u64::from(rect.height);
        let required = (total * 35).div_ceil(100);
        let mut covered = 0u64;
        let mut remaining = total;
        // A mixed-color crop may not authorize the free option: require no more
        // than 10% paid-green pixels, even if 35% mint was found first.
        let veto_paid = matches!(self, Self::FreeTeal);
        let mut paid = 0u64;
        for y in rect.y..rect.y + rect.height {
            let start = (y as usize * frame.width as usize + rect.x as usize) * 4;
            for &[r, g, b, _alpha] in frame.rgba[start..start + rect.width as usize * 4]
                .as_chunks::<4>()
                .0
            {
                let leaf = g >= 100
                    && g.saturating_sub(r) >= 18
                    && g.saturating_sub(b) >= 25
                    && r.abs_diff(b) <= 42;
                covered += u64::from(match self {
                    Self::RewardGreen => leaf,
                    Self::FreeTeal => {
                        paid += u64::from(leaf);
                        // Free feed is mint (144,228,209), not leaf green (144,228,149).
                        g >= 100
                            && g.saturating_sub(r) >= 35
                            && b.saturating_sub(r) > 42
                            && g.abs_diff(b) <= 42
                            && b.saturating_sub(g) <= 12
                    }
                });
            }
            remaining -= u64::from(rect.width);
            if paid > total / 10 || covered + remaining < required {
                return false;
            }
            if covered >= required && (!veto_paid || paid + remaining <= total / 10) {
                return true;
            }
        }
        false
    }
}

#[derive(Debug)]
struct Moments {
    mean: f64,
    energy: f64,
    n: f64,
}
impl Moments {
    fn new(samples: &[u8]) -> Self {
        let n = samples.len() as f64;
        let mean = samples.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
        let energy = samples.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum();
        Self { mean, energy, n }
    }
    fn score(&self, s: &Totals) -> f64 {
        let sum = s.sum as f64;
        let denom = self.energy * (s.square as f64 - sum * sum / self.n);
        if denom <= 0. {
            return -1.;
        }
        ((s.cross as f64 - self.mean * sum) / denom.sqrt()).clamp(-1., 1.)
    }
}

#[derive(Default, Debug)]
struct Totals {
    sum: u64,
    square: u64,
    cross: u64,
}
impl Totals {
    #[inline]
    fn add(&mut self, t: u8, f: u8) {
        let v = u64::from(f);
        self.sum += v;
        self.square += v * v;
        self.cross += v * u64::from(t);
    }
}

#[derive(Debug)]
pub(super) struct Pattern {
    full: GrayImage,
    stats: Moments,
    coarse: Vec<u8>,
    coarse_stats: Moments,
    coarse_step: usize,
    probes: Vec<(usize, u8)>,
    pilot: Moments,
    extremes: [usize; 2],
}

impl Pattern {
    pub(super) fn new(full: GrayImage, pitch: u32) -> Option<Self> {
        let stats = Moments::new(&full);
        if stats.energy < 1. {
            return None;
        }
        let w = full.width() as usize;
        let mut step = 2;
        let mut coarse: Vec<u8> = full
            .chunks_exact(w)
            .step_by(2)
            .flat_map(|row| row.iter().step_by(2).copied())
            .collect();
        let mut coarse_stats = Moments::new(&coarse);
        // Thin alternating artwork can alias to a constant on the decimated lattice.
        if coarse_stats.energy < 1. {
            step = 1;
            coarse = full.as_raw().clone();
            coarse_stats = Moments::new(&coarse);
        }
        let cw = w.div_ceil(step);
        let stride = pitch as usize;
        let offset = |i: usize| (i / cw * stride + i % cw) * step;
        let mut lo = 0;
        let mut hi = 0;
        for (i, &v) in coarse.iter().enumerate() {
            if v < coarse[lo] {
                lo = i;
            }
            if v > coarse[hi] {
                hi = i;
            }
        }
        let mut probes: Vec<_> = (0..coarse.len())
            .step_by(coarse.len().div_ceil(24))
            .map(|i| (offset(i), coarse[i]))
            .collect();
        probes.extend([(offset(lo), coarse[lo]), (offset(hi), coarse[hi])]);
        let pilot = Moments::new(&probes.iter().map(|p| p.1).collect::<Vec<_>>());
        Some(Self {
            full,
            stats,
            coarse,
            coarse_stats,
            coarse_step: step,
            probes,
            pilot,
            extremes: [offset(lo), offset(hi)],
        })
    }

    fn coarse_score(&self, frame: &[u8], pitch: usize, cut: f64) -> f64 {
        // The extrema check rejects flat background without scanning a template-sized patch.
        if frame[self.extremes[1]] <= frame[self.extremes[0]] {
            return -1.;
        }
        let mut pilot = Totals::default();
        for &(offset, v) in &self.probes {
            pilot.add(v, frame[offset]);
        }
        if self.pilot.score(&pilot) < cut - 0.25 {
            return -1.;
        }
        let mut totals = Totals::default();
        let cw = (self.full.width() as usize).div_ceil(self.coarse_step);
        for (y, row) in self.coarse.chunks_exact(cw).enumerate() {
            let src = &frame[y * self.coarse_step * pitch..];
            for (&t, &f) in row.iter().zip(src.iter().step_by(self.coarse_step)) {
                totals.add(t, f);
            }
        }
        self.coarse_stats.score(&totals)
    }
    fn exact(&self, frame: &[u8], pitch: usize) -> f64 {
        let mut totals = Totals::default();
        let w = self.full.width() as usize;
        for (y, row) in self.full.chunks_exact(w).enumerate() {
            for (&t, &f) in row.iter().zip(&frame[y * pitch..]) {
                totals.add(t, f);
            }
        }
        self.stats.score(&totals)
    }

    pub(super) fn search(
        &self,
        frame: &FrameBuffer,
        roi: Rect,
        threshold: f64,
        min_sat: f64,
        dot: Option<DotProbe>,
        filter: Option<ColorFilter>,
    ) -> Option<(Rect, f64)> {
        let eligible = |rect| {
            dot.is_none_or(|d| d.passes(frame, rect))
                && filter.is_none_or(|f| f.passes(frame, rect))
                && (min_sat == 0. || saturated(frame, rect, min_sat))
        };
        let (w, h) = self.full.dimensions();
        let xmax = roi.x + roi.width.checked_sub(w)?;
        let ymax = roi.y + roi.height.checked_sub(h)?;
        let pitch = frame.width as usize;
        let index = |x: u32, y: u32| y as usize * pitch + x as usize;
        let cut = (threshold - 0.20).max(0.15);
        let mut peaks = [Peak::EMPTY; 8];
        for y in (roi.y..=ymax).step_by(2) {
            for x in (roi.x..=xmax).step_by(2) {
                // Test the phases of each 2px cell: an odd-origin narrow glyph must not disappear.
                let mut cell = Peak::EMPTY;
                for yy in y..=y.saturating_add(1).min(ymax) {
                    for xx in x..=x.saturating_add(1).min(xmax) {
                        let score = self.coarse_score(&frame.gray[index(xx, yy)..], pitch, cut);
                        if score >= cut && score > cell.score && score > peaks[7].score {
                            let r = Rect {
                                x: xx,
                                y: yy,
                                width: w,
                                height: h,
                            };
                            if eligible(r) {
                                cell = Peak {
                                    x: xx,
                                    y: yy,
                                    score,
                                };
                            }
                        }
                    }
                }
                if cell.score > peaks[7].score {
                    let i = peaks.partition_point(|p| p.score >= cell.score);
                    peaks[i..].rotate_right(1);
                    peaks[i] = cell;
                }
            }
        }
        let mut best = None;
        let mut best_score = -1.;
        for (i, peak) in peaks.iter().take_while(|p| p.score >= cut).enumerate() {
            for y in peak.y.saturating_sub(3).max(roi.y)..=peak.y.saturating_add(3).min(ymax) {
                for x in peak.x.saturating_sub(3).max(roi.x)..=peak.x.saturating_add(3).min(xmax) {
                    // Adjacent coarse peaks often refine the same text strokes. Every
                    // previously visited pixel has already passed the identical gates.
                    if peaks[..i]
                        .iter()
                        .any(|p| p.x.abs_diff(x) <= 3 && p.y.abs_diff(y) <= 3)
                    {
                        continue;
                    }
                    let score = self.exact(&frame.gray[index(x, y)..], pitch);
                    let rect = Rect {
                        x,
                        y,
                        width: w,
                        height: h,
                    };
                    if score >= threshold && score > best_score && eligible(rect) {
                        best_score = score;
                        best = Some((rect, score));
                        if score >= 1. - 1e-10 {
                            return best;
                        }
                    }
                }
            }
        }
        best
    }
}
#[derive(Debug, Clone, Copy)]
struct Peak {
    x: u32,
    y: u32,
    score: f64,
}
impl Peak {
    const EMPTY: Self = Self {
        x: 0,
        y: 0,
        score: -1.,
    };
}

fn saturated(frame: &FrameBuffer, rect: Rect, min: f64) -> bool {
    let mut sum = 0.;
    for y in rect.y..rect.y + rect.height {
        let start = (y as usize * frame.width as usize + rect.x as usize) * 4;
        for rgb in frame.rgba[start..start + rect.width as usize * 4]
            .as_chunks::<4>()
            .0
        {
            let hi = rgb[0].max(rgb[1]).max(rgb[2]);
            let lo = rgb[0].min(rgb[1]).min(rgb[2]);
            if hi != 0 {
                sum += f64::from(hi - lo) / f64::from(hi);
            }
        }
    }
    sum >= min * f64::from(rect.width) * f64::from(rect.height)
}
