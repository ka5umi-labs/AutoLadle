//! Locate a golden wing in the cyan-white pulse left by the flying butterflies.
use super::{
    FrameBuffer,
    roi::{Rect, safe_scene},
};

fn gold([r, g, b, _]: [u8; 4]) -> bool {
    r >= 145 && g >= 145 && r.abs_diff(g) <= 25 && r.saturating_sub(b) >= 95
}

fn art_scale(width: u32, height: u32) -> f64 {
    (f64::from(width) / 522.).min(f64::from(height) / 930.)
}

fn core_size(scale: f64) -> u32 {
    (2. * scale).round().max(1.) as u32
}

pub(super) fn is_click_core(r: Rect, width: u32, height: u32) -> bool {
    r.width == core_size(art_scale(width, height))
        && r.height == r.width
        && safe_scene(width, height).is_some_and(|scene| in_region(r, scene))
}

pub(super) fn in_region(core: Rect, region: Rect) -> bool {
    region.contains(core.x, core.y)
        && region.contains(core.x + core.width - 1, core.y + core.height - 1)
}

/// A short gold run provides the click target. Its neighbourhood must contain
/// both a clipped white highlight and the cyan halo, with only a small wing's
/// worth of gold. All distances are in scaled game-art pixels.
pub fn locate(frame: &FrameBuffer) -> Option<Rect> {
    if !frame.valid() {
        return None;
    }
    let scene = safe_scene(frame.width, frame.height)?;
    let scale = art_scale(frame.width, frame.height);
    let px = |n: u32| (f64::from(n) * scale).round().max(1.) as usize;
    let radius = px(12);
    let core = core_size(scale) as usize;
    let pitch = frame.width as usize;
    let pixels = frame.rgba.as_chunks::<4>().0;
    let left = scene.x as usize;
    let right = left + scene.width as usize;
    let top = scene.y as usize;
    let bottom = top + scene.height as usize;
    let mut best = None;
    let mut best_light = 0;
    for y in top..bottom {
        let row = &pixels[y * pitch..][left..right];
        let mut start = 0;
        while start < row.len() {
            let Some(skip) = row[start..].iter().copied().position(gold) else {
                break;
            };
            start += skip;
            let length = row[start..].iter().take_while(|p| gold(**p)).count();
            let x = left + start + length / 2;
            start += length;
            if !(px(3)..=px(16)).contains(&length) || y + core > bottom {
                continue;
            }
            let x0 = x - core / 2;
            if !(y..y + core).all(|cy| pixels[cy * pitch + x0..][..core].iter().copied().all(gold))
            {
                continue;
            }
            let mut cyan = 0;
            let mut white = 0;
            let mut yellow = 0;
            let x_range = x.saturating_sub(radius).max(left)..(x + radius + 1).min(right);
            for cy in y.saturating_sub(radius).max(top)..(y + radius + 1).min(bottom) {
                for &p @ [r, g, b, _] in &pixels[cy * pitch..][x_range.clone()] {
                    cyan += usize::from(g >= 250 && b >= 250 && g.min(b).saturating_sub(r) >= 22);
                    white += usize::from(r >= 224 && g >= 246 && b >= 246);
                    yellow += usize::from(gold(p));
                }
            }
            let area = (radius * 2 + 1).pow(2);
            if cyan * 100 >= area * 3
                && white * 100 >= area
                && (area / 40..=area / 5).contains(&yellow)
                && cyan > best_light
            {
                best_light = cyan;
                best = Some(Rect {
                    x: x0 as u32,
                    y: y as u32,
                    width: core as u32,
                    height: core as u32,
                });
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(scale: u32, wing: bool, pulse: bool) -> FrameBuffer {
        let px = |n| (n * scale + 500u32) / 1000;
        let (width, height) = (px(522), px(930));
        let mut frame = FrameBuffer {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
            gray: Vec::new(),
        };
        let mut fill = |left, top, right, bottom, rgb: [u8; 3]| {
            for y in px(top)..px(bottom) {
                for x in px(left)..px(right) {
                    let i = (y * width + x) as usize * 4;
                    frame.rgba[i..i + 3].copy_from_slice(&rgb);
                }
            }
        };
        if pulse {
            fill(246, 410, 262, 422, [168, 255, 255]);
            fill(250, 415, 254, 419, [248, 255, 255]);
        }
        if wing {
            fill(255, 421, 264, 426, [175, 178, 20]);
        }
        assert!(frame.refresh_gray());
        frame
    }

    #[test]
    fn wing_with_nearby_pulse_at_each_scale() -> Result<(), String> {
        for scale in [800, 1000, 1025, 1200, 1250] {
            let frame = fixture(scale, true, true);
            let r = locate(&frame).ok_or_else(|| format!("missing butterfly at {scale}"))?;
            for y in r.y..r.y + r.height {
                for x in r.x..r.x + r.width {
                    let i = (y * frame.width + x) as usize * 4;
                    assert_eq!(frame.rgba[i..i + 3], [175, 178, 20]);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn isolated_wing_or_pulse_is_insufficient() {
        assert_eq!(locate(&fixture(1000, true, false)), None);
        assert_eq!(locate(&fixture(1000, false, true)), None);
    }
}
