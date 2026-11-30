//! Runs even when the private screenshot corpus isn't present. Validate the shipped
//! files in isolation: a user's override directory must not mask a packaging defect.
use autoladle::{config::AppConfig, error::Result, vision::template::TemplateCache};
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
        41,
        "stock manifest must ship all 41 IDs"
    );
    assert!(cache.requires_ad_free("offline_reward_entry"));
    for (width, height) in [(521, 926), (522, 930), (535, 953), (540, 955)] {
        for permille in [800, 1000, 1025, 1200, 1250] {
            let (w, h) = (
                (width * permille + 500) / 1000,
                (height * permille + 500) / 1000,
            );
            cache.prepare(w, h)?;
            for item in &catalog.templates {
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
