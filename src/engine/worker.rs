//! Single-owner worker: the only shared mutable data are interruption signals.
use super::{
    anti_detect::{ScanSchedule, sample_point},
    state_machine::{
        Action, ActionExecutor, ActionKind, AutomationEngine, Detection, VisionDetector, santa,
    },
};
use crate::{
    config::{AppConfig, Hotkeys},
    diagnostics::{
        ActionTrace, DetectionTrace, DiagnosticsRuntime, DiagnosticsWriter, FramePhase,
        FrameTelemetry, OcrTrace, ReceiptTrace, SANTA_FPS, WriterEvent,
    },
    error::{AppError, Result},
    platform::{
        capture::FrameCapturer,
        hotkey::{HotkeyAction, HotkeyThread},
        input::{ClientTarget, HoldEnd, InputReceipt, RapidEnd, Win32InputController},
        ocr::WindowsOcr,
        window::{WindowInfo, WindowLocator, resize_client_area},
    },
    vision::{
        FrameBuffer,
        cat_play::DragProgress,
        ocr::CachedText,
        santa::Board,
        template::TemplateCache,
        upgrade::{FacilityProgress, RecipeAppearance, facility_card_or_flash, recipe_appearance},
    },
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug)]
pub enum Command {
    Toggle,
    Pause,
    Resume,
    Exit,
    Refresh,
    Capture,
    DumpBlackbox,
    ToggleRecording,
    SetRecording(bool),
    ReloadTemplates,
    Configure(Box<AppConfig>),
}
impl Command {
    fn interrupts(&self) -> bool {
        matches!(
            self,
            Self::Toggle | Self::Pause | Self::Exit | Self::Configure(_) | Self::ReloadTemplates
        )
    }
}
#[derive(Debug)]
pub enum Event {
    Running(bool),
    Window(String),
    Stats {
        scans: u64,
        actions: u64,
    },
    Log {
        warning: bool,
        text: String,
    },
    Templates(Vec<String>),
    Captured(PathBuf),
    BlackboxDumped(PathBuf),
    RecordingState {
        active: bool,
        frames: u64,
        elapsed_secs: u64,
    },
    RecordingFinished {
        dir: PathBuf,
        frames: u64,
        video: Option<PathBuf>,
        warning: Option<String>,
    },
    Exited,
}
#[derive(Debug, Default)]
struct Signals {
    stopped: AtomicBool,
    cancel: AtomicBool,
    pending: AtomicUsize,
}
#[derive(Debug, Clone)]
pub struct Controller {
    tx: Sender<Command>,
    signals: Arc<Signals>,
}
impl Controller {
    pub fn send(&self, cmd: Command) -> Result<()> {
        let interrupts = cmd.interrupts();
        if interrupts {
            self.signals.pending.fetch_add(1, SeqCst);
            self.signals.cancel.store(true, SeqCst);
        }
        self.tx.send(cmd).map_err(|_| {
            if interrupts {
                self.signals.pending.fetch_sub(1, SeqCst);
            }
            tracing::warn!("命令发送失败：工作线程已退出");
            AppError::Disconnected
        })
    }
}
#[derive(Debug)]
pub struct Runtime {
    control: Controller,
    pub events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
}
impl Runtime {
    pub fn start(config: AppConfig, wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        config.validate()?;
        let (tx, rx) = mpsc::channel();
        let (ev, events) = mpsc::channel();
        let control = Controller {
            tx,
            signals: Arc::default(),
        };
        let worker_control = control.clone();
        let wake = Arc::new(wake);
        let notify = Arc::clone(&wake);
        let completed = Output {
            tx: ev.clone(),
            wake: move || notify(),
        };
        let writer = DiagnosticsWriter::new(move |event| match event {
            WriterEvent::Warning(w) => completed.warn(w),
            WriterEvent::Dumped(p) => {
                tracing::info!("黑匣子已导出：{}", p.display());
                completed.emit(Event::BlackboxDumped(p));
            }
            WriterEvent::Finished {
                dir,
                frames,
                video,
                warning,
            } => {
                if let Some(w) = &warning {
                    tracing::warn!("{w}");
                }
                tracing::info!("录制完成：{} ({frames} 帧)", dir.display());
                completed.emit(Event::RecordingFinished {
                    dir,
                    frames,
                    video,
                    warning,
                });
            }
        })?;
        let thread = thread::Builder::new()
            .name("ladle-engine".into())
            .spawn(move || {
                let output = Output {
                    tx: ev,
                    wake: move || wake(),
                };
                let mut worker = Worker::new(config, &output, writer);
                worker.run(&rx, &worker_control, &output);
                worker_control.signals.stopped.store(true, SeqCst);
                drop(worker);
                output.emit(Event::Exited);
            })?;
        Ok(Self {
            control,
            events,
            thread: Some(thread),
        })
    }
    pub fn controller(&self) -> Controller {
        self.control.clone()
    }
    pub fn send(&self, cmd: Command) -> Result<()> {
        self.control.send(cmd)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        if let Some(handle) = self.thread.take() {
            if !self.control.signals.stopped.load(SeqCst)
                && !handle.is_finished()
                && let Err(e) = self.send(Command::Exit)
            {
                tracing::warn!("关闭引擎：{e}");
            }
            if handle.join().is_err() {
                tracing::warn!("工作线程异常退出");
            }
        }
    }
}
struct Output<F> {
    tx: Sender<Event>,
    wake: F,
}
impl<F: Fn()> Output<F> {
    fn emit(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            (self.wake)();
        } else {
            tracing::warn!("界面事件接收端已断开");
        }
    }
    fn record_progress(&self, diag: &DiagnosticsRuntime) {
        let (active, frames, elapsed_secs) = diag.state();
        if active {
            self.emit(Event::RecordingState {
                active,
                frames,
                elapsed_secs,
            });
        }
    }
    fn info(&self, text: String) {
        tracing::info!("{text}");
        self.emit(Event::Log {
            warning: false,
            text,
        });
    }
    fn window(&self, text: String) {
        tracing::info!("{}", text.replace('\n', "  ·  "));
        self.emit(Event::Window(text));
    }
    fn warn(&self, text: String) {
        tracing::warn!("{text}");
        self.emit(Event::Log {
            warning: true,
            text,
        });
    }
}

struct Detector<'a, F> {
    trace: Option<&'a mut FrameTelemetry>,
    ocr: &'a mut CachedText<WindowsOcr>,
    output: &'a Output<F>,
    cache: &'a TemplateCache,
    cancel: &'a AtomicBool,
}
impl<F: Fn()> VisionDetector for Detector<'_, F> {
    fn recognize_text(
        &mut self,
        frame: &FrameBuffer,
        roi: crate::vision::roi::Rect,
    ) -> Result<Option<String>> {
        let result = self.ocr.read(frame, roi);
        if let Some(t) = self.trace.as_deref_mut() {
            t.ocr_reads.push(OcrTrace {
                roi,
                text: result.as_ref().ok().cloned().flatten(),
            });
        }
        result
    }
    fn notice(&mut self, message: &str) {
        if let Some(t) = self.trace.as_deref_mut() {
            t.notices.push(message.into());
        }
        self.output.info(message.to_owned());
    }
    fn count(&mut self, frame: &FrameBuffer, id: &'static str) -> Result<usize> {
        if self.cancel.load(SeqCst) {
            return Err(AppError::Platform("扫描已被控制命令中断".into()));
        }
        let count = self.cache.count(id, frame);
        if let Some(t) = self.trace.as_deref_mut() {
            t.detections.push(DetectionTrace {
                id: id.into(),
                matched: count > 0,
                count: Some(count),
                threshold: self.cache.threshold(id),
                score: None,
                hit_rect: None,
                action_rect: None,
            });
        }
        Ok(count)
    }
    fn detect(&mut self, frame: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
        if self.cancel.load(SeqCst) {
            return Err(AppError::Platform("扫描已被控制命令中断".into()));
        }
        let Some((_, action)) = scored(self.cache, frame, id, self.trace.as_deref_mut()) else {
            return Ok(None);
        };
        let rect = action.ok_or_else(|| AppError::Config(format!("{id}: 点击偏移超出游戏画布")))?;
        Ok(Some(Detection {
            rect,
            requires_ad_free: self.cache.requires_ad_free(id),
        }))
    }
}
/// Check for screens and enabled reward entries that interrupt ongoing HUD input.
fn hud_interrupt(
    cfg: &AppConfig,
    visible: &mut impl FnMut(&'static str) -> Result<bool>,
) -> Result<Option<&'static str>> {
    let entitled = cfg.privileges.ad_free_pass && cfg.features.auto_random_events;
    if entitled && cfg.random_events.offline_reward {
        if visible("offline_reward_marker")? {
            return Ok(Some("离线奖励抢占"));
        }
        if visible("offline_reward_entry")? {
            return Ok(Some("离线金币木牌抢占"));
        }
    }
    if entitled && cfg.random_events.jar_fairy {
        if visible("jar_reward_marker")? {
            return Ok(Some("罐子精灵奖励抢占"));
        }
        if visible("jar_fairy_entry")? {
            return Ok(Some("底部罐子精灵入口抢占"));
        }
    }
    for id in super::state_machine::TRAVEL_PAGES
        .into_iter()
        .chain(super::state_machine::KITTY_PAGES)
        .chain(super::state_machine::daily::PAGES)
        .chain([
            santa::REWARD,
            "fairy_bottle_reward_marker",
            "cat_gift_select_marker",
            "cat_gift_claim_marker",
            "cat_gift_done_marker",
            "invite_popup_marker",
            "wechat_auth_popup_marker",
        ])
    {
        if visible(id)? {
            return Ok(Some(id));
        }
    }
    if visible("cat_play_marker")? || visible("cat_play_drag_marker")? {
        return Ok(Some("进入猫咪玩耍页"));
    }
    if visible("cat_feed_marker")? {
        return Ok(Some("进入猫咪喂食页"));
    }
    if cfg.map_events.santa_hat && visible(santa::ENTRY)? {
        return Ok(Some("圣诞老人入口抢占"));
    }
    if cfg.privileges.ad_free_pass && cfg.map_events.fairy_bottle && visible("fairy_bottle")? {
        return Ok(Some("闪光精灵瓶入口抢占"));
    }
    if cfg.features.auto_random_events && visible("ferret_treasure")? {
        return Ok(Some("底部雪貂宝箱抢占"));
    }
    Ok(None)
}

fn sale_stop_reason(
    cfg: &AppConfig,
    mut visible: impl FnMut(&'static str) -> Result<bool>,
) -> Result<Option<&'static str>> {
    if let Some(reason) = hud_interrupt(cfg, &mut visible)? {
        return Ok(Some(reason));
    }
    // A disabled offline *modal* must still stop tapping so that its own page
    // handler can dismiss it. The optional HUD entry is harmless when disabled.
    let entitled = cfg.privileges.ad_free_pass && cfg.features.auto_random_events;
    if !(entitled && cfg.random_events.offline_reward) && visible("offline_reward_marker")? {
        return Ok(Some("出现离线收益面板"));
    }
    if !(entitled && cfg.random_events.jar_fairy) && visible("jar_reward_marker")? {
        return Ok(Some("出现罐子精灵"));
    }
    Ok((!visible("collect_dishes")?).then_some("底栏不再显示待售料理"))
}

/// Local to one DOWN/UP pair. `depleted` samples the *same frame* as ZNCC,
/// only after scope, priority and template checks. A recipe miss alone is not grey.
struct UpgradeProbe {
    id: &'static str,
    expected_canvas: (u32, u32, u32),
    misses: u8,
}
impl UpgradeProbe {
    fn on_frame(
        &mut self,
        cfg: &AppConfig,
        top: u32,
        frame: &FrameBuffer,
        bounds: crate::vision::roi::Rect,
        visible: impl FnMut(&'static str) -> Result<bool>,
    ) -> Result<Option<&'static str>> {
        if Board::find(frame).is_some() {
            return Ok(Some("进入圣诞帽面板"));
        }
        let recipe = self.id == "recipe_upgrade_btn";
        self.observe(cfg, (frame.width, frame.height, top), visible, || {
            if recipe {
                matches!(recipe_appearance(frame, bounds), RecipeAppearance::Grey)
            } else {
                !facility_card_or_flash(frame)
            }
        })
    }
    fn observe(
        &mut self,
        cfg: &AppConfig,
        canvas: (u32, u32, u32),
        mut visible: impl FnMut(&'static str) -> Result<bool>,
        depleted: impl FnOnce() -> bool,
    ) -> Result<Option<&'static str>> {
        if canvas != self.expected_canvas {
            return Ok(Some("游戏画布尺寸或微信白栏发生变化"));
        }
        let (required, reason) = match self.id {
            "recipe_upgrade_btn" => {
                if !visible("recipe_marker")? {
                    return Ok(Some("研究食谱面板消失"));
                }
                (3, "推荐食谱按钮连续三帧为平坦灰态")
            }
            "upgrade" => {
                if let Some(reason) = hud_interrupt(cfg, &mut visible)? {
                    return Ok(Some(reason));
                }
                (4, "设施卡片及升级闪光连续四帧消失")
            }
            _ => return Err(AppError::Config(format!("{} 不支持持续升级", self.id))),
        };
        if visible(self.id)? || !depleted() {
            self.misses = 0;
        } else {
            self.misses = self.misses.saturating_add(1);
        }
        Ok((self.misses >= required).then_some(reason))
    }
}

fn scored(
    cache: &TemplateCache,
    frame: &FrameBuffer,
    id: &str,
    trace: Option<&mut FrameTelemetry>,
) -> Option<(crate::vision::roi::Rect, Option<crate::vision::roi::Rect>)> {
    let hit = cache.detect_scored(id, frame);
    let action = hit.and_then(|(r, _)| cache.action_rect(id, r));
    if let Some(t) = trace {
        t.detections.push(DetectionTrace {
            id: id.into(),
            matched: hit.is_some(),
            score: hit.map(|(_, s)| s),
            threshold: cache.threshold(id),
            hit_rect: hit.map(|(r, _)| r),
            action_rect: action,
            count: None,
        });
    }
    hit.map(|(r, _)| (r, action))
}
fn checked_match(
    cache: &TemplateCache,
    frame: &FrameBuffer,
    id: &str,
    cancel: &AtomicBool,
    trace: Option<&mut FrameTelemetry>,
) -> Result<bool> {
    if cancel.load(SeqCst) {
        return Err(AppError::Input("视觉复查因控制命令取消".into()));
    }
    if trace.is_none() {
        return Ok(cache.detect(id, frame).is_some());
    }
    Ok(scored(cache, frame, id, trace).is_some())
}

struct Input<'a, F> {
    diag: &'a mut DiagnosticsRuntime,
    limit: bool,
    capturer: &'a mut FrameCapturer,
    cache: &'a mut TemplateCache,
    rescan: bool,
    window: &'a WindowInfo,
    signals: &'a Signals,
    chrome_top_px: u32,
    output: &'a Output<F>,
}

fn receipt_trace(diag: &mut DiagnosticsRuntime, r: InputReceipt, taps: u32, outcome: &str) {
    if let Some(t) = diag.trace() {
        t.receipt = Some(ReceiptTrace {
            client_x: Some(r.client_x),
            client_y: Some(r.client_y),
            hold_ms: Some(r.hold_ms),
            taps: Some(taps),
            outcome: outcome.into(),
            error: None,
        });
    }
}
fn delivered(action: Action, receipt: InputReceipt, tap: u8, total: u8) -> String {
    format!(
        "系统已提交 id={} type={:?} tap={tap}/{total} client=({}, {}) hold_ms={}",
        action.id, action.kind, receipt.client_x, receipt.client_y, receipt.hold_ms
    )
}

impl<F: Fn()> Input<'_, F> {
    fn continuous(
        &mut self,
        action: Action,
        destination: ClientTarget,
        steps: u32,
        cfg: &AppConfig,
    ) -> Result<()> {
        let initial = (
            self.window.client_width,
            self.window.client_height - self.chrome_top_px,
            self.chrome_top_px,
        );
        let mut probe = UpgradeProbe {
            id: action.id,
            expected_canvas: initial,
            misses: 0,
        };
        let mut progress = FacilityProgress::default();
        let mut reason = None;
        let (receipt, end) = Win32InputController::hold_while(
            destination,
            Duration::from_millis(cfg.upgrade.long_press_min_ms),
            steps,
            &self.signals.cancel,
            self.window,
            || {
                let (top, frame) = match self.capturer.capture_game(self.window) {
                    Ok(capture) => capture,
                    Err(AppError::CaptureGeometryChanged) => {
                        reason = Some("窗口几何发生变化");
                        return Ok(false);
                    }
                    Err(e) => return Err(e),
                };
                self.diag
                    .probe(&cfg.diagnostics, FramePhase::HoldProbe, frame, top);
                self.output.record_progress(self.diag);
                reason = probe.on_frame(cfg, top, frame, action.bounds, |id| {
                    checked_match(
                        self.cache,
                        frame,
                        id,
                        &self.signals.cancel,
                        self.diag.trace(),
                    )
                })?;
                if reason.is_none()
                    && action.id == "upgrade"
                    && progress.stalled(frame, Instant::now())
                {
                    reason = Some("设施卡片、价格及等级连续三秒无变化，松开后重新扫描");
                }
                Ok(reason.is_none())
            },
        )?;
        let why = match end {
            HoldEnd::Probe => reason.unwrap_or("画面探测要求松开"),
            HoldEnd::Limit => "达到安全长按上限 45 秒",
        };
        self.output.info(format!(
            "{} release_reason={why}",
            delivered(action, receipt, 1, 1)
        ));
        receipt_trace(self.diag, receipt, 1, why);
        self.limit = end == HoldEnd::Limit;
        self.rescan = end == HoldEnd::Probe;
        Ok(())
    }

    fn sell(&mut self, destination: ClientTarget, steps: u32, cfg: &AppConfig) -> Result<()> {
        let mut reason = "画面要求停止售卖";
        let receipt = Win32InputController::rapid_tap(
            destination,
            steps,
            &self.signals.cancel,
            self.window,
            || {
                // All four taps have already released the button. Never use an old
                // frame/scale to justify a new group, and never move to another slot.
                let (top, frame) = match self.capturer.capture_game(self.window) {
                    Ok(capture) => capture,
                    Err(AppError::CaptureGeometryChanged) => {
                        reason = "窗口几何发生变化";
                        return Ok(false);
                    }
                    Err(e) => return Err(e),
                };
                self.diag
                    .probe(&cfg.diagnostics, FramePhase::SaleProbe, frame, top);
                self.output.record_progress(self.diag);
                if top != self.chrome_top_px
                    || frame.width != self.window.client_width
                    || frame.height.checked_add(top) != Some(self.window.client_height)
                {
                    reason = "游戏画布尺寸或微信白栏发生变化";
                    return Ok(false);
                }
                if Board::find(frame).is_some() {
                    reason = "进入圣诞帽面板";
                    return Ok(false);
                }
                if let Some(stop) = sale_stop_reason(cfg, |id| {
                    checked_match(
                        self.cache,
                        frame,
                        id,
                        &self.signals.cancel,
                        self.diag.trace(),
                    )
                })? {
                    reason = stop;
                    return Ok(false);
                }
                Ok(true)
            },
        )
        .map_err(|e| {
            AppError::Input(format!(
                "id=collect_dishes type=RapidTap target_client=({}, {})；{e}",
                destination.x, destination.y
            ))
        })?;
        let stop = match receipt.end {
            RapidEnd::Limit => "达到本批上限",
            RapidEnd::Probe => reason,
        };
        let last = receipt.last;
        receipt_trace(self.diag, last, receipt.taps, stop);
        self.output.info(format!(
            "系统已提交 id=collect_dishes type=RapidTap taps={} client=({}, {}) last_hold_ms={} stop_reason={stop}",
            receipt.taps, last.client_x, last.client_y, last.hold_ms
        ));
        // After the last group, do a full scan instead of a sale-only probe. The
        // sale cooldown starts at release, leaving the next action to other work.
        self.rescan = true;
        Ok(())
    }
}
impl<F: Fn()> ActionExecutor for Input<'_, F> {
    fn execute(&mut self, action: Action, c: &AppConfig) -> Result<()> {
        let n = match action.kind {
            ActionKind::Burst(n) if (3..=5).contains(&n) => n,
            ActionKind::Burst(n) => {
                return Err(AppError::Input(format!(
                    "id={} type=Burst({n}) 连点次数不合法",
                    action.id
                )));
            }
            _ => 1,
        };
        let mut rng = rand::rng();
        for i in 0..n {
            let tap = i + 1;
            let context = |err: AppError, x: u32, y: u32| {
                AppError::Input(format!(
                    "id={} type={:?} tap={tap}/{n} target_client=({}, {}) 已完整提交={i}/{n}；原因：{err}",
                    action.id,
                    action.kind,
                    x,
                    u64::from(y) + u64::from(self.chrome_top_px)
                ))
            };
            let (x, y) = if i == 0 {
                (action.x, action.y)
            } else {
                let p = sample_point(
                    &mut rng,
                    action.bounds,
                    c.anti_detect.click_inner_margin_ratio,
                )
                .ok_or_else(|| {
                    context(AppError::Config("连点边界为空".into()), action.x, action.y)
                })?;
                let until = Instant::now() + Duration::from_millis(rand::random_range(45..=90));
                while Instant::now() < until {
                    if self.signals.cancel.load(SeqCst) {
                        return Err(context(
                            AppError::Platform("连点间隔内取消".into()),
                            p.0,
                            p.1,
                        ));
                    }
                    thread::sleep(
                        until
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(8)),
                    );
                }
                p
            };
            if i > 0 {
                let (top, frame) = self.capturer.capture_game(self.window)?;
                self.diag
                    .probe(&c.diagnostics, FramePhase::BurstRecheck, frame, top);
                if top != self.chrome_top_px
                    || frame.width != self.window.client_width
                    || frame.height.checked_add(top) != Some(self.window.client_height)
                    || Board::find(frame).is_some()
                    || hud_interrupt(c, &mut |id| {
                        checked_match(
                            self.cache,
                            frame,
                            id,
                            &self.signals.cancel,
                            self.diag.trace(),
                        )
                    })?
                    .is_some()
                    || !scored(self.cache, frame, action.id, self.diag.trace())
                        .and_then(|(_, r)| r)
                        .is_some_and(|r| r.contains(x, y))
                {
                    if let Some(t) = self.diag.trace() {
                        t.notices.push("连点复查未通过，结束本批输入".into());
                    }
                    self.rescan = true;
                    return Ok(());
                }
            }
            if let Some(t) = self.diag.trace() {
                t.action = Some(ActionTrace {
                    id: action.id.into(),
                    kind: format!("{:?}", action.kind),
                    x,
                    y,
                    bounds: action.bounds,
                    hold_ms: action.hold_ms,
                });
            }
            let client_y = client_y(self.chrome_top_px, y, self.window.client_height)
                .map_err(|e| context(e, x, y))?;
            if self.chrome_top_px == 0
                && x >= self.window.client_width * 3 / 5
                && client_y < self.window.client_height * 12 / 100
            {
                return Err(context(
                    AppError::Platform("未确认顶部边界，不点击胶囊保护区".into()),
                    x,
                    y,
                ));
            }
            let bounds = action
                .bounds
                .to_client(
                    self.chrome_top_px,
                    self.window.client_width,
                    self.window.client_height,
                )
                .ok_or_else(|| context(AppError::Platform("点击框超出本帧客户区".into()), x, y))?;
            let destination = ClientTarget {
                x,
                y: client_y,
                bounds,
            };
            let steps = if i == 0 && c.anti_detect.smooth_move {
                c.anti_detect.smooth_move_steps
            } else {
                1
            };
            if let ActionKind::DragOscillate { axis } = action.kind {
                let mut progress = DragProgress::default();
                let mut reason = "拖动页消失或已进入喂食页";
                let (receipt, end) = Win32InputController::drag_while(
                    destination,
                    axis,
                    steps.max(8),
                    &self.signals.cancel,
                    self.window,
                    || {
                        let (top, frame) = self.capturer.capture_game(self.window)?;
                        self.diag
                            .probe(&c.diagnostics, FramePhase::DragProbe, frame, top);
                        self.output.record_progress(self.diag);
                        if top != self.chrome_top_px
                            || frame.width != self.window.client_width
                            || frame.height.checked_add(top) != Some(self.window.client_height)
                        {
                            reason = "游戏画布尺寸或微信白栏发生变化";
                            return Ok(false);
                        }
                        let mut visible = |id| {
                            checked_match(
                                self.cache,
                                frame,
                                id,
                                &self.signals.cancel,
                                self.diag.trace(),
                            )
                        };
                        if visible("cat_feed_marker")? || !visible("cat_play_drag_marker")? {
                            return Ok(false);
                        }
                        if progress.stalled(frame, Instant::now()) {
                            reason = "拖动进度连续两秒未增加，松开后重新抓取玩具";
                            return Ok(false);
                        }
                        Ok(true)
                    },
                )?;
                if end == HoldEnd::Limit {
                    reason = "已达到单次拖动安全上限";
                }
                self.output.info(format!(
                    "{} release_reason={reason}",
                    delivered(action, receipt, 1, 1)
                ));
                receipt_trace(self.diag, receipt, 1, reason);
                self.rescan = true;
                return Ok(());
            }
            if action.kind == ActionKind::RapidTap {
                return self.sell(destination, steps, c);
            }
            if action.kind == ActionKind::HoldUntilGone {
                return self
                    .continuous(action, destination, steps, c)
                    .map_err(|err| {
                        AppError::Input(format!(
                            "id={} type=HoldUntilGone target_client=({x}, {client_y}) release_reason={err}",
                            action.id
                        ))
                    });
            }
            let receipt = Win32InputController::act_bounded(
                destination,
                Duration::from_millis(action.hold_ms.unwrap_or(0)),
                steps,
                &self.signals.cancel,
                self.window,
                c.window.require_foreground,
                || {
                    if action.kind == ActionKind::Click
                        && super::state_machine::daily::CLICKS.contains(&action.id)
                    {
                        let (top, frame) = self.capturer.capture_game(self.window)?;
                        if top != self.chrome_top_px
                            || frame.width != self.window.client_width
                            || frame.height.checked_add(top) != Some(self.window.client_height)
                            || !super::state_machine::daily::current(frame, self.cache, c, action)?
                        {
                            return Err(AppError::Input("每日免广目标已变化，取消本次点击".into()));
                        }
                    }
                    if action.id.starts_with("santa_") {
                        let (top, frame) = self.capturer.capture_game(self.window)?;
                        if top != self.chrome_top_px
                            || frame.width != self.window.client_width
                            || frame.height.checked_add(top) != Some(self.window.client_height)
                            || !santa::target_current(frame, self.cache, c, action)
                        {
                            return Err(AppError::Input("圣诞活动目标已变化，取消本次点击".into()));
                        }
                    }
                    if action.id.starts_with("baby_kitty_") {
                        let (top, frame) = self.capturer.capture_game(self.window)?;
                        if top != self.chrome_top_px
                            || frame.width != self.window.client_width
                            || frame.height.checked_add(top) != Some(self.window.client_height)
                            || !super::state_machine::kitty_target_current(
                                frame, self.cache, action,
                            )
                        {
                            return Err(AppError::Input(
                                "小奶猫的家画面已变化，取消本次点击".into(),
                            ));
                        }
                    }
                    Ok(())
                },
            )
            .map_err(|e| context(e, x, y))?;
            // Emit once per delivered down/up pair. Earlier taps in an interrupted burst
            // remain visible; no success event is manufactured for the failed tap.
            receipt_trace(self.diag, receipt, 1, "submitted");
            self.output.info(delivered(action, receipt, tap, n));
        }
        Ok(())
    }
}
fn client_y(top: u32, game_y: u32, height: u32) -> Result<u32> {
    top.checked_add(game_y)
        .filter(|&y| y < height)
        .ok_or_else(|| AppError::Platform("坐标超出客户区".into()))
}
pub fn default_capture_path() -> Result<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| AppError::Platform(e.to_string()))?
        .as_nanos();
    Ok(Path::new("captures").join(format!("client-{stamp}.png")))
}
pub fn save_capture(frame: &FrameBuffer, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    image::save_buffer_with_format(
        path,
        &frame.rgba,
        frame.width,
        frame.height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )?;
    Ok(())
}

struct Worker {
    diag: DiagnosticsRuntime,
    ocr: CachedText<WindowsOcr>,
    config: AppConfig,
    cache: Option<TemplateCache>,
    engine: AutomationEngine,
    capturer: FrameCapturer,
    schedule: ScanSchedule,
    scans: u64,
    actions: u64,
    last_window: Option<(isize, u32, u32, u32, u32, bool, bool)>,
    running: bool,
    last_chrome: Option<u32>,
    last_recording_state: (bool, u64, u64),
}
fn hotkeys(keys: &Hotkeys, control: &Controller) -> Result<HotkeyThread> {
    let sender = control.clone();
    HotkeyThread::start(keys, move |key| {
        let cmd = match key {
            HotkeyAction::Toggle => Command::Toggle,
            HotkeyAction::Capture => Command::Capture,
            HotkeyAction::MarkIncident => Command::DumpBlackbox,
            HotkeyAction::Exit => Command::Exit,
        };
        if let Err(e) = sender.send(cmd) {
            tracing::warn!("热键发送失败：{e}");
        }
    })
}
impl Worker {
    fn new(mut config: AppConfig, out: &Output<impl Fn()>, writer: DiagnosticsWriter) -> Self {
        config.enforce_privileges();
        let mut worker = Self {
            diag: DiagnosticsRuntime::new(writer),
            ocr: CachedText::new(WindowsOcr::try_chinese),
            config,
            cache: None,
            engine: AutomationEngine::default(),
            capturer: FrameCapturer::default(),
            schedule: ScanSchedule::new(Instant::now()),
            scans: 0,
            actions: 0,
            last_window: None,
            running: false,
            last_chrome: None,
            last_recording_state: (false, 0, 0),
        };
        worker.reload(out);
        worker
    }
    fn reset_context(&mut self, out: &Output<impl Fn()>) {
        self.engine.reset_context();
        self.diag.flight.reset_idle();
        self.diag.reset_santa();
        self.record_state(out);
    }
    fn reload(&mut self, out: &Output<impl Fn()>) {
        self.cache = None;
        // Invalidate permissions/visits, not daily counts or cooldowns.
        self.reset_context(out);
        match TemplateCache::load(&self.config.templates) {
            Ok(cache) => {
                out.emit(Event::Templates(cache.statuses()));
                self.cache = Some(cache);
            }
            Err(e) => {
                out.warn(format!("无法加载模板：{e}"));
                out.emit(Event::Templates(Vec::new()));
            }
        }
    }
    fn set_running(&mut self, value: bool, out: &Output<impl Fn()>) {
        self.running = value;
        self.reset_context(out);
        self.schedule.reset(Instant::now());
        out.emit(Event::Running(value));
        let state = if value {
            "引擎已启动"
        } else {
            "引擎已暂停"
        };
        out.info(format!(
            "{state} scans={} actions={}",
            self.scans, self.actions
        ));
    }
    fn window(&mut self, out: &Output<impl Fn()>, force: bool) -> Result<WindowInfo> {
        let found = WindowLocator::locate(&self.config.window);
        let w = match found {
            Ok(w) => w,
            Err(e) => {
                self.reset_context(out);
                self.last_chrome = None;
                if self.last_window.take().is_some() || force {
                    out.window(format!("未锁定窗口：{e}"));
                }
                return Err(e);
            }
        };
        let key = (
            w.hwnd,
            w.pid,
            w.client_width,
            w.client_height,
            w.dpi,
            w.foreground,
            w.minimized,
        );
        if self.last_window.is_some_and(|prev| prev != key) {
            self.reset_context(out);
            self.last_chrome = None;
        }
        if force || self.last_window != Some(key) {
            out.window(format!(
                "{}  ·  {}  ·  PID {}\n客户区 {} × {} px  ·  DPI {} ({:.0}%)  ·  {}",
                w.title,
                w.process_name,
                w.pid,
                w.client_width,
                w.client_height,
                w.dpi,
                f64::from(w.dpi) * 100. / 96.,
                if w.minimized {
                    "已最小化"
                } else if w.foreground {
                    "前景"
                } else {
                    "后台"
                }
            ));
            self.diag.window = format!("{} · {} · PID {}", w.title, w.process_name, w.pid);
            self.last_window = Some(key);
        }
        Ok(w)
    }
    fn scan(&mut self, signals: &Signals, out: &Output<impl Fn()>) -> Result<bool> {
        let w = self.window(out, false)?;
        let cfg = &self.config;
        if w.minimized || (cfg.window.require_foreground && !w.foreground) {
            return Err(AppError::Platform("等待目标窗口处于前景且非最小化".into()));
        }
        let cache = self
            .cache
            .as_mut()
            .ok_or_else(|| AppError::Config("尚未加载模板清单".into()))?;
        if cfg.window.auto_resize
            && (w.client_width, w.client_height)
                != (
                    cfg.window.target_client_width,
                    cfg.window.target_client_height,
                )
        {
            resize_client_area(
                &w,
                cfg.window.target_client_width,
                cfg.window.target_client_height,
            )?;
            return Ok(false);
        }
        let (chrome_top_px, frame) = self.capturer.capture_game(&w)?;
        if self.last_chrome != Some(chrome_top_px) {
            self.engine.reset_context();
            self.diag.flight.reset_idle();
            self.diag.reset_santa();
            self.last_chrome = Some(chrome_top_px);
            out.info(format!(
                "游戏画布 {} × {}；chrome_top_px = {chrome_top_px}",
                frame.width, frame.height
            ));
        }
        self.diag.pending = self.diag.begin(
            &cfg.diagnostics,
            FramePhase::Scan,
            self.scans + 1,
            frame,
            chrome_top_px,
            || self.engine.debug_summary(),
        );
        cache.prepare(frame.width, frame.height)?;
        // No negative inference from a missing mandatory reward detector.
        for id in [
            "claim_reward",
            santa::REWARD,
            santa::DOUBLE,
            "frog_reward_marker",
            "fairy_bottle_reward_marker",
            "snail_reward_marker",
            "butterfly_reward_marker",
            "offline_reward_marker",
            "offline_reward_entry",
            "jar_fairy_entry",
            "ferret_treasure",
            "jar_reward_marker",
            "cat_feed_marker",
            "cat_play_marker",
            "cat_play_drag_marker",
            "cat_gift_select_marker",
            "cat_gift_claim_marker",
            "cat_gift_done_marker",
            "invite_popup_marker",
            "wechat_auth_popup_marker",
            "coin_box_marker",
            "coin_box_title",
        ]
        .into_iter()
        .chain(super::state_machine::TRAVEL_PAGES)
        .chain(super::state_machine::KITTY_PAGES)
        .chain(super::state_machine::daily::PAGES)
        {
            if !cache.is_ready(id) {
                return Err(AppError::Config(format!("{id} 不可用，不执行自动输入")));
            }
        }
        self.scans += 1;
        // Planning borrows the capture buffer only through this call. Input can now
        // refill that same worker-owned DIB and frame while the mouse is held.
        let planned = self.engine.plan(
            cfg,
            frame,
            &mut Detector {
                trace: self.diag.trace(),
                ocr: &mut self.ocr,
                output: out,
                cache,
                cancel: &signals.cancel,
            },
            Instant::now(),
            chrome_top_px > 0,
        );
        self.ocr.finish_frame();
        let planned = planned?;
        let tracking = self.engine.santa_delay().is_some();
        match self
            .diag
            .observe_santa(&cfg.diagnostics, tracking, Instant::now())
        {
            Ok(true) => out.info(format!("开始自动录制圣诞帽，目标 {SANTA_FPS} FPS")),
            Ok(false) => {}
            Err(e) => out.warn(format!("圣诞帽自动录制失败：{e}")),
        }
        if let Some(t) = self.diag.trace()
            && let Some(state) = self.engine.santa_trace()
        {
            t.engine_state = state;
        }
        let stall = !tracking
            && planned.is_none()
            && self
                .diag
                .flight
                .idle_scan(cfg.diagnostics.stall_scan_threshold);
        if stall && let Some(t) = self.diag.trace() {
            t.notices.push(format!(
                "连续 {} 次扫描无动作",
                cfg.diagnostics.stall_scan_threshold
            ));
        }
        let mut limit = false;
        let mut finish_result = Ok(());
        let mut rescan = false;
        if let Some(plan) = planned {
            let mut input = Input {
                diag: &mut self.diag,
                limit: false,
                window: &w,
                signals,
                chrome_top_px,
                output: out,
                capturer: &mut self.capturer,
                cache,
                rescan: false,
            };
            let result = input.execute(plan.action(), cfg);
            limit = input.limit;
            rescan = input.rescan;
            let finished = self.engine.finish(plan, result);
            if finished.is_ok() {
                self.actions += 1;
                self.diag.flight.reset_idle();
            }
            finish_result = finished.map(|_| ());
        }
        let mut notices = self.engine.take_diagnostic_notices();
        if let Some(t) = self.diag.trace() {
            notices.extend(
                t.notices
                    .iter()
                    .filter(|n| n.contains("未命中领取按钮") || n.contains("归属"))
                    .cloned(),
            );
            for n in &notices {
                if !t.notices.contains(n) {
                    t.notices.push(n.clone());
                }
            }
        }
        if finish_result.is_ok() {
            self.diag.flush(&cfg.diagnostics);
        }
        for n in notices {
            let category = if n.contains("45 秒") {
                "sidebar-backoff"
            } else if n.contains("重试上限") {
                "close-limit"
            } else if n.contains("暗色遮罩") {
                "backdrop"
            } else if n.contains("上下文") {
                "reward-conflict"
            } else if n.contains("归属") {
                "reward-context"
            } else {
                "state-warning"
            };
            self.diag.dump(&cfg.diagnostics, category, &n);
        }
        if limit {
            self.diag
                .dump(&cfg.diagnostics, "hold-limit", "长按达到 45 秒安全上限");
        }
        finish_result?;
        if stall {
            self.diag.dump(&cfg.diagnostics, "stall", "连续扫描无动作");
        }
        out.emit(Event::Stats {
            scans: self.scans,
            actions: self.actions,
        });
        Ok(rescan)
    }
    fn record_state(&mut self, out: &Output<impl Fn()>) {
        let summary = self.diag.state();
        if self.last_recording_state == summary {
            return;
        }
        self.last_recording_state = summary;
        let (active, frames, elapsed_secs) = summary;
        out.emit(Event::RecordingState {
            active,
            frames,
            elapsed_secs,
        });
    }
    fn record(&mut self, on: bool, out: &Output<impl Fn()>) {
        if let Err(e) = self.diag.set_recording(on, &self.config.diagnostics) {
            out.warn(e.to_string());
        }
        self.record_state(out);
    }
    fn capture(&mut self, out: &Output<impl Fn()>) -> Result<()> {
        let w = self.window(out, false)?;
        let frame = self.capturer.capture(&w)?;
        let path = default_capture_path()?;
        save_capture(frame, &path)?;
        out.emit(Event::Captured(path));
        Ok(())
    }
    fn run(&mut self, rx: &Receiver<Command>, control: &Controller, out: &Output<impl Fn()>) {
        let bind = |keys: &Hotkeys| match hotkeys(keys, control) {
            Ok(h) => Some(h),
            Err(e) => {
                out.warn(format!("全局热键未生效：{e}"));
                None
            }
        };
        let mut binding = bind(&self.config.hotkeys);
        let mut due = Instant::now();
        let mut heartbeat = Instant::now();
        let mut failures = 0u32;
        loop {
            if self.running && heartbeat.elapsed() >= Duration::from_secs(30) {
                tracing::info!(scans = self.scans, actions = self.actions, "引擎心跳");
                heartbeat = Instant::now();
            }
            let wake = self
                .diag
                .wake_at()
                .into_iter()
                .chain(self.running.then_some(due))
                .min();
            let message = if let Some(wake) = wake {
                rx.recv_timeout(wake.saturating_duration_since(Instant::now()))
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match message {
                Err(RecvTimeoutError::Disconnected) => {
                    out.warn("命令通道断开，引擎退出".into());
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.diag.expired() {
                        self.record(false, out);
                    }
                    if !self.running || Instant::now() < due {
                        if self.diag.active() {
                            self.diag.advance_tick();
                            if let Ok(w) = self.window(out, false)
                                && self.diag.active()
                                && !w.minimized
                                && let Ok((top, frame)) = self.capturer.capture_game(&w)
                            {
                                let cfg = &self.config.diagnostics;
                                self.diag.pending = self.diag.begin(
                                    cfg,
                                    FramePhase::RecorderTick,
                                    self.scans,
                                    frame,
                                    top,
                                    || self.engine.debug_summary(),
                                );
                                self.diag.flush(cfg);
                            }
                            self.record_state(out);
                        }
                        continue;
                    }
                    // Arm first, then inspect pending interrupts. A concurrent producer must
                    // either be counted here or set cancel after this store (no lost stop).
                    control.signals.cancel.store(false, SeqCst);
                    if control.signals.pending.load(SeqCst) == 0 {
                        let now = Instant::now();
                        let scan = self.scan(&control.signals, out);
                        if let Err(e) = &scan {
                            let cfg = &self.config.diagnostics;
                            if let Some(t) = self.diag.trace() {
                                t.notices.push(e.to_string());
                                if matches!(e, AppError::Input(_)) {
                                    t.receipt = Some(ReceiptTrace {
                                        outcome: "error".into(),
                                        error: Some(e.to_string()),
                                        ..Default::default()
                                    });
                                }
                            }
                            self.diag.flush(cfg);
                            let category = match e {
                                AppError::Input(_) => Some("input"),
                                AppError::Platform(_) => Some("platform"),
                                AppError::Config(_) => Some("config"),
                                _ => None,
                            };
                            if let Some(category) = category {
                                self.diag.dump(cfg, category, &e.to_string());
                            }
                        }
                        self.record_state(out);
                        let delay = match scan {
                            Ok(true) => {
                                failures = 0;
                                Duration::ZERO
                            }
                            Ok(false) if let Some(delay) = self.engine.santa_delay() => {
                                failures = 0;
                                // Use a real scan for the next video frame. A separate
                                // capture here would compete with tracking for the DIB.
                                if self.diag.active() {
                                    delay.min(
                                        (Duration::from_secs(1) / SANTA_FPS)
                                            .saturating_sub(now.elapsed()),
                                    )
                                } else {
                                    delay
                                }
                            }
                            Ok(false) => {
                                failures = 0;
                                let base_delay =
                                    self.schedule.next_delay(&self.config.anti_detect, now);
                                self.schedule.align_wake(
                                    base_delay,
                                    self.engine.next_wake_at(),
                                    Instant::now(),
                                )
                            }
                            Err(AppError::Input(detail)) => {
                                failures = 0;
                                out.warn(format!(
                                    "输入被拦截或中断：{detail}；下次扫描重新确认画面"
                                ));
                                self.schedule.next_delay(&self.config.anti_detect, now)
                            }
                            Err(e) => {
                                failures = failures.saturating_add(1);
                                let secs = 1u64 << failures.min(4);
                                out.warn(format!(
                                    "{e}；{secs} 秒后重试 scans={} actions={}",
                                    self.scans, self.actions
                                ));
                                Duration::from_secs(secs)
                            }
                        };
                        due = Instant::now() + delay;
                    }
                }
                Ok(cmd) => {
                    if cmd.interrupts() {
                        control.signals.pending.fetch_sub(1, SeqCst);
                    }
                    if !self.running {
                        heartbeat = Instant::now();
                    }
                    match cmd {
                        Command::Exit => break,
                        Command::SetRecording(on) => {
                            self.record(on, out);
                            continue;
                        }
                        Command::ToggleRecording => {
                            self.record(!self.diag.active(), out);
                            continue;
                        }
                        Command::DumpBlackbox => {
                            if !self
                                .diag
                                .dump(&self.config.diagnostics, "manual", "手动标记")
                            {
                                out.warn("无法导出黑匣子，请检查开关、缓冲帧或写入队列".into());
                            }
                            continue;
                        }
                        Command::Toggle => self.set_running(!self.running, out),
                        Command::Pause => self.set_running(false, out),
                        Command::Resume => self.set_running(true, out),
                        Command::Refresh => {
                            if let Err(e) = self.window(out, true) {
                                out.warn(e.to_string());
                            }
                        }
                        Command::Capture => {
                            if let Err(e) = self.capture(out) {
                                out.warn(format!("截图失败：{e}"));
                            }
                        }
                        Command::ReloadTemplates => self.reload(out),
                        Command::Configure(mut c) => {
                            if let Err(e) = c.validate() {
                                self.diag
                                    .dump(&self.config.diagnostics, "config", &e.to_string());
                                self.set_running(false, out);
                                out.warn(format!("拒绝配置并暂停：{e}"));
                            } else {
                                c.enforce_privileges();
                                if self.config.hotkeys != c.hotkeys || binding.is_none() {
                                    drop(binding.take());
                                    binding = bind(&c.hotkeys);
                                }
                                self.diag.flight = Default::default();
                                self.config = *c;
                                self.reload(out);
                                self.last_window = None;
                                self.schedule.reset(Instant::now());
                                out.info("已应用配置快照".into());
                            }
                        }
                    }
                    due = Instant::now();
                    failures = 0;
                }
            }
        }
        self.record(false, out);
        tracing::info!(scans = self.scans, actions = self.actions, "引擎已退出");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const CANVAS: (u32, u32, u32) = (535, 953, 55);
    #[test]
    fn upgrade_probe_needs_pixel_evidence_and_ignores_animation_dropouts() -> Result<()> {
        let cfg = AppConfig::default();
        for (id, required) in [("upgrade", 4), ("recipe_upgrade_btn", 3)] {
            let mut p = UpgradeProbe {
                id,
                expected_canvas: CANVAS,
                misses: 0,
            };
            for (matches, empty) in [
                (false, true),
                (false, true),
                (false, false),
                (false, true),
                (true, true),
            ] {
                assert_eq!(
                    p.observe(
                        &cfg,
                        CANVAS,
                        |k| Ok(k == "recipe_marker" || (k == id && matches)),
                        || empty
                    )?,
                    None
                );
            }
            assert_eq!(p.misses, 0);
            for n in 1..=required {
                assert_eq!(
                    p.observe(&cfg, CANVAS, |k| Ok(k == "recipe_marker"), || true)?
                        .is_some(),
                    n == required
                );
            }
        }
        Ok(())
    }
    fn reference_frame(path: &Path) -> Result<FrameBuffer> {
        let im = image::open(path)?.into_rgba8();
        let mut f = FrameBuffer {
            width: im.width(),
            height: im.height(),
            rgba: im.into_raw(),
            gray: Vec::new(),
        };
        assert!(f.refresh_gray());
        assert_eq!(f.strip_wechat_chrome(), 55);
        Ok(f)
    }
    #[test]
    fn five_real_jar_flashes_preserve_hold_until_summoning_is_authorized() -> Result<()> {
        use crate::vision::roi::Rect;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = root.join("captures");
        let names = [
            "client-1796038278880409400.png",
            "client-1796038278960451500.png",
            "client-1796038279013980400.png",
            "client-1796038279086759100.png",
            "client-1796038279135463000.png",
        ];
        let empty = tempfile::tempdir()?;
        let mut c = AppConfig::default();
        c.templates.override_dir = empty.path().into();
        c.templates.manifest_path = root.join(c.templates.manifest_path);
        let mut cache = TemplateCache::load(&c.templates)?;
        cache.prepare(540, 955)?;
        let flag = AtomicBool::new(false);
        let mut p = UpgradeProbe {
            id: "upgrade",
            expected_canvas: (540, 955, 55),
            misses: 0,
        };
        // The arrow is covered in these frames; this is the pre-flash held action box.
        // Card colour is independently sampled at its bottom-left anchor.
        let hold = Rect {
            x: 60,
            y: 780,
            width: 21,
            height: 20,
        };
        for name in names {
            let path = dir.join(name);
            if !path.try_exists()? {
                continue;
            }
            let f = reference_frame(&path)?;
            assert_eq!((f.width, f.height), (540, 955));
            assert!(
                cache.detect("jar_fairy_entry", &f).is_some(),
                "{name}: jar entrance"
            );
            assert!(facility_card_or_flash(&f), "{name}: card / flash evidence");
            assert!(
                cache.detect("upgrade", &f).is_none(),
                "{name}: the sequence must exercise pixel evidence without the arrow template"
            );
            // Alternate permissions on the same real frame. Never send actual input.
            for (pass, master, jar) in [
                (false, true, true),
                (true, false, true),
                (true, true, false),
                (true, true, true),
            ] {
                c.privileges.ad_free_pass = pass;
                c.features.auto_random_events = master;
                c.random_events.jar_fairy = jar;
                let lookup = |id| checked_match(&cache, &f, id, &flag, None);
                let expected = (pass && master && jar).then_some("底部罐子精灵入口抢占");
                assert_eq!(
                    p.on_frame(&c, 55, &f, hold, lookup)?,
                    expected,
                    "{name}: hold"
                );
                assert_eq!(sale_stop_reason(&c, lookup)?, expected, "{name}: sell");
                assert_eq!(p.misses, 0, "{name}: white flash must not age out the hold");
            }
        }
        Ok(())
    }
    #[test]
    fn replay_held_recipe_through_sustained_flash_then_actual_grey() -> Result<()> {
        use crate::vision::roi::Rect;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("captures");
        if !dir.try_exists()? {
            return Ok(());
        }
        let mut cfg = AppConfig::default();
        let empty = tempfile::tempdir()?;
        cfg.templates.override_dir = empty.path().into();
        cfg.templates.manifest_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(&cfg.templates.manifest_path);
        let mut active = reference_frame(&dir.join("client18.png"))?;
        let grey = reference_frame(&dir.join("client19.png"))?;
        let mut cache = TemplateCache::load(&cfg.templates)?;
        cache.prepare(active.width, active.height)?;
        let id = "recipe_upgrade_btn";
        let hit = cache
            .detect(id, &active)
            .ok_or_else(|| AppError::Config("missing reference upgrade".into()))?;
        let held = cache
            .action_rect(id, hit)
            .ok_or_else(|| AppError::Config("missing action box".into()))?;
        let mut probe = UpgradeProbe {
            id,
            misses: 0,
            expected_canvas: (active.width, active.height, 55),
        };
        let cancel = AtomicBool::new(false);
        let mut tick = |f: &FrameBuffer| {
            probe.on_frame(&cfg, 55, f, held, |key| {
                checked_match(&cache, f, key, &cancel, None)
            })
        };
        assert!(tick(&active)?.is_none());
        assert!(tick(&grey)?.is_none());
        assert!(tick(&grey)?.is_none());
        // Cover the entire recommended button, including its lightning icon, but keep
        // the real title and panel. A template-only hold would end on this sequence.
        let button = Rect {
            x: 315,
            y: 737,
            width: 140,
            height: 52,
        };
        for colour in [[255, 255, 255, 255], [252, 218, 134, 255]] {
            for y in button.y..button.y + button.height {
                let at = ((y * active.width + button.x) * 4) as usize;
                for px in active.rgba[at..at + button.width as usize * 4]
                    .as_chunks_mut::<4>()
                    .0
                {
                    *px = colour;
                }
            }
            assert!(active.refresh_gray());
            assert!(cache.detect(id, &active).is_none());
            for _ in 0..5 {
                assert!(tick(&active)?.is_none());
            }
        }
        assert!(tick(&grey)?.is_none());
        assert!(tick(&grey)?.is_none());
        assert!(tick(&grey)?.is_some());
        Ok(())
    }
    #[test]
    fn changed_geometry_and_missing_recipe_panel_require_no_depletion_evidence() -> Result<()> {
        let c = AppConfig::default();
        let mut p = UpgradeProbe {
            id: "recipe_upgrade_btn",
            expected_canvas: CANVAS,
            misses: 0,
        };
        for shape in [(535, 953, 0), (535, 931, 55), (523, 953, 55)] {
            assert!(
                p.observe(
                    &c,
                    shape,
                    |_| Err(AppError::Config("stale frame reached detector".into())),
                    || false
                )?
                .is_some()
            );
        }
        assert_eq!(
            p.observe(
                &c,
                CANVAS,
                |id| {
                    assert_eq!(id, "recipe_marker");
                    Ok(false)
                },
                || false
            )?,
            Some("研究食谱面板消失")
        );
        assert!(
            p.observe(
                &c,
                CANVAS,
                |_| Err(AppError::Input("cancelled".into())),
                || false
            )
            .is_err()
        );
        assert_eq!(p.misses, 0);
        Ok(())
    }
    #[test]
    fn ferret_interrupt_uses_only_the_random_events_switch() -> Result<()> {
        let mut cfg = AppConfig::default();
        cfg.privileges.ad_free_pass = false;
        for (enabled, expected) in [(true, Some("底部雪貂宝箱抢占")), (false, None)] {
            cfg.features.auto_random_events = enabled;
            assert_eq!(
                hud_interrupt(&cfg, &mut |id| Ok(id == "ferret_treasure"))?,
                expected
            );
        }
        Ok(())
    }

    #[test]
    fn facility_and_sales_yield_to_authorized_high_priority_entries() -> Result<()> {
        let mut c = AppConfig::default();
        let mut p = UpgradeProbe {
            id: "upgrade",
            expected_canvas: CANVAS,
            misses: 0,
        };
        for marker in [
            "offline_reward_marker",
            "offline_reward_entry",
            "jar_fairy_entry",
            "jar_reward_marker",
        ] {
            for pass in [false, true] {
                for master in [false, true] {
                    for event in [false, true] {
                        c.privileges.ad_free_pass = pass;
                        c.features.auto_random_events = master;
                        c.random_events.offline_reward = event && marker.starts_with("offline_");
                        c.random_events.jar_fairy = event && marker.starts_with("jar_");
                        let entitled = pass && master && event;
                        assert_eq!(
                            p.observe(
                                &c,
                                CANVAS,
                                |id| Ok(id == marker || id == "upgrade"),
                                || false
                            )?
                            .is_some(),
                            entitled
                        );
                        assert_eq!(
                            sale_stop_reason(&c, |id| Ok(id == marker || id == "collect_dishes"))?
                                .is_some(),
                            entitled || marker.ends_with("_marker")
                        );
                    }
                }
            }
        }
        for marker in [
            "cat_play_marker",
            "cat_feed_marker",
            "cat_play_drag_marker",
            "invite_popup_marker",
            "wechat_auth_popup_marker",
            "cat_gift_select_marker",
            "cat_gift_claim_marker",
            "cat_gift_done_marker",
        ]
        .into_iter()
        .chain(super::super::state_machine::TRAVEL_PAGES)
        .chain(super::super::state_machine::KITTY_PAGES)
        {
            assert!(
                p.observe(
                    &c,
                    CANVAS,
                    |id| Ok(id == marker || id == "upgrade"),
                    || false
                )?
                .is_some()
            );
            assert!(
                sale_stop_reason(&c, |id| Ok(id == marker || id == "collect_dishes"))?.is_some()
            );
        }
        assert!(sale_stop_reason(&c, |_| Ok(false))?.is_some());
        assert!(sale_stop_reason(&c, |id| Ok(id == "collect_dishes"))?.is_none());
        Ok(())
    }
    #[test]
    fn delivered_log_uses_the_receipt_not_the_requested_target_or_hold() {
        let a = Action {
            id: "mail_claim_all",
            x: 250,
            y: 630,
            kind: ActionKind::Click,
            bounds: crate::vision::roi::Rect {
                x: 246,
                y: 626,
                width: 10,
                height: 10,
            },
            hold_ms: None,
        };
        let r = InputReceipt {
            client_x: 251,
            client_y: 685,
            hold_ms: 63,
        };
        let text = delivered(a, r, 1, 1);
        assert_eq!(
            text,
            "系统已提交 id=mail_claim_all type=Click tap=1/1 client=(251, 685) hold_ms=63"
        );
    }
    #[test]
    fn game_to_client_offset_restored_once_and_checked() -> Result<()> {
        for (height, top) in [(981, 55), (985, 55), (640, 0)] {
            assert_eq!(client_y(top, 0, height)?, top);
            assert_eq!(client_y(top, height - top - 1, height)?, height - 1);
            assert!(client_y(top, height - top, height).is_err());
        }
        assert!(client_y(55, u32::MAX, 981).is_err());
        Ok(())
    }
}
