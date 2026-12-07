//! Toy and arrow geometry inside the striped room on the drag page.
use std::time::{Duration, Instant};

use super::{FrameBuffer, roi::Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Debug)]
pub(crate) struct Gesture {
    pub grab: (u32, u32),
    pub bounds: Rect,
    pub axis: Axis,
}

pub(crate) fn gesture(frame: &FrameBuffer) -> Option<Gesture> {
    if !frame.valid() {
        return None;
    }
    let (w, h) = (frame.width, frame.height);
    let pixel = |x: u32, y: u32| &frame.rgba[((y * w + x) as usize) * 4..][..3];
    // The toy sits above the cat. Search a toy-width window for its outlines,
    // excluding the progress bar, ears, card border and stripes.
    let span = (w / 12).max(1) as usize;
    let left = w / 5;
    let mut columns = Vec::new();
    for x in left..w * 4 / 5 {
        let mut count = 0u64;
        let mut sum_y = 0u64;
        for y in h * 395 / 1000..h * 45 / 100 {
            let rgb = pixel(x, y);
            if rgb[0] < 211 && rgb[1] < 172 && rgb[2] < 175 {
                count += 1;
                sum_y += u64::from(y);
            }
        }
        columns.push((count, count * u64::from(x), sum_y));
    }
    let best = columns
        .windows(span)
        .max_by_key(|xs| xs.iter().map(|c| c.0).sum::<u64>())?;
    let count = best.iter().map(|c| c.0).sum::<u64>();
    if count < u64::from(w / 40).max(1) {
        return None;
    }
    let x = (best.iter().map(|c| c.1).sum::<u64>() / count) as u32;
    let y = (best.iter().map(|c| c.2).sum::<u64>() / count) as u32;
    let bounds = Rect {
        x: w / 5,
        y: h * 32 / 100,
        width: w * 3 / 5,
        height: h * 28 / 100,
    };
    if !bounds.contains(x, y) {
        return None;
    }
    let mut horizontal = 0;
    let mut vertical = 0;
    for row in bounds.y..bounds.y + bounds.height {
        for col in bounds.x..bounds.x + bounds.width {
            let (dx, dy) = (x.abs_diff(col), y.abs_diff(row));
            if !(w / 18..=w / 4).contains(&dx.max(dy)) {
                continue;
            }
            let rgb = pixel(col, row);
            if rgb[0] >= 243 && (216..=244).contains(&rgb[1]) && (161..=200).contains(&rgb[2]) {
                if dx >= dy {
                    horizontal += 1;
                } else {
                    vertical += 1;
                }
            }
        }
    }
    let axis = if vertical > horizontal && vertical > w / 40 {
        Axis::Vertical
    } else {
        Axis::Horizontal
    };
    Some(Gesture {
        grab: (x, y),
        bounds,
        axis,
    })
}

pub(crate) const DRAG_LIMIT: Duration = Duration::from_secs(15);

/// Count the cyan fill on an interior row of the progress bar. The empty track
/// is brown. Require the bar colours to account for most of the row so
/// an unreadable bar falls back to the absolute drag limit.
fn progress(frame: &FrameBuffer) -> Option<u32> {
    let (w, h) = (frame.width, frame.height);
    let y = usize::try_from(u64::from(h) * 255 / 1000).ok()?;
    let right = usize::try_from(u64::from(w) * 4 / 5).ok()?;
    if !frame.valid() {
        return None;
    }
    let mut fill = 0;
    let mut track = 0;
    let rgba = frame.rgba.as_chunks::<4>().0;
    let width = w as usize;
    let row = rgba.get(y.checked_mul(width)?..)?.get(..width)?;
    for &[r, g, b, _] in row.get(width / 5..right)? {
        if r.abs_diff(159) <= 18 && g.abs_diff(201) <= 18 && b.abs_diff(212) <= 18 {
            fill += 1;
        } else if r.abs_diff(130) <= 18 && g.abs_diff(89) <= 18 && b.abs_diff(89) <= 18 {
            track += 1;
        }
    }
    (fill + track >= (w / 3).max(1)).then_some(fill)
}

#[derive(Default)]
pub(crate) struct DragProgress {
    best: Option<(u32, Instant)>,
}
impl DragProgress {
    pub(crate) fn stalled(&mut self, frame: &FrameBuffer, now: Instant) -> bool {
        let Some(fill) = progress(frame) else {
            self.best = None;
            return false;
        };
        let (best, changed) = self.best.get_or_insert((fill, now));
        if fill >= best.saturating_add((frame.width / 250).max(1)) {
            *best = fill;
            *changed = now;
        }
        now.saturating_duration_since(*changed) >= Duration::from_secs(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_rejects_extreme_and_truncated_canvases() {
        for (width, height) in [
            (0, 0),
            (0, u32::MAX),
            (u32::MAX, 1),
            (1, u32::MAX),
            (u32::MAX, u32::MAX),
            (2, 1),
            (1, 1),
        ] {
            let frame = FrameBuffer {
                width,
                height,
                rgba: vec![159, 201, 212, 255],
                gray: vec![180],
            };
            assert_eq!(progress(&frame), None, "{width}x{height}");
        }
    }

    #[test]
    fn drag_progress_releases_a_stalled_grab_and_tracks_continuous_fill() {
        let mut f = FrameBuffer {
            width: 500,
            height: 900,
            rgba: vec![255; 500 * 900 * 4],
            gray: vec![255; 500 * 900],
        };
        let mut probe = DragProgress::default();
        let start = Instant::now();
        for sec in 0..=7 {
            for x in 130..370 {
                let i = (229 * 500 + x) * 4;
                let rgb = if x < 130 + sec * 28 {
                    [159, 201, 212]
                } else {
                    [130, 89, 89]
                };
                f.rgba[i..i + 3].copy_from_slice(&rgb);
            }
            assert_eq!(progress(&f), Some((sec * 28) as u32));
            assert!(!probe.stalled(&f, start + Duration::from_secs(sec as u64)));
        }
        assert!(probe.stalled(&f, start + Duration::from_secs(9)));
        f.rgba.fill(255);
        assert!(!probe.stalled(&f, start + Duration::from_secs(10)));
    }

    #[test]
    fn recorded_six_percent_bar_is_readable() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("diagnostics/incidents/20261207-170235-stall/frames/f000000.png");
        if !path.try_exists()? {
            return Ok(());
        }
        let im = image::open(path)?.into_rgba8();
        let mut frame = FrameBuffer {
            width: im.width(),
            height: im.height(),
            rgba: im.into_raw(),
            gray: Vec::new(),
        };
        assert!(frame.refresh_gray());
        assert!(progress(&frame).is_some_and(|fill| (13..=19).contains(&fill)));
        Ok(())
    }
    #[test]
    fn hidden_arrow_defaults_to_horizontal_and_vertical_cluster_changes_axis() {
        let mut f = FrameBuffer {
            width: 200,
            height: 350,
            rgba: vec![255; 200 * 350 * 4],
            gray: vec![255; 200 * 350],
        };
        for y in 144..155 {
            for x in 96..105 {
                f.rgba[(y * 200 + x) * 4..][..3].fill(125);
            }
        }
        assert_eq!(gesture(&f).map(|g| g.axis), Some(Axis::Horizontal));
        for y in 116..127 {
            for x in 96..105 {
                f.rgba[(y * 200 + x) * 4..][..3].copy_from_slice(&[255, 233, 186]);
            }
        }
        assert_eq!(gesture(&f).map(|g| g.axis), Some(Axis::Vertical));
    }
}
