//! Runs even when the private screenshot corpus isn't present. Validate the shipped
//! files in isolation: a user's override directory must not mask a packaging defect.
use autoladle::{
    config::AppConfig,
    error::{AppError, Result},
    vision::{
        roi::{Anchor, Roi},
        template::TemplateCache,
    },
};
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Deserialize)]
struct Catalog {
    base_width: u32,
    base_height: u32,
    templates: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    id: String,
    roi: Roi,
    file: String,
    #[serde(default)]
    variants: Vec<String>,
    click_bottom_box: Option<ClickBox>,
    #[serde(default)]
    click_offset_y: i32,
    #[serde(default)]
    click_offset_x: i32,
    #[serde(default)]
    requires_ad_free: bool,
}

#[derive(Deserialize)]
struct ClickBox {
    width: u32,
    height: u32,
}

#[test]
fn snail_action_boxes_fit_inside_every_stock_silhouette() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/templates");
    let catalog: Catalog = toml::from_str(&fs::read_to_string(dir.join("manifest.toml"))?)?;
    for entry in catalog
        .templates
        .iter()
        .filter(|e| matches!(e.id.as_str(), "event_snail" | "snail_entity"))
    {
        let b = entry
            .click_bottom_box
            .as_ref()
            .ok_or_else(|| AppError::Config(format!("missing body box for {}", entry.id)))?;
        assert!(b.width >= 14 && b.height >= 10);
        for file in std::iter::once(&entry.file).chain(&entry.variants) {
            let art = image::open(dir.join(file))?.into_rgba8();
            let (w, h) = art.dimensions();
            assert!(
                b.width <= w && b.height <= h && art.pixels().any(|p| p[3] == 0),
                "{file}"
            );
            let x = ((w - b.width) / 2)
                .checked_add_signed(entry.click_offset_x)
                .ok_or_else(|| AppError::Config(file.clone()))?;
            let y = (h - b.height)
                .checked_add_signed(entry.click_offset_y)
                .ok_or_else(|| AppError::Config(file.clone()))?;
            for yy in y..y + b.height {
                for xx in x..x + b.width {
                    assert_eq!(
                        art.get_pixel_checked(xx, yy).map(|p| p[3]),
                        Some(255),
                        "{file} at ({xx},{yy})"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn every_stock_template_fits_native_and_resized_game_canvases() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = AppConfig::load(&root.join("config.example.toml"))?.templates;
    let empty = tempfile::tempdir()?;
    cfg.override_dir = empty.path().into();
    cfg.manifest_path = root.join(&cfg.manifest_path);
    let catalog: Catalog = toml::from_str(&fs::read_to_string(&cfg.manifest_path)?)?;
    assert_eq!((catalog.base_width, catalog.base_height), (522, 930));
    let mut cache = TemplateCache::load(&cfg)?;
    cache.validate_complete()?;
    assert_eq!(
        catalog.templates.len(),
        103,
        "stock manifest must ship all 103 IDs"
    );
    for entry in catalog
        .templates
        .iter()
        .filter(|e| e.id.starts_with("baby_kitty_"))
    {
        assert!(!cache.requires_ad_free(&entry.id), "{}", entry.id);
    }
    assert!(!cache.requires_ad_free("coin_box_title"));
    assert!(!cache.requires_ad_free("ferret_treasure"));
    assert!(!cache.requires_ad_free("travel_refresh_free_btn"));
    for id in [
        "daily_chest_ad",
        "daily_gem_ad",
        "travel_refresh_ad_btn",
        "offline_reward_entry",
        "jar_fairy_entry",
        "cat_gift_claim_all",
        "santa_reward_x2",
        "fairy_bottle",
        "fairy_bottle_glow",
    ] {
        assert!(
            cache.requires_ad_free(id),
            "{id} must require ad-free entitlement"
        );
    }
    for (width, height) in [
        (521, 926),
        (522, 930),
        (535, 953),
        (540, 955),
        (552, 955),
        (560, 955),
        (562, 955),
    ] {
        for permille in [800, 1000, 1025, 1200, 1250] {
            let (w, h) = (
                (width * permille + 500) / 1000,
                (height * permille + 500) / 1000,
            );
            cache.prepare(w, h)?;
            for item in &catalog.templates {
                if matches!(
                    item.id.as_str(),
                    "frog_entity" | "snail_entity" | "butterfly_entity"
                ) {
                    let r = item
                        .roi
                        .project(catalog.base_width, catalog.base_height, w, h)
                        .ok_or_else(|| {
                            AppError::Config(format!("empty scene ROI for {}", item.id))
                        })?;
                    // Cover the lower edge and both lateral edges after a camera pan;
                    // keep a real margin around currency, rails, and the dish shelf.
                    for x in [w * 16 / 100, w * 84 / 100] {
                        for y in [h * 18 / 100, h * 80 / 100] {
                            assert!(r.contains(x, y), "{}: ROI {r:?} misses ({x},{y})", item.id);
                        }
                    }
                    assert!(r.x >= w * 13 / 100 && r.x + r.width <= w * 87 / 100);
                    assert!(r.y >= h * 15 / 100 && r.y + r.height <= h * 83 / 100);
                }
                if matches!(item.id.as_str(), "jar_fairy_entry" | "ferret_treasure") {
                    assert_eq!(item.requires_ad_free, item.id == "jar_fairy_entry");
                    assert!(matches!(item.roi.anchor, Anchor::BottomCenter));
                    let r = item
                        .roi
                        .project(catalog.base_width, catalog.base_height, w, h)
                        .ok_or_else(|| {
                            AppError::Config(format!("empty {} search area", item.id))
                        })?;
                    if item.id == "ferret_treasure" {
                        assert!(r.contains(w * 59 / 100, h * 89 / 100));
                        assert!(r.width < w / 12 && r.height < h / 20);
                        assert!(r.y >= h * 86 / 100 && r.y + r.height < h * 92 / 100);
                    }
                    // Keep the garden decorations and lower shelf prices outside the search.
                    assert!(r.x > w * 3 / 8 && r.x + r.width < w * 7 / 10);
                    assert!(r.y > h * 3 / 4 && r.y + r.height < h * 95 / 100);
                }
                assert!(
                    cache.is_ready(&item.id),
                    "{} has no usable appearance at {w}x{h}",
                    item.id
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_custom_manifest_cannot_remove_the_jar_gate_or_omit_the_required_entry() -> Result<()> {
    const JAR: &str = "jar_fairy_entry";
    const CLAIM: &str = "jar_claim_reward";
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = AppConfig::load(&root.join("config.example.toml"))?.templates;
    let stock = root.join("assets/templates");
    let mut manifest: toml::Table =
        toml::from_str(&fs::read_to_string(stock.join("manifest.toml"))?)?;
    let entries = manifest
        .get_mut("templates")
        .and_then(toml::Value::as_array_mut)
        .ok_or_else(|| AppError::Config("missing stock template array".into()))?;
    let index = entries
        .iter()
        .position(|entry| entry.get("id").and_then(toml::Value::as_str) == Some(JAR))
        .ok_or_else(|| AppError::Config("missing stock jar entry".into()))?;
    entries[index]["requires_ad_free"] = false.into();
    let claim = entries
        .iter_mut()
        .find(|entry| entry.get("id").and_then(toml::Value::as_str) == Some(CLAIM))
        .ok_or_else(|| AppError::Config("missing stock jar claim button".into()))?;
    claim["requires_ad_free"] = false.into();
    let tmp = tempfile::tempdir()?;
    cfg.manifest_path = tmp.path().join("custom.toml");
    cfg.override_dir = stock;
    fs::write(&cfg.manifest_path, toml::to_string(&manifest)?)?;
    let cache = TemplateCache::load(&cfg)?;
    cache.validate_complete()?;
    for id in [JAR, CLAIM] {
        assert!(
            cache.requires_ad_free(id),
            "custom setting removed the hard entitlement gate for {id}"
        );
    }

    // Rename just the ID, preserving every PNG and permission. A failure must
    // report this missing required ID even though the same image still loads.
    manifest["templates"][index]["id"] = "user_jar".into();
    fs::write(&cfg.manifest_path, toml::to_string(&manifest)?)?;
    let missing = TemplateCache::load(&cfg)?.validate_complete();
    assert!(matches!(missing, Err(AppError::Config(message)) if message.contains(JAR)));
    Ok(())
}
