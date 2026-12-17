use super::{
    FrameBuffer,
    roi::{Anchor, Rect, Roi},
    template::TemplateCache,
};
use crate::config::Templates;
use image::{
    GrayImage, Luma,
    imageops::{FilterType, resize},
};
use std::{error::Error, fmt::Write, fs};
use tempfile::TempDir;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

#[test]
fn half_plane_padding_is_clean_after_shrinking_the_roi() {
    let f = frame(24, 20);
    let mut used = vec![255; 480];
    for (width, height) in [(21, 17), (16, 14), (1, 1)] {
        let r = Rect {
            x: 1,
            y: 1,
            width,
            height,
        };
        let mut fresh = Vec::new();
        super::matcher::downsample(&f, r, &mut used);
        super::matcher::downsample(&f, r, &mut fresh);
        assert_eq!(used, fresh);
    }
}

fn patch() -> GrayImage {
    GrayImage::from_fn(24, 20, |x, y| {
        Luma([((x * 17 + y * 41 + x * y * 13) % 181 + 12) as u8])
    })
}
fn fixture(calibration_enabled: bool) -> TestResult<(TempDir, Templates)> {
    let temp = TempDir::new()?;
    let manifest_path = temp.path().join("manifest.toml");
    let override_dir = temp.path().join("override");
    fs::create_dir(&override_dir)?;
    fs::write(
        &manifest_path,
        r#"base_width=128
base_height=96
[[templates]]
id="ad_marker"
file="ad_marker.png"
threshold=0.995
roi={anchor="FullNormalized",x=0,y=0,width=1,height=1}
[[templates]]
id="upgrade"
file="ad_marker.png"
threshold=0.995
min_saturation=0.15
roi={anchor="FullNormalized",x=0,y=0,width=1,height=1}
"#,
    )?;
    patch().save(temp.path().join("ad_marker.png"))?;
    Ok((
        temp,
        Templates {
            manifest_path,
            override_dir,
            calibration_enabled,
        },
    ))
}
fn frame(w: u32, h: u32) -> FrameBuffer {
    let mut f = FrameBuffer {
        width: w,
        height: h,
        rgba: vec![31; (w * h * 4) as usize],
        gray: Vec::new(),
    };
    assert!(f.refresh_gray());
    f
}
fn stamp(f: &mut FrameBuffer, img: &GrayImage, x: u32, y: u32, color: bool) {
    for (dx, dy, p) in img.enumerate_pixels() {
        let i = (((y + dy) * f.width + x + dx) * 4) as usize;
        let v = p[0];
        // A fixed blue tint approximately preserves the luminance correlation.
        f.rgba[i..i + 4].copy_from_slice(&[v, v, if color { v + 60 } else { v }, 255]);
    }
    assert!(f.refresh_gray());
}

#[test]
fn anchored_regions_stay_attached_across_aspect_ratios() {
    let roi = Roi {
        anchor: Anchor::BottomRight,
        x: 0.125,
        y: 0.0625,
        width: 0.25,
        height: 0.125,
    };
    for (w, h, x, y, rw, rh) in [
        (720, 1280, 450, 1040, 180, 160),
        (720, 1560, 450, 1320, 180, 160),
        (1920, 1280, 1650, 1040, 180, 160),
        (360, 640, 225, 520, 90, 80),
    ] {
        assert_eq!(
            roi.project(720, 1280, w, h),
            Some(Rect {
                x,
                y,
                width: rw,
                height: rh
            })
        );
    }
    for (anchor, x, y) in [
        (Anchor::TopLeft, 0, 0),
        (Anchor::TopRight, 1560, 0),
        (Anchor::BottomLeft, 0, 640),
        (Anchor::BottomRight, 1560, 640),
        (Anchor::BottomCenter, 780, 640),
        (Anchor::TopCenter, 780, 0),
        (Anchor::Center, 780, 320),
    ] {
        let r = Roi {
            anchor,
            x: 0.,
            y: 0.,
            width: 0.5,
            height: 0.5,
        };
        assert_eq!(
            r.project(720, 1280, 1920, 1280),
            Some(Rect {
                x,
                y,
                width: 360,
                height: 640
            })
        );
    }
    let full = Roi {
        anchor: Anchor::FullNormalized,
        x: 0.5,
        y: 0.,
        width: 0.5,
        height: 1.,
    };
    assert_eq!(
        full.project(720, 1280, 1920, 1080),
        Some(Rect {
            x: 960,
            y: 0,
            width: 960,
            height: 1080
        })
    );
}

#[test]
fn ready_requires_a_usable_prepared_marker() -> TestResult {
    let (dir, cfg) = fixture(false)?;
    let mut cache = TemplateCache::load(&cfg)?;
    assert!(!cache.is_ready("ad_marker"));
    cache.prepare(128, 96)?;
    assert!(cache.is_ready("ad_marker"));
    assert!(!cache.is_ready("typo"));
    cache.prepare(1, 1)?;
    assert!(!cache.is_ready("ad_marker"));
    assert!(cache.prepare(0, 96).is_err());
    assert!(!cache.is_ready("ad_marker"));
    fs::remove_file(dir.path().join("ad_marker.png"))?;
    let mut missing = TemplateCache::load(&cfg)?;
    missing.prepare(128, 96)?;
    assert!(!missing.is_ready("ad_marker"));
    Ok(())
}

#[test]
fn exact_match_odd_origin_and_client_edge() -> TestResult {
    let (_dir, cfg) = fixture(false)?;
    let mut cache = TemplateCache::load(&cfg)?;
    cache.prepare(129, 97)?;
    let mut f = frame(129, 97);
    assert_eq!(cache.detect("ad_marker", &f), None);
    stamp(&mut f, &patch(), 105, 77, false);
    assert_eq!(
        cache.detect("ad_marker", &f),
        Some(Rect {
            x: 105,
            y: 77,
            width: 24,
            height: 20
        })
    );
    f.gray.clear();
    assert_eq!(cache.detect("ad_marker", &f), None);
    Ok(())
}

#[test]
fn scaled_and_calibrated_bank_rebuilds_on_resize() -> TestResult {
    let (_dir, cfg) = fixture(true)?;
    let mut cache = TemplateCache::load(&cfg)?;
    for (w, h, tw, th) in [(256, 192, 48, 40), (128, 96, 28, 23), (256, 192, 41, 34)] {
        let mut f = frame(w, h);
        let scaled = resize(&patch(), tw, th, FilterType::Triangle);
        stamp(&mut f, &scaled, 17, 13, false);
        assert_eq!(cache.detect("ad_marker", &f), None);
        cache.prepare(w, h)?;
        let hit = Some(Rect {
            x: 17,
            y: 13,
            width: tw,
            height: th,
        });
        assert_eq!(cache.detect("ad_marker", &f), hit);
        cache.prepare(w, h)?;
        assert_eq!(cache.detect("ad_marker", &f), hit);
    }
    Ok(())
}

#[test]
fn rejects_gray_upgrade_but_finds_colored_twin() -> TestResult {
    let (_dir, cfg) = fixture(false)?;
    let mut cache = TemplateCache::load(&cfg)?;
    cache.prepare(128, 96)?;
    let mut f = frame(128, 96);
    stamp(&mut f, &patch(), 4, 4, false);
    assert_eq!(cache.detect("upgrade", &f), None);
    stamp(&mut f, &patch(), 77, 51, true);
    assert_eq!(
        cache.detect("upgrade", &f),
        Some(Rect {
            x: 77,
            y: 51,
            width: 24,
            height: 20
        })
    );
    Ok(())
}

fn synthetic_manifest(ids: &[&str]) -> TestResult<String> {
    let mut text = String::from("base_width=720\nbase_height=1280\n");
    for id in ids {
        writeln!(
            text,
            r#"[[templates]]
id="{id}"
file="{id}.png"
threshold=0.97
roi={{anchor="FullNormalized",x=0,y=0,width=0.55,height=0.55}}"#
        )?;
    }
    Ok(text)
}

#[test]
fn standard_ids_require_every_declared_png_but_not_legacy_close_buttons() -> TestResult {
    let (dir, cfg) = fixture(false)?;
    let ids = [
        "upgrade",
        "offline_reward_entry",
        "jar_fairy_entry",
        "ferret_treasure",
        "collect_dishes",
        "daily_mission",
        "camera_mission",
        "recipe_book",
        "camera_shutter",
        "coin_box_marker",
        "coin_box_title",
        "camera_preview",
        "task_claim",
        "achievement_tab",
        "recipe_upgrade_btn",
        "mail_banner",
        "mail_claim_all",
        "frog_entity",
        "snail_entity",
        "santa_entry",
        "santa_entity",
        "santa_reward_marker",
        "santa_reward_x2",
        "fairy_bottle",
        "fairy_bottle_glow",
        "fairy_bottle_reward_marker",
        "butterfly_entity",
        "frog_prince",
        "butterfly",
        "event_snail",
        "jar_fairy",
        "hot_air_balloon",
        "recipe_bubble",
        "claim_reward",
        "store_marker",
        "settings_marker",
        "share_success",
        "task_marker",
        "achievement_marker",
        "recipe_marker",
        "mail_marker",
        "frog_reward_marker",
        "butterfly_reward_marker",
        "snail_reward_marker",
        "offline_reward_marker",
        "jar_reward_marker",
        "cat_feed_marker",
        "cat_feed_normal",
        "cat_feed_x2",
        "cat_play_marker",
        "invite_popup_marker",
        "wechat_auth_popup_marker",
        "cat_gift_entry",
        "cat_play_entry",
        "cat_gift_select_marker",
        "cat_gift_claim_marker",
        "cat_gift_claim_all",
        "cat_gift_done_marker",
        "cat_play_drag_marker",
        "daily_menu_hud",
        "daily_gem_hud",
        "daily_menu_panel",
        "daily_chest_entry",
        "daily_chest_page",
        "daily_chest_single",
        "daily_chest_ad",
        "daily_chest_timer",
        "daily_chest_open",
        "daily_gem_card",
        "daily_gem_ticket",
        "daily_gem_ad",
        "daily_gem_timer",
        "daily_gem_receipt",
        "daily_gem_confirm",
        "baby_kitty_album",
        "baby_kitty_away",
        "baby_kitty_depart",
        "baby_kitty_empty_bag",
        "baby_kitty_empty_food",
        "baby_kitty_empty_vehicle",
        "baby_kitty_entry",
        "baby_kitty_finish",
        "baby_kitty_magnet",
        "baby_kitty_nest",
        "baby_kitty_next",
        "baby_kitty_photo",
        "baby_kitty_prepare_tab",
        "baby_kitty_reward_option",
        "baby_kitty_title",
        "travel_entry",
        "travel_list_marker",
        "travel_claim_btn",
        "travel_depart_btn",
        "travel_refresh_ad_btn",
        "travel_refresh_free_btn",
        "travel_in_progress",
        "travel_reward_popup",
        "travel_select_marker",
        "travel_quick_select",
        "travel_confirm_btn",
        "travel_selected_cancel",
        "event_popup_marker",
    ];
    let mut text = synthetic_manifest(&ids)?;
    text.push_str("variants = [\"other.png\"]\n");
    fs::write(&cfg.manifest_path, &text)?;
    for id in ids {
        patch().save(dir.path().join(format!("{id}.png")))?;
    }
    let cache = TemplateCache::load(&cfg)?;
    assert!(
        cache
            .validate_complete()
            .is_err_and(|e| e.to_string().contains("other.png"))
    );
    patch().save(cfg.override_dir.join("other.png"))?;
    let cache = TemplateCache::load(&cfg)?;
    cache.validate_complete()?;
    assert!(
        cache
            .statuses()
            .iter()
            .any(|s| s.contains("event_popup_marker") && s.contains("覆盖生效"))
    );
    for id in [
        "frog_prince",
        "fairy_bottle",
        "fairy_bottle_glow",
        "jar_fairy",
        "jar_fairy_entry",
        "claim_reward",
        "butterfly",
        "event_snail",
        "cat_feed_x2",
        "cat_gift_claim_all",
        "unknown",
    ] {
        assert!(cache.requires_ad_free(id));
    }
    assert!(!cache.requires_ad_free("ferret_treasure"));
    assert!(!cache.requires_ad_free("recipe_bubble"));
    fs::write(cfg.override_dir.join("other.png"), b"invalid")?;
    assert!(TemplateCache::load(&cfg).is_err());
    fs::write(
        &cfg.manifest_path,
        text.replace("other.png", "../outside.png"),
    )?;
    assert!(TemplateCache::load(&cfg).is_err());
    fs::write(&cfg.manifest_path, synthetic_manifest(&["upgrade"])?)?;
    assert!(TemplateCache::load(&cfg)?.validate_complete().is_err());
    Ok(())
}

fn single_fixture(cfg: &Templates, extra: &str) -> TestResult {
    fs::write(
        &cfg.manifest_path,
        format!(
            r#"base_width=128
base_height=96
[[templates]]
id="button"
file="ad_marker.png"
threshold=0.995
roi={{anchor="FullNormalized",x=0,y=0,width=1,height=1}}
{extra}
"#
        ),
    )?;
    Ok(())
}

#[test]
fn badge_filters_candidates_before_peak_selection_and_rejects_color_noise() -> TestResult {
    let (_dir, cfg) = fixture(false)?;
    single_fixture(&cfg, "red_dot={x=26,y=2,radius=2}")?;
    let mut cache = TemplateCache::load(&cfg)?;
    let mut f = frame(318, 192);
    cache.prepare(f.width, f.height)?;
    let art = resize(&patch(), 48, 40, FilterType::Triangle);
    // More unbadged twins than the matcher's peak budget; the valid one is scanned last.
    for y in [0, 45, 90, 135] {
        for x in [0, 60, 120, 180, 241] {
            stamp(&mut f, &art, x, y, false);
        }
    }
    let (x, y) = (241u32, 135u32);
    let (cx, cy) = (x + 52, y + 4);
    let idx = |xx: u32, yy: u32| ((yy * 318 + xx) * 4) as usize;
    let i = idx(cx, cy);
    f.rgba[i..i + 4].copy_from_slice(&[255, 114, 114, 255]);
    assert!(f.refresh_gray());
    assert_eq!(cache.detect("button", &f), None);
    for (rgb, expected) in [
        ([250, 170, 80, 255], false),
        ([245, 105, 195, 255], false),
        ([130, 50, 50, 255], false),
        ([255, 115, 115, 255], true),
    ] {
        for yy in cy - 3..=cy + 3 {
            for xx in cx - 3..=cx + 3 {
                let i = idx(xx, yy);
                f.rgba[i..i + 4].copy_from_slice(&rgb);
            }
        }
        assert!(f.refresh_gray());
        assert_eq!(
            cache.detect("button", &f),
            expected.then_some(Rect {
                x,
                y,
                width: 48,
                height: 40
            })
        );
    }
    Ok(())
}

#[test]
fn variants_can_alternate_after_calibration_and_offsets_clip_to_canvas() -> TestResult {
    let (dir, cfg) = fixture(true)?;
    single_fixture(
        &cfg,
        "variants=[\"alt.png\"]\nclick_offset_x=2\nclick_offset_y=-15",
    )?;
    let alt = GrayImage::from_fn(16, 14, |x, y| {
        Luma([((y * 17 + x * 31 + x * y * 5) % 211) as u8])
    });
    alt.save(dir.path().join("alt.png"))?;
    let mut cache = TemplateCache::load(&cfg)?;
    cache.prepare(256, 192)?;
    for (art, tw, th) in [(&patch(), 48, 40), (&alt, 37, 32), (&patch(), 48, 40)] {
        let mut f = frame(256, 192);
        let scaled = resize(art, tw, th, FilterType::Triangle);
        stamp(&mut f, &scaled, 25, 17, false);
        let raw = cache.detect("button", &f).ok_or("no appearance match")?;
        assert_eq!(
            raw,
            Rect {
                x: 25,
                y: 17,
                width: tw,
                height: th
            }
        );
        // Second appearance uses 2 × 1.15 calibration: +4.6,-34.5 base translation.
        let (x, h) = if tw == 37 { (30, 14) } else { (29, 27) };
        assert_eq!(
            cache.action_rect("button", raw),
            Some(Rect {
                x,
                y: 0,
                width: tw,
                height: h
            })
        );
        assert_eq!(cache.action_rect("unknown", raw), None);
        if tw == 37 {
            assert_eq!(cache.action_rect("button", Rect { y: 0, ..raw }), None);
        }
    }
    Ok(())
}

#[test]
fn color_only_change_invalidates_cached_miss() -> TestResult {
    let (_dir, cfg) = fixture(true)?;
    let mut cache = TemplateCache::load(&cfg)?;
    cache.prepare(128, 96)?;
    let mut f = frame(128, 96);
    stamp(&mut f, &patch(), 31, 19, false);
    for _round in 0..2 {
        assert_eq!(cache.detect("upgrade", &f), None);
    }
    // +24R,-12G preserves integer luma exactly (77*24-150*12=48 < 128).
    for y in 19..39 {
        for x in 31..55 {
            let i = (y * 128 + x) * 4;
            f.rgba[i] += 24;
            f.rgba[i + 1] -= 12;
        }
    }
    let old_gray = f.gray.clone();
    assert!(f.refresh_gray());
    assert_eq!(f.gray, old_gray);
    assert!(cache.detect("upgrade", &f).is_some());
    Ok(())
}

/// Measures only warm, missing-target `detect` calls, not capture, PNG I/O or scale preparation.
#[test]
#[ignore = "opt-in release timing; see assets/templates/README.md"]
fn bench_missing_720p() -> TestResult {
    use std::{hint::black_box, time::Instant};
    if cfg!(debug_assertions) {
        return Err("run timing with --release".into());
    }
    const IDS: [&str; 3] = ["claim_reward", "hot_air_balloon", "upgrade"];
    let (dir, mut cfg) = fixture(false)?;
    fs::write(&cfg.manifest_path, synthetic_manifest(&IDS)?)?;
    let mut rng = 0x8542_1593u32;
    let mut noise = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng as u8
    };
    for (id, (w, h)) in IDS.into_iter().zip([(32, 24), (48, 48), (36, 32)]) {
        GrayImage::from_fn(w, h, |_, _| Luma([noise()]))
            .save(dir.path().join(format!("{id}.png")))?;
    }
    let mut f = frame(720, 1280);
    for (i, p) in f.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % 720, i / 720);
        // Tiled color blocks, diagonal gradients, and deterministic fine texture (not a capture).
        let v = ((((x / 49) ^ (y / 37)) * 23 + (x + 2 * y) % 73 + usize::from(noise() % 64)) % 196)
            as u8;
        *p = [v, v + 24, 255 - v, 255];
    }
    assert!(f.refresh_gray());
    for calibration in [false, true] {
        cfg.calibration_enabled = calibration;
        let mut cache = TemplateCache::load(&cfg)?;
        cache.prepare(f.width, f.height)?;
        let mut samples = [
            Vec::with_capacity(9),
            Vec::with_capacity(9),
            Vec::with_capacity(9),
            Vec::with_capacity(9),
        ];
        for id in IDS {
            assert!(cache.is_ready(id));
            assert_eq!(cache.detect(id, &f), None);
        }
        for _round in 0..9 {
            // Change in every ROI so this measures matching work, not an unchanged-frame memo hit.
            f.rgba[0] ^= 128;
            assert!(f.refresh_gray());
            let group = Instant::now();
            for (i, id) in IDS.iter().enumerate() {
                let start = Instant::now();
                let hit = cache.detect(id, black_box(&f));
                let elapsed = start.elapsed();
                assert_eq!(black_box(hit), None);
                samples[i].push(elapsed);
            }
            samples[3].push(group.elapsed());
        }
        for (label, times) in [IDS[0], IDS[1], IDS[2], "three sequential"]
            .into_iter()
            .zip(&mut samples)
        {
            times.sort_unstable();
            println!(
                "calibration={calibration:<5} {label:<17} min/median/max (n=9): {:.2}/{:.2}/{:.2} ms",
                times[0].as_secs_f64() * 1000.,
                times[4].as_secs_f64() * 1000.,
                times[8].as_secs_f64() * 1000.
            );
        }
    }
    Ok(())
}

#[test]
fn scaled_entity_click_box_targets_the_body_below_the_caption() -> TestResult {
    let (_dir, cfg) = fixture(false)?;
    single_fixture(&cfg, "click_bottom_box={width=6,height=4}")?;
    let mut bank = TemplateCache::load(&cfg)?;
    bank.prepare(256, 192)?;
    let mut f = frame(256, 192);
    stamp(
        &mut f,
        &resize(&patch(), 48, 40, FilterType::Triangle),
        50,
        30,
        false,
    );
    let raw = bank.detect("button", &f).ok_or("missing test sprite")?;
    assert_eq!(
        bank.action_rect("button", raw),
        Some(Rect {
            x: 68,
            y: 62,
            width: 12,
            height: 8
        })
    );
    single_fixture(&cfg, "click_bottom_box={width=60,height=4}")?;
    assert!(TemplateCache::load(&cfg).is_err());
    Ok(())
}

#[test]
fn green_gate_checks_each_peak_and_invalidates_an_isoluminant_miss() -> TestResult {
    let (_dir, cfg) = fixture(true)?;
    single_fixture(&cfg, "color_filter=\"reward_green\"")?;
    let mut cache = TemplateCache::load(&cfg)?;
    let mut f = frame(128, 96);
    cache.prepare(128, 96)?;
    for y in [0, 22, 44, 69] {
        for x in [0, 24, 48, 72, 99] {
            stamp(&mut f, &patch(), x, y, false);
        }
    }
    assert!(cache.detect_scored("button", &f).is_none());
    let original_luma = f.gray.clone();
    for y in 69..89 {
        for x in 99..123 {
            let i = (y * 128 + x) * 4;
            let v = f.rgba[i];
            if v >= 80 {
                f.rgba[i..i + 3].copy_from_slice(&[v - 37, v + 24, v - 26]);
            }
        }
    }
    assert!(f.refresh_gray());
    assert_eq!(f.gray, original_luma);
    let (r, score) = cache
        .detect_scored("button", &f)
        .ok_or("lost valid green match among grey distractors")?;
    assert_eq!((r.x, r.y), (99, 69));
    assert!(score > 0.9999);
    assert_eq!(cache.detect("button", &f), Some(r));
    Ok(())
}

#[test]
fn artwork_density_controls_pattern_and_action_geometry() -> TestResult {
    let (_dir, cfg) = fixture(false)?;
    single_fixture(&cfg, "source_scale=1.25\nclick_offset_y=-5")?;
    let mut bank = TemplateCache::load(&cfg)?;
    let mut f = frame(160, 120);
    bank.prepare(160, 120)?;
    stamp(&mut f, &patch(), 77, 51, false);
    let (r, s) = bank
        .detect_scored("button", &f)
        .ok_or("source density not applied")?;
    assert_eq!((r.width, r.height), (24, 20));
    assert!(s > 0.9999);
    assert_eq!(bank.action_rect("button", r), Some(Rect { y: 46, ..r }));
    for bad in [
        "source_scale=0",
        "source_scale=nan",
        "color_filter=\"unsupported\"",
        "gradient_weight=1.01",
        "gradient_weight=-0.01",
        "gradient_weight=nan",
    ] {
        single_fixture(&cfg, bad)?;
        assert!(TemplateCache::load(&cfg).is_err());
    }
    Ok(())
}

/// Compare kernels with identical geometry, candidate thresholds, and zero PNG I/O
/// inside timed sections. Use a permissive threshold ONLY in the temporary diagnostic
/// manifest to expose otherwise rejected scores; never change live asset thresholds.
/// AUTOLADLE_PROBE_TEMPLATES can point to the original manifest directory to reproduce
/// the pre-calibration diagnosis. Printed coordinates make unrelated maxima auditable.
#[test]
#[ignore = "opt-in real capture kernel A/B and scan timing"]
fn compare_live_resamplers() -> TestResult {
    use std::{
        hint::black_box,
        path::{Path, PathBuf},
        time::Instant,
    };
    let dir = std::env::var_os("AUTOLADLE_PROBE_TEMPLATES")
        .map_or_else(|| PathBuf::from("assets/templates"), PathBuf::from);
    let mut manifest: toml::Table =
        toml::from_str(&fs::read_to_string(dir.join("manifest.toml"))?)?;
    let entries = manifest
        .get_mut("templates")
        .and_then(toml::Value::as_array_mut)
        .ok_or("templates array missing")?;
    let cases: &[(&str, &[&str])] = &[
        (
            "1796020027313978700",
            &["snail_reward_marker", "claim_reward"],
        ),
        (
            "1796020086291571400",
            &["butterfly_reward_marker", "claim_reward"],
        ),
        ("1796018559185692800", &["mail_marker", "mail_claim_all"]),
        ("1796020040140477200", &["cat_play_marker"]),
        (
            "1796020059541202100",
            &["cat_feed_marker", "cat_feed_normal", "cat_feed_x2"],
        ),
    ];
    entries.retain(|e| {
        e.get("id")
            .and_then(toml::Value::as_str)
            .is_some_and(|id| cases.iter().any(|(_, ids)| ids.contains(&id)))
    });
    let temp = TempDir::new()?;
    let cfg = |file| Templates {
        manifest_path: temp.path().join(file),
        override_dir: dir.clone(),
        calibration_enabled: true,
    };
    let production = cfg("production.toml");
    fs::write(&production.manifest_path, toml::to_string(&manifest)?)?;
    for e in manifest
        .get_mut("templates")
        .and_then(toml::Value::as_array_mut)
        .ok_or("missing templates")?
    {
        e["threshold"] = toml::Value::Float(0.4);
    }
    let probe = cfg("probe.toml");
    fs::write(&probe.manifest_path, toml::to_string(&manifest)?)?;
    for factor in [1., 0.8, 1.2] {
        let mut frames = Vec::new();
        for &(name, ids) in cases {
            let img =
                image::open(Path::new("captures").join(format!("client-{name}.png")))?.into_rgba8();
            let mut f = FrameBuffer {
                width: img.width(),
                height: img.height(),
                rgba: img.into_raw(),
                gray: Vec::new(),
            };
            assert!(f.refresh_gray());
            assert_eq!(f.strip_wechat_chrome(), 55);
            if factor != 1. {
                let (w, h) = (
                    (f64::from(f.width) * factor).round() as u32,
                    (f64::from(f.height) * factor).round() as u32,
                );
                let img = image::RgbaImage::from_raw(f.width, f.height, f.rgba)
                    .ok_or("frame dimensions")?;
                f.width = w;
                f.height = h;
                f.rgba = resize(&img, w, h, FilterType::Lanczos3).into_raw();
                assert!(f.refresh_gray());
            }
            frames.push((name, ids, f));
        }
        for filter in [FilterType::CatmullRom, FilterType::Triangle] {
            let geometry = &frames[0].2;
            let mut prep = Vec::new();
            let mut scans = Vec::new();
            // Cold candidate state for each repeat; measure the real threshold (not the
            // diagnostic floor) and exclude loading, image decoding and printing.
            for round in 0..7 {
                let mut cache = TemplateCache::load(if round == 0 { &probe } else { &production })?;
                let start = Instant::now();
                cache.prepare_with_filter(geometry.width, geometry.height, filter)?;
                let build = start.elapsed();
                let start = Instant::now();
                for (name, ids, f) in &frames {
                    for &id in *ids {
                        if !cache.is_ready(id) {
                            continue;
                        }
                        let result = black_box(cache.detect_scored(id, black_box(f)));
                        if round < 2 {
                            let threshold = if round == 0 { "probe" } else { "stock" };
                            println!("{filter:?} {factor:.2}x {threshold} {name} {id}: {result:?}");
                        }
                    }
                }
                if round >= 2 {
                    scans.push(start.elapsed());
                    prep.push(build);
                }
            }
            scans.sort_unstable();
            prep.sort_unstable();
            println!(
                "{filter:?} {factor:.2}x median prepare={:?}, cold group at manifest thresholds={:?} (n=5)",
                prep[2], scans[2]
            );
        }
    }
    Ok(())
}

#[test]
fn small_window_change_can_preserve_native_pixel_art() -> TestResult {
    let (_dir, cfg) = fixture(true)?;
    let mut bank = TemplateCache::load(&cfg)?;
    let mut f = frame(131, 99);
    bank.prepare(131, 99)?;
    stamp(&mut f, &patch(), 30, 35, false);
    let (hit, s) = bank
        .detect_scored("ad_marker", &f)
        .ok_or("native lattice lost")?;
    assert_eq!((hit.width, hit.height), (24, 20));
    assert!(s > 0.9999);
    Ok(())
}

// Windows process CPU ticks exclude time spent waiting and the sampling shell's
// own CPU. This is opt-in test instrumentation only (no FFI or child in production).
fn process_cpu_ticks() -> TestResult<u64> {
    let script = format!(
        "(Get-Process -Id {}).TotalProcessorTime.Ticks",
        std::process::id()
    );
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
    }
    Ok(std::str::from_utf8(&out.stdout)?.trim().parse()?)
}

/// Same stock art/scales/min_saturation/threshold in both runs. Alternating
/// unrelated negative ROIs forces actual scanning instead of an unchanged-ROI hit.
#[test]
#[ignore = "opt-in Windows process CPU and steady green-gate cost on real captures"]
fn bench_live_reward_gate() -> TestResult {
    use std::{hint::black_box, path::Path, time::Instant};
    const SAMPLES: usize = 128;
    let dir = Path::new("assets/templates");
    let mut manifest: toml::Table =
        toml::from_str(&fs::read_to_string(dir.join("manifest.toml"))?)?;
    let temp = TempDir::new()?;
    let cfg = Templates {
        manifest_path: temp.path().join("bench.toml"),
        override_dir: dir.to_owned(),
        calibration_enabled: true,
    };
    let mut frames = Vec::new();
    for suffix in [
        "1796020027313978700",
        "1796020086291571400",
        "1796020040140477200",
        "1796018559185692800",
    ] {
        let img = image::open(format!("captures/client-{suffix}.png"))?.into_rgba8();
        let mut f = FrameBuffer {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
            gray: Vec::new(),
        };
        assert!(f.refresh_gray());
        assert_eq!(f.strip_wechat_chrome(), 55);
        frames.push(f);
    }
    for gate in [false, true] {
        let entries = manifest
            .get_mut("templates")
            .and_then(toml::Value::as_array_mut)
            .ok_or("templates missing")?;
        entries.retain(|e| e["id"].as_str() == Some("claim_reward"));
        let spec = entries
            .first_mut()
            .and_then(toml::Value::as_table_mut)
            .ok_or("claim_reward missing")?;
        if gate {
            spec.insert(
                "color_filter".into(),
                toml::Value::String("reward_green".into()),
            );
        } else {
            spec.remove("color_filter");
        }
        fs::write(&cfg.manifest_path, toml::to_string(&manifest)?)?;
        let mut cache = TemplateCache::load(&cfg)?;
        cache.prepare(frames[0].width, frames[0].height)?;
        for (name, pair, expected) in [
            ("two positives", [0, 1], true),
            ("two negatives", [2, 3], false),
            ("unchanged negative", [3, 3], false),
        ] {
            let scan = |i: usize| {
                black_box(cache.detect_scored("claim_reward", black_box(&frames[pair[i % 2]])))
            };
            for i in 0..4 {
                assert_eq!(scan(i).is_some(), expected, "{name}");
            }
            let mut wall = Vec::with_capacity(SAMPLES);
            let cpu = process_cpu_ticks()?;
            for i in 0..SAMPLES {
                let start = Instant::now();
                assert_eq!(scan(i).is_some(), expected);
                wall.push(start.elapsed());
            }
            let cpu = (process_cpu_ticks()? - cpu) as f64 / (SAMPLES as f64 * 10_000.);
            wall.sort_unstable();
            println!(
                "green={gate} {name}: {cpu:.3} ms process CPU per scan, {:.3} ms median wall, n={SAMPLES}",
                wall[SAMPLES / 2].as_secs_f64() * 1000.
            );
        }
    }
    Ok(())
}

#[test]
fn paid_green_and_free_teal_are_not_interchangeable_at_identical_luma() -> TestResult {
    let (_dir, cfg) = fixture(true)?;
    single_fixture(&cfg, "color_filter=\"reward_green\"")?;
    let mut text = fs::read_to_string(&cfg.manifest_path)?;
    let second = text
        .split_once("[[templates]]")
        .ok_or("fixture entry")?
        .1
        .replace("button", "free")
        .replace("reward_green", "free_teal");
    writeln!(text, "[[templates]]{second}")?;
    fs::write(&cfg.manifest_path, text)?;
    let mut bank = TemplateCache::load(&cfg)?;
    let mut f = frame(128, 96);
    bank.prepare(128, 96)?;
    stamp(&mut f, &patch(), 40, 30, false);
    let luma = f.gray.clone();
    for teal in [true, false, true] {
        for y in 30..50 {
            for x in 40..64 {
                let i = y * 128 + x;
                let v = luma[i];
                if v >= 90 {
                    let rgb = if teal {
                        [v - 32, v + 13, v + 18]
                    } else {
                        [v - 37, v + 24, v - 26]
                    };
                    f.rgba[4 * i..4 * i + 3].copy_from_slice(&rgb);
                }
            }
        }
        assert!(f.refresh_gray());
        assert_eq!(f.gray, luma);
        for (id, accept) in [("free", teal), ("button", !teal)] {
            assert_eq!(
                bank.detect(id, &f),
                accept.then_some(Rect {
                    x: 40,
                    y: 30,
                    width: 24,
                    height: 20
                })
            );
        }
    }
    // Teal text plus green contamination below it must not early-accept a free action.
    for y in 44..50 {
        for x in 40..64 {
            let i = y * 128 + x;
            let v = luma[i];
            if v >= 90 {
                f.rgba[4 * i..4 * i + 3].copy_from_slice(&[v - 37, v + 24, v - 26]);
            }
        }
    }
    assert!(f.refresh_gray());
    assert_eq!(f.gray, luma);
    assert!(bank.detect("free", &f).is_none());
    Ok(())
}

/// Unlike exact-raster fixture tests, generate art with a *different* renderer.
#[test]
fn independent_cubic_scene_matches_triangle_bank_at_noninteger_sizes() -> TestResult {
    let (_dir, cfg) = fixture(true)?;
    let spec = fs::read_to_string(&cfg.manifest_path)?.replace("threshold=0.995", "threshold=0.85");
    fs::write(&cfg.manifest_path, spec)?;
    let mut cache = TemplateCache::load(&cfg)?;
    let mut original = frame(128, 96);
    stamp(&mut original, &patch(), 51, 31, false);
    let rgb = image::RgbaImage::from_raw(128, 96, original.rgba).ok_or("invalid test raster")?;
    for (w, h) in [(103, 77), (154, 115), (160, 120)] {
        let mut f = FrameBuffer {
            width: w,
            height: h,
            rgba: resize(&rgb, w, h, FilterType::CatmullRom).into_raw(),
            gray: Vec::new(),
        };
        assert!(f.refresh_gray());
        cache.prepare(w, h)?;
        let (r, s) = cache
            .detect_scored("ad_marker", &f)
            .ok_or("missing subpixel cubic raster")?;
        assert!(
            s >= 0.85 && r.x.abs_diff(51 * w / 128) <= 2 && r.y.abs_diff(31 * h / 96) <= 2,
            "{w}x{h}: {r:?} {s}"
        );
    }
    Ok(())
}

#[test]
fn masked_entities_keep_their_score_on_replaced_backgrounds() -> TestResult {
    use super::matcher::{Gates, Pattern, downsample};
    use image::{Rgba, RgbaImage};
    let mut arts = Vec::new();
    for name in [
        "frog_entity",
        "frog_entity_body",
        "frog_entity_close",
        "frog_entity_close_body",
        "frog_entity_mid_body",
        "frog_entity_rain_body",
        "snail_entity",
        "snail_entity_body",
        "snail_entity_muffin_body",
        "snail_entity_xmas_body",
        "snail_entity_xmas_far",
        "snail_entity_xmas_far_right",
        "snail_entity_xmas_mid",
        "snail_entity_xmas_mid_right",
        "snail_entity_xmas_filtered",
        "jar_reward_marker",
        "jar_reward_marker_540",
        "cat_gift_entry",
        "butterfly_entity",
        "cat_play_entry",
        "cat_play_entry_small",
        "hot_air_balloon",
    ] {
        arts.push((
            name,
            image::open(format!("assets/templates/{name}.png"))?.into_rgba8(),
        ));
    }
    arts.push((
        "synthetic",
        RgbaImage::from_fn(26, 27, |x, y| {
            Rgba([
                (x * 23 + y * 7) as u8,
                (x * y) as u8,
                95,
                if x.abs_diff(13) + y.abs_diff(13) < 11 {
                    255
                } else {
                    0
                },
            ])
        }),
    ));
    let mut buffer = Vec::new();
    for (name, art) in arts {
        let (w, h) = art.dimensions();
        let gray = GrayImage::from_fn(w, h, |x, y| Luma([super::luma(&art[(x, y)].0)]));
        let mask = GrayImage::from_fn(w, h, |x, y| Luma([art[(x, y)][3]]));
        let roi = Rect {
            x: 0,
            y: 0,
            width: w + 70,
            height: h + 69,
        };
        let weight = if name.starts_with("jar_reward_marker") {
            0.15
        } else {
            0.
        };
        let opaque = Pattern::new(gray.clone(), None, roi.width, roi, weight).ok_or("opaque")?;
        let masked = Pattern::new(gray, Some(&mask), roi.width, roi, weight).ok_or("masked")?;
        for seed in 0..4u32 {
            let mut f = frame(roi.width, roi.height);
            for (i, pixel) in f.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let hash = (i as u32).wrapping_add(seed * 77).wrapping_mul(2654435761);
                *pixel = match seed {
                    0 => [0, 0, 0, 255],
                    1 => [255, 0, 255, 255],
                    _ => [(hash >> 16) as u8, (hash >> 8) as u8, hash as u8, 255],
                };
            }
            assert!(f.refresh_gray());
            let gates = || Gates {
                threshold: 0.999999,
                min_sat: 0.,
                dot: None,
                filter: None,
            };
            downsample(&f, roi, &mut buffer);
            assert!(
                masked.search(&f, roi, &buffer, gates()).is_none(),
                "{name} noise"
            );
            let (x, y) = (25 + seed % 2, 36 + seed / 2);
            for (xx, yy, p) in art.enumerate_pixels() {
                if p[3] >= 128 {
                    let i = ((y + yy) * roi.width + x + xx) as usize * 4;
                    f.rgba[i..i + 4].copy_from_slice(&p.0);
                }
            }
            assert!(f.refresh_gray());
            downsample(&f, roi, &mut buffer);
            let (rect, score) = masked
                .search(&f, roi, &buffer, gates())
                .ok_or_else(|| format!("{name} background {seed}"))?;
            assert_eq!((rect.x, rect.y), (x, y));
            assert!(score > 0.999999);
            assert!(
                opaque.search(&f, roi, &buffer, gates()).is_none(),
                "{name} opaque {seed}"
            );
        }
    }
    Ok(())
}

#[test]
fn small_scaled_icons_and_single_pixel_strokes_stay_at_native_resolution() -> TestResult {
    use super::matcher::{Gates, Pattern};
    let roi = Rect {
        x: 0,
        y: 0,
        width: 128,
        height: 111,
    };
    let mut arts = vec![GrayImage::from_fn(19, 23, |x, y| {
        Luma([if x == 3 || x == 13 || y == 11 {
            230
        } else {
            20
        }])
    })];
    for name in [
        "jar_fairy_entry",
        "butterfly_entity",
        "frog_entity",
        "collect_dishes",
        "cat_gift_entry",
    ] {
        arts.push(image::open(format!("assets/templates/{name}.png"))?.into_luma8());
    }
    arts.push(resize(&patch(), 19, 16, FilterType::Triangle));
    for art in arts {
        let p = Pattern::new(art.clone(), None, 128, roi, 0.).ok_or("empty pattern")?;
        assert!(!p.uses_pyramid());
        let mut f = frame(128, 111);
        stamp(&mut f, &art, 27, 41, false);
        let (rect, _score) = p
            .search(
                &f,
                roi,
                &[],
                Gates {
                    threshold: 0.99,
                    min_sat: 0.,
                    dot: None,
                    filter: None,
                },
            )
            .ok_or("tiny icon lost")?;
        assert_eq!((rect.x, rect.y), (27, 41));
    }
    Ok(())
}

#[test]
fn gradient_recovers_flashing_text_only_on_the_authorized_button_color() -> TestResult {
    use super::matcher::{ColorFilter, Gates, Pattern, downsample};
    let roi = Rect {
        x: 0,
        y: 0,
        width: 128,
        height: 128,
    };
    let art = GrayImage::from_fn(34, 30, |x, y| {
        Luma([120 + ((x * 7 + y * 11 + x * y) % 51) as u8])
    });
    let plain = Pattern::new(art.clone(), None, 128, roi, 0.).ok_or("luma")?;
    let weighted = Pattern::new(art.clone(), None, 128, roi, 0.4).ok_or("gradient")?;
    for filter in [
        ColorFilter::RewardGreen,
        ColorFilter::FreeTeal,
        ColorFilter::LitCream,
    ] {
        let gates = || Gates {
            threshold: 0.89,
            min_sat: 0.,
            dot: None,
            filter: Some(filter),
        };
        let mut f = frame(128, 128);
        let mut half = Vec::new();
        for colored in [false, true] {
            for (x, y, p) in art.enumerate_pixels() {
                let v = p[0] + x as u8;
                let i = (((y + 43) * 128 + x + 35) * 4) as usize;
                let rgb = if !colored {
                    [v, v, v]
                } else {
                    match filter {
                        ColorFilter::RewardGreen => [v - 40, v + 19, v - 40],
                        ColorFilter::FreeTeal => [v - 45, v + 19, v + 1],
                        ColorFilter::LitCream => [v + 40, v + 20, v],
                        ColorFilter::BlueFlash => return Err("flash is not a text filter".into()),
                    }
                };
                f.rgba[i..i + 3].copy_from_slice(&rgb);
            }
            assert!(f.refresh_gray());
            downsample(&f, roi, &mut half);
            assert!(plain.search(&f, roi, &half, gates()).is_none());
            assert_eq!(
                weighted
                    .search(&f, roi, &half, gates())
                    .map(|(r, _)| (r.x, r.y)),
                colored.then_some((35, 43))
            );
        }
    }
    Ok(())
}

#[test]
fn bottle_flash_rejects_cyan_butterfly_rays_and_dimmed_overlays() -> TestResult {
    let (_dir, cfg) = fixture(false)?;
    let art = image::open("assets/templates/fairy_bottle_glow.png")?.into_rgba8();
    art.save(cfg.manifest_path.with_file_name("ad_marker.png"))?;
    single_fixture(&cfg, "color_filter=\"blue_flash\"")?;
    let mut cache = TemplateCache::load(&cfg)?;
    cache.prepare(128, 96)?;
    let mut f = frame(128, 96);
    for (cyan, dim) in [(false, false), (true, false), (false, true)] {
        for (x, y, p) in art.enumerate_pixels() {
            let i = (((y + 35) * f.width + x + 40) * 4) as usize;
            let [r, g, b, _] = p.0;
            let rgb = [r, if cyan { b } else { g }, b];
            f.rgba[i..i + 3].copy_from_slice(&rgb.map(|c| if dim { c / 2 } else { c }));
        }
        assert!(f.refresh_gray());
        assert_eq!(cache.detect("button", &f).is_some(), !cyan && !dim);
    }
    Ok(())
}

#[test]
fn diagnose_reports_independent_gates_on_same_raw_peak() -> TestResult {
    let (_dir, cfg) = fixture(false)?;
    let mut f = frame(128, 96);
    stamp(&mut f, &patch(), 40, 35, false);
    for (extra, flags) in [
        ("red_dot={x=26,y=2,radius=2}", (false, true, true)),
        ("color_filter=\"reward_green\"", (true, false, true)),
        ("min_saturation=0.15", (true, true, false)),
    ] {
        single_fixture(&cfg, extra)?;
        let mut cache = TemplateCache::load(&cfg)?;
        cache.prepare(128, 96)?;
        let reports = cache.diagnose_frame(&f);
        assert_eq!(reports.len(), 1);
        let d = &reports[0];
        assert!(!d.matched);
        assert_eq!(d.passed_threshold, Some(true));
        assert_eq!(
            (d.passed_red_dot, d.passed_color_filter, d.passed_saturation),
            (Some(flags.0), Some(flags.1), Some(flags.2))
        );
        assert_eq!(d.best_raw_rect.map(|r| (r.x, r.y)), Some((40, 35)));
    }
    single_fixture(&cfg, "")?;
    let mut cache = TemplateCache::load(&cfg)?;
    cache.prepare(128, 96)?;
    let reports = cache.diagnose_frame(&f);
    assert!(reports[0].matched);
    assert_eq!(reports[0].matched_rect, cache.detect("button", &f));
    assert_eq!(reports[0].action_rect, reports[0].matched_rect);
    Ok(())
}
