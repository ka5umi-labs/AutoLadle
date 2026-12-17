//! One observation, at most one bounded action. Timers are compared on ticks; no sleeps.
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

mod baby_kitty;
pub(super) mod daily;
pub(super) mod santa;
pub(super) use baby_kitty::KITTY_PAGES;
#[cfg(windows)]
pub(super) use baby_kitty::kitty_target_current;
use baby_kitty::{KITTY_ENTRY, KittyVisit};

use rand::Rng;

use super::anti_detect::sample_point;
use crate::{
    config::{AppConfig, UpgradeMode},
    error::{AppError, Result},
    vision::{
        FrameBuffer,
        cat_play::{Axis, DRAG_LIMIT, gesture},
        ocr::{self, Title},
        roi::{Rect, first_dish_slot, safe_scene},
    },
};

pub trait FrameSource {
    /// The current reusable game canvas, excluding the WeChat chrome.
    fn capture(&mut self) -> Result<&FrameBuffer>;
}

#[derive(Debug, Clone, Copy)]
pub struct Detection {
    /// Click offset already applied and clipped to the supplied game canvas.
    pub rect: Rect,
    pub requires_ad_free: bool,
}

pub trait VisionDetector {
    fn recognize_text(&mut self, _frame: &FrameBuffer, _roi: Rect) -> Result<Option<String>> {
        Ok(None)
    }

    /// Non-action notices for this observation. Live detectors can forward these to the UI.
    fn notice(&mut self, message: &str) {
        tracing::info!("{message}");
    }

    fn count(&mut self, frame: &FrameBuffer, id: &'static str) -> Result<usize> {
        Ok(usize::from(self.detect(frame, id)?.is_some()))
    }

    /// Applies template, saturation and red-dot tests. Errors abort this frame.
    fn detect(&mut self, frame: &FrameBuffer, id: &'static str) -> Result<Option<Detection>>;
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ActionKind {
    Click,
    ClickBackdrop,
    /// A single press, released by a fresh visual observation or a safety guard.
    HoldUntilGone,
    DragOscillate {
        axis: Axis,
    },
    /// Executor must recheck cancellation, hit testing and the target between taps.
    Burst(u8),
    /// One move to the first dish slot. Recheck the queue every four taps, at most 16 taps.
    RapidTap,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Action {
    pub id: &'static str,
    pub x: u32,
    pub y: u32,
    pub hold_ms: Option<u64>,
    pub kind: ActionKind,
    /// Half-open game-canvas bounds; the executor adds chrome only at dispatch.
    pub bounds: Rect,
}

pub trait ActionExecutor {
    fn execute(&mut self, action: Action, config: &AppConfig) -> Result<()>;
}

const PANEL_SETTLE: Duration = Duration::from_millis(750);
const CAMERA_PAN_SETTLE: Duration = Duration::from_millis(900);
const SCENE_CONFIRM: Duration = Duration::from_millis(250);
const CLAIM_SETTLE: Duration = Duration::from_millis(1500);
const SIDEBAR_BACKOFF: Duration = Duration::from_secs(45);
const MAX_SCENE_TAPS: u8 = 3;
const FOLLOW_TTL: Duration = Duration::from_secs(10);
const PANEL_TTL: Duration = Duration::from_secs(35);
const DRAG_ATTEMPTS: u8 = 3;
// Reserve a full attempt at dispatch, including for the last retry.
const DRAG_PANEL_BUDGET: Duration = Duration::from_secs(55);
const CLOSE_INTERVAL: Duration = Duration::from_millis(1200);
const MAX_FAST_CLOSES: u8 = 3;
const CLOSE_BACKOFF: Duration = Duration::from_secs(15);
const OFFLINE_ENTRY: &str = "offline_reward_entry";
const OFFLINE_ENTRY_WAIT: Duration = Duration::from_secs(2);
const JAR_ENTRY: &str = "jar_fairy_entry";
const JAR_ENTRY_WAIT: Duration = Duration::from_millis(2500);
const TASK_REOPEN: Duration = Duration::from_secs(10);
const EMPTY_TASK_REOPEN: Duration = Duration::from_secs(60);
const TRAVEL_ENTRY: &str = "travel_entry";
const TRAVEL_BACKOFF: Duration = Duration::from_secs(300);
pub(super) const TRAVEL_PAGES: [&str; 3] = [
    "travel_reward_popup",
    "travel_select_marker",
    "travel_list_marker",
];
const HUD: [&str; 21] = [
    OFFLINE_ENTRY,
    JAR_ENTRY,
    santa::ENTRY,
    "fairy_bottle",
    "ferret_treasure",
    "hot_air_balloon",
    "camera_mission",
    "frog_prince",
    "butterfly",
    "event_snail",
    "double_reward",
    "recipe_bubble",
    "cat_gift_entry",
    "cat_play_entry",
    KITTY_ENTRY,
    TRAVEL_ENTRY,
    "daily_mission",
    "mail_banner",
    "recipe_book",
    "collect_dishes",
    "upgrade",
];
const REWARDS: [(&str, &str); 6] = [
    ("offline_reward_marker", "offline_reward"),
    ("jar_reward_marker", "jar_fairy"),
    ("frog_reward_marker", "frog_prince"),
    ("butterfly_reward_marker", "butterfly"),
    ("snail_reward_marker", "event_snail"),
    ("fairy_bottle_reward_marker", "fairy_bottle"),
];

fn ad_entry(id: &str) -> bool {
    matches!(
        id,
        "frog_prince"
            | "fairy_bottle"
            | "butterfly"
            | "event_snail"
            | "jar_fairy"
            | OFFLINE_ENTRY
            | JAR_ENTRY
            | "offline_reward"
            | "double_reward"
    )
}
fn enabled(c: &AppConfig, id: &str) -> bool {
    let e = &c.random_events;
    let f = &c.features;
    match id {
        "ferret_treasure" => f.auto_random_events,
        "hot_air_balloon" => f.auto_random_events && e.hot_air_balloon,
        "frog_prince" => f.auto_random_events && e.frog_prince,
        "butterfly" => f.auto_random_events && e.butterfly,
        "event_snail" => f.auto_random_events && e.event_snail,
        "jar_fairy" | JAR_ENTRY => f.auto_random_events && e.jar_fairy,
        "double_reward" => f.auto_random_events && e.double_reward,
        "offline_reward" | OFFLINE_ENTRY => f.auto_random_events && e.offline_reward,
        "cat_gift_entry" => f.auto_random_events && e.cat_gift,
        "cat_play_entry" => f.auto_random_events && e.cat_play,
        santa::ENTRY => c.map_events.santa_hat,
        "fairy_bottle" => c.map_events.fairy_bottle,
        "camera_mission" => f.auto_random_events && e.camera_mission,
        "recipe_bubble" => f.auto_random_events && e.recipe_bubble,
        KITTY_ENTRY => f.auto_daily_tasks && c.tasks.baby_kitty_home,
        TRAVEL_ENTRY => f.auto_daily_tasks && c.tasks.travel_agency,
        "daily_mission" => f.auto_daily_tasks && (c.tasks.daily_mission || c.tasks.achievement),
        "mail_banner" => f.auto_daily_tasks && c.tasks.mail_or_gift,
        "recipe_book" => f.auto_recipe_upgrade,
        "collect_dishes" => f.auto_collect_dishes,
        "upgrade" => f.auto_upgrade,
        _ => false,
    }
}
fn cooldown(c: &AppConfig, id: &str) -> Duration {
    Duration::from_millis(match id {
        "upgrade" => c.upgrade.cooldown_ms,
        "collect_dishes" => 400,
        "ferret_treasure" | "hot_air_balloon" | "recipe_bubble" => 2000,
        _ => 10_000,
    })
}
fn task_page(id: &str) -> bool {
    matches!(id, "task_marker" | "achievement_marker")
}
fn needs_follow(id: &str) -> bool {
    ad_entry(id)
        || matches!(
            id,
            TRAVEL_ENTRY
                | santa::ENTRY
                | KITTY_ENTRY
                | "cat_gift_entry"
                | "cat_play_entry"
                | "camera_mission"
                | "daily_mission"
                | "mail_banner"
                | "recipe_book"
        )
}

fn scene_entity(entry: &str) -> Option<&'static str> {
    match entry {
        "frog_prince" => Some("frog_entity"),
        "fairy_bottle" => Some("fairy_bottle_glow"),
        "event_snail" => Some("snail_entity"),
        santa::ENTRY => Some(santa::ENTITY),
        "butterfly" => Some("butterfly_entity"),
        _ => None,
    }
}

fn encloses(scene: Rect, target: Rect) -> bool {
    target.width > 0
        && target.height > 0
        && scene.contains(target.x, target.y)
        && target.width <= scene.width - (target.x - scene.x)
        && target.height <= scene.height - (target.y - scene.y)
}

// Ignore breathing and raster jitter, not a pan. Never click the remembered
// rectangle: both observations must pass the current scene guards independently.
fn same_scene_target(frame: &FrameBuffer, a: Rect, b: Rect) -> bool {
    let jitter = (frame.width / 180).max(1);
    a.x.abs_diff(b.x) <= jitter
        && a.y.abs_diff(b.y) <= jitter
        && a.width.abs_diff(b.width) <= jitter
        && a.height.abs_diff(b.height) <= jitter
}

#[derive(Debug, Copy, Clone)]
struct PendingFollowUp {
    entry: &'static str,
    started: Instant,
    last: Instant,
    scene_taps: u8,
    anchor: Option<(Rect, Instant)>,
}

impl PendingFollowUp {
    fn new(entry: &'static str, now: Instant) -> Self {
        Self {
            entry,
            started: now,
            last: now,
            scene_taps: 0,
            anchor: None,
        }
    }
    fn deadline(self) -> Instant {
        let ttl = match self.entry {
            OFFLINE_ENTRY => OFFLINE_ENTRY_WAIT,
            JAR_ENTRY => JAR_ENTRY_WAIT,
            "cat_gift_entry" | "cat_play_entry" => Duration::from_secs(4),
            _ => FOLLOW_TTL,
        };
        let end = self.started + ttl;
        if self.scene_taps >= MAX_SCENE_TAPS {
            end.min(self.last + CAMERA_PAN_SETTLE)
        } else {
            end
        }
    }
    fn next_observation(self) -> Instant {
        if let Some((_, at)) = self.anchor {
            self.deadline().min(at + SCENE_CONFIRM)
        } else if self.entry == KITTY_ENTRY || scene_entity(self.entry).is_some() {
            self.deadline().min(self.last + CAMERA_PAN_SETTLE)
        } else {
            self.deadline()
        }
    }
}

/// Evidence of one uninterrupted modal episode, including slow close retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Panel {
    id: &'static str,
    started: Instant,
    last: Option<Instant>,
    actions: u8,
    closes: u8,
    quick_attempts: u8,
    travel_confirmed: bool,
    switched: bool,
    warned_backdrop: bool,
    warned_drag: bool,
}
impl Panel {
    fn close_interval(self) -> Duration {
        if self.closes >= MAX_FAST_CLOSES {
            CLOSE_BACKOFF
        } else {
            CLOSE_INTERVAL
        }
    }
    fn settled<D: ?Sized>(&self, v: &View<'_, D>, delay: Duration) -> bool {
        self.last.is_none_or(|last| !v.wait_until(last + delay))
    }
    fn exhausted(&self, now: Instant) -> bool {
        self.actions >= 24 || now.saturating_duration_since(self.started) >= PANEL_TTL
    }
}

/// Notice state is observational, not transactional. An intermittently absent owner
/// is not a new popup while its button remains visible. Never authorize input with it.
#[derive(Debug, Clone, Copy)]
enum EpisodeNotice {
    Play,
    Reward {
        owner: Option<&'static str>,
        missing_owner: bool,
        missing_claim: bool,
    },
}

struct View<'a, D: ?Sized> {
    c: &'a AppConfig,
    frame: &'a FrameBuffer,
    detector: &'a mut D,
    now: Instant,
    chrome_known: bool,
    wake_at: Cell<Option<Instant>>,
    invalid_target: Cell<Option<&'static str>>,
    // Observations survive input rejection, unlike counters for submitted actions.
    previous_notice: Option<EpisodeNotice>,
    current_notice: Option<EpisodeNotice>,
    travel_page_visible: bool,
    task_page_visible: bool,
    orphan_child: Option<&'static str>,
    // A missed follow-up is an observation, independent of the next input result.
    sidebar_failure: Option<(&'static str, Instant)>,
    cooldown_on_success: Option<&'static str>,
}
impl<D: ?Sized> View<'_, D> {
    fn wait_until(&self, at: Instant) -> bool {
        if at <= self.now {
            return false;
        }
        self.wake_at
            .set(Some(self.wake_at.get().map_or(at, |old| old.min(at))));
        true
    }
}
impl<D: VisionDetector + ?Sized> View<'_, D> {
    fn title(&mut self, title: Title) -> Result<Option<String>> {
        self.detector
            .recognize_text(self.frame, title.region(self.frame))
    }
    fn hit(&mut self, id: &'static str) -> Result<Option<Detection>> {
        self.detector.detect(self.frame, id)
    }
    fn count(&mut self, id: &'static str) -> Result<usize> {
        self.detector.count(self.frame, id)
    }
    fn visible(&mut self, id: &'static str) -> Result<bool> {
        Ok(self.hit(id)?.is_some())
    }
    fn notice(&mut self, episode: &str, message: &str) {
        self.detector.notice(&format!(
            "[{episode}] {message}（游戏画布 {}×{}）",
            self.frame.width, self.frame.height
        ));
    }
    fn observe_play(&mut self) {
        if !matches!(self.previous_notice, Some(EpisodeNotice::Play)) {
            self.notice("cat_play_marker", "猫咪玩耍自动操作已关闭，请手动完成");
        }
        self.current_notice = Some(EpisodeNotice::Play);
    }
    fn observe_reward(&mut self, observed_owner: Option<&'static str>, has_claim: bool) {
        if observed_owner.is_none() && !has_claim {
            return;
        }
        let (owner, mut missing_owner, mut missing_claim) = match self.previous_notice {
            Some(EpisodeNotice::Reward {
                owner,
                missing_owner,
                missing_claim,
            }) if owner.is_none() || observed_owner.is_none() || owner == observed_owner => {
                (observed_owner.or(owner), missing_owner, missing_claim)
            }
            _ => (observed_owner, false, false),
        };
        if let Some(marker) = observed_owner {
            if !has_claim && !missing_claim {
                self.notice(marker, "已识别奖励归属，但未命中领取按钮 claim_reward");
                missing_claim = true;
            }
        } else if !missing_owner {
            self.notice(
                "claim_reward",
                "已识别领取按钮 claim_reward，但未命中奖励归属标记",
            );
            missing_owner = true;
        }
        self.current_notice = Some(EpisodeNotice::Reward {
            owner,
            missing_owner,
            missing_claim,
        });
    }
    fn region(&self, x: u32, y: u32, w: u32, h: u32) -> Rect {
        let scale = |extent: u32, pct: u32| (u64::from(extent) * u64::from(pct) / 100) as u32;
        Rect {
            x: scale(self.frame.width, x),
            y: scale(self.frame.height, y),
            width: scale(self.frame.width, w).max(1),
            height: scale(self.frame.height, h).max(1),
        }
    }
}

fn gold_core(frame: &FrameBuffer, r: Rect) -> bool {
    if r.to_client(0, frame.width, frame.height).is_none() {
        return false;
    }
    let mut gold = 0;
    for y in r.y..r.y + r.height {
        for x in r.x..r.x + r.width {
            let i = (y as usize * frame.width as usize + x as usize) * 4;
            let Some(rgb) = frame.rgba.get(i..i + 3) else {
                return false;
            };
            if rgb[0] > 180 && rgb[1] > 120 && rgb[0].saturating_sub(rgb[2]) > 70 {
                gold += 1;
            }
        }
    }
    gold > r.width * r.height / 2
}

/// Independent second signal for dismissal: a positive modal marker is not enough.
/// All indexing is relative to the already cropped game canvas, never the client DC.
fn shaded_backdrop(frame: &FrameBuffer, bounds: Rect, x: u32, y: u32) -> bool {
    const DARK: u8 = 152;
    let Some(right) = bounds.x.checked_add(bounds.width) else {
        return false;
    };
    let Some(bottom) = bounds.y.checked_add(bounds.height) else {
        return false;
    };
    let stride = frame.width as usize;
    if stride.checked_mul(frame.height as usize) != Some(frame.gray.len())
        || right > frame.width
        || bottom > frame.height
        || !(bounds.x..right).contains(&x)
        || !(bounds.y..bottom).contains(&y)
    {
        return false;
    }
    if frame.gray[y as usize * stride + x as usize] >= DARK {
        return false;
    }
    let total = bounds.width as usize * bounds.height as usize;
    let mut bright = 0;
    for row in bounds.y..bottom {
        let start = row as usize * stride + bounds.x as usize;
        bright += frame.gray[start..start + bounds.width as usize]
            .iter()
            .filter(|&&luma| luma >= DARK)
            .count();
        if bright > total / 5 {
            return false;
        }
    }
    true
}

/// Owned action and bounded state delta. Dropping a plan leaves input uncommitted;
/// finish it or explicitly reset the context before planning another action.
#[must_use = "finish the planned action with its input result"]
#[derive(Debug)]
pub struct PlannedAction {
    serial: u64,
    kitty: Option<KittyVisit>,
    action: Action,
    panel: Option<Panel>,
    pending: Option<PendingFollowUp>,
    cooldown: Option<&'static str>,
    observed_at: Instant,
    retry_delay: Option<Duration>,
    other_hud_wake: Option<Instant>,
}

impl PlannedAction {
    pub fn action(&self) -> Action {
        self.action
    }

    fn commit(self, engine: &mut AutomationEngine, finished_at: Instant) -> Action {
        let at = if matches!(
            self.action.kind,
            ActionKind::HoldUntilGone | ActionKind::DragOscillate { .. } | ActionKind::RapidTap
        ) {
            finished_at.max(self.observed_at)
        } else {
            self.observed_at
        };
        let previous_panel = engine.panel;
        engine.kitty = self.kitty;
        engine
            .daily
            .committed(self.action.id, finished_at.max(self.observed_at));
        if self.action.id == "baby_kitty_title" && self.action.kind == ActionKind::ClickBackdrop {
            engine.sidebar_reopen_at.insert(
                KITTY_ENTRY,
                finished_at.max(self.observed_at) + TRAVEL_BACKOFF,
            );
        }
        engine.pending = self.pending;
        engine.panel = self.panel;
        if let Some(p) = &mut engine.panel {
            if matches!(
                self.action.kind,
                ActionKind::HoldUntilGone | ActionKind::DragOscillate { .. }
            ) {
                p.last = Some(at);
            }
            if p.closes == MAX_FAST_CLOSES
                && previous_panel.is_none_or(|old| old.id != p.id || old.closes < MAX_FAST_CLOSES)
            {
                engine.diagnostic_notices.push("关闭重试上限".into());
                tracing::warn!(
                    panel = p.id,
                    delay_secs = CLOSE_BACKOFF.as_secs(),
                    "已达关闭重试上限；退避后重新确认弹窗再尝试关闭"
                );
            }
        }
        match self.action.id {
            "travel_depart_btn" => engine.travel_session.depart_attempts_without_select += 1,
            "travel_confirm_btn" => engine.travel_session.min_active_cats += 1,
            "travel_refresh_ad_btn" | "travel_refresh_free_btn" => {
                engine.travel_session.consecutive_empty_refreshes += 1;
                engine.travel_session.total_refreshes += 1;
            }
            _ => {}
        }
        if self.action.kind == ActionKind::ClickBackdrop
            && matches!(
                self.action.id,
                "travel_select_marker" | "travel_list_marker"
            )
        {
            engine.travel_session = TravelSession::default();
            engine.sidebar_reopen_at.insert(
                TRAVEL_ENTRY,
                finished_at.max(self.observed_at) + TRAVEL_BACKOFF,
            );
        }
        if self.action.id == "task_claim" {
            engine.task_claimed = true;
        } else if self.action.kind == ActionKind::ClickBackdrop && task_page(self.action.id) {
            let delay = if engine.task_claimed {
                TASK_REOPEN
            } else {
                EMPTY_TASK_REOPEN
            };
            engine.daily_reopen_at = Some(finished_at.max(self.observed_at) + delay);
        }
        if let Some(id) = self.cooldown {
            if self.action.id == "claim_reward" && scene_entity(id).is_some() {
                engine.sidebar_reopen_at.remove(id);
                engine.history.insert(id, finished_at.max(self.observed_at));
            } else {
                engine.history.insert(id, at);
            }
        }
        engine.next_wake_at = self
            .retry_delay
            .and_then(|delay| at.checked_add(delay))
            .into_iter()
            .chain(self.other_hud_wake)
            .min();
        self.action
    }
}

#[derive(Debug, Default)]
struct TravelSession {
    min_active_cats: u32,
    consecutive_empty_refreshes: u8,
    total_refreshes: u8,
    depart_attempts_without_select: u8,
}

/// On a recently observed absent-to-visible transition, let the sidebar slide
/// finish before dispatch. A fresh full scan must authorize the click.
#[derive(Debug, Copy, Clone)]
enum SnailEntryObservation {
    Absent(Instant),
    SettlingUntil(Instant),
}

#[derive(Debug, Default)]
pub struct AutomationEngine {
    diagnostic_notices: Vec<String>,
    travel_session: TravelSession,
    daily: daily::Daily,
    santa: santa::Round,
    kitty: Option<KittyVisit>,
    next_wake_at: Option<Instant>,
    outstanding: Option<u64>,
    pending: Option<PendingFollowUp>,
    panel: Option<Panel>,
    task_claimed: bool,
    daily_reopen_at: Option<Instant>,
    snail_entry: Option<SnailEntryObservation>,
    sidebar_reopen_at: HashMap<&'static str, Instant>,
    history: HashMap<&'static str, Instant>,
    last_notice: Option<EpisodeNotice>,
    last_orphan: Option<&'static str>,
    warned: HashSet<&'static str>,
}
impl AutomationEngine {
    pub fn debug_summary(&self) -> String {
        format!(
            "panel={:?} follow_up={:?} cooldowns={}",
            self.panel.map(|p| (p.id, p.actions)),
            self.pending.map(|p| (p.entry, p.scene_taps)),
            self.history.len() + self.sidebar_reopen_at.len()
        )
    }
    pub fn take_diagnostic_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.diagnostic_notices)
    }
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(windows)]
    pub(super) fn santa_delay(&self) -> Option<Duration> {
        self.santa.delay()
    }

    /// Earliest actionable deadline observed on the current frame.
    pub fn next_wake_at(&self) -> Option<Instant> {
        self.next_wake_at
    }

    /// Call on pause, window replacement or configuration reload. Keep HUD cooldowns.
    pub fn reset_context(&mut self) {
        self.daily.abort();
        self.santa = santa::Round::default();
        self.kitty = None;
        self.travel_session = TravelSession::default();
        self.next_wake_at = None;
        self.outstanding = None;
        self.pending = None;
        self.panel = None;
        self.last_notice = None;
        self.last_orphan = None;
        self.snail_entry = None;
        self.task_claimed = false;
    }

    pub fn step_from_source(
        &mut self,
        config: &AppConfig,
        source: &mut (impl FrameSource + ?Sized),
        detector: &mut (impl VisionDetector + ?Sized),
        executor: &mut (impl ActionExecutor + ?Sized),
        now: Instant,
    ) -> Result<Option<Action>> {
        self.step(config, source.capture()?, detector, executor, now)
    }
    pub fn step(
        &mut self,
        config: &AppConfig,
        frame: &FrameBuffer,
        detector: &mut (impl VisionDetector + ?Sized),
        executor: &mut (impl ActionExecutor + ?Sized),
        now: Instant,
    ) -> Result<Option<Action>> {
        self.step_with_chrome(config, frame, detector, executor, now, true)
    }

    /// As `step`, but with the current frame's host-chrome evidence. Live callers
    /// pass `chrome_top_px > 0`; false excludes the top-right capsule area.
    pub fn step_with_chrome(
        &mut self,
        config: &AppConfig,
        frame: &FrameBuffer,
        detector: &mut (impl VisionDetector + ?Sized),
        executor: &mut (impl ActionExecutor + ?Sized),
        now: Instant,
        chrome_known: bool,
    ) -> Result<Option<Action>> {
        let Some(plan) = self.plan(config, frame, detector, now, chrome_known)? else {
            return Ok(None);
        };
        let result = executor.execute(plan.action(), config);
        self.finish(plan, result)
    }

    /// Observe one frame. No frame, config or detector borrow escapes this call.
    /// At most one outbound action may be outstanding per engine.
    pub fn plan(
        &mut self,
        config: &AppConfig,
        frame: &FrameBuffer,
        detector: &mut (impl VisionDetector + ?Sized),
        now: Instant,
        chrome_known: bool,
    ) -> Result<Option<PlannedAction>> {
        self.diagnostic_notices.clear();
        if self.outstanding.is_some() {
            return Err(AppError::Input("前一动作尚未完成，不能重复规划".into()));
        }
        self.next_wake_at = None;
        let mut v = View {
            wake_at: Cell::new(None),
            invalid_target: Cell::new(None),
            c: config,
            frame,
            detector,
            now,
            chrome_known,
            previous_notice: self.last_notice,
            current_notice: None,
            travel_page_visible: false,
            task_page_visible: false,
            orphan_child: None,
            sidebar_failure: None,
            cooldown_on_success: None,
        };
        // Action deltas are staged; observations (e.g. a visible reward timer)
        // remain valid even when the following dismissal is rejected.
        let previous_kitty = self.kitty;
        let previous_panel = self.panel;
        let previous_pending = self.pending;
        let decision = self.decide(&mut v);
        if let Some(id) = v.invalid_target.get() {
            self.diagnostic_notices
                .push(format!("{id} 目标超出游戏画布，取消输入"));
        }
        // A discovered overlay or expired follow-up invalidates the old scene even
        // if sending input fails. Only a still-current follow-up may be retried.
        let retry_pending = previous_pending.filter(|old| {
            self.pending
                .is_some_and(|next| next.entry == old.entry && next.started == old.started)
        });
        if let Some((entry, reopen_at)) = v.sidebar_failure {
            self.sidebar_reopen_at.insert(entry, reopen_at);
            self.diagnostic_notices.push("入口退避 45 秒".into());
            tracing::info!(entry, "边栏定位未出现对应奖励弹窗，该入口退避 45 秒");
        }
        let action = match decision {
            Err(err) => {
                self.kitty = previous_kitty;
                self.panel = previous_panel;
                self.pending = retry_pending;
                return Err(err);
            }
            Ok(action) => action,
        };
        if !v.travel_page_visible && !v.orphan_child.is_some_and(|id| id.starts_with("travel_")) {
            self.travel_session = TravelSession::default();
        }
        self.last_notice = v.current_notice;
        self.last_orphan = v.orphan_child;
        // A rejected action on a different screen cannot revive a previous visit.
        // A transient owner dropout with its claim button still visible is the same visit.
        if !v.task_page_visible && v.orphan_child != Some("task_claim") {
            self.task_claimed = false;
        }
        let Some(action) = action else {
            self.next_wake_at = v.wake_at.get();
            return Ok(None);
        };
        // A fresh serial prevents a stale or foreign token from committing after reset.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        self.outstanding = Some(serial);
        Ok(Some(PlannedAction {
            serial,
            kitty: std::mem::replace(&mut self.kitty, previous_kitty),
            other_hud_wake: if self.panel.is_none() && self.pending.is_none() {
                v.wake_at.get()
            } else {
                None
            },
            retry_delay: if let Some(p) = self.panel {
                Some(if p.closes > 0 {
                    p.close_interval()
                } else {
                    match p.id {
                        "camera_shutter" => Duration::from_secs(3),
                        "cat_gift_claim_marker" | "cat_feed_marker" | "mail_marker" => CLAIM_SETTLE,
                        "recipe_marker" if config.upgrade.mode == UpgradeMode::LongPress => {
                            cooldown(config, "upgrade").max(PANEL_SETTLE)
                        }
                        _ if action.id == "claim_reward" => CLAIM_SETTLE,
                        _ => PANEL_SETTLE,
                    }
                })
            } else if let Some(p) = self.pending {
                Some(p.next_observation().saturating_duration_since(now))
            } else {
                v.cooldown_on_success
                    .map(|id| cooldown(config, id))
                    .filter(|d| *d <= Duration::from_secs(3))
            },
            action,
            panel: std::mem::replace(&mut self.panel, previous_panel),
            pending: std::mem::replace(&mut self.pending, retry_pending),
            cooldown: v.cooldown_on_success,
            observed_at: now,
        }))
    }

    pub fn finish(&mut self, plan: PlannedAction, result: Result<()>) -> Result<Option<Action>> {
        self.finish_at(plan, result, Instant::now())
    }

    /// Long holds and tap batches start their cooldown at release.
    pub fn finish_at(
        &mut self,
        plan: PlannedAction,
        result: Result<()>,
        finished_at: Instant,
    ) -> Result<Option<Action>> {
        if self.outstanding != Some(plan.serial) {
            return Err(AppError::Input("动作计划已失效或不属于当前引擎".into()));
        }
        self.outstanding = None;
        if let Err(error) = result {
            // A changed scene before LEFTDOWN is not a successful input. Still
            // charge the bounded kitty attempt and require a fresh observation.
            let at = finished_at.max(plan.observed_at);
            if plan.action.id == KITTY_ENTRY {
                self.sidebar_reopen_at
                    .insert(KITTY_ENTRY, at + SIDEBAR_BACKOFF);
            } else if matches!(
                plan.action.id,
                "baby_kitty_nest" | "baby_kitty_reward_option"
            ) && let Some(mut pending) = plan.pending
            {
                pending.last = at;
                self.pending = Some(pending);
                self.next_wake_at = Some(pending.next_observation());
            }
            // A drag may have moved the toy before external interruption. Charge
            // this attempt, keep its episode deadline and re-observe after release.
            if matches!(plan.action.kind, ActionKind::DragOscillate { .. }) {
                self.panel = plan.panel;
                if let Some(panel) = &mut self.panel {
                    panel.last = Some(finished_at.max(plan.observed_at));
                }
            }
            return Err(error);
        }
        Ok(Some(plan.commit(self, finished_at)))
    }
    fn gate(&mut self, c: &AppConfig, id: &'static str, requires: bool) -> bool {
        if requires && !c.privileges.ad_free_pass {
            if self.warned.insert(id) {
                self.diagnostic_notices
                    .push(format!("{id} 未启用免广告特权，已屏蔽"));
                tracing::warn!(id, "未启用免广告特权，已屏蔽该入口或奖励");
            }
            false
        } else {
            self.warned.remove(id);
            true
        }
    }
    fn open_panel(&mut self, id: &'static str, now: Instant) -> &mut Panel {
        if self.panel.as_ref().is_some_and(|p| p.id != id) {
            self.panel = None;
        }
        self.panel.get_or_insert(Panel {
            id,
            started: now,
            last: None,
            actions: 0,
            closes: 0,
            quick_attempts: 0,
            travel_confirmed: false,
            switched: false,
            warned_backdrop: false,
            warned_drag: false,
        })
    }
    fn action<D: ?Sized>(
        v: &View<'_, D>,
        id: &'static str,
        bounds: Rect,
        kind: ActionKind,
    ) -> Option<Action> {
        if bounds
            .x
            .checked_add(bounds.width)
            .is_none_or(|r| r > v.frame.width)
            || bounds
                .y
                .checked_add(bounds.height)
                .is_none_or(|b| b > v.frame.height)
        {
            v.invalid_target.set(Some(id));
            tracing::warn!(id, ?bounds, "目标超出游戏画布，取消输入");
            return None;
        }
        let mut rng = rand::rng();
        let (x, y) = sample_point(&mut rng, bounds, v.c.anti_detect.click_inner_margin_ratio)?;
        let kind = if kind == ActionKind::Click
            && matches!(id, "upgrade" | "recipe_upgrade_btn")
            && v.c.upgrade.mode == UpgradeMode::LongPress
        {
            ActionKind::HoldUntilGone
        } else {
            kind
        };
        Some(Action {
            id,
            x,
            y,
            hold_ms: None,
            kind,
            bounds,
        })
    }
    fn scene_click<D: ?Sized>(
        &mut self,
        v: &View<'_, D>,
        mut p: PendingFollowUp,
        id: &'static str,
        bounds: Rect,
    ) -> Option<Action> {
        if matches!(id, "frog_entity" | "baby_kitty_nest")
            && !p
                .anchor
                .is_some_and(|(old, _)| same_scene_target(v.frame, old, bounds))
        {
            p.anchor = Some((bounds, v.now));
            v.wait_until(p.next_observation());
            self.pending = Some(p);
            return None;
        }
        let action = Self::action(v, id, bounds, ActionKind::Click)?;
        p.anchor = None;
        p.last = v.now;
        p.scene_taps += 1;
        self.pending = Some(p);
        Some(action)
    }
    fn dismiss<D: VisionDetector + ?Sized>(
        &mut self,
        v: &View<'_, D>,
        panel: &'static str,
        close: Option<(&'static str, Detection)>,
    ) -> Option<Action> {
        self.pending = None;
        let p = self.open_panel(panel, v.now);
        // An empty mailbox is actionable on the very next frame, even just after
        // a claim. Repeated dismissals still have their normal close cooldown.
        // A newly revoked reward permission also bypasses the previous claim's delay.
        let immediate_close = p.closes == 0
            && (matches!(
                panel,
                "mail_marker" | "recipe_marker" | "coin_box_title" | "daily_chest_page"
            ) || REWARDS.iter().any(|&(marker, _)| marker == panel));
        if !immediate_close && !p.settled(v, p.close_interval()) {
            return None;
        }
        let action = if let Some((id, hit)) = close {
            if !self.gate(v.c, id, hit.requires_ad_free) {
                return None;
            }
            Self::action(v, id, hit.rect, ActionKind::Click)?
        } else {
            let top_only = matches!(
                panel,
                "camera_preview"
                    | "share_success"
                    | "store_marker"
                    | "daily_chest_page"
                    | "daily_menu_panel"
            ) || panel.starts_with("baby_kitty_");
            let regions = [(3, 4, 4, 2), (92, 4, 4, 2), (3, 91, 6, 4), (90, 91, 6, 4)];
            // Inside the travel panel but clear of its story button, artwork and reward card.
            let sky = (panel == "travel_reward_popup").then_some((39, 25, 8, 4));
            let mut candidates =
                sky.into_iter()
                    .chain(regions.into_iter().take(if top_only { 2 } else { 4 }));
            let Some(a) = candidates.find_map(|(x, y, w, h)| {
                if x == 92 && !v.chrome_known {
                    return None;
                }
                let a = Self::action(v, panel, v.region(x, y, w, h), ActionKind::ClickBackdrop)?;
                shaded_backdrop(v.frame, a.bounds, a.x, a.y).then_some(a)
            }) else {
                if !p.warned_backdrop {
                    tracing::warn!(panel, "未确认暗色遮罩或落点，取消关闭；不会点击底层场景");
                    p.warned_backdrop = true;
                    self.diagnostic_notices
                        .push("未确认暗色遮罩，取消关闭".into());
                }
                return None;
            };
            a
        };
        // A rejected bright or malformed frame is not a dispatched close attempt.
        let p = self.open_panel(panel, v.now);
        p.last = Some(v.now);
        // Saturate rather than reset: never restart claims/upgrades on the same
        // modal. Each slow probe still goes through all the guards above.
        p.closes = (p.closes + 1).min(MAX_FAST_CLOSES);
        Some(action)
    }
    fn panel_click<D: ?Sized>(
        &mut self,
        v: &View<'_, D>,
        panel: &'static str,
        id: &'static str,
        hit: Detection,
    ) -> Option<Action> {
        if !self.gate(v.c, id, hit.requires_ad_free) {
            return None;
        }
        let p = self.open_panel(panel, v.now);
        if p.closes > 0 || p.exhausted(v.now) || !p.settled(v, PANEL_SETTLE) {
            return None;
        }
        let a = Self::action(v, id, hit.rect, ActionKind::Click)?;
        p.last = Some(v.now);
        p.actions += 1;
        p.switched |= id == "achievement_tab";
        Some(a)
    }
    fn decide<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
    ) -> Result<Option<Action>> {
        if let Some(board) = crate::vision::santa::Board::find(v.frame) {
            return Ok(self.santa_panel(v, &board));
        }
        self.santa = santa::Round::default();
        if v.visible(santa::REWARD)? {
            return self.santa_reward(v);
        }
        if let Some(p) = self.pending {
            let deadline = p.deadline();
            if !enabled(v.c, p.entry) || (ad_entry(p.entry) && !v.c.privileges.ad_free_pass) {
                self.pending = None;
            } else if v.now >= deadline {
                self.pending = None;
                if p.entry == KITTY_ENTRY {
                    self.sidebar_reopen_at
                        .insert(KITTY_ENTRY, v.now + TRAVEL_BACKOFF);
                } else if scene_entity(p.entry).is_some() {
                    v.sidebar_failure = Some((p.entry, deadline + SIDEBAR_BACKOFF));
                }
            }
        }
        if v.visible("baby_kitty_title")? {
            self.pending = None;
            return self.kitty_panel(v);
        }
        if v.visible("baby_kitty_prepare_tab")? {
            self.pending = None;
            return Ok(None);
        }
        if v.visible("baby_kitty_reward_option")? {
            if let Some(pending) = self.pending.filter(|p| p.entry == KITTY_ENTRY) {
                return self.kitty_scene(v, pending);
            }
            // An expanded facility menu covers the scene, even after a timed-out entry.
            self.pending = None;
            if enabled(v.c, KITTY_ENTRY) && self.ready(v, KITTY_ENTRY, true)? {
                self.pending = Some(PendingFollowUp::new(KITTY_ENTRY, v.now));
                v.wait_until(v.now + CAMERA_PAN_SETTLE);
            }
            return Ok(None);
        }
        if let Some(visit) = self.kitty {
            // A modal can disappear briefly during an animation or a house change.
            if v.wait_until(visit.seen + CLOSE_INTERVAL) {
                return Ok(None);
            }
            self.kitty = None;
            self.sidebar_reopen_at
                .insert(KITTY_ENTRY, visit.seen + TRAVEL_BACKOFF);
        }
        let coin_marker = v.hit("coin_box_marker")?;
        let corner = v.region(3, 4, 4, 2);
        let shaded = shaded_backdrop(
            v.frame,
            corner,
            corner.x + corner.width / 2,
            corner.y + corner.height / 2,
        );
        let all_shaded = coin_marker.is_none()
            && shaded
            && [(92, 4), (3, 91), (90, 91)].into_iter().all(|(x, y)| {
                let r = v.region(x, y, 4, 2);
                shaded_backdrop(v.frame, r, r.x + r.width / 2, r.y + r.height / 2)
            });
        let title_hit = coin_marker.is_none() && v.visible("coin_box_title")?;
        let title_read = !title_hit
            && all_shaded
            && v.title(Title::CoinBox)?
                .is_some_and(|s| ocr::coin_box_title(&s));
        let core = v.region(49, 57, 2, 1);
        let gold = all_shaded && gold_core(v.frame, core);
        let instruction = (gold || title_read)
            && v.title(Title::CoinInstruction)?
                .is_some_and(|s| ocr::coin_instruction(&s));
        let coin = coin_marker.or_else(|| {
            (gold && instruction).then_some(Detection {
                rect: core,
                requires_ad_free: false,
            })
        });
        if let Some(hit) = coin {
            self.pending = None;
            // The modal owns the frame even when random events are disabled. Leave it for manual input.
            return Ok(if shaded && v.c.features.auto_random_events {
                self.panel_click(v, "coin_box_marker", "coin_box_marker", hit)
            } else {
                None
            });
        }
        if title_hit || (title_read && !instruction) {
            self.pending = None;
            return Ok(
                if v.c.features.auto_random_events || v.c.features.auto_popup_recovery {
                    self.dismiss(v, "coin_box_title", None)
                } else {
                    None
                },
            );
        }
        for marker in TRAVEL_PAGES {
            if v.visible(marker)? {
                self.pending = None;
                if !enabled(v.c, TRAVEL_ENTRY) {
                    return Ok(None);
                }
                return self.travel(v, marker, true);
            }
        }
        // These are interactive pages, not translucent HUD overlays. Never aim at a
        // toy or dismiss a feed offer based on the position of an underlying control.
        for marker in ["cat_play_marker", "cat_play_drag_marker"] {
            if v.visible(marker)? {
                self.pending = None;
                if !enabled(v.c, "cat_play_entry") {
                    v.observe_play();
                    return Ok(None);
                }
                v.current_notice = Some(EpisodeNotice::Play);
                let p = self.open_panel(marker, v.now);
                if marker == "cat_play_marker" {
                    if p.actions >= 3 || p.exhausted(v.now) || !p.settled(v, PANEL_SETTLE) {
                        return Ok(None);
                    }
                    return Ok(self.panel_region(
                        v,
                        marker,
                        "cat_play_toy",
                        v.region(48, 60, 3, 2),
                    ));
                }
                if p.actions >= DRAG_ATTEMPTS
                    || v.now
                        .saturating_duration_since(p.started)
                        .saturating_add(DRAG_LIMIT)
                        > DRAG_PANEL_BUDGET
                {
                    if !p.warned_drag {
                        p.warned_drag = true;
                        v.notice(marker, "拖动次数或时间已达上限，请手动完成猫咪玩耍");
                    }
                    return Ok(None);
                }
                if !p.settled(v, PANEL_SETTLE) {
                    return Ok(None);
                }
                let Some(g) = gesture(v.frame) else {
                    return Ok(None);
                };
                p.actions += 1;
                p.last = Some(v.now);
                return Ok(Some(Action {
                    id: marker,
                    x: g.grab.0,
                    y: g.grab.1,
                    bounds: g.bounds,
                    kind: ActionKind::DragOscillate { axis: g.axis },
                    hold_ms: None,
                }));
            }
        }
        if v.visible("cat_feed_marker")? {
            return self.feed(v);
        }
        if matches!(v.previous_notice, Some(EpisodeNotice::Play)) {
            v.observe_play();
            return Ok(None);
        }
        for marker in [
            "cat_gift_done_marker",
            "cat_gift_claim_marker",
            "cat_gift_select_marker",
        ] {
            if v.visible(marker)? {
                self.pending = None;
                return self.gift(v, marker);
            }
        }
        // The toast can disappear before the gift card. A bare animation card
        // never authorizes HUD actions, even after the entry timeout.
        let done = self.panel.filter(|p| p.id == "cat_gift_done_marker");
        if done.is_some_and(|p| v.wait_until(p.started + Duration::from_millis(1800))) {
            return Ok(None);
        }
        if crate::vision::gift_card_visible(v.frame) {
            return Ok(done.and_then(|p| self.dismiss(v, p.id, None)));
        }
        if self.pending.is_some_and(|p| {
            matches!(p.entry, "cat_gift_entry" | "cat_play_entry") && v.wait_until(p.deadline())
        }) {
            return Ok(None);
        }
        if v.visible("ad_marker")? {
            self.pending = None;
            let Some(close) = v.hit("ad_close")? else {
                if self.warned.insert("ad_close") {
                    self.diagnostic_notices
                        .push("旧版广告标识无安全关闭按钮".into());
                    tracing::warn!("旧版广告标识无安全关闭按钮；停止本帧输入");
                }
                return Ok(None);
            };
            return Ok(self.dismiss(v, "ad_marker", Some(("ad_close", close))));
        }
        for marker in ["share_success", "camera_preview"] {
            if v.visible(marker)? {
                self.pending = None;
                return Ok(self.dismiss(v, marker, None));
            }
        }
        // The explicit offline / jar order supersedes ordinary reward owners.
        // Multiple *ordinary* owners remain ambiguous and cannot authorize input.
        let mut owner = None;
        for (marker, entry) in REWARDS {
            if v.visible(marker)? {
                // Even a later detector error cannot turn a confirmed reward page
                // back into the old camera scene.
                self.pending = None;
                if matches!(entry, "offline_reward" | "jar_fairy") {
                    owner = Some((marker, entry));
                    break;
                }
                if owner.is_some() {
                    if self.warned.insert("ambiguous_reward") {
                        self.diagnostic_notices
                            .push("多个奖励上下文同时命中".into());
                        tracing::warn!(marker, "多个奖励上下文同时命中，停止本帧输入");
                    }
                    return Ok(None);
                }
                owner = Some((marker, entry));
            }
        }
        let claim = v.hit("claim_reward")?;
        let jar_button = if owner.is_none() || owner.is_some_and(|(_, entry)| entry == "jar_fairy")
        {
            v.hit("jar_claim_reward")?
        } else {
            None
        };
        if owner.is_none()
            && let Some(button) = jar_button.or(claim)
        {
            let title = Title::for_reward(
                v.frame,
                button.rect,
                jar_button.is_some() || self.pending.is_some_and(|p| p.entry == JAR_ENTRY),
            );
            if let Some(text) = v.title(title)?
                && let Some(found) = ocr::reward_owner(&text)
            {
                if !v.c.privileges.ad_free_pass
                    || !enabled(v.c, found.1)
                    || (title == Title::Jar && found.1 != "jar_fairy")
                {
                    return Ok(None);
                }
                owner = Some(found);
            } else if claim.is_none() {
                return Ok(None);
            }
        }
        if let Some((marker, "offline_reward")) = owner {
            v.observe_reward(Some(marker), claim.is_some());
            return Ok(self.reward(v, marker, "offline_reward", claim));
        }
        if let Some((marker, "jar_fairy")) = owner {
            self.pending = None;
            let button = jar_button
                .map(|hit| ("jar_claim_reward", hit))
                .or_else(|| claim.map(|hit| ("claim_reward", hit)));
            v.observe_reward(Some(marker), button.is_some());
            if let Some((id, hit)) = button
                && enabled(v.c, "jar_fairy")
                && self.gate(v.c, "jar_fairy", true)
                && self.ready(v, "jar_fairy", true)?
            {
                v.cooldown_on_success = Some("jar_fairy");
                return Ok(Self::action(v, id, hit.rect, ActionKind::Click));
            }
            // The jar is a HUD offer. Its disabled/cooling-down path can still
            // collect a balloon, but a second reward modal is not a clear HUD.
            for (other, _) in &REWARDS[2..] {
                if v.visible(other)? {
                    return Ok(None);
                }
            }
        }
        if let Some(action) = self.daily_panel(v)? {
            return Ok(action);
        }
        for marker in [
            "store_marker",
            "settings_marker",
            "event_popup_marker",
            "invite_popup_marker",
            "wechat_auth_popup_marker",
        ] {
            if v.visible(marker)? {
                self.pending = None;
                return Ok(if v.c.features.auto_popup_recovery {
                    self.dismiss(v, marker, None)
                } else {
                    None
                });
            }
        }
        if owner.is_none_or(|(_, entry)| entry != "jar_fairy") {
            v.observe_reward(owner.map(|(marker, _)| marker), claim.is_some());
            if let Some((marker, entry)) = owner {
                // Observing the matching title ends the camera follow-up even if
                // the button is still fading in or the input guard rejects the claim.
                if v.sidebar_failure.is_some_and(|(failed, _)| failed == entry) {
                    v.sidebar_failure = None;
                }
                let action = self.reward(v, marker, entry, claim);
                if action.is_some_and(|a| a.id == "claim_reward" && a.kind == ActionKind::Click) {
                    v.cooldown_on_success = Some(entry);
                }
                return Ok(action);
            }
            if let Some(hit) = claim {
                // During an entrance animation only the owner's marker can authorize a claim.
                // A legacy jar icon can also appear before the emerged cat's title.
                if self
                    .pending
                    .is_some_and(|p| matches!(p.entry, OFFLINE_ENTRY | JAR_ENTRY))
                {
                    return Ok(None);
                }
                if v.visible("jar_fairy")? {
                    self.pending = None;
                } else if let Some(p) = self.pending.filter(|p| p.entry == "double_reward") {
                    // Optional legacy event has no dedicated reward page marker.
                    return Ok(self.reward(v, "claim_reward", p.entry, Some(hit)));
                } else {
                    self.pending = None;
                    return Ok(None);
                }
            }
        }
        for marker in [
            "achievement_marker",
            "task_marker",
            "recipe_marker",
            "mail_marker",
        ] {
            if v.visible(marker)? {
                return self.work_panel(v, marker);
            }
        }
        if let Some(hit) = v.hit("camera_shutter")? {
            if self.pending.is_some_and(|p| p.entry != "camera_mission") {
                self.pending = None;
            }
            let p = self.open_panel("camera_shutter", v.now);
            if enabled(v.c, "camera_mission")
                && p.actions < 2
                && v.now.saturating_duration_since(p.started) < FOLLOW_TTL
                && p.settled(v, Duration::from_secs(3))
            {
                self.pending
                    .get_or_insert(PendingFollowUp::new("camera_mission", v.now));
                return Ok(self.panel_click(v, "camera_shutter", "camera_shutter", hit));
            }
            return Ok(None);
        }
        for id in ["popup_close", "store_close", "settings_close"] {
            if let Some(hit) = v.hit(id)? {
                self.pending = None;
                return Ok(if v.c.features.auto_popup_recovery {
                    self.dismiss(v, id, Some((id, hit)))
                } else {
                    None
                });
            }
        }
        // All known panel owners have already been checked on this frame. Probe their
        // children only on the fall-through path, never twice on a recognized panel.
        // A lingering button is evidence *against* a HUD tap, not permission to claim.
        for (child, owners) in [
            ("travel_claim_btn", "travel_list_marker"),
            ("travel_depart_btn", "travel_list_marker"),
            ("travel_quick_select", "travel_select_marker"),
            ("travel_confirm_btn", "travel_select_marker"),
            (santa::DOUBLE, santa::REWARD),
            ("cat_gift_claim_all", "cat_gift_claim_marker"),
            ("recipe_upgrade_btn", "recipe_marker"),
            ("task_claim", "task_marker / achievement_marker"),
            ("mail_claim_all", "mail_marker"),
        ] {
            if v.visible(child)? {
                if child.starts_with("travel_")
                    && enabled(v.c, TRAVEL_ENTRY)
                    && !self
                        .sidebar_reopen_at
                        .get(TRAVEL_ENTRY)
                        .is_some_and(|at| v.now < *at)
                    && v.title(Title::Travel)?
                        .is_some_and(|s| ocr::travel_title(&s))
                {
                    self.pending = None;
                    return self.travel(v, owners, false);
                }
                if self.last_orphan != Some(child) {
                    v.notice(
                        child,
                        &format!(
                            "已识别子按钮，但未命中父面板标识 {owners}；本帧不点击按钮或底层场景"
                        ),
                    );
                }
                v.orphan_child = Some(child);
                self.pending = None;
                // Do not reset the last panel's retry counters on a marker dropout.
                return Ok(None);
            }
        }
        // A successful tab switch can briefly hide both page titles. Preserve this
        // visit's claims and don't click through the transition to an underlying HUD.
        if self.panel.is_some_and(|p| {
            p.id == "task_marker" && p.switched && p.closes == 0 && !p.settled(v, PANEL_SETTLE)
        }) {
            v.task_page_visible = true;
            return Ok(None);
        }
        if v.c.features.auto_popup_recovery
            && owner.is_none()
            && claim.is_none()
            && self.pending.is_none()
            && [(3, 4, 4, 2), (92, 4, 4, 2), (3, 91, 6, 4), (90, 91, 6, 4)]
                .into_iter()
                .all(|(x, y, w, h)| {
                    let r = v.region(x, y, w, h);
                    shaded_backdrop(v.frame, r, r.x + r.width / 2, r.y + r.height / 2)
                })
        {
            let mut hud = false;
            for id in HUD {
                if v.visible(id)? {
                    hud = true;
                    break;
                }
            }
            if !hud {
                if self.panel.is_some_and(|p| {
                    p.id == "invite_popup_marker" && !p.settled(v, p.close_interval())
                }) {
                    return Ok(None);
                }
                if v.title(Title::Invite)?
                    .is_some_and(|s| ocr::invite_title(&s))
                {
                    return Ok(self.dismiss(v, "invite_popup_marker", None));
                }
            }
        }
        if self.daily_transition(v) {
            return Ok(None);
        }
        self.panel = None;
        if let Some(p) = self.pending {
            // Only higher-ranked reward entries can replace an active follow-up. All
            // interactive pages, modal owners and orphan buttons were tested above.
            for entry in [OFFLINE_ENTRY, JAR_ENTRY] {
                if entry == p.entry {
                    break;
                }
                if let Some(action) = self.hud_action(v, entry)? {
                    return Ok(Some(action));
                }
            }
            if p.entry == KITTY_ENTRY {
                return self.kitty_scene(v, p);
            }
            let Some(entity) = scene_entity(p.entry) else {
                v.wait_until(p.deadline());
                return Ok(None);
            };
            if v.wait_until(p.next_observation()) {
                return Ok(None);
            }
            self.pending = Some(PendingFollowUp { anchor: None, ..p });
            // A glint can belong to another animation. Require the bottle's
            // sidebar icon on the same frame, as with the Santa portrait.
            let entry_visible = v.visible(p.entry)?;
            if !entry_visible
                && (matches!(p.entry, santa::ENTRY | "fairy_bottle")
                    || !(v.visible("collect_dishes")? || v.visible("upgrade")?))
            {
                return Ok(None);
            }
            let Some(scene) = safe_scene(v.frame.width, v.frame.height) else {
                return Ok(None);
            };
            let hit = v.hit(entity)?;
            let target = if let Some(hit) = hit {
                encloses(scene, hit.rect).then_some((entity, hit.rect))
            } else if p.entry == "butterfly" && p.scene_taps == 0 {
                let bounds = v.region(46, 45, 8, 6);
                encloses(scene, bounds).then_some(("event_center", bounds))
            } else {
                None
            };
            if let Some((id, bounds)) = target {
                return Ok(self.scene_click(v, p, id, bounds));
            }
            // At the south edge a tap can pan to a facility instead of opening
            // the reward. Keep looking for the frog, never tap its old position.
            if entity == "frog_entity" && p.scene_taps > 0 {
                v.wait_until((v.now + CAMERA_PAN_SETTLE).min(p.deadline()));
                return Ok(None);
            }
            if p.scene_taps == 0 && v.wait_until((p.last + CAMERA_PAN_SETTLE * 2).min(p.deadline()))
            {
                // The camera can stop before a snail at the map edge reaches the center.
                // Give the detector one more observation window.
                return Ok(None);
            }
            self.pending = None;
            v.sidebar_failure = Some((p.entry, v.now + SIDEBAR_BACKOFF));
            // Continue with unrelated HUD entries on this same frame.
        }
        for id in HUD {
            // After rewards and mail, before continuously available upgrades.
            if id == "recipe_book"
                && owner.is_none()
                && claim.is_none()
                && let Some(action) = self.daily_hud(v)?
            {
                return Ok(Some(action));
            }
            // The emerged cat and the unopened jar share screen space on client12.
            // Cooling down or waiting for its button must never re-summon the cat.
            if id == JAR_ENTRY && (owner.is_some() || claim.is_some()) {
                continue;
            }
            if let Some(action) = self.hud_action(v, id)? {
                return Ok(Some(action));
            }
            if id == "event_snail"
                && matches!(self.snail_entry, Some(SnailEntryObservation::SettlingUntil(at)) if v.now < at)
            {
                return Ok(None);
            }
        }
        Ok(None)
    }

    fn travel<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        marker: &'static str,
        can_dismiss: bool,
    ) -> Result<Option<Action>> {
        v.travel_page_visible = true;
        if marker == "travel_select_marker" {
            self.travel_session.depart_attempts_without_select = 0;
        }
        let p = *self.open_panel(marker, v.now);
        if marker == "travel_reward_popup" {
            if (p.closes == 0 && p.exhausted(v.now))
                || v.wait_until(p.started + Duration::from_millis(500))
            {
                return Ok(None);
            }
            return Ok(self.dismiss(v, marker, None));
        }
        if !p.settled(v, PANEL_SETTLE) {
            return Ok(None);
        }
        if p.closes > 0 || p.exhausted(v.now) {
            return Ok(can_dismiss.then(|| self.dismiss(v, marker, None)).flatten());
        }
        if marker == "travel_select_marker" {
            if p.travel_confirmed {
                return Ok(None);
            }
            let selected = v.visible("travel_selected_cancel")?;
            if !selected && p.quick_attempts >= 2 {
                return Ok(can_dismiss.then(|| self.dismiss(v, marker, None)).flatten());
            }
            let button = if selected {
                "travel_confirm_btn"
            } else {
                "travel_quick_select"
            };
            if let Some(hit) = v.hit(button)? {
                let action = self.panel_click(v, marker, button, hit);
                if action.is_some() {
                    let panel = self.open_panel(marker, v.now);
                    panel.travel_confirmed = selected;
                    panel.quick_attempts = if selected { 0 } else { p.quick_attempts + 1 };
                }
                return Ok(action);
            }
            return Ok(None);
        }
        // The return to the list and the HUD share one expiry, including when
        // the backdrop takes a few frames to close or the user returns manually.
        let travel_exhausted = self
            .sidebar_reopen_at
            .get(TRAVEL_ENTRY)
            .is_some_and(|at| v.now < *at);
        if !travel_exhausted {
            if let Some(hit) = v.hit("travel_claim_btn")? {
                return Ok(self.panel_click(v, marker, "travel_claim_btn", hit));
            }
            let visible = u32::try_from(v.count("travel_in_progress")?).unwrap_or(u32::MAX);
            let session = &mut self.travel_session;
            session.min_active_cats = session.min_active_cats.max(visible);
            let target = v.c.tasks.travel_max_cats;
            if session.min_active_cats < target {
                if let Some(hit) = v.hit("travel_depart_btn")? {
                    session.consecutive_empty_refreshes = 0;
                    if session.depart_attempts_without_select < 2 {
                        return Ok(self.panel_click(v, marker, "travel_depart_btn", hit));
                    }
                } else if session.consecutive_empty_refreshes == 0
                    && u32::from(session.total_refreshes) < target
                {
                    for button in ["travel_refresh_ad_btn", "travel_refresh_free_btn"] {
                        if (button != "travel_refresh_ad_btn" || v.c.privileges.ad_free_pass)
                            && let Some(hit) = v.hit(button)?
                        {
                            return Ok(self.panel_click(v, marker, button, hit));
                        }
                    }
                }
            }
        }
        Ok(can_dismiss.then(|| self.dismiss(v, marker, None)).flatten())
    }

    fn hud_action<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        id: &'static str,
    ) -> Result<Option<Action>> {
        if !enabled(v.c, id) || !self.gate(v.c, id, ad_entry(id)) {
            return Ok(None);
        }
        if !self.ready(v, id, false)? {
            return Ok(None);
        }
        let Some(hit) = v.hit(id)? else {
            if id == "event_snail" {
                self.snail_entry = Some(SnailEntryObservation::Absent(v.now));
            }
            return Ok(None);
        };
        if id == "event_snail" {
            if let Some(SnailEntryObservation::Absent(last)) = self.snail_entry
                && v.now.saturating_duration_since(last) <= Duration::from_secs(2)
            {
                self.snail_entry = Some(SnailEntryObservation::SettlingUntil(
                    v.now + Duration::from_millis(180),
                ));
            }
            if let Some(SnailEntryObservation::SettlingUntil(at)) = self.snail_entry
                && v.wait_until(at)
            {
                return Ok(None);
            }
            self.snail_entry = None;
        }
        if !self.gate(v.c, id, hit.requires_ad_free) {
            return Ok(None);
        }
        if matches!(id, "hot_air_balloon" | "recipe_bubble")
            && !safe_scene(v.frame.width, v.frame.height).is_some_and(|scene| {
                encloses(
                    Rect {
                        y: 0,
                        height: v.frame.height,
                        ..scene
                    },
                    hit.rect,
                )
            })
        {
            return Ok(None);
        }
        let (kind, bounds) = match id {
            "collect_dishes" => {
                let Some(slot) = first_dish_slot(v.frame.width, v.frame.height) else {
                    return Ok(None);
                };
                (ActionKind::RapidTap, slot)
            }
            "hot_air_balloon" => (ActionKind::Burst(rand::rng().random_range(3..=5)), hit.rect),
            _ => (ActionKind::Click, hit.rect),
        };
        let action = Self::action(v, id, bounds, kind);
        if action.is_some() {
            v.cooldown_on_success = Some(id);
            if needs_follow(id) {
                self.pending = Some(PendingFollowUp::new(id, v.now));
            }
        }
        Ok(action)
    }
    fn ready<D: VisionDetector + ?Sized>(
        &self,
        v: &mut View<'_, D>,
        id: &'static str,
        visible: bool,
    ) -> Result<bool> {
        if (id == "daily_mission" && self.daily_reopen_at.is_some_and(|at| v.now < at))
            || v.sidebar_failure
                .is_some_and(|(failed, at)| failed == id && v.now < at)
            || self.sidebar_reopen_at.get(id).is_some_and(|at| v.now < *at)
        {
            return Ok(false);
        }
        let Some(last) = self.history.get(id) else {
            return Ok(true);
        };
        let Some(at) = last.checked_add(cooldown(v.c, id)) else {
            return Ok(false);
        };
        if at <= v.now {
            return Ok(true);
        }
        if at - v.now <= Duration::from_secs(3) && (visible || v.visible(id)?) {
            v.wait_until(at);
        }
        Ok(false)
    }
    fn reward<D: VisionDetector + ?Sized>(
        &mut self,
        v: &View<'_, D>,
        panel: &'static str,
        entry: &'static str,
        claim: Option<Detection>,
    ) -> Option<Action> {
        self.pending = None;
        if !self.gate(v.c, "claim_reward", true) || !enabled(v.c, entry) {
            return self.dismiss(v, panel, None);
        }
        let p = self.open_panel(panel, v.now);
        if p.closes == 0 {
            // Do not preempt the fade-in, or close over a click still being processed.
            if !p.settled(v, CLAIM_SETTLE)
                || (claim.is_none() && v.wait_until(p.started + CLAIM_SETTLE))
            {
                return None;
            }
            if p.actions < 3
                && !p.exhausted(v.now)
                && let Some(hit) = claim
            {
                return self.panel_click(v, panel, "claim_reward", hit);
            }
        }
        self.dismiss(v, panel, None)
    }
    fn panel_region<D: ?Sized>(
        &mut self,
        v: &View<'_, D>,
        panel: &'static str,
        id: &'static str,
        rect: Rect,
    ) -> Option<Action> {
        self.panel_click(
            v,
            panel,
            id,
            Detection {
                rect,
                requires_ad_free: false,
            },
        )
    }
    fn gift<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        marker: &'static str,
    ) -> Result<Option<Action>> {
        let p = self.open_panel(marker, v.now);
        if marker == "cat_gift_done_marker" && v.wait_until(p.started + Duration::from_millis(1800))
        {
            return Ok(None);
        }
        if !enabled(v.c, "cat_gift_entry") {
            return Ok(self.dismiss(v, marker, None));
        }
        if marker == "cat_gift_select_marker" && p.actions < 3 && !p.exhausted(v.now) {
            return Ok(self.panel_region(v, marker, "cat_gift_box", v.region(48, 58, 4, 2)));
        }
        if marker == "cat_gift_claim_marker" && v.c.privileges.ad_free_pass && p.closes == 0 {
            if !p.settled(v, CLAIM_SETTLE) {
                return Ok(None);
            }
            if p.actions < 3 && !p.exhausted(v.now) {
                if let Some(hit) = v.hit("cat_gift_claim_all")? {
                    return Ok(self.panel_click(v, marker, "cat_gift_claim_all", hit));
                }
                if v.wait_until(p.started + CLAIM_SETTLE) {
                    return Ok(None);
                }
            }
        }
        Ok(self.dismiss(v, marker, None))
    }
    fn feed<D: VisionDetector + ?Sized>(&mut self, v: &mut View<'_, D>) -> Result<Option<Action>> {
        const PANEL: &str = "cat_feed_marker";
        self.pending = None;
        let p = self.open_panel(PANEL, v.now);
        if !v.c.features.auto_random_events
            || !v.c.random_events.cat_feed
            || p.actions >= 3
            || p.exhausted(v.now)
            || !p.settled(v, CLAIM_SETTLE)
        {
            return Ok(None);
        }
        // Never substitute the ad button for a missing free button. Unlike a reward
        // modal, there is no verified safe backdrop or guessed follow-up gesture here.
        let button = if v.c.privileges.ad_free_pass {
            "cat_feed_x2"
        } else {
            "cat_feed_normal"
        };
        Ok(v.hit(button)?
            .and_then(|hit| self.panel_click(v, PANEL, button, hit)))
    }
    fn work_panel<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        marker: &'static str,
    ) -> Result<Option<Action>> {
        self.pending = None;
        v.task_page_visible = task_page(marker);
        let p = self.open_panel(marker, v.now);
        if marker == "mail_marker" {
            if enabled(v.c, "mail_banner")
                && !p.exhausted(v.now)
                && p.closes == 0
                && let Some(hit) = v.hit("mail_claim_all")?
            {
                if !p.settled(v, CLAIM_SETTLE) {
                    return Ok(None);
                }
                if p.actions < 3 {
                    return Ok(self.panel_click(v, marker, "mail_claim_all", hit));
                }
            }
            return Ok(self.dismiss(v, marker, None));
        }
        if marker == "recipe_marker" && v.c.upgrade.mode == UpgradeMode::LongPress {
            if enabled(v.c, "recipe_book")
                && p.closes == 0
                && let Some(hit) = v.hit("recipe_upgrade_btn")?
            {
                if !p.settled(v, cooldown(v.c, "upgrade").max(PANEL_SETTLE)) {
                    return Ok(None);
                }
                if !p.exhausted(v.now) {
                    return Ok(self.panel_click(v, marker, "recipe_upgrade_btn", hit));
                }
            }
            return Ok(self.dismiss(v, marker, None));
        }
        if !p.settled(v, PANEL_SETTLE) {
            return Ok(None);
        }
        if !p.exhausted(v.now) && p.closes == 0 {
            let daily = v.c.features.auto_daily_tasks;
            let choice = match marker {
                "achievement_marker" if daily && v.c.tasks.achievement => Some("task_claim"),
                "task_marker" if daily && v.c.tasks.daily_mission => Some("task_claim"),
                "recipe_marker" if enabled(v.c, "recipe_book") => Some("recipe_upgrade_btn"),
                _ => None,
            };
            if let Some(id) = choice
                && let Some(hit) = v.hit(id)?
            {
                return Ok(self.panel_click(v, marker, id, hit));
            }
            if marker == "task_marker"
                && daily
                && v.c.tasks.achievement
                && !p.switched
                && let Some(hit) = v.hit("achievement_tab")?
            {
                return Ok(self.panel_click(v, marker, "achievement_tab", hit));
            }
        }
        Ok(self.dismiss(v, marker, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;

    const HIT: Rect = Rect {
        x: 236,
        y: 740,
        width: 34,
        height: 30,
    }; // Deliberately nowhere near backdrop.
    const ENTITY_HIT: Rect = Rect {
        x: 125,
        y: 699,
        width: 37,
        height: 48,
    };
    struct Screen<'a> {
        visible: &'a [&'static str],
        gated: Option<&'static str>,
        broken: Option<&'static str>,
    }
    impl VisionDetector for Screen<'_> {
        fn detect(&mut self, _frame: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
            if self.broken == Some(id) {
                return Err(AppError::Config(format!("unavailable: {id}")));
            }
            Ok(self.visible.contains(&id).then_some(Detection {
                rect: if id == "baby_kitty_next" {
                    Rect {
                        x: 478,
                        y: 272,
                        width: 24,
                        height: 42,
                    }
                } else if id.ends_with("_entity")
                    || matches!(
                        id,
                        "baby_kitty_nest" | "baby_kitty_reward_option" | "fairy_bottle_glow"
                    )
                {
                    ENTITY_HIT
                } else {
                    HIT
                },
                requires_ad_free: self.gated == Some(id),
            }))
        }
    }
    #[derive(Default)]
    struct Inputs(Vec<Action>);
    impl ActionExecutor for Inputs {
        fn execute(&mut self, action: Action, _config: &AppConfig) -> Result<()> {
            self.0.push(action);
            Ok(())
        }
    }
    struct Rig {
        c: AppConfig,
        engine: AutomationEngine,
        start: Instant,
        inputs: Inputs,
        frame: FrameBuffer,
    }
    impl Default for Rig {
        fn default() -> Self {
            Self {
                c: AppConfig::default(),
                engine: AutomationEngine::new(),
                start: Instant::now(),
                inputs: Inputs::default(),
                frame: FrameBuffer {
                    width: 522,
                    height: 930,
                    gray: vec![90; 522 * 930],
                    ..FrameBuffer::default()
                },
            }
        }
    }
    impl Rig {
        fn tick(&mut self, ms: u64, visible: &[&'static str]) -> Result<Option<Action>> {
            self.engine.step(
                &self.c,
                &self.frame,
                &mut Screen {
                    visible,
                    gated: None,
                    broken: None,
                },
                &mut self.inputs,
                self.start + Duration::from_millis(ms),
            )
        }
        fn action(&mut self, ms: u64, visible: &[&'static str]) -> Result<Action> {
            self.tick(ms, visible)?
                .ok_or_else(|| AppError::Config(format!("no action for {visible:?} at {ms}")))
        }
        fn grant(&mut self) {
            self.c.privileges.ad_free_pass = true;
            self.c.map_events.fairy_bottle = true;
            let e = &mut self.c.random_events;
            e.frog_prince = true;
            e.butterfly = true;
            e.event_snail = true;
            e.jar_fairy = true;
            e.offline_reward = true;
            e.double_reward = true;
        }
    }
    // Model the lit Normal tab and the numeral in the title separately from
    // template detections. Other screen pixels are confirmed dark backdrop.
    fn kitty_frame(r: &mut Rig, lit: bool, house: u32) {
        r.frame.width = 562;
        r.frame.height = 955;
        r.frame.gray.resize(562 * 955, 90);
        for (x, y) in [(125, 162), (127, 160), (122, 166)] {
            r.frame.gray[y * 562 + x] = if lit { 230 } else { 80 };
        }
        for y in 106..138usize {
            for x in 172..204usize {
                r.frame.gray[y * 562 + x] = if (x as u32 / 6) == 28 + house {
                    245
                } else {
                    80
                };
            }
        }
    }

    #[test]
    fn kitty_claim_photo_album_depart_and_single_house_cooldown() -> Result<()> {
        let mut r = Rig::default();
        r.c.tasks.baby_kitty_trips = 1;
        r.c.privileges.ad_free_pass = false;
        let title = "baby_kitty_title";
        kitty_frame(&mut r, true, 1);
        assert_eq!(
            r.action(0, &[title, "baby_kitty_finish"])?.id,
            "baby_kitty_finish"
        );
        kitty_frame(&mut r, false, 1);
        for (ms, id) in [(1000, "baby_kitty_magnet"), (3000, "baby_kitty_photo")] {
            assert_eq!(r.tick(ms, &[title, id, "baby_kitty_depart"])?, None);
            let a = r.action(ms + 800, &[title, id, "baby_kitty_depart"])?;
            assert_eq!((a.id, a.kind), (id, ActionKind::ClickBackdrop));
            assert!(a.y < 60);
        }
        kitty_frame(&mut r, true, 1);
        assert_eq!(
            r.action(5000, &[title, "baby_kitty_album", "baby_kitty_prepare_tab"])?
                .id,
            "baby_kitty_prepare_tab"
        );
        assert_eq!(
            r.action(
                6000,
                &[
                    title,
                    "baby_kitty_depart",
                    "baby_kitty_empty_food",
                    "baby_kitty_empty_bag",
                    "baby_kitty_empty_vehicle"
                ]
            )?
            .id,
            "baby_kitty_depart"
        );
        let a = r.action(
            7000,
            &[
                title,
                "baby_kitty_away",
                "baby_kitty_next",
                "baby_kitty_depart",
            ],
        )?;
        assert_eq!((a.id, a.kind), (title, ActionKind::ClickBackdrop));
        assert!(a.y < 60);
        assert_eq!(r.tick(9500, &[KITTY_ENTRY])?, None);
        assert_eq!(r.tick(305000, &[KITTY_ENTRY])?, None);
        assert_eq!(r.action(310000, &[KITTY_ENTRY])?.id, KITTY_ENTRY);
        Ok(())
    }

    #[test]
    fn kitty_three_houses_require_a_changed_title_after_each_arrow() -> Result<()> {
        let mut r = Rig::default();
        let away = [
            "baby_kitty_title",
            "baby_kitty_away",
            "baby_kitty_next",
            "baby_kitty_finish",
        ];
        kitty_frame(&mut r, true, 1);
        assert_eq!(r.action(0, &away)?.id, "baby_kitty_next");
        assert_eq!(r.tick(1500, &away)?, None);
        kitty_frame(&mut r, true, 2);
        assert_eq!(
            r.action(
                2000,
                &[
                    "baby_kitty_title",
                    "baby_kitty_depart",
                    "baby_kitty_empty_food",
                    "baby_kitty_empty_bag",
                    "baby_kitty_empty_vehicle"
                ]
            )?
            .id,
            "baby_kitty_depart"
        );
        assert_eq!(r.action(3000, &away)?.id, "baby_kitty_next");
        assert_eq!(r.tick(4500, &away)?, None);
        kitty_frame(&mut r, true, 3);
        assert_eq!(r.action(5000, &away)?.kind, ActionKind::ClickBackdrop);
        Ok(())
    }

    #[test]
    fn kitty_departure_requires_three_empty_slots_and_a_lit_normal_tab() -> Result<()> {
        let mut r = Rig::default();
        kitty_frame(&mut r, true, 1);
        let ready = [
            "baby_kitty_title",
            "baby_kitty_depart",
            "baby_kitty_empty_food",
            "baby_kitty_empty_bag",
            "baby_kitty_empty_vehicle",
        ];
        for missing in 2..5 {
            let mut shown = ready.to_vec();
            shown.remove(missing);
            assert_eq!(r.tick(0, &shown)?, None);
        }
        kitty_frame(&mut r, false, 1);
        assert_eq!(r.tick(1000, &ready)?, None);
        Ok(())
    }

    #[test]
    fn kitty_rejections_consume_only_scene_budget_and_require_fresh_confirmation() -> Result<()> {
        let mut r = Rig::default();
        r.rejected(1_000, &[KITTY_ENTRY], KITTY_ENTRY);
        assert!(!r.engine.history.contains_key(KITTY_ENTRY));
        assert_eq!(r.tick(45_999, &[KITTY_ENTRY])?, None);
        r.action(46_000, &[KITTY_ENTRY])?;
        let nest = &[KITTY_ENTRY, "baby_kitty_nest"];
        for at in [46_900, 48_050, 49_200] {
            assert_eq!(r.tick(at - 1, nest)?, None);
            assert_eq!(r.tick(at, nest)?, None);
            assert_eq!(r.tick(at + 249, nest)?, None);
            r.rejected(at + 250, nest, "baby_kitty_nest");
        }
        assert_eq!(r.tick(50_350, nest)?, None);
        assert!(r.engine.pending.is_none());
        assert_eq!(r.tick(60_000, nest)?, None);
        assert_eq!(r.tick(70_000, &["baby_kitty_reward_option"])?, None);
        assert_eq!(r.inputs.0.len(), 1);
        assert_eq!(r.action(350_350, &[KITTY_ENTRY])?.id, KITTY_ENTRY);
        Ok(())
    }

    #[test]
    fn kitty_retries_after_one_rejection_then_follows_the_menu_not_the_nest() -> Result<()> {
        let mut r = Rig::default();
        let nest = &["baby_kitty_nest"];
        r.action(0, &[KITTY_ENTRY])?;
        assert_eq!(r.tick(900, nest)?, None);
        r.rejected(1150, nest, "baby_kitty_nest");
        assert_eq!(r.tick(2050, nest)?, None);
        assert_eq!(r.action(2300, nest)?.id, "baby_kitty_nest");
        assert_eq!(
            r.action(3200, &["baby_kitty_reward_option", "baby_kitty_nest"])?
                .id,
            "baby_kitty_reward_option"
        );
        assert_eq!(r.tick(4100, nest)?, None);
        assert_eq!(r.tick(20_000, &[KITTY_ENTRY])?, None);
        Ok(())
    }

    #[test]
    fn kitty_disabled_owner_blocks_hud_and_failed_entry_backs_off() -> Result<()> {
        let mut r = Rig::default();
        for (daily, home) in [(false, true), (true, false)] {
            r.c.features.auto_daily_tasks = daily;
            r.c.tasks.baby_kitty_home = home;
            assert_eq!(r.tick(0, &[KITTY_ENTRY])?, None);
            assert_eq!(
                r.tick(0, &["baby_kitty_title", "baby_kitty_depart", "upgrade"])?,
                None
            );
        }
        r.c.tasks.baby_kitty_home = true;
        assert_eq!(r.action(1, &[KITTY_ENTRY])?.id, KITTY_ENTRY);
        assert_eq!(r.tick(500, &[KITTY_ENTRY, "upgrade"])?, None);
        assert_eq!(r.tick(1500, &[KITTY_ENTRY, "upgrade"])?, None);
        assert_eq!(r.tick(10001, &[KITTY_ENTRY])?, None);
        assert_eq!(r.tick(20000, &[KITTY_ENTRY])?, None);
        Ok(())
    }
    #[test]
    fn deadlines_follow_observed_controls_and_successful_input() -> Result<()> {
        let mut r = Rig::default();
        r.c.upgrade.mode = UpgradeMode::Click;
        r.c.upgrade.cooldown_ms = 1600;
        r.c.features.auto_upgrade = true;
        r.action(0, &["upgrade"])?;
        let at = |ms| Some(r.start + Duration::from_millis(ms));
        let upgrade_due = at(1600);
        assert_eq!(r.engine.next_wake_at(), upgrade_due);
        assert_eq!(r.tick(500, &["upgrade"])?, None);
        assert_eq!(r.engine.next_wake_at(), upgrade_due);
        assert_eq!(r.tick(600, &[])?, None);
        assert_eq!(r.engine.next_wake_at(), None);
        r.grant();
        r.action(2000, &["event_snail"])?;
        assert_eq!(r.tick(2250, &["event_snail"])?, None);
        assert_eq!(
            r.engine.next_wake_at(),
            Some(r.start + Duration::from_millis(2900))
        );
        r.engine.reset_context();
        assert_eq!(r.engine.next_wake_at(), None);
        Ok(())
    }

    #[test]
    fn local_ocr_fallbacks_require_visual_evidence_and_entitlement() -> Result<()> {
        struct Reader<'a> {
            visible: &'a [&'static str],
            text: &'a str,
            regions: Vec<Rect>,
        }
        impl VisionDetector for Reader<'_> {
            fn detect(
                &mut self,
                _frame: &FrameBuffer,
                id: &'static str,
            ) -> Result<Option<Detection>> {
                Ok(self.visible.contains(&id).then_some(Detection {
                    rect: HIT,
                    requires_ad_free: false,
                }))
            }
            fn recognize_text(
                &mut self,
                _frame: &FrameBuffer,
                roi: Rect,
            ) -> Result<Option<String>> {
                self.regions.push(roi);
                Ok(Some(self.text.to_owned()))
            }
        }
        for (visible, text, pass, region, expected) in [
            (
                &["collect_dishes"][..],
                "邀请好友",
                true,
                None,
                Some("collect_dishes"),
            ),
            (
                &["claim_reward"],
                "要不要看点什么",
                true,
                Some(Title::Reward),
                Some("claim_reward"),
            ),
            (
                &["claim_reward"],
                "要不要看点什么",
                false,
                Some(Title::Reward),
                None,
            ),
            (
                &["jar_claim_reward"],
                "罐子精灵的礼物",
                true,
                Some(Title::Jar),
                Some("jar_claim_reward"),
            ),
            (&["jar_claim_reward"], "", true, Some(Title::Jar), None),
            (
                &["travel_depart_btn"],
                "蓝天旅行社",
                true,
                Some(Title::Travel),
                Some("travel_depart_btn"),
            ),
            (
                &["travel_claim_btn"],
                "其他",
                true,
                Some(Title::Travel),
                None,
            ),
            (
                &[],
                "邀请好友",
                true,
                Some(Title::Invite),
                Some("invite_popup_marker"),
            ),
        ] {
            let mut r = Rig::default();
            r.grant();
            r.c.tasks.travel_agency = true;
            r.c.features.auto_daily_tasks = true;
            r.c.features.auto_popup_recovery = true;
            r.c.privileges.ad_free_pass = pass;
            let mut reader = Reader {
                visible,
                text,
                regions: Vec::new(),
            };
            let a = r
                .engine
                .step(&r.c, &r.frame, &mut reader, &mut r.inputs, r.start)?;
            assert_eq!(a.map(|a| a.id), expected, "{visible:?}");
            assert_eq!(
                reader.regions,
                std::iter::once(Title::CoinBox)
                    .chain(region)
                    .map(|title| title.region(&r.frame))
                    .collect::<Vec<_>>()
            );
            if let Some(action) = a {
                if region == Some(Title::Invite) {
                    backdrop(action);
                } else if region.is_some() {
                    assert_eq!(action.bounds, HIT);
                }
            }
        }
        Ok(())
    }
    fn backdrop(a: Action) {
        assert_eq!(a.kind, ActionKind::ClickBackdrop);
        assert!((15..37).contains(&a.x) && (37..56).contains(&a.y));
        assert!(a.hold_ms.is_none());
        assert_ne!(a.bounds, HIT);
    }

    #[test]
    fn travel_layers_preempt_rows_and_empty_lists_close_for_five_minutes() -> Result<()> {
        let mut r = Rig::default();
        let layers = [
            "travel_reward_popup",
            "travel_select_marker",
            "travel_list_marker",
            "travel_claim_btn",
            "travel_depart_btn",
            "travel_quick_select",
        ];
        assert_eq!(r.tick(0, &layers)?, None);
        assert_eq!(r.action(500, &layers)?.id, "travel_reward_popup");
        assert_eq!(r.action(1000, &layers[1..])?.id, "travel_quick_select");
        assert_eq!(r.action(2000, &layers[2..])?.id, "travel_claim_btn");
        backdrop(r.action(4000, &["travel_list_marker"])?);
        assert_eq!(r.tick(303999, &[TRAVEL_ENTRY])?, None);
        assert_eq!(r.action(304000, &[TRAVEL_ENTRY])?.id, TRAVEL_ENTRY);
        Ok(())
    }

    #[test]
    fn travel_reward_uses_dark_backdrop_and_limits_retries() -> Result<()> {
        let mut r = Rig::default();
        let layer = ["travel_reward_popup"];
        // The sky is bright in this synthetic frame, while the corners remain shaded.
        for y in 230..280 {
            let offset = (y * r.frame.width) as usize;
            r.frame.gray[offset + 196..offset + 260].fill(220);
        }
        assert_eq!(r.tick(0, &layer)?, None);
        assert_eq!(r.tick(499, &layer)?, None);
        for ms in [500, 1700, 2900] {
            backdrop(r.action(ms, &layer)?);
            assert_eq!(r.tick(ms + 1199, &layer)?, None);
        }
        assert_eq!(r.tick(4100, &layer)?, None);
        backdrop(r.action(17_900, &layer)?);
        backdrop(r.action(40_000, &layer)?); // still recoverable beyond PANEL_TTL
        r.engine.reset_context();
        assert_eq!(r.tick(50_000, &layer)?, None);
        assert_eq!(r.tick(85_000, &layer)?, None);
        Ok(())
    }

    #[test]
    fn travel_refreshes_partial_lists_and_caps_failed_departures() -> Result<()> {
        const PARTIAL: &[&str] = &[
            "travel_list_marker",
            "travel_in_progress",
            "travel_refresh_free_btn",
        ];
        const DEPART: &[&str] = &["travel_list_marker", "travel_depart_btn"];
        let mut r = Rig::default();
        assert_eq!(r.action(0, PARTIAL)?.id, "travel_refresh_free_btn");
        backdrop(r.action(2000, PARTIAL)?);
        assert_eq!(r.tick(3000, &[TRAVEL_ENTRY])?, None);
        assert_eq!(r.action(303000, DEPART)?.id, "travel_depart_btn");
        assert_eq!(r.action(305000, DEPART)?.id, "travel_depart_btn");
        backdrop(r.action(307000, DEPART)?);
        Ok(())
    }

    #[test]
    fn travel_session_counts_confirmations_beyond_three_visible_rows() -> Result<()> {
        let mut r = Rig::default();
        r.c.tasks.travel_max_cats = 5;
        let available = [
            "travel_list_marker",
            "travel_in_progress",
            "travel_depart_btn",
        ];
        let confirm = [
            "travel_select_marker",
            "travel_selected_cancel",
            "travel_confirm_btn",
        ];
        let refresh = ["travel_list_marker", "travel_refresh_free_btn"];
        for i in 0..4 {
            let ms = i * 6000;
            assert_eq!(r.action(ms, &available)?.id, "travel_depart_btn");
            assert_eq!(r.action(ms + 1000, &confirm)?.id, "travel_confirm_btn");
            assert_eq!(r.tick(ms + 2000, &confirm)?, None);
            if i < 3 {
                assert_eq!(r.action(ms + 3000, &refresh)?.id, "travel_refresh_free_btn");
            }
        }
        assert_eq!(r.engine.travel_session.min_active_cats, 5);
        backdrop(r.action(24000, &available)?);
        assert_eq!(r.engine.travel_session.min_active_cats, 0);
        Ok(())
    }

    #[test]
    fn travel_observations_survive_rejected_input_but_click_counters_do_not() -> Result<()> {
        let mut r = Rig::default();
        let list = [
            "travel_list_marker",
            "travel_in_progress",
            "travel_refresh_ad_btn",
            "travel_refresh_free_btn",
        ];
        r.grant();
        let mut screen = Screen {
            visible: &list,
            gated: Some("travel_refresh_ad_btn"),
            broken: None,
        };
        let plan = r
            .engine
            .plan(&r.c, &r.frame, &mut screen, r.start, true)?
            .ok_or_else(|| AppError::Input("missing refresh".into()))?;
        assert_eq!(plan.action().id, "travel_refresh_ad_btn");
        assert!(
            r.engine
                .finish_at(plan, Err(AppError::Input("rejected".into())), r.start)
                .is_err()
        );
        assert_eq!(r.engine.travel_session.min_active_cats, 1);
        assert_eq!(r.engine.travel_session.total_refreshes, 0);
        assert_eq!(r.action(1000, &list)?.id, "travel_refresh_ad_btn");
        assert_eq!(r.engine.travel_session.total_refreshes, 1);
        assert_eq!(r.tick(2000, &[])?, None);
        assert_eq!(r.engine.travel_session.total_refreshes, 0);
        assert_eq!(r.engine.travel_session.min_active_cats, 0);
        Ok(())
    }

    #[test]
    fn travel_visit_stops_at_total_refresh_budget() -> Result<()> {
        let mut r = Rig::default();
        r.c.tasks.travel_max_cats = 2;
        let refresh = ["travel_list_marker", "travel_refresh_free_btn"];
        for ms in [0, 6000] {
            assert_eq!(r.action(ms, &refresh)?.id, "travel_refresh_free_btn");
            assert_eq!(
                r.action(ms + 2000, &["travel_list_marker", "travel_depart_btn"])?
                    .id,
                "travel_depart_btn"
            );
            assert_eq!(r.tick(ms + 4000, &["travel_select_marker"])?, None);
        }
        backdrop(r.action(12000, &refresh)?);
        Ok(())
    }

    #[test]
    fn preview_and_share_success_only_dismiss_above_photo() -> Result<()> {
        let mut r = Rig::default();
        assert_eq!(r.action(0, &["camera_mission"])?.id, "camera_mission");
        assert_eq!(r.tick(500, &["upgrade"])?, None);
        assert_eq!(
            r.action(1200, &["camera_shutter", "collect_dishes"])?.id,
            "camera_shutter"
        );
        assert_eq!(r.tick(2400, &["camera_shutter"])?, None);
        for (ms, id) in [(2800, "camera_preview"), (4000, "share_success")] {
            let a = r.action(ms, &[id, "camera_shutter", "upgrade"])?;
            backdrop(a);
            assert_eq!(a.id, id);
        }
        Ok(())
    }
    #[test]
    fn independent_task_claims_then_switch_once_then_close() -> Result<()> {
        let mut r = Rig::default();
        assert_eq!(r.action(0, &["daily_mission"])?.id, "daily_mission");
        for ms in [1100, 2200] {
            assert_eq!(
                r.action(ms, &["task_marker", "task_claim", "achievement_tab"])?
                    .id,
                "task_claim"
            );
        }
        assert_eq!(
            r.action(3300, &["task_marker", "achievement_tab"])?.id,
            "achievement_tab"
        );
        assert_eq!(r.tick(3500, &["task_marker", "achievement_tab"])?, None);
        assert_eq!(
            r.action(4300, &["achievement_marker", "task_marker", "task_claim"])?
                .id,
            "task_claim"
        );
        backdrop(r.action(
            5600,
            &["achievement_marker", "achievement_tab", "daily_mission"],
        )?);
        r.c.tasks.daily_mission = false;
        assert_eq!(
            r.action(7000, &["task_marker", "task_claim", "achievement_tab"])?
                .id,
            "achievement_tab"
        );
        r.c.tasks.achievement = false;
        backdrop(r.action(8500, &["task_marker", "task_claim", "achievement_tab"])?);
        assert_eq!(r.tick(10000, &["daily_mission"])?, None);
        Ok(())
    }
    impl Rig {
        fn plan(&mut self, ms: u64, visible: &[&'static str]) -> Result<PlannedAction> {
            self.engine
                .plan(
                    &self.c,
                    &self.frame,
                    &mut Screen {
                        visible,
                        gated: None,
                        broken: None,
                    },
                    self.start + Duration::from_millis(ms),
                    true,
                )?
                .ok_or_else(|| AppError::Input(format!("expected a plan for {visible:?}")))
        }
    }

    #[test]
    fn drag_regrabs_after_full_limit_or_interruption_and_stops_after_three() -> Result<()> {
        let mut r = Rig::default();
        r.frame.rgba = vec![255; r.frame.gray.len() * 4];
        for y in 390..402 {
            for x in 240..270 {
                r.frame.rgba[(y * 522 + x) * 4..][..3].fill(120);
            }
        }
        let drag = &["cat_play_drag_marker", "upgrade"];
        for (attempt, start) in [0, 16_000, 32_000].into_iter().enumerate() {
            let plan = r.plan(start, drag)?;
            assert!(matches!(
                plan.action().kind,
                ActionKind::DragOscillate { .. }
            ));
            let release = start + 15_000;
            let interrupted = attempt == 1;
            let result = if interrupted {
                Err(AppError::Input("pointer moved".into()))
            } else {
                Ok(())
            };
            assert_eq!(
                r.engine
                    .finish_at(plan, result, r.start + Duration::from_millis(release))
                    .is_err(),
                interrupted
            );
            assert!(r.tick(release + 200, drag)?.is_none());
        }
        assert!(r.tick(49_000, drag)?.is_none());
        assert!(
            r.engine
                .panel
                .is_some_and(|p| p.actions == 3 && p.warned_drag)
        );
        assert_eq!(
            r.action(50_000, &["cat_feed_marker", "cat_feed_normal"])?
                .id,
            "cat_feed_normal"
        );
        r.engine.reset_context();
        r.action(51_000, drag)?;
        assert!(r.tick(96_000, drag)?.is_none());
        assert!(
            r.engine
                .panel
                .is_some_and(|p| p.actions == 1 && p.warned_drag)
        );
        Ok(())
    }

    #[test]
    fn newly_appeared_snail_sidebar_is_rechecked_before_clicking() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        assert!(r.tick(0, &[])?.is_none());
        assert!(r.tick(1000, &["event_snail", "upgrade"])?.is_none());
        assert_eq!(
            r.engine.next_wake_at(),
            Some(r.start + Duration::from_millis(1180))
        );
        assert_eq!(r.action(1180, &["upgrade"])?.id, "upgrade");
        assert!(r.tick(1800, &["event_snail"])?.is_none());
        assert_eq!(r.action(1980, &["event_snail"])?.id, "event_snail");
        Ok(())
    }

    #[test]
    fn both_upgrades_use_adaptive_hold_or_one_click_and_release_time() -> Result<()> {
        for (visible, target) in [
            (&["upgrade"][..], "upgrade"),
            (
                &["recipe_marker", "recipe_upgrade_btn"][..],
                "recipe_upgrade_btn",
            ),
        ] {
            for mode in [UpgradeMode::LongPress, UpgradeMode::Click] {
                let mut r = Rig::default();
                r.c.upgrade.mode = mode;
                let plan = r.plan(0, visible)?;
                let a = plan.action();
                let adaptive = mode == UpgradeMode::LongPress;
                assert_eq!(
                    (a.id, a.kind, a.hold_ms),
                    (
                        target,
                        if adaptive {
                            ActionKind::HoldUntilGone
                        } else {
                            ActionKind::Click
                        },
                        None
                    )
                );
                let released = r.start + Duration::from_secs(45);
                assert_eq!(r.engine.finish_at(plan, Ok(()), released)?, Some(a));
                if adaptive {
                    assert_eq!(r.tick(45001, visible)?, None);
                    if target == "recipe_upgrade_btn" {
                        backdrop(r.action(45002, &["recipe_marker"])?);
                    } else {
                        assert_eq!(r.engine.history.get(target), Some(&released));
                        assert_eq!(
                            r.action(45000 + r.c.upgrade.cooldown_ms, visible)?.id,
                            target
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn plan_stages_only_one_delta_and_rejected_input_keeps_committed_state() -> Result<()> {
        let mut r = Rig::default();
        assert_eq!(
            r.action(0, &["task_marker", "task_claim"])?.id,
            "task_claim"
        );
        let before = r.engine.panel;
        let tab = ["task_marker", "achievement_tab"];
        let plan = r.plan(2000, &tab)?;
        assert_eq!(plan.action().id, "achievement_tab");
        assert_eq!(r.engine.panel, before);
        assert!(r.plan(2000, &tab).is_err());
        assert!(
            r.engine
                .finish(plan, Err(AppError::Input("cancelled".into())))
                .is_err()
        );
        assert_eq!(r.engine.panel, before);
        let hud = r.plan(2001, &["camera_mission"])?;
        assert!(
            r.engine
                .finish(hud, Err(AppError::Input("cancelled".into())))
                .is_err()
        );
        assert!(r.engine.history.is_empty());
        assert!(r.engine.pending.is_none());
        assert_eq!(r.engine.panel, before);
        let plan = r.plan(2002, &tab)?;
        assert_eq!(
            r.engine.finish(plan, Ok(()))?.map(|a| a.id),
            Some("achievement_tab")
        );
        assert!(r.engine.panel.is_some_and(|p| p.actions == 2 && p.switched));
        let stale = r.plan(3000, &["camera_mission"])?;
        r.engine.reset_context();
        let next = r.plan(3000, &["upgrade"])?;
        assert!(r.engine.finish(stale, Ok(())).is_err());
        assert_eq!(
            r.engine.finish(next, Ok(()))?.map(|a| a.id),
            Some("upgrade")
        );
        Ok(())
    }

    #[test]
    fn priority_rewards_take_over_pending_and_outrank_recovery_work_and_hud() -> Result<()> {
        for (marker, button) in [
            ("offline_reward_marker", "claim_reward"),
            ("jar_reward_marker", "claim_reward"),
            ("jar_reward_marker", "jar_claim_reward"),
        ] {
            let mut r = Rig::default();
            r.grant();
            assert_eq!(r.action(0, &["butterfly"])?.id, "butterfly");
            let scene = [
                marker,
                button,
                "store_marker",
                "settings_marker",
                "event_popup_marker",
                "task_marker",
                "task_claim",
                "recipe_marker",
                "recipe_upgrade_btn",
                "upgrade",
            ];
            r.rejected(900, &scene, button);
            assert!(
                r.engine.pending.is_none(),
                "rejected reward must not revive an entity tap"
            );
            assert_eq!(r.action(900, &scene)?.id, button);
            assert!(r.engine.pending.is_none());
            r.c.privileges.ad_free_pass = false;
            r.engine.reset_context();
            if marker == "offline_reward_marker" {
                backdrop(r.action(1000, &scene)?);
            } else {
                assert_eq!(
                    r.action(1000, &[marker, button, "hot_air_balloon"])?.id,
                    "hot_air_balloon"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn priority_does_not_bypass_exclusive_surfaces_or_authorize_another_owner() -> Result<()> {
        for marker in ["offline_reward_marker", "jar_reward_marker"] {
            for (barrier, action) in [
                ("cat_play_marker", None),
                ("cat_feed_marker", None),
                ("ad_marker", None),
                ("share_success", Some("share_success")),
                ("camera_preview", Some("camera_preview")),
            ] {
                let mut r = Rig::default();
                r.c.random_events.cat_play = false;
                r.grant();
                let out = r.tick(0, &[barrier, marker, "claim_reward", "upgrade"])?;
                assert_eq!(out.map(|a| a.id), action, "{barrier} / {marker}");
                if let Some(a) = out {
                    backdrop(a);
                }
            }
        }
        for high in ["offline_reward_marker", "jar_reward_marker"] {
            for low in [
                "frog_reward_marker",
                "butterfly_reward_marker",
                "snail_reward_marker",
            ] {
                let mut r = Rig::default();
                r.grant();
                let both = [high, low, "claim_reward", "upgrade"];
                let a = r.action(0, &both)?;
                assert_eq!((a.kind, a.id), (ActionKind::Click, "claim_reward"));
                // Disable the lower owner to prove that the selected authorization
                // belongs to the high-priority event, not to the incidental marker.
                r.c.random_events.frog_prince = false;
                r.c.random_events.butterfly = false;
                r.c.random_events.event_snail = false;
                assert_eq!(r.action(12_000, &both)?.id, "claim_reward");
            }
        }
        let mut gated = Rig::default();
        gated.c.features.auto_upgrade = true;
        assert_eq!(
            gated.tick(
                0,
                &[
                    "jar_reward_marker",
                    "frog_reward_marker",
                    "claim_reward",
                    "upgrade"
                ]
            )?,
            None
        );
        let mut r = Rig::default();
        r.grant();
        assert_eq!(
            r.tick(0, &["offline_reward_marker", "jar_claim_reward"])?,
            None
        );
        Ok(())
    }

    #[test]
    fn saturated_closes_probe_slowly_without_reopening_work_or_bypassing_guards() -> Result<()> {
        let mut r = Rig::default();
        let marker = &["recipe_marker"];
        for ms in [0, 1200, 2400] {
            backdrop(r.action(ms, marker)?);
        }
        assert_eq!(r.engine.take_diagnostic_notices(), ["关闭重试上限"]);
        assert_eq!(
            r.engine.next_wake_at(),
            Some(r.start + Duration::from_millis(17_400))
        );
        let busy = &["recipe_marker", "recipe_upgrade_btn", "upgrade"];
        assert_eq!(r.tick(17_399, busy)?, None);
        r.frame.gray.fill(255);
        assert_eq!(r.tick(17_400, busy)?, None);
        r.frame.gray.fill(90);
        r.rejected(17_401, busy, "recipe_marker");
        backdrop(r.action(17_402, busy)?);
        assert!(r.engine.take_diagnostic_notices().is_empty());
        assert_eq!(r.tick(32_401, busy)?, None);
        backdrop(r.action(32_402, busy)?);
        assert_eq!(r.action(32_403, &["upgrade"])?.id, "upgrade");
        backdrop(r.action(32_404, marker)?);
        Ok(())
    }

    #[test]
    fn mail_closes_when_empty_recipe_until_gray() -> Result<()> {
        let mut r = Rig::default();
        assert_eq!(r.action(0, &["mail_banner"])?.id, "mail_banner");
        assert_eq!(
            r.action(1000, &["mail_marker", "mail_claim_all"])?.id,
            "mail_claim_all"
        );
        backdrop(r.action(1001, &["mail_marker"])?);
        assert_eq!(r.action(3600, &["recipe_book"])?.id, "recipe_book");
        let up = r.action(4800, &["recipe_marker", "recipe_upgrade_btn"])?;
        assert_eq!(up.id, "recipe_upgrade_btn");
        assert_eq!(up.kind, ActionKind::HoldUntilGone);
        assert_eq!(up.hold_ms, None);
        r.c.upgrade.mode = UpgradeMode::Click;
        assert!(
            r.action(6000, &["recipe_marker", "recipe_upgrade_btn"])?
                .hold_ms
                .is_none()
        );
        backdrop(r.action(7400, &["recipe_marker", "upgrade"])?);
        r.c.tasks.mail_or_gift = false;
        r.c.features.auto_recipe_upgrade = false;
        assert_eq!(r.tick(25000, &["mail_banner", "recipe_book"])?, None);
        backdrop(r.action(26000, &["mail_marker", "mail_claim_all"])?);
        Ok(())
    }
    #[test]
    fn only_butterfly_can_guess_before_independent_sidebar_backoff() -> Result<()> {
        for entry in ["frog_prince", "butterfly", "event_snail"] {
            let mut r = Rig::default();
            r.grant();
            assert_eq!(r.action(0, &[entry])?.id, entry);
            assert_eq!(r.tick(899, &[entry])?, None);
            assert_eq!(r.tick(900, &[])?, None);
            if entry != "butterfly" {
                assert_eq!(r.tick(901, &[entry, "upgrade"])?, None);
            } else {
                // Rejected fallback input consumes neither budget nor time.
                r.rejected(900, &[entry], "event_center");
                let guess = r.action(901, &[entry])?;
                assert_eq!(guess.id, "event_center");
                assert_eq!(guess.bounds.y, 418);
            }
            let failure_ms = if entry == "butterfly" { 1801 } else { 1800 };
            assert_eq!(r.tick(failure_ms - 1, &[entry])?, None);
            r.rejected(failure_ms, &[entry, "collect_dishes"], "collect_dishes");
            assert!(r.engine.pending.is_none());
            assert_eq!(
                r.action(failure_ms, &[entry, "collect_dishes"])?.id,
                "collect_dishes"
            );
            assert_eq!(r.tick(failure_ms + 10_000, &[entry])?, None);
            assert_eq!(r.tick(failure_ms + 44_999, &[entry])?, None);
            assert_eq!(r.action(failure_ms + 45_000, &[entry])?.id, entry);
        }
        Ok(())
    }

    #[test]
    fn recognized_scene_attempts_retry_after_input_rejection_and_stop_after_three() -> Result<()> {
        for (entry, entity) in [
            ("frog_prince", "frog_entity"),
            ("butterfly", "butterfly_entity"),
            ("event_snail", "snail_entity"),
        ] {
            let mut r = Rig::default();
            r.grant();
            r.action(0, &[entry])?;
            let screen = [entry, entity];
            let mut ms = 900;
            for attempt in 0..3 {
                if entry == "frog_prince" {
                    assert_eq!(r.tick(ms, &screen)?, None);
                    ms += 250;
                }
                if attempt == 0 {
                    r.rejected(ms, &screen, entity);
                }
                assert_eq!(r.action(ms, &screen)?.bounds, ENTITY_HIT);
                assert_eq!(r.tick(ms + 899, &screen)?, None);
                ms += 900;
            }
            assert_eq!(r.action(ms, &[entry, entity, "upgrade"])?.id, "upgrade");
            assert_eq!(r.tick(ms + 44_999, &screen)?, None);
            assert_eq!(r.action(ms + 45_000, &screen)?.id, entry);
        }
        Ok(())
    }

    #[test]
    fn sidebar_ttl_and_claim_completion_have_independent_exact_deadlines() -> Result<()> {
        for (entry, marker, other_marker) in [
            ("frog_prince", "frog_reward_marker", "snail_reward_marker"),
            ("butterfly", "butterfly_reward_marker", "frog_reward_marker"),
            (
                "event_snail",
                "snail_reward_marker",
                "butterfly_reward_marker",
            ),
        ] {
            // A foreign title at the exact timeout may authorize its own button only.
            for rejected in [false, true] {
                let mut r = Rig::default();
                r.grant();
                r.action(0, &[entry])?;
                assert_eq!(r.tick(9999, &[])?, None);
                let other = [other_marker, "claim_reward"];
                if rejected {
                    r.rejected(10_000, &other, "claim_reward");
                } else {
                    assert_eq!(r.action(10_000, &other)?.id, "claim_reward");
                }
                assert!(r.engine.pending.is_none());
                assert_eq!(r.tick(54_999, &[entry])?, None);
                assert_eq!(r.action(55_000, &[entry])?.id, entry);
            }
            // Claim rejection cannot revive a scene tap. Cooldown starts only when
            // a real submission succeeds, even when the popup arrived on the TTL tick.
            let mut r = Rig::default();
            r.grant();
            r.action(0, &[entry])?;
            r.rejected(10_000, &[marker, "claim_reward"], "claim_reward");
            assert!(r.engine.pending.is_none());
            assert_eq!(r.engine.history.get(entry), Some(&r.start));
            assert!(!r.engine.sidebar_reopen_at.contains_key(entry));
            let plan = r.plan(10_001, &[marker, "claim_reward"])?;
            let finished = r.start + Duration::from_millis(10_500);
            assert_eq!(
                r.engine.finish_at(plan, Ok(()), finished)?.map(|a| a.id),
                Some("claim_reward")
            );
            assert_eq!(r.tick(20_499, &[entry])?, None);
            assert_eq!(r.action(20_500, &[entry])?.id, entry);
        }
        Ok(())
    }

    #[test]
    fn claim_probe_error_cannot_restore_scene_after_confirmed_popup() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        r.action(0, &["butterfly"])?;
        let result = r.engine.plan(
            &r.c,
            &r.frame,
            &mut Screen {
                visible: &["butterfly_reward_marker"],
                gated: None,
                broken: Some("claim_reward"),
            },
            r.start + CAMERA_PAN_SETTLE,
            true,
        );
        assert!(result.is_err());
        assert!(r.engine.pending.is_none());
        assert_eq!(r.action(901, &["collect_dishes"])?.id, "collect_dishes");
        Ok(())
    }

    #[test]
    fn frog_misses_after_a_tap_do_not_consume_taps_or_extend_the_follow_deadline() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        let hud = &["frog_prince"];
        let frog = &["frog_prince", "frog_entity"];
        r.action(0, hud)?;
        assert_eq!(r.tick(900, frog)?, None);
        assert_eq!(r.tick(1149, frog)?, None);
        assert_eq!(r.action(1150, frog)?.id, "frog_entity");
        assert_eq!(r.tick(2050, hud)?, None);
        assert_eq!(r.tick(3100, frog)?, None);
        assert_eq!(r.tick(3350, hud)?, None);
        assert_eq!(r.tick(4000, frog)?, None);
        assert_eq!(r.action(4250, frog)?.id, "frog_entity");
        assert_eq!(r.tick(9999, hud)?, None);
        assert_eq!(r.tick(10_000, frog)?, None);
        assert_eq!(r.tick(54_999, hud)?, None);
        assert_eq!(r.action(55_000, hud)?.id, "frog_prince");
        Ok(())
    }

    #[test]
    fn reward_after_final_attempt_can_preempt_failure_while_button_fades_in() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        r.action(0, &["frog_prince"])?;
        for ms in [1150, 2300, 3450] {
            assert_eq!(r.tick(ms - 250, &["frog_prince", "frog_entity"])?, None);
            assert_eq!(
                r.action(ms, &["frog_prince", "frog_entity"])?.id,
                "frog_entity"
            );
        }
        assert_eq!(r.tick(4350, &["frog_reward_marker", "frog_entity"])?, None);
        assert!(r.engine.pending.is_none());
        assert!(!r.engine.sidebar_reopen_at.contains_key("frog_prince"));
        assert_eq!(
            r.action(4351, &["frog_reward_marker", "claim_reward"])?.id,
            "claim_reward"
        );
        assert_eq!(r.tick(14_350, &["frog_prince"])?, None);
        assert_eq!(r.action(14_351, &["frog_prince"])?.id, "frog_prince");
        Ok(())
    }

    #[test]
    fn scene_body_bounds_must_fit_entirely_in_half_open_gameplay_area() -> Result<()> {
        let scene = safe_scene(540, 955).ok_or_else(|| AppError::Config("missing scene".into()))?;
        let corner = Rect {
            x: scene.x + scene.width - 1,
            y: scene.y + scene.height - 1,
            width: 1,
            height: 1,
        };
        assert!(encloses(scene, scene));
        assert!(encloses(scene, corner));
        for outside in [
            Rect { width: 2, ..corner },
            Rect {
                height: 2,
                ..corner
            },
            Rect {
                y: scene.y - 1,
                ..corner
            },
            Rect {
                x: scene.x - 1,
                ..corner
            },
            Rect {
                width: u32::MAX,
                ..corner
            },
            Rect {
                height: 0,
                ..corner
            },
        ] {
            assert!(!encloses(scene, outside));
        }
        Ok(())
    }

    #[test]
    fn late_confirmed_reward_clears_only_its_own_backoff_on_success() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        r.action(0, &["frog_prince"])?;
        assert_eq!(
            r.action(10_000, &["butterfly", "frog_prince"])?.id,
            "butterfly"
        );
        assert_eq!(r.tick(20_000, &[])?, None);
        let popup = ["frog_reward_marker", "claim_reward"];
        r.rejected(21_000, &popup, "claim_reward");
        assert_eq!(r.tick(21_001, &["frog_prince"])?, None);
        assert_eq!(r.action(22_000, &popup)?.id, "claim_reward");
        assert_eq!(r.tick(31_999, &["frog_prince", "butterfly"])?, None);
        assert_eq!(
            r.action(32_000, &["frog_prince", "butterfly"])?.id,
            "frog_prince"
        );
        r.engine.reset_context();
        assert_eq!(r.tick(64_999, &["butterfly"])?, None);
        assert_eq!(r.action(65_000, &["butterfly"])?.id, "butterfly");
        Ok(())
    }

    #[test]
    fn reward_claim_requires_pass_and_matching_enabled_event() -> Result<()> {
        for (marker, entry) in REWARDS.into_iter().filter(|(_, e)| *e != "jar_fairy") {
            let mut r = Rig::default();
            r.grant();
            r.c.privileges.ad_free_pass = false;
            let visible = [marker, "claim_reward", "upgrade"];
            backdrop(r.action(0, &visible)?);
            r.c.privileges.ad_free_pass = true;
            r.engine.reset_context();
            let a = r.action(2000, &visible)?;
            assert_eq!(
                (a.id, a.kind, a.bounds),
                ("claim_reward", ActionKind::Click, HIT)
            );
            assert_eq!(r.tick(3499, &visible)?, None);
            assert_eq!(r.action(3500, &visible)?.id, "claim_reward");
            r.engine.reset_context();
            match entry {
                "frog_prince" => r.c.random_events.frog_prince = false,
                "fairy_bottle" => r.c.map_events.fairy_bottle = false,
                "butterfly" => r.c.random_events.butterfly = false,
                "event_snail" => r.c.random_events.event_snail = false,
                _ => r.c.random_events.offline_reward = false,
            }
            backdrop(r.action(5000, &visible)?);
        }
        Ok(())
    }
    #[test]
    fn reward_grace_retry_and_final_settle_count_only_submitted_actions() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        let marker = ["snail_reward_marker", "upgrade"];
        let ready = ["snail_reward_marker", "claim_reward", "upgrade"];
        assert_eq!(r.tick(0, &marker)?, None);
        assert_eq!(r.tick(1499, &marker)?, None);
        for ms in [1500, 3000, 4500] {
            r.rejected(ms, &ready, "claim_reward");
            assert_eq!(r.action(ms, &ready)?.id, "claim_reward");
            assert_eq!(r.tick(ms + 1, &marker)?, None);
            assert_eq!(r.tick(ms + 1499, &ready)?, None);
        }
        backdrop(r.action(6000, &ready)?);
        r.engine.reset_context();
        assert_eq!(r.tick(7000, &marker)?, None);
        backdrop(r.action(8500, &marker)?);
        // No grace for an unentitled owner, even when the button is absent.
        r.engine.reset_context();
        r.c.privileges.ad_free_pass = false;
        backdrop(r.action(9000, &marker)?);
        r.engine.reset_context();
        r.grant();
        assert_eq!(r.action(10000, &ready)?.id, "claim_reward");
        r.c.features.auto_random_events = false;
        backdrop(r.action(10001, &ready)?);
        Ok(())
    }

    #[test]
    fn cat_pages_are_exclusive_and_never_substitute_an_ad_for_free_food() -> Result<()> {
        let mut r = Rig::default();
        r.c.random_events.cat_play = false;
        let feed = [
            "cat_feed_marker",
            "cat_feed_x2",
            "cat_feed_normal",
            "upgrade",
            "claim_reward",
        ];
        assert_eq!(
            r.tick(
                0,
                &[
                    "cat_play_marker",
                    "cat_feed_marker",
                    "upgrade",
                    "cat_feed_normal"
                ]
            )?,
            None
        );
        assert_eq!(
            r.tick(100, &["cat_feed_marker", "cat_feed_x2", "upgrade"])?,
            None
        );
        r.c.random_events.cat_feed = false;
        assert_eq!(r.tick(200, &feed)?, None);
        r.c.random_events.cat_feed = true;
        r.c.features.auto_random_events = false;
        assert_eq!(r.tick(300, &feed)?, None);
        r.c.features.auto_random_events = true;
        r.rejected(400, &feed, "cat_feed_normal");
        assert_eq!(r.action(401, &feed)?.id, "cat_feed_normal");
        r.grant();
        assert_eq!(r.tick(1900, &feed)?, None);
        assert_eq!(r.action(1901, &feed)?.id, "cat_feed_x2");
        assert_eq!(r.action(3401, &feed)?.id, "cat_feed_x2");
        assert_eq!(r.tick(5000, &feed)?, None);
        assert_eq!(r.tick(50000, &feed)?, None);
        Ok(())
    }

    #[test]
    fn floating_targets_require_the_whole_action_box_inside_both_rails() -> Result<()> {
        struct Floating(&'static str, Rect);
        impl VisionDetector for Floating {
            fn detect(&mut self, _: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
                Ok((self.0 == id).then_some(Detection {
                    rect: self.1,
                    requires_ad_free: false,
                }))
            }
        }
        for id in ["hot_air_balloon", "recipe_bubble"] {
            let mut r = Rig::default();
            // At width 522 the complete allowed interval is [74,448).
            for (x, ok) in [
                (14, false),
                (73, false),
                (74, true),
                (428, true),
                (429, false),
                (480, false),
            ] {
                let rect = Rect {
                    x,
                    y: 55,
                    width: 20,
                    height: 10,
                };
                let action = AutomationEngine::new().step(
                    &r.c,
                    &r.frame,
                    &mut Floating(id, rect),
                    &mut r.inputs,
                    r.start,
                )?;
                assert_eq!(action.map(|a| a.bounds), ok.then_some(rect), "{id} at {x}");
            }
        }
        Ok(())
    }
    #[test]
    fn missing_toy_banner_does_not_authorize_unknown_drag_screen() -> Result<()> {
        let mut r = Rig::default();
        r.c.random_events.cat_play = false;
        r.grant();
        assert_eq!(r.tick(0, &["cat_play_marker", "upgrade"])?, None);
        assert_eq!(
            r.tick(60_000, &["upgrade", "claim_reward", "cat_feed_x2"])?,
            None
        );
        assert_eq!(
            r.action(60_100, &["cat_feed_marker", "cat_feed_x2"])?.id,
            "cat_feed_x2"
        );
        assert_eq!(r.tick(70_000, &["cat_play_marker"])?, None);
        r.engine.reset_context();
        assert_eq!(r.action(71_000, &["upgrade"])?.id, "upgrade");
        Ok(())
    }
    struct Notices<'a> {
        ids: &'a [&'static str],
        seen: Vec<String>,
    }
    impl VisionDetector for Notices<'_> {
        fn notice(&mut self, message: &str) {
            self.seen.push(message.to_owned());
        }
        fn detect(&mut self, _: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
            Ok(self.ids.contains(&id).then_some(Detection {
                rect: HIT,
                requires_ad_free: false,
            }))
        }
    }
    #[test]
    fn orphan_work_buttons_veto_input_and_rearm_after_resolution_or_departure() -> Result<()> {
        for (parent, child) in [
            ("recipe_marker", "recipe_upgrade_btn"),
            ("task_marker", "task_claim"),
            ("achievement_marker", "task_claim"),
            ("mail_marker", "mail_claim_all"),
        ] {
            let mut r = Rig::default();
            r.grant();
            assert_eq!(r.action(0, &["frog_prince"])?.id, "frog_prince");
            let orphan: &[&str] = &[child, "upgrade", "frog_entity"];
            let owned: &[&str] = &[parent, child, "upgrade"];
            for (ms, ids, expected_action, should_notify) in [
                (900, orphan, None, true), // Veto even a pending entity follow-up.
                (901, orphan, None, false),
                (902, owned, Some(child), false),
                (903, orphan, None, true), // Missing again after a verified owner.
                (904, owned, None, false), // Dropout did not reset the panel cooldown.
                (3000, owned, Some(child), false),
                (3001, orphan, None, true),
                (3002, &["upgrade"], Some("upgrade"), false), // Usual HUD resumes.
                (3003, orphan, None, true),
            ] {
                let mut d = Notices {
                    ids,
                    seen: Vec::new(),
                };
                let count = r.inputs.0.len();
                let action = r.engine.step(
                    &r.c,
                    &r.frame,
                    &mut d,
                    &mut r.inputs,
                    r.start + Duration::from_millis(ms),
                )?;
                assert_eq!(action.map(|a| a.id), expected_action, "{parent} at {ms}");
                assert_eq!(r.inputs.0.len() - count, usize::from(action.is_some()));
                assert_eq!(d.seen.len(), usize::from(should_notify), "{parent} at {ms}");
                if let Some(message) = d.seen.first() {
                    assert!(
                        [child, parent, "522×930"]
                            .iter()
                            .all(|text| message.contains(text)),
                        "{message}"
                    );
                }
            }
        }
        Ok(())
    }
    #[test]
    fn episode_notices_include_canvas_and_rearm_only_after_leaving() -> Result<()> {
        let mut r = Rig::default();
        r.c.random_events.cat_play = false;
        r.grant();
        let mut d = Notices {
            ids: &[],
            seen: Vec::new(),
        };
        let play: &[&str] = &["cat_play_marker", "upgrade"];
        let marker: &[&str] = &["frog_reward_marker"];
        let claim: &[&str] = &["claim_reward"];
        let both: &[&str] = &["frog_reward_marker", "claim_reward"];
        for ids in [
            play,
            play,
            &["upgrade", "collect_dishes"], // unknown drag page stays inert
            &["cat_feed_marker"],           // verified transition clears the manual handoff
            marker,
            both,
            marker,
            claim,
            marker,
            claim,
            &[],
            claim,
            play,
        ] {
            d.ids = ids;
            r.engine
                .step(&r.c, &r.frame, &mut d, &mut r.inputs, r.start)?;
        }
        assert_eq!(d.seen.len(), 5);
        for (notice, text) in d.seen.iter().zip([
            "请手动完成",
            "frog_reward_marker",
            "未命中奖励归属",
            "未命中奖励归属",
            "请手动完成",
        ]) {
            assert!(
                notice.contains("522×930") && notice.contains(text),
                "{notice}"
            );
        }
        assert_eq!(r.inputs.0.len(), 1);
        Ok(())
    }
    #[test]
    fn jar_offer_is_not_a_modal_never_backdrop_over_balloon() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        r.c.privileges.ad_free_pass = false;
        let hud = [
            "claim_reward",
            "jar_fairy",
            "jar_reward_marker",
            "hot_air_balloon",
        ];
        let a = r.action(0, &hud)?;
        assert_eq!(a.id, "hot_air_balloon");
        assert!(matches!(a.kind, ActionKind::Burst(3..=5)));
        assert_eq!(a.bounds, HIT);
        assert_eq!(r.tick(100, &hud)?, None);
        r.c.privileges.ad_free_pass = true;
        r.c.random_events.jar_fairy = false;
        assert_eq!(r.tick(200, &hud)?, None);
        r.c.random_events.jar_fairy = true;
        assert_eq!(r.action(300, &hud)?.id, "claim_reward");
        assert_eq!(r.tick(400, &hud)?, None);
        assert_eq!(r.tick(13000, &["jar_reward_marker"])?, None);
        assert_eq!(r.tick(14000, &["jar_fairy", "claim_reward"])?, None);
        Ok(())
    }
    #[test]
    fn modal_preempts_center_reset_expires_authorization() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &["frog_prince"])?.id, "frog_prince");
        assert_eq!(
            r.action(900, &["frog_prince", "frog_reward_marker", "claim_reward"])?
                .id,
            "claim_reward"
        );
        assert_eq!(r.action(2000, &["collect_dishes"])?.id, "collect_dishes");
        assert_eq!(r.action(3000, &["butterfly"])?.id, "butterfly");
        r.engine.reset_context();
        assert!(
            r.tick(4200, &["collect_dishes"])?
                .is_some_and(|a| a.id == "collect_dishes")
        );
        assert_eq!(r.action(5200, &["double_reward"])?.id, "double_reward");
        assert_eq!(r.action(6400, &["claim_reward"])?.id, "claim_reward");
        Ok(())
    }
    #[test]
    fn known_recovery_blocks_hud_even_in_cooldown_or_after_retry_cap() -> Result<()> {
        let mut r = Rig::default();
        for marker in ["store_marker", "settings_marker", "event_popup_marker"] {
            let visible = [marker, "hot_air_balloon", "task_claim"];
            for ms in [0, 1300, 2600] {
                backdrop(r.action(ms, &visible)?);
                assert_eq!(r.tick(ms, &visible)?, None);
            }
            assert_eq!(r.tick(17_599, &visible)?, None);
            backdrop(r.action(17_600, &visible)?);
            backdrop(r.action(60_000, &visible)?);
        }
        r.c.features.auto_popup_recovery = false;
        assert_eq!(r.tick(61000, &["store_marker", "upgrade"])?, None);
        Ok(())
    }
    #[test]
    fn legacy_x_errors_and_manifest_gates_fail_closed() -> Result<()> {
        let mut r = Rig::default();
        let ids = ["ad_marker", "ad_close", "hot_air_balloon"];
        assert_eq!(r.tick(0, &["ad_marker", "hot_air_balloon"])?, None);
        assert_eq!(r.action(100, &ids)?.id, "ad_close");
        assert_eq!(r.tick(200, &ids)?, None);
        for (gated, broken) in [(Some("recipe_bubble"), None), (None, Some("ad_marker"))] {
            let res = r.engine.step(
                &r.c,
                &r.frame,
                &mut Screen {
                    visible: &["recipe_bubble"],
                    gated,
                    broken,
                },
                &mut r.inputs,
                r.start + Duration::from_secs(1),
            );
            if broken.is_some() {
                assert!(res.is_err());
            } else {
                assert!(res?.is_none());
            }
        }
        assert_eq!(r.inputs.0.len(), 1);
        Ok(())
    }
    #[test]
    fn dish_price_anywhere_targets_first_slot_in_game_coordinates() -> Result<()> {
        // Hand-checked interiors in raw client pixels for client2/5, client28 and
        // the 540px HUD. The mock price is well outside every first-slot target.
        for (w, h, left, top, right, bottom) in [
            (521, 926, 35, 931, 54, 954),
            (522, 930, 33, 932, 55, 956),
            (540, 955, 34, 953, 57, 984),
        ] {
            let mut r = Rig::default();
            r.frame.width = w;
            r.frame.height = h;
            r.rejected(0, &["collect_dishes"], "collect_dishes");
            let a = r.action(1, &["collect_dishes"])?;
            assert_eq!(
                (a.id, a.kind, a.hold_ms),
                ("collect_dishes", ActionKind::RapidTap, None)
            );
            let b = a.bounds;
            assert!(b.contains(a.x, a.y));
            assert!(b.x >= left && b.y + 55 >= top);
            assert!(b.x + b.width <= right && b.y + b.height + 55 <= bottom);
            assert!(!HIT.contains(a.x, a.y));
            assert_eq!(r.tick(2, &["collect_dishes"])?, None);
        }
        Ok(())
    }

    #[test]
    fn offline_entry_preempts_sidebar_waits_for_owner_and_retries_rejected_input() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &["frog_prince"])?.id, "frog_prince");
        r.rejected(920, &HUD, OFFLINE_ENTRY);
        assert!(r.engine.pending.is_none());
        let entry = r.action(921, &HUD)?;
        assert_eq!(
            (entry.id, entry.kind, entry.bounds),
            (OFFLINE_ENTRY, ActionKind::Click, HIT)
        );
        assert_eq!(r.tick(1000, &["claim_reward", "upgrade"])?, None);
        assert_eq!(r.tick(2000, &HUD)?, None);
        assert!(
            r.engine
                .pending
                .is_some_and(|p| p.entry == OFFLINE_ENTRY && p.scene_taps == 0)
        );
        let panel = [
            "offline_reward_marker",
            "claim_reward",
            OFFLINE_ENTRY,
            "upgrade",
        ];
        r.rejected(2001, &panel, "claim_reward");
        assert_eq!(r.action(2002, &panel)?.id, "claim_reward");
        assert!(r.engine.pending.is_none());
        Ok(())
    }

    #[test]
    fn offline_entry_has_bounded_wait_and_independent_gates() -> Result<()> {
        let scene = [OFFLINE_ENTRY, "collect_dishes"];
        for (pass, master, offline) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let mut r = Rig::default();
            r.c.privileges.ad_free_pass = pass;
            r.c.features.auto_random_events = master;
            r.c.random_events.offline_reward = offline;
            assert_eq!(r.action(0, &scene)?.kind, ActionKind::RapidTap);
            assert!(r.engine.pending.is_none());
        }
        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &scene)?.id, OFFLINE_ENTRY);
        assert_eq!(r.tick(1999, &scene)?, None);
        assert_eq!(r.action(2000, &scene)?.kind, ActionKind::RapidTap);
        assert_eq!(r.tick(9999, &[OFFLINE_ENTRY])?, None);
        assert_eq!(r.action(10000, &scene)?.id, OFFLINE_ENTRY);
        Ok(())
    }

    #[test]
    fn fairy_bottle_needs_pass_switch_fresh_icon_and_glow() -> Result<()> {
        let mut r = Rig::default();
        r.c.features.auto_random_events = false;
        let hud = &["fairy_bottle", "fairy_bottle_glow"];
        r.c.privileges.ad_free_pass = true;
        assert_eq!(r.tick(0, hud)?, None);
        r.c.map_events.fairy_bottle = true;
        r.c.privileges.ad_free_pass = false;
        assert_eq!(r.tick(1, hud)?, None);
        r.c.privileges.ad_free_pass = true;
        assert_eq!(r.action(2, hud)?.id, "fairy_bottle");
        assert_eq!(r.tick(902, &["fairy_bottle"])?, None);
        assert_eq!(r.tick(1000, &["fairy_bottle_glow", "upgrade"])?, None);
        assert_eq!(r.action(1200, hud)?.id, "fairy_bottle_glow");
        assert_eq!(r.tick(1300, &["claim_reward"])?, None);
        assert_eq!(
            r.action(1400, &["fairy_bottle_reward_marker", "claim_reward"])?
                .id,
            "claim_reward"
        );
        Ok(())
    }

    #[test]
    fn santa_entry_requires_a_fresh_portrait_and_real_scene_target() -> Result<()> {
        let mut r = Rig::default();
        r.c.features.auto_random_events = false;
        let hud = &[santa::ENTRY, santa::ENTITY, "upgrade"];
        r.rejected(0, hud, santa::ENTRY);
        assert_eq!(r.action(1, hud)?.id, santa::ENTRY);
        assert_eq!(r.tick(800, hud)?, None);
        assert_eq!(r.tick(901, &[santa::ENTRY, "upgrade"])?, None);
        assert_eq!(r.tick(1000, &[santa::ENTITY, "upgrade"])?, None);
        assert_eq!(r.action(1200, hud)?.id, santa::ENTITY);
        assert_eq!(r.tick(1250, hud)?, None);
        let reward = &[santa::REWARD, santa::DOUBLE, "upgrade"];
        r.rejected(1300, reward, santa::REWARD);
        assert_eq!(r.action(1400, reward)?.kind, ActionKind::ClickBackdrop);
        assert_eq!(r.tick(3400, reward)?, None);
        assert_eq!(r.action(10500, hud)?.id, "upgrade");
        Ok(())
    }

    #[test]
    fn santa_double_requires_its_own_success_title_pass_and_event() -> Result<()> {
        let mut r = Rig::default();
        r.c.privileges.ad_free_pass = true;
        let reward = &[santa::REWARD, santa::DOUBLE, "claim_reward", "upgrade"];
        r.c.map_events.santa_hat = false;
        assert_eq!(r.tick(0, reward)?, None);
        assert_eq!(r.tick(1, &[santa::ENTRY])?, None);
        r.c.map_events.santa_hat = true;
        r.c.features.auto_random_events = false;
        assert_eq!(r.tick(3, &[santa::DOUBLE, "upgrade"])?, None);
        assert_eq!(r.tick(4, &[santa::REWARD, "claim_reward"])?, None);
        r.rejected(5, reward, santa::DOUBLE);
        assert_eq!(r.action(6, reward)?.id, santa::DOUBLE);
        assert_eq!(r.tick(3500, reward)?, None);
        Ok(())
    }

    #[test]
    fn ferret_treasure_clicks_once_without_follow_up_and_yields_to_modals() -> Result<()> {
        let mut r = Rig::default();
        r.c.privileges.ad_free_pass = false;
        r.c.features.auto_collect_dishes = true;
        r.c.features.auto_upgrade = true;
        r.c.features.auto_random_events = true;
        let hud = ["ferret_treasure", "collect_dishes", "upgrade"];
        let action = r.action(0, &hud)?;
        assert_eq!(
            (action.id, action.kind),
            ("ferret_treasure", ActionKind::Click)
        );
        assert!(r.engine.pending.is_none());
        assert_eq!(r.action(1, &hud)?.id, "collect_dishes");
        assert_eq!(r.tick(1999, &["ferret_treasure"])?, None);
        assert_eq!(r.action(2000, &hud)?.id, "ferret_treasure");
        assert_eq!(
            r.action(4000, &["ferret_treasure", "coin_box_marker"])?.id,
            "coin_box_marker"
        );
        r.c.features.auto_random_events = false;
        assert_eq!(r.action(6000, &hud)?.id, "collect_dishes");
        Ok(())
    }

    #[test]
    fn jar_preempts_sidebar_but_yields_to_offline_entry_and_waits_for_owner() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        assert_eq!(HUD[..2], [OFFLINE_ENTRY, JAR_ENTRY]);
        assert_eq!(r.action(0, &["frog_prince"])?.id, "frog_prince");
        let ordinary = &HUD[1..];
        r.rejected(900, ordinary, JAR_ENTRY);
        assert!(r.engine.pending.is_none());
        assert_eq!(r.action(901, ordinary)?.id, JAR_ENTRY);
        assert_eq!(r.tick(1000, &["claim_reward", "upgrade"])?, None);
        assert!(r.engine.pending.is_some_and(|p| p.entry == JAR_ENTRY));
        assert_eq!(r.tick(2000, ordinary)?, None);
        assert_eq!(r.action(2100, &HUD)?.id, OFFLINE_ENTRY);
        assert_eq!(r.tick(4099, ordinary)?, None);
        assert!(r.engine.pending.is_some_and(|p| p.entry == OFFLINE_ENTRY));
        assert_eq!(
            r.action(4100, &["collect_dishes"])?.kind,
            ActionKind::RapidTap
        );

        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &[OFFLINE_ENTRY, JAR_ENTRY])?.id, OFFLINE_ENTRY);
        assert_eq!(r.tick(1999, &[JAR_ENTRY])?, None);
        assert_eq!(r.action(2000, &[JAR_ENTRY])?.id, JAR_ENTRY);
        assert_eq!(r.tick(4499, &["jar_claim_reward", "upgrade"])?, None);
        assert_eq!(r.action(4500, &["upgrade"])?.id, "upgrade");
        Ok(())
    }

    #[test]
    fn jar_summon_claim_and_gates_never_resummon_over_visible_owner() -> Result<()> {
        let scene = [JAR_ENTRY, "collect_dishes"];
        let cat = ["jar_reward_marker", JAR_ENTRY, "jar_claim_reward"];
        for (pass, master, jar) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let mut r = Rig::default();
            r.c.privileges.ad_free_pass = pass;
            r.c.features.auto_random_events = master;
            r.c.random_events.jar_fairy = jar;
            assert_eq!(r.action(0, &scene)?.kind, ActionKind::RapidTap);
            assert_eq!(r.tick(1, &cat)?, None);
        }
        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &scene)?.id, JAR_ENTRY);
        assert_eq!(r.tick(100, &[JAR_ENTRY, "jar_claim_reward"])?, None);
        assert_eq!(
            r.tick(150, &["claim_reward", "jar_fairy", JAR_ENTRY, "upgrade"])?,
            None
        );
        assert!(r.engine.pending.is_some_and(|p| p.entry == JAR_ENTRY));
        r.rejected(200, &cat, "jar_claim_reward");
        assert!(r.engine.pending.is_none());
        assert_eq!(r.action(201, &cat)?.id, "jar_claim_reward");
        // Entry cooldown has expired, but the ten seconds since the claim have not.
        assert_eq!(r.tick(10000, &cat)?, None);
        assert_eq!(r.tick(11000, &[JAR_ENTRY, "jar_reward_marker"])?, None);
        assert_eq!(
            r.action(11001, &[JAR_ENTRY, "jar_reward_marker", "claim_reward"])?
                .id,
            "claim_reward"
        );
        Ok(())
    }

    #[test]
    fn task_reopen_deadline_starts_at_accepted_close_across_both_tabs() -> Result<()> {
        for claimed_on in [None, Some("task_marker"), Some("achievement_marker")] {
            let mut r = Rig::default();
            assert_eq!(r.action(0, &["daily_mission"])?.id, "daily_mission");
            let daily_claim = ["task_marker", "task_claim"];
            r.rejected(100, &daily_claim, "task_claim");
            if claimed_on == Some("task_marker") {
                assert_eq!(r.action(101, &daily_claim)?.id, "task_claim");
                assert_eq!(r.tick(350, &["task_claim"])?, None);
            }
            let switch = ["task_marker", "achievement_tab"];
            r.rejected(1100, &switch, "achievement_tab");
            assert_eq!(r.action(1101, &switch)?.id, "achievement_tab");
            assert_eq!(
                r.tick(1200, &["upgrade"])?,
                None,
                "an unlabelled tab-transition frame must not end the visit"
            );
            if claimed_on == Some("achievement_marker") {
                assert_eq!(
                    r.action(2200, &["achievement_marker", "task_claim"])?.id,
                    "task_claim"
                );
            }
            let empty = ["achievement_marker"];
            r.rejected(4000, &empty, "achievement_marker");
            assert!(r.engine.daily_reopen_at.is_none());
            let plan = r.plan(4001, &empty)?;
            backdrop(plan.action());
            let close_ms = 5000;
            r.engine
                .finish_at(plan, Ok(()), r.start + Duration::from_millis(close_ms))?;
            r.engine.reset_context();
            let delay_ms = if claimed_on.is_some() { 10_000 } else { 60_000 };
            assert_eq!(r.tick(close_ms + delay_ms - 1, &["daily_mission"])?, None);
            assert_eq!(
                r.action(close_ms + delay_ms, &["daily_mission"])?.id,
                "daily_mission"
            );
        }
        Ok(())
    }

    #[test]
    fn a_departed_or_reset_task_visit_cannot_credit_the_next_empty_close() -> Result<()> {
        for departure in ["reset", "hud", "ad_marker", "mail_marker"] {
            let mut r = Rig::default();
            assert_eq!(
                r.action(0, &["achievement_marker", "task_claim"])?.id,
                "task_claim"
            );
            match departure {
                "reset" => r.engine.reset_context(),
                "hud" => assert_eq!(r.tick(1000, &[])?, None),
                "mail_marker" => r.rejected(1000, &[departure, "mail_claim_all"], "mail_claim_all"),
                _ => assert_eq!(r.tick(1000, &[departure])?, None),
            }
            backdrop(r.action(2000, &["task_marker"])?);
            assert_eq!(r.tick(12000, &["daily_mission"])?, None, "{departure}");
            assert_eq!(r.action(62000, &["daily_mission"])?.id, "daily_mission");
        }
        Ok(())
    }

    #[test]
    fn offline_entry_cannot_click_through_cat_pages_or_orphan_buttons() -> Result<()> {
        for marker in [
            "cat_play_marker",
            "cat_feed_marker",
            "recipe_upgrade_btn",
            "mail_claim_all",
            "ad_marker",
        ] {
            let mut r = Rig::default();
            r.c.random_events.cat_play = false;
            r.grant();
            assert_eq!(r.action(0, &["butterfly"])?.id, "butterfly");
            assert_eq!(
                r.tick(1000, &[marker, OFFLINE_ENTRY, "collect_dishes"])?,
                None
            );
            assert!(r.engine.pending.is_none());
        }
        Ok(())
    }

    #[test]
    fn configured_disabled_hud_and_independent_cooldowns() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        r.c.privileges.ad_free_pass = false;
        let events = [
            "frog_prince",
            "butterfly",
            "event_snail",
            "double_reward",
            "jar_fairy",
        ];
        assert_eq!(r.tick(0, &events)?, None);
        assert_eq!(
            r.action(0, &["recipe_bubble", "collect_dishes", "upgrade"])?
                .id,
            "recipe_bubble"
        );
        assert_eq!(
            r.action(0, &["collect_dishes", "upgrade"])?.id,
            "collect_dishes"
        );
        assert_eq!(r.action(0, &["collect_dishes", "upgrade"])?.id, "upgrade");
        r.c.features.auto_random_events = false;
        r.c.features.auto_collect_dishes = false;
        r.c.features.auto_upgrade = false;
        assert_eq!(
            r.tick(
                60000,
                &[
                    "recipe_bubble",
                    "hot_air_balloon",
                    "camera_mission",
                    "collect_dishes",
                    "upgrade"
                ]
            )?,
            None
        );
        Ok(())
    }

    #[test]
    fn ambiguous_reward_and_expired_context_cannot_spend_a_privilege() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &["frog_prince"])?.id, "frog_prince");
        assert_eq!(
            r.tick(
                1100,
                &[
                    "frog_reward_marker",
                    "snail_reward_marker",
                    "claim_reward",
                    "upgrade"
                ]
            )?,
            None
        );
        assert_eq!(r.tick(2200, &["claim_reward", "collect_dishes"])?, None);
        assert_eq!(r.action(3300, &["double_reward"])?.id, "double_reward");
        assert_eq!(r.tick(13300, &["claim_reward"])?, None);
        r.c.random_events.offline_reward = false;
        backdrop(r.action(14300, &["offline_reward_marker", "claim_reward"])?);
        Ok(())
    }

    #[test]
    fn disabled_mid_followup_never_taps_center_and_stuck_task_panel_times_out() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &["butterfly"])?.id, "butterfly");
        r.c.random_events.butterfly = false;
        assert_eq!(
            r.action(1200, &["butterfly", "collect_dishes"])?.id,
            "collect_dishes"
        );
        assert_eq!(
            r.action(2400, &["task_marker", "task_claim"])?.id,
            "task_claim"
        );
        backdrop(r.action(38000, &["task_marker", "task_claim", "hot_air_balloon"])?);
        Ok(())
    }

    struct Reject(&'static str);
    impl ActionExecutor for Reject {
        fn execute(&mut self, a: Action, _: &AppConfig) -> Result<()> {
            assert_eq!(a.id, self.0);
            Err(AppError::Platform(
                "mock input guard refused dispatch".into(),
            ))
        }
    }
    impl Rig {
        fn rejected(&mut self, ms: u64, visible: &[&'static str], id: &'static str) {
            let old = self.engine.panel;
            let result = self.engine.step(
                &self.c,
                &self.frame,
                &mut Screen {
                    visible,
                    broken: None,
                    gated: None,
                },
                &mut Reject(id),
                self.start + Duration::from_millis(ms),
            );
            assert!(result.is_err());
            assert_eq!(
                old, self.engine.panel,
                "failed {id} changed previous episode"
            );
        }
        fn tick_chrome(&mut self, id: &'static str, known: bool) -> Result<Option<Action>> {
            self.engine.step_with_chrome(
                &self.c,
                &self.frame,
                &mut Screen {
                    visible: &[id, "upgrade"],
                    broken: None,
                    gated: None,
                },
                &mut self.inputs,
                self.start,
                known,
            )
        }
    }

    #[test]
    fn rejected_mail_claim_or_close_does_not_consume_any_retry() -> Result<()> {
        let mut r = Rig::default();
        let mail = ["mail_marker", "mail_claim_all"];
        r.rejected(0, &mail, "mail_claim_all");
        for ms in [1, 1501, 3001] {
            if ms != 1 {
                r.rejected(ms, &mail, "mail_claim_all");
            }
            assert_eq!(r.action(ms, &mail)?.id, "mail_claim_all");
            assert_eq!(r.tick(ms + 1499, &mail)?, None);
        }
        for ms in [4501, 5701, 6901] {
            r.rejected(ms, &mail, "mail_marker");
            backdrop(r.action(ms, &mail)?);
        }
        assert_eq!(r.tick(9000, &mail)?, None);
        Ok(())
    }
    #[test]
    fn rejected_tab_and_hud_preserve_switch_and_previous_cooldowns() -> Result<()> {
        let mut r = Rig::default();
        r.grant();
        assert_eq!(r.action(0, &["recipe_bubble"])?.id, "recipe_bubble");
        r.rejected(2000, &["recipe_bubble"], "recipe_bubble");
        assert_eq!(r.engine.history.get("recipe_bubble"), Some(&r.start));
        assert_eq!(r.action(2001, &["recipe_bubble"])?.id, "recipe_bubble");
        let jar = ["jar_reward_marker", "claim_reward"];
        r.rejected(2500, &jar, "claim_reward");
        assert!(!r.engine.history.contains_key("jar_fairy"));
        assert_eq!(r.action(2501, &jar)?.id, "claim_reward");
        let tab = ["task_marker", "achievement_tab"];
        assert_eq!(
            r.action(3000, &["task_marker", "task_claim"])?.id,
            "task_claim"
        );
        r.rejected(4000, &tab, "achievement_tab");
        assert_eq!(r.action(4001, &tab)?.id, "achievement_tab");
        Ok(())
    }

    #[test]
    fn ordered_backdrops_respect_photo_and_host_exclusions() -> Result<()> {
        let corners = [(3, 4, 4, 2), (92, 4, 4, 2), (3, 91, 6, 4), (90, 91, 6, 4)];
        for marker in ["mail_marker", "camera_preview", "share_success"] {
            for known in [true, false] {
                for skip in 0..=4 {
                    let mut r = Rig::default();
                    r.frame.gray.fill(255);
                    let mut expected = None;
                    for (i, &(x, y, w, h)) in corners.iter().enumerate().skip(skip) {
                        let rect = Rect {
                            x: x * 522 / 100,
                            y: y * 930 / 100,
                            width: w * 522 / 100,
                            height: h * 930 / 100,
                        };
                        for row in rect.y..rect.y + rect.height {
                            let start = (row * 522 + rect.x) as usize;
                            r.frame.gray[start..start + rect.width as usize].fill(90);
                        }
                        if expected.is_none()
                            && (known || i != 1)
                            && (marker == "mail_marker" || i < 2)
                        {
                            expected = Some((ActionKind::ClickBackdrop, rect));
                        }
                    }
                    let actual = r.tick_chrome(marker, known)?.map(|a| (a.kind, a.bounds));
                    assert_eq!(actual, expected, "{marker}, chrome={known}, skip={skip}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn central_entity_uses_offset_hit_outside_old_center_and_yields_to_reward() -> Result<()> {
        for (entry, entity, marker) in [
            ("butterfly", "butterfly_entity", "butterfly_reward_marker"),
            ("frog_prince", "frog_entity", "frog_reward_marker"),
            ("event_snail", "snail_entity", "snail_reward_marker"),
        ] {
            // Simulate a detector whose action_rect already includes the manifest offset.
            let mut r = Rig::default();
            r.grant();
            assert_eq!(r.action(0, &[entry])?.id, entry);
            assert_eq!(r.tick(900, &[entity])?, None); // entity alone is not a HUD
            if entry == "frog_prince" {
                assert_eq!(r.tick(901, &[entity, "upgrade"])?, None);
            }
            let targeted = r.action(1151, &[entity, "upgrade"])?;
            assert_eq!((targeted.id, targeted.bounds), (entity, ENTITY_HIT));
            let reward = r.action(1152, &[entry, entity, marker, "claim_reward"])?;
            assert_eq!(reward.id, "claim_reward");
            assert!(r.engine.pending.is_none());
        }
        Ok(())
    }

    #[test]
    fn backdrop_requires_dark_pixel_and_four_fifths_shadow_on_valid_canvas() -> Result<()> {
        let mut r = Rig::default();
        r.c.anti_detect.click_inner_margin_ratio = 0.5;
        let marker = ["camera_preview", "upgrade"];
        r.frame.gray.fill(250);
        assert_eq!(r.tick(0, &marker)?, None); // undetected shell: neither backdrop nor underlying HUD
        let area = Rect {
            x: 15,
            y: 37,
            width: 20,
            height: 18,
        };
        // At exactly 80% dark, an interior dark target passes; luma 152 is NOT dark.
        for y in 37..55 {
            for x in 15..35 {
                r.frame.gray[y * 522 + x] = if x < 19 { 152 } else { 151 };
            }
        }
        assert!(shaded_backdrop(&r.frame, area, 25, 46));
        assert!(!shaded_backdrop(&r.frame, area, 15, 46));
        assert!(!shaded_backdrop(&r.frame, area, 35, 46)); // half-open edge
        r.frame.gray[37 * 522 + 19] = 152;
        assert_eq!(r.tick(100, &marker)?, None); // 73 bright / 360
        r.frame.gray[37 * 522 + 19] = 151;
        backdrop(r.action(200, &marker)?);
        // Well over 80% dark, but every possible high-margin sample point is bright.
        r.frame.gray.fill(250); // Other candidates cannot satisfy the shade test.
        for y in 37..55 {
            r.frame.gray[y * 522 + 15..y * 522 + 35].fill(100);
        }
        for y in 43..49 {
            for x in 21..28 {
                r.frame.gray[y * 522 + x] = 190;
            }
        }
        assert_eq!(r.tick(2000, &marker)?, None);
        r.frame.gray.truncate(54 * 522);
        assert_eq!(r.tick(3000, &marker)?, None);
        assert!(!shaded_backdrop(
            &r.frame,
            Rect {
                x: u32::MAX,
                ..area
            },
            0,
            0
        ));
        assert_eq!(r.inputs.0.len(), 1);
        Ok(())
    }
}
