//! Two ad-pass dailies. Only a committed HUD tap can authorize a visit. A
//! successful ad tap advances the visit to a *non-clickable* phase, even if
//! subsequent frames still show exactly the same ticket and button.
use super::{
    Action, ActionKind, AppConfig, AutomationEngine, Duration, FrameBuffer, Instant, PANEL_SETTLE,
    Rect, Result, View, VisionDetector, encloses,
};

const RETRY: Duration = Duration::from_secs(65);
const TRANSITION: Duration = Duration::from_secs(5);
const MENU: &str = "daily_menu_panel";
const CHEST: &str = "daily_chest_page";
const STORE: &str = "store_marker";
const CARD: &str = "daily_gem_card";
const RECEIPT: &str = "daily_gem_receipt";
const MENU_HUD: &str = "daily_menu_hud";
const GEM_HUD: &str = "daily_gem_hud";
const ENTRY: &str = "daily_chest_entry";
const SINGLE: &str = "daily_chest_single";
const CHEST_AD: &str = "daily_chest_ad";
const OPEN: &str = "daily_chest_open";
const GEM_AD: &str = "daily_gem_ad";
const TICKET: &str = "daily_gem_ticket";
const CONFIRM: &str = "daily_gem_confirm";
#[cfg(windows)]
pub(in crate::engine) const CLICKS: [&str; 7] =
    [MENU_HUD, GEM_HUD, ENTRY, CHEST_AD, OPEN, GEM_AD, CONFIRM];
#[cfg(windows)]
pub(in crate::engine) const PAGES: [&str; 5] = [MENU, CHEST, STORE, CARD, RECEIPT];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    Chest,
    Gems,
}
impl Task {
    fn enabled(self, c: &AppConfig) -> bool {
        c.features.auto_daily_tasks
            && c.privileges.ad_free_pass
            && match self {
                Self::Chest => c.tasks.daily_treasure_chest,
                Self::Gems => c.tasks.daily_free_gems,
            }
    }
    fn limit(self) -> u8 {
        match self {
            Self::Chest => 5,
            Self::Gems => 3,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Menu,
    Chest,
    Opening,
    Shop,
    Buying,
    Confirmed,
}
impl Phase {
    fn task(self) -> Task {
        match self {
            Self::Menu | Self::Chest | Self::Opening => Task::Chest,
            Self::Shop | Self::Buying | Self::Confirmed => Task::Gems,
        }
    }
}
#[derive(Debug, Clone, Copy)]
struct Visit {
    phase: Phase,
    since: Instant,
    aborted: bool,
    empty_chest_since: Option<Instant>,
}
#[derive(Debug, Default)]
struct Quota {
    count: u8,
    attempts: u8,
    exhausted: bool,
    retry: Option<Instant>,
}
#[derive(Debug, Default)]
pub(super) struct Daily {
    day: u32,
    empty_menus: u8,
    chest: Quota,
    gems: Quota,
    visit: Option<Visit>,
    // Retain ownership for a rejected backdrop input or a return to the menu.
    closing_chest: bool,
}
impl Daily {
    fn quota(&mut self, task: Task) -> &mut Quota {
        match task {
            Task::Chest => &mut self.chest,
            Task::Gems => &mut self.gems,
        }
    }
    pub(super) fn abort(&mut self) {
        if let Some(v) = &mut self.visit {
            v.aborted = true;
        }
    }
    fn new_day(&mut self, day: u32) {
        if day != self.day {
            self.abort();
            self.day = day;
            self.empty_menus = 0;
            self.chest = Quota::default();
            self.gems = Quota::default();
        }
    }
    pub(super) fn committed(&mut self, id: &str, now: Instant) {
        let phase = match id {
            MENU_HUD => Phase::Menu,
            ENTRY => Phase::Chest,
            CHEST_AD => Phase::Opening,
            GEM_HUD => Phase::Shop,
            GEM_AD => Phase::Buying,
            CONFIRM => Phase::Confirmed,
            _ => return,
        };
        // A lost response or a closed window must not cause a rapid reopen.
        let q = self.quota(phase.task());
        q.retry = Some(now + RETRY);
        if matches!(id, CHEST_AD | GEM_AD) {
            // Reserve a slot even if the game disappears before settlement.
            q.attempts += 1;
        }
        self.visit = Some(Visit {
            phase,
            since: now,
            aborted: false,
            empty_chest_since: None,
        });
    }
    fn end(&mut self, now: Instant, claimed: bool, exhausted: bool) {
        if let Some(v) = self.visit.take() {
            let task = v.phase.task();
            let q = self.quota(task);
            if claimed {
                q.count = (q.count + 1).min(task.limit());
                tracing::info!(?task, count = q.count, "已领取每日免广奖励");
            }
            q.exhausted |= exhausted || q.count >= task.limit();
            q.retry = Some(now + RETRY);
        }
    }
}

// Independent of manifest ROI/offsets. Even a custom or mis-scaled template
// cannot translate a free action onto the other chest or a paid shop card.
fn bounded(f: &FrameBuffer, id: &str, r: Rect) -> bool {
    let (left, top, right, bottom) = match id {
        MENU_HUD => (84, 64, 99, 77),
        GEM_HUD => (40, 0, 68, 6),
        ENTRY => (49, 17, 65, 28),
        CHEST_AD => (30, 72, 40, 75),
        OPEN => (20, 27, 32, 35),
        GEM_AD => (15, 38, 33, 42),
        TICKET => (13, 35, 28, 39),
        CONFIRM => (45, 54, 55, 57),
        _ => return false,
    };
    let x = |p: u32| (u64::from(f.width) * u64::from(p) / 100) as u32;
    let y = |p: u32| (u64::from(f.height) * u64::from(p) / 100) as u32;
    let zone = Rect {
        x: x(left),
        y: y(top),
        width: x(right) - x(left),
        height: y(bottom) - y(top),
    };
    if !encloses(zone, r) {
        return false;
    }
    // ZNCC alone also recognizes shaded controls below a second modal. The
    // actual target must contain the lit button colour on both observations.
    let minimum = match id {
        MENU_HUD | CHEST_AD | CONFIRM => 30,
        GEM_AD => 10,
        _ => return true,
    };
    if (f.width as usize)
        .checked_mul(f.height as usize)
        .and_then(|n| n.checked_mul(4))
        != Some(f.rgba.len())
    {
        return false;
    }
    let mut lit = 0u64;
    for yy in r.y..r.y + r.height {
        for xx in r.x..r.x + r.width {
            let i = (yy as usize * f.width as usize + xx as usize) * 4;
            let (red, g, b) = (f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]);
            lit += u64::from(match id {
                MENU_HUD => red > 180 && g > 180 && b > 180,
                CHEST_AD => g > 190 && red < 185 && b < 185 && g.saturating_sub(b) >= 35,
                CONFIRM => g > 192 && b > 180 && red < 180,
                _ => red > 195 && g > 150 && red.saturating_sub(b) > 60,
            });
        }
    }
    lit * 100 >= minimum * u64::from(r.width) * u64::from(r.height)
}

// Shared by the planner and the last capture just before LEFTDOWN. Never use
// the remembered button position as evidence that the current page is safe.
fn target(
    f: &FrameBuffer,
    c: &AppConfig,
    id: &'static str,
    mut hit: impl FnMut(&'static str) -> Result<Option<Rect>>,
) -> Result<Option<Rect>> {
    let task = match id {
        MENU_HUD | ENTRY | CHEST_AD | OPEN => Task::Chest,
        GEM_HUD | GEM_AD | CONFIRM => Task::Gems,
        _ => return Ok(None),
    };
    if !matches!(id, OPEN | CONFIRM) && !task.enabled(c) {
        return Ok(None);
    }
    let Some(r) = hit(id)?.filter(|r| bounded(f, id, *r)) else {
        return Ok(None);
    };
    let valid = match id {
        MENU_HUD => hit(GEM_HUD)?.is_some_and(|r| bounded(f, GEM_HUD, r)),
        GEM_HUD => hit(MENU_HUD)?.is_some_and(|r| bounded(f, MENU_HUD, r)),
        ENTRY => hit(MENU)?.is_some(),
        CHEST_AD => {
            hit(CHEST)?.is_some()
                && hit(SINGLE)?.is_some()
                && hit("daily_chest_timer")?.is_none()
                && hit(OPEN)?.is_none()
        }
        OPEN => hit(CHEST)?.is_some() && hit(SINGLE)?.is_none(),
        GEM_AD => {
            hit(STORE)?.is_some()
                && hit(CARD)?.is_some()
                && hit(TICKET)?.is_some_and(|ticket| bounded(f, TICKET, ticket))
                && hit("daily_gem_timer")?.is_none()
                && hit(RECEIPT)?.is_none()
        }
        CONFIRM => hit(RECEIPT)?.is_some() && hit(CARD)?.is_some(),
        _ => false,
    };
    Ok(valid.then_some(r))
}
#[cfg(any(windows, test))]
pub(in crate::engine) fn current(
    f: &FrameBuffer,
    cache: &crate::vision::template::TemplateCache,
    c: &AppConfig,
    a: Action,
) -> Result<bool> {
    if (a.id == GEM_AD && !cache.is_ready("daily_gem_timer"))
        || (a.id == CHEST_AD && !cache.is_ready("daily_chest_timer"))
    {
        return Ok(false);
    }
    let r = target(f, c, a.id, |id| {
        Ok(cache.detect(id, f).and_then(|r| cache.action_rect(id, r)))
    })?;
    Ok(a.bounds.contains(a.x, a.y) && r.is_some_and(|r| r.contains(a.x, a.y)))
}
impl<D: VisionDetector + ?Sized> View<'_, D> {
    fn daily_click(&mut self, id: &'static str) -> Result<Option<Action>> {
        let r = target(self.frame, self.c, id, |id| {
            Ok(self.hit(id)?.map(|hit| hit.rect))
        })?;
        Ok(r.and_then(|r| AutomationEngine::action(self, id, r, ActionKind::Click)))
    }
}

impl AutomationEngine {
    pub(super) fn daily_hud<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
    ) -> Result<Option<Action>> {
        for (task, id) in [(Task::Chest, MENU_HUD), (Task::Gems, GEM_HUD)] {
            let q = self.daily.quota(task);
            if task.enabled(v.c)
                && !q.exhausted
                && q.attempts < task.limit()
                && q.retry.is_none_or(|t| v.now >= t)
                && let Some(a) = v.daily_click(id)?
            {
                return Ok(Some(a));
            }
        }
        Ok(None)
    }
    // Some(None) owns this frame while waiting for a transition. None hands
    // unrelated panels (notably other shop tabs) back to normal recovery.
    pub(super) fn daily_panel<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
    ) -> Result<Option<Option<Action>>> {
        self.daily.new_day(crate::logging::day_key());
        if let Some(visit) = &mut self.daily.visit {
            visit.aborted |=
                !visit.phase.task().enabled(v.c) || v.now >= visit.since + super::PANEL_TTL;
        }
        let visit = self.daily.visit;
        // Confirmation requires consecutive observations of the same page.
        if let Some(s) = &mut self.daily.visit {
            s.empty_chest_since = None;
        }
        let phase = visit.filter(|s| !s.aborted).map(|s| s.phase);
        let waiting = |v: &View<'_, D>, delay| visit.is_some_and(|s| v.wait_until(s.since + delay));
        if v.visible(CHEST)? {
            self.pending = None;
            if visit.is_none() && !self.daily.closing_chest {
                return Ok(Some(None));
            }
            if v.visible(SINGLE)? {
                let timer = v.visible("daily_chest_timer")?;
                if phase == Some(Phase::Chest) && !timer {
                    if let Some(a) = v.daily_click(CHEST_AD)? {
                        return Ok(Some(Some(a)));
                    }
                    if waiting(v, PANEL_SETTLE) {
                        return Ok(Some(None));
                    }
                }
                let still_ready = !timer && v.visible(CHEST_AD)?;
                if phase == Some(Phase::Opening) && still_ready && waiting(v, TRANSITION) {
                    return Ok(Some(None));
                }
                let claimed = phase == Some(Phase::Opening) && !still_ready;
                let exhausted =
                    matches!(phase, Some(Phase::Opening | Phase::Chest)) && !timer && !still_ready;
                // A ticket can disappear for a frame before the timer or
                // opening animation arrives. Only settle a stable single-draw
                // page without either control, never a lone detection miss.
                if exhausted && let Some(s) = &mut self.daily.visit {
                    let since = visit.and_then(|v| v.empty_chest_since).unwrap_or(v.now);
                    s.empty_chest_since = Some(since);
                    if v.wait_until(since + PANEL_SETTLE) {
                        return Ok(Some(None));
                    }
                }
                self.daily.end(v.now, claimed, exhausted);
            } else {
                if visit.is_some_and(|s| s.phase == Phase::Opening) && v.visible(OPEN)? {
                    if waiting(v, Duration::from_secs(3)) {
                        return Ok(Some(None));
                    }
                    let p = self.open_panel(CHEST, v.now);
                    if p.actions < 8 && !p.exhausted(v.now) {
                        if !p.settled(v, PANEL_SETTLE) {
                            return Ok(Some(None));
                        }
                        let action = v.daily_click(OPEN)?;
                        if action.is_some() {
                            p.actions += 1;
                            p.last = Some(v.now);
                        }
                        return Ok(Some(action));
                    }
                } else if waiting(v, TRANSITION)
                    && (phase.is_some() || visit.is_some_and(|s| s.phase == Phase::Opening))
                {
                    return Ok(Some(None));
                }
                self.daily.end(v.now, false, false);
            }
            self.daily.closing_chest = true;
            return Ok(Some(self.dismiss(v, CHEST, None)));
        }
        if v.visible(MENU)? {
            self.pending = None;
            if visit.is_none() && !self.daily.closing_chest {
                return Ok(Some(None));
            }
            if phase == Some(Phase::Menu) {
                if let Some(a) = v.daily_click(ENTRY)? {
                    self.daily.empty_menus = 0;
                    return Ok(Some(Some(a)));
                }
                self.daily.end(v.now, false, false);
                let missed = &mut self.daily.empty_menus;
                self.daily.chest.retry = Some(v.now + RETRY * (1 << *missed));
                *missed = (*missed + 1).min(4);
            } else if phase == Some(Phase::Chest) && waiting(v, TRANSITION) {
                return Ok(Some(None));
            } else {
                self.daily.end(v.now, false, false);
            }
            self.daily.closing_chest = true;
            return Ok(Some(self.dismiss(v, MENU, None)));
        }
        if v.visible(RECEIPT)? {
            self.pending = None;
            if visit.is_some_and(|s| s.phase == Phase::Buying) {
                return Ok(Some(v.daily_click(CONFIRM)?));
            }
            return Ok(Some(None));
        }
        if visit.is_some_and(|s| s.phase.task() == Task::Gems) && v.visible(STORE)? {
            self.pending = None;
            if v.visible(CARD)? {
                let timer = v.visible("daily_gem_timer")?;
                if phase == Some(Phase::Shop) && !timer {
                    if let Some(a) = v.daily_click(GEM_AD)? {
                        return Ok(Some(Some(a)));
                    }
                    if waiting(v, PANEL_SETTLE) {
                        return Ok(Some(None));
                    }
                }
                if phase == Some(Phase::Buying) && !timer && waiting(v, TRANSITION) {
                    return Ok(Some(None));
                }
                let claimed =
                    phase == Some(Phase::Confirmed) || (phase == Some(Phase::Buying) && timer);
                let exhausted = matches!(phase, Some(Phase::Shop | Phase::Confirmed))
                    && !timer
                    && !v.visible(TICKET)?
                    && !v.visible(GEM_AD)?;
                self.daily.end(v.now, claimed, exhausted);
                return Ok(Some(self.dismiss(v, STORE, None)));
            }
            self.daily.end(v.now, false, false);
        }
        Ok(None)
    }
    pub(super) fn daily_transition<D: ?Sized>(&mut self, v: &View<'_, D>) -> bool {
        self.daily.closing_chest = false;
        if let Some(s) = self.daily.visit {
            // A cancelled entry may still be animating in. Wait for its owner,
            // but never restore its authority to press an ad control.
            if v.wait_until(s.since + TRANSITION) {
                return true;
            }
            self.daily.end(v.now, false, false);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{engine::state_machine::Detection, error::AppError};

    const HUD: &[&str] = &[MENU_HUD, GEM_HUD];
    const MENU_WITH_CHEST: &[&str] = &[MENU, ENTRY];
    const READY: &[&str] = &[CHEST, SINGLE, CHEST_AD];
    const SPENT: &[&str] = &[CHEST, SINGLE, "daily_chest_timer"];
    const SHOP: &[&str] = &[STORE, CARD, "daily_gem_ticket", GEM_AD];
    const SUCCESS: &[&str] = &[RECEIPT, CARD, CONFIRM];
    const TIMER: &[&str] = &[STORE, CARD, "daily_gem_timer"];
    struct Screen<'a>(&'a [&'static str]);
    fn bounds(id: &str) -> Rect {
        let (x, y) = match id {
            MENU_HUD => (490, 613),
            GEM_HUD => (290, 20),
            ENTRY => (302, 211),
            CHEST_AD => (183, 699),
            OPEN => (135, 288),
            GEM_AD => (130, 380),
            TICKET => (90, 346),
            CONFIRM => (268, 531),
            _ => (220, 230),
        };
        Rect {
            x,
            y,
            width: 8,
            height: 6,
        }
    }
    impl VisionDetector for Screen<'_> {
        fn detect(&mut self, _: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
            Ok(self.0.contains(&id).then_some(Detection {
                rect: bounds(id),
                requires_ad_free: matches!(id, CHEST_AD | GEM_AD),
            }))
        }
    }
    struct Replay {
        cfg: AppConfig,
        engine: AutomationEngine,
        frame: FrameBuffer,
        start: Instant,
    }
    impl Replay {
        fn new(task: Task) -> Self {
            let mut frame = FrameBuffer {
                width: 541,
                height: 955,
                rgba: vec![0; 541 * 955 * 4],
                gray: vec![],
            };
            for (id, color) in [
                (MENU_HUD, [211, 211, 211]),
                (CHEST_AD, [145, 226, 148]),
                (GEM_AD, [233, 201, 130]),
                (CONFIRM, [143, 215, 202]),
            ] {
                let r = bounds(id);
                for y in r.y..r.y + r.height {
                    for x in r.x..r.x + r.width {
                        let i = ((y * frame.width + x) * 4) as usize;
                        frame.rgba[i..i + 3].copy_from_slice(&color);
                    }
                }
            }
            assert!(frame.refresh_gray());
            let mut cfg = AppConfig::default();
            cfg.tasks.daily_treasure_chest = task == Task::Chest;
            cfg.tasks.daily_free_gems = task == Task::Gems;
            cfg.privileges.ad_free_pass = true;
            Self {
                cfg,
                engine: AutomationEngine::new(),
                frame,
                start: Instant::now(),
            }
        }
        fn tick(&mut self, ms: u64, screen: &[&'static str], want: &str) -> Result<()> {
            let now = self.start + Duration::from_millis(ms);
            let plan = self
                .engine
                .plan(&self.cfg, &self.frame, &mut Screen(screen), now, true)?;
            assert_eq!(
                plan.as_ref().map_or("", |p| p.action().id),
                want,
                "{ms}ms {screen:?}"
            );
            if let Some(p) = plan {
                if matches!(want, MENU | CHEST | STORE) {
                    assert_eq!(p.action().kind, ActionKind::ClickBackdrop);
                    assert!(p.action().y < 65);
                }
                self.engine.finish_at(p, Ok(()), now)?;
            }
            Ok(())
        }
    }
    #[test]
    fn chest_five_visits_mask_stale_frames_and_roll_over() -> Result<()> {
        let mut r = Replay::new(Task::Chest);
        for n in 0..5 {
            let t = n * 72000;
            r.tick(t, HUD, MENU_HUD)?;
            r.tick(t + 800, MENU_WITH_CHEST, ENTRY)?;
            r.tick(t + 1600, READY, CHEST_AD)?;
            r.tick(t + 1750, READY, "")?;
            r.tick(t + 2400, &[CHEST], "")?;
            r.tick(t + 3300, &[CHEST, OPEN], "")?;
            r.tick(t + 4700, &[CHEST, OPEN], OPEN)?;
            r.tick(t + 5600, &[CHEST, OPEN], OPEN)?;
            r.tick(t + 6000, SPENT, CHEST)?;
            r.engine.reset_context();
            r.tick(t + 70999, HUD, "")?;
        }
        assert_eq!(r.engine.daily.chest.count, 5);
        r.tick(500000, HUD, "")?;
        r.engine.daily.day -= 1;
        r.tick(501000, HUD, MENU_HUD)?;
        assert_eq!(r.engine.daily.chest.count, 0);
        Ok(())
    }
    #[test]
    fn gems_three_visits_then_only_store_recovery_until_next_day() -> Result<()> {
        let mut r = Replay::new(Task::Gems);
        r.tick(0, SHOP, STORE)?;
        for n in 0..3 {
            let t = 2000 + n * 69000;
            r.tick(t, HUD, GEM_HUD)?;
            r.tick(t + 1000, SHOP, GEM_AD)?;
            r.tick(t + 1800, SHOP, "")?;
            r.tick(t + 2400, SUCCESS, CONFIRM)?;
            r.tick(t + 2700, TIMER, STORE)?;
            r.tick(t + 67600, HUD, "")?;
        }
        assert_eq!(r.engine.daily.gems.count, 3);
        r.tick(300000, HUD, "")?;
        r.tick(301000, SHOP, STORE)?;
        r.engine.daily.day -= 1;
        r.tick(302000, HUD, GEM_HUD)?;
        assert_eq!(r.engine.daily.gems.count, 0);
        Ok(())
    }
    #[test]
    fn missing_entry_manual_cooldowns_and_unexpected_exits_back_off() -> Result<()> {
        let mut r = Replay::new(Task::Chest);
        r.tick(0, HUD, MENU_HUD)?;
        r.tick(900, &[MENU], MENU)?;
        r.tick(60000, HUD, "")?;
        r.tick(66000, HUD, MENU_HUD)?;
        r.tick(67000, MENU_WITH_CHEST, ENTRY)?;
        r.tick(68000, SPENT, CHEST)?;
        r.tick(132999, HUD, "")?;
        r.tick(133000, HUD, MENU_HUD)?;
        r.tick(140000, HUD, "")?;
        r.tick(205000, HUD, MENU_HUD)?;
        assert_eq!(r.engine.daily.chest.count, 0);
        let mut r = Replay::new(Task::Gems);
        r.tick(0, HUD, GEM_HUD)?;
        r.tick(900, TIMER, STORE)?;
        r.tick(2000, SHOP, "")?; // Still inside the 1.2 s backdrop retry interval.
        r.tick(2200, SHOP, STORE)?;
        r.tick(64000, HUD, "")?;
        r.tick(66000, HUD, GEM_HUD)?;
        r.tick(68000, &[STORE, GEM_AD, "daily_gem_ticket"], STORE)?;
        r.tick(135000, HUD, GEM_HUD)?;
        r.tick(136000, &[STORE, CARD], STORE)?;
        r.tick(250000, HUD, "")?;
        assert_eq!(r.engine.daily.gems.count, 0);
        assert!(r.engine.daily.gems.exhausted);
        Ok(())
    }
    #[test]
    fn no_pass_no_entries_and_revocation_closes_before_either_ad() -> Result<()> {
        for task in [Task::Chest, Task::Gems] {
            for disable in 0..3 {
                let mut r = Replay::new(task);
                r.cfg.privileges.ad_free_pass = false;
                r.tick(0, HUD, "")?;
                r.cfg.privileges.ad_free_pass = true;
                let (page, close) = if task == Task::Chest {
                    r.tick(1000, HUD, MENU_HUD)?;
                    r.tick(2000, MENU_WITH_CHEST, ENTRY)?;
                    (READY, CHEST)
                } else {
                    r.tick(1000, HUD, GEM_HUD)?;
                    (SHOP, STORE)
                };
                match disable {
                    0 => r.cfg.privileges.ad_free_pass = false,
                    1 => r.cfg.features.auto_daily_tasks = false,
                    _ => {
                        r.cfg.tasks.daily_treasure_chest = false;
                        r.cfg.tasks.daily_free_gems = false;
                        r.engine.reset_context();
                    }
                }
                r.tick(3000, page, close)?;
                r.tick(80000, HUD, "")?;
            }
        }
        Ok(())
    }
    #[test]
    fn interrupted_transition_and_post_claim_cleanup_never_repeat_an_ad() -> Result<()> {
        let mut r = Replay::new(Task::Chest);
        r.tick(0, HUD, MENU_HUD)?;
        r.cfg.features.auto_daily_tasks = false;
        r.engine.reset_context();
        r.tick(100, HUD, "")?;
        r.tick(1000, MENU_WITH_CHEST, MENU)?;
        let mut r = Replay::new(Task::Gems);
        r.tick(0, HUD, GEM_HUD)?;
        r.tick(1000, SHOP, GEM_AD)?;
        r.engine.reset_context();
        r.cfg.privileges.ad_free_pass = false;
        r.tick(2000, SUCCESS, CONFIRM)?;
        r.tick(2400, TIMER, STORE)?;
        r.tick(80000, HUD, "")?;
        Ok(())
    }
    #[test]
    fn exhausted_chest_needs_confirmation_and_blocks_menu_until_tomorrow() -> Result<()> {
        let mut r = Replay::new(Task::Chest);
        let empty = &[CHEST, SINGLE];
        r.tick(0, HUD, MENU_HUD)?;
        r.tick(1000, MENU_WITH_CHEST, ENTRY)?;
        r.tick(2000, empty, "")?;
        r.tick(2200, READY, CHEST_AD)?;
        r.tick(2600, READY, "")?;
        r.tick(3400, empty, "")?;
        r.tick(3900, SPENT, CHEST)?;
        assert!(!r.engine.daily.chest.exhausted);
        r.tick(70000, HUD, MENU_HUD)?;
        r.tick(71000, MENU_WITH_CHEST, ENTRY)?;
        r.tick(72000, empty, "")?;
        r.tick(72300, empty, "")?;
        r.tick(73000, empty, CHEST)?;
        r.tick(74000, MENU_WITH_CHEST, MENU)?;
        assert!(r.engine.daily.chest.exhausted);
        assert_eq!(r.engine.daily.chest.count, 1);
        r.engine.reset_context();
        r.tick(3600000, HUD, "")?;
        r.engine.daily.day -= 1;
        r.tick(3601000, HUD, MENU_HUD)?;
        Ok(())
    }

    #[test]
    fn fresh_observation_vetoes_timer_missing_ticket_and_all_paid_slots() -> Result<()> {
        for (task, id, page, timer) in [
            (Task::Chest, CHEST_AD, READY, "daily_chest_timer"),
            (Task::Gems, GEM_AD, SHOP, "daily_gem_timer"),
        ] {
            let mut r = Replay::new(task);
            let check = |r: &Replay, markers: &[&str]| {
                target(&r.frame, &r.cfg, id, |key| {
                    Ok(markers.contains(&key).then(|| bounds(key)))
                })
            };
            assert!(check(&r, page)?.is_some());
            let mut cooldown = page.to_vec();
            cooldown.push(timer);
            assert!(check(&r, &cooldown)?.is_none());
            if task == Task::Gems {
                assert!(check(&r, &[STORE, CARD, GEM_AD])?.is_none());
            }
            r.cfg.privileges.ad_free_pass = false;
            assert!(check(&r, page)?.is_none());
            r.cfg.privileges.ad_free_pass = true;
            // Give each paid control the *correct* colour. Geometry must veto
            // it even when a manifest offset has moved a genuine free match.
            for (x, y) in [
                (345, 704),
                (270, 380),
                (405, 380),
                (134, 554),
                (270, 554),
                (405, 554),
                (134, 725),
            ] {
                if (task == Task::Chest) != (x == 345) {
                    continue;
                }
                let moved = Rect { x, y, ..bounds(id) };
                for yy in y..y + moved.height {
                    for xx in x..x + moved.width {
                        let i = ((yy * r.frame.width + xx) * 4) as usize;
                        let rgb = if task == Task::Chest {
                            [145, 226, 148]
                        } else {
                            [233, 201, 130]
                        };
                        r.frame.rgba[i..i + 3].copy_from_slice(&rgb);
                    }
                }
                assert!(
                    target(&r.frame, &r.cfg, id, |key| Ok(page
                        .contains(&key)
                        .then(|| if key == id { moved } else { bounds(key) })))?
                    .is_none()
                );
            }
            r.frame.rgba.fill(100);
            assert!(check(&r, page)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn pre_input_recapture_rejects_changed_pages_and_revoked_privilege() -> Result<()> {
        use crate::vision::template::TemplateCache;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut cfg = AppConfig::load(&root.join("config.example.toml"))?;
        let overrides = tempfile::tempdir()?;
        cfg.templates.override_dir = overrides.path().into();
        cfg.templates.manifest_path = root.join(&cfg.templates.manifest_path);
        cfg.features.auto_daily_tasks = true;
        cfg.tasks.daily_free_gems = true;
        cfg.tasks.daily_treasure_chest = true;
        let mut cache = TemplateCache::load(&cfg.templates)?;
        for (id, ready, timer) in [
            (CHEST_AD, "1797321693821774800", "1797321708021695000"),
            (GEM_AD, "1797321712978200900", "1797321716547380000"),
        ] {
            let capture = |stamp| root.join(format!("captures/client-{stamp}.png"));
            if !capture(ready).try_exists()? {
                continue;
            }
            let load = |stamp| -> Result<FrameBuffer> {
                let image = image::open(capture(stamp))?.into_rgba8();
                let mut f = FrameBuffer {
                    width: image.width(),
                    height: image.height(),
                    rgba: image.into_raw(),
                    gray: Vec::new(),
                };
                assert!(f.refresh_gray());
                assert_eq!(f.strip_wechat_chrome(), 55);
                Ok(f)
            };
            let f = load(ready)?;
            cache.prepare(f.width, f.height)?;
            let bounds = cache
                .detect(id, &f)
                .and_then(|r| cache.action_rect(id, r))
                .ok_or_else(|| AppError::Input(id.into()))?;
            let a = Action {
                id,
                kind: ActionKind::Click,
                bounds,
                x: bounds.x + bounds.width / 2,
                y: bounds.y + bounds.height / 2,
                hold_ms: None,
            };
            cfg.privileges.ad_free_pass = true;
            assert!(current(&f, &cache, &cfg, a)?);
            assert!(!current(&load(timer)?, &cache, &cfg, a)?);
            cfg.privileges.ad_free_pass = false;
            assert!(!current(&f, &cache, &cfg, a)?);
        }
        Ok(())
    }

    #[test]
    fn rejected_input_cannot_authorize_shop() -> Result<()> {
        let mut r = Replay::new(Task::Gems);
        let p = r
            .engine
            .plan(&r.cfg, &r.frame, &mut Screen(HUD), r.start, true)?
            .ok_or_else(|| AppError::Input("missing gem entry".into()))?;
        assert!(
            r.engine
                .finish(p, Err(AppError::Input("cancelled".into())))
                .is_err()
        );
        r.tick(1000, SHOP, STORE)?;
        r.cfg.tasks.daily_treasure_chest = true;
        r.tick(2000, &[GEM_HUD, MENU_HUD, "mail_banner"], "mail_banner")?;
        Ok(())
    }
}
