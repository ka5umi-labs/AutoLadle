//! Local title recognition. Rectangles use game-canvas coordinates after chrome removal.
use super::{FrameBuffer, roi::Rect};
use crate::error::Result;

pub trait TextRecognizer {
    fn is_available(&self) -> bool;
    fn recognize_region(&mut self, frame: &FrameBuffer, roi: Rect) -> Result<Option<String>>;
}
#[derive(Debug, Default)]
pub struct NoopTextRecognizer;
impl TextRecognizer for NoopTextRecognizer {
    fn is_available(&self) -> bool {
        false
    }
    fn recognize_region(&mut self, _frame: &FrameBuffer, _roi: Rect) -> Result<Option<String>> {
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Title {
    Reward,
    Jar,
    Travel,
    Invite,
    CoinBox,
    CoinInstruction,
}
impl Title {
    // The in-scene jar offer sits below and to the right of the centered reward card.
    // Position selects the crop only. Recognition of an owner is still mandatory.
    pub(crate) fn for_reward(frame: &FrameBuffer, button: Rect, jar_context: bool) -> Self {
        let center_x = u64::from(button.x) + u64::from(button.width) / 2;
        let center_y = u64::from(button.y) + u64::from(button.height) / 2;
        let w = u64::from(frame.width);
        let h = u64::from(frame.height);
        if jar_context
            || ((52 * w..=67 * w).contains(&(100 * center_x))
                && (63 * h..=70 * h).contains(&(100 * center_y)))
        {
            Self::Jar
        } else {
            Self::Reward
        }
    }

    pub fn region(self, frame: &FrameBuffer) -> Rect {
        let (x, y, w, h) = match self {
            Self::Reward => (25, 30, 50, 18),
            Self::Jar => (33, 57, 48, 7),
            Self::Travel => (27, 10, 46, 8),
            Self::CoinBox => (26, 22, 48, 6),
            Self::CoinInstruction => (30, 64, 40, 5),
            Self::Invite => (26, 10, 48, 9),
        };
        let scale = |size: u32, p: u32| (u64::from(size) * u64::from(p) / 100) as u32;
        Rect {
            x: scale(frame.width, x),
            y: scale(frame.height, y),
            width: scale(frame.width, w),
            height: scale(frame.height, h),
        }
    }
}
pub fn normalize(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}
pub fn travel_title(text: &str) -> bool {
    text.contains("旅行") || text.contains("蓝天")
}
pub fn coin_box_title(text: &str) -> bool {
    text.contains("出现金币箱子")
}
pub fn coin_instruction(text: &str) -> bool {
    text.contains("点击金币按钮")
}
pub fn invite_title(text: &str) -> bool {
    text.contains("邀请")
}
pub fn reward_owner(text: &str) -> Option<(&'static str, &'static str)> {
    let candidates = [
        (
            "snail_reward_marker",
            "event_snail",
            &["蜗牛", "要不要看点什么", "要不要看看点什么"][..],
        ),
        ("jar_reward_marker", "jar_fairy", &["罐子", "精灵"]),
        ("frog_reward_marker", "frog_prince", &["青蛙", "王子"]),
        ("offline_reward_marker", "offline_reward", &["离线"]),
    ];
    let mut owners = candidates
        .iter()
        .filter(|(_, _, keys)| keys.iter().any(|key| text.contains(key)));
    let &(marker, entry, _) = owners.next()?;
    owners.next().is_none().then_some((marker, entry))
}

#[cfg(any(windows, test))]
#[derive(Debug)]
pub(crate) struct CachedText<R> {
    create: fn() -> R,
    recognizer: Option<R>,
    used: bool,
    key: Option<Rect>,
    pixels: Vec<u8>,
    text: Option<String>,
}
#[cfg(any(windows, test))]
impl<R: TextRecognizer> CachedText<R> {
    pub(crate) fn new(create: fn() -> R) -> Self {
        Self {
            create,
            recognizer: None,
            used: false,
            key: None,
            pixels: Vec::new(),
            text: None,
        }
    }
    /// Keep the language model for consecutive changing titles. The first idle
    /// observation releases it while preserving both cached hits and misses.
    pub(crate) fn finish_frame(&mut self) {
        if !std::mem::take(&mut self.used)
            && self
                .recognizer
                .as_ref()
                .is_some_and(TextRecognizer::is_available)
        {
            self.recognizer = None;
        }
    }
    pub(crate) fn read(&mut self, frame: &FrameBuffer, roi: Rect) -> Result<Option<String>> {
        if !frame.valid() || roi.to_client(0, frame.width, frame.height).is_none() {
            return Ok(None);
        }
        let rows = || {
            frame
                .gray
                .chunks_exact(frame.width as usize)
                .skip(roi.y as usize)
                .take(roi.height as usize)
                .map(|row| &row[roi.x as usize..(roi.x + roi.width) as usize])
        };
        if self.key != Some(roi) || !rows().eq(self.pixels.chunks_exact(roi.width as usize)) {
            let recognizer = self.recognizer.get_or_insert_with(self.create);
            if !recognizer.is_available() {
                return Ok(None);
            }
            self.used = true;
            let text = recognizer.recognize_region(frame, roi)?;
            self.text = text;
            self.key = Some(roi);
            self.pixels.clear();
            for row in rows() {
                self.pixels.extend_from_slice(row);
            }
        }
        Ok(self.text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_cache_only_repeats_recognition_for_changed_title_pixels() -> Result<()> {
        #[derive(Default)]
        struct Reader(u32);
        impl TextRecognizer for Reader {
            fn is_available(&self) -> bool {
                true
            }
            fn recognize_region(
                &mut self,
                _frame: &FrameBuffer,
                _roi: Rect,
            ) -> Result<Option<String>> {
                self.0 += 1;
                Ok(Some(self.0.to_string()))
            }
        }
        let mut cache = CachedText::new(Reader::default);
        let mut f = FrameBuffer {
            width: 16,
            height: 16,
            gray: vec![0; 256],
            rgba: vec![0; 1024],
        };
        let r = Rect {
            x: 2,
            y: 3,
            width: 5,
            height: 6,
        };
        assert_eq!(cache.read(&f, r)?.as_deref(), Some("1"));
        f.gray[0] = 1;
        assert_eq!(cache.read(&f, r)?.as_deref(), Some("1"));
        f.gray[3 * 16 + 2] = 1;
        assert_eq!(cache.read(&f, r)?.as_deref(), Some("2"));
        assert_eq!(cache.read(&f, Rect { x: 3, ..r })?.as_deref(), Some("3"));
        cache.finish_frame();
        cache.finish_frame();
        assert!(cache.recognizer.is_none());
        assert_eq!(cache.read(&f, Rect { x: 3, ..r })?.as_deref(), Some("3"));
        assert!(cache.recognizer.is_none());
        Ok(())
    }
}
