//! Client-pixel image data and CPU-only recognition. No platform handles or global caches.
pub mod butterfly;
pub mod cat_play;
mod chrome;
pub mod matcher;
pub mod ocr;
pub mod roi;
pub(crate) mod santa;
pub mod template;
#[cfg(windows)]
pub(crate) mod upgrade;

/// Top-down, tightly packed, unpremultiplied RGBA8 and its matching luma plane.
#[derive(Default, Debug)]
pub struct FrameBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub gray: Vec<u8>,
}

impl FrameBuffer {
    /// Reuses the grayscale allocation. Returns false for an incomplete RGBA plane.
    pub fn refresh_gray(&mut self) -> bool {
        let Some(pixels) = pixel_count(self.width, self.height) else {
            return false;
        };
        if pixels.checked_mul(4) != Some(self.rgba.len()) {
            return false;
        }
        self.gray.resize(pixels, 0);
        for (dst, rgb) in self.gray.iter_mut().zip(self.rgba.as_chunks::<4>().0) {
            *dst = luma(rgb);
        }
        true
    }

    fn valid(&self) -> bool {
        pixel_count(self.width, self.height)
            .is_some_and(|n| n == self.gray.len() && n.checked_mul(4) == Some(self.rgba.len()))
    }
}

fn pixel_count(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)
        .filter(|n| *n != 0)
}

fn luma(rgb: &[u8]) -> u8 {
    ((77 * u32::from(rgb[0]) + 150 * u32::from(rgb[1]) + 29 * u32::from(rgb[2]) + 128) >> 8) as u8
}

/// The blue patterned card can outlive the success toast. Check both side strips
/// before authorizing the state machine's independent backdrop test.
pub(crate) fn gift_card_visible(frame: &FrameBuffer) -> bool {
    if !frame.valid() {
        return false;
    }
    let pixel = |x: usize, y: usize| {
        let col = frame.width as usize * x / 100;
        let row = frame.height as usize * y / 100;
        let offset = (row * frame.width as usize + col) * 4;
        &frame.rgba[offset..][..3]
    };
    [(23, 19, 31), (77, 81, 31), (23, 19, 46), (77, 81, 46)]
        .into_iter()
        .filter(|&(inside, outside, y)| {
            let rgb = pixel(inside, y);
            (83..=119).contains(&rgb[0])
                && (100..=147).contains(&rgb[1])
                && (116..=169).contains(&rgb[2])
                && rgb[2] > rgb[1]
                && rgb[1] > rgb[0]
                && pixel(outside, y).iter().all(|v| *v < 75)
        })
        .count()
        >= 3
}

#[cfg(test)]
mod tests;
