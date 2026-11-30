use super::FrameBuffer;

impl FrameBuffer {
    /// Detect a contiguous near-white toolbar *with dark capsule glyphs* and
    /// a transition into several non-white rows. A white sky/splash is not
    /// enough evidence. Measurements depend on row coverage, not OS DPI.
    pub fn chrome_top_px(&self) -> u32 {
        if !self.valid() || self.width < 60 || self.height < 120 {
            return 0;
        }
        let w = self.width as usize;
        let limit = (self.height as usize * 12 / 100).min(self.height as usize - 1);
        let mut glyph_rows = 0;
        let mut first_game_row = 0;
        let mut nonwhite_rows = 0;
        for (y, row) in self.rgba.chunks_exact(w * 4).take(limit + 3).enumerate() {
            let mut white = 0;
            let mut ink = 0;
            for (x, px) in row.as_chunks::<4>().0.iter().enumerate().step_by(2) {
                if px[..3].iter().all(|&v| v >= 242) {
                    white += 1;
                }
                if x >= w * 3 / 4 && px[..3].iter().all(|&v| v < 195) {
                    ink += 1;
                }
            }
            let count = w.div_ceil(2);
            if y < 2 && white * 100 < count * 92 {
                return 0;
            }
            if white * 100 >= count * 58 {
                if nonwhite_rows != 0 {
                    return 0;
                }
                if ink >= 2 {
                    glyph_rows += 1;
                }
            } else {
                if nonwhite_rows == 0 {
                    first_game_row = y;
                }
                nonwhite_rows += 1;
                if nonwhite_rows == 3 {
                    return if (8..=limit).contains(&first_game_row) && glyph_rows >= 2 {
                        first_game_row as u32
                    } else {
                        0
                    };
                }
            }
        }
        0
    }

    /// Convert the raw client capture into game-coordinate space in place. Both
    /// allocations keep their capacity for the next GDI copy. The returned offset
    /// belongs to this frame only, and must be restored exactly once before input.
    pub fn strip_wechat_chrome(&mut self) -> u32 {
        let top = self.chrome_top_px();
        if top != 0 {
            let n = top as usize * self.width as usize;
            self.rgba.copy_within(n * 4.., 0);
            self.rgba.truncate(self.rgba.len() - n * 4);
            self.gray.copy_within(n.., 0);
            self.gray.truncate(self.gray.len() - n);
            self.height -= top;
        }
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(scale: u32, glyphs: bool) -> FrameBuffer {
        let w = 120 * scale;
        let h = 220 * scale;
        let bar = 12 * scale;
        let mut f = FrameBuffer {
            width: w,
            height: h,
            rgba: vec![24; (w * h * 4) as usize],
            gray: Vec::new(),
        };
        f.rgba[..(w * bar * 4) as usize].fill(255);
        if glyphs {
            for y in 4 * scale..8 * scale {
                for x in 98 * scale..104 * scale {
                    let i = ((w * y + x) * 4) as usize;
                    f.rgba[i..i + 3].fill(30);
                }
            }
        }
        assert!(f.refresh_gray());
        f
    }
    #[test]
    fn chrome_requires_transition_and_capsule_and_preserves_buffers() {
        for scale in [1, 2, 3] {
            let mut f = sample(scale, true);
            let p = f.rgba.as_ptr();
            assert_eq!(f.strip_wechat_chrome(), 12 * scale);
            assert_eq!(f.height, 208 * scale);
            assert!(f.valid());
            assert_eq!(f.rgba[0], 24);
            assert_eq!(f.rgba.as_ptr(), p);
            assert_eq!(f.strip_wechat_chrome(), 0);
            assert_eq!(sample(scale, false).chrome_top_px(), 0);
        }
    }
}
