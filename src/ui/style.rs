use std::{fs, io::ErrorKind, path::PathBuf, sync::Arc};

use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Margin, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui,
    pos2, vec2,
};

pub(super) fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Palette {
    pub dark: bool,
    pub canvas: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub surface_subtle: Color32,
    pub surface_hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub ink_primary: Color32,
    pub ink_secondary: Color32,
    pub ink_muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub accent_ink: Color32,
    pub warm: Color32,
    pub warm_soft: Color32,
    pub warm_ink: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub danger_ink: Color32,
    pub toggle_off_track: Color32,
    pub toggle_knob: Color32,
    pub log_bg: Color32,
}

impl Palette {
    pub(super) const fn of(dark: bool) -> Self {
        let rgb = Color32::from_rgb;
        if dark {
            Self {
                dark: true,
                canvas: rgb(22, 27, 24),
                sidebar: rgb(17, 21, 19),
                surface: rgb(30, 36, 32),
                surface_subtle: rgb(24, 30, 26),
                surface_hover: rgb(38, 46, 41),
                border: rgb(46, 56, 50),
                border_strong: rgb(66, 80, 71),
                ink_primary: rgb(237, 241, 236),
                ink_secondary: rgb(170, 182, 173),
                ink_muted: rgb(124, 137, 128),
                accent: rgb(110, 196, 144),
                accent_hover: rgb(130, 209, 161),
                accent_soft: rgb(31, 56, 42),
                accent_ink: rgb(16, 32, 22),
                warm: rgb(229, 169, 94),
                warm_soft: rgb(53, 40, 24),
                warm_ink: rgb(244, 193, 126),
                danger: rgb(223, 117, 101),
                danger_soft: rgb(56, 32, 29),
                danger_ink: rgb(242, 152, 138),
                toggle_off_track: rgb(57, 68, 61),
                toggle_knob: rgb(244, 247, 244),
                log_bg: rgb(18, 23, 20),
            }
        } else {
            Self {
                dark: false,
                canvas: rgb(244, 241, 234),
                sidebar: rgb(235, 231, 221),
                surface: rgb(253, 251, 247),
                surface_subtle: rgb(246, 243, 235),
                surface_hover: rgb(238, 234, 224),
                border: rgb(225, 220, 209),
                border_strong: rgb(202, 195, 180),
                ink_primary: rgb(35, 43, 38),
                ink_secondary: rgb(88, 99, 91),
                ink_muted: rgb(131, 141, 134),
                accent: rgb(46, 110, 77),
                accent_hover: rgb(37, 92, 64),
                accent_soft: rgb(226, 239, 230),
                accent_ink: rgb(252, 254, 252),
                warm: rgb(191, 118, 52),
                warm_soft: rgb(250, 240, 225),
                warm_ink: rgb(148, 82, 24),
                danger: rgb(184, 74, 57),
                danger_soft: rgb(249, 234, 231),
                danger_ink: rgb(146, 51, 37),
                toggle_off_track: rgb(212, 206, 193),
                toggle_knob: rgb(255, 255, 255),
                log_bg: rgb(248, 246, 240),
            }
        }
    }

    pub(super) fn from_ui(ui: &Ui) -> Self {
        Self::of(ui.visuals().dark_mode)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Tone {
    Accent,
    Warm,
    Danger,
    Muted,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum NavIcon {
    Dashboard,
    Features,
    Settings,
    Templates,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ActionIcon {
    Play,
    Pause,
    Power,
    Refresh,
    Camera,
    Save,
    Folder,
}

pub(super) fn install_fonts(ctx: &Context) {
    let dir = std::env::var_os("WINDIR")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts");
    for file in ["msyh.ttc", "msyh.ttf", "Deng.ttf", "simhei.ttf"] {
        let path = dir.join(file);
        match fs::read(&path) {
            Ok(bytes) => {
                let mut fonts = FontDefinitions::default();
                let name = "autoladle-cjk";
                fonts
                    .font_data
                    .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .insert(0, name.into());
                fonts
                    .families
                    .entry(FontFamily::Monospace)
                    .or_default()
                    .push(name.into());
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
    let p = Palette::of(dark);
    let mut vis = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    vis.panel_fill = p.canvas;
    vis.window_fill = p.surface;
    vis.faint_bg_color = p.surface_subtle;
    vis.extreme_bg_color = p.surface_subtle;
    vis.code_bg_color = p.surface_subtle;
    vis.override_text_color = Some(p.ink_primary);
    vis.warn_fg_color = p.warm_ink;
    vis.error_fg_color = p.danger_ink;
    vis.hyperlink_color = p.accent;
    vis.window_stroke = stroke(1.0, p.border);
    vis.window_corner_radius = CornerRadius::same(12);

    vis.selection.bg_fill = p.accent_soft;
    vis.selection.stroke = stroke(1.0, p.accent);

    vis.widgets.noninteractive.bg_fill = p.surface;
    vis.widgets.noninteractive.weak_bg_fill = p.surface_subtle;
    vis.widgets.noninteractive.bg_stroke = stroke(1.0, p.border);
    vis.widgets.noninteractive.fg_stroke = stroke(1.0, p.ink_secondary);
    vis.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    vis.widgets.inactive.bg_fill = p.surface_subtle;
    vis.widgets.inactive.weak_bg_fill = p.surface_subtle;
    vis.widgets.inactive.bg_stroke = stroke(1.0, p.border);
    vis.widgets.inactive.fg_stroke = stroke(1.0, p.ink_primary);
    vis.widgets.inactive.corner_radius = CornerRadius::same(8);

    vis.widgets.hovered.bg_fill = p.surface_hover;
    vis.widgets.hovered.weak_bg_fill = p.surface_hover;
    vis.widgets.hovered.bg_stroke = stroke(1.0, p.border_strong);
    vis.widgets.hovered.fg_stroke = stroke(1.0, p.ink_primary);
    vis.widgets.hovered.corner_radius = CornerRadius::same(8);

    vis.widgets.active.bg_fill = p.accent_soft;
    vis.widgets.active.weak_bg_fill = p.accent_soft;
    vis.widgets.active.bg_stroke = stroke(1.2, p.accent);
    vis.widgets.active.fg_stroke = stroke(1.0, p.ink_primary);
    vis.widgets.active.corner_radius = CornerRadius::same(8);

    vis.widgets.open.bg_fill = p.surface_hover;
    vis.widgets.open.weak_bg_fill = p.surface_hover;
    vis.widgets.open.bg_stroke = stroke(1.0, p.accent);
    vis.widgets.open.fg_stroke = stroke(1.0, p.ink_primary);
    vis.widgets.open.corner_radius = CornerRadius::same(8);

    ctx.set_visuals(vis);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size = vec2(36.0, 28.0);
        style.spacing.slider_width = 190.0;
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        style.animation_time = 0.12;
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(20.0, FontFamily::Proportional),
        );
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        );
    });
}

pub(super) fn tone_colors(p: Palette, tone: Tone) -> (Color32, Color32, Color32) {
    match tone {
        Tone::Accent => (p.accent_soft, p.accent, p.accent),
        Tone::Warm => (p.warm_soft, p.warm_ink, p.warm),
        Tone::Danger => (p.danger_soft, p.danger_ink, p.danger),
        Tone::Muted => (p.surface_subtle, p.ink_secondary, p.ink_muted),
    }
}

pub(super) fn page_header(ui: &mut Ui, eyebrow: &str, title: &str, subtitle: &str) {
    let p = Palette::from_ui(ui);
    ui.label(
        RichText::new(eyebrow)
            .monospace()
            .size(10.5)
            .color(p.accent),
    );
    ui.add_space(1.0);
    ui.label(
        RichText::new(title)
            .size(21.0)
            .strong()
            .color(p.ink_primary),
    );
    ui.add_space(2.0);
    ui.label(RichText::new(subtitle).size(12.5).color(p.ink_secondary));
    ui.add_space(12.0);
}

pub(super) fn divider(ui: &mut Ui) {
    let p = Palette::from_ui(ui);
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.left(), rect.center().y),
            pos2(rect.right(), rect.center().y),
        ],
        stroke(1.0, p.border),
    );
}

pub(super) fn card<R>(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    card_with_header(ui, title, subtitle, |_| {}, add)
}

pub(super) fn card_with_header<R>(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    header_right: impl FnOnce(&mut Ui),
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let p = Palette::from_ui(ui);
    Frame::new()
        .fill(p.surface)
        .stroke(stroke(1.0, p.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(14.5)
                        .strong()
                        .color(p.ink_primary),
                );
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    header_right,
                );
            });
            if let Some(sub) = subtitle {
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(sub).size(12.0).color(p.ink_muted)).wrap());
            }
            ui.add_space(8.0);
            add(ui)
        })
        .inner
}

pub(super) fn subtle_well<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = Palette::from_ui(ui);
    Frame::new()
        .fill(p.surface_subtle)
        .stroke(stroke(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub(super) fn callout(ui: &mut Ui, tone: Tone, text: &str) {
    let p = Palette::from_ui(ui);
    let (bg, fg, bar) = tone_colors(p, tone);
    let response = Frame::new()
        .fill(bg)
        .stroke(stroke(1.0, bar.linear_multiply(0.32)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin {
            left: 14,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(text).size(12.2).color(fg));
        })
        .response;
    let strip = Rect::from_min_max(
        pos2(response.rect.left() + 3.0, response.rect.top() + 5.0),
        pos2(response.rect.left() + 6.0, response.rect.bottom() - 5.0),
    );
    ui.painter().rect_filled(strip, CornerRadius::same(2), bar);
}

pub(super) fn status_dot(ui: &mut Ui, color: Color32, halo: bool) {
    let size = if halo { 12.0 } else { 8.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    if halo {
        painter.circle_filled(center, 5.5, color.linear_multiply(0.22));
    }
    painter.circle_filled(center, 3.2, color);
}

pub(super) fn pill(ui: &mut Ui, text: &str, tone: Tone, dot: bool) {
    let p = Palette::from_ui(ui);
    let (bg, fg, led) = tone_colors(p, tone);
    Frame::new()
        .fill(bg)
        .stroke(stroke(1.0, led.linear_multiply(0.28)))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if dot {
                    status_dot(ui, led, true);
                }
                ui.label(RichText::new(text).size(11.5).strong().color(fg));
            });
        });
}

pub(super) fn kbd_chip(ui: &mut Ui, key: &str) {
    let p = Palette::from_ui(ui);
    let response = Frame::new()
        .fill(p.surface)
        .stroke(stroke(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(key)
                    .monospace()
                    .size(11.0)
                    .strong()
                    .color(p.ink_primary),
            );
        })
        .response;
    let bottom = response.rect.bottom();
    ui.painter().line_segment(
        [
            pos2(response.rect.left() + 3.0, bottom),
            pos2(response.rect.right() - 3.0, bottom),
        ],
        stroke(1.5, p.border_strong),
    );
}

pub(super) fn stat_tile(
    ui: &mut Ui,
    label: &str,
    value: &str,
    caption: &str,
    tone: Tone,
    progress: Option<f32>,
) {
    let p = Palette::from_ui(ui);
    let (_, fg, bar_color) = tone_colors(p, tone);
    Frame::new()
        .fill(p.surface)
        .stroke(stroke(1.0, p.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(label).size(12.0).color(p.ink_secondary));
            ui.add_space(4.0);
            ui.label(
                RichText::new(value)
                    .monospace()
                    .size(23.0)
                    .strong()
                    .color(fg),
            );
            ui.add_space(4.0);
            if let Some(ratio) = progress {
                let ratio = ratio.clamp(0.0, 1.0);
                let (track, _) = ui
                    .allocate_exact_size(vec2(ui.available_width().max(24.0), 5.0), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(track, CornerRadius::same(3), p.surface_hover);
                if ratio > 0.0 {
                    let fill_rect = Rect::from_min_size(
                        track.min,
                        vec2(
                            (track.width() * ratio).max(4.0).min(track.width()),
                            track.height(),
                        ),
                    );
                    painter.rect_filled(fill_rect, CornerRadius::same(3), bar_color);
                }
                ui.add_space(4.0);
            }
            ui.label(RichText::new(caption).size(11.0).color(p.ink_muted));
        });
}

fn draw_action_icon(painter: &egui::Painter, center: Pos2, icon: ActionIcon, color: Color32) {
    let pen = stroke(1.5, color);
    match icon {
        ActionIcon::Play => {
            let pts = vec![
                center + vec2(-3.0, -4.5),
                center + vec2(4.5, 0.0),
                center + vec2(-3.0, 4.5),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        ActionIcon::Pause => {
            painter.rect_filled(
                Rect::from_center_size(center + vec2(-2.5, 0.0), vec2(2.4, 8.5)),
                CornerRadius::same(1),
                color,
            );
            painter.rect_filled(
                Rect::from_center_size(center + vec2(2.5, 0.0), vec2(2.4, 8.5)),
                CornerRadius::same(1),
                color,
            );
        }
        ActionIcon::Power => {
            painter.circle_stroke(center + vec2(0.0, 0.8), 4.2, pen);
            painter.line_segment(
                [center + vec2(0.0, -5.0), center + vec2(0.0, -0.5)],
                stroke(1.7, color),
            );
        }
        ActionIcon::Refresh => {
            painter.circle_stroke(center, 4.4, pen);
            let arrow = vec![
                center + vec2(2.0, -5.2),
                center + vec2(5.8, -4.8),
                center + vec2(4.2, -1.2),
            ];
            painter.add(Shape::convex_polygon(arrow, color, Stroke::NONE));
        }
        ActionIcon::Camera => {
            let body = Rect::from_center_size(center + vec2(0.0, 1.0), vec2(11.0, 7.6));
            painter.rect_stroke(body, CornerRadius::same(2), pen, StrokeKind::Inside);
            painter.line_segment([center + vec2(-2.4, -3.4), center + vec2(2.4, -3.4)], pen);
            painter.circle_stroke(center + vec2(0.0, 1.0), 2.1, pen);
        }
        ActionIcon::Save => {
            let body = Rect::from_center_size(center, vec2(10.0, 10.0));
            painter.rect_stroke(body, CornerRadius::same(2), pen, StrokeKind::Inside);
            painter.rect_filled(
                Rect::from_center_size(center + vec2(0.0, -2.8), vec2(5.2, 2.4)),
                CornerRadius::same(1),
                color,
            );
            painter.line_segment([center + vec2(-2.4, 2.5), center + vec2(2.4, 2.5)], pen);
        }
        ActionIcon::Folder => {
            let body = Rect::from_center_size(center + vec2(0.0, 1.2), vec2(11.0, 7.5));
            painter.rect_stroke(body, CornerRadius::same(2), pen, StrokeKind::Inside);
            painter.line_segment([center + vec2(-4.5, -3.2), center + vec2(-0.5, -3.2)], pen);
        }
    }
}

#[derive(Clone, Copy)]
struct ButtonStyle {
    fill: Color32,
    hover_fill: Color32,
    border: Stroke,
    fg: Color32,
    min_height: f32,
}

fn custom_button(
    ui: &mut Ui,
    text: &str,
    icon: Option<ActionIcon>,
    style: ButtonStyle,
) -> Response {
    let font = FontId::new(13.0, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, style.fg);
    let icon_space = if icon.is_some() { 18.0 } else { 0.0 };
    let pad_x = 13.0;
    let min_width = (galley.size().x + icon_space + pad_x * 2.0).max(56.0);
    let width = if ui.layout().horizontal_justify() {
        ui.available_width().max(min_width)
    } else {
        min_width
    };
    let desired = vec2(width, style.min_height.max(galley.size().y + 11.0));
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let enabled = ui.is_enabled();
        let bg = if !enabled {
            style.fill.linear_multiply(0.55)
        } else if response.is_pointer_button_down_on() {
            style.hover_fill.linear_multiply(0.92)
        } else if response.hovered() {
            style.hover_fill
        } else {
            style.fill
        };
        let text_color = if enabled {
            style.fg
        } else {
            style.fg.linear_multiply(0.6)
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(8), bg);
        if style.border.width > 0.0 {
            let stroke_color = if enabled {
                style.border.color
            } else {
                style.border.color.linear_multiply(0.55)
            };
            painter.rect_stroke(
                rect,
                CornerRadius::same(8),
                stroke(style.border.width, stroke_color),
                StrokeKind::Inside,
            );
        }
        let content_width = galley.size().x + icon_space;
        let start_x = rect.center().x - content_width * 0.5;
        if let Some(kind) = icon {
            draw_action_icon(
                painter,
                pos2(start_x + 6.0, rect.center().y),
                kind,
                text_color,
            );
        }
        let text_pos = pos2(
            start_x + icon_space,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, text_color);
    }
    response
}

pub(super) fn primary_button(ui: &mut Ui, text: &str, icon: Option<ActionIcon>) -> Response {
    let p = Palette::from_ui(ui);
    custom_button(
        ui,
        text,
        icon,
        ButtonStyle {
            fill: p.accent,
            hover_fill: p.accent_hover,
            border: Stroke::NONE,
            fg: p.accent_ink,
            min_height: 32.0,
        },
    )
}

pub(super) fn secondary_button(ui: &mut Ui, text: &str, icon: Option<ActionIcon>) -> Response {
    let p = Palette::from_ui(ui);
    custom_button(
        ui,
        text,
        icon,
        ButtonStyle {
            fill: p.surface_subtle,
            hover_fill: p.surface_hover,
            border: stroke(1.0, p.border_strong),
            fg: p.ink_primary,
            min_height: 32.0,
        },
    )
}

pub(super) fn warm_button(ui: &mut Ui, text: &str, icon: Option<ActionIcon>) -> Response {
    let p = Palette::from_ui(ui);
    custom_button(
        ui,
        text,
        icon,
        ButtonStyle {
            fill: p.warm_soft,
            hover_fill: p.warm.linear_multiply(0.24),
            border: stroke(1.0, p.warm.linear_multiply(0.55)),
            fg: p.warm_ink,
            min_height: 32.0,
        },
    )
}

pub(super) fn danger_button(ui: &mut Ui, text: &str, icon: Option<ActionIcon>) -> Response {
    let p = Palette::from_ui(ui);
    custom_button(
        ui,
        text,
        icon,
        ButtonStyle {
            fill: p.danger_soft,
            hover_fill: p.danger.linear_multiply(0.24),
            border: stroke(1.0, p.danger.linear_multiply(0.48)),
            fg: p.danger_ink,
            min_height: 32.0,
        },
    )
}

pub(super) fn ghost_button(ui: &mut Ui, text: &str) -> Response {
    let p = Palette::from_ui(ui);
    custom_button(
        ui,
        text,
        None,
        ButtonStyle {
            fill: Color32::TRANSPARENT,
            hover_fill: p.surface_hover,
            border: Stroke::NONE,
            fg: p.ink_secondary,
            min_height: 28.0,
        },
    )
}

/// Custom-drawn rounded toggle switch. Purely event-driven: animates only during
/// the brief click transition and stops requesting repaints once settled.
pub(super) fn toggle_switch(ui: &mut Ui, value: &mut bool) -> Response {
    let p = Palette::from_ui(ui);
    let desired = vec2(38.0, 21.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, "")
    });
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *value);
        let enabled = ui.is_enabled();
        let off_col = if response.hovered() && enabled {
            p.border_strong
        } else {
            p.toggle_off_track
        };
        let on_col = if response.hovered() && enabled {
            p.accent_hover
        } else {
            p.accent
        };
        let track_color = Color32::from_rgba_unmultiplied(
            lerp_u8(off_col.r(), on_col.r(), how_on),
            lerp_u8(off_col.g(), on_col.g(), how_on),
            lerp_u8(off_col.b(), on_col.b(), how_on),
            if enabled { 255 } else { 135 },
        );
        let painter = ui.painter();
        let radius = rect.height() * 0.5;
        painter.rect_filled(rect, CornerRadius::same(255), track_color);
        if response.has_focus() {
            painter.rect_stroke(
                rect.expand(1.5),
                CornerRadius::same(255),
                stroke(1.5, p.accent),
                StrokeKind::Outside,
            );
        }
        let knob_radius = radius - 2.6;
        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let knob_center = pos2(knob_x, rect.center().y);
        let knob_fill = if enabled {
            p.toggle_knob
        } else {
            p.toggle_knob.linear_multiply(0.78)
        };
        painter.circle_filled(
            knob_center + vec2(0.0, 0.7),
            knob_radius,
            Color32::from_black_alpha(28),
        );
        painter.circle_filled(knob_center, knob_radius, knob_fill);
    }
    response
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let v = f32::from(a) + (f32::from(b) - f32::from(a)) * t.clamp(0.0, 1.0);
    v.round().clamp(0.0, 255.0) as u8
}

pub(super) fn toggle_row(ui: &mut Ui, label: &str, hint: Option<&str>, value: &mut bool) -> bool {
    let p = Palette::from_ui(ui);
    let mut changed = false;
    let resp = Frame::new()
        .fill(p.surface_subtle)
        .stroke(stroke(1.0, p.border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let label_width = (ui.available_width() - 48.0).max(80.0);
                let label_resp = ui
                    .allocate_ui_with_layout(
                        vec2(label_width, 22.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(label).size(13.2).color(p.ink_primary),
                                )
                                .wrap(),
                            );
                            if let Some(tip) = hint {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(tip).size(11.5).color(p.ink_muted),
                                    )
                                    .wrap(),
                                );
                            }
                        },
                    )
                    .response
                    .interact(Sense::click());
                if label_resp.clicked() {
                    *value = !*value;
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    changed |= toggle_switch(ui, value).changed();
                });
            });
        })
        .response;
    if let Some(tip) = hint {
        resp.on_hover_text(tip);
    }
    changed
}

fn toggle_tile(ui: &mut Ui, label: &str, tip: Option<&str>, value: &mut bool) -> bool {
    let p = Palette::from_ui(ui);
    let mut changed = false;
    let active_tint = if *value {
        p.accent_soft.linear_multiply(0.45)
    } else {
        p.surface_subtle
    };
    let border = if *value {
        stroke(1.0, p.accent.linear_multiply(0.32))
    } else {
        stroke(1.0, p.border)
    };
    let frame_resp = Frame::new()
        .fill(active_tint)
        .stroke(border)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let label_width = (ui.available_width() - 48.0).max(80.0);
                let label_resp = ui
                    .allocate_ui_with_layout(
                        vec2(label_width, 22.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(label).size(13.0).color(p.ink_primary),
                                )
                                .wrap(),
                            );
                            if let Some(hint) = tip {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(hint).size(11.0).color(p.ink_muted),
                                    )
                                    .wrap(),
                                );
                            }
                        },
                    )
                    .response
                    .interact(Sense::click());
                if label_resp.clicked() {
                    *value = !*value;
                    changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    changed |= toggle_switch(ui, value).changed();
                });
            });
        })
        .response;
    if let Some(hint) = tip {
        frame_resp.on_hover_text(hint);
    }
    changed
}

pub(super) fn toggle_grid(ui: &mut Ui, items: &mut [(&str, Option<&str>, &mut bool)]) -> bool {
    let mut changed = false;
    let two_cols = ui.available_width() >= 520.0;
    if two_cols {
        for (row_idx, pair) in items.chunks_mut(2).enumerate() {
            if row_idx > 0 {
                ui.add_space(6.0);
            }
            ui.columns(2, |cols| {
                if let Some((label, tip, value)) = pair.get_mut(0) {
                    changed |= toggle_tile(&mut cols[0], label, *tip, value);
                }
                if let Some((label, tip, value)) = pair.get_mut(1) {
                    changed |= toggle_tile(&mut cols[1], label, *tip, value);
                }
            });
        }
    } else {
        for (idx, (label, tip, value)) in items.iter_mut().enumerate() {
            if idx > 0 {
                ui.add_space(6.0);
            }
            changed |= toggle_tile(ui, label, *tip, value);
        }
    }
    changed
}

pub(super) fn segmented_choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str, Option<&str>)],
) -> bool {
    let p = Palette::from_ui(ui);
    let mut changed = false;
    Frame::new()
        .fill(p.surface_subtle)
        .stroke(stroke(1.0, p.border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for (value, label, tip) in options {
                    let selected = *current == *value;
                    let fill = if selected {
                        p.surface
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if selected {
                        stroke(1.0, p.border_strong)
                    } else {
                        Stroke::NONE
                    };
                    let fg = if selected {
                        p.ink_primary
                    } else {
                        p.ink_secondary
                    };
                    let resp = custom_button(
                        ui,
                        label,
                        None,
                        ButtonStyle {
                            fill,
                            hover_fill: if selected { p.surface } else { p.surface_hover },
                            border: stroke,
                            fg,
                            min_height: 26.0,
                        },
                    );
                    let resp = if let Some(hint) = tip {
                        resp.on_hover_text(*hint)
                    } else {
                        resp
                    };
                    if resp.clicked() && !selected {
                        *current = *value;
                        changed = true;
                    }
                }
            });
        });
    changed
}

fn draw_nav_icon(painter: &egui::Painter, center: Pos2, icon: NavIcon, color: Color32) {
    let stroke = stroke(1.5, color);
    match icon {
        NavIcon::Dashboard => {
            for (dx, dy) in [(-3.3, -3.3), (3.3, -3.3), (-3.3, 3.3), (3.3, 3.3)] {
                let r = Rect::from_center_size(center + vec2(dx, dy), vec2(4.6, 4.6));
                painter.rect_stroke(r, CornerRadius::same(1), stroke, StrokeKind::Inside);
            }
        }
        NavIcon::Features => {
            for (dy, knob_x) in [(-4.0, -1.5), (0.0, 2.5), (4.0, -2.5)] {
                painter.line_segment([center + vec2(-6.0, dy), center + vec2(6.0, dy)], stroke);
                painter.circle_filled(center + vec2(knob_x, dy), 2.1, color);
            }
        }
        NavIcon::Settings => {
            let pts = vec![
                center + vec2(0.0, -6.2),
                center + vec2(5.4, -3.6),
                center + vec2(4.6, 2.4),
                center + vec2(0.0, 6.2),
                center + vec2(-4.6, 2.4),
                center + vec2(-5.4, -3.6),
            ];
            painter.add(Shape::closed_line(pts, stroke));
            painter.circle_filled(center, 1.8, color);
        }
        NavIcon::Templates => {
            let s = 5.4;
            let k = 2.6;
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + vec2(sx * s, sy * s);
                painter.line_segment([corner, corner + vec2(-sx * k, 0.0)], stroke);
                painter.line_segment([corner, corner + vec2(0.0, -sy * k)], stroke);
            }
            painter.circle_stroke(center, 2.2, stroke);
        }
    }
}

pub(super) fn nav_item(
    ui: &mut Ui,
    icon: NavIcon,
    label: &str,
    selected: bool,
    badge: Option<(&str, Tone)>,
) -> Response {
    let p = Palette::from_ui(ui);
    let desired = vec2(ui.available_width().max(120.0), 38.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if selected {
            p.surface
        } else if response.hovered() {
            p.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(rect, CornerRadius::same(9), bg);
        if selected {
            painter.rect_stroke(
                rect,
                CornerRadius::same(9),
                stroke(1.0, p.border),
                StrokeKind::Inside,
            );
            let indicator = Rect::from_min_max(
                pos2(rect.left() + 3.0, rect.top() + 9.0),
                pos2(rect.left() + 6.0, rect.bottom() - 9.0),
            );
            painter.rect_filled(indicator, CornerRadius::same(2), p.accent);
        }
        let icon_color = if selected { p.accent } else { p.ink_secondary };
        let text_color = if selected {
            p.ink_primary
        } else {
            p.ink_secondary
        };
        draw_nav_icon(
            painter,
            pos2(rect.left() + 21.0, rect.center().y),
            icon,
            icon_color,
        );
        painter.text(
            pos2(rect.left() + 37.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::new(13.5, FontFamily::Proportional),
            text_color,
        );
        if let Some((badge_text, tone)) = badge {
            let (badge_bg, badge_fg, _) = tone_colors(p, tone);
            let galley = painter.layout_no_wrap(
                badge_text.to_owned(),
                FontId::new(10.5, FontFamily::Monospace),
                badge_fg,
            );
            let bsize = vec2(galley.size().x + 10.0, 18.0);
            let brect = Rect::from_min_size(
                pos2(
                    rect.right() - bsize.x - 9.0,
                    rect.center().y - bsize.y * 0.5,
                ),
                bsize,
            );
            painter.rect_filled(brect, CornerRadius::same(255), badge_bg);
            painter.galley(
                pos2(
                    brect.center().x - galley.size().x * 0.5,
                    brect.center().y - galley.size().y * 0.5,
                ),
                galley,
                badge_fg,
            );
        }
    }
    response
}

pub(super) fn theme_switcher(ui: &mut Ui, dark: &mut bool) -> bool {
    let p = Palette::from_ui(ui);
    let mut changed = false;
    Frame::new()
        .fill(p.surface_subtle)
        .stroke(stroke(1.0, p.border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            let half = ((ui.available_width() - 4.0) * 0.5).max(60.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (is_dark, label) in [(false, "浅色"), (true, "深色")] {
                    let selected = *dark == is_dark;
                    let (rect, resp) = ui.allocate_exact_size(vec2(half, 26.0), Sense::click());
                    if ui.is_rect_visible(rect) {
                        let painter = ui.painter();
                        let bg = if selected {
                            p.surface
                        } else if resp.hovered() {
                            p.surface_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        painter.rect_filled(rect, CornerRadius::same(6), bg);
                        if selected {
                            painter.rect_stroke(
                                rect,
                                CornerRadius::same(6),
                                stroke(1.0, p.border_strong),
                                StrokeKind::Inside,
                            );
                        }
                        let fg = if selected { p.ink_primary } else { p.ink_muted };
                        let icon_center = pos2(rect.center().x - 16.0, rect.center().y);
                        if is_dark {
                            painter.circle_filled(icon_center, 4.3, fg);
                            painter.circle_filled(
                                icon_center + vec2(2.2, -1.4),
                                3.6,
                                if selected {
                                    p.surface
                                } else if resp.hovered() {
                                    p.surface_hover
                                } else {
                                    p.surface_subtle
                                },
                            );
                        } else {
                            painter.circle_stroke(icon_center, 2.8, stroke(1.3, fg));
                            for idx in 0..8 {
                                let angle = idx as f32 * std::f32::consts::FRAC_PI_4;
                                let dir = vec2(angle.cos(), angle.sin());
                                painter.line_segment(
                                    [icon_center + dir * 4.2, icon_center + dir * 5.6],
                                    stroke(1.1, fg),
                                );
                            }
                        }
                        painter.text(
                            pos2(rect.center().x - 6.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::new(12.0, FontFamily::Proportional),
                            fg,
                        );
                    }
                    if resp.clicked() && !selected {
                        *dark = is_dark;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Refined minimalist vector Cat & Soup brand emblem; zero external assets or textures.
pub(super) fn cat_mark(ui: &mut Ui) {
    let p = Palette::from_ui(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
    let pt = |x: f32, y: f32| rect.min + vec2(x, y);
    let paint = ui.painter();

    let badge_bg = if p.dark {
        Color32::from_rgb(40, 52, 44)
    } else {
        Color32::from_rgb(248, 241, 228)
    };
    let badge_stroke = if p.dark {
        Color32::from_rgb(72, 92, 79)
    } else {
        Color32::from_rgb(224, 206, 179)
    };
    paint.rect_filled(rect, CornerRadius::same(10), badge_bg);
    paint.rect_stroke(
        rect,
        CornerRadius::same(10),
        stroke(1.0, badge_stroke),
        StrokeKind::Inside,
    );

    let fur = Color32::from_rgb(228, 173, 114);
    let inner_ear = Color32::from_rgb(242, 206, 168);
    let ink = Color32::from_rgb(74, 54, 40);

    for ear in [
        [pt(8.0, 20.0), pt(9.0, 8.5), pt(16.5, 14.0)],
        [pt(21.5, 14.0), pt(29.0, 8.5), pt(30.0, 20.0)],
    ] {
        paint.add(Shape::convex_polygon(ear.to_vec(), fur, Stroke::NONE));
    }
    for ear in [
        [pt(10.0, 17.5), pt(10.5, 11.2), pt(14.5, 14.5)],
        [pt(23.5, 14.5), pt(27.5, 11.2), pt(28.0, 17.5)],
    ] {
        paint.add(Shape::convex_polygon(ear.to_vec(), inner_ear, Stroke::NONE));
    }
    paint.circle_filled(pt(19.0, 21.0), 10.6, fur);
    for x in [14.6, 23.4] {
        paint.circle_filled(pt(x, 20.2), 1.35, ink);
    }
    // Tiny nose & warm smile
    paint.circle_filled(pt(19.0, 22.8), 1.1, ink);
    paint.line_segment([pt(16.8, 24.4), pt(19.0, 25.3)], stroke(1.3, ink));
    paint.line_segment([pt(19.0, 25.3), pt(21.2, 24.4)], stroke(1.3, ink));
    // Subtle botanical herb leaf accent at top-right
    paint.circle_filled(pt(30.5, 30.5), 4.0, p.accent);
    paint.line_segment([pt(28.8, 30.8), pt(32.2, 29.8)], stroke(1.1, p.accent_ink));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(c: Color32) -> f32 {
        0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())
    }

    #[test]
    fn dual_theme_palettes_have_distinct_surfaces_and_strong_text_contrast() {
        let light = Palette::of(false);
        let dark = Palette::of(true);
        assert!(!light.dark && dark.dark);
        assert!(luma(light.surface) > 220.0 && luma(light.ink_primary) < 60.0);
        assert!(luma(dark.surface) < 60.0 && luma(dark.ink_primary) > 210.0);
        assert_ne!(light.canvas, light.surface);
        assert_ne!(dark.canvas, dark.surface);
        assert_ne!(light.sidebar, light.canvas);
        assert_ne!(dark.sidebar, dark.canvas);
    }

    #[test]
    fn lerp_u8_clamps_boundaries() {
        assert_eq!(lerp_u8(20, 200, -0.5), 20);
        assert_eq!(lerp_u8(20, 200, 0.0), 20);
        assert_eq!(lerp_u8(20, 200, 0.5), 110);
        assert_eq!(lerp_u8(20, 200, 1.0), 200);
        assert_eq!(lerp_u8(20, 200, 2.0), 200);
    }
}
