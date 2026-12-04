//! Offline replay: apply the actual configured gates to an F10 capture, never send input.
use autoladle::{
    config::AppConfig,
    error::{AppError, Result},
    vision::{FrameBuffer, roi::Rect, template::TemplateCache},
};
use image::{
    ImageReader, Limits, RgbaImage,
    imageops::{FilterType, resize},
};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
struct Catalog {
    templates: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    id: String,
    threshold: f64,
}
const USAGE: &str =
    "cargo run --release --example score_capture -- <client.png> [--scale 0.8] [id ...]";
fn open_canvas(path: &Path, scale: f64) -> Result<(FrameBuffer, u32)> {
    let mut reader = ImageReader::open(path)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 << 20);
    reader.limits(limits);
    let im = reader.decode()?.into_rgba8();
    let mut f = FrameBuffer {
        width: im.width(),
        height: im.height(),
        rgba: im.into_raw(),
        gray: Vec::new(),
    };
    if !f.refresh_gray() {
        return Err(AppError::Config("无效 RGBA 画面".into()));
    }
    let top = f.strip_wechat_chrome();
    if scale != 1.0 {
        let w = (f64::from(f.width) * scale).round() as u32;
        let h = (f64::from(f.height) * scale).round() as u32;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16_777_216 {
            return Err(AppError::Config("缩放超出像素预算".into()));
        }
        let raw = RgbaImage::from_raw(f.width, f.height, f.rgba)
            .ok_or_else(|| AppError::Config("无效游戏画布".into()))?;
        f.rgba = resize(&raw, w, h, FilterType::Triangle).into_raw();
        f.width = w;
        f.height = h;
        if !f.refresh_gray() {
            return Err(AppError::Config("无效缩放画布".into()));
        }
    }
    Ok((f, top))
}
fn format_rect(r: Rect) -> String {
    format!("{},{} {}x{}", r.x, r.y, r.width, r.height)
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().ok_or_else(|| AppError::Config(USAGE.into()))?);
    let mut scale = 1.;
    let mut ids = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--scale" {
            scale = args
                .next()
                .and_then(|v| v.to_str()?.parse::<f64>().ok())
                .filter(|v| (0.25..=3.0).contains(v))
                .ok_or_else(|| AppError::Config("--scale 需要 0.25 到 3 的数值".into()))?;
        } else {
            ids.push(
                arg.into_string()
                    .map_err(|_| AppError::Config(USAGE.into()))?,
            );
        }
    }
    let local = Path::new("config.toml");
    let cfg = if local.try_exists()? {
        AppConfig::load(local)?
    } else {
        AppConfig::default()
    };
    let catalog: Catalog = toml::from_str(&fs::read_to_string(&cfg.templates.manifest_path)?)?;
    for id in &ids {
        if !catalog.templates.iter().any(|entry| entry.id == *id) {
            return Err(AppError::Config(format!("未知 ID: {id}")));
        }
    }
    let mut cache = TemplateCache::load(&cfg.templates)?;
    let (f, top) = open_canvas(&path, scale)?;
    cache.prepare(f.width, f.height)?;
    println!(
        "file={} chrome_top_px={top} scale={scale} canvas={}x{}",
        path.display(),
        f.width,
        f.height
    );
    println!("id\tthreshold\taccepted_score\tcanvas_rect\taction_canvas_rect\taction_client_rect");
    for entry in catalog.templates {
        if !ids.is_empty() && !ids.contains(&entry.id) {
            continue;
        }
        let id = entry.id;
        let cutoff = entry.threshold;
        match cache.detect_scored(&id, &f) {
            Some((r, value)) => {
                let rect = cache
                    .action_rect(&id, r)
                    .ok_or_else(|| AppError::Config(format!("{id}: 无有效点击框")))?;
                // A synthetic resize has no matching real client. Do not add the
                // original toolbar height to coordinates in a different pixel space.
                let client = if scale == 1.0 {
                    rect.to_client(top, f.width, f.height + top)
                        .map_or_else(|| "-".into(), format_rect)
                } else {
                    "-".into()
                };
                println!(
                    "{id}\t{cutoff:.3}\t{value:.5}\t{}\t{}\t{client}",
                    format_rect(r),
                    format_rect(rect)
                );
            }
            None => println!(
                "{id}\t{cutoff:.3}\t-\t{}\t-\t-",
                if cache.is_ready(&id) {
                    "未过门槛"
                } else {
                    "素材或 ROI 不可用"
                }
            ),
        }
    }
    Ok(())
}
