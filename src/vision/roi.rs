//! Projection from a reference client canvas into physical client pixels.
use serde::Deserialize;

/// Half-open client rectangle: right and bottom edges are excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    /// Half-open; subtract only after checking the lower edge (including at u32::MAX).
    pub fn contains(self, x: u32, y: u32) -> bool {
        x >= self.x && y >= self.y && x - self.x < self.width && y - self.y < self.height
    }
    /// From cropped game canvas to raw client pixels. A partial or stale rectangle
    /// is rejected, not clipped onto the chrome or an unrelated control.
    pub fn to_client(self, chrome_top: u32, width: u32, height: u32) -> Option<Self> {
        let y = self.y.checked_add(chrome_top)?;
        (self.width != 0
            && self.height != 0
            && self.x.checked_add(self.width)? <= width
            && y.checked_add(self.height)? <= height)
            .then_some(Self { y, ..self })
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub enum Anchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    BottomCenter,
    TopCenter,
    Center,
    FullNormalized,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roi {
    pub anchor: Anchor,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Roi {
    pub(super) fn valid(self, bw: u32, bh: u32) -> bool {
        let (x, y, w, h) = self.bounds(bw, bh, bw, bh);
        w > 0.
            && h > 0.
            && x >= -1e-8
            && y >= -1e-8
            && x + w <= f64::from(bw) + 1e-8
            && y + h <= f64::from(bh) + 1e-8
    }

    fn bounds(self, bw: u32, bh: u32, width: u32, height: u32) -> (f64, f64, f64, f64) {
        let (cw, ch) = (f64::from(width), f64::from(height));
        let scale = (cw / f64::from(bw)).min(ch / f64::from(bh));
        let (ux, uy) = if matches!(self.anchor, Anchor::FullNormalized) {
            (cw, ch)
        } else {
            (f64::from(bw) * scale, f64::from(bh) * scale)
        };
        let (dx, dy, w, h) = (self.x * ux, self.y * uy, self.width * ux, self.height * uy);
        let x = match self.anchor {
            Anchor::TopRight | Anchor::BottomRight => cw - dx - w,
            Anchor::BottomCenter | Anchor::TopCenter | Anchor::Center => (cw - w) / 2. + dx,
            _ => dx,
        };
        let y = match self.anchor {
            Anchor::BottomLeft | Anchor::BottomRight | Anchor::BottomCenter => ch - dy - h,
            Anchor::Center => (ch - h) / 2. + dy,
            _ => dy,
        };
        (x, y, w, h)
    }

    /// Edge offsets point inward; centered offsets move the rectangle center right/down.
    pub fn project(self, bw: u32, bh: u32, width: u32, height: u32) -> Option<Rect> {
        if bw == 0 || bh == 0 || width == 0 || height == 0 || !self.valid(bw, bh) {
            return None;
        }
        let (x, y, w, h) = self.bounds(bw, bh, width, height);
        let lo_x = x.floor().clamp(0., f64::from(width)) as u32;
        let lo_y = y.floor().clamp(0., f64::from(height)) as u32;
        let hi_x = (x + w).ceil().clamp(0., f64::from(width)) as u32;
        let hi_y = (y + h).ceil().clamp(0., f64::from(height)) as u32;
        (hi_x > lo_x && hi_y > lo_y).then(|| Rect {
            x: lo_x,
            y: lo_y,
            width: hi_x - lo_x,
            height: hi_y - lo_y,
        })
    }
}

/// Common interior of the leftmost bottle/bowl, projected from the bottom edge.
/// The price coin is evidence that the queue is nonempty, never a tap destination.
/// Shared by dispatch, the offline scorer and replay, including legacy manifests.
pub(crate) fn first_dish_slot(width: u32, height: u32) -> Option<Rect> {
    const FIRST: Roi = Roi {
        anchor: Anchor::BottomLeft,
        x: 42. / 522.,
        y: 39. / 930.,
        width: 6. / 522.,
        height: 6. / 930.,
    };
    FIRST.project(522, 930, width, height)
}
/// Window-normalized playable field. Round the input boundary *inwards*, so a
/// rounding pixel retained by an outward-projected search ROI never authorizes
/// pressing on a sidebar. Rendering DPI and game camera zoom do not affect it.
pub(crate) fn safe_scene(width: u32, height: u32) -> Option<Rect> {
    let axis = |extent: u32, lo: u32, hi: u32| {
        let low = (u64::from(extent) * u64::from(lo)).div_ceil(100) as u32;
        let high = (u64::from(extent) * u64::from(hi) / 100) as u32;
        (low < high).then(|| (low, high - low))
    };
    let (x, width) = axis(width, 14, 86)?;
    let (y, height) = axis(height, 16, 82)?;
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}
