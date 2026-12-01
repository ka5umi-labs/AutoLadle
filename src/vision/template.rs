//! Manifest and worker-owned scale cache. Relative PNG names are resolved beside the manifest.
use super::{
    FrameBuffer, luma,
    matcher::{ColorFilter, Pattern, RedDot},
    roi::{Rect, Roi},
};
use crate::{
    config::Templates,
    error::{AppError, Result},
};
use image::{
    DynamicImage, GrayImage, ImageDecoder, ImageFormat, ImageReader,
    imageops::{FilterType, resize},
};
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Component, Path},
};

// IDs used to distinguish the standard screens and rewards. Custom markers and optional X
// buttons are permitted; every PNG declared by *any* entry is validated.
const REQUIRED: &[&str] = &[
    "travel_entry",
    "travel_list_marker",
    "travel_claim_btn",
    "travel_depart_btn",
    "travel_reward_popup",
    "travel_select_marker",
    "travel_quick_select",
    "travel_confirm_btn",
    "travel_selected_cancel",
    "upgrade",
    "offline_reward_entry",
    "jar_fairy_entry",
    "collect_dishes",
    "daily_mission",
    "camera_mission",
    "recipe_book",
    "camera_shutter",
    "camera_preview",
    "task_claim",
    "achievement_tab",
    "recipe_upgrade_btn",
    "mail_banner",
    "mail_claim_all",
    "frog_entity",
    "snail_entity",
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
    "cat_feed_x2",
    "cat_feed_normal",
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
    "event_popup_marker",
];
const MISS_CACHE_BYTES: usize = 8 * 1024 * 1024;
const FACTORS: [f64; 7] = [1., 0.95, 1.05, 0.90, 1.10, 0.85, 1.15];
const MAX_TEMPLATE_PIXELS: u64 = 1_048_576;
const MAX_BANK_PIXELS: u64 = 16_777_216;
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Manifest {
    base_width: u32,
    base_height: u32,
    templates: Vec<Definition>,
}
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Definition {
    id: String,
    file: String,
    #[serde(default)]
    variants: Vec<String>,
    #[serde(default)]
    red_dot: Option<RedDot>,
    #[serde(default)]
    color_filter: Option<ColorFilter>,
    // Ratio of the artwork capture to the base canvas. All variants share this
    // raster density; red-dot, offset and body-box coordinates are artwork pixels.
    #[serde(default = "native_scale")]
    source_scale: f64,
    #[serde(default)]
    click_offset_x: i32,
    #[serde(default)]
    click_offset_y: i32,
    #[serde(default)]
    click_bottom_box: Option<BodyBox>,
    roi: Roi,
    threshold: f64,
    #[serde(default)]
    min_saturation: f64,
    #[serde(default)]
    requires_ad_free: bool,
}
/// For an entity with a speech bubble the useful recognition patch includes sky;
/// its bottom-center body is the only part on which to sample an input point.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct BodyBox {
    width: u32,
    height: u32,
}
#[derive(Debug)]
struct Entry {
    spec: Definition,
    originals: Vec<GrayImage>,
    missing: Vec<String>,
    state: &'static str,
    region: Option<Rect>,
    variants: Vec<Scaled>,
    miss: RefCell<MissMemo>,
    locked: Cell<Option<usize>>,
}

#[derive(Debug)]
struct Scaled {
    pattern: Pattern,
    scale: f64,
    dimensions: (u32, u32),
}

/// Exact negative memo for the most recent unchanged ROI, never a time-based skip.
/// Color-sensitive patterns include RGBA as well as luma; external red-dot probes opt out.
#[derive(Debug, Default)]
struct MissMemo {
    enabled: bool,
    data: Vec<u8>,
}

fn rows(plane: &[u8], pitch: usize, roi: Rect, channels: usize) -> impl Iterator<Item = &[u8]> {
    let x = roi.x as usize * channels;
    let end = x + roi.width as usize * channels;
    plane
        .chunks_exact(pitch * channels)
        .skip(roi.y as usize)
        .take(roi.height as usize)
        .map(move |row| &row[x..end])
}

impl MissMemo {
    fn planes(frame: &FrameBuffer, roi: Rect, color: bool) -> impl Iterator<Item = &[u8]> {
        let pitch = frame.width as usize;
        rows(&frame.gray, pitch, roi, 1).chain(
            color
                .then(|| rows(&frame.rgba, pitch, roi, 4))
                .into_iter()
                .flatten(),
        )
    }
    fn unchanged(&self, frame: &FrameBuffer, roi: Rect, color: bool) -> bool {
        let mut saved = self.data.as_slice();
        self.enabled
            && !saved.is_empty()
            && Self::planes(frame, roi, color).all(|row| {
                let Some((prefix, rest)) = saved.split_at_checked(row.len()) else {
                    return false;
                };
                saved = rest;
                prefix == row
            })
            && saved.is_empty()
    }
    fn record(&mut self, frame: &FrameBuffer, roi: Rect, color: bool) {
        if self.enabled {
            self.data.clear();
            let bytes = roi.width as usize * roi.height as usize * if color { 5 } else { 1 };
            self.data.reserve_exact(bytes);
            for row in Self::planes(frame, roi, color) {
                self.data.extend_from_slice(row);
            }
        }
    }
}

/// Construct and retain on the engine thread. Reload by swapping in a freshly loaded cache.
#[derive(Debug)]
pub struct TemplateCache {
    base: (u32, u32),
    calibrate: bool,
    size: Option<(u32, u32)>,
    entries: BTreeMap<String, Entry>,
}

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::Config(msg.into())
}
fn present(path: &Path) -> Result<bool> {
    match fs::metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(invalid(format!("不是文件: {}", path.display()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
// Around native density, a 2–4% window resize can leave small UI artwork on
// its original pixel grid. Snap the nearest *auxiliary* scale to that grid;
// always keep the exact canvas-derived scale and never add another search pass.
fn calibrated_scales(base: f64, calibrate: bool) -> impl Iterator<Item = f64> {
    let mut bank = FACTORS.map(|f| base * f);
    if (0.015..=0.04).contains(&(base - 1.).abs()) {
        bank[if base > 1. { 1 } else { 2 }] = 1.;
    }
    bank.into_iter()
        .take(if calibrate { FACTORS.len() } else { 1 })
}

fn native_scale() -> f64 {
    1.0
}
fn mandatory_ad(id: &str) -> bool {
    matches!(
        id,
        "frog_prince"
            | "jar_fairy"
            | "double_reward"
            | "event_snail"
            | "butterfly"
            | "jar_fairy_entry"
            | "jar_claim_reward"
            | "offline_reward_entry"
            | "offline_reward"
            | "cat_gift_claim_all"
            | "cat_feed_x2"
            | "claim_reward"
    )
}
fn decode(path: &Path) -> Result<GrayImage> {
    let decoder = ImageReader::with_format(
        std::io::BufReader::new(fs::File::open(path)?),
        ImageFormat::Png,
    )
    .into_decoder()?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > MAX_TEMPLATE_PIXELS {
        return Err(invalid(format!("模板过大: {}", path.display())));
    }
    let rgba = DynamicImage::from_decoder(decoder)?.into_rgba8();
    if rgba.pixels().any(|p| p[3] != 255) {
        return Err(invalid(format!(
            "模板含透明像素，请从客户区裁取不透明 PNG: {}",
            path.display()
        )));
    }
    let gray = GrayImage::from_fn(w, h, |x, y| image::Luma([luma(&rgba.get_pixel(x, y).0)]));
    if gray
        .as_raw()
        .first()
        .is_none_or(|first| gray.iter().all(|v| v == first))
    {
        return Err(invalid(format!(
            "纯色模板无法计算 ZNCC: {}",
            path.display()
        )));
    }
    Ok(gray)
}

impl TemplateCache {
    pub fn load(config: &Templates) -> Result<Self> {
        let manifest: Manifest = toml::from_str(&fs::read_to_string(&config.manifest_path)?)?;
        let (bw, bh) = (manifest.base_width, manifest.base_height);
        if bw == 0 || bh == 0 || manifest.templates.is_empty() {
            return Err(invalid("模板清单缺少有效的基准尺寸或模板"));
        }
        let dir = config
            .manifest_path
            .parent()
            .ok_or_else(|| invalid("无效的模板清单路径"))?;
        let mut entries = BTreeMap::new();
        let mut source_pixels = 0;
        for mut spec in manifest.templates {
            if spec.id.is_empty()
                || !(0.125..=8.0).contains(&spec.source_scale)
                || spec
                    .click_bottom_box
                    .is_some_and(|b| b.width == 0 || b.height == 0)
                || spec
                    .red_dot
                    .is_some_and(|dot| dot.radius == 0 || dot.radius > 64)
                || !spec.roi.valid(bw, bh)
                || !(0.0..=1.).contains(&spec.min_saturation)
                || !(0. < spec.threshold && spec.threshold <= 1.)
            {
                return Err(invalid(format!("无效模板定义: {}", spec.id)));
            }
            if entries.contains_key(&spec.id) {
                return Err(invalid(format!("重复模板 ID: {}", spec.id)));
            }
            if mandatory_ad(&spec.id) && !spec.requires_ad_free {
                tracing::warn!(id=%spec.id,"强制免广告门控");
                spec.requires_ad_free = true;
            }
            let mut originals = Vec::new();
            let mut missing = Vec::new();
            let mut overridden = false;
            let mut names = std::collections::BTreeSet::new();
            for name in std::iter::once(&spec.file).chain(&spec.variants) {
                let file = Path::new(name);
                if !matches!(
                    file.components().collect::<Vec<_>>().as_slice(),
                    [Component::Normal(_)]
                ) || !file
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("png"))
                    || !names.insert(name.to_ascii_lowercase())
                {
                    return Err(invalid(format!("无效或重复 PNG: {name}")));
                }
                let over = config.override_dir.join(file);
                let normal = dir.join(file);
                let img = if present(&over)? {
                    overridden = true;
                    decode(&over)?
                } else if present(&normal)? {
                    decode(&normal)?
                } else {
                    tracing::warn!(id=%spec.id,path=%normal.display(),"缺少模板 PNG");
                    missing.push(name.clone());
                    continue;
                };
                if spec
                    .click_bottom_box
                    .is_some_and(|b| b.width > img.width() || b.height > img.height())
                {
                    return Err(invalid(format!(
                        "{}: 点击框超过 PNG 尺寸 ({name})",
                        spec.id
                    )));
                }
                source_pixels += img.as_raw().len() as u64;
                if source_pixels > MAX_BANK_PIXELS {
                    return Err(invalid("模板原图总大小过大"));
                }
                originals.push(img);
            }
            let state = if !missing.is_empty() {
                "缺失"
            } else if overridden {
                "覆盖生效"
            } else {
                "已就绪"
            };
            entries.insert(
                spec.id.clone(),
                Entry {
                    spec,
                    originals,
                    missing,
                    miss: RefCell::default(),
                    state,
                    region: None,
                    variants: Vec::new(),
                    locked: Cell::new(None),
                },
            );
        }
        Ok(Self {
            base: (bw, bh),
            calibrate: config.calibration_enabled,
            size: None,
            entries,
        })
    }
    pub fn statuses(&self) -> Vec<String> {
        self.entries
            .values()
            .map(|e| {
                format!(
                    "{} · {} · {:?} · 阈值 {:.2} · 需免广告 {}",
                    e.spec.id,
                    e.state,
                    e.spec.roi.anchor,
                    e.spec.threshold,
                    if e.spec.requires_ad_free {
                        "是"
                    } else {
                        "否"
                    }
                )
            })
            .collect()
    }
    pub fn validate_complete(&self) -> Result<()> {
        let mut missing: Vec<_> = REQUIRED
            .iter()
            .copied()
            .filter(|id| !self.entries.contains_key(*id))
            .collect();
        missing.extend(
            self.entries
                .values()
                .flat_map(|e| e.missing.iter().map(String::as_str)),
        );
        if missing.is_empty() {
            Ok(())
        } else {
            Err(invalid(format!(
                "模板清单或 PNG 不完整: {}",
                missing.join(", ")
            )))
        }
    }
    /// False until prepare succeeds and this template fits the current projected ROI.
    pub fn is_ready(&self, id: &str) -> bool {
        self.size.is_some() && self.entries.get(id).is_some_and(|e| !e.variants.is_empty())
    }
    /// Unknown actions fail closed.
    pub fn requires_ad_free(&self, id: &str) -> bool {
        self.entries.get(id).is_none_or(|e| e.spec.requires_ad_free)
    }
    pub fn prepare(&mut self, width: u32, height: u32) -> Result<()> {
        // The stock thresholds are calibrated against one triangle bank; no second
        // filter pass on the scan path. See docs/reward-calibration.md for A/B data.
        self.prepare_with_filter(width, height, FilterType::Triangle)
    }
    // Test comparison constructs independent banks; production always uses a single kernel.
    pub(super) fn prepare_with_filter(
        &mut self,
        width: u32,
        height: u32,
        filter: FilterType,
    ) -> Result<()> {
        if self.size == Some((width, height)) {
            return Ok(());
        }
        self.size = None;
        if width == 0 || height == 0 {
            return Err(invalid("客户区尺寸为零"));
        }
        let (bw, bh) = self.base;
        let scale = (f64::from(width) / f64::from(bw)).min(f64::from(height) / f64::from(bh));
        let mut bank_pixels = 0;
        let mut miss_budget = MISS_CACHE_BYTES;
        for e in self.entries.values_mut() {
            e.variants.clear();
            e.locked.set(None);
            e.region = e.spec.roi.project(bw, bh, width, height);
            *e.miss.get_mut() = MissMemo::default();
            let Some(region) = e.region else {
                continue;
            };
            // Never treat an incomplete set of reward/page appearances as a ready detector.
            if !e.missing.is_empty() {
                continue;
            }
            for original in &e.originals {
                let mut seen = Vec::with_capacity(FACTORS.len());
                for raster_scale in calibrated_scales(scale / e.spec.source_scale, self.calibrate) {
                    let w = (f64::from(original.width()) * raster_scale).round().max(1.) as u32;
                    let h = (f64::from(original.height()) * raster_scale)
                        .round()
                        .max(1.) as u32;
                    if w > region.width || h > region.height || seen.contains(&(w, h)) {
                        continue;
                    }
                    seen.push((w, h));
                    let pixels = u64::from(w) * u64::from(h);
                    if pixels > MAX_TEMPLATE_PIXELS || bank_pixels + pixels > MAX_BANK_PIXELS {
                        return Err(invalid(format!("缩放模板缓存超出像素预算: {}", e.spec.id)));
                    }
                    bank_pixels += pixels;
                    let img = resize(original, w, h, filter);
                    if let Some(pattern) = Pattern::new(img, width) {
                        e.variants.push(Scaled {
                            pattern,
                            scale: raster_scale,
                            dimensions: (w, h),
                        });
                    }
                }
            }
            let bytes = u64::from(region.width) * u64::from(region.height);
            let channels = if e.spec.min_saturation > 0. || e.spec.color_filter.is_some() {
                5
            } else {
                1
            };
            e.miss.get_mut().enabled = e.variants.len() > 1
                && e.spec.red_dot.is_none()
                && bytes <= (miss_budget.min(MISS_CACHE_BYTES / 4) / channels) as u64;
            if e.miss.get_mut().enabled {
                miss_budget -= bytes as usize * channels;
            }
        }
        self.size = Some((width, height));
        Ok(())
    }
    pub fn detect(&self, id: &str, frame: &FrameBuffer) -> Option<Rect> {
        self.detect_scored(id, frame).map(|(r, _score)| r)
    }
    /// Highest accepted full-resolution ZNCC, after per-ID geometry and color gates.
    pub fn detect_scored(&self, id: &str, frame: &FrameBuffer) -> Option<(Rect, f64)> {
        if self.size != Some((frame.width, frame.height)) || !frame.valid() {
            return None;
        }
        if id == "cat_gift_done_marker" && !super::gift_card_visible(frame) {
            return None;
        }
        let e = self.entries.get(id)?;
        let region = e.region?;
        let color = e.spec.min_saturation > 0. || e.spec.color_filter.is_some();
        if e.miss.borrow().unchanged(frame, region, color) {
            return None;
        }
        let search = |p: &Scaled| {
            p.pattern.search(
                frame,
                region,
                e.spec.threshold,
                e.spec.min_saturation,
                e.spec.red_dot.map(|d| d.scaled(p.scale)),
                e.spec.color_filter,
            )
        };
        let preferred = e.locked.get();
        let mut best = None;
        let mut score = -1.;
        // Try last successful appearance/scale first, but never lock out other appearances.
        for i in preferred
            .into_iter()
            .chain((0..e.variants.len()).filter(|i| Some(*i) != preferred))
        {
            let p = &e.variants[i];
            if let Some((r, s)) = search(p)
                && s > score
            {
                best = Some((i, r));
                score = s;
                if s >= 1. - 1e-10 {
                    break;
                }
            }
        }
        let Some((index, r)) = best else {
            e.miss.borrow_mut().record(frame, region, color);
            return None;
        };
        e.locked.set(Some(index));
        Some((r, score))
    }
    /// Translate a raw match on the prepared game canvas (not the entire client).
    /// Returns the intersection, not a point clamped onto the nearest unrelated button.
    pub fn action_rect(&self, id: &str, detected: Rect) -> Option<Rect> {
        let (w, h) = self.size?;
        let e = self.entries.get(id)?;
        if detected.x.checked_add(detected.width)? > w
            || detected.y.checked_add(detected.height)? > h
        {
            return None;
        }
        let same_size = |p: &&Scaled| p.dimensions == (detected.width, detected.height);
        let scale = e
            .locked
            .get()
            .and_then(|i| e.variants.get(i))
            .filter(same_size)
            .or_else(|| e.variants.iter().find(same_size))?
            .scale;
        if id == "collect_dishes" {
            return super::roi::first_dish_slot(w, h);
        }
        let detected = if let Some(body) = e.spec.click_bottom_box {
            let resized = |dim: u32| (f64::from(dim) * scale).round().max(1.) as u32;
            let width = resized(body.width).min(detected.width);
            let height = resized(body.height).min(detected.height);
            Rect {
                x: detected.x + (detected.width - width) / 2,
                y: detected.y + (detected.height - height),
                width,
                height,
            }
        } else {
            detected
        };
        let translate = |lo: u32, len: u32, delta: i32, limit: u32| {
            let start = i64::from(lo).saturating_add((f64::from(delta) * scale).round() as i64);
            let end = start
                .saturating_add(i64::from(len))
                .clamp(0, i64::from(limit));
            let start = start.clamp(0, i64::from(limit));
            (end > start).then_some((start as u32, (end - start) as u32))
        };
        let (x, width) = translate(detected.x, detected.width, e.spec.click_offset_x, w)?;
        let (y, height) = translate(detected.y, detected.height, e.spec.click_offset_y, h)?;
        Some(Rect {
            x,
            y,
            width,
            height,
        })
    }
}
