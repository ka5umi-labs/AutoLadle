//! The candy is only visible before the shuffle. Read the fixed *slots*, not
//! connected components: two identical hats completely overlap during a swap.
use super::{FrameBuffer, roi::Rect};

// Coordinates on the 592x1280 reference, relative to the red frame's bottom
// center. The rails are 390 pixels apart. Never stretch to the window height.
const THREE: [(i32, i32); 3] = [(0, -280), (-80, -139), (76, -139)];
const FOUR: [(i32, i32); 4] = [(-80, -280), (76, -280), (-80, -139), (76, -139)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    Three,
    Four,
}

impl Layout {
    pub(crate) fn slots(self) -> &'static [(i32, i32)] {
        match self {
            Self::Three => &THREE,
            Self::Four => &FOUR,
        }
    }
}

/// A permutation and its inverse produce identical silhouettes at complementary
/// phases. Return only one orientation; temporal order resolves the direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Motion {
    pub path: [usize; 4],
    pub phase: u8, // sixteenths of one move
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Observation {
    Reveal(usize),
    Seated,
    Swap(usize, usize),
    Shuffle(Motion),
    Selectable,
    Unclear,
}

type Color = [i32; 3];
fn red([r, g, b]: Color) -> bool {
    r > 158 && r - g > 52 && r - b > 42 && (g - b).abs() < 37
}
fn cream([r, g, b]: Color) -> bool {
    r > 210 && g > 192 && b > 155 && r + 6 >= g && r - b > 9
}
fn green([r, g, b]: Color) -> bool {
    g > 165 && g - r > 13 && g - b > 12 && (r - b).abs() < 26
}
fn pixel(frame: &FrameBuffer, x: i32, y: i32) -> Color {
    if x < 0 || y < 0 || x >= frame.width as i32 || y >= frame.height as i32 {
        return [0; 3];
    }
    let i = (y as usize * frame.width as usize + x as usize) * 4;
    let p = &frame.rgba[i..];
    [p[0].into(), p[1].into(), p[2].into()]
}

#[derive(Debug)]
pub(crate) struct Board<'a> {
    frame: &'a FrameBuffer,
    cx: i32,
    bottom: i32,
    span: i32,
}

impl<'a> Board<'a> {
    pub(crate) fn find(frame: &'a FrameBuffer) -> Option<Self> {
        if !frame.valid() || frame.width < 240 || frame.height < frame.width {
            return None;
        }
        let w = frame.width as i32;
        let (cx, cy) = (w / 2, frame.height as i32 / 2);
        // Both vertical rails must be red at three heights, with green felt
        // immediately inside and the darkened game scene outside.
        let rail = |dx: i32| {
            [-1, 1].into_iter().all(|side| {
                let x = cx + side * dx;
                red(pixel(frame, x, cy))
                    && red(pixel(frame, x, cy + w / 12))
                    && red(pixel(frame, x, cy - w / 12))
                    && green(pixel(frame, x - side * w / 32, cy))
                    && pixel(frame, x + side * w / 32, cy)[0] < 150
            })
        };
        let first = (w / 5..w * 46 / 100).find(|&dx| rail(dx))?;
        let span = first + (first..).take_while(|&dx| rail(dx)).last()?;
        let edge = |y| {
            [-1, 0, 1]
                .into_iter()
                .all(|i| red(pixel(frame, cx + i * span / 5, y)))
        };
        let start = (cy + span / 2..cy + span * 7 / 10).find(|&y| edge(y))?;
        let bottom = start.midpoint((start..).take_while(|&y| edge(y)).last()?);
        let board = Self {
            frame,
            cx,
            bottom,
            span,
        };
        // The lifted top-right hat can overlap the bottom of the cream header.
        [-155, 155]
            .into_iter()
            .all(|x| {
                cream(board.at(x, -420)) && cream(board.at(x, -384)) && green(board.at(x, -277))
            })
            .then_some(board)
    }

    fn scale(&self, n: i32) -> i32 {
        (n * self.span + 195).div_euclid(390)
    }
    fn at(&self, x: i32, y: i32) -> Color {
        pixel(
            self.frame,
            self.cx + self.scale(x),
            self.bottom + self.scale(y),
        )
    }
    pub(crate) fn target(&self, layout: Layout, slot: usize) -> Rect {
        let (x, y) = layout.slots()[slot];
        Rect {
            x: (self.cx + self.scale(x - 13)) as u32,
            y: (self.bottom + self.scale(y)) as u32,
            width: self.scale(26) as u32,
            height: self.scale(24) as u32,
        }
    }
    fn crown(&self, x: i32, y: i32) -> usize {
        (-4..=4)
            .flat_map(|i| (-4..=4).map(move |j| (i, j)))
            .filter(|&(i, j)| red(self.at(x + i * 5, y + j * 5)))
            .count()
    }
    fn revealed(&self, x: i32, y: i32, four: bool) -> bool {
        // Tilted cap above the slot, candy stick between two exposed strips of felt.
        (self.crown(x + 27, y - 67) > 45 || (four && self.crown(x + 60, y - 55) > 45))
            && [-32, 32].into_iter().all(|dx| {
                green(self.at(x + dx, y + 10)) || (four && green(self.at(x + dx, y + 17)))
            })
            && (-6..=6).any(|dx| cream(self.at(x + dx, y + 44)))
    }
    fn halo(&self, x: i32, y: i32) -> bool {
        // The glow pulses and the hats bob. On the 548×955 canvas the light
        // below the brim peaks at +69 and is gone by +76. Look for a band
        // above the tip or below the brim, not isolated bright pixels.
        let glowing = |[r, g, b]: Color| r >= 203 && g >= 221 && g - b >= 17 && g - r < 30;
        [-46, -43, -40].into_iter().any(|dy| {
            (-3..=3)
                .filter(|i| glowing(self.at(x + 6 + i * 4, y + dy)))
                .count()
                >= 5
        }) || [69, 72, 76].into_iter().any(|dy| {
            (-3..=3)
                .filter(|i| glowing(self.at(x + i * 8, y + dy)))
                .count()
                >= 4
        })
    }
    pub(crate) fn read(&self, layout: Layout) -> Observation {
        match layout {
            Layout::Three => self.fixed(THREE),
            Layout::Four => self.fixed(FOUR),
        }
    }

    fn fixed<const N: usize>(&self, slots: [(i32, i32); N]) -> Observation {
        let scores = slots.map(|(x, y)| self.crown(x, y));
        let seated = slots.map(|(x, y)| {
            [0, 10, 20]
                .into_iter()
                .filter(|dx| cream(self.at(x + dx, y + 48)))
                .count()
                >= 2
        });
        if scores.iter().all(|&n| n >= 65) && seated.iter().all(|&s| s) {
            // Do not accept extra crowns outside the confirmed positions.
            let extra = (-160..=160)
                .step_by(16)
                .flat_map(|x| (-310..=-50).step_by(16).map(move |y| (x, y)))
                .filter(|&(x, y)| {
                    slots
                        .iter()
                        .all(|&(a, b)| (x - a).abs() > 51 || (y - b).abs() > 55)
                        && red(self.at(x, y))
                })
                .count();
            if extra > 3 {
                return Observation::Unclear;
            }
            return if slots.into_iter().all(|(x, y)| self.halo(x, y)) {
                Observation::Selectable
            } else {
                Observation::Seated
            };
        }
        for (i, (x, y)) in slots.into_iter().enumerate() {
            if scores[i] < 37
                && (0..N).all(|j| j == i || (scores[j] >= 65 && seated[j]))
                && self.revealed(x, y, N == 4)
            {
                return Observation::Reveal(i);
            }
        }
        if N == 4 {
            return Observation::Unclear;
        }
        for (a, b, c) in [(0, 1, 2), (0, 2, 1), (1, 2, 0)] {
            if scores[a] < 55 && scores[b] < 55 && scores[c] >= 65 && seated[c] {
                let (ax, ay) = slots[a];
                let (bx, by) = slots[b];
                // Fast swaps may straddle the capture instant: accept either
                // side of the midpoint, not just the exact overlap frame.
                if (2..=4).any(|k| self.crown(ax + (bx - ax) * k / 6, ay + (by - ay) * k / 6) > 15)
                {
                    return Observation::Swap(a, b);
                }
            }
        }
        // A pair always leaves one crown in place. Only try a full rotation
        // when all three have left their slots.
        if scores.iter().all(|&n| n < 65)
            && let Some(motion) = self.three_rotation()
        {
            return Observation::Shuffle(motion);
        }
        Observation::Unclear
    }

    fn three_rotation(&self) -> Option<Motion> {
        // Clockwise: top -> right -> left -> top. In the Dec 18 recording
        // the crowns bow out by about 24 reference pixels at mid-move.
        // Fit all three arcs at a common phase. The reverse motion follows
        // the same arcs in decreasing phase, resolved by Round::finish_motion.
        const PATH: [usize; 4] = [2, 0, 1, 3];
        const BEND: [(i32, i32); 3] = [(24, -12), (-24, -12), (0, 24)];
        (2..=14)
            .filter_map(|phase| {
                let arc = phase * (16 - phase);
                let mut total = 0;
                for (i, (x, y)) in THREE.into_iter().enumerate() {
                    let (tx, ty) = THREE[PATH[i]];
                    let (dx, dy) = BEND[i];
                    let score = self.crown(
                        x + (tx - x) * phase / 16 + dx * arc / 64,
                        y + (ty - y) * phase / 16 + dy * arc / 64,
                    );
                    if score < 55 {
                        return None;
                    }
                    total += score;
                }
                Some((total, phase))
            })
            .max()
            .map(|(_, phase)| Motion {
                path: PATH,
                phase: phase as u8,
            })
    }

    // Match the *union* of crown silhouettes, not four independent centroids:
    // at a crossing the two moving hats can be indistinguishable from one.
    pub(crate) fn four_motion(&self) -> Option<Motion> {
        // One representative of each nontrivial path up to time reversal:
        // six pairs, three simultaneous pairs, four triangles and three cycles.
        const PATHS: [[usize; 4]; 17] = [
            [0, 1, 2, 3], // stationary competitor rejects tiny offsets at landing
            [1, 0, 2, 3],
            [2, 1, 0, 3],
            [3, 1, 2, 0],
            [0, 2, 1, 3],
            [0, 3, 2, 1],
            [0, 1, 3, 2],
            [1, 0, 3, 2],
            [2, 3, 0, 1],
            [3, 2, 1, 0],
            [1, 2, 0, 3],
            [1, 3, 2, 0],
            [2, 1, 3, 0],
            [0, 2, 3, 1],
            [1, 2, 3, 0],
            [1, 3, 0, 2],
            [2, 3, 1, 0],
        ];
        // Six reference pixels per bit. Compare 39 rows with XOR/popcount.
        let mut seen = [0u64; 39];
        for (row, bits) in seen.iter_mut().enumerate() {
            for col in 0..42 {
                if red(self.at(col * 6 - 125, row as i32 * 6 - 324)) {
                    *bits |= 1 << col;
                }
            }
        }
        let mut best = None;
        let (mut cost, mut second) = (u32::MAX, u32::MAX);
        for path in PATHS {
            let mut candidate = (u32::MAX, 0);
            let stationary = path == [0, 1, 2, 3];
            let phases = if stationary { 0..=0 } else { 2..=14 };
            for phase in phases {
                let mut predicted = [0u64; 39];
                for (from, to) in path.into_iter().enumerate() {
                    let (x, y) = FOUR[from];
                    let (tx, ty) = FOUR[to];
                    let x = x + (tx - x) * phase / 16 + 125;
                    let y = y + (ty - y) * phase / 16 + 324;
                    // Rounded crown approximated by three widening strips.
                    for (top, bottom, left, right) in
                        [(-34, -19, -11, 23), (-18, -1, -18, 26), (0, 26, -23, 25)]
                    {
                        let start = (x + left + 5) / 6;
                        let end = (x + right) / 6 + 1;
                        let mask = (1u64 << end) - (1u64 << start);
                        for bits in &mut predicted
                            [((y + top + 5) / 6) as usize..=((y + bottom) / 6) as usize]
                        {
                            *bits |= mask;
                        }
                    }
                }
                let error = predicted
                    .iter()
                    .zip(seen)
                    .map(|(a, b)| (a ^ b).count_ones())
                    .sum();
                candidate = candidate.min((error, phase as u8));
            }
            if !stationary && candidate.0 < cost {
                second = second.min(cost);
                cost = candidate.0;
                best = Some(Motion {
                    path,
                    phase: candidate.1,
                });
            } else {
                second = second.min(candidate.0);
            }
        }
        // Reject poor fits and ties between different paths.
        best.filter(|_| cost <= 155 && second >= cost + 32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_hat_rotation_follows_the_recorded_crowns_only_when_all_three_move() {
        let mut frame = FrameBuffer {
            width: 552,
            height: 955,
            rgba: vec![0; 552 * 955 * 4],
            gray: vec![],
        };
        // Red centroids measured independently on frames 224..228 of the
        // Dec 18 replay. Keep the regression runnable without private PNGs.
        let mut last = 0;
        for centers in [
            [(297, 446), (208, 546), (332, 569)],
            [(321, 464), (212, 522), (308, 577)],
            [(343, 491), (222, 489), (274, 583)],
            [(345, 515), (238, 469), (250, 579)],
            [(346, 526), (247, 461), (240, 576)],
        ] {
            frame.rgba.fill(0);
            for (index, (cx, cy)) in centers.into_iter().enumerate() {
                for dy in -30..=30 {
                    for dx in -21..=21 {
                        if 100 * dx * dx + 49 * dy * dy <= 210 * 210 {
                            let i = ((cy + dy) * 552 + cx + dx) as usize * 4;
                            frame.rgba[i..i + 3].copy_from_slice(&[221, 130, 128]);
                        }
                    }
                }
                let obs = Board {
                    frame: &frame,
                    cx: 276,
                    bottom: 693,
                    span: 355,
                }
                .read(Layout::Three);
                if index < 2 {
                    assert_eq!(obs, Observation::Unclear);
                } else {
                    assert!(
                        matches!(obs, Observation::Shuffle(m) if m.path == [2, 0, 1, 3] && m.phase > last),
                        "{obs:?}"
                    );
                    if let Observation::Shuffle(m) = obs {
                        last = m.phase;
                    }
                }
            }
        }
    }

    #[test]
    fn square_motion_distinguishes_cycles_and_simultaneous_swaps() {
        let mut frame = FrameBuffer {
            width: 390,
            height: 460,
            rgba: vec![0; 390 * 460 * 4],
            gray: vec![0; 390 * 460],
        };
        for path in [[1, 3, 0, 2], [2, 3, 0, 1], [3, 1, 2, 0], [0, 2, 1, 3]] {
            for phase in [4, 8, 12] {
                frame.rgba.fill(0);
                for (i, (x, y)) in FOUR.into_iter().enumerate() {
                    let (tx, ty) = FOUR[path[i]];
                    let cx = 195 + x + (tx - x) * phase / 16;
                    let cy = 450 + y + (ty - y) * phase / 16;
                    // A solid oval is deliberately not the classifier's strip mask.
                    for dy in -33..=33 {
                        for dx in -22..=22 {
                            if 9 * dx * dx + 4 * dy * dy <= 66 * 66 {
                                let index = ((cy + dy) * 390 + cx + dx + 4) as usize * 4;
                                frame.rgba[index..index + 3].copy_from_slice(&[221, 130, 128]);
                            }
                        }
                    }
                }
                let board = Board {
                    frame: &frame,
                    cx: 195,
                    bottom: 450,
                    span: 390,
                };
                let obs = board.four_motion();
                assert_eq!(obs.map(|m| m.path), Some(path), "phase={phase}");
                if path == [1, 3, 0, 2] {
                    assert!(obs.is_some_and(|m| i32::from(m.phase).abs_diff(phase) <= 1));
                }
            }
        }
    }

    #[test]
    fn three_hats_require_all_halos_but_allow_shifted_light_bands() {
        let mut frame = FrameBuffer {
            width: 592,
            height: 1280,
            rgba: vec![0; 592 * 1280 * 4],
            gray: vec![0; 592 * 1280],
        };
        let paint =
            |frame: &mut FrameBuffer, x: usize, y: usize, w: usize, h: usize, rgb: [u8; 3]| {
                for row in y..y + h {
                    for col in x..x + w {
                        let i = (row * 592 + col) * 4;
                        frame.rgba[i..i + 3].copy_from_slice(&rgb);
                    }
                }
            };
        let red = [214, 117, 114];
        let white = [243, 234, 216];
        paint(&mut frame, 96, 417, 401, 464, red);
        paint(&mut frame, 106, 427, 381, 116, white);
        paint(&mut frame, 106, 543, 381, 327, [174, 207, 175]);
        for (x, y) in [(296, 595), (216, 736), (372, 736)] {
            paint(&mut frame, x - 24, y - 28, 49, 56, red);
            paint(&mut frame, x - 34, y + 38, 69, 21, white);
        }
        let read = |frame: &FrameBuffer| Board::find(frame).map(|b| b.read(Layout::Three));
        assert_eq!(read(&frame), Some(Observation::Seated));
        let glow = [230, 245, 190];
        paint(&mut frame, 288, 595 - 44, 29, 3, glow);
        paint(&mut frame, 216 - 26, 736 + 68, 53, 3, glow);
        assert_eq!(read(&frame), Some(Observation::Seated));
        paint(&mut frame, 372 - 26, 736 + 75, 53, 3, glow);
        assert_eq!(read(&frame), Some(Observation::Selectable));
        for x in [185, 407] {
            paint(&mut frame, x - 24, 570, 49, 56, red);
        }
        assert_eq!(read(&frame), Some(Observation::Unclear));
    }
}
