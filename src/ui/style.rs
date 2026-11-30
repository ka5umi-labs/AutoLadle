use std::{fs, io::ErrorKind, path::PathBuf, sync::Arc};

use eframe::egui::{
    self, Color32, Context, FontData, FontDefinitions, FontFamily, Frame, RichText, Stroke, Ui,
};

pub(super) fn install_fonts(ctx: &Context) {
    let dir = std::env::var_os("WINDIR")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts");
    for file in ["msyh.ttc", "msyh.ttf", "simhei.ttf", "Deng.ttf"] {
        let path = dir.join(file);
        match fs::read(&path) {
            Ok(bytes) => {
                let mut fonts = FontDefinitions::default();
                let name = "autoladle-cjk";
                fonts
                    .font_data
                    .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
                for family in [FontFamily::Proportional, FontFamily::Monospace] {
                    fonts.families.entry(family).or_default().push(name.into());
                }
                ctx.set_fonts(fonts);
                return;
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => tracing::warn!(?path, %err, "无法读取中文字体"),
        }
    }
    tracing::warn!(?dir, "未找到系统中文字体；使用默认字体");
}

pub(super) fn theme(ctx: &Context, dark: bool) {
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let mut vis = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let rgb = Color32::from_rgb;
    vis.panel_fill = if dark {
        rgb(32, 38, 34)
    } else {
        rgb(247, 245, 237)
    };
    vis.window_fill = if dark {
        rgb(42, 49, 43)
    } else {
        rgb(255, 253, 247)
    };
    vis.extreme_bg_color = if dark {
        rgb(26, 32, 29)
    } else {
        rgb(255, 255, 252)
    };
    vis.selection.bg_fill = if dark {
        rgb(50, 91, 77)
    } else {
        rgb(191, 218, 200)
    };
    vis.selection.stroke = Stroke::new(
        1.0_f32,
        if dark {
            rgb(218, 239, 224)
        } else {
            rgb(33, 65, 49)
        },
    );
    vis.warn_fg_color = if dark {
        rgb(255, 196, 122)
    } else {
        rgb(146, 75, 18)
    };
    ctx.set_visuals(vis);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        style.animation_time = 0.10;
    });
}

pub(super) fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(158, 218, 177)
    } else {
        Color32::from_rgb(47, 104, 68)
    }
}

pub(super) fn card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(ui.visuals().window_fill)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(12)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(16.0).color(accent(ui)));
            ui.add_space(2.0);
            add(ui)
        })
        .inner
}

pub(super) fn heading(ui: &mut Ui, index: &str, title: &str, subtitle: &str) {
    ui.label(
        RichText::new(index)
            .monospace()
            .size(11.0)
            .color(accent(ui)),
    );
    ui.heading(title);
    ui.weak(subtitle);
    ui.add_space(5.0);
}

/// A small vector cat mark; no texture loads or external icon fonts.
pub(super) fn cat_mark(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
    let p = |x: f32, y: f32| rect.min + egui::vec2(x, y);
    let paint = ui.painter();
    let fill = Color32::from_rgb(231, 176, 114);
    let ink = Color32::from_rgb(85, 61, 44);
    for points in [
        [p(4.0, 17.0), p(5.0, 4.0), p(14.0, 11.0)],
        [p(20.0, 11.0), p(29.0, 4.0), p(30.0, 17.0)],
    ] {
        paint.add(egui::Shape::convex_polygon(
            points.to_vec(),
            fill,
            Stroke::NONE,
        ));
    }
    paint.circle_filled(p(17.0, 19.0), 13.0, fill);
    for x in [11.5, 22.5] {
        paint.circle_filled(p(x, 18.5), 1.4, ink);
    }
    paint.line_segment([p(15.0, 23.0), p(19.0, 23.0)], Stroke::new(1.8_f32, ink));
}
