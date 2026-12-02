use std::{
    io,
    path::{Path, PathBuf},
    process::Command as ProcessCommand,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use super::{
    Command, Console, editor,
    style::{
        ActionIcon, Palette, Tone, callout, card, card_with_header, page_header, pill,
        primary_button, secondary_button, segmented_choice, stat_tile, status_dot, stroke,
        subtle_well,
    },
};
use crate::error::{AppError, Result};
use eframe::egui::{
    self, ColorImage, Context, CornerRadius, Frame, Margin, RichText, Sense, StrokeKind,
    TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use image::{GenericImageView, ImageReader, Limits};

struct Thumbnail {
    image: ColorImage,
    original: (u32, u32),
}

fn thumbnail(path: &Path) -> Result<Thumbnail> {
    let mut reader = ImageReader::open(path)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 << 20);
    reader.limits(limits);
    let frame = reader.decode()?;
    let original = frame.dimensions();
    let small = frame
        .thumbnail(original.0.min(540), original.1.min(360))
        .into_rgba8();
    let image = ColorImage::from_rgba_unmultiplied(
        [small.width() as usize, small.height() as usize],
        small.as_raw(),
    );
    Ok(Thumbnail { image, original })
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum TemplateFilter {
    #[default]
    All,
    Missing,
    Overridden,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TemplateState {
    Ready,
    Overridden,
    Missing,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
struct TemplateRow<'a> {
    id: &'a str,
    state_label: &'a str,
    state: TemplateState,
    anchor: Option<&'a str>,
    threshold: Option<&'a str>,
    requires_ad_free: Option<bool>,
    raw: &'a str,
}

impl<'a> TemplateRow<'a> {
    fn parse(raw: &'a str) -> Self {
        let mut parts = raw.split(" · ");
        if let (Some(id), Some(state_label), Some(anchor), Some(thresh), Some(ad)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) && parts.next().is_none()
        {
            let state = match state_label {
                "已就绪" => TemplateState::Ready,
                "覆盖生效" => TemplateState::Overridden,
                "缺失" => TemplateState::Missing,
                _ => TemplateState::Unknown,
            };
            let threshold = thresh.strip_prefix("阈值 ").unwrap_or(thresh);
            let requires_ad_free = ad.strip_prefix("需免广告 ").and_then(|v| match v {
                "是" => Some(true),
                "否" => Some(false),
                _ => None,
            });
            Self {
                id,
                state_label,
                state,
                anchor: Some(anchor),
                threshold: Some(threshold),
                requires_ad_free,
                raw,
            }
        } else {
            let state = if raw.contains("缺失") {
                TemplateState::Missing
            } else if raw.contains("覆盖生效") {
                TemplateState::Overridden
            } else if raw.contains("已就绪") {
                TemplateState::Ready
            } else {
                TemplateState::Unknown
            };
            Self {
                id: raw,
                state_label: "",
                state,
                anchor: None,
                threshold: None,
                requires_ad_free: None,
                raw,
            }
        }
    }
}

pub(super) fn summarize_templates(entries: &[String]) -> (usize, usize, usize, usize) {
    let total = entries.len();
    let mut missing = 0;
    let mut overridden = 0;
    for entry in entries {
        match TemplateRow::parse(entry).state {
            TemplateState::Missing => missing += 1,
            TemplateState::Overridden => overridden += 1,
            TemplateState::Ready | TemplateState::Unknown => {}
        }
    }
    let ready = total.saturating_sub(missing);
    (total, ready, missing, overridden)
}

#[derive(Default)]
pub(super) struct Samples {
    path: Option<PathBuf>,
    pending: bool,
    inflight: Option<Receiver<Result<Thumbnail>>>,
    preview: Option<(TextureHandle, (u32, u32))>,
    preview_error: bool,
    filter: TemplateFilter,
    search: String,
}

impl Samples {
    pub(super) fn captured(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.pending = true;
        self.preview = None;
        self.preview_error = false;
    }

    // Decode only on this tab, at most one job at a time. A burst of hotkey
    // captures supersedes the in-flight result, even for reused filenames.
    fn update(&mut self, ctx: &Context) -> Result<()> {
        if let Some(rx) = &self.inflight {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => Err(AppError::Ui("缩略图线程意外退出".into())),
            };
            self.inflight = None;
            if !self.pending {
                self.preview_error = result.is_err();
                let thumb = result?;
                self.preview = Some((
                    ctx.load_texture("capture-thumb", thumb.image, TextureOptions::LINEAR),
                    thumb.original,
                ));
            } else if let Err(err) = result {
                tracing::warn!(%err, "上次截图预览失败");
            }
        }
        if self.pending
            && let Some(path) = self.path.clone()
        {
            self.pending = false;
            let (tx, rx) = mpsc::sync_channel(1);
            let wake = ctx.clone();
            match thread::Builder::new()
                .name("capture-preview".into())
                .spawn(move || {
                    let result = thumbnail(&path);
                    if tx.send(result).is_err() {
                        tracing::warn!("缩略图接收端已关闭");
                    }
                    wake.request_repaint();
                }) {
                Ok(_job) => self.inflight = Some(rx),
                Err(err) => {
                    self.preview_error = true;
                    return Err(err.into());
                }
            }
        }
        Ok(())
    }

    fn show(&self, ui: &mut Ui) {
        let p = Palette::from_ui(ui);
        let Some(path) = &self.path else {
            subtle_well(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("尚无采样截图")
                            .size(13.5)
                            .strong()
                            .color(p.ink_secondary),
                    );
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new("点击上方「截取客户区画面」或按下快速截图热键后，这里将显示无损预览与悬停坐标标注。")
                            .size(12.0)
                            .color(p.ink_muted),
                    );
                    ui.add_space(10.0);
                });
            });
            return;
        };

        subtle_well(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(path.display().to_string())
                        .monospace()
                        .size(11.8)
                        .color(p.ink_secondary),
                );
                if let Some((_, (w, h))) = &self.preview {
                    pill(ui, &format!("{w} × {h} px · PNG 无损"), Tone::Accent, false);
                }
            });

            ui.add_space(8.0);

            if let Some((texture, (w, h))) = &self.preview {
                let size = texture.size_vec2();
                let scale = (ui.available_width() / size.x.max(1.0)).min(1.0);
                let display_size = size * scale;
                let frame_resp = Frame::new()
                    .fill(p.log_bg)
                    .stroke(stroke(1.0, p.border_strong))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Image::new(texture)
                                .fit_to_exact_size(display_size)
                                .sense(Sense::hover()),
                        )
                    });
                let img_resp = frame_resp.inner;
                ui.add_space(6.0);
                if let Some(pointer) = img_resp.hover_pos()
                    && img_resp.rect.contains(pointer)
                {
                    let rel_x = ((pointer.x - img_resp.rect.left())
                        / img_resp.rect.width().max(1.0))
                    .clamp(0.0, 1.0);
                    let rel_y = ((pointer.y - img_resp.rect.top())
                        / img_resp.rect.height().max(1.0))
                    .clamp(0.0, 1.0);
                    let px = (rel_x * *w as f32).round().min(w.saturating_sub(1) as f32) as u32;
                    let py = (rel_y * *h as f32).round().min(h.saturating_sub(1) as f32) as u32;
                    let painter = ui.painter();
                    let guide = stroke(1.0, p.accent.linear_multiply(0.85));
                    painter.line_segment(
                        [
                            pos2(img_resp.rect.left(), pointer.y),
                            pos2(img_resp.rect.right(), pointer.y),
                        ],
                        guide,
                    );
                    painter.line_segment(
                        [
                            pos2(pointer.x, img_resp.rect.top()),
                            pos2(pointer.x, img_resp.rect.bottom()),
                        ],
                        guide,
                    );
                    painter.circle_stroke(pointer, 4.0, stroke(1.4, p.accent));
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, &format!("像素坐标 ({px}, {py})"), Tone::Accent, false);
                        pill(
                            ui,
                            &format!("归一化 ({rel_x:.3}, {rel_y:.3})"),
                            Tone::Muted,
                            false,
                        );
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, "悬停预览图查看十字准星与原图坐标", Tone::Muted, false);
                    });
                }
            } else if self.preview_error {
                callout(
                    ui,
                    Tone::Warm,
                    "未能读取预览；请检查原图文件是否存在或损坏。",
                );
            } else {
                ui.label(
                    RichText::new("正在后台生成缩略图…")
                        .size(12.2)
                        .color(p.ink_muted),
                );
            }
        });
    }
}

fn open_directory(path: &Path) -> io::Result<()> {
    let folder = path.canonicalize()?;
    if !folder.is_dir() {
        return Err(io::Error::other("指定的位置不是目录"));
    }
    ProcessCommand::new("explorer.exe").arg(folder).spawn()?;
    Ok(())
}

impl Console {
    pub(super) fn template_page(&mut self, ui: &mut Ui) {
        let p = Palette::from_ui(ui);
        page_header(
            ui,
            "04  /  TEMPLATES & SAMPLING",
            "模板与采样",
            "截取原始客户区无损画面，核对模板就绪状态、覆盖生效情况与采样坐标。",
        );

        if let Err(err) = self.samples.update(ui.ctx()) {
            self.notify(true, format!("截图预览失败：{err}"));
        }

        let (total, ready, missing, overridden) = summarize_templates(&self.templates);
        let ready_ratio = if total > 0 {
            Some(ready as f32 / total as f32)
        } else {
            None
        };

        let ready_value = format!("{ready} / {total}");
        let ready_caption = if total == 0 {
            "等待清单加载"
        } else if missing == 0 {
            "全部模板可用"
        } else {
            "存在缺失条目"
        };
        let ready_tone = if missing == 0 && total > 0 {
            Tone::Accent
        } else if missing > 0 {
            Tone::Warm
        } else {
            Tone::Muted
        };
        let overridden_value = overridden.to_string();
        let overridden_tone = if overridden > 0 {
            Tone::Accent
        } else {
            Tone::Muted
        };
        let missing_value = missing.to_string();
        let missing_caption = if missing == 0 {
            "清单校验完整"
        } else {
            "请检查 PNG 文件名"
        };
        let missing_tone = if missing > 0 {
            Tone::Danger
        } else {
            Tone::Muted
        };

        if ui.available_width() >= 560.0 {
            ui.columns(3, |cols| {
                stat_tile(
                    &mut cols[0],
                    "模板就绪总数",
                    &ready_value,
                    ready_caption,
                    ready_tone,
                    ready_ratio,
                );
                stat_tile(
                    &mut cols[1],
                    "本地覆盖生效",
                    &overridden_value,
                    "来自本地覆盖目录",
                    overridden_tone,
                    None,
                );
                stat_tile(
                    &mut cols[2],
                    "缺失模板",
                    &missing_value,
                    missing_caption,
                    missing_tone,
                    None,
                );
            });
        } else {
            stat_tile(
                ui,
                "模板就绪总数",
                &ready_value,
                ready_caption,
                ready_tone,
                ready_ratio,
            );
            ui.add_space(8.0);
            stat_tile(
                ui,
                "本地覆盖生效",
                &overridden_value,
                "来自本地覆盖目录",
                overridden_tone,
                None,
            );
            ui.add_space(8.0);
            stat_tile(
                ui,
                "缺失模板",
                &missing_value,
                missing_caption,
                missing_tone,
                None,
            );
        }

        ui.add_space(10.0);

        card(
            ui,
            "采样截图与标注预览",
            Some("从彩色可点击状态裁切小块 PNG，文件名须与清单定义一致"),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, "截取客户区画面", Some(ActionIcon::Camera)).clicked()
                    {
                        self.send(Command::Capture);
                    }
                    if secondary_button(ui, "重新加载模板", Some(ActionIcon::Refresh))
                        .on_hover_text("使用引擎当前已应用的配置重新加载模板")
                        .clicked()
                    {
                        self.send(Command::ReloadTemplates);
                    }
                    if secondary_button(ui, "打开模板目录", Some(ActionIcon::Folder)).clicked()
                    {
                        let dir = self
                            .draft
                            .templates
                            .manifest_path
                            .parent()
                            .filter(|path| !path.as_os_str().is_empty())
                            .unwrap_or(Path::new("."));
                        if let Err(err) = open_directory(dir) {
                            self.notify(true, format!("无法打开模板目录：{err}"));
                        }
                    }
                });
                ui.add_space(10.0);
                self.samples.show(ui);
            },
        );

        ui.add_space(10.0);
        self.dirty |= editor::template_options(ui, &mut self.draft);
        ui.add_space(10.0);

        card_with_header(
            ui,
            "引擎中的模板清单",
            Some("模板 ID · 加载状态 · 锚点 · 匹配阈值 · 免广要求"),
            |ui| {
                if total == 0 {
                    pill(ui, "未加载", Tone::Muted, false);
                } else if missing == 0 {
                    pill(
                        ui,
                        &format!("全部就绪 {ready} / {total}"),
                        Tone::Accent,
                        true,
                    );
                } else {
                    pill(
                        ui,
                        &format!("就绪 {ready} / {total} · 缺失 {missing}"),
                        Tone::Warm,
                        true,
                    );
                }
            },
            |ui| {
                if self.templates.is_empty() {
                    callout(
                        ui,
                        Tone::Muted,
                        "尚无清单数据。请检查清单路径后点击「重新加载模板」，详细错误会显示在日志中。",
                    );
                    return;
                }

                ui.horizontal_wrapped(|ui| {
                    segmented_choice(
                        ui,
                        &mut self.samples.filter,
                        &[
                            (TemplateFilter::All, "全部", None),
                            (TemplateFilter::Missing, "仅缺失", None),
                            (TemplateFilter::Overridden, "覆盖生效", None),
                        ],
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.samples.search)
                            .hint_text("筛选模板 ID 或锚点…")
                            .desired_width(210.0),
                    );
                });

                ui.add_space(8.0);

                let needle = self.samples.search.trim().to_ascii_lowercase();
                let filtered: Vec<TemplateRow<'_>> = self
                    .templates
                    .iter()
                    .map(|raw| TemplateRow::parse(raw))
                    .filter(|row| match self.samples.filter {
                        TemplateFilter::All => true,
                        TemplateFilter::Missing => row.state == TemplateState::Missing,
                        TemplateFilter::Overridden => row.state == TemplateState::Overridden,
                    })
                    .filter(|row| {
                        needle.is_empty() || row.raw.to_ascii_lowercase().contains(&needle)
                    })
                    .collect();

                Frame::new()
                    .fill(p.log_bg)
                    .stroke(stroke(1.0, p.border))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if filtered.is_empty() {
                            ui.label(
                                RichText::new("当前筛选条件下没有匹配的模板条目。")
                                    .size(12.2)
                                    .color(p.ink_muted),
                            );
                            return;
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("template-manifest-list")
                            .max_height(320.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (idx, row) in filtered.iter().enumerate() {
                                    let row_bg = if idx % 2 == 1 {
                                        p.surface.linear_multiply(0.55)
                                    } else {
                                        egui::Color32::TRANSPARENT
                                    };
                                    let (state_tone, state_dot_col) = match row.state {
                                        TemplateState::Ready => (Tone::Accent, p.accent),
                                        TemplateState::Overridden => (Tone::Accent, p.accent_hover),
                                        TemplateState::Missing => (Tone::Danger, p.danger),
                                        TemplateState::Unknown => (Tone::Muted, p.ink_muted),
                                    };
                                    let resp = Frame::new()
                                        .fill(row_bg)
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.horizontal_wrapped(|ui| {
                                                status_dot(ui, state_dot_col, false);
                                                ui.label(
                                                    RichText::new(row.id)
                                                        .monospace()
                                                        .size(12.2)
                                                        .color(
                                                            if row.state == TemplateState::Missing {
                                                                p.danger_ink
                                                            } else {
                                                                p.ink_primary
                                                            },
                                                        ),
                                                );
                                                if !row.state_label.is_empty() {
                                                    pill(ui, row.state_label, state_tone, false);
                                                }
                                                if let Some(anchor) = row.anchor {
                                                    pill(ui, anchor, Tone::Muted, false);
                                                }
                                                if let Some(threshold) = row.threshold {
                                                    ui.label(
                                                        RichText::new(format!("阈值 {threshold}"))
                                                            .monospace()
                                                            .size(11.5)
                                                            .color(p.ink_secondary),
                                                    );
                                                }
                                                if let Some(true) = row.requires_ad_free {
                                                    pill(ui, "需免广", Tone::Warm, false);
                                                }
                                            });
                                        })
                                        .response;
                                    if resp.hovered() {
                                        ui.painter().rect_stroke(
                                            resp.rect,
                                            CornerRadius::same(6),
                                            stroke(1.0, p.border),
                                            StrokeKind::Inside,
                                        );
                                    }
                                    ui.add_space(1.0);
                                }
                            });
                    });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("当前显示 {} / {} 项", filtered.len(), total))
                        .size(11.5)
                        .color(p.ink_muted),
                );
            },
        );
        ui.allocate_space(vec2(0.0, 4.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_preserves_source_dimensions_and_limits_texture_size() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("capture.png");
        image::RgbImage::new(720, 1280).save(&path)?;
        let thumb = thumbnail(&path)?;
        assert_eq!(thumb.original, (720, 1280));
        assert_eq!(thumb.image.size, [203, 360]);
        Ok(())
    }

    #[test]
    fn invalid_preview_returns_error() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("broken.png");
        std::fs::write(&path, b"not a PNG")?;
        assert!(thumbnail(&path).is_err());
        Ok(())
    }

    #[test]
    fn template_row_parses_structured_and_fallback_entries() {
        let ready = TemplateRow::parse("jar_fairy · 已就绪 · TopRight · 阈值 0.86 · 需免广告 是");
        assert_eq!(ready.id, "jar_fairy");
        assert_eq!(ready.state, TemplateState::Ready);
        assert_eq!(ready.anchor, Some("TopRight"));
        assert_eq!(ready.threshold, Some("0.86"));
        assert_eq!(ready.requires_ad_free, Some(true));

        let overridden =
            TemplateRow::parse("upgrade_btn · 覆盖生效 · BottomLeft · 阈值 0.80 · 需免广告 否");
        assert_eq!(overridden.state, TemplateState::Overridden);
        assert_eq!(overridden.requires_ad_free, Some(false));

        let missing = TemplateRow::parse("frog_prince · 缺失 · Center · 阈值 0.82 · 需免广告 是");
        assert_eq!(missing.state, TemplateState::Missing);

        let fallback = TemplateRow::parse("自定义格式：缺失样本");
        assert_eq!(fallback.state, TemplateState::Missing);
        assert_eq!(fallback.anchor, None);

        let entries = vec![
            ready.raw.to_owned(),
            overridden.raw.to_owned(),
            missing.raw.to_owned(),
        ];
        assert_eq!(summarize_templates(&entries), (3, 2, 1, 1));
    }
}
