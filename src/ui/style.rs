use std::{fs, io::ErrorKind, path::PathBuf, sync::Arc};

use eframe::egui::{
    self, Button, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, Frame,
    Margin, Response, RichText, Stroke, Ui,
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
        rgb(26, 31, 28)
    } else {
        rgb(245, 243, 235)
    };
    vis.window_fill = if dark {
        rgb(36, 43, 38)
    } else {
        rgb(255, 253, 248)
    };
    vis.extreme_bg_color = if dark {
        rgb(21, 26, 23)
    } else {
        rgb(250, 248, 242)
    };
    vis.selection.bg_fill = if dark {
        rgb(48, 92, 74)
    } else {
        rgb(191, 220, 200)
    };
    vis.selection.stroke = Stroke::new(
        1.0_f32,
        if dark {
            rgb(216, 239, 224)
        } else {
            rgb(33, 68, 49)
        },
    );
    vis.warn_fg_color = if dark {
        rgb(255, 194, 118)
    } else {
        rgb(156, 78, 16)
    };
    vis.widgets.inactive.corner_radius = CornerRadius::same(7);
    vis.widgets.hovered.corner_radius = CornerRadius::same(7);
    vis.widgets.active.corner_radius = CornerRadius::same(7);
    ctx.set_visuals(vis);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.animation_time = 0.10;
    });
}

pub(super) fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(152, 218, 174)
    } else {
        Color32::from_rgb(42, 102, 66)
    }
}

pub(super) fn accent_surface(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(38, 66, 51)
    } else {
        Color32::from_rgb(225, 239, 229)
    }
}

pub(super) fn warn_surface(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(66, 48, 28)
    } else {
        Color32::from_rgb(251, 239, 222)
    }
}

pub(super) fn muted_surface(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(29, 35, 31)
    } else {
        Color32::from_rgb(248, 246, 238)
    }
}

pub(super) fn subtle_stroke(ui: &Ui) -> Stroke {
    if ui.visuals().dark_mode {
        Stroke::new(1.0_f32, Color32::from_rgb(56, 66, 59))
    } else {
        Stroke::new(1.0_f32, Color32::from_rgb(224, 220, 208))
    }
}

pub(super) fn card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(ui.visuals().window_fill)
        .stroke(subtle_stroke(ui))
        .corner_radius(12)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(15.5).color(accent(ui)));
            ui.add_space(4.0);
            add(ui)
        })
        .inner
}

pub(super) fn surface_tile<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(muted_surface(ui))
        .stroke(subtle_stroke(ui))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub(super) fn pill(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.35)))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).strong().color(fg));
        });
}

pub(super) fn primary_button(ui: &mut Ui, text: &str) -> Response {
    let fg = if ui.visuals().dark_mode {
        Color32::from_rgb(22, 34, 26)
    } else {
        Color32::from_rgb(252, 254, 252)
    };
    ui.add(
        Button::new(RichText::new(text).strong().color(fg))
            .fill(accent(ui))
            .stroke(Stroke::NONE),
    )
}

pub(super) fn toggle_grid(
    ui: &mut Ui,
    id: &str,
    items: &mut [(&str, Option<&str>, &mut bool)],
) -> bool {
    let mut changed = false;
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([24.0, 6.0])
        .show(ui, |ui| {
            for (idx, (label, tip, value)) in items.iter_mut().enumerate() {
                let resp = ui.checkbox(value, *label);
                let resp = if let Some(hint) = tip {
                    resp.on_hover_text(*hint)
                } else {
                    resp
                };
                changed |= resp.changed();
                if idx % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    changed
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
    ui.add_space(6.0);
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
