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
    #[serde(default)]
    click_roi: Option<Roi>,
    roi: Roi,
    threshold: f64,
    #[serde(default)]
    min_saturation: f64,
    #[serde(default)]
    gradient_weight: f64,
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
    originals: Vec<Artwork>,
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
    half: RefCell<Vec<u8>>,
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

// On snow, the translucent shutter contains almost entirely map artwork.
// Sample the thin cyan rim and its two flanks at the expected tap location.
// A solid cyan control, a lone reward bubble or a dimmed rim must fail.
fn shutter_ring(frame: &FrameBuffer, core: Rect) -> bool {
    let scale = (f64::from(frame.width) / 522.).min(f64::from(frame.height) / 930.);
    let cx = core.x + core.width / 2;
    let cy = core.y + core.height / 2;
    let mut missing = 0;
    for i in 0..16 {
        let (dy, dx) = (f64::from(i) * std::f64::consts::FRAC_PI_8).sin_cos();
        let cyan = |radius: i32| {
            let offset = |d: f64| (d * f64::from(radius) * scale).round() as i32;
            let (Some(x), Some(y)) = (
                cx.checked_add_signed(offset(dx)),
                cy.checked_add_signed(offset(dy)),
            ) else {
                return false;
            };
            if x >= frame.width || y >= frame.height {
                return false;
            }
            let [r, g, b, _] = frame.rgba.as_chunks::<4>().0[(y * frame.width + x) as usize];
            g > 195 && b > 195 && g.min(b).saturating_sub(r) >= 95
        };
        if cyan(31) || cyan(46) || !(35..=42).any(cyan) {
            missing += 1;
            if missing > 2 {
                return false;
            }
        }
    }
    true
}

// A play icon alone correlates strongly with the full pass template.
// Require the blue ticket on the left AND the teal infinity on the right.
fn pass_ticket(frame: &FrameBuffer, r: Rect) -> bool {
    let mut blue = 0;
    let mut teal = 0;
    for y in r.y..r.y + r.height {
        for x in r.x..r.x + r.width {
            let [red, g, b, _] = frame.rgba.as_chunks::<4>().0[(y * frame.width + x) as usize];
            if x < r.x + r.width / 2 {
                blue +=
                    u32::from(b > 210 && b.saturating_sub(red) > 35 && b.saturating_sub(g) > 12);
            } else {
                teal += u32::from(
                    g.max(b) < 195 && g.saturating_sub(red) > 35 && b.saturating_sub(red) > 25,
                );
            }
        }
    }
    blue.min(teal) * 50 >= r.width * r.height
}

fn mandatory_ad(id: &str) -> bool {
    matches!(
        id,
        "daily_menu_hud"
            | "daily_gem_hud"
            | "daily_chest_entry"
            | "daily_chest_ad"
            | "daily_gem_ad"
            | "frog_prince"
            | "fairy_bottle"
            | "fairy_bottle_glow"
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
            | "santa_reward_x2"
            | "claim_reward"
    )
}
#[derive(Debug)]
struct Artwork {
    gray: GrayImage,
    alpha: Option<GrayImage>,
}
impl Artwork {
    fn scaled(&self, w: u32, h: u32, filter: FilterType) -> (GrayImage, Option<GrayImage>) {
        let Some(alpha) = &self.alpha else {
            return (resize(&self.gray, w, h, filter), None);
        };
        if (w, h) == self.gray.dimensions() {
            return (self.gray.clone(), Some(alpha.clone()));
        }
        // Sixteen-bit products retain precision even for antialiased edge pixels.
        let premul = image::ImageBuffer::from_fn(self.gray.width(), self.gray.height(), |x, y| {
            image::Luma([u16::from(self.gray[(x, y)][0]) * u16::from(alpha[(x, y)][0])])
        });
        let alpha = resize(alpha, w, h, filter);
        let scaled = resize(&premul, w, h, filter);
        let gray = GrayImage::from_fn(w, h, |x, y| {
            let a = u32::from(alpha[(x, y)][0]);
            image::Luma([((u32::from(scaled[(x, y)][0]) + a / 2) / a.max(1)).min(255) as u8])
        });
        (gray, Some(alpha))
    }
}
fn decode(path: &Path) -> Result<Artwork> {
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
    let alpha = rgba
        .pixels()
        .any(|p| p[3] != 255)
        .then(|| GrayImage::from_fn(w, h, |x, y| image::Luma([rgba[(x, y)][3]])));
    let gray = GrayImage::from_fn(w, h, |x, y| image::Luma([luma(&rgba[(x, y)].0)]));
    let mut values = gray
        .iter()
        .enumerate()
        .filter(|(i, _)| alpha.as_ref().is_none_or(|a| a.as_raw()[*i] >= 128))
        .map(|(_, v)| *v);
    let first = values.next();
    if (alpha.is_some() && rgba.pixels().filter(|p| p[3] >= 128).take(8).count() < 8)
        || !values.any(|v| Some(v) != first)
    {
        return Err(invalid(format!(
            "前景像素不足或纯色模板无法计算 ZNCC: {}",
            path.display()
        )));
    }
    Ok(Artwork { gray, alpha })
}

#[derive(Debug, serde::Serialize)]
pub struct TemplateDiagnostic {
    pub id: String,
    pub threshold: f64,
    pub roi: Rect,
    pub matched: bool,
    pub matched_score: Option<f64>,
    pub matched_rect: Option<Rect>,
    pub action_rect: Option<Rect>,
    pub best_raw_score: Option<f64>,
    pub best_raw_rect: Option<Rect>,
    pub passed_threshold: Option<bool>,
    pub passed_red_dot: Option<bool>,
    pub passed_color_filter: Option<bool>,
    pub passed_saturation: Option<bool>,
}
impl TemplateCache {
    pub fn threshold(&self, id: &str) -> Option<f64> {
        self.entries.get(id).map(|e| e.spec.threshold)
    }
    pub fn diagnose_frame(&self, frame: &FrameBuffer) -> Vec<TemplateDiagnostic> {
        use super::matcher::Gates;
        if !frame.valid() || self.size != Some((frame.width, frame.height)) {
            return vec![];
        }
        let mut result = vec![];
        for (id, e) in &self.entries {
            let Some(roi) = e.region else { continue };
            if e.variants.is_empty() {
                continue;
            }
            let hit = self.detect_scored(id, frame);
            let action_rect = hit.and_then(|(r, _)| self.action_rect(id, r));
            let mut raw = None;
            if hit.is_none() {
                for p in &e.variants {
                    if let Some((r, score)) =
                        p.pattern
                            .best_raw(frame, roi, raw.map_or(0.35, |(_, s, _)| s))
                        && raw.is_none_or(|(_, prev, _)| score > prev)
                    {
                        let flags = p.pattern.gate_results(
                            frame,
                            r,
                            Gates {
                                threshold: e.spec.threshold,
                                min_sat: e.spec.min_saturation,
                                dot: e.spec.red_dot.map(|d| d.scaled(p.scale)),
                                filter: e.spec.color_filter,
                            },
                        );
                        raw = Some((r, score, flags));
                    }
                }
            }
            result.push(TemplateDiagnostic {
                id: id.clone(),
                threshold: e.spec.threshold,
                roi,
                matched: hit.is_some(),
                matched_score: hit.map(|(_, s)| s),
                matched_rect: hit.map(|(r, _)| r),
                action_rect,
                best_raw_score: raw.map(|(_, s, _)| s),
                best_raw_rect: raw.map(|(r, _, _)| r),
                passed_threshold: raw.map(|(_, s, _)| s >= e.spec.threshold),
                passed_red_dot: raw.map(|(_, _, f)| f.0),
                passed_color_filter: raw.map(|(_, _, f)| f.1),
                passed_saturation: raw.map(|(_, _, f)| f.2),
            });
        }
        result
    }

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
                || spec.click_roi.is_some_and(|r| !r.valid(bw, bh))
                || !spec.roi.valid(bw, bh)
                || !(0.0..=1.).contains(&spec.gradient_weight)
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
                    .is_some_and(|b| b.width > img.gray.width() || b.height > img.gray.height())
                {
                    return Err(invalid(format!(
                        "{}: 点击框超过 PNG 尺寸 ({name})",
                        spec.id
                    )));
                }
                source_pixels += img.gray.len() as u64;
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
            half: RefCell::default(),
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
        if width == 0 || height == 0 || width.checked_mul(height).is_none() {
            return Err(invalid("客户区尺寸无效"));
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
                    let w = (f64::from(original.gray.width()) * raster_scale)
                        .round()
                        .max(1.) as u32;
                    let h = (f64::from(original.gray.height()) * raster_scale)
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
                    let (img, alpha) = original.scaled(w, h, filter);
                    if let Some(pattern) =
                        Pattern::new(img, alpha.as_ref(), width, region, e.spec.gradient_weight)
                    {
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
    /// Count distinct rows in a button column. Suppress the entire vertical band of
    /// each hit across all template scales, then search above and below it.
    pub fn count(&self, id: &str, frame: &FrameBuffer) -> usize {
        if self.size != Some((frame.width, frame.height)) || !frame.valid() {
            return 0;
        }
        let Some((entry, region)) = self.entries.get(id).and_then(|e| Some((e, e.region?))) else {
            return 0;
        };
        let mut regions = vec![region];
        let mut count = 0;
        while let Some(area) = regions.pop() {
            if let Some((hit, _)) = self.static_match(entry, frame, area) {
                count += 1;
                let bottom = hit.y + hit.height;
                if hit.y > area.y {
                    regions.push(Rect {
                        height: hit.y - area.y,
                        ..area
                    });
                }
                if bottom < area.y + area.height {
                    regions.push(Rect {
                        y: bottom,
                        height: area.y + area.height - bottom,
                        ..area
                    });
                }
            }
        }
        count
    }
    /// Prefer the highest accepted full-resolution ZNCC. Binary butterfly
    /// and shutter-ring fallbacks have an acceptance score of 1.0.
    pub fn detect_scored(&self, id: &str, frame: &FrameBuffer) -> Option<(Rect, f64)> {
        if self.size != Some((frame.width, frame.height)) || !frame.valid() {
            return None;
        }
        if id == "cat_gift_done_marker" && !super::gift_card_visible(frame) {
            return None;
        }
        let e = self.entries.get(id)?;
        let region = e.region?;
        if id == "camera_shutter" {
            let core =
                e.spec
                    .click_roi?
                    .project(self.base.0, self.base.1, frame.width, frame.height)?;
            if e.variants.is_empty() || !shutter_ring(frame, core) {
                return None;
            }
            return self.static_match(e, frame, region).or(Some((core, 1.0)));
        }
        if matches!(id, "daily_gem_ticket" | "daily_chest_ad") {
            return self
                .static_match(e, frame, region)
                .filter(|(r, _)| pass_ticket(frame, *r));
        }
        self.static_match(e, frame, region).or_else(|| {
            if id != "butterfly_entity" || e.variants.is_empty() {
                return None;
            }
            super::butterfly::locate(frame)
                .filter(|r| super::butterfly::in_region(*r, region))
                .map(|core| (core, 1.0))
        })
    }

    fn static_match(&self, e: &Entry, frame: &FrameBuffer, region: Rect) -> Option<(Rect, f64)> {
        let color = e.spec.min_saturation > 0. || e.spec.color_filter.is_some();
        if e.region == Some(region) && e.miss.borrow().unchanged(frame, region, color) {
            return None;
        }
        let mut half = self.half.borrow_mut();
        let mut filled = false;
        let mut search = |p: &Scaled| {
            if !filled && p.pattern.uses_pyramid() {
                super::matcher::downsample(frame, region, &mut half);
                filled = true;
            }
            p.pattern.search(
                frame,
                region,
                &half,
                super::matcher::Gates {
                    threshold: e.spec.threshold,
                    min_sat: e.spec.min_saturation,
                    dot: e.spec.red_dot.map(|d| d.scaled(p.scale)),
                    filter: e.spec.color_filter,
                },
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
            if e.region == Some(region) {
                e.miss.borrow_mut().record(frame, region, color);
            }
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
        if id == "camera_shutter" && !e.variants.is_empty() {
            let core = e.spec.click_roi?.project(self.base.0, self.base.1, w, h)?;
            if detected == core {
                return Some(core);
            }
        }
        let same_size = |p: &&Scaled| p.dimensions == (detected.width, detected.height);
        let variant = e
            .locked
            .get()
            .and_then(|i| e.variants.get(i))
            .filter(same_size)
            .or_else(|| e.variants.iter().find(same_size));
        let Some(variant) = variant else {
            // The pulse locator already returns a final click core, independent of template size.
            return (id == "butterfly_entity"
                && !e.variants.is_empty()
                && super::butterfly::is_click_core(detected, w, h)
                && super::butterfly::in_region(detected, e.region?))
            .then_some(detected);
        };
        let scale = variant.scale;
        if let Some(target) = e.spec.click_roi {
            return target.project(self.base.0, self.base.1, w, h);
        }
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

#[cfg(test)]
mod mask_tests {
    use super::*;
    #[test]
    fn transparent_rgb_cannot_bleed_into_resized_foreground() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("mask.png");
        let mut first = None;
        for background in [0, 255] {
            image::RgbaImage::from_fn(20, 20, |x, y| {
                let alpha = if (4..15).contains(&x) && y > 3 {
                    if x == 4 { 130 } else { 255 }
                } else {
                    0
                };
                let v = if alpha == 0 {
                    background
                } else {
                    (x * 9 + y * 5) as u8
                };
                image::Rgba([v, v, v, alpha])
            })
            .save(&path)?;
            let scaled = decode(&path)?.scaled(17, 23, FilterType::Triangle);
            if let Some(reference) = &first {
                assert_eq!(&scaled, reference);
            } else {
                first = Some(scaled);
            }
        }
        for n in [0, 4, 12] {
            image::RgbaImage::from_fn(10, 10, |x, y| {
                let fg = y * 10 + x < n;
                image::Rgba([
                    if fg { 20 } else { x as u8 },
                    40,
                    20,
                    if fg { 255 } else { 0 },
                ])
            })
            .save(&path)?;
            assert!(decode(&path).is_err());
        }
        Ok(())
    }
}
