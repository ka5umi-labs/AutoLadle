//! Lossless canvas evidence. Only the writer owns files or invokes the encoder.
use crate::{
    config::Diagnostics,
    error::{AppError, Result},
    vision::{FrameBuffer, roi::Rect},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FramePhase {
    Scan,
    HoldProbe,
    SaleProbe,
    DragProbe,
    BurstRecheck,
    RecorderTick,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectionTrace {
    pub id: String,
    pub matched: bool,
    pub score: Option<f64>,
    pub threshold: Option<f64>,
    pub hit_rect: Option<Rect>,
    pub action_rect: Option<Rect>,
    pub count: Option<usize>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrTrace {
    pub roi: Rect,
    pub text: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionTrace {
    pub id: String,
    pub kind: String,
    pub x: u32,
    pub y: u32,
    pub bounds: Rect,
    pub hold_ms: Option<u64>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ReceiptTrace {
    pub client_x: Option<u32>,
    pub client_y: Option<u32>,
    pub hold_ms: Option<u64>,
    pub taps: Option<u32>,
    pub outcome: String,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameTelemetry {
    pub frame_seq: u64,
    pub scan_id: u64,
    pub timestamp_ms: u64,
    pub local_time: String,
    pub elapsed_ms: u64,
    pub phase: FramePhase,
    pub client_size: (u32, u32),
    pub canvas_size: (u32, u32),
    pub chrome_top_px: u32,
    pub engine_state: String,
    pub detections: Vec<DetectionTrace>,
    pub ocr_reads: Vec<OcrTrace>,
    pub notices: Vec<String>,
    pub action: Option<ActionTrace>,
    pub receipt: Option<ReceiptTrace>,
    pub image: Option<String>,
}
#[derive(Debug)]
pub struct BufferedFrame {
    pub telemetry: FrameTelemetry,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
#[derive(Debug, Default)]
pub struct FlightRecorder {
    ring: VecDeque<Arc<BufferedFrame>>,
    last: BTreeMap<String, Instant>,
    idle: u32,
    stalled: bool,
}
impl FlightRecorder {
    pub fn reset_idle(&mut self) {
        self.idle = 0;
        self.stalled = false;
    }
    pub fn idle_scan(&mut self, threshold: u32) -> bool {
        self.idle = self.idle.saturating_add(1);
        if threshold > 0 && self.idle >= threshold && !self.stalled {
            self.stalled = true;
            true
        } else {
            false
        }
    }
    fn ready(&self, category: &str, cfg: &Diagnostics) -> bool {
        !self.ring.is_empty()
            && (category == "manual"
                || self.last.get(category).is_none_or(|at| {
                    at.elapsed() >= Duration::from_secs(cfg.auto_dump_cooldown_secs)
                }))
    }
}
#[derive(Debug)]
pub enum WriterEvent {
    Dumped(PathBuf),
    Finished {
        dir: PathBuf,
        frames: u64,
        video: Option<PathBuf>,
        warning: Option<String>,
    },
    Warning(String),
}
// End-of-stream travels independently of queue capacity. The writer closes only after
// processing exactly the number of frames the producer successfully enqueued.
#[derive(Debug)]
struct RecordingEnd {
    expected: AtomicU64,
    failed: AtomicBool,
    overflow: OnceLock<Arc<BufferedFrame>>,
}
impl Default for RecordingEnd {
    fn default() -> Self {
        Self {
            expected: AtomicU64::new(u64::MAX),
            failed: AtomicBool::new(false),
            overflow: OnceLock::new(),
        }
    }
}
pub(crate) const SANTA_FPS: u32 = 30;
const SANTA_TAIL: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct DebugRecorder {
    auto_santa: bool,
    start: Instant,
    frames: u64,
    end: Arc<RecordingEnd>,
    deadline: Instant,
    next_tick: Instant,
    interval: Duration,
}
#[derive(Debug)]
enum Job {
    Start(Diagnostics, Arc<RecordingEnd>),
    Frame(Arc<BufferedFrame>),
    Incident(Incident),
    Wake,
}
#[derive(Debug)]
struct Incident {
    cfg: Diagnostics,
    category: String,
    reason: String,
    window: String,
    timestamp_ms: u64,
    local_time: String,
    frames: Vec<Arc<BufferedFrame>>,
}
impl Incident {
    fn save(&self, report: &impl Fn(WriterEvent)) -> Result<()> {
        let dir = create_dir(&self.cfg, "incidents", &self.local_time, &self.category)?;
        let mut log = File::create(dir.join("events.jsonl"))?;
        for (i, f) in self.frames.iter().enumerate() {
            write_frame(&dir, &mut log, f, 'f', i as u64)?;
        }
        drop(log);
        if let Some(last) = self.frames.last() {
            write_json(
                &dir,
                "manifest.json",
                &json!({"reason":self.reason,"category":self.category,"timestamp_ms":self.timestamp_ms,"local_time": self.local_time,"frames":self.frames.len(),"window":self.window,"client_size":last.telemetry.client_size,"chrome_top_px":last.telemetry.chrome_top_px}),
            )?;
        }
        report(WriterEvent::Dumped(dir));
        clean(&self.cfg)
    }
}
#[derive(Debug)]
pub struct DiagnosticsWriter {
    tx: Option<SyncSender<Job>>,
    join: Option<JoinHandle<()>>,
}
impl DiagnosticsWriter {
    pub fn new(report: impl Fn(WriterEvent) + Send + 'static) -> Result<Self> {
        Self::with_capacity(24, report)
    }
    fn with_capacity(
        capacity: usize,
        report: impl Fn(WriterEvent) + Send + 'static,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(capacity);
        let join = thread::Builder::new()
            .name("ladle-diagnostics".into())
            .spawn(move || {
                let mut session = None;
                for job in rx {
                    match job {
                        Job::Start(cfg, end) => {
                            finish(&mut session, &report, "ffmpeg");
                            match Session::new(cfg, Arc::clone(&end)) {
                                Ok(s) => session = Some(s),
                                Err(e) => {
                                    end.failed.store(true, Ordering::Release);
                                    report(WriterEvent::Warning(format!("无法创建录制会话：{e}")));
                                }
                            }
                        }
                        Job::Frame(frame) => {
                            if let Some(s) = &mut session {
                                s.received += 1;
                                s.append(&frame, &report);
                            }
                        }
                        Job::Incident(snapshot) => {
                            if let Err(e) = snapshot.save(&report) {
                                report(WriterEvent::Warning(format!("黑匣子导出失败：{e}")));
                            }
                        }
                        Job::Wake => {}
                    }
                    if session
                        .as_ref()
                        .is_some_and(|s| s.end.expected.load(Ordering::Acquire) == s.received)
                    {
                        finish(&mut session, &report, "ffmpeg");
                    }
                }
                finish(&mut session, &report, "ffmpeg");
            })?;
        Ok(Self {
            tx: Some(tx),
            join: Some(join),
        })
    }
    fn enqueue(&self, job: Job) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.try_send(job).is_ok())
    }
}
impl Drop for DiagnosticsWriter {
    fn drop(&mut self) {
        drop(self.tx.take());
        if self.join.take().is_some_and(|j| j.join().is_err()) {
            tracing::warn!("诊断写入线程异常退出");
        }
    }
}
#[derive(Debug)]
pub struct DiagnosticsRuntime {
    pub flight: FlightRecorder,
    pub pending: Option<BufferedFrame>,
    writer: DiagnosticsWriter,
    recording: Option<DebugRecorder>,
    // Independent of recorder ownership. A manual stop, timeout or write
    // failure must not start another recording on the next shuffle frame.
    santa_until: Option<Instant>,
    origin: Instant,
    seq: u64,
    pub window: String,
}
impl DiagnosticsRuntime {
    pub fn new(writer: DiagnosticsWriter) -> Self {
        Self {
            flight: FlightRecorder::default(),
            pending: None,
            writer,
            recording: None,
            santa_until: None,
            origin: Instant::now(),
            seq: 0,
            window: String::new(),
        }
    }
    pub fn active(&self) -> bool {
        self.recording.is_some()
    }
    pub fn state(&self) -> (bool, u64, u64) {
        self.recording.as_ref().map_or((false, 0, 0), |s| {
            (true, s.frames, s.start.elapsed().as_secs())
        })
    }
    pub fn set_recording(&mut self, enable: bool, cfg: &Diagnostics) -> Result<()> {
        if enable == self.active() {
            return Ok(());
        }
        if enable {
            let end = Arc::new(RecordingEnd::default());
            if !self
                .writer
                .enqueue(Job::Start(cfg.clone(), Arc::clone(&end)))
            {
                return Err(AppError::Platform("诊断队列已满，无法开始录制".into()));
            }
            let start = Instant::now();
            self.recording = Some(DebugRecorder {
                auto_santa: false,
                start,
                frames: 0,
                end,
                deadline: start + Duration::from_secs(cfg.recording_max_secs),
                next_tick: start,
                interval: Duration::from_secs(1) / cfg.recording_fps,
            });
        } else {
            self.stop_recording();
        }
        Ok(())
    }
    fn stop_recording(&mut self) {
        if let Some(s) = self.recording.take() {
            s.end.expected.store(s.frames, Ordering::Release);
            self.writer.enqueue(Job::Wake);
        }
    }
    /// Called after planning and before publishing the scan that found the board.
    pub fn observe_santa(
        &mut self,
        cfg: &Diagnostics,
        tracking: bool,
        now: Instant,
    ) -> Result<bool> {
        if !tracking || !cfg.flight_recorder_enabled {
            if self.santa_until.is_some_and(|end| now >= end) {
                self.reset_santa();
            }
            return Ok(false);
        }
        if self.santa_until.replace(now + SANTA_TAIL).is_some() || self.active() {
            return Ok(false);
        }
        let mut auto = cfg.clone();
        auto.recording_fps = SANTA_FPS;
        auto.recording_max_secs = auto.recording_max_secs.min(30);
        self.set_recording(true, &auto)?;
        if let Some(r) = &mut self.recording {
            r.auto_santa = true;
        }
        Ok(true)
    }
    pub fn reset_santa(&mut self) {
        self.santa_until = None;
        if self.recording.as_ref().is_some_and(|r| r.auto_santa) {
            self.stop_recording();
        }
    }
    fn deadline(&self, r: &DebugRecorder) -> Instant {
        if r.auto_santa
            && let Some(end) = self.santa_until
        {
            return r.deadline.min(end);
        }
        r.deadline
    }
    pub fn wake_at(&self) -> Option<Instant> {
        self.recording
            .as_ref()
            .map(|r| r.next_tick.min(self.deadline(r)))
    }
    pub fn expired(&self) -> bool {
        self.recording.as_ref().is_some_and(|r| {
            Instant::now() >= self.deadline(r) || r.end.failed.load(Ordering::Acquire)
        })
    }
    pub fn advance_tick(&mut self) {
        if let Some(r) = &mut self.recording {
            let now = Instant::now();
            let interval = if self.santa_until.is_some_and(|end| now < end) {
                Duration::from_secs(1) / SANTA_FPS
            } else {
                r.interval
            };
            r.next_tick = now + interval;
        }
    }
    pub fn trace(&mut self) -> Option<&mut FrameTelemetry> {
        self.pending.as_mut().map(|f| &mut f.telemetry)
    }
    pub fn flush(&mut self, cfg: &Diagnostics) {
        let frame = self.pending.take();
        self.publish(frame, cfg);
    }
    pub fn probe(&mut self, cfg: &Diagnostics, phase: FramePhase, frame: &FrameBuffer, top: u32) {
        let Some(prev) = self.pending.take() else {
            return;
        };
        let scan = prev.telemetry.scan_id;
        let state = prev.telemetry.engine_state.clone();
        self.publish(Some(prev), cfg);
        self.pending = self.begin(cfg, phase, scan, frame, top, || state);
    }
    pub fn begin(
        &mut self,
        cfg: &Diagnostics,
        phase: FramePhase,
        scan_id: u64,
        frame: &FrameBuffer,
        top: u32,
        state: impl FnOnce() -> String,
    ) -> Option<BufferedFrame> {
        if self.expired() {
            let _closed = self.set_recording(false, cfg);
        }
        if !cfg.flight_recorder_enabled && !self.active() {
            return None;
        }
        self.seq += 1;
        Some(BufferedFrame {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba.clone(),
            telemetry: FrameTelemetry {
                frame_seq: self.seq,
                scan_id,
                timestamp_ms: now_ms(),
                local_time: crate::logging::file_stamp(),
                elapsed_ms: self.origin.elapsed().as_millis() as u64,
                phase,
                client_size: (frame.width, frame.height + top),
                canvas_size: (frame.width, frame.height),
                chrome_top_px: top,
                engine_state: state(),
                detections: vec![],
                ocr_reads: vec![],
                notices: vec![],
                action: None,
                receipt: None,
                image: None,
            },
        })
    }
    pub fn publish(&mut self, frame: Option<BufferedFrame>, cfg: &Diagnostics) {
        let Some(f) = frame else { return };
        let f = Arc::new(f);
        if cfg.flight_recorder_enabled {
            while self.flight.ring.len() >= cfg.ring_buffer_frames as usize {
                self.flight.ring.pop_front();
            }
            self.flight.ring.push_back(Arc::clone(&f));
        }
        if let Some(r) = &mut self.recording {
            if self.writer.enqueue(Job::Frame(Arc::clone(&f))) {
                r.frames += 1;
            } else {
                let _stored = r.end.overflow.set(f);
                tracing::warn!("诊断队列已满，保存末帧并提前结束录制");
                self.stop_recording();
                return;
            }
            // RecorderTick is already scheduled from the start of the capture.
            // Don't add its capture/clone time to every interval.
            if f.telemetry.phase != FramePhase::RecorderTick {
                self.advance_tick();
            }
        }
    }
    pub fn dump(&mut self, cfg: &Diagnostics, slug: &str, reason: &str) -> bool {
        if !cfg.flight_recorder_enabled || !self.flight.ready(slug, cfg) {
            return false;
        }
        let category: String = slug
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let snapshot = Incident {
            cfg: cfg.clone(),
            category,
            reason: reason.into(),
            window: self.window.clone(),
            timestamp_ms: now_ms(),
            local_time: crate::logging::file_stamp(),
            frames: self.flight.ring.iter().map(Arc::clone).collect(),
        };
        if self.writer.enqueue(Job::Incident(snapshot)) {
            self.flight.last.insert(slug.into(), Instant::now());
            true
        } else {
            tracing::warn!(slug, "诊断队列已满，跳过转储");
            false
        }
    }
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn create_dir(cfg: &Diagnostics, group: &str, stamp: &str, suffix: &str) -> Result<PathBuf> {
    let parent = cfg.output_dir.join(group);
    fs::create_dir_all(&parent)?;
    let stem = format!("{stamp}-{suffix}");
    for i in 0u64.. {
        let dir = parent.join(if i == 0 {
            stem.clone()
        } else {
            format!("{stem}-{i}")
        });
        match fs::create_dir(&dir) {
            Ok(()) => {
                fs::create_dir(dir.join("frames"))?;
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(AppError::Config("诊断目录编号耗尽".into()))
}
fn write_frame(dir: &Path, log: &mut File, f: &BufferedFrame, prefix: char, i: u64) -> Result<()> {
    let image = format!("frames/{prefix}{i:06}.png");
    image::save_buffer(
        dir.join(&image),
        &f.rgba,
        f.width,
        f.height,
        image::ColorType::Rgba8,
    )?;
    let mut t = f.telemetry.clone();
    t.image = Some(image);
    serde_json::to_writer(&mut *log, &t)?;
    writeln!(log)?;
    Ok(())
}
fn write_json(dir: &Path, name: &str, value: &serde_json::Value) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, value)?;
    tmp.persist(dir.join(name)).map_err(|e| e.error)?;
    Ok(())
}
struct Session {
    dir: PathBuf,
    cfg: Diagnostics,
    log: File,
    end: Arc<RecordingEnd>,
    received: u64,
    written: u64,
    error: Option<String>,
    last_cleanup: Instant,
    started_ms: u64,
}
impl Session {
    fn new(cfg: Diagnostics, end: Arc<RecordingEnd>) -> Result<Self> {
        let dir = create_dir(
            &cfg,
            "recordings",
            &crate::logging::file_stamp(),
            &std::process::id().to_string(),
        )?;
        let log = File::create(dir.join("timeline.jsonl"))?;
        let started_ms = now_ms();
        write_json(
            &dir,
            "session.json",
            &json!({"complete":false,"started_ms":started_ms}),
        )?;
        Ok(Self {
            dir,
            cfg,
            log,
            end,
            received: 0,
            written: 0,
            error: None,
            last_cleanup: Instant::now(),
            started_ms,
        })
    }
    fn append(&mut self, f: &BufferedFrame, report: &impl Fn(WriterEvent)) {
        if self.error.is_none()
            && let Err(e) = self.write(f)
        {
            self.error = Some(e.to_string());
            self.end.failed.store(true, Ordering::Release);
            report(WriterEvent::Warning(e.to_string()));
        }
    }
    fn write(&mut self, f: &BufferedFrame) -> Result<()> {
        write_frame(&self.dir, &mut self.log, f, 'r', self.written)?;
        self.written += 1;
        if self.last_cleanup.elapsed() >= Duration::from_secs(5) {
            self.last_cleanup = Instant::now();
            if let Err(e) = clean(&self.cfg) {
                tracing::warn!("录制期间清理诊断目录失败：{e}");
            }
        }
        Ok(())
    }
}
fn finish(session: &mut Option<Session>, report: &impl Fn(WriterEvent), encoder: &str) {
    let Some(mut s) = session.take() else { return };
    if let Some(last) = s.end.overflow.get().map(Arc::clone) {
        s.append(&last, report);
        if s.error.is_none() {
            s.error = Some("诊断队列已满，已保存末帧并提前结束录制".into());
        }
    }
    drop(s.log);
    let mut warning = s.error;
    let video = if s.cfg.recording_export_mp4 && s.written > 0 {
        match export_video(&s.dir, s.cfg.recording_fps, encoder) {
            Ok(p) => Some(p),
            Err(e) => {
                warning = Some(format!(
                    "{}MP4 导出失败，已保存 PNG 和时间线：{e}",
                    warning.unwrap_or_default()
                ));
                None
            }
        }
    } else {
        None
    };
    if let Err(e) = write_json(
        &s.dir,
        "session.json",
        &json!({"complete":true,"started_ms":s.started_ms,"frames":s.written,"finished_ms":now_ms(),"video":video.as_ref().map(|_|"replay.mp4"),"warning":warning}),
    ) {
        report(WriterEvent::Warning(e.to_string()));
    }
    report(WriterEvent::Finished {
        dir: s.dir,
        frames: s.written,
        video,
        warning,
    });
    if let Err(e) = clean(&s.cfg) {
        report(WriterEvent::Warning(e.to_string()));
    }
}
fn tree_bytes(dir: &Path) -> Result<u64> {
    let mut bytes = 0;
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let ty = e.file_type()?;
        if ty.is_file() {
            bytes += e.metadata()?.len();
        } else if ty.is_dir() {
            bytes += tree_bytes(&e.path())?;
        }
    }
    Ok(bytes)
}
fn clean(cfg: &Diagnostics) -> Result<()> {
    let mut dirs = vec![];
    let mut total = 0;
    for (sub, marker) in [
        ("incidents", "manifest.json"),
        ("recordings", "session.json"),
    ] {
        let parent = cfg.output_dir.join(sub);
        if !parent.is_dir() {
            continue;
        }
        for entry in fs::read_dir(parent)? {
            let e = entry?;
            if !e.file_type()?.is_dir() {
                continue;
            }
            let dir = e.path();
            let size = tree_bytes(&dir)?;
            total += size;
            let marker_path = dir.join(marker);
            if let Ok(m) = marker_path.metadata()
                && (sub == "incidents"
                    || fs::read(&marker_path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                        .is_some_and(|v| v["complete"] == true))
            {
                dirs.push((m.modified()?, dir, size));
            }
        }
    }
    dirs.sort();
    for (_, dir, size) in dirs {
        if total <= cfg.max_disk_mb * 1024 * 1024 {
            break;
        }
        fs::remove_dir_all(dir)?;
        total -= size;
    }
    Ok(())
}
pub fn read_timeline(path: &Path) -> Result<Vec<FrameTelemetry>> {
    BufReader::new(File::open(path)?)
        .lines()
        .map(|l| Ok(serde_json::from_str(&l?)?))
        .collect()
}
fn annotated(raw: &image::RgbaImage, t: &FrameTelemetry, w: u32, h: u32) -> image::RgbaImage {
    use image::Rgba;
    let mut out = image::RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
    image::imageops::replace(&mut out, raw, 0, 0);
    let mut pixel = |x: u32, y: u32, c| {
        if let Some(p) = out.get_pixel_mut_checked(x, y) {
            *p = Rgba(c);
        }
    };
    // Three-by-five decimal glyphs stay legible over bright and dark game scenes.
    const DIGITS: [u16; 10] = [
        0o75557, 0o26227, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757, 0o75717,
    ];
    let number = t.frame_seq.to_string();
    for y in 0..14.min(h) {
        for x in 0..(number.len() as u32 * 8 + 4).min(w) {
            pixel(x, y, [32, 32, 32, 255]);
        }
    }
    for (i, d) in number.bytes().enumerate() {
        let glyph = DIGITS[(d - b'0') as usize];
        for y in 0..10 {
            for x in 0..6 {
                if glyph & (1 << (14 - (y / 2) * 3 - x / 2)) != 0 {
                    pixel(2 + i as u32 * 8 + x, 2 + y, [255; 4]);
                }
            }
        }
    }
    for d in &t.detections {
        if !d.matched {
            continue;
        }
        for (r, c) in [
            (d.hit_rect, [255, 216, 0, 255]),
            (d.action_rect, [0, 255, 68, 255]),
        ] {
            if let Some(r) = r {
                let right = r.x.saturating_add(r.width).min(w).saturating_sub(1);
                let bottom = r.y.saturating_add(r.height).min(h).saturating_sub(1);
                for x in r.x..=right {
                    pixel(x, r.y, c);
                    pixel(x, bottom, c);
                }
                for y in r.y..=bottom {
                    pixel(r.x, y, c);
                    pixel(right, y, c);
                }
            }
        }
    }
    if let Some(a) = &t.action {
        for delta in -7..=7 {
            pixel(a.x.saturating_add_signed(delta), a.y, [255, 0, 0, 255]);
            pixel(a.x, a.y.saturating_add_signed(delta), [255, 0, 0, 255]);
        }
    }
    out
}
fn export_video(dir: &Path, fps: u32, encoder: &str) -> Result<PathBuf> {
    let timeline = read_timeline(&dir.join("timeline.jsonl"))?;
    let tmp = tempfile::tempdir_in(dir)?;
    let w = timeline.iter().map(|t| t.canvas_size.0).max().unwrap_or(0);
    let h = timeline.iter().map(|t| t.canvas_size.1).max().unwrap_or(0);
    let mut list = File::create(tmp.path().join("frames.txt"))?;
    for (i, t) in timeline.iter().enumerate() {
        let raw = image::open(dir.join(format!("frames/r{i:06}.png")))?.into_rgba8();
        annotated(&raw, t, w, h).save(tmp.path().join(format!("v{i}.png")))?;
        let ms = timeline
            .get(i + 1)
            .and_then(|n| n.elapsed_ms.checked_sub(t.elapsed_ms))
            .filter(|d| *d > 0)
            .unwrap_or(1000 / u64::from(fps))
            .clamp(20, 2000);
        writeln!(
            list,
            "file 'v{i}.png'\noption framerate 1000\nduration {:.3}",
            ms as f64 / 1000.
        )?;
    }
    if let Some(last) = timeline.len().checked_sub(1) {
        writeln!(list, "file 'v{last}.png'\noption framerate 1000")?;
    }
    drop(list);
    let mut cmd = std::process::Command::new(encoder);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let result = cmd
        .current_dir(tmp.path())
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            "frames.txt",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "replay.mp4",
        ])
        .output()?;
    if !result.status.success() {
        return Err(AppError::Platform(
            String::from_utf8_lossy(&result.stderr).into(),
        ));
    }
    let dest = dir.join("replay.mp4");
    fs::rename(tmp.path().join("replay.mp4"), &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;
    fn frame(seq: u64, w: u32, h: u32) -> BufferedFrame {
        let roi = Rect {
            x: 12,
            y: 20,
            width: 24,
            height: 10,
        };
        let target = Rect {
            x: 17,
            y: 34,
            ..roi
        };
        BufferedFrame {
            width: w,
            height: h,
            rgba: vec![88; (w * h * 4) as usize],
            telemetry: FrameTelemetry {
                frame_seq: seq,
                scan_id: seq,
                timestamp_ms: seq * 130,
                local_time: "20261207-122700".into(),
                elapsed_ms: seq * 130,
                phase: FramePhase::Scan,
                client_size: (w, h + 55),
                canvas_size: (w, h),
                chrome_top_px: 55,
                engine_state: "panel=None".into(),
                detections: vec![DetectionTrace {
                    id: "test".into(),
                    matched: true,
                    score: Some(0.97),
                    threshold: Some(0.85),
                    hit_rect: Some(roi),
                    action_rect: Some(target),
                    count: None,
                }],
                ocr_reads: vec![],
                action: Some(ActionTrace {
                    id: "test".into(),
                    kind: "Click".into(),
                    x: 24,
                    y: 38,
                    bounds: target,
                    hold_ms: None,
                }),
                receipt: None,
                notices: vec![],
                image: None,
            },
        }
    }
    #[test]
    fn ring_cooldown_manual_order_and_shutdown() -> TestResult {
        let tmp = tempfile::tempdir()?;
        let cfg = Diagnostics {
            output_dir: tmp.path().into(),
            ring_buffer_frames: 4,
            recording_export_mp4: false,
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        let writer = DiagnosticsWriter::new(move |e| {
            let _sent = tx.send(e);
        })?;
        let mut rt = DiagnosticsRuntime::new(writer);
        assert!(!rt.dump(&cfg, "input", "empty"));
        rt.set_recording(true, &cfg)?;
        for i in 1..=6 {
            rt.publish(Some(frame(i, 48, 50)), &cfg);
        }
        assert!(rt.dump(&cfg, "input", "error"));
        assert!(!rt.dump(&cfg, "input", "error"));
        assert!(rt.dump(&cfg, "platform", "other"));
        for _ in 0..2 {
            assert!(rt.dump(&cfg, "manual", "mark"));
        }
        rt.set_recording(false, &cfg)?;
        rt.set_recording(true, &cfg)?;
        rt.publish(Some(frame(7, 48, 50)), &cfg);
        drop(rt);
        let mut dumps = 0;
        let mut sessions = vec![];
        for event in rx {
            match event {
                WriterEvent::Dumped(dir) => {
                    let timeline = read_timeline(&dir.join("events.jsonl"))?;
                    assert_eq!(
                        timeline.iter().map(|t| t.frame_seq).collect::<Vec<_>>(),
                        [3, 4, 5, 6]
                    );
                    assert_eq!(timeline[0].image.as_deref(), Some("frames/f000000.png"));
                    let manifest: serde_json::Value =
                        serde_json::from_slice(&fs::read(dir.join("manifest.json"))?)?;
                    assert_eq!(manifest["frames"], 4);
                    assert_eq!(manifest["chrome_top_px"], 55);
                    assert_eq!(
                        image::open(dir.join("frames/f000003.png"))?
                            .into_rgba8()
                            .into_raw(),
                        frame(6, 48, 50).rgba
                    );
                    dumps += 1;
                }
                WriterEvent::Finished {
                    dir,
                    frames,
                    warning,
                    video,
                } => {
                    assert!(warning.is_none() && video.is_none());
                    assert_eq!(
                        read_timeline(&dir.join("timeline.jsonl"))?.len() as u64,
                        frames
                    );
                    assert!(dir.join("session.json").is_file());
                    sessions.push(frames);
                }
                WriterEvent::Warning(w) => return Err(w.into()),
            }
        }
        assert_eq!(dumps, 4);
        assert_eq!(sessions, [6, 1]);
        Ok(())
    }
    #[test]
    fn full_queue_keeps_terminal_frame_and_reports_early_finish() -> TestResult {
        let tmp = tempfile::tempdir()?;
        let cfg = Diagnostics {
            output_dir: tmp.path().into(),
            recording_export_mp4: false,
            ..Default::default()
        };
        let (entered, waiting) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let writer = DiagnosticsWriter::with_capacity(2, move |event| {
            if matches!(event, WriterEvent::Dumped(_)) {
                let _ready = entered.send(());
                let _release = blocked.recv_timeout(Duration::from_secs(5));
            }
            let _sent = tx.send(event);
        })?;
        let mut rt = DiagnosticsRuntime::new(writer);
        rt.publish(Some(frame(1, 48, 50)), &cfg);
        assert!(rt.dump(&cfg, "manual", "mark"));
        waiting.recv_timeout(Duration::from_secs(5))?;
        rt.set_recording(true, &cfg)?;
        rt.publish(Some(frame(2, 48, 50)), &cfg);
        rt.publish(Some(frame(3, 48, 50)), &cfg);
        assert!(!rt.active());
        assert!(!rt.dump(&cfg, "input", "full"));
        release.send(())?;
        drop(rt);
        let (dir, count, warning) = rx
            .into_iter()
            .find_map(|e| match e {
                WriterEvent::Finished {
                    dir,
                    frames,
                    warning,
                    ..
                } => Some((dir, frames, warning)),
                _ => None,
            })
            .ok_or("missing finish")?;
        assert_eq!(count, 2);
        assert!(warning.is_some());
        assert_eq!(
            read_timeline(&dir.join("timeline.jsonl"))?
                .last()
                .map(|t| t.frame_seq),
            Some(3)
        );
        Ok(())
    }
    #[test]
    fn santa_records_the_first_scan_and_reveal_then_rearms() -> TestResult {
        let tmp = tempfile::tempdir()?;
        let cfg = Diagnostics {
            output_dir: tmp.path().into(),
            recording_export_mp4: false,
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        let mut rt = DiagnosticsRuntime::new(DiagnosticsWriter::new(move |ev| {
            let _sent = tx.send(ev);
        })?);
        let now = Instant::now();
        assert!(!rt.observe_santa(&cfg, false, now)?);
        rt.pending = Some(frame(10, 48, 50));
        assert!(rt.observe_santa(&cfg, true, now)?);
        rt.flush(&cfg);
        let r = rt.recording.as_ref().ok_or("missing auto recording")?;
        assert_eq!(r.interval, Duration::from_secs(1) / 30);
        assert_eq!(r.deadline - r.start, Duration::from_secs(30));
        let last = now + Duration::from_secs(10);
        assert!(!rt.observe_santa(&cfg, true, last)?);
        rt.publish(Some(frame(11, 48, 50)), &cfg);
        assert!(!rt.observe_santa(&cfg, false, last + Duration::from_secs(4))?);
        assert!(rt.active());
        rt.publish(Some(frame(12, 48, 50)), &cfg);
        assert!(!rt.observe_santa(&cfg, false, last + SANTA_TAIL)?);
        assert!(!rt.active());
        let dir = match rx.recv_timeout(Duration::from_secs(5))? {
            WriterEvent::Finished {
                dir,
                frames: 3,
                warning: None,
                ..
            } => dir,
            e => return Err(format!("unexpected event {e:?}").into()),
        };
        let rows = read_timeline(&dir.join("timeline.jsonl"))?;
        assert_eq!(
            rows.iter().map(|t| t.frame_seq).collect::<Vec<_>>(),
            [10, 11, 12]
        );
        assert!(rt.observe_santa(&cfg, true, last + SANTA_TAIL)?);
        rt.reset_santa();
        assert!(!rt.active());
        Ok(())
    }
    #[test]
    fn santa_respects_manual_recording_stop_and_disabled_blackbox() -> TestResult {
        let tmp = tempfile::tempdir()?;
        let mut cfg = Diagnostics {
            output_dir: tmp.path().into(),
            flight_recorder_enabled: false,
            recording_export_mp4: false,
            ..Default::default()
        };
        let mut rt = DiagnosticsRuntime::new(DiagnosticsWriter::new(|_| {})?);
        let now = Instant::now();
        assert!(!rt.observe_santa(&cfg, true, now)?);
        assert!(!rt.active());
        cfg.flight_recorder_enabled = true;
        rt.set_recording(true, &cfg)?;
        assert!(!rt.observe_santa(&cfg, true, now)?);
        rt.reset_santa();
        assert!(rt.active());
        rt.set_recording(false, &cfg)?;
        assert!(rt.observe_santa(&cfg, true, now)?);
        rt.set_recording(false, &cfg)?;
        assert!(!rt.observe_santa(&cfg, true, now + Duration::from_secs(1))?);
        assert!(!rt.active());
        Ok(())
    }
    #[test]
    fn paused_recording_wake_deadline_and_probe_timeline() -> TestResult {
        let tmp = tempfile::tempdir()?;
        let cfg = Diagnostics {
            output_dir: tmp.path().into(),
            flight_recorder_enabled: false,
            recording_export_mp4: false,
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        let mut rt = DiagnosticsRuntime::new(DiagnosticsWriter::new(move |ev| {
            let _sent = tx.send(ev);
        })?);
        assert!(rt.wake_at().is_none());
        rt.set_recording(true, &cfg)?;
        assert!(rt.wake_at().is_some_and(|t| t <= Instant::now()));
        let game = FrameBuffer {
            width: 16,
            height: 16,
            rgba: vec![42; 1024],
            gray: vec![],
        };
        rt.pending = rt.begin(&cfg, FramePhase::Scan, 7, &game, 55, String::new);
        let phases = [
            FramePhase::HoldProbe,
            FramePhase::SaleProbe,
            FramePhase::DragProbe,
            FramePhase::BurstRecheck,
            FramePhase::RecorderTick,
        ];
        for phase in phases {
            rt.probe(&cfg, phase, &game, 55);
        }
        rt.flush(&cfg);
        assert!(rt.wake_at().is_some_and(|t| t > Instant::now()));
        rt.recording.as_mut().ok_or("recording absent")?.deadline = Instant::now();
        assert!(rt.expired());
        assert!(
            rt.begin(&cfg, FramePhase::RecorderTick, 7, &game, 55, String::new)
                .is_none()
        );
        assert!(rt.wake_at().is_none());
        drop(rt);
        let dir = rx
            .into_iter()
            .find_map(|e| match e {
                WriterEvent::Finished { dir, .. } => Some(dir),
                _ => None,
            })
            .ok_or("no session")?;
        let timeline = read_timeline(&dir.join("timeline.jsonl"))?;
        assert_eq!(timeline.len(), 6);
        assert_eq!(timeline[0].phase, FramePhase::Scan);
        assert!(
            timeline[1..]
                .iter()
                .zip(phases)
                .all(|(t, phase)| t.phase == phase && t.scan_id == 7)
        );
        Ok(())
    }
    #[test]
    fn stall_resets_once_per_episode() {
        let mut flight = FlightRecorder::default();
        assert!(!flight.idle_scan(0));
        assert!(flight.idle_scan(2));
        assert!(!flight.idle_scan(2));
        flight.reset_idle();
        assert!(!flight.idle_scan(2));
        assert!(flight.idle_scan(2));
    }
    #[test]
    fn quota_evicts_oldest_completed_and_preserves_active() -> TestResult {
        let dir = tempfile::tempdir()?;
        let cfg = Diagnostics {
            output_dir: dir.path().into(),
            max_disk_mb: 1,
            ..Default::default()
        };
        let old = create_dir(&cfg, "incidents", "20000101-000000", "manual")?;
        let marker = File::create(old.join("manifest.json"))?;
        marker.set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))?;
        drop(marker);
        File::create(old.join("large"))?.set_len(1_048_576)?;
        let active = Session::new(cfg.clone(), Arc::default())?;
        let newest = create_dir(&cfg, "recordings", "20261207-000000", "2")?;
        fs::write(newest.join("session.json"), "{\"complete\":true}")?;
        clean(&cfg)?;
        assert!(!old.exists());
        assert!(newest.is_dir() && active.dir.is_dir());
        Ok(())
    }
    #[test]
    fn missing_encoder_keeps_lossless_evidence() -> TestResult {
        let tmp = tempfile::tempdir()?;
        let cfg = Diagnostics {
            output_dir: tmp.path().into(),
            ..Default::default()
        };
        let mut s = Session::new(cfg, Arc::default())?;
        let dir = s.dir.clone();
        let f = frame(1, 48, 50);
        s.write(&f)?;
        let warnings = RefCell::new(vec![]);
        finish(
            &mut Some(s),
            &|e| {
                if let WriterEvent::Finished {
                    warning: Some(w),
                    video: None,
                    ..
                } = e
                {
                    warnings.borrow_mut().push(w);
                }
            },
            "missing-encoder-autoladle-test",
        );
        assert_eq!(warnings.borrow().len(), 1);
        let json: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("session.json"))?)?;
        assert_eq!(json["frames"], 1);
        assert!(json["warning"].as_str().is_some_and(|w| w.contains("MP4")));
        assert_eq!(read_timeline(&dir.join("timeline.jsonl"))?.len(), 1);
        assert_eq!(
            image::open(dir.join("frames/r000000.png"))?
                .into_rgba8()
                .into_raw(),
            f.rgba
        );
        Ok(())
    }
    #[test]
    fn overlays_and_variable_rate_odd_canvas_mp4() -> TestResult {
        let mut f = frame(1, 535, 953);
        // The optional private corpus exercises the same chrome removal as live capture.
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("captures/client-1796018559185692800.png");
        if source.is_file() {
            let image = image::open(&source)?.into_rgba8();
            let mut canvas = FrameBuffer {
                width: image.width(),
                height: image.height(),
                rgba: image.into_raw(),
                gray: vec![],
            };
            assert!(canvas.refresh_gray());
            assert_eq!(canvas.strip_wechat_chrome(), 55);
            assert_eq!((canvas.width, canvas.height), (535, 953));
            f.rgba = canvas.rgba;
        }

        let raw = image::RgbaImage::from_raw(f.width, f.height, f.rgba.clone())
            .ok_or("invalid pixels")?;
        let im = annotated(&raw, &f.telemetry, 535, 953);
        assert_eq!(im[(12, 20)].0, [255, 216, 0, 255]);
        assert_eq!(im[(17, 34)].0, [0, 255, 68, 255]);
        assert_eq!(im[(24, 38)].0, [255, 0, 0, 255]);
        assert_ne!(im[(2, 2)], raw[(2, 2)]);
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            return Ok(());
        }
        let tmp = tempfile::tempdir()?;
        let cfg = Diagnostics {
            output_dir: tmp.path().into(),
            ..Default::default()
        };
        let mut s = Session::new(cfg, Arc::default())?;
        s.write(&f)?;
        s.write(&frame(2, 519, 919))?;
        let mut third = frame(5, 535, 953);
        third.telemetry.elapsed_ms = 630;
        s.write(&third)?;
        let path = export_video(&s.dir, 4, "ffmpeg")?;
        assert!(path.metadata()?.len() > 0);
        assert_eq!(
            image::open(s.dir.join("frames/r000000.png"))?.into_rgba8(),
            raw
        );
        let probe = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=width,height,pix_fmt:frame=best_effort_timestamp_time",
                "-of",
                "json",
            ])
            .arg(path)
            .output();
        if let Ok(out) = probe {
            assert!(out.status.success());
            let j: serde_json::Value = serde_json::from_slice(&out.stdout)?;
            assert_eq!(j["streams"][0]["width"], 536);
            assert_eq!(j["streams"][0]["height"], 954);
            assert_eq!(j["streams"][0]["pix_fmt"], "yuv420p");
            assert_eq!(j["frames"][1]["best_effort_timestamp_time"], "0.130000");
            assert_eq!(j["frames"][2]["best_effort_timestamp_time"], "0.500000");
        }
        Ok(())
    }
}
