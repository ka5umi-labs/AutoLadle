//! Thread-affine WinRT engine. Construction, recognition and release all run on the worker.
#[cfg(windows)]
mod native {
    use crate::{
        error::Result,
        vision::{
            FrameBuffer,
            ocr::{TextRecognizer, normalize},
            roi::Rect,
        },
    };
    use windows::{
        Globalization::Language,
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
        core::HSTRING,
    };
    // windows-core 0.61 activates WinRT factories in the caller's apartment and
    // acquires an implicit MTA on CO_E_NOTINITIALIZED. Its agile factory cache
    // lives for the process lifetime, including across worker restarts.
    #[derive(Debug, Default)]
    pub struct WindowsOcr {
        engine: Option<OcrEngine>,
    }
    impl WindowsOcr {
        fn from_tags(tags: &[&str]) -> Self {
            for tag in tags {
                if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(*tag))
                    && OcrEngine::IsLanguageSupported(&lang) == Ok(true)
                    && let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang)
                {
                    return Self {
                        engine: Some(engine),
                    };
                }
            }
            Self::default()
        }
        pub fn try_chinese() -> Self {
            Self::from_tags(&["zh-Hans-CN", "zh-Hans", "zh-CN"])
        }
        pub fn for_language_tag(tag: &str) -> Self {
            Self::from_tags(&[tag])
        }
    }
    impl TextRecognizer for WindowsOcr {
        fn is_available(&self) -> bool {
            self.engine.is_some()
        }
        fn recognize_region(&mut self, frame: &FrameBuffer, roi: Rect) -> Result<Option<String>> {
            let Some(engine) = &self.engine else {
                return Ok(None);
            };
            if roi.to_client(0, frame.width, frame.height).is_none()
                || (frame.width as usize).checked_mul(frame.height as usize)
                    != Some(frame.gray.len())
            {
                return Ok(None);
            }
            let small = roi.height < 180 || roi.width < 160;
            let scale = if small { 2 } else { 1 };
            let pad = if small { 6 } else { 0 };
            let max = OcrEngine::MaxImageDimension().unwrap_or(0);
            if roi.width.max(roi.height) > max.saturating_sub(2 * pad) / scale {
                return Ok(None);
            }
            let (w, h) = (roi.width * scale + 2 * pad, roi.height * scale + 2 * pad);
            let mut pixels = vec![230; (w * h) as usize];
            for y in pad..h - pad {
                let start =
                    ((y - pad) / scale + roi.y) as usize * frame.width as usize + roi.x as usize;
                for (x, p) in pixels[(y * w + pad) as usize..((y + 1) * w - pad) as usize]
                    .iter_mut()
                    .enumerate()
                {
                    *p = frame.gray[start + x / scale as usize];
                }
            }
            let read = || -> windows::core::Result<String> {
                let writer = DataWriter::new()?;
                writer.WriteBytes(&pixels)?;
                let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
                    &writer.DetachBuffer()?,
                    BitmapPixelFormat::Gray8,
                    w as i32,
                    h as i32,
                )?;
                let result = engine.RecognizeAsync(&bitmap)?.get()?;
                Ok(normalize(&result.Text()?.to_string_lossy()))
            };
            let text = read().map_err(|e| super::super::api("Windows.Media.Ocr", &e))?;
            Ok((!text.is_empty()).then_some(text))
        }
    }
}
#[cfg(not(windows))]
pub use crate::vision::ocr::NoopTextRecognizer as WindowsOcr;
#[cfg(windows)]
pub use native::WindowsOcr;
#[cfg(not(windows))]
impl WindowsOcr {
    pub fn try_chinese() -> Self {
        Self
    }
    pub fn for_language_tag(_tag: &str) -> Self {
        Self
    }
}
