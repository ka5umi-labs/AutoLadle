//! Event-driven native console. The draft belongs to egui; only explicit commands
//! cross into the worker. No timers, polling threads or background screenshot loop here.
mod editor;
mod samples;
mod style;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::mpsc::TryRecvError,
    time::Instant,
};

use crate::{
    config::{AppConfig, UpgradeMode},
    engine::worker::{Command, Event, Runtime},
    error::{AppError, Result},
};
use eframe::egui::{self, Context, CornerRadius, Frame, Margin, RichText, Ui, ViewportCommand};
use samples::summarize_templates;
use style::{
    ActionIcon, NavIcon, Palette, Tone, callout, card_with_header, cat_mark, danger_button,
    divider, ghost_button, kbd_chip, nav_item, page_header, pill, primary_button, secondary_button,
    segmented_choice, stat_tile, status_dot, stroke, subtle_well, theme_switcher, warm_button,
};

/// Launch the native OpenGL UI. The worker always starts paused.
pub fn launch(config: AppConfig, path: PathBuf) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 760.0])
            .with_min_inner_size([700.0, 500.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "AutoLadle · 猫咪和汤",
        options,
        Box::new(move |cc| Ok(Box::new(Console::new(&cc.egui_ctx, config, path)?))),
    )
    .map_err(|err| AppError::Ui(err.to_string()))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Page {
    Dashboard,
    Features,
    Settings,
    Templates,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum LogFilter {
    #[default]
    All,
    WarningsOnly,
}

struct Line {
    at: u64,
    warning: bool,
    text: String,
}

const LOG_LIMIT: usize = 200;

struct Console {
    draft: AppConfig,
    active: AppConfig,
    path: PathBuf,
    display_path: String,
    config_on_disk: bool,
    runtime: Runtime,
    page: Page,
    dirty: bool,
    dark: bool,
    running: bool,
    exiting: bool,
    disconnected: bool,
    window: String,
    scans: u64,
    actions: u64,
    start: Instant,
    lines: VecDeque<Line>,
    log_filter: LogFilter,
    notice: Option<(bool, String)>,
    templates: Vec<String>,
    samples: samples::Samples,
}

fn resolve_display_path(path: &Path) -> String {
    match std::path::absolute(path) {
        Ok(abs) => abs.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

fn compact_path(full: &str, max_chars: usize) -> String {
    let count = full.chars().count();
    if count <= max_chars || max_chars < 10 {
        return full.to_owned();
    }
    let tail_len = max_chars.saturating_sub(4);
    let tail: String = full.chars().skip(count.saturating_sub(tail_len)).collect();
    format!("…{tail}")
}

impl Console {
    fn new(ctx: &Context, config: AppConfig, path: PathBuf) -> Result<Self> {
        style::install_fonts(ctx);
        style::theme(ctx, false);
        let notifier = ctx.clone();
        let runtime = Runtime::start(config.clone(), move || notifier.request_repaint())?;
        let display_path = resolve_display_path(&path);
        let config_on_disk = path.is_file();
        let mut app = Self {
            draft: config.clone(),
            active: config,
            path,
            display_path,
            config_on_disk,
            runtime,
            page: Page::Dashboard,
            dirty: false,
            dark: false,
            running: false,
            exiting: false,
            disconnected: false,
            window: "等待窗口信息…".into(),
            scans: 0,
            actions: 0,
            start: Instant::now(),
            lines: VecDeque::with_capacity(LOG_LIMIT),
            log_filter: LogFilter::All,
            notice: None,
            templates: Vec::new(),
            samples: Default::default(),
        };
        if app.config_on_disk {
            app.record(
                false,
                format!("工作台已打开（已暂停）。已加载配置：{}", app.display_path),
            );
        } else {
            app.record(
                false,
                format!(
                    "工作台已打开（已暂停）。未找到 {}，当前使用内置默认值。",
                    app.display_path
                ),
            );
        }
        app.send(Command::Refresh);
        Ok(app)
    }

    fn record(&mut self, warning: bool, text: String) {
        if self.lines.len() == LOG_LIMIT {
            self.lines.pop_front();
        }
        self.lines.push_back(Line {
            at: self.start.elapsed().as_secs(),
            warning,
            text,
        });
    }

    fn notify(&mut self, warning: bool, text: String) {
        if warning {
            tracing::warn!("{text}");
        }
        self.notice = Some((warning, text.clone()));
        self.record(warning, text);
    }

    fn send(&mut self, cmd: Command) -> bool {
        match self.runtime.send(cmd) {
            Ok(()) => true,
            Err(err) => {
                self.notify(true, format!("引擎未收到命令：{err}"));
                false
            }
        }
    }

    fn drain(&mut self, ctx: &Context) {
        if self.disconnected {
            return;
        }
        loop {
            match self.runtime.events.try_recv() {
                Ok(Event::Running(flag)) => self.running = flag,
                Ok(Event::Window(info)) => self.window = info,
                Ok(Event::Stats { scans, actions }) => {
                    self.scans = scans;
                    self.actions = actions;
                }
                Ok(Event::Log { warning, text }) => {
                    if warning {
                        self.notice = Some((true, text.clone()));
                    }
                    self.record(warning, text);
                }
                Ok(Event::Templates(items)) => self.templates = items,
                Ok(Event::Captured(path)) => {
                    self.notify(false, format!("已保存客户区截图：{}", path.display()));
                    self.samples.captured(path);
                }
                Ok(Event::Exited) => {
                    self.disconnected = true;
                    self.running = false;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.disconnected = true;
                    self.running = false;
                    self.notify(true, "引擎事件通道已断开，请关闭后重新启动应用。".into());
                    if self.exiting {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    break;
                }
            }
        }
    }

    fn exit(&mut self, ctx: &Context) {
        if self.disconnected {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if !self.exiting {
            self.exiting = self.send(Command::Exit);
        }
    }

    fn toggle_running(&mut self) {
        if self.disconnected || self.exiting {
            return;
        }
        self.send(if self.running {
            Command::Pause
        } else {
            Command::Resume
        });
    }

    fn save(&mut self) {
        if let Err(err) = self
            .draft
            .validate()
            .and_then(|()| self.draft.save(&self.path))
        {
            self.notify(true, format!("配置未保存：{err}"));
        } else if self.send(Command::Configure(Box::new(self.draft.clone()))) {
            self.active = self.draft.clone();
            self.config_on_disk = true;
            self.dirty = false;
            self.notify(
                false,
                format!("配置已保存至 {}，并发送热更新。", self.display_path),
            );
        } else {
            self.config_on_disk = true;
            self.notify(true, "文件已保存，但引擎未收到热更新命令。".into());
        }
    }

    fn reload(&mut self) {
        match AppConfig::load(&self.path) {
            Ok(config) => {
                if self.send(Command::Configure(Box::new(config.clone()))) {
                    self.active = config.clone();
                    self.draft = config;
                    self.config_on_disk = true;
                    self.dirty = false;
                    self.notify(false, "已从磁盘重新加载，并发送热更新。".into());
                }
            }
            Err(err) => self.notify(true, format!("重新加载失败，保留现有配置：{err}")),
        }
    }

    fn reset_defaults(&mut self) {
        self.draft = AppConfig::default();
        self.dirty = true;
        self.notify(false, "草稿已恢复默认；尚未保存或应用。".into());
    }

    fn engine_status(&self) -> (&'static str, Tone) {
        if self.disconnected {
            ("连接已断开", Tone::Danger)
        } else if self.exiting {
            ("正在退出", Tone::Warm)
        } else if self.running {
            ("运行中", Tone::Accent)
        } else {
            ("已暂停", Tone::Muted)
        }
    }

    fn engine_card(&mut self, ui: &mut Ui) {
        let p = Palette::from_ui(ui);
        let (status_text, status_tone) = self.engine_status();
        card_with_header(
            ui,
            "引擎控制",
            Some("窗口级视觉调度 · 纯事件驱动"),
            |ui| {
                pill(ui, status_text, status_tone, true);
            },
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!self.disconnected && !self.exiting, |ui| {
                        let clicked = if self.running {
                            warm_button(ui, "暂停挂机", Some(ActionIcon::Pause)).clicked()
                        } else {
                            primary_button(ui, "启动挂机", Some(ActionIcon::Play)).clicked()
                        };
                        if clicked {
                            self.toggle_running();
                        }
                    });
                    if danger_button(ui, "安全退出", Some(ActionIcon::Power)).clicked() {
                        self.exit(ui.ctx());
                    }
                });

                ui.add_space(10.0);
                divider(ui);
                ui.add_space(8.0);

                ui.label(RichText::new("当前生效策略").size(11.5).color(p.ink_muted));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if self.active.privileges.ad_free_pass {
                        pill(ui, "免广告特权已启用", Tone::Accent, false);
                    } else {
                        pill(ui, "免广告未启用", Tone::Warm, false);
                    }
                    let upgrade_tag = match self.active.upgrade.mode {
                        UpgradeMode::LongPress => "升级 · 持续长按",
                        UpgradeMode::Click => "升级 · 单击",
                    };
                    pill(ui, upgrade_tag, Tone::Muted, false);
                    let travel_tag = if self.active.features.auto_daily_tasks
                        && self.active.tasks.travel_agency
                    {
                        "旅行社 · 开启"
                    } else {
                        "旅行社 · 关闭"
                    };
                    pill(ui, travel_tag, Tone::Muted, false);
                });

                if self.dirty {
                    ui.add_space(8.0);
                    callout(
                        ui,
                        Tone::Warm,
                        "存在未保存草稿；引擎当前仍按上次生效配置运行。可点击底栏「保存并热更新」。",
                    );
                }
            },
        );
    }

    fn window_card(&mut self, ui: &mut Ui) {
        let p = Palette::from_ui(ui);
        let bound = !self.window.contains("未找到") && !self.window.contains("等待");
        card_with_header(
            ui,
            "锁定窗口",
            Some("目标客户区绑定与无损采样"),
            |ui| {
                pill(
                    ui,
                    if bound { "已识别" } else { "待刷新" },
                    if bound { Tone::Accent } else { Tone::Muted },
                    bound,
                );
            },
            |ui| {
                subtle_well(ui, |ui| {
                    ui.label(RichText::new(&self.window).size(12.5).color(p.ink_primary));
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if secondary_button(ui, "刷新窗口", Some(ActionIcon::Refresh)).clicked() {
                        self.send(Command::Refresh);
                    }
                    if secondary_button(ui, "截取无损画面", Some(ActionIcon::Camera)).clicked()
                    {
                        self.send(Command::Capture);
                    }
                });
                ui.add_space(10.0);
                divider(ui);
                ui.add_space(8.0);
                let h = &self.active.hotkeys;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    kbd_chip(ui, &h.toggle_pause);
                    ui.label(RichText::new("启停").size(11.8).color(p.ink_secondary));
                    ui.add_space(6.0);
                    kbd_chip(ui, &h.safe_exit);
                    ui.label(RichText::new("安全退出").size(11.8).color(p.ink_secondary));
                    ui.add_space(6.0);
                    kbd_chip(ui, &h.quick_capture);
                    ui.label(RichText::new("截图").size(11.8).color(p.ink_secondary));
                });
            },
        );
    }

    fn dashboard(&mut self, ui: &mut Ui) {
        let p = Palette::from_ui(ui);
        page_header(
            ui,
            "01  /  DASHBOARD",
            "猫咪厨房控制台",
            "管理自动化启停、查看当前绑定窗口，并追踪实时视觉决策日志。",
        );

        if ui.available_width() >= 660.0 {
            ui.columns(2, |cols| {
                self.engine_card(&mut cols[0]);
                self.window_card(&mut cols[1]);
            });
        } else {
            self.engine_card(ui);
            ui.add_space(10.0);
            self.window_card(ui);
        }

        ui.add_space(12.0);

        let (total, ready, missing, _) = summarize_templates(&self.templates);
        let ready_ratio = if total > 0 {
            Some(ready as f32 / total as f32)
        } else {
            None
        };
        let template_caption = if total == 0 {
            "等待模板清单反馈".to_owned()
        } else if missing == 0 {
            "所有必需模板就绪".to_owned()
        } else {
            format!("缺失 {missing} 项，请前往模板页检查")
        };
        let template_tone = if total == 0 {
            Tone::Muted
        } else if missing == 0 {
            Tone::Accent
        } else {
            Tone::Warm
        };

        if ui.available_width() >= 560.0 {
            ui.columns(3, |cols| {
                stat_tile(
                    &mut cols[0],
                    "视觉扫描次数",
                    &self.scans.to_string(),
                    "按设定间隔休眠，空闲零轮询",
                    Tone::Accent,
                    None,
                );
                stat_tile(
                    &mut cols[1],
                    "执行输入动作",
                    &self.actions.to_string(),
                    "仅向锁定窗口客户区派发",
                    Tone::Accent,
                    None,
                );
                stat_tile(
                    &mut cols[2],
                    "模板就绪状态",
                    &format!("{ready} / {total}"),
                    &template_caption,
                    template_tone,
                    ready_ratio,
                );
            });
        } else {
            stat_tile(
                ui,
                "视觉扫描次数",
                &self.scans.to_string(),
                "按设定间隔休眠，空闲零轮询",
                Tone::Accent,
                None,
            );
            ui.add_space(8.0);
            stat_tile(
                ui,
                "执行输入动作",
                &self.actions.to_string(),
                "仅向锁定窗口客户区派发",
                Tone::Accent,
                None,
            );
            ui.add_space(8.0);
            stat_tile(
                ui,
                "模板就绪状态",
                &format!("{ready} / {total}"),
                &template_caption,
                template_tone,
                ready_ratio,
            );
        }

        ui.add_space(12.0);

        let warn_count = self.lines.iter().filter(|l| l.warning).count();
        let log_subtitle = format!(
            "当前记录 {} / {} 条 · 警告 {} 条",
            self.lines.len(),
            LOG_LIMIT,
            warn_count
        );
        let mut clear_clicked = false;
        let active_filter = self.log_filter;
        let mut next_filter = active_filter;
        card_with_header(
            ui,
            "实时日志",
            Some(&log_subtitle),
            |ui| {
                if ghost_button(ui, "清空日志").clicked() {
                    clear_clicked = true;
                }
                ui.add_space(4.0);
                segmented_choice(
                    ui,
                    &mut next_filter,
                    &[
                        (LogFilter::All, "全部", None),
                        (LogFilter::WarningsOnly, "仅警告", None),
                    ],
                );
            },
            |ui| {
                Frame::new()
                    .fill(p.log_bg)
                    .stroke(stroke(1.0, p.border))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .id_salt("engine-log")
                            .max_height(230.0)
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut shown = 0usize;
                                for line in &self.lines {
                                    if active_filter == LogFilter::WarningsOnly && !line.warning {
                                        continue;
                                    }
                                    shown += 1;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 7.0;
                                        ui.label(
                                            RichText::new(format!(
                                                "+{:02}:{:02}",
                                                line.at / 60,
                                                line.at % 60
                                            ))
                                            .monospace()
                                            .size(11.5)
                                            .color(p.ink_muted),
                                        );
                                        if line.warning {
                                            pill(ui, "警告", Tone::Warm, false);
                                        } else {
                                            pill(ui, "信息", Tone::Accent, false);
                                        }
                                        ui.label(RichText::new(&line.text).size(12.5).color(
                                            if line.warning {
                                                p.warm_ink
                                            } else {
                                                p.ink_primary
                                            },
                                        ));
                                    });
                                    ui.add_space(2.0);
                                }
                                if shown == 0 {
                                    ui.label(
                                        RichText::new(match active_filter {
                                            LogFilter::All => "暂无日志记录。",
                                            LogFilter::WarningsOnly => "当前没有警告级别日志。",
                                        })
                                        .size(12.2)
                                        .color(p.ink_muted),
                                    );
                                }
                            });
                    });
            },
        );
        if next_filter != self.log_filter {
            self.log_filter = next_filter;
            ui.ctx().request_repaint();
        }
        if clear_clicked {
            self.lines.clear();
        }
    }

    fn sidebar(&mut self, ctx: &Context) {
        let p = Palette::of(self.dark);
        let (_, _, missing, _) = summarize_templates(&self.templates);
        let missing_label = (missing > 0).then(|| missing.to_string());

        egui::SidePanel::left("navigation")
            .resizable(false)
            .exact_width(224.0)
            .frame(
                Frame::new()
                    .fill(p.sidebar)
                    .stroke(stroke(1.0, p.border))
                    .inner_margin(Margin::symmetric(14, 16)),
            )
            .show(ctx, |ui| {
                // Brand block
                ui.horizontal(|ui| {
                    cat_mark(ui);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new("AutoLadle")
                                .size(17.5)
                                .strong()
                                .color(p.ink_primary),
                        );
                        ui.label(
                            RichText::new("猫咪和汤 · 视觉助手")
                                .size(11.2)
                                .color(p.ink_muted),
                        );
                    });
                });

                ui.add_space(14.0);

                // Live status capsule card
                let (status_text, status_tone) = self.engine_status();
                Frame::new()
                    .fill(p.surface)
                    .stroke(stroke(1.0, p.border))
                    .corner_radius(CornerRadius::same(11))
                    .inner_margin(Margin::symmetric(11, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (_, fg, led) = style::tone_colors(p, status_tone);
                            status_dot(ui, led, true);
                            ui.label(RichText::new(status_text).size(12.8).strong().color(fg));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if self.active.privileges.ad_free_pass {
                                        pill(ui, "免广", Tone::Accent, false);
                                    } else {
                                        pill(ui, "安全", Tone::Warm, false);
                                    }
                                },
                            );
                        });
                        ui.add_space(8.0);
                        ui.add_enabled_ui(!self.disconnected && !self.exiting, |ui| {
                            ui.with_layout(
                                egui::Layout::top_down_justified(egui::Align::Center),
                                |ui| {
                                    let clicked = if self.running {
                                        warm_button(ui, "暂停挂机", Some(ActionIcon::Pause))
                                            .clicked()
                                    } else {
                                        primary_button(ui, "启动挂机", Some(ActionIcon::Play))
                                            .clicked()
                                    };
                                    if clicked {
                                        self.toggle_running();
                                    }
                                },
                            );
                        });
                    });

                ui.add_space(14.0);
                ui.label(RichText::new("工作区").size(11.0).color(p.ink_muted));
                ui.add_space(4.0);

                let nav_entries = [
                    (Page::Dashboard, NavIcon::Dashboard, "控制台", None),
                    (Page::Features, NavIcon::Features, "功能与特权", None),
                    (Page::Settings, NavIcon::Settings, "防检测与窗口", None),
                    (
                        Page::Templates,
                        NavIcon::Templates,
                        "模板与采样",
                        missing_label.as_deref().map(|b| (b, Tone::Danger)),
                    ),
                ];
                for (page, icon, label, badge) in nav_entries {
                    if nav_item(ui, icon, label, self.page == page, badge).clicked() {
                        self.page = page;
                    }
                    ui.add_space(2.0);
                }

                // Bottom anchored utilities
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    if theme_switcher(ui, &mut self.dark) {
                        style::theme(ctx, self.dark);
                    }
                    if ui.available_height() >= 145.0 {
                        ui.add_space(8.0);

                        // Compact hotkey reference
                        Frame::new()
                            .fill(p.surface_subtle)
                            .stroke(stroke(1.0, p.border))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                    let h = &self.active.hotkeys;
                                    for (key, desc) in [
                                        (&h.toggle_pause, "启停切换"),
                                        (&h.safe_exit, "安全退出"),
                                        (&h.quick_capture, "快速截图"),
                                    ] {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(desc)
                                                    .size(11.2)
                                                    .color(p.ink_secondary),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    kbd_chip(ui, key);
                                                },
                                            );
                                        });
                                    }
                                });
                            });
                    }

                    if self.dirty && ui.available_height() >= 34.0 {
                        ui.add_space(8.0);
                        pill(ui, "草稿有未保存修改", Tone::Warm, true);
                    }
                });
            });
    }

    fn footer(&mut self, ctx: &Context) {
        let p = Palette::of(self.dark);
        egui::TopBottomPanel::bottom("configuration")
            .frame(
                Frame::new()
                    .fill(p.surface)
                    .stroke(stroke(1.0, p.border))
                    .inner_margin(Margin::symmetric(18, 9)),
            )
            .show(ctx, |ui| {
                if let Some((warning, message)) = self.notice.clone() {
                    let mut dismiss = false;
                    let tone = if warning { Tone::Warm } else { Tone::Accent };
                    let (bg, fg, bar) = style::tone_colors(p, tone);
                    Frame::new()
                        .fill(bg)
                        .stroke(stroke(1.0, bar.linear_multiply(0.32)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                status_dot(ui, bar, false);
                                let text_width = (ui.available_width() - 64.0).max(80.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(text_width, 18.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&message).size(12.2).color(fg),
                                            )
                                            .wrap(),
                                        );
                                    },
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ghost_button(ui, "收起").clicked() {
                                            dismiss = true;
                                        }
                                    },
                                );
                            });
                        });
                    if dismiss {
                        self.notice = None;
                    }
                    ui.add_space(6.0);
                }

                let mut trigger_save = false;
                let mut trigger_reload = false;
                let mut trigger_reset = false;
                let wide_footer = ui.available_width() >= 760.0;
                let dot_color = if self.dirty {
                    p.warm
                } else if self.config_on_disk {
                    p.accent
                } else {
                    p.ink_muted
                };
                let state_label = if self.dirty {
                    "草稿待保存"
                } else if self.config_on_disk {
                    "配置已同步"
                } else {
                    "内置默认（未落盘）"
                };
                let compact = compact_path(&self.display_path, if wide_footer { 46 } else { 64 });

                if wide_footer {
                    ui.horizontal(|ui| {
                        status_dot(ui, dot_color, self.dirty);
                        ui.label(RichText::new(state_label).size(12.0).strong().color(
                            if self.dirty {
                                p.warm_ink
                            } else {
                                p.ink_secondary
                            },
                        ));
                        ui.label(
                            RichText::new(&compact)
                                .monospace()
                                .size(11.5)
                                .color(p.ink_muted),
                        )
                        .on_hover_text(&self.display_path);

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            trigger_save = if self.dirty {
                                primary_button(ui, "保存并热更新", Some(ActionIcon::Save)).clicked()
                            } else {
                                secondary_button(ui, "保存并热更新", Some(ActionIcon::Save))
                                    .clicked()
                            };
                            trigger_reload =
                                secondary_button(ui, "重新加载", Some(ActionIcon::Refresh))
                                    .on_hover_text("从磁盘重新读取配置文件并覆盖当前草稿")
                                    .clicked();
                            trigger_reset = ghost_button(ui, "恢复默认")
                                .on_hover_text("仅重置草稿，保存后生效")
                                .clicked();
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        trigger_save = if self.dirty {
                            primary_button(ui, "保存并热更新", Some(ActionIcon::Save)).clicked()
                        } else {
                            secondary_button(ui, "保存并热更新", Some(ActionIcon::Save)).clicked()
                        };
                        trigger_reload =
                            secondary_button(ui, "重新加载", Some(ActionIcon::Refresh))
                                .on_hover_text("从磁盘重新读取配置文件并覆盖当前草稿")
                                .clicked();
                        trigger_reset = ghost_button(ui, "恢复默认")
                            .on_hover_text("仅重置草稿，保存后生效")
                            .clicked();
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        status_dot(ui, dot_color, self.dirty);
                        ui.label(RichText::new(state_label).size(11.8).strong().color(
                            if self.dirty {
                                p.warm_ink
                            } else {
                                p.ink_secondary
                            },
                        ));
                        ui.label(
                            RichText::new(&compact)
                                .monospace()
                                .size(11.2)
                                .color(p.ink_muted),
                        )
                        .on_hover_text(&self.display_path);
                    });
                }

                if trigger_save {
                    self.save();
                } else if trigger_reload {
                    self.reload();
                } else if trigger_reset {
                    self.reset_defaults();
                }
            });
    }
}

impl eframe::App for Console {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.drain(ctx);
        self.sidebar(ctx);
        self.footer(ctx);
        let p = Palette::of(self.dark);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.canvas)
                    .inner_margin(Margin::symmetric(24, 18)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(self.page)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        Page::Dashboard => self.dashboard(ui),
                        Page::Features => self.dirty |= editor::features(ui, &mut self.draft),
                        Page::Settings => self.dirty |= editor::settings(ui, &mut self.draft),
                        Page::Templates => self.template_page(ui),
                    });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn compact_path_preserves_short_and_truncates_long_paths_utf8_safely() {
        assert_eq!(compact_path("", 48), "");
        assert_eq!(compact_path("config.toml", 48), "config.toml");
        assert_eq!(compact_path("config.toml", 4), "config.toml");
        let long = r"C:\Users\示例用户\Documents\AutoLadle\configs\production\config.toml";
        let shortened = compact_path(long, 24);
        assert!(shortened.starts_with('…'));
        assert!(shortened.ends_with("config.toml"));
        assert!(shortened.chars().count() <= 24);
    }

    #[test]
    fn headless_ui_renders_both_themes_and_sizes_with_zero_idle_repaint() {
        for dark in [false, true] {
            for size in [egui::vec2(1080.0, 760.0), egui::vec2(700.0, 500.0)] {
                let ctx = Context::default();
                style::theme(&ctx, dark);
                let mut cfg = AppConfig::default();
                let mut dark_state = dark;
                let mut page = Page::Dashboard;
                let mut changed = false;

                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                // Run several frames with advancing time so initial Grid/ScrollArea sizing settles.
                let mut draw = |ctx: &Context| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("headless-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                cat_mark(ui);
                                assert!(!theme_switcher(ui, &mut dark_state));
                                if nav_item(
                                    ui,
                                    NavIcon::Dashboard,
                                    "控制台",
                                    page == Page::Dashboard,
                                    None,
                                )
                                .clicked()
                                {
                                    page = Page::Dashboard;
                                }
                                card_with_header(
                                    ui,
                                    "状态概览",
                                    Some("窄窗下副标题自动换行且不与右侧胶囊冲突"),
                                    |ui| {
                                        pill(ui, "已暂停", Tone::Muted, true);
                                    },
                                    |ui| {
                                        stat_tile(
                                            ui,
                                            "视觉扫描次数",
                                            "0",
                                            "空闲零轮询",
                                            Tone::Accent,
                                            Some(0.5),
                                        );
                                        ui.add_space(6.0);
                                        callout(ui, Tone::Warm, "提示条在窄窗下自动换行。");
                                    },
                                );
                                changed |= editor::features(ui, &mut cfg);
                                changed |= editor::settings(ui, &mut cfg);
                                changed |= editor::template_options(ui, &mut cfg);
                            });
                    });
                };
                let mut last_output = ctx.run(input.clone(), &mut draw);
                for frame in 1..=6 {
                    let mut stepped = input.clone();
                    stepped.time = Some(f64::from(frame) * 0.25);
                    last_output = ctx.run(stepped, &mut draw);
                }

                assert!(!changed, "idle render must not mutate config draft");
                assert_eq!(cfg, AppConfig::default());
                assert!(!last_output.shapes.is_empty());
                let repaint_delay = last_output
                    .viewport_output
                    .get(&egui::ViewportId::ROOT)
                    .map(|vp| vp.repaint_delay);
                assert_eq!(
                    repaint_delay,
                    Some(Duration::MAX),
                    "idle UI must not schedule background repaint timers"
                );
            }
        }
    }
}
