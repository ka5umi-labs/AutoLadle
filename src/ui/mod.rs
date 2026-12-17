//! Event-driven native Slint console. The UI draft lives on the main thread; only explicit
//! commands cross into the worker. Zero timers, polling threads, or background capture loops.
mod binding;
mod chrome;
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
};

use crate::{
    config::AppConfig,
    engine::worker::{Command, Event, Runtime},
    error::{AppError, Result},
    logging::RunTimer,
};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, SharedString, VecModel, Weak,
};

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
            if let Ok(mut guard) = slot.try_borrow_mut() {
                *guard = None;
            }
        });
    }
}

fn schedule_pump(scheduled: &Arc<AtomicBool>) {
    if !scheduled.swap(true, Ordering::AcqRel) {
        let flag = Arc::clone(scheduled);
        if let Err(err) = slint::invoke_from_event_loop(move || {
            flag.store(false, Ordering::Release);
            let pump = EVENT_PUMP.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|guard| guard.as_ref().map(Rc::clone))
            });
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

fn with_console_mut<R>(
    cell: &RefCell<Console>,
    action: &'static str,
    f: impl FnOnce(&mut Console) -> R,
) -> Option<R> {
    match cell.try_borrow_mut() {
        Ok(mut guard) => Some(f(&mut guard)),
        Err(err) => {
            tracing::warn!("界面回调重入已跳过（{action}）：{err}");
            None
        }
    }
}

struct Console {
    // Weak handle avoids an `AppWindow -> callback -> Rc<RefCell<Console>> -> AppWindow` cycle,
    // ensuring `Console` and `Runtime::drop` execute cleanly when the UI exits.
    window: Weak<AppWindow>,
    draft_base: AppConfig,
    slider_touches: binding::SliderTouches,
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
    timer: RunTimer,
    log_model: Rc<VecModel<LogEntry>>,
    log_revision: i32,
    template_model: Rc<VecModel<TemplateRow>>,
    samples: samples::Samples,
}

impl Console {
    fn new(
        window: &AppWindow,
        config: AppConfig,
        path: PathBuf,
        log_path: Option<PathBuf>,
    ) -> Result<Self> {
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
        theme.set_display_font(SharedString::from(fonts::detect_display_font()));
        theme.set_dark_mode(chrome::detect_system_dark_mode());

        let state = window.global::<AppState<'_>>();
        state.set_logs(ModelRc::from(Rc::clone(&log_model)));
        state.set_templates(ModelRc::from(Rc::clone(&template_model)));
        state.set_config_on_disk(config_on_disk);
        state.set_config_display_path(SharedString::from(display_path.as_str()));
        binding::push_active_summary(&state, &config);
        binding::push_draft_to_ui(&state, &config);

        let mut console = Self {
            window: window.as_weak(),
            draft_base: config.clone(),
            slider_touches: binding::SliderTouches::default(),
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
            timer: RunTimer::default(),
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
        if let Some(path) = log_path {
            console.record(false, format!("运行日志已自动保存至：{}", path.display()));
        }
        let _sent = console.send(Command::Refresh);
        Ok(console)
    }

    fn upgrade_window(&self) -> Option<AppWindow> {
        self.window.upgrade()
    }

    fn record(&mut self, warning: bool, text: String) {
        if self.log_model.row_count() >= LOG_LIMIT {
            let _dropped = self.log_model.remove(0);
        }
        self.log_model.push(LogEntry {
            time: SharedString::from(binding::format_elapsed(self.timer.elapsed().as_secs())),
            warning,
            text: SharedString::from(text),
        });
        self.log_revision = self.log_revision.wrapping_add(1);
        if let Some(win) = self.upgrade_window() {
            let state = win.global::<AppState<'_>>();
            state.set_log_count(i32::try_from(self.log_model.row_count()).unwrap_or(i32::MAX));
            state.set_log_revision(self.log_revision);
        }
    }

    fn clear_logs(&mut self) {
        self.log_model.set_vec(Vec::new());
        self.log_revision = self.log_revision.wrapping_add(1);
        if let Some(win) = self.upgrade_window() {
            let state = win.global::<AppState<'_>>();
            state.set_log_count(0);
            state.set_log_revision(self.log_revision);
        }
    }

    fn notify(&mut self, warning: bool, text: String) {
        if warning {
            tracing::warn!("{text}");
        } else {
            tracing::info!("{text}");
        }
        if let Some(win) = self.upgrade_window() {
            let state = win.global::<AppState<'_>>();
            state.set_notice_warning(warning);
            state.set_notice_text(SharedString::from(text.as_str()));
            state.set_notice_visible(true);
        }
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
            if let Some(win) = self.upgrade_window() {
                win.global::<AppState<'_>>().set_dirty(value);
            }
        }
    }

    fn mark_slider_touched(&mut self, field: &str) {
        match field {
            "long_press_min_ms" => self.slider_touches.long_press_min_ms = true,
            "click_margin_pct" => self.slider_touches.click_margin_pct = true,
            _ => {}
        }
        self.set_dirty(true);
    }

    fn sync_preview(&self) {
        let Some(win) = self.upgrade_window() else {
            return;
        };
        let snap = self.samples.snapshot();
        let state = win.global::<AppState<'_>>();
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
                        if let Some(win) = self.upgrade_window() {
                            win.global::<AppState<'_>>().set_running(flag);
                        }
                    }
                    Ok(Event::Window(info)) => {
                        let (line1, line2, locked) = binding::split_window_info(&info);
                        if let Some(win) = self.upgrade_window() {
                            let state = win.global::<AppState<'_>>();
                            state.set_window_line_1(SharedString::from(line1));
                            state.set_window_line_2(SharedString::from(line2));
                            state.set_window_locked(locked);
                        }
                    }
                    Ok(Event::Stats { scans, actions }) => {
                        if let Some(win) = self.upgrade_window() {
                            let state = win.global::<AppState<'_>>();
                            state.set_scans_text(SharedString::from(scans.to_string()));
                            state.set_actions_text(SharedString::from(actions.to_string()));
                        }
                    }
                    Ok(Event::Log { warning, text }) => {
                        if warning && let Some(win) = self.upgrade_window() {
                            let state = win.global::<AppState<'_>>();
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
                        if let Some(win) = self.upgrade_window() {
                            let state = win.global::<AppState<'_>>();
                            state.set_templates_ready(i32::try_from(ready).unwrap_or(0));
                            state.set_templates_missing(i32::try_from(missing).unwrap_or(0));
                            state.set_templates_total(i32::try_from(total).unwrap_or(0));
                        }
                    }
                    Ok(Event::BlackboxDumped(dir)) => {
                        if let Some(win) = self.upgrade_window() {
                            win.global::<AppState<'_>>()
                                .set_last_diagnostic_path(dir.to_string_lossy().as_ref().into());
                        }
                        self.notify(false, format!("黑匣子已保存到 {}", dir.display()));
                    }
                    Ok(Event::RecordingState {
                        active,
                        frames,
                        elapsed_secs,
                    }) => {
                        if let Some(win) = self.upgrade_window() {
                            let state = win.global::<AppState<'_>>();
                            state.set_recording(active);
                            state.set_recording_frames(i32::try_from(frames).unwrap_or(i32::MAX));
                            state.set_recording_elapsed_text(
                                format!("{:02}:{:02}", elapsed_secs / 60, elapsed_secs % 60).into(),
                            );
                        }
                    }
                    Ok(Event::RecordingFinished {
                        dir,
                        frames,
                        video,
                        warning,
                    }) => {
                        if let Some(win) = self.upgrade_window() {
                            win.global::<AppState<'_>>()
                                .set_last_diagnostic_path(dir.to_string_lossy().as_ref().into());
                        }
                        self.notify(
                            warning.is_some(),
                            format!(
                                "录制已保存（{frames} 帧） {} {}",
                                video.as_ref().unwrap_or(&dir).display(),
                                warning.unwrap_or_default()
                            ),
                        );
                    }
                    Ok(Event::Captured(path)) => {
                        self.notify(false, format!("已保存客户区截图：{}", path.display()));
                        self.samples.captured(path);
                        self.sync_preview();
                    }
                    Ok(Event::Exited) => {
                        self.disconnected = true;
                        self.running = false;
                        if let Some(win) = self.upgrade_window() {
                            let state = win.global::<AppState<'_>>();
                            state.set_disconnected(true);
                            state.set_running(false);
                        }
                        should_quit = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.disconnected = true;
                        self.running = false;
                        if let Some(win) = self.upgrade_window() {
                            let state = win.global::<AppState<'_>>();
                            state.set_disconnected(true);
                            state.set_running(false);
                        }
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
                if let Some(win) = self.upgrade_window() {
                    win.global::<AppState<'_>>().set_exiting(true);
                }
            } else {
                self.disconnected = true;
                if let Some(win) = self.upgrade_window() {
                    win.global::<AppState<'_>>().set_disconnected(true);
                }
                return true;
            }
        }
        false
    }

    fn save_config(&mut self) {
        let Some(win) = self.upgrade_window() else {
            return;
        };
        let draft = {
            let state = win.global::<AppState<'_>>();
            binding::read_draft_from_ui(&state, &self.draft_base, self.slider_touches)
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
        win.global::<AppState<'_>>().set_config_on_disk(true);
        if self.send(Command::Configure(Box::new(cfg.clone()))) {
            self.draft_base = cfg.clone();
            self.slider_touches = binding::SliderTouches::default();
            self.active = cfg;
            let state = win.global::<AppState<'_>>();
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
        let Some(win) = self.upgrade_window() else {
            return;
        };
        match AppConfig::load(&self.path) {
            Ok(cfg) => {
                if self.send(Command::Configure(Box::new(cfg.clone()))) {
                    self.draft_base = cfg.clone();
                    self.slider_touches = binding::SliderTouches::default();
                    self.active = cfg;
                    self.config_on_disk = true;
                    let state = win.global::<AppState<'_>>();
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
        self.slider_touches = binding::SliderTouches::default();
        if let Some(win) = self.upgrade_window() {
            let state = win.global::<AppState<'_>>();
            binding::push_draft_to_ui(&state, &self.draft_base);
        }
        self.set_dirty(true);
        self.notify(false, "草稿已恢复默认；尚未保存或应用。".into());
    }

    fn open_template_dir(&mut self) {
        let Some(win) = self.upgrade_window() else {
            return;
        };
        let manifest = PathBuf::from(
            win.global::<AppState<'_>>()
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

fn close_ui(window: &Weak<AppWindow>) {
    if let Some(win) = window.upgrade()
        && let Err(err) = win.hide()
    {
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
            let _ran = with_console_mut(&app, "page_selected", |guard| {
                guard.active_page = page;
                if let Some(win) = guard.upgrade_window() {
                    win.global::<AppState<'_>>().set_active_page(page);
                }
                guard.poll_samples();
            });
        });
    }

    {
        let app = Rc::clone(console);
        state.on_toggle_running(move || {
            let _ran = with_console_mut(&app, "toggle_running", |guard| {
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
        });
    }

    {
        let app = Rc::clone(console);
        let win = window.as_weak();
        state.on_safe_exit(move || {
            if with_console_mut(&app, "safe_exit", Console::request_exit) == Some(true) {
                close_ui(&win);
            }
        });
    }

    {
        let app = Rc::clone(console);
        state.on_refresh_window(move || {
            let _ran = with_console_mut(&app, "refresh_window", |guard| {
                let _sent = guard.send(Command::Refresh);
            });
        });
    }

    {
        let app = Rc::clone(console);
        state.on_capture_frame(move || {
            let _ran = with_console_mut(&app, "capture_frame", |guard| {
                let _sent = guard.send(Command::Capture);
            });
        });
    }

    {
        let app = Rc::clone(console);
        state.on_dump_blackbox(move || {
            let _ran = with_console_mut(&app, "dump_blackbox", |guard| {
                let _sent = guard.send(Command::DumpBlackbox);
            });
        });
    }
    {
        let app = Rc::clone(console);
        state.on_toggle_recording(move || {
            let _ran = with_console_mut(&app, "toggle_recording", |guard| {
                let _sent = guard.send(Command::ToggleRecording);
            });
        });
    }
    {
        let app = Rc::clone(console);
        state.on_open_diagnostics_dir(move || {
            let _ran = with_console_mut(&app, "open_diagnostics_dir", |guard| {
                let dir = &guard.active.diagnostics.output_dir;
                if let Err(e) =
                    std::fs::create_dir_all(dir).and_then(|()| samples::open_directory(dir))
                {
                    guard.notify(true, format!("无法打开诊断目录：{e}"));
                }
            });
        });
    }
    {
        let app = Rc::clone(console);
        state.on_open_template_dir(move || {
            let _ran = with_console_mut(&app, "open_template_dir", Console::open_template_dir);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_reload_templates(move || {
            let _ran = with_console_mut(&app, "reload_templates", |guard| {
                let _sent = guard.send(Command::ReloadTemplates);
            });
        });
    }

    {
        let app = Rc::clone(console);
        state.on_clear_logs(move || {
            let _ran = with_console_mut(&app, "clear_logs", Console::clear_logs);
        });
    }

    {
        let win = window.as_weak();
        state.on_dismiss_notice(move || {
            if let Some(win) = win.upgrade() {
                win.global::<AppState<'_>>().set_notice_visible(false);
            }
        });
    }

    {
        let app = Rc::clone(console);
        state.on_save_config(move || {
            let _ran = with_console_mut(&app, "save_config", Console::save_config);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_reload_config(move || {
            let _ran = with_console_mut(&app, "reload_config", Console::reload_config);
        });
    }

    {
        let app = Rc::clone(console);
        state.on_reset_defaults(move || {
            let _ran = with_console_mut(&app, "reset_defaults", Console::reset_defaults);
        });
    }

    {
        let win = window.as_weak();
        state.on_toggle_theme(move || {
            if let Some(win) = win.upgrade() {
                let theme = win.global::<Theme<'_>>();
                let next_dark = !theme.get_dark_mode();
                theme.set_dark_mode(next_dark);
                chrome::apply_window_chrome(win.window(), next_dark);
            }
        });
    }

    {
        let app = Rc::clone(console);
        state.on_draft_edited(move || {
            let _ran = with_console_mut(&app, "draft_edited", |guard| {
                guard.set_dirty(true);
            });
        });
    }

    {
        let app = Rc::clone(console);
        state.on_slider_edited(move |field| {
            let _ran = with_console_mut(&app, "slider_edited", |guard| {
                guard.mark_slider_touched(field.as_str());
            });
        });
    }

    {
        let app = Rc::clone(console);
        state.on_nudge_number(move |field, delta| {
            let _ran = with_console_mut(&app, "nudge_number", |guard| {
                let changed = guard.upgrade_window().is_some_and(|win| {
                    let state = win.global::<AppState<'_>>();
                    binding::apply_nudge(&state, &guard.draft_base, field.as_str(), delta)
                });
                if changed {
                    guard.set_dirty(true);
                }
            });
        });
    }

    {
        let app = Rc::clone(console);
        let win = window.as_weak();
        window.window().on_close_requested(move || {
            if with_console_mut(&app, "close_requested", Console::request_exit) == Some(true) {
                close_ui(&win);
                CloseRequestResponse::HideWindow
            } else {
                CloseRequestResponse::KeepWindowShown
            }
        });
    }
}

/// Launch the native Slint UI. The worker always starts paused.
pub fn launch(config: AppConfig, path: PathBuf, log_path: Option<PathBuf>) -> Result<()> {
    let window = AppWindow::new().map_err(|err| AppError::Ui(err.to_string()))?;
    let console = Rc::new(RefCell::new(Console::new(&window, config, path, log_path)?));

    let pump_console = Rc::downgrade(&console);
    let pump_window = window.as_weak();
    let _pump_guard = PumpGuard;
    EVENT_PUMP.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            *guard = Some(Rc::new(move || {
                if let Some(app) = pump_console.upgrade()
                    && with_console_mut(&app, "event_pump", Console::drain) == Some(true)
                {
                    close_ui(&pump_window);
                }
            }));
        }
    });

    wire_callbacks(&window, &console);
    // Drain any initial events emitted before the pump was registered.
    if with_console_mut(&console, "initial_drain", Console::drain) == Some(true) {
        close_ui(&window.as_weak());
        return Ok(());
    }

    window.show().map_err(|err| AppError::Ui(err.to_string()))?;
    let initial_dark = window.global::<Theme<'_>>().get_dark_mode();
    chrome::apply_window_chrome(window.window(), initial_dark);

    let chrome_win = window.as_weak();
    if let Err(err) = slint::invoke_from_event_loop(move || {
        if let Some(win) = chrome_win.upgrade() {
            let dark = win.global::<Theme<'_>>().get_dark_mode();
            chrome::apply_window_chrome(win.window(), dark);
        }
    }) {
        tracing::debug!("未能调度 DWM 标题栏延时同步：{err}");
    }

    let run_res = slint::run_event_loop().map_err(|err| AppError::Ui(err.to_string()));
    if let Err(err) = window.hide() {
        tracing::debug!("隐藏主窗口时返回：{err}");
    }
    run_res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::UpgradeMode;
    use slint::platform::{
        Platform, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    };

    struct TestPlatform;

    impl Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
        }
    }

    // Slint contexts are thread-affine; install the software test platform once and run all
    // AppWindow state, callback, and lifecycle assertions sequentially on one thread.
    #[test]
    fn ui_draft_roundtrip_nudge_bounds_and_drop_lifecycle() -> Result<()> {
        let _installed = slint::platform::set_platform(Box::new(TestPlatform));

        // 1. Full AppConfig round-trip + slider touched vs untouched semantics
        {
            let window = AppWindow::new().map_err(|e| AppError::Ui(e.to_string()))?;
            let state = window.global::<AppState<'_>>();

            let mut custom = AppConfig::default();
            custom.privileges.ad_free_pass = true;
            custom.features.auto_upgrade = false;
            custom.features.auto_recipe_upgrade = true;
            custom.features.auto_collect_dishes = false;
            custom.features.auto_daily_tasks = false;
            custom.features.auto_random_events = true;
            custom.features.auto_popup_recovery = false;
            custom.upgrade.mode = UpgradeMode::Click;
            // Intentionally outside the UI slider range [250, 2000] to verify untouched preservation.
            custom.upgrade.long_press_min_ms = 100;
            custom.upgrade.long_press_max_ms = 900;
            custom.upgrade.cooldown_ms = 2400;
            custom.tasks.daily_treasure_chest = true;
            custom.tasks.daily_free_gems = true;
            custom.tasks.daily_mission = false;
            custom.tasks.achievement = true;
            custom.tasks.mail_or_gift = false;
            custom.tasks.travel_agency = true;
            custom.tasks.travel_max_cats = 7;
            custom.tasks.baby_kitty_home = false;
            custom.tasks.baby_kitty_trips = 6;
            custom.random_events.butterfly = true;
            custom.random_events.event_snail = true;
            custom.random_events.offline_reward = true;
            custom.random_events.recipe_bubble = false;
            custom.random_events.cat_feed = false;
            custom.random_events.cat_gift = false;
            custom.random_events.cat_play = false;
            custom.map_events.santa_hat = false;
            custom.map_events.fairy_bottle = true;
            custom.random_events.hot_air_balloon = false;
            custom.random_events.camera_mission = false;
            custom.random_events.frog_prince = true;
            custom.random_events.jar_fairy = true;
            custom.random_events.double_reward = true;
            custom.anti_detect.scan_interval_min_ms = 950;
            custom.anti_detect.scan_interval_max_ms = 1850;
            // Sub-percent precision preserved when untouched.
            custom.anti_detect.click_inner_margin_ratio = 0.184;
            custom.anti_detect.smooth_move = false;
            custom.anti_detect.smooth_move_steps = 9;
            custom.anti_detect.micro_break_enabled = false;
            custom.anti_detect.micro_break_interval_secs = 420;
            custom.anti_detect.micro_break_min_ms = 1800;
            custom.anti_detect.micro_break_max_ms = 4900;
            custom.window.process_name = "CustomGame".into();
            custom.window.title_keyword = "CatKitchen".into();
            custom.window.require_foreground = false;
            custom.window.auto_resize = true;
            custom.window.target_client_width = 900;
            custom.window.target_client_height = 1600;
            custom.window.class_filter = Some("Chrome_WidgetWin_1".into());
            custom.hotkeys.toggle_pause = "Ctrl+F8".into();
            custom.hotkeys.safe_exit = "Alt+F9".into();
            custom.hotkeys.mark_incident = "Alt+F11".into();
            custom.diagnostics = crate::config::Diagnostics {
                flight_recorder_enabled: false,
                recording_export_mp4: false,
                output_dir: "debug-test".into(),
                ring_buffer_frames: 12,
                stall_scan_threshold: 0,
                auto_dump_cooldown_secs: 7,
                max_disk_mb: 64,
                recording_fps: 8,
                recording_max_secs: 80,
            };
            custom.hotkeys.quick_capture = "Shift+F10".into();
            custom.templates.manifest_path = PathBuf::from("custom/manifest.toml");
            custom.templates.override_dir = PathBuf::from("custom/overrides");
            custom.templates.calibration_enabled = false;

            binding::push_draft_to_ui(&state, &custom);
            let untouched =
                binding::read_draft_from_ui(&state, &custom, binding::SliderTouches::default())?;
            assert_eq!(untouched, custom);
            binding::push_active_summary(&state, &custom);
            assert!(!state.get_active_baby_kitty_enabled());
            assert_eq!(state.get_active_baby_kitty_trips().as_str(), "6");
            assert!(!state.get_active_daily_chest_enabled());
            assert!(!state.get_active_daily_gems_enabled());
            let mut active_daily = custom.clone();
            active_daily.features.auto_daily_tasks = true;
            binding::push_active_summary(&state, &active_daily);
            assert!(state.get_active_daily_chest_enabled());
            assert!(state.get_active_daily_gems_enabled());
            active_daily.privileges.ad_free_pass = false;
            binding::push_active_summary(&state, &active_daily);
            assert!(!state.get_active_daily_chest_enabled());
            assert!(!state.get_active_daily_gems_enabled());
            binding::push_active_summary(&state, &custom);
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "ring_buffer_frames",
                i32::MAX
            ));
            assert_eq!(state.get_draft_ring_buffer_frames().as_str(), "60");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "ring_buffer_frames",
                i32::MIN
            ));
            assert_eq!(state.get_draft_ring_buffer_frames().as_str(), "4");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "stall_scan_threshold",
                i32::MAX
            ));
            assert_eq!(state.get_draft_stall_scan_threshold().as_str(), "600");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "stall_scan_threshold",
                i32::MIN
            ));
            assert_eq!(state.get_draft_stall_scan_threshold().as_str(), "0");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "auto_dump_cooldown_secs",
                i32::MAX
            ));
            assert_eq!(state.get_draft_auto_dump_cooldown_secs().as_str(), "3600");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "auto_dump_cooldown_secs",
                i32::MIN
            ));
            assert_eq!(state.get_draft_auto_dump_cooldown_secs().as_str(), "1");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "max_disk_mb",
                i32::MAX
            ));
            assert_eq!(state.get_draft_max_disk_mb().as_str(), "16384");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "max_disk_mb",
                i32::MIN
            ));
            assert_eq!(state.get_draft_max_disk_mb().as_str(), "32");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "recording_fps",
                i32::MAX
            ));
            assert_eq!(state.get_draft_recording_fps().as_str(), "15");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "recording_fps",
                i32::MIN
            ));
            assert_eq!(state.get_draft_recording_fps().as_str(), "1");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "recording_max_secs",
                i32::MAX
            ));
            assert_eq!(state.get_draft_recording_max_secs().as_str(), "3600");
            assert!(binding::apply_nudge(
                &state,
                &custom,
                "recording_max_secs",
                i32::MIN
            ));
            assert_eq!(state.get_draft_recording_max_secs().as_str(), "10");

            // When user explicitly touches sliders and lands back on the clamped boundary (250ms / 18%),
            // the touched values MUST take effect instead of silently reverting to 100ms / 0.184.
            let touched = binding::read_draft_from_ui(
                &state,
                &custom,
                binding::SliderTouches {
                    long_press_min_ms: true,
                    click_margin_pct: true,
                },
            )?;
            assert_eq!(touched.upgrade.long_press_min_ms, 250);
            assert_eq!(touched.upgrade.long_press_max_ms, 900);
            assert!((touched.anti_detect.click_inner_margin_ratio - 0.18).abs() < 1e-6);
        }

        // 2. Nudge returns false when already clamped at min/max bounds (no spurious dirty state)
        {
            let window = AppWindow::new().map_err(|e| AppError::Ui(e.to_string()))?;
            let state = window.global::<AppState<'_>>();
            let cfg = AppConfig::default();
            binding::push_draft_to_ui(&state, &cfg);

            assert!(binding::apply_nudge(&state, &cfg, "travel_max_cats", 10));
            assert_eq!(state.get_draft_task_travel_max_cats().as_str(), "10");
            assert!(!binding::apply_nudge(&state, &cfg, "travel_max_cats", 1));
            assert!(binding::apply_nudge(&state, &cfg, "baby_kitty_trips", 10));
            assert_eq!(state.get_draft_task_baby_kitty_trips().as_str(), "10");
            assert!(!binding::apply_nudge(&state, &cfg, "baby_kitty_trips", 1));
            assert!(binding::apply_nudge(&state, &cfg, "baby_kitty_trips", -10));
            assert_eq!(state.get_draft_task_baby_kitty_trips().as_str(), "1");
            assert!(!binding::apply_nudge(&state, &cfg, "baby_kitty_trips", -1));
            state.set_draft_smooth_move_steps(SharedString::from("1"));
            assert!(!binding::apply_nudge(&state, &cfg, "smooth_move_steps", -1));
            assert_eq!(state.get_draft_smooth_move_steps().as_str(), "1");

            assert!(binding::apply_nudge(&state, &cfg, "smooth_move_steps", 2));
            assert_eq!(state.get_draft_smooth_move_steps().as_str(), "3");

            state.set_draft_smooth_move_steps(SharedString::from("128"));
            assert!(!binding::apply_nudge(&state, &cfg, "smooth_move_steps", 5));
            assert_eq!(state.get_draft_smooth_move_steps().as_str(), "128");
        }

        // 3. Wired callbacks: save/reload/reset/clear_logs + no reference cycle preventing drop
        {
            let dir = tempfile::tempdir()?;
            let cfg_path = dir.path().join("config.toml");

            let weak_console = {
                let window = AppWindow::new().map_err(|e| AppError::Ui(e.to_string()))?;
                let console = Rc::new(RefCell::new(Console::new(
                    &window,
                    AppConfig::default(),
                    cfg_path.clone(),
                    None,
                )?));
                wire_callbacks(&window, &console);

                let state = window.global::<AppState<'_>>();
                state.set_draft_ad_free_pass(true);
                state.invoke_draft_edited();
                assert!(state.get_dirty());

                state.invoke_save_config();
                assert!(!state.get_dirty());
                assert!(state.get_config_on_disk());
                assert!(state.get_active_ad_free());
                let on_disk = AppConfig::load(&cfg_path)?;
                assert!(on_disk.privileges.ad_free_pass);

                state.invoke_reset_defaults();
                assert!(state.get_dirty());
                assert!(!state.get_draft_ad_free_pass());

                state.invoke_reload_config();
                assert!(!state.get_dirty());
                assert!(state.get_draft_ad_free_pass());

                let rev_before = state.get_log_revision();
                state.invoke_clear_logs();
                assert_eq!(state.get_log_count(), 0);
                assert_ne!(state.get_log_revision(), rev_before);

                let weak = Rc::downgrade(&console);
                drop(console);
                assert!(weak.upgrade().is_some());
                drop(window);
                weak
            };
            // Once `window` drops, every callback drops and `Console` + `Runtime` drop cleanly.
            assert!(weak_console.upgrade().is_none());
        }

        Ok(())
    }
}
