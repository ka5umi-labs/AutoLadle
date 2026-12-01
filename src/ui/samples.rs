use std::{
    io,
    path::{Path, PathBuf},
    process::Command as ProcessCommand,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use super::{
    Command, Console, editor,
    style::{accent, accent_surface, card, heading, pill, warn_surface},
};
use crate::error::{AppError, Result};
use eframe::egui::{self, ColorImage, Context, RichText, TextureHandle, TextureOptions, Ui};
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

#[derive(Default)]
pub(super) struct Samples {
    path: Option<PathBuf>,
    pending: bool,
    inflight: Option<Receiver<Result<Thumbnail>>>,
    preview: Option<(TextureHandle, (u32, u32))>,
    preview_error: bool,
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
                tracing::warn!(%err,"上次截图预览失败");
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
        let Some(path) = &self.path else {
            ui.weak("尚无截图。截取一次游戏客户区后，这里将显示预览。");
            return;
        };
        ui.label(path.display().to_string());
        if let Some((texture, (w, h))) = &self.preview {
            ui.small(format!("原图 {w} × {h} px  ·  PNG 无损"));
            let size = texture.size_vec2();
            ui.add(
                egui::Image::new(texture)
                    .fit_to_exact_size(size * (ui.available_width() / size.x).min(1.0)),
            );
        } else if self.preview_error {
            ui.colored_label(ui.visuals().warn_fg_color, "未能读取预览；请检查原图文件。");
        } else {
            ui.weak("正在生成缩略图…");
        }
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
        heading(
            ui,
            "04  /  TEMPLATES",
            "模板与采样",
            "截取原始客户区，从彩色可点击状态裁切小块 PNG；文件名须与清单一致。",
        );
        if let Err(err) = self.samples.update(ui.ctx()) {
            self.notify(true, format!("截图预览失败：{err}"));
        }
        card(ui, "采样工作区", |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("截取客户区画面").clicked() {
                    self.send(Command::Capture);
                }
                if ui.button("打开模板目录").clicked() {
                    let dir = self
                        .draft
                        .templates
                        .manifest_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(Path::new("."));
                    if let Err(err) = open_directory(dir) {
                        self.notify(true, format!("无法打开模板目录：{err}"));
                    }
                }
                if ui
                    .button("重新加载模板")
                    .on_hover_text("使用引擎当前已应用的配置")
                    .clicked()
                {
                    self.send(Command::ReloadTemplates);
                }
            });
            self.samples.show(ui);
        });
        self.dirty |= editor::template_options(ui, &mut self.draft);
        card(ui, "引擎中的模板清单", |ui| {
            if self.templates.is_empty() {
                ui.weak("尚无清单数据。请检查路径后重新加载，错误会显示在日志中。");
            } else {
                let missing = self
                    .templates
                    .iter()
                    .filter(|entry| entry.contains("缺失"))
                    .count();
                let total = self.templates.len();
                let ready = total.saturating_sub(missing);
                ui.horizontal_wrapped(|ui| {
                    if missing == 0 {
                        pill(
                            ui,
                            &format!("全部就绪 {ready} / {total}"),
                            accent_surface(ui),
                            accent(ui),
                        );
                    } else {
                        pill(
                            ui,
                            &format!("就绪 {ready} / {total} · 缺失 {missing}"),
                            warn_surface(ui),
                            ui.visuals().warn_fg_color,
                        );
                    }
                    ui.weak("模板名 · 加载状态 · 锚点 · 匹配阈值 · 免广要求");
                });
                ui.add_space(4.0);
                for entry in &self.templates {
                    let color = if entry.contains("缺失") {
                        ui.visuals().warn_fg_color
                    } else {
                        ui.visuals().text_color()
                    };
                    ui.label(RichText::new(entry).color(color));
                }
            }
        });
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
}
