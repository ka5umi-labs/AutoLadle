//! Reusable top-down BGRA DIB. GDI resources stay on the capture thread.
use super::{
    api, fail,
    window::{WindowInfo, checked_hwnd, geometry},
};
use crate::{error::Result, vision::FrameBuffer};
use std::{
    ptr::{self, NonNull},
    slice,
};
use windows::Win32::{
    Graphics::Gdi::*,
    Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
    UI::WindowsAndMessaging::{
        GetSystemMetrics, PW_RENDERFULLCONTENT, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    },
};

#[derive(Debug)]
struct MemDc(HDC);
impl Drop for MemDc {
    fn drop(&mut self) {
        // SAFETY: this wrapper uniquely owns a CreateCompatibleDC result.
        if !unsafe { DeleteDC(self.0) }.as_bool() {
            tracing::warn!("DeleteDC failed");
        }
    }
}
#[derive(Debug)]
struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: Dib destroys its DC (first field) before this bitmap is deleted.
        if !unsafe { DeleteObject(self.0.into()) }.as_bool() {
            tracing::warn!("DeleteObject(bitmap) failed");
        }
    }
}
#[derive(Debug)]
struct Dib {
    dc: MemDc,
    _bitmap: Bitmap,
    bits: NonNull<u8>,
    width: i32,
    height: i32,
    bytes: usize,
}
impl Dib {
    fn new(width: i32, height: i32) -> Result<Self> {
        // Bound both GDI and Rust allocations; reject corrupt/zero-sized geometry.
        let bytes = (i64::from(width) * i64::from(height))
            .checked_mul(4)
            .filter(|n| width > 0 && height > 0 && (1..=256 * 1024 * 1024).contains(n))
            .ok_or_else(|| fail("Invalid or oversized capture surface"))?
            as usize;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: fixed-size valid BITMAPINFO, writable out-pointer, private DC.
        // The returned bits are owned by the HBITMAP and never escape this object.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(fail("CreateCompatibleDC failed"));
            }
            let dc = MemDc(dc);
            let mut raw = ptr::null_mut();
            let bitmap = Bitmap(
                CreateDIBSection(Some(dc.0), &info, DIB_RGB_COLORS, &mut raw, None, 0)
                    .map_err(|e| api("CreateDIBSection", &e))?,
            );
            let bits = NonNull::new(raw.cast()).ok_or_else(|| fail("DIB has no pixel storage"))?;
            if SelectObject(dc.0, bitmap.0.into()).is_invalid() {
                return Err(fail("SelectObject failed"));
            }
            Ok(Self {
                dc,
                _bitmap: bitmap,
                bits,
                width,
                height,
                bytes,
            })
        }
    }
    fn copy_client(&self, x: i32, y: i32, w: u32, h: u32, frame: &mut FrameBuffer) -> Result<bool> {
        if x < 0
            || y < 0
            || w == 0
            || h == 0
            || i64::from(x) + i64::from(w) > i64::from(self.width)
            || i64::from(y) + i64::from(h) > i64::from(self.height)
        {
            return Err(fail("Client outside capture surface"));
        }
        // SAFETY: flush this thread's GDI writes before reading the mapped pixels.
        // bytes was checked at creation and the live top-down 32bpp DIB has no row padding.
        let data = unsafe {
            if !GdiFlush().as_bool() {
                return Err(fail("GdiFlush failed"));
            }
            slice::from_raw_parts(self.bits.as_ptr(), self.bytes)
        };
        let stride = self.width as usize * 4;
        let width = w as usize;
        let n = width * h as usize;
        if frame.rgba.len() != n * 4 || frame.gray.len() != n {
            frame
                .rgba
                .try_reserve((n * 4).saturating_sub(frame.rgba.len()))
                .map_err(|e| fail(format_args!("RGBA allocation: {e}")))?;
            frame
                .gray
                .try_reserve(n.saturating_sub(frame.gray.len()))
                .map_err(|e| fail(format_args!("Gray allocation: {e}")))?;
            frame.rgba.resize(n * 4, 0);
            frame.gray.resize(n, 0);
        }
        frame.width = w;
        frame.height = h;
        // Some GPU-backed windows return a successful, completely white GDI
        // placeholder, not black. Neither solid extreme is a usable game frame.
        let mut nonblack = 0;
        let mut nonwhite = 0;
        for (row, (rgba, gray)) in frame
            .rgba
            .chunks_exact_mut(width * 4)
            .zip(frame.gray.chunks_exact_mut(width))
            .enumerate()
        {
            let at = (row + y as usize) * stride + x as usize * 4;
            for ((bgra, out), luma) in data[at..at + width * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .zip(rgba.as_chunks_mut::<4>().0)
                .zip(gray)
            {
                let (b, g, r) = (bgra[0], bgra[1], bgra[2]);
                nonblack |= b | g | r;
                nonwhite |= !b | !g | !r;
                out.copy_from_slice(&[r, g, b, 255]);
                *luma =
                    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8) as u8;
            }
        }
        Ok(nonblack != 0 && nonwhite != 0)
    }
}
struct ScreenDc(HDC);
impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: paired with GetDC(None) on this same thread.
        if unsafe { ReleaseDC(None, self.0) } == 0 {
            tracing::warn!("ReleaseDC(screen) failed");
        }
    }
}

#[derive(Debug, Default)]
pub struct FrameCapturer {
    dib: Option<Dib>,
    frame: FrameBuffer,
}
impl FrameCapturer {
    /// The capture command keeps the full client for diagnostics. Only automation
    /// normalizes the canvas, before preparing the scale bank or computing ROIs.
    pub fn capture_game(&mut self, window: &WindowInfo) -> Result<(u32, &FrameBuffer)> {
        self.capture(window)?;
        let top = self.frame.strip_wechat_chrome();
        Ok((top, &self.frame))
    }
    pub fn capture(&mut self, window: &WindowInfo) -> Result<&FrameBuffer> {
        let hwnd = checked_hwnd(window, false)?;
        let (r, p, w, h) = geometry(hwnd)?;
        if (w, h) != (window.client_width, window.client_height) {
            return Err(crate::error::AppError::CaptureGeometryChanged);
        }
        let width = r
            .right
            .checked_sub(r.left)
            .ok_or_else(|| fail("Invalid window width"))?;
        let height = r
            .bottom
            .checked_sub(r.top)
            .ok_or_else(|| fail("Invalid window height"))?;
        let x =
            p.x.checked_sub(r.left)
                .ok_or_else(|| fail("Invalid client offset"))?;
        let y =
            p.y.checked_sub(r.top)
                .ok_or_else(|| fail("Invalid client offset"))?;
        if self
            .dib
            .as_ref()
            .is_none_or(|d| (d.width, d.height) != (width, height))
        {
            self.dib = Some(Dib::new(width, height)?);
        }
        let d = self
            .dib
            .as_ref()
            .ok_or_else(|| fail("Missing capture surface"))?;
        // SAFETY: both calls target our live appropriately-sized DC. Clear stale
        // pixels first: some renderers return success without painting any pixels.
        let printed = unsafe {
            PatBlt(d.dc.0, 0, 0, width, height, BLACKNESS)
                .ok()
                .map_err(|e| api("PatBlt", &e))?;
            PrintWindow(hwnd, d.dc.0, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool()
        };
        if !printed || !d.copy_client(x, y, w, h, &mut self.frame)? {
            tracing::warn!(
                printed,
                "PrintWindow failed or returned a black/white placeholder; checking foreground screen fallback"
            );
            checked_hwnd(window, true)?;
            if geometry(hwnd)? != (r, p, w, h) {
                return Err(crate::error::AppError::CaptureGeometryChanged);
            }
            // SAFETY: all handles are local and valid. Never read outside the
            // virtual desktop (BitBlt can leave out-of-bounds pixels unchanged).
            unsafe {
                let sx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let sy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                if p.x < sx
                    || p.y < sy
                    || i64::from(p.x) + i64::from(w)
                        > i64::from(sx) + i64::from(GetSystemMetrics(SM_CXVIRTUALSCREEN))
                    || i64::from(p.y) + i64::from(h)
                        > i64::from(sy) + i64::from(GetSystemMetrics(SM_CYVIRTUALSCREEN))
                {
                    return Err(fail("Client extends outside virtual desktop"));
                }
                let dc = GetDC(None);
                if dc.is_invalid() {
                    return Err(fail("GetDC(screen) failed"));
                }
                let screen = ScreenDc(dc);
                BitBlt(
                    d.dc.0,
                    0,
                    0,
                    w as i32,
                    h as i32,
                    Some(screen.0),
                    p.x,
                    p.y,
                    SRCCOPY,
                )
                .map_err(|e| api("BitBlt", &e))?;
            }
            if !d.copy_client(0, 0, w, h, &mut self.frame)? {
                return Err(fail("Foreground capture is also blank"));
            }
            checked_hwnd(window, true)?;
        }
        if geometry(hwnd)? != (r, p, w, h) {
            return Err(crate::error::AppError::CaptureGeometryChanged);
        }
        Ok(&self.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dib_client_crop_channels_black_and_reuse() -> Result<()> {
        let dib = Dib::new(5, 4)?;
        let mut frame = FrameBuffer::default();
        // SAFETY: live 5x4 private DIB with no pending GDI writes. Write two
        // distinct pixels inside a 2x2 crop plus a bright pixel in its border.
        unsafe {
            let bytes = slice::from_raw_parts_mut(dib.bits.as_ptr(), dib.bytes);
            bytes.fill(0);
            bytes[..4].copy_from_slice(&[255, 255, 255, 255]);
            bytes[24..28].copy_from_slice(&[3, 2, 1, 0]);
            bytes[48..52].copy_from_slice(&[10, 20, 30, 0]);
        }
        assert!(dib.copy_client(1, 1, 2, 2, &mut frame)?);
        assert_eq!(
            frame.rgba,
            [1, 2, 3, 255, 0, 0, 0, 255, 0, 0, 0, 255, 30, 20, 10, 255]
        );
        assert_eq!(frame.gray, [2, 0, 0, 22]);
        let allocated = (frame.rgba.as_ptr(), frame.gray.as_ptr());
        assert!(!dib.copy_client(3, 2, 2, 2, &mut frame)?);
        assert_eq!(allocated, (frame.rgba.as_ptr(), frame.gray.as_ptr()));
        assert!(dib.copy_client(4, 1, 2, 2, &mut frame).is_err());
        // SAFETY: the DIB is private to this test and no pending GDI calls use it.
        unsafe {
            slice::from_raw_parts_mut(dib.bits.as_ptr(), dib.bytes).fill(255);
        }
        assert!(!dib.copy_client(0, 0, 5, 4, &mut frame)?);
        Ok(())
    }
}
