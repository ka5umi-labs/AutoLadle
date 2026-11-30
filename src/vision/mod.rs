//! Client-pixel image data and CPU-only recognition. No platform handles or global caches.
mod chrome;
pub mod matcher;
pub mod roi;
pub mod template;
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

#[cfg(test)]
mod tests;
