//! Event-driven native Slint console. The UI draft lives on the main thread; only explicit
//! commands cross into the worker. Zero timers, polling threads, or background capture loops.
mod binding;
mod fonts;
mod samples;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::TryRecvError,
    },
    time::Instant,
};

use crate::{
    config::AppConfig,
    engine::worker::{Command, Event, Runtime},
    error::{AppError, Result},
};
use slint::{CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

#[expect(
    missing_debug_implementations,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo,
    clippy::clone_on_ref_ptr,
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    reason = "slint-build codegen only suppresses clippy::{all,pedantic,nursery}"
)]
mod generated {
    slint::include_modules!();
}

use generated::{AppState, AppWindow, LogEntry, TemplateRow, Theme};

const LOG_LIMIT: usize = 200;

thread_local! {
    static EVENT_PUMP: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

struct PumpGuard;

impl Drop for PumpGuard {
    fn drop(&mut self) {
        EVENT_PUMP.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

fn schedule_pump(scheduled: &Arc<AtomicBool>) {
    if !scheduled.swap(true, Ordering::AcqRel) {
        let flag = Arc::clone(scheduled);
        if let Err(err) = slint::invoke_from_event_loop(move || {
            flag.store(false, Ordering::Release);
            let pump = EVENT_PUMP.with(|slot| slot.borrow().as_ref().map(Rc::clone));
            if let Some(callback) = pump {
                callback();
            }
        }) {
            scheduled.store(false, Ordering::Release);
            tracing::debug!("事件循环未接收唤醒：{err}");
        }
    }
}

fn resolve_display_path(path: &Path) -> String {
    match std::path::absolute(path) {
        Ok(abs) => abs.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

struct Console {
    window: AppWindow,
    draft_base: AppConfig,
    active: AppConfig,
    path: PathBuf,
    display_path: String,
    config_on_disk: bool,
    runtime: Runtime,
    wake_scheduled: Arc<AtomicBool>,
    active_page: i32,
    dirty: bool,
    running: bool,
    exiting: bool,
    disconnected: bool,
    start: Instant,
    log_model: Rc<VecModel<LogEntry>>,
    log_revision: i32,
    template_model: Rc<VecModel<TemplateRow>>,
    samples: samples::Samples,
}

impl Console {
    fn new(window: AppWindow, config: AppConfig, path: PathBuf) -> Result<Self> {
        let wake_scheduled = Arc::new(AtomicBool::new(false));
        let runtime_wake = Arc::clone(&wake_scheduled);
        let runtime = Runtime::start(config.clone(), move || schedule_pump(&runtime_wake))?;

        let display_path = resolve_display_path(&path);
        let config_on_disk = path.is_file();
        let log_model = Rc::new(VecModel::<LogEntry>::default());
        let template_model = Rc::new(VecModel::<TemplateRow>::default());

        let theme = window.global::<Theme<'_>>();
        theme.set_ui_font(SharedString::from(fonts::detect_ui_font()));
        theme.set_mono_font(SharedString::from(fonts::detect_mono_font()));
        theme.set_dark_mode(false);

        let state = window.global::<AppState<'_>>();
        state.set_logs(ModelRc::from(Rc::clone(&log_model)));
        state.set_templates(ModelRc::from(Rc::clone(&template_model)));
        state.set_config_on_disk(config_on_disk);
        state.set_config_display_path(SharedString::from(display_path.as_str()));
        binding::push_active_summary(&state, &config);
        binding::push_draft_to_ui(&state, &config);

        let mut console = Self {
            window,
            draft_base: config.clone(),
            active: config,
            path,
            display_path,
            config_on_disk,
            runtime,
            wake_scheduled,
            active_page: 0,
            dirty: false,
            running: false,
            exiting: false,
            disconnected: false,
            start: Instant::now(),
            log_model,
            log_revision: 0,
            template_model,
            samples: samples::Samples::default(),
        };

        if console.config_on_disk {
            console.record(
                false,
                format!(
                    "工作台已打开（已暂停）。已加载配置：{}",
                    console.display_path
                ),
            );
        } else {
            console.record(
                false,
                format!(
                    "工作台已打开（已暂停）。未找到 {}，当前使用内置默认值。",
                    console.display_path
                ),
            );
        }
        let _sent = console.send(Command::Refresh);
        Ok(console)
    }

    fn record(&mut self, warning: bool, text: String) {
        if self.log_model.row_count() >= LOG_LIMIT {
            let _dropped = self.log_model.remove(0);
        }
        self.log_model.push(LogEntry {
            time: SharedString::from(binding::format_elapsed(self.start.elapsed().as_secs())),
            warning,
            text: SharedString::from(text),
        });
        self.log_revision = self.log_revision.wrapping_add(1);
        let state = self.window.global::<AppState<'_>>();
        state.set_log_count(i32::try_from(self.log_model.row_count()).unwrap_or(i32::MAX));
        state.set_log_revision(self.log_revision);
    }

    fn notify(&mut self, warning: bool, text: String) {
        if warning {
            tracing::warn!("{text}");
        }
        let state = self.window.global::<AppState<'_>>();
        state.set_notice_warning(warning);
        state.set_notice_text(SharedString::from(text.as_str()));
        state.set_notice_visible(true);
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

    fn set_dirty(&mut self, value: bool) {
        if self.dirty != value {
            self.dirty = value;
            self.window.global::<AppState<'_>>().set_dirty(value);
        }
    }

    fn sync_preview(&self) {
        let snap = self.samples.snapshot();
        let state = self.window.global::<AppState<'_>>();
        state.set_preview_has_path(snap.has_path);
        state.set_preview_path(SharedString::from(snap.path_text));
        state.set_preview_loading(snap.loading);
        state.set_preview_error(snap.error);
        if let Some(preview) = snap.ready {
            state.set_preview_image(preview.image);
            state.set_preview_orig_width(i32::try_from(preview.original.0).unwrap_or(0));
            state.set_preview_orig_height(i32::try_from(preview.original.1).unwrap_or(0));
            state.set_preview_thumb_width(i32::try_from(preview.thumb_size.0).unwrap_or(0));
            state.set_preview_thumb_height(i32::try_from(preview.thumb_size.1).unwrap_or(0));
            state.set_preview_chrome_top(i32::try_from(preview.chrome_top_px).unwrap_or(0));
            state.set_preview_ready(true);
        } else {
            state.set_preview_image(Image::default());
            state.set_preview_orig_width(0);
            state.set_preview_orig_height(0);
            state.set_preview_thumb_width(0);
            state.set_preview_thumb_height(0);
            state.set_preview_chrome_top(0);
            state.set_preview_ready(false);
        }
    }

    fn poll_samples(&mut self) {
        let on_templates = self.active_page == 3;
        match self
            .samples
            .poll(on_templates, &self.wake_scheduled, schedule_pump)
        {
            Ok(changed) => {
                if changed {
                    self.sync_preview();
                }
            }
            Err(err) => {
                self.sync_preview();
                self.notify(true, format!("截图预览失败：{err}"));
            }
        }
    }

    fn drain(&mut self) -> bool {
        let mut should_quit = false;
        if !self.disconnected {
            loop {
                match self.runtime.events.try_recv() {
                    Ok(Event::Running(flag)) => {
                        self.running = flag;
                        self.window.global::<AppState<'_>>().set_running(flag);
                    }
                    Ok(Event::Window(info)) => {
                        let (line1, line2, locked) = binding::split_window_info(&info);
                        let state = self.window.global::<AppState<'_>>();
                        state.set_window_line_1(SharedString::from(line1));
                        state.set_window_line_2(SharedString::from(line2));
                        state.set_window_locked(locked);
                    }
                    Ok(Event::Stats { scans, actions }) => {
                        let state = self.window.global::<AppState<'_>>();
                        state.set_scans_text(SharedString::from(scans.to_string()));
                        state.set_actions_text(SharedString::from(actions.to_string()));
                    }
                    Ok(Event::Log { warning, text }) => {
                        if warning {
                            let state = self.window.global::<AppState<'_>>();
                            state.set_notice_warning(true);
                            state.set_notice_text(SharedString::from(text.as_str()));
                            state.set_notice_visible(true);
                        }
                        self.record(warning, text);
                    }
                    Ok(Event::Templates(items)) => {
                        let rows: Vec<TemplateRow> = items
                            .iter()
                            .map(|s| binding::parse_template_row(s))
                            .collect();
                        let missing = rows.iter().filter(|r| r.missing).count();
                        let total = rows.len();
                        let ready = total.saturating_sub(missing);
                        self.template_model.set_vec(rows);
                        let state = self.window.global::<AppState<'_>>();
                        state.set_templates_ready(i32::try_from(ready).unwrap_or(0));
                        state.set_templates_missing(i32::try_from(missing).unwrap_or(0));
                        state.set_templates_total(i32::try_from(total).unwrap_or(0));
                    }
                    Ok(Event::Captured(path)) => {
                        self.notify(false, format!("已保存客户区截图：{}", path.display()));
                        self.samples.captured(path);
                        self.sync_preview();
                    }
                    Ok(Event::Exited) => {
                        self.disconnected = true;
                        self.running = false;
                        let state = self.window.global::<AppState<'_>>();
                        state.set_disconnected(true);
                        state.set_running(false);
                        should_quit = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.disconnected = true;
                        self.running = false;
                        let state = self.window.global::<AppState<'_>>();
                        state.set_disconnected(true);
                        state.set_running(false);
                        self.notify(true, "引擎事件通道已断开，请关闭后重新启动应用。".into());
                        if self.exiting {
                            should_quit = true;
                        }
                        break;
                    }
                }
            }
        }
        self.poll_samples();
        should_quit
    }

    fn request_exit(&mut self) -> bool {
        if self.disconnected {
            return true;
        }
        if !self.exiting {
            if self.send(Command::Exit) {
                self.exiting = true;
                self.window.global::<AppState<'_>>().set_exiting(true);
            } else {
                self.disconnected = true;
                self.window.global::<AppState<'_>>().set_disconnected(true);
                return true;
            }
        }
        false
    }

    fn save_config(&mut self) {
        let draft = {
            let state = self.window.global::<AppState<'_>>();
            binding::read_draft_from_ui(&state, &self.draft_base)
        };
        let cfg = match draft.and_then(|c| c.validate().map(|()| c)) {
            Ok(cfg) => cfg,
            Err(err) => {
                self.notify(true, format!("配置未保存：{err}"));
                return;
            }
        };
        if let Err(err) = cfg.save(&self.path) {
            self.notify(true, format!("配置未保存：{err}"));
            return;
        }
        self.config_on_disk = true;
        self.window
            .global::<AppState<'_>>()
            .set_config_on_disk(true);
        if self.send(Command::Configure(Box::new(cfg.clone()))) {
            self.draft_base = cfg.clone();
            self.active = cfg;
            let state = self.window.global::<AppState<'_>>();
            binding::push_active_summary(&state, &self.active);
            binding::push_draft_to_ui(&state, &self.draft_base);
            self.set_dirty(false);
            self.notify(
                false,
                format!("配置已保存至 {}，并发送热更新。", self.display_path),
            );
        } else {
            self.notify(true, "文件已保存，但引擎未收到热更新命令。".into());
        }
    }

    fn reload_config(&mut self) {
        match AppConfig::load(&self.path) {
            Ok(cfg) => {
                if self.send(Command::Configure(Box::new(cfg.clone()))) {
                    self.draft_base = cfg.clone();
                    self.active = cfg;
                    self.config_on_disk = true;
                    let state = self.window.global::<AppState<'_>>();
                    state.set_config_on_disk(true);
                    binding::push_active_summary(&state, &self.active);
                    binding::push_draft_to_ui(&state, &self.draft_base);
                    self.set_dirty(false);
                    self.notify(false, "已从磁盘重新加载，并发送热更新。".into());
                }
            }
            Err(err) => self.notify(true, format!("重新加载失败，保留现有配置：{err}")),
        }
    }

    fn reset_defaults(&mut self) {
        self.draft_base = AppConfig::default();
        let state = self.window.global::<AppState<'_>>();
        binding::push_draft_to_ui(&state, &self.draft_base);
        self.set_dirty(true);
        self.notify(false, "草稿已恢复默认；尚未保存或应用。".into());
    }

    fn open_template_dir(&mut self) {
        let manifest = PathBuf::from(
            self.window
                .global::<AppState<'_>>()
                .get_draft_manifest_path()
                .as_str(),
        );
        let dir = manifest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if let Err(err) = samples::open_directory(dir) {
            self.notify(true, format!("无法打开模板目录：{err}"));
        }
    }
}

fn close_ui(window: &AppWindow) {
    if let Err(err) = window.hide() {
        tracing::warn!("隐藏窗口失败：{err}");
    }
    if let Err(err) = slint::quit_event_loop() {
        tracing::warn!("退出事件循环失败：{err}");
    }
}

fn wire_callbacks(window: &AppWindow, console: &Rc<RefCell<Console>>) {
    let state = window.global::<AppState<'_>>();

    {
        let app = Rc::clone(console);
        state.on_page_selected(move |page| {
            let mut guard = app.borrow_mut();
            guard.active_page = page;
            guard.window.global::<AppState<'_>>().set_active_page(page);
            guard.poll_samples();
        });
    }

    {
        let app = Rc::clone(console);
        state.on_toggle_running(move || {
            let mut guard = app.borrow_mut();
            if guard.disconnected || guard.exiting {
                return;
            }
            let cmd = if guard.running {
                Command::Pause
            } else {
                Command::Resume
            };
            let _sent = guard.send(cmd);
        });
    }

    {
        let app = Rc::clone(console);
        let win = window.clone_strong();
        state.on_safe_exit(move || {
            if app.borrow_mut().request_exit() {
                close_ui(&win);
            }
        });
    }

    {
        let app = Rc::clone(console);
        state.on_refresh_window(move || {
            let _sent = app.borrow_mut().send(Command::Refresh);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_capture_frame(move || {
            let _sent = app.borrow_mut().send(Command::Capture);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_open_template_dir(move || {
            app.borrow_mut().open_template_dir();
        });
    }

    {
        let app = Rc::clone(console);
        state.on_reload_templates(move || {
            let _sent = app.borrow_mut().send(Command::ReloadTemplates);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_clear_logs(move || {
            let guard = app.borrow_mut();
            guard.log_model.set_vec(Vec::new());
            guard.window.global::<AppState<'_>>().set_log_count(0);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_dismiss_notice(move || {
            app.borrow()
                .window
                .global::<AppState<'_>>()
                .set_notice_visible(false);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_save_config(move || {
            app.borrow_mut().save_config();
        });
    }

    {
        let app = Rc::clone(console);
        state.on_reload_config(move || {
            app.borrow_mut().reload_config();
        });
    }

    {
        let app = Rc::clone(console);
        state.on_reset_defaults(move || {
            app.borrow_mut().reset_defaults();
        });
    }

    {
        let app = Rc::clone(console);
        state.on_toggle_theme(move || {
            let guard = app.borrow();
            let theme = guard.window.global::<Theme<'_>>();
            theme.set_dark_mode(!theme.get_dark_mode());
        });
    }

    {
        let app = Rc::clone(console);
        state.on_draft_edited(move || {
            app.borrow_mut().set_dirty(true);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_nudge_number(move |field, delta| {
            let mut guard = app.borrow_mut();
            let changed = {
                let state = guard.window.global::<AppState<'_>>();
                binding::apply_nudge(&state, &guard.draft_base, field.as_str(), delta)
            };
            if changed {
                guard.set_dirty(true);
            }
        });
    }

    {
        let app = Rc::clone(console);
        let win = window.clone_strong();
        window.window().on_close_requested(move || {
            if app.borrow_mut().request_exit() {
                close_ui(&win);
                CloseRequestResponse::HideWindow
            } else {
                CloseRequestResponse::KeepWindowShown
            }
        });
    }
}

/// Launch the native Slint UI. The worker always starts paused.
pub fn launch(config: AppConfig, path: PathBuf) -> Result<()> {
    let window = AppWindow::new().map_err(|err| AppError::Ui(err.to_string()))?;
    let console = Rc::new(RefCell::new(Console::new(
        window.clone_strong(),
        config,
        path,
    )?));

    let pump_console = Rc::clone(&console);
    let pump_window = window.clone_strong();
    let _pump_guard = PumpGuard;
    EVENT_PUMP.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(move || {
            if pump_console.borrow_mut().drain() {
                close_ui(&pump_window);
            }
        }));
    });

    wire_callbacks(&window, &console);
    // Drain any initial events emitted before the pump was registered.
    if console.borrow_mut().drain() {
        close_ui(&window);
        return Ok(());
    }

    window.run().map_err(|err| AppError::Ui(err.to_string()))
}
