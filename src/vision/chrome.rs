use super::FrameBuffer;

impl FrameBuffer {
    /// Look for the capsule ink, then the blank lower margin of the toolbar.
    /// Snow is often almost white, but unlike the margin is tinted or textured.
    pub fn chrome_top_px(&self) -> u32 {
        if !self.valid() || self.width < 60 || self.height < 120 {
            return 0;
        }
        let w = self.width as usize;
        let limit = (self.height as usize * 12 / 100).min(self.height as usize - 1);
        let mut glyph_rows = 0;
        let mut margin = 0;
        let mut edge = None;
        let mut changed = 0;
        let count = w.div_ceil(2);
        for (y, row) in self.rgba.chunks_exact(w * 4).take(limit + 5).enumerate() {
            let mut white = 0;
            let mut plain = 0;
            let mut ink = 0;
            for (x, px) in row.as_chunks::<4>().0.iter().enumerate().step_by(2) {
                if px[..3].iter().all(|&v| v >= 242) {
                    white += 1;
                    // A nearly white blue sky still has unequal channels.
                    plain += usize::from(px[0] == px[1] && px[1] == px[2] && px[0] >= 253);
                }
                if x >= w * 3 / 4 && px[..3].iter().all(|&v| v < 195) {
                    ink += 1;
                }
            }
            if y < 2 && white * 100 < count * 92 {
                return 0;
            }
            let textured = plain * 100 < count * 98;
            if edge.is_none()
                && glyph_rows >= 2
                && margin >= 2
                && textured
                && (8..=limit).contains(&y)
            {
                edge = Some(y);
                changed = 0;
            }
            // Keep the first changed row even across isolated white snow lines.
            // A thin capsule border followed by blank padding is not the edge.
            if let Some(start) = edge {
                changed += usize::from(textured);
                if y == start + 4 {
                    if changed >= 3 {
                        return start as u32;
                    }
                    edge = None;
                }
            } else if white * 100 < count * 58 {
                return 0;
            }
            if plain == count {
                margin += 1;
            } else {
                margin = 0;
            }
            if edge.is_none() && ink >= 2 {
                glyph_rows += 1;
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

    #[test]
    fn snowy_rows_and_flakes_do_not_move_the_edge() {
        for scale in [1, 2, 3] {
            let mut f = sample(scale, true);
            let bar = 12 * scale;
            for y in bar..bar + 12 {
                for x in 0..f.width {
                    let i = ((y * f.width + x) * 4) as usize;
                    let rgb = if y == bar + 1 || x % 5 == 0 {
                        [255; 3]
                    } else if y == bar + 2 {
                        [228, 242, 252]
                    } else {
                        [253, 254, 255]
                    };
                    f.rgba[i..i + 3].copy_from_slice(&rgb);
                }
            }
            assert!(f.refresh_gray());
            assert_eq!(f.strip_wechat_chrome(), bar);
            assert_eq!(f.chrome_top_px(), 0);
            f.rgba.fill(255);
            assert!(f.refresh_gray());
            assert_eq!(f.chrome_top_px(), 0);
        }
    }
}
