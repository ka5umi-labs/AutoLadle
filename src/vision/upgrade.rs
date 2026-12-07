//! Colour evidence from an already held upgrade control on the cropped game canvas.
use std::time::{Duration, Instant};

use super::{FrameBuffer, pixel_count, roi::Rect};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecipeAppearance {
    Active,
    Flash,
    Grey,
    Unknown,
}

fn pixels(frame: &FrameBuffer) -> Option<&[[u8; 4]]> {
    let (pixels, tail) = frame.rgba.as_chunks::<4>();
    (tail.is_empty() && Some(pixels.len()) == pixel_count(frame.width, frame.height))
        .then_some(pixels)
}

fn flash([r, g, b, _]: [u8; 4]) -> bool {
    let white = r.min(g).min(b) >= 237 && r.max(g).max(b) - r.min(g).min(b) <= 18;
    let gold = r >= 243 && (188..=250).contains(&g) && g.saturating_sub(b) >= 36;
    white || gold
}

/// Only `Grey` is evidence toward release. An unrecognised colour, bad frame or stale
/// rectangle is inconclusive. `held_bounds` is the original *action* box in game pixels.
pub(crate) fn recipe_appearance(frame: &FrameBuffer, held_bounds: Rect) -> RecipeAppearance {
    let Some(pixels) = pixels(frame) else {
        return RecipeAppearance::Unknown;
    };
    let Some(rect) = held_bounds.to_client(0, frame.width, frame.height) else {
        return RecipeAppearance::Unknown;
    };
    if rect.width < 8 || rect.height < 8 {
        return RecipeAppearance::Unknown;
    }
    let mut teal = 0;
    let mut neutral = 0;
    let mut edge_flash = 0;
    let mut text_flash = 0;
    let (mut grey, mut sum, mut squares) = (0u32, 0, 0);
    // The middle four rows contain white price digits even on a disabled button.
    // Estimate flatness only on the clear fill above/below them, and require more
    // evidence of a flash inside the text than at the edges.
    for row in [1u64, 4, 10, 14, 18, 22, 28, 31] {
        let edge = !(10..=22).contains(&row);
        let y = rect.y + (row * u64::from(rect.height) / 32) as u32;
        for col in 0..8u64 {
            let x = rect.x + ((2 * col + 1) * u64::from(rect.width) / 16) as u32;
            let px @ [r, g, b, _] = pixels[y as usize * frame.width as usize + x as usize];
            if flash(px) {
                if edge {
                    edge_flash += 1;
                } else {
                    text_flash += 1;
                }
            }
            if g >= 143
                && g.saturating_sub(r) >= 32
                && b.saturating_sub(r) >= 22
                && b.saturating_sub(g) <= 5
            {
                teal += 1;
            }
            if r.max(g).max(b) - r.min(g).min(b) <= 10 {
                neutral += 1;
                if edge && (138..=214).contains(&g) {
                    let value = u32::from(g);
                    grey += 1;
                    sum += value;
                    squares += value * value;
                }
            }
        }
    }
    if edge_flash >= 8 || text_flash >= 21 {
        RecipeAppearance::Flash
    } else if teal >= 12 {
        RecipeAppearance::Active
    } else if neutral >= 56
        && edge_flash <= 1
        && grey >= 28
        && squares * grey - sum * sum <= 64 * grey * grey
    {
        // At least 28/32 clear-fill samples are mid-grey, with standard deviation <= 8.
        RecipeAppearance::Grey
    } else {
        RecipeAppearance::Unknown
    }
}

/// Observe the opaque icon and price, plus only the white numeral strokes above
/// the card. Sampling scenery or the neighbouring BONUS animation masks idle holds.
#[derive(Default)]
pub(crate) struct FacilityProgress {
    baseline: Option<([u8; 224 + 144], Instant)>,
}

/// Restrict horizontal samples to one complete row, including on a truncated plane.
fn row_from_bottom<T>(pixels: &[T], width: u32, height: u32, bottom: usize) -> Option<&[T]> {
    let y = (height as usize).checked_sub(1)?.checked_sub(bottom)?;
    let width = width as usize;
    pixels.get(y.checked_mul(width)?..)?.get(..width)
}

fn facility_samples(frame: &FrameBuffer) -> Option<[u8; 224 + 144]> {
    if !frame.valid() {
        return None;
    }
    let (w, h) = (frame.width, frame.height);
    let scale = (f64::from(w) / 522.).min(f64::from(h) / 930.);
    let px = |n: usize| (scale * n as f64) as usize;
    let mut samples = [0; 224 + 144];
    let (body, level) = samples.split_at_mut_checked(224)?;
    for (i, samples) in body.as_chunks_mut::<14>().0.iter_mut().enumerate() {
        let row = row_from_bottom(&frame.gray, w, h, px(116 + i * 3))?;
        for (j, sample) in samples.iter_mut().enumerate() {
            *sample = *row.get(px(24 + j * 3))?;
        }
    }
    let rgba = frame.rgba.as_chunks::<4>().0;
    for (i, samples) in level.as_chunks_mut::<24>().0.iter_mut().enumerate() {
        let row = row_from_bottom(rgba, w, h, px(179 + i * 2))?;
        for (j, sample) in samples.iter_mut().enumerate() {
            let &[r, g, b, _] = row.get(px(43 + j * 2))?;
            let min = r.min(g).min(b);
            if min >= 228 && r.max(g).max(b) - min <= 16 {
                *sample = 255;
            }
        }
    }
    Some(samples)
}

impl FacilityProgress {
    pub(crate) fn stalled(&mut self, frame: &FrameBuffer, now: Instant) -> bool {
        let Some(samples) = facility_samples(frame) else {
            self.baseline = None;
            return false;
        };
        let (baseline, changed) = self.baseline.get_or_insert((samples, now));
        if samples
            .iter()
            .zip(baseline.iter())
            .filter(|(a, b)| a.abs_diff(**b) >= 14)
            .take(3)
            .count()
            == 3
        {
            *baseline = samples;
            *changed = now;
        }
        now.saturating_duration_since(*changed) >= Duration::from_secs(3)
    }
}

fn ivory([r, g, b, _]: [u8; 4]) -> bool {
    r >= 225
        && g >= 216
        && b >= 198
        && (1..=17).contains(&r.saturating_sub(g))
        && (4..=24).contains(&g.saturating_sub(b))
}

/// Sample two strips of the card rim separately from the flash above its price.
/// On client13 the vacated slot contains a white chef hat with a gold BONUS ring.
/// Its spark-coloured pixels alone do not cover two thirds of the central patch.
pub(crate) fn facility_card_or_flash(frame: &FrameBuffer) -> bool {
    let Some(pixels) = pixels(frame) else {
        return false;
    };
    let scale = (f64::from(frame.width) / 522.0).min(f64::from(frame.height) / 930.0);
    let count = |x: f64, bottom: f64, width: f64, height: f64, accept: fn([u8; 4]) -> bool| {
        // 8 x 6 point samples, anchored to the bottom-left at the stock HUD scale.
        let xs: [usize; 8] =
            std::array::from_fn(|col| ((x + (col as f64 + 0.5) * width / 8.0) * scale) as usize);
        let mut n = 0;
        for row in 0..6 {
            let dy = ((bottom + (f64::from(row) + 0.5) * height / 6.0) * scale) as usize;
            let Some(row) = row_from_bottom(pixels, frame.width, frame.height, dy) else {
                return 0;
            };
            for x in xs {
                let Some(&pixel) = row.get(x) else { return 0 };
                n += u32::from(accept(pixel));
            }
        }
        n
    };
    (count(20., 168., 34., 6., ivory) >= 10 && count(20., 109., 34., 5., ivory) >= 22)
        || count(29., 134., 32., 19., flash) >= 32
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use image::{Rgba, RgbaImage, imageops};

    use super::*;

    fn frame(im: RgbaImage) -> FrameBuffer {
        FrameBuffer {
            width: im.width(),
            height: im.height(),
            rgba: im.into_raw(),
            gray: Vec::new(),
        }
    }

    #[test]
    fn grey_needs_flat_neutral_fill_and_white_type_is_not_a_flash() {
        let rect = Rect {
            x: 4,
            y: 3,
            width: 21,
            height: 28,
        };
        let classify = |im| recipe_appearance(&frame(im), rect);
        let solid = |rgb| RgbaImage::from_pixel(32, 36, Rgba(rgb));
        for (colour, expected) in [
            ([144, 228, 209, 255], RecipeAppearance::Active),
            ([186, 186, 186, 255], RecipeAppearance::Grey),
            ([255, 255, 255, 255], RecipeAppearance::Flash),
            ([252, 219, 146, 255], RecipeAppearance::Flash),
            ([117, 139, 101, 255], RecipeAppearance::Unknown),
        ] {
            assert_eq!(classify(solid(colour)), expected);
        }
        let mut mixed = solid([186, 186, 186, 255]);
        for (x, _, pixel) in mixed.enumerate_pixels_mut() {
            if x > 13 {
                *pixel = Rgba([149, 149, 149, 255]);
            }
        }
        assert_eq!(classify(mixed), RecipeAppearance::Unknown);
        let mut text = solid([186, 186, 186, 255]);
        for (x, y, px) in text.enumerate_pixels_mut() {
            if (10..21).contains(&y) && x % 4 == 0 {
                *px = Rgba([255; 4]);
            }
        }
        assert_eq!(classify(text), RecipeAppearance::Grey);
        let mut truncated = frame(solid([186; 4]));
        assert_eq!(
            recipe_appearance(
                &truncated,
                Rect {
                    x: u32::MAX,
                    ..rect
                }
            ),
            RecipeAppearance::Unknown
        );
        truncated.rgba.truncate(12);
        assert_eq!(
            recipe_appearance(&truncated, rect),
            RecipeAppearance::Unknown
        );
        assert!(!facility_card_or_flash(&truncated));
    }

    #[test]
    fn facility_flash_is_local_to_card_interior() {
        for colour in [[251; 4], [251, 215, 108, 255]] {
            for left in [29, 91] {
                let mut canvas = RgbaImage::from_pixel(522, 930, Rgba([112, 149, 91, 255]));
                for y in (930 - 153)..(930 - 134) {
                    for x in left..left + 32 {
                        canvas.put_pixel(x, y, Rgba(colour));
                    }
                }
                assert_eq!(facility_card_or_flash(&frame(canvas)), left == 29);
            }
        }
    }

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn game(path: &Path) -> image::ImageResult<RgbaImage> {
        let raw = image::open(path)?.into_rgba8();
        Ok(imageops::crop_imm(&raw, 0, 55, raw.width(), raw.height() - 55).to_image())
    }

    #[test]
    fn facility_sampling_rejects_invalid_rows_and_resets_on_bad_frames() {
        let plane = [1, 2, 3, 4, 5];
        assert_eq!(row_from_bottom(&plane, 2, 3, 1), Some(&[3, 4][..]));
        assert!(row_from_bottom(&plane, 2, 3, 0).is_none()); // truncated last row
        assert!(row_from_bottom(&plane, 2, 3, usize::MAX).is_none());
        assert!(row_from_bottom(&plane, 2, 0, 0).is_none());

        let now = Instant::now();
        let mut probe = FacilityProgress::default();
        let tiny = FrameBuffer {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            gray: vec![255],
        };
        // Valid one-pixel canvases retain their original scaled sampling behaviour.
        assert!(facility_card_or_flash(&tiny));
        assert!(!probe.stalled(&tiny, now));
        assert!(probe.stalled(&tiny, now + Duration::from_secs(3)));
        for (width, height) in [
            (0, 0),
            (1, 1),
            (1, u32::MAX),
            (u32::MAX, 1),
            (u32::MAX, u32::MAX),
        ] {
            let bad = FrameBuffer {
                width,
                height,
                rgba: vec![255; 3],
                gray: vec![255],
            };
            assert!(!facility_card_or_flash(&bad));
            assert!(!probe.stalled(&bad, now + Duration::from_secs(4)));
        }
        assert!(!probe.stalled(&tiny, now + Duration::from_secs(5)));
    }

    #[test]
    fn facility_probe_keeps_a_flashing_card_and_releases_static_interior() {
        let mut f = frame(RgbaImage::from_pixel(522, 930, Rgba([120, 150, 110, 255])));
        assert!(f.refresh_gray());
        let start = Instant::now();
        let mut probe = FacilityProgress::default();
        for sec in 0..=18 {
            // Flashes inside the card at two-second intervals throughout a long upgrade.
            for y in 780..783 {
                f.gray[y * 522 + 24..y * 522 + 64].fill(if sec % 4 < 2 { 230 } else { 130 });
            }
            assert!(!probe.stalled(&f, start + Duration::from_secs(sec)));
        }
        // A level change alone also restarts the timer while the price stays put.
        f.rgba[(750 * 522 + 43) * 4..(750 * 522 + 64) * 4].fill(255);
        assert!(!probe.stalled(&f, start + Duration::from_secs(20)));
        f.gray[..522 * 700].fill(250);
        assert!(probe.stalled(&f, start + Duration::from_secs(23)));
    }

    #[test]
    fn six_recorded_static_cards_release_after_three_seconds() -> TestResult {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("diagnostics/incidents");
        for time in ["164714", "164852", "164950", "165344", "165657", "170004"] {
            let dir = root.join(format!("20261207-{time}-hold-limit"));
            if !dir.try_exists()? {
                continue;
            }
            let mut probe = FacilityProgress::default();
            let start = Instant::now();
            let events = crate::diagnostics::read_timeline(&dir.join("events.jsonl"))?;
            let mut stopped = false;
            for event in &events {
                let elapsed = event.elapsed_ms - events[0].elapsed_ms;
                let im = image::open(dir.join(event.image.as_ref().ok_or("missing image")?))?;
                let mut f = frame(im.into_rgba8());
                assert!(f.refresh_gray());
                stopped = probe.stalled(&f, start + Duration::from_millis(elapsed));
                assert_eq!(stopped, elapsed >= 3000, "{time} at {elapsed} ms");
            }
            assert!(stopped, "{time}");
        }
        Ok(())
    }

    #[test]
    fn real_card_rim_flash_and_bonus_at_five_scales() -> TestResult {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("captures");
        if !dir.exists() {
            return Ok(());
        }
        for (name, active) in [
            ("client2", true),
            ("client3", true),
            ("client4", true),
            ("client5", true),
            ("client6", true),
            ("client7", true),
            ("client9", true),
            ("client12", true),
            ("client28", true),
            ("client13", false),
            ("client25", false),
            ("client-1796033158252984100", true),
            ("client-1796033161577179200", true),
            ("client-1796033164622445100", true),
            ("client-1796033340492309200", true),
        ] {
            let path = dir.join(format!("{name}.png"));
            if name.contains('-') && !path.exists() {
                continue;
            }
            let im = game(&path)?;
            for scale in [0.8, 1.0, 1.025, 1.2, 1.25] {
                let size = |n| (f64::from(n) * scale).round() as u32;
                let scaled = imageops::resize(
                    &im,
                    size(im.width()),
                    size(im.height()),
                    imageops::FilterType::Triangle,
                );
                assert_eq!(
                    facility_card_or_flash(&frame(scaled)),
                    active,
                    "{name} @ {scale}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn real_recipe_colours_follow_the_original_action_box() -> TestResult {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("captures");
        if !dir.exists() {
            return Ok(());
        }
        for (name, x, y, expected) in [
            ("client18", 373, 750, RecipeAppearance::Active),
            ("client19", 373, 750, RecipeAppearance::Grey),
            (
                "client-1796029206527273800",
                382,
                769,
                RecipeAppearance::Active,
            ),
        ] {
            let path = dir.join(format!("{name}.png"));
            if name.contains('-') && !path.exists() {
                continue;
            }
            let im = game(&path)?;
            for scale in [0.8, 1.0, 1.025, 1.2, 1.25] {
                let size = |n| (f64::from(n) * scale).round() as u32;
                let scaled = imageops::resize(
                    &im,
                    size(im.width()),
                    size(im.height()),
                    imageops::FilterType::Triangle,
                );
                let held = Rect {
                    x: size(x),
                    y: size(y),
                    width: size(21),
                    height: size(28),
                };
                assert_eq!(
                    recipe_appearance(&frame(scaled), held),
                    expected,
                    "{name} @ {scale}"
                );
            }
        }
        Ok(())
    }
}
