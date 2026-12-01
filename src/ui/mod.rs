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
use eframe::egui::{self, Context, Frame, Margin, RichText, Ui, ViewportCommand};
use style::{
    accent, accent_surface, card, heading, muted_surface, pill, primary_button, subtle_stroke,
    surface_tile, warn_surface,
};

/// Launch the native OpenGL UI. The worker always starts paused.
pub fn launch(config: AppConfig, path: PathBuf) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 780.0])
            .with_min_inner_size([560.0, 440.0]),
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

    fn status_badge(&self, ui: &Ui) -> (&'static str, egui::Color32, egui::Color32) {
        if self.disconnected {
            ("已断开", warn_surface(ui), ui.visuals().warn_fg_color)
        } else if self.exiting {
            ("正在退出", warn_surface(ui), ui.visuals().warn_fg_color)
        } else if self.running {
            ("● 运行中", accent_surface(ui), accent(ui))
        } else {
            ("○ 已暂停", muted_surface(ui), ui.visuals().text_color())
        }
    }

    fn engine_card(&mut self, ui: &mut Ui) {
        card(ui, "引擎控制", |ui| {
            let (status, bg, fg) = self.status_badge(ui);
            ui.horizontal_wrapped(|ui| {
                pill(ui, status, bg, fg);
                ui.add_enabled_ui(!self.disconnected && !self.exiting, |ui| {
                    let clicked = if self.running {
                        ui.button("暂停挂机").clicked()
                    } else {
                        primary_button(ui, "启动挂机").clicked()
                    };
                    if clicked {
                        self.send(if self.running {
                            Command::Pause
                        } else {
                            Command::Resume
                        });
                    }
                });
                if ui.button("安全退出").clicked() {
                    self.exit(ui.ctx());
                }
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                if self.active.privileges.ad_free_pass {
                    pill(ui, "免广告特权已启用", accent_surface(ui), accent(ui));
                } else {
                    pill(
                        ui,
                        "免广告未启用",
                        warn_surface(ui),
                        ui.visuals().warn_fg_color,
                    );
                }
                let upgrade_tag = match self.active.upgrade.mode {
                    UpgradeMode::LongPress => "升级: 持续长按",
                    UpgradeMode::Click => "升级: 单击",
                };
                pill(
                    ui,
                    upgrade_tag,
                    muted_surface(ui),
                    ui.visuals().text_color(),
                );
                let travel_tag =
                    if self.active.features.auto_daily_tasks && self.active.tasks.travel_agency {
                        "旅行社: 开启"
                    } else {
                        "旅行社: 关闭"
                    };
                pill(ui, travel_tag, muted_surface(ui), ui.visuals().text_color());
            });
            if self.dirty {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "存在未保存草稿；引擎当前仍按上次生效配置运行。",
                );
            }
        });
    }

    fn window_card(&mut self, ui: &mut Ui) {
        card(ui, "锁定窗口", |ui| {
            ui.label(&self.window);
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("刷新窗口").clicked() {
                    self.send(Command::Refresh);
                }
                if ui.button("截取无损画面").clicked() {
                    self.send(Command::Capture);
                }
            });
            let h = &self.active.hotkeys;
            ui.weak(format!(
                "全局快捷键：{} 启停  ·  {} 安全退出  ·  {} 截图",
                h.toggle_pause, h.safe_exit, h.quick_capture
            ));
        });
    }

    fn dashboard(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "01  /  DASHBOARD",
            "猫咪厨房控制台",
            "管理自动化启停、查看当前绑定窗口，并追踪实时视觉决策日志。",
        );
        if ui.available_width() >= 700.0 {
            ui.columns(2, |cols| {
                self.engine_card(&mut cols[0]);
                self.window_card(&mut cols[1]);
            });
        } else {
            self.engine_card(ui);
            self.window_card(ui);
        }
        let missing = self
            .templates
            .iter()
            .filter(|entry| entry.contains("缺失"))
            .count();
        let total = self.templates.len();
        let ready = total.saturating_sub(missing);
        card(ui, "本次运行概览", |ui| {
            ui.columns(3, |cols| {
                let metrics = [
                    ("视觉扫描次数", self.scans.to_string()),
                    ("执行输入动作", self.actions.to_string()),
                    ("模板就绪状态", format!("{ready} / {total}")),
                ];
                for (col, (label, value)) in cols.iter_mut().zip(metrics) {
                    surface_tile(col, |ui| {
                        ui.weak(label);
                        ui.label(RichText::new(value).size(22.0).strong().color(accent(ui)));
                    });
                }
            });
        });
        card(ui, "实时日志 · 最近 200 条", |ui| {
            ui.horizontal(|ui| {
                ui.weak(format!("当前记录 {} 条", self.lines.len()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("清空日志").clicked() {
                        self.lines.clear();
                    }
                });
            });
            Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .stroke(subtle_stroke(ui))
                .corner_radius(8)
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("engine-log")
                        .max_height(210.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            if self.lines.is_empty() {
                                ui.weak("暂无日志。");
                                return;
                            }
                            for line in &self.lines {
                                let (severity, color) = if line.warning {
                                    ("警告", ui.visuals().warn_fg_color)
                                } else {
                                    ("信息", ui.visuals().text_color())
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "+{:02}:{:02}",
                                            line.at / 60,
                                            line.at % 60
                                        ))
                                        .monospace()
                                        .weak(),
                                    );
                                    ui.label(RichText::new(severity).small().strong().color(
                                        if line.warning {
                                            ui.visuals().warn_fg_color
                                        } else {
                                            accent(ui)
                                        },
                                    ));
                                    ui.colored_label(color, &line.text);
                                });
                            }
                        });
                });
        });
    }

    fn nav(&mut self, ctx: &Context) {
        egui::TopBottomPanel::top("navigation").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                style::cat_mark(ui);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("AutoLadle").size(21.0).strong());
                        ui.weak("猫咪和汤  /  控制台");
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(if self.dark {
                            "浅色模式"
                        } else {
                            "深色模式"
                        })
                        .clicked()
                    {
                        self.dark = !self.dark;
                        style::theme(ctx, self.dark);
                    }
                    let (status, bg, fg) = self.status_badge(ui);
                    pill(ui, status, bg, fg);
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (page, name) in [
                    (Page::Dashboard, "控制台"),
                    (Page::Features, "功能与特权"),
                    (Page::Settings, "防检测与窗口"),
                    (Page::Templates, "模板与采样"),
                ] {
                    ui.selectable_value(&mut self.page, page, name);
                }
                if self.dirty {
                    pill(
                        ui,
                        "有未保存修改",
                        warn_surface(ui),
                        ui.visuals().warn_fg_color,
                    );
                }
            });
            ui.add_space(4.0);
        });
    }

    fn footer(&mut self, ctx: &Context) {
        egui::TopBottomPanel::bottom("configuration").show(ctx, |ui| {
            ui.add_space(4.0);
            if self.page != Page::Dashboard {
                ui.horizontal_wrapped(|ui| {
                    let save_clicked = if self.dirty {
                        primary_button(ui, "保存并热更新").clicked()
                    } else {
                        ui.button("保存并热更新").clicked()
                    };
                    if save_clicked {
                        self.save();
                    }
                    if ui
                        .button("重新加载")
                        .on_hover_text("从磁盘重新读取配置文件并覆盖当前草稿")
                        .clicked()
                    {
                        self.reload();
                    }
                    if ui
                        .button("恢复默认")
                        .on_hover_text("仅重置草稿，保存后生效")
                        .clicked()
                    {
                        self.draft = AppConfig::default();
                        self.dirty = true;
                        self.notify(false, "草稿已恢复默认；尚未保存或应用。".into());
                    }
                    ui.weak(if self.dirty {
                        "草稿已修改（待保存）"
                    } else {
                        "草稿已同步"
                    });
                });
            }
            ui.horizontal_wrapped(|ui| {
                let state = if self.config_on_disk {
                    "配置文件"
                } else {
                    "默认配置（尚未写入文件）"
                };
                ui.weak(format!("{state}：{}", self.display_path));
            });
            if let Some((warning, message)) = &self.notice {
                let mut dismiss = false;
                ui.horizontal_wrapped(|ui| {
                    dismiss = ui.small_button("收起").clicked();
                    ui.colored_label(
                        if *warning {
                            ui.visuals().warn_fg_color
                        } else {
                            accent(ui)
                        },
                        message,
                    );
                });
                if dismiss {
                    self.notice = None;
                }
            }
            ui.add_space(3.0);
        });
    }
}

impl eframe::App for Console {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.drain(ctx);
        self.nav(ctx);
        self.footer(ctx);
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(self.page)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    match self.page {
                        Page::Dashboard => self.dashboard(ui),
                        Page::Features => self.dirty |= editor::features(ui, &mut self.draft),
                        Page::Settings => self.dirty |= editor::settings(ui, &mut self.draft),
                        Page::Templates => self.template_page(ui),
                    }
                });
        });
    }
}
