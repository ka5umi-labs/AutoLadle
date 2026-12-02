//! Bounded, single-flight background PNG thumbnail decoder and template folder launcher.
use std::{
    io,
    path::{Path, PathBuf},
    process::Command as ProcessCommand,
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use crate::{
    error::{AppError, Result},
    vision::FrameBuffer,
};
use image::{GenericImageView, ImageReader, Limits};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

#[derive(Clone)]
pub(super) struct PreviewImage {
    pub(super) image: Image,
    pub(super) original: (u32, u32),
    pub(super) thumb_size: (u32, u32),
    pub(super) chrome_top_px: u32,
}

pub(super) struct Thumbnail {
    pub(super) pixels: Vec<u8>,
    pub(super) thumb_size: (u32, u32),
    pub(super) original: (u32, u32),
    pub(super) chrome_top_px: u32,
}

impl Thumbnail {
    pub(super) fn into_preview(self) -> PreviewImage {
        let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            &self.pixels,
            self.thumb_size.0,
            self.thumb_size.1,
        );
        PreviewImage {
            image: Image::from_rgba8(buffer),
            original: self.original,
            thumb_size: self.thumb_size,
            chrome_top_px: self.chrome_top_px,
        }
    }
}

pub(super) fn thumbnail(path: &Path) -> Result<Thumbnail> {
    let mut reader = ImageReader::open(path)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 << 20);
    reader.limits(limits);
    let frame = reader.decode()?;
    let original = frame.dimensions();
    let full_rgba = frame.to_rgba8();
    let mut fb = FrameBuffer {
        width: original.0,
        height: original.1,
        rgba: full_rgba.into_raw(),
        gray: Vec::new(),
    };
    let chrome_top_px = if fb.refresh_gray() {
        fb.chrome_top_px()
    } else {
        0
    };
    let small = frame
        .thumbnail(original.0.min(540), original.1.min(360))
        .into_rgba8();
    let thumb_size = (small.width(), small.height());
    Ok(Thumbnail {
        pixels: small.into_raw(),
        thumb_size,
        original,
        chrome_top_px,
    })
}

pub(super) struct PreviewSnapshot {
    pub(super) has_path: bool,
    pub(super) path_text: String,
    pub(super) loading: bool,
    pub(super) error: bool,
    pub(super) ready: Option<PreviewImage>,
}

#[derive(Default)]
pub(super) struct Samples {
    path: Option<PathBuf>,
    pending: bool,
    inflight: Option<Receiver<Result<Thumbnail>>>,
    preview: Option<PreviewImage>,
    preview_error: bool,
}

impl Samples {
    pub(super) fn captured(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.pending = true;
        self.preview = None;
        self.preview_error = false;
    }

    pub(super) fn snapshot(&self) -> PreviewSnapshot {
        let path_text = self
            .path
            .as_ref()
            .map_or_else(String::new, |p| p.display().to_string());
        let loading = self.path.is_some()
            && self.preview.is_none()
            && !self.preview_error
            && (self.inflight.is_some() || self.pending);
        PreviewSnapshot {
            has_path: self.path.is_some(),
            path_text,
            loading,
            error: self.preview_error,
            ready: self.preview.clone(),
        }
    }

    /// Decode only when the Templates tab is visible, at most one background job at a time.
    /// Rapid hotkey captures supersede any in-flight decode, even for reused filenames.
    pub(super) fn poll(
        &mut self,
        tab_active: bool,
        wake_flag: &Arc<AtomicBool>,
        schedule_wake: fn(&Arc<AtomicBool>),
    ) -> Result<bool> {
        let mut changed = false;
        if let Some(rx) = &self.inflight {
            match rx.try_recv() {
                Ok(result) => {
                    self.inflight = None;
                    changed = true;
                    if !self.pending {
                        self.preview_error = result.is_err();
                        let thumb = result?;
                        self.preview = Some(thumb.into_preview());
                    } else if let Err(err) = result {
                        tracing::warn!(%err, "上次截图预览失败");
                    }
                }
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => {
                    self.inflight = None;
                    self.preview_error = true;
                    return Err(AppError::Ui("缩略图线程意外退出".into()));
                }
            }
        }
        if tab_active
            && self.pending
            && self.inflight.is_none()
            && let Some(path) = self.path.clone()
        {
            self.pending = false;
            let (tx, rx) = mpsc::sync_channel(1);
            let flag = Arc::clone(wake_flag);
            match thread::Builder::new()
                .name("capture-preview".into())
                .spawn(move || {
                    let result = thumbnail(&path);
                    if tx.send(result).is_err() {
                        tracing::warn!("缩略图接收端已关闭");
                    }
                    schedule_wake(&flag);
                }) {
                Ok(_job) => {
                    self.inflight = Some(rx);
                    changed = true;
                }
                Err(err) => {
                    self.preview_error = true;
                    return Err(err.into());
                }
            }
        }
        Ok(changed)
    }
}

pub(super) fn open_directory(path: &Path) -> io::Result<()> {
    let folder = path.canonicalize()?;
    if !folder.is_dir() {
        return Err(io::Error::other("指定的位置不是目录"));
    }
    let _child = ProcessCommand::new("explorer.exe").arg(folder).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_preserves_source_dimensions_and_limits_texture_size() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("capture.png");
        image::RgbImage::new(720, 1280).save(&path)?;
        let thumb = thumbnail(&path)?;
        assert_eq!(thumb.original, (720, 1280));
        assert_eq!(thumb.thumb_size, (203, 360));
        assert_eq!(thumb.pixels.len(), 203 * 360 * 4);
        assert_eq!(thumb.chrome_top_px, 0);
        Ok(())
    }

    #[test]
    fn preview_detects_wechat_chrome_top_bar() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("wechat.png");
        let mut img = image::RgbaImage::from_pixel(120, 220, image::Rgba([24, 24, 24, 255]));
        for y in 0..12 {
            for x in 0..120 {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        for y in 4..8 {
            for x in 98..104 {
                img.put_pixel(x, y, image::Rgba([30, 30, 30, 255]));
            }
        }
        img.save(&path)?;
        let thumb = thumbnail(&path)?;
        assert_eq!(thumb.original, (120, 220));
        assert_eq!(thumb.chrome_top_px, 12);
        Ok(())
    }

    #[test]
    fn invalid_preview_returns_error() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("broken.png");
        std::fs::write(&path, b"not a PNG")?;
        assert!(thumbnail(&path).is_err());
        Ok(())
    }
}
