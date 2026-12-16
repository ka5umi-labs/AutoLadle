//! The candy is only visible before the shuffle. Read the fixed *slots*, not
//! connected components: two identical hats completely overlap during a swap.
use super::{FrameBuffer, roi::Rect};

// Coordinates on the 592x1280 reference, relative to the red frame's bottom
// center. The rails are 390 pixels apart. Never stretch to the window height.
const SLOTS: [(i32, i32); 3] = [(0, -280), (-80, -139), (76, -139)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Observation {
    Reveal(usize),
    Seated,
    Swap(usize, usize),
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
        [-155, 155]
            .into_iter()
            .all(|x| {
                cream(board.at(x, -420)) && cream(board.at(x, -367)) && green(board.at(x, -277))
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
    pub(crate) fn target(&self, slot: usize) -> Rect {
        let (x, y) = SLOTS[slot];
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
    fn revealed(&self, x: i32, y: i32) -> bool {
        // Tilted cap above the slot, candy stick between two exposed strips of felt.
        self.crown(x + 27, y - 67) > 45
            && [-32, 32]
                .into_iter()
                .all(|dx| green(self.at(x + dx, y + 10)))
            && (-6..=6).any(|dx| cream(self.at(x + dx, y + 44)))
    }
    fn halo(&self, x: i32, y: i32) -> bool {
        (-3..=3)
            .filter(|i| {
                let [r, g, b] = self.at(x + i * 8, y + 76);
                r >= 203 && g >= 221 && g - b >= 17 && g - r < 30
            })
            .count()
            >= 4
    }
    pub(crate) fn read(&self) -> Observation {
        let scores = SLOTS.map(|(x, y)| self.crown(x, y));
        let seated = SLOTS.map(|(x, y)| {
            [0, 10, 20]
                .into_iter()
                .filter(|dx| cream(self.at(x + dx, y + 48)))
                .count()
                >= 2
        });
        if scores.iter().all(|&n| n >= 65) && seated.iter().all(|&s| s) {
            // Do not accept extra crowns outside the three confirmed positions.
            let extra = (-160..=160)
                .step_by(16)
                .flat_map(|x| (-310..=-50).step_by(16).map(move |y| (x, y)))
                .filter(|&(x, y)| {
                    SLOTS
                        .iter()
                        .all(|&(a, b)| (x - a).abs() > 51 || (y - b).abs() > 55)
                        && red(self.at(x, y))
                })
                .count();
            if extra > 3 {
                return Observation::Unclear;
            }
            return if SLOTS.into_iter().all(|(x, y)| self.halo(x, y)) {
                Observation::Selectable
            } else {
                Observation::Seated
            };
        }
        for (i, (x, y)) in SLOTS.into_iter().enumerate() {
            if scores[i] < 37
                && (0..3).all(|j| j == i || (scores[j] >= 65 && seated[j]))
                && self.revealed(x, y)
            {
                return Observation::Reveal(i);
            }
        }
        for (a, b, c) in [(0, 1, 2), (0, 2, 1), (1, 2, 0)] {
            if scores[a] < 55 && scores[b] < 55 && scores[c] >= 65 && seated[c] {
                let (ax, ay) = SLOTS[a];
                let (bx, by) = SLOTS[b];
                // Fast swaps may straddle the capture instant: accept either
                // side of the midpoint, not just the exact overlap frame.
                if (2..=4).any(|k| self.crown(ax + (bx - ax) * k / 6, ay + (by - ay) * k / 6) > 15)
                {
                    return Observation::Swap(a, b);
                }
            }
        }
        Observation::Unclear
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_red_hats_block_selection_even_when_the_three_slots_glow() {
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
            paint(&mut frame, x - 34, y + 70, 69, 12, [230, 245, 190]);
        }
        assert_eq!(
            Board::find(&frame).map(|b| b.read()),
            Some(Observation::Selectable)
        );
        for x in [185, 407] {
            paint(&mut frame, x - 24, 570, 49, 56, red);
        }
        assert_eq!(
            Board::find(&frame).map(|b| b.read()),
            Some(Observation::Unclear)
        );
    }
}
