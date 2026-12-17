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
    LitCream,
    BlueFlash,
}
impl ColorFilter {
    fn passes(self, frame: &FrameBuffer, rect: Rect) -> bool {
        if matches!(self, Self::BlueFlash) {
            // A bright snowflake or a dimmed copy of the same animation is
            // insufficient. Require a white center surrounded by saturated blue.
            let x = rect.x + rect.width / 2;
            let y = rect.y + rect.height / 2;
            let i = (y * frame.width + x) as usize * 4;
            if frame.rgba[i..i + 3].iter().any(|&c| c < 240) {
                return false;
            }
        }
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
                    // Check the full halo, including the masked-out rotating
                    // rays. Butterfly pulses are cyan (green == blue).
                    Self::BlueFlash => {
                        b >= 246
                            && g >= 204
                            && b.saturating_sub(r) >= 25
                            && b.saturating_sub(g) >= 6
                    }
                    // The sidebar portrait stays cream at night, unlike the scene
                    // sprite. Correlation alone also matches behind dark overlays.
                    Self::LitCream => r >= 192 && g >= 162 && b >= 122 && r.saturating_sub(b) > 8,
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

#[derive(Debug, Clone, Copy)]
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

// Pitch-relative offsets are prepared once per canvas geometry.
#[derive(Debug)]
struct Samples {
    points: Vec<(u32, u8)>,
    stats: Moments,
}
impl Samples {
    fn new(points: Vec<(u32, u8)>) -> Option<Self> {
        let stats = Moments::new(&points.iter().map(|p| p.1).collect::<Vec<_>>());
        (points.len() >= 2 && stats.energy >= 1.).then_some(Self { points, stats })
    }
    fn score(&self, frame: &[u8]) -> f64 {
        let mut t = Totals::default();
        for &(off, v) in &self.points {
            t.add(v, frame[off as usize]);
        }
        self.stats.score(&t)
    }
}
// A row of a sparse mask typically has only one or two contiguous runs.
// Store their frame offsets separately from the tightly packed template bytes.
#[derive(Debug)]
struct Runs {
    spans: Vec<(u32, u32)>,
    values: Vec<u8>,
    step: usize,
    stats: Moments,
}
impl Runs {
    fn new(points: &[(u32, u8)], step: usize) -> Option<Self> {
        let mut spans: Vec<(u32, u32)> = Vec::new();
        let values = points.iter().map(|p| p.1).collect::<Vec<_>>();
        let stats = Moments::new(&values);
        if values.len() < 2 || stats.energy < 1. {
            return None;
        }
        for &(off, _) in points {
            if let Some((base, len)) = spans.last_mut()
                && u64::from(*base) + u64::from(*len) * step as u64 == u64::from(off)
            {
                *len += 1;
            } else {
                spans.push((off, 1));
            }
        }
        Some(Self {
            spans,
            values,
            step,
            stats,
        })
    }
    fn score(&self, frame: &[u8]) -> f64 {
        let mut total = Totals::default();
        let mut values = self.values.as_slice();
        for &(off, len) in &self.spans {
            let (row, next) = values.split_at(len as usize);
            values = next;
            let src = &frame[off as usize..];
            if self.step == 1 {
                for (&t, &f) in row.iter().zip(src) {
                    total.add(t, f);
                }
            } else {
                for (&t, &f) in row.iter().zip(src.iter().step_by(2)) {
                    total.add(t, f);
                }
            }
        }
        self.stats.score(&total)
    }
    fn offsets(&self) -> impl Iterator<Item = usize> + '_ {
        self.spans.iter().flat_map(move |&(off, len)| {
            (0..len).map(move |i| off as usize + i as usize * self.step)
        })
    }
}
#[derive(Debug)]
struct Coarse {
    samples: Runs,
    probes: Samples,
    extremes: [usize; 2],
}
impl Coarse {
    fn new(points: &[(u32, u8)], step: usize) -> Option<Self> {
        let samples = Runs::new(points, step)?;
        let lo = *points.iter().min_by_key(|p| p.1)?;
        let hi = *points.iter().rev().max_by_key(|p| p.1)?;
        let probes = Samples::new(
            points
                .iter()
                .step_by(points.len().div_ceil(24))
                .copied()
                .chain([lo, hi])
                .collect(),
        )?;
        Some(Self {
            samples,
            probes,
            extremes: [lo.0 as usize, hi.0 as usize],
        })
    }
    fn score(&self, frame: &[u8], cut: f64) -> f64 {
        if frame[self.extremes[1]] <= frame[self.extremes[0]]
            || self.probes.score(frame) < cut - 0.25
        {
            return -1.;
        }
        self.samples.score(frame)
    }
}
// Choose one contrast pair per quadrant. Each 3x3 neighborhood covers the four
// possible 2x2 box phases. Compare the worst-case bright and dark averages.
fn phase_stable_pairs(
    full: &GrayImage,
    pitch: u32,
    fg: impl Fn(u32, u32) -> bool,
) -> Vec<[usize; 2]> {
    let (w, h) = full.dimensions();
    let mut pairs = Vec::with_capacity(4);
    for q in 0..4 {
        let (mut darkest, mut brightest) = (None, None);
        for y in 1..h / 2 {
            for x in 1..w / 2 {
                if u32::from(4 * x >= w) + 2 * u32::from(4 * y >= h) != q
                    || !(2 * y - 1..=2 * y + 1)
                        .all(|yy| (2 * x - 1..=2 * x + 1).all(|xx| fg(xx, yy)))
                {
                    continue;
                }
                let bounds = (2 * y - 1..=2 * y)
                    .flat_map(|yy| {
                        (2 * x - 1..=2 * x).map(move |xx| {
                            let sum = u16::from(full[(xx, yy)][0])
                                + u16::from(full[(xx + 1, yy)][0])
                                + u16::from(full[(xx, yy + 1)][0])
                                + u16::from(full[(xx + 1, yy + 1)][0]);
                            ((sum + 2) / 4) as u8
                        })
                    })
                    .fold((255, 0), |(lo, hi), v| (lo.min(v), hi.max(v)));
                let off = (y * pitch + x) as usize;
                if darkest.is_none_or(|(v, _)| bounds.1 < v) {
                    darkest = Some((bounds.1, off));
                }
                if brightest.is_none_or(|(v, _)| bounds.0 > v) {
                    brightest = Some((bounds.0, off));
                }
            }
        }
        if let (Some((lo, a)), Some((hi, b))) = (darkest, brightest)
            && hi > lo.saturating_add(4)
        {
            pairs.push([a, b]);
        }
    }
    pairs
}
fn gradient(data: &[u8], i: usize, pitch: usize) -> u8 {
    data[i - 1]
        .abs_diff(data[i + 1])
        .saturating_add(data[i - pitch].abs_diff(data[i + pitch]))
}
#[derive(Debug)]
pub(super) struct Pattern {
    full: GrayImage,
    stats: Moments,
    foreground: Option<Runs>,
    gradient: Option<Runs>,
    gradient_pilot: Option<Samples>,
    weight: f64,
    coarse: Coarse,
    pyramid: bool,
    stable_pairs: Vec<[usize; 2]>,
}
impl Pattern {
    pub(super) fn new(
        full: GrayImage,
        alpha: Option<&GrayImage>,
        pitch: u32,
        roi: Rect,
        weight: f64,
    ) -> Option<Self> {
        let (w, h) = full.dimensions();
        let fg = |x, y| alpha.is_none_or(|a| a[(x, y)][0] >= 128);
        let points = |step: usize| {
            let mut points = Vec::new();
            for y in (0..h).step_by(step) {
                for x in (0..w).step_by(step) {
                    if fg(x, y) {
                        points.push((y * pitch + x, full[(x, y)][0]));
                    }
                }
            }
            points
        };
        let foreground = if alpha.is_some() {
            let samples = Runs::new(&points(1), 1)?;
            if samples.values.len() < 8 {
                return None;
            }
            Some(samples)
        } else {
            None
        };
        let stats = foreground
            .as_ref()
            .map_or_else(|| Moments::new(&full), |fg| fg.stats);
        if stats.energy < 1. {
            return None;
        }
        let (gradient, gradient_pilot) = if weight > 0. {
            let mut inside = Vec::new();
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    if fg(x, y) && fg(x - 1, y) && fg(x + 1, y) && fg(x, y - 1) && fg(x, y + 1) {
                        inside.push((
                            y * pitch + x,
                            gradient(&full, (y * w + x) as usize, w as usize),
                        ));
                    }
                }
            }
            let grad = Runs::new(&inside, 1)?;
            let probes = inside
                .iter()
                .step_by(inside.len().div_ceil(24))
                .copied()
                .chain(inside.iter().min_by_key(|p| p.1).copied())
                .chain(inside.iter().max_by_key(|p| p.1).copied())
                .collect();
            (Some(grad), Samples::new(probes))
        } else {
            (None, None)
        };
        let mut half = None;
        if w >= 20
            && h >= 20
            && roi.width.saturating_sub(w) >= 16
            && roi.height.saturating_sub(h) >= 16
            && u64::from(roi.width.saturating_sub(w) + 1)
                * u64::from(roi.height.saturating_sub(h) + 1)
                >= 4096
        {
            let mut points = Vec::new();
            for y in 0..h / 2 {
                for x in 0..w / 2 {
                    let mut sum = 0u16;
                    let mut n = 0;
                    for yy in 2 * y..2 * y + 2 {
                        for xx in 2 * x..2 * x + 2 {
                            if fg(xx, yy) {
                                sum += u16::from(full[(xx, yy)][0]);
                                n += 1;
                            }
                        }
                    }
                    if n >= 2 {
                        points.push((y * (roi.width / 2) + x, ((sum + n / 2) / n) as u8));
                    }
                }
            }
            if points.len() >= 8 {
                half = Coarse::new(&points, 1);
            }
        }
        let pyramid = half.is_some();
        let stable_pairs = if pyramid {
            phase_stable_pairs(&full, roi.width / 2, fg)
        } else {
            Vec::new()
        };
        let coarse = half
            .or_else(|| Coarse::new(&points(2), 2))
            .or_else(|| Coarse::new(&points(1), 1))?;
        Some(Self {
            full,
            stats,
            foreground,
            gradient,
            gradient_pilot,
            weight,
            coarse,
            pyramid,
            stable_pairs,
        })
    }
    pub(super) fn uses_pyramid(&self) -> bool {
        self.pyramid
    }
    fn exact(&self, frame: &[u8], pitch: usize) -> f64 {
        let luma = if let Some(fg) = &self.foreground {
            fg.score(frame)
        } else {
            let mut totals = Totals::default();
            for (y, row) in self
                .full
                .chunks_exact(self.full.width() as usize)
                .enumerate()
            {
                for (&t, &f) in row.iter().zip(&frame[y * pitch..]) {
                    totals.add(t, f);
                }
            }
            self.stats.score(&totals)
        };
        if let Some(g) = &self.gradient {
            let mut totals = Totals::default();
            for (i, &v) in g.offsets().zip(&g.values) {
                totals.add(v, gradient(frame, i, pitch));
            }
            (1. - self.weight) * luma + self.weight * g.stats.score(&totals)
        } else {
            luma
        }
    }
    /// Offline exhaustive search. Coarse peak pruning would conceal near misses.
    pub(super) fn best_raw(
        &self,
        frame: &FrameBuffer,
        roi: Rect,
        floor: f64,
    ) -> Option<(Rect, f64)> {
        let (width, height) = self.full.dimensions();
        let xmax = roi.x + roi.width.checked_sub(width)?;
        let ymax = roi.y + roi.height.checked_sub(height)?;
        let pitch = frame.width as usize;
        let mut best = None;
        let mut limit = floor;
        for y in roi.y..=ymax {
            for x in roi.x..=xmax {
                let score = self.exact(&frame.gray[y as usize * pitch + x as usize..], pitch);
                if score >= limit && best.is_none_or(|(_, s)| score > s) {
                    limit = score;
                    best = Some((
                        Rect {
                            x,
                            y,
                            width,
                            height,
                        },
                        score,
                    ));
                    if score >= 1. {
                        return best;
                    }
                }
            }
        }
        best
    }
    pub(super) fn gate_results(
        &self,
        frame: &FrameBuffer,
        rect: Rect,
        gates: Gates,
    ) -> (bool, bool, bool) {
        (
            gates.dot.is_none_or(|d| d.passes(frame, rect)),
            gates.filter.is_none_or(|f| f.passes(frame, rect)),
            gates.min_sat == 0. || saturated(frame, rect, gates.min_sat, self.foreground.as_ref()),
        )
    }
    pub(super) fn search(
        &self,
        frame: &FrameBuffer,
        roi: Rect,
        half: &[u8],
        gates: Gates,
    ) -> Option<(Rect, f64)> {
        let Gates {
            threshold,
            min_sat,
            dot,
            filter,
        } = gates;
        let (w, h) = self.full.dimensions();
        let xmax = roi.x + roi.width.checked_sub(w)?;
        let ymax = roi.y + roi.height.checked_sub(h)?;
        let pitch = frame.width as usize;
        let index = |x: u32, y: u32| y as usize * pitch + x as usize;
        let eligible = |rect: Rect| {
            dot.is_none_or(|d| d.passes(frame, rect))
                && filter.is_none_or(|f| f.passes(frame, rect))
                && (min_sat == 0. || saturated(frame, rect, min_sat, self.foreground.as_ref()))
        };
        let luma_cut = if self.gradient.is_some() {
            (threshold - self.weight) / (1. - self.weight).max(f64::EPSILON)
        } else {
            threshold
        };
        let cut = (luma_cut - if self.pyramid { 0.35 } else { 0.20 }).max(0.05);
        // When edges alone could carry a match, luma extrema cannot veto the peak.
        let edge_pilot = self.gradient_pilot.as_ref().filter(|_| luma_cut < 0.35);
        let mut peaks = [Peak::EMPTY; 16];
        for y in (roi.y..=ymax).step_by(2) {
            for x in (roi.x..=xmax).step_by(2) {
                let mut cell = Peak::EMPTY;
                let offset = ((y - roi.y) / 2 * (roi.width / 2) + (x - roi.x) / 2) as usize;
                let plane = (roi.width / 2) as usize * (roi.height / 2) as usize;
                if edge_pilot.is_none()
                    && self.pyramid
                    && self
                        .stable_pairs
                        .iter()
                        .any(|&[lo, hi]| half[offset + hi] <= half[offset + lo])
                {
                    continue;
                }
                for yy in y..=(y + 1).min(ymax) {
                    for xx in x..=(x + 1).min(xmax) {
                        let samples = if self.pyramid {
                            let phase = ((yy - y) * 2 + xx - x) as usize;
                            &half[phase * plane + offset..]
                        } else {
                            &frame.gray[index(xx, yy)..]
                        };
                        let score = if let Some(probes) = edge_pilot {
                            let src = &frame.gray[index(xx, yy)..];
                            let mut totals = Totals::default();
                            for &(off, v) in &probes.points {
                                totals.add(v, gradient(src, off as usize, pitch));
                            }
                            if probes.stats.score(&totals) < (threshold - 0.45).max(0.) {
                                continue;
                            }
                            self.exact(src, pitch)
                        } else {
                            self.coarse.score(samples, cut)
                        };
                        if score >= cut
                            && score > cell.score
                            && score > peaks[15].score
                            && eligible(Rect {
                                x: xx,
                                y: yy,
                                width: w,
                                height: h,
                            })
                        {
                            cell = Peak {
                                x: xx,
                                y: yy,
                                score,
                            };
                        }
                    }
                }
                if cell.score > peaks[15].score {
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

#[derive(Debug, Clone, Copy)]
pub(super) struct Gates {
    pub(super) threshold: f64,
    pub(super) min_sat: f64,
    pub(super) dot: Option<DotProbe>,
    pub(super) filter: Option<ColorFilter>,
}
pub(super) fn downsample(frame: &FrameBuffer, roi: Rect, out: &mut Vec<u8>) {
    let pitch = frame.width as usize;
    let w = (roi.width / 2) as usize;
    let height = (roi.height / 2) as usize;
    out.resize(4 * w * height, 0);
    if out.is_empty() {
        return;
    }
    for (phase, plane) in out.chunks_exact_mut(w * height).enumerate() {
        let dx = phase % 2;
        let dy = phase / 2;
        let used_w = (roi.width as usize - dx) / 2;
        let used_h = (roi.height as usize - dy) / 2;
        plane[used_h * w..].fill(0);
        for (y, row) in plane.chunks_exact_mut(w).take(used_h).enumerate() {
            row[used_w..].fill(0);
            let i = (roi.y as usize + 2 * y + dy) * pitch + roi.x as usize + dx;
            let upper = frame.gray[i..i + 2 * used_w].as_chunks::<2>().0;
            let lower = frame.gray[i + pitch..i + pitch + 2 * used_w]
                .as_chunks::<2>()
                .0;
            for ((dst, a), b) in row.iter_mut().zip(upper).zip(lower) {
                *dst = ((u16::from(a[0]) + u16::from(a[1]) + u16::from(b[0]) + u16::from(b[1]) + 2)
                    / 4) as u8;
            }
        }
    }
}
fn saturated(frame: &FrameBuffer, rect: Rect, min: f64, foreground: Option<&Runs>) -> bool {
    if let Some(fg) = foreground {
        let base = (rect.y * frame.width + rect.x) as usize;
        return fg
            .offsets()
            .map(|off| {
                let p = &frame.rgba[(base + off) * 4..];
                let hi = p[0].max(p[1]).max(p[2]);
                f64::from(hi - p[0].min(p[1]).min(p[2])) / f64::from(hi.max(1))
            })
            .sum::<f64>()
            >= min * fg.stats.n;
    }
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
