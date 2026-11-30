//! Event-driven native console. The draft belongs to egui; only explicit commands
//! cross into the worker. No timers, polling threads or background screenshot loop here.
mod editor;
mod samples;
mod style;

use std::{collections::VecDeque, path::PathBuf, sync::mpsc::TryRecvError, time::Instant};

use crate::{
    config::AppConfig,
    engine::worker::{Command, Event, Runtime},
    error::{AppError, Result},
};
use eframe::egui::{self, Context, RichText, Ui, ViewportCommand};
use style::{card, heading};

/// Launch the native OpenGL UI. The worker always starts paused.
pub fn launch(config: AppConfig, path: PathBuf) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([990.0, 760.0])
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
    path: PathBuf,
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

impl Console {
    fn new(ctx: &Context, config: AppConfig, path: PathBuf) -> Result<Self> {
        style::install_fonts(ctx);
        style::theme(ctx, false);
        let notifier = ctx.clone();
        let runtime = Runtime::start(config.clone(), move || notifier.request_repaint())?;
        let mut app = Self {
            draft: config,
            path,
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
        app.record(false, "工作台已打开。引擎暂停，尚未开始挂机。".into());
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
            self.dirty = false;
            self.notify(false, "配置已保存，已向工作线程发送热更新。".into());
        } else {
            self.notify(true, "文件已保存，但引擎未收到热更新命令。".into());
        }
    }

    fn reload(&mut self) {
        match AppConfig::load(&self.path) {
            Ok(config) => {
                if self.send(Command::Configure(Box::new(config.clone()))) {
                    self.draft = config;
                    self.dirty = false;
                    self.notify(false, "已从磁盘重新加载，并发送热更新。".into());
                }
            }
            Err(err) => self.notify(true, format!("重新加载失败，保留现有配置：{err}")),
        }
    }

    fn dashboard(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "01  /  DASHBOARD",
            "猫咪厨房控制台",
            "在这里观察窗口、启动挂机，并查看最近的操作记录。",
        );
        card(ui, "引擎控制", |ui| {
            ui.horizontal_wrapped(|ui| {
                let status = if self.disconnected {
                    "已断开"
                } else if self.exiting {
                    "正在退出"
                } else if self.running {
                    "● 运行中"
                } else {
                    "○ 已暂停"
                };
                ui.label(RichText::new(status).strong().color(style::accent(ui)));
                ui.add_enabled_ui(!self.disconnected && !self.exiting, |ui| {
                    if ui
                        .button(if self.running {
                            "暂停挂机"
                        } else {
                            "启动挂机"
                        })
                        .clicked()
                    {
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
            if self.dirty {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "有未应用的修改；引擎仍使用上次生效的配置。",
                );
            }
        });
        card(ui, "锁定窗口", |ui| {
            ui.label(&self.window);
            ui.horizontal_wrapped(|ui| {
                if ui.button("刷新窗口").clicked() {
                    self.send(Command::Refresh);
                }
                if ui.button("截取无损画面").clicked() {
                    self.send(Command::Capture);
                }
            });
        });
        card(ui, "本次运行统计", |ui| {
            ui.columns(2, |cols| {
                for (col, (label, count)) in cols
                    .iter_mut()
                    .zip([("扫描次数", self.scans), ("执行动作", self.actions)])
                {
                    col.weak(label);
                    col.label(RichText::new(count.to_string()).size(24.0).strong());
                }
            });
        });
        card(ui, "实时日志 · 最近 200 条", |ui| {
            egui::ScrollArea::vertical()
                .id_salt("engine-log")
                .max_height(190.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.lines {
                        let severity = if line.warning { "警告" } else { "信息" };
                        let color = if line.warning {
                            ui.visuals().warn_fg_color
                        } else {
                            ui.visuals().text_color()
                        };
                        ui.colored_label(
                            color,
                            format!(
                                "+{:02}:{:02}   {}   {}",
                                line.at / 60,
                                line.at % 60,
                                severity,
                                line.text
                            ),
                        );
                    }
                });
        });
    }

    fn nav(&mut self, ctx: &Context) {
        egui::TopBottomPanel::top("navigation").show(ctx, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                style::cat_mark(ui);
                ui.label(RichText::new("AutoLadle").size(22.0).strong());
                ui.weak("猫咪和汤  /  工作台");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(if self.dark {
                            "切换浅色"
                        } else {
                            "切换深色"
                        })
                        .clicked()
                    {
                        self.dark = !self.dark;
                        style::theme(ctx, self.dark);
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                for (page, name) in [
                    (Page::Dashboard, "控制台"),
                    (Page::Features, "功能与特权"),
                    (Page::Settings, "防检测与窗口"),
                    (Page::Templates, "模板与采样"),
                ] {
                    ui.selectable_value(&mut self.page, page, name);
                }
            });
            ui.add_space(4.0);
        });
    }

    fn footer(&mut self, ctx: &Context) {
        egui::TopBottomPanel::bottom("configuration").show(ctx, |ui| {
            if self.page != Page::Dashboard {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("保存并热更新").clicked() {
                        self.save();
                    }
                    if ui
                        .button("重新加载")
                        .on_hover_text("从磁盘覆盖草稿并应用")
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
                        "有未保存的修改"
                    } else {
                        "草稿未修改"
                    })
                    .on_hover_text(self.path.display().to_string());
                });
            }
            if let Some((warning, message)) = &self.notice {
                let mut dismiss = false;
                ui.horizontal(|ui| {
                    dismiss = ui.small_button("收起").clicked();
                    ui.colored_label(
                        if *warning {
                            ui.visuals().warn_fg_color
                        } else {
                            style::accent(ui)
                        },
                        message,
                    );
                });
                if dismiss {
                    self.notice = None;
                }
            }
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
