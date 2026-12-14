//! Switching houses requires a changed ordinal in the title. The map arrow may
//! stay on screen throughout a switch, including when both cats are travelling.
#[cfg(windows)]
use crate::vision::template::TemplateCache;

use super::{
    Action, ActionKind, AutomationEngine, CAMERA_PAN_SETTLE, CLOSE_INTERVAL, Detection, FOLLOW_TTL,
    FrameBuffer, Instant, PANEL_SETTLE, PendingFollowUp, Result, View, VisionDetector, enabled,
    encloses, safe_scene,
};

const EMPTY_SLOTS: [&str; 3] = [
    "baby_kitty_empty_food",
    "baby_kitty_empty_bag",
    "baby_kitty_empty_vehicle",
];
pub(super) const KITTY_ENTRY: &str = "baby_kitty_entry";
pub(in crate::engine) const KITTY_PAGES: [&str; 3] = [
    "baby_kitty_title",
    "baby_kitty_prepare_tab",
    "baby_kitty_reward_option",
];

#[derive(Clone, Copy, Debug)]
pub(super) struct KittyVisit {
    pub(super) seen: Instant,
    inspected: u32,
    switching_from: Option<[u16; 16]>,
    last_input: Option<Instant>,
    closing: bool,
}

// The title, map and tabs are fixed relative to the center of the game canvas.
// Sample game pixels in the same 562 x 955 reference as the template artwork.
fn pixel(frame: &FrameBuffer, x: i32, y: i32) -> Option<u8> {
    let scale = (f64::from(frame.width) / 562.).min(f64::from(frame.height) / 955.);
    let x = (f64::from(frame.width) / 2. + scale * f64::from(x - 281)).floor() as u32;
    let y = (f64::from(frame.height) / 2. + scale * (f64::from(y) - 477.5)).floor() as u32;
    if x >= frame.width || y >= frame.height {
        return None;
    }
    frame
        .gray
        .get(y as usize * frame.width as usize + x as usize)
        .copied()
}

fn ordinal(frame: &FrameBuffer) -> [u16; 16] {
    let mut mask = [0; 16];
    for (row, bits) in mask.iter_mut().enumerate() {
        for column in 0..16 {
            if pixel(frame, 172 + column * 2, 106 + row as i32 * 2).is_some_and(|v| v >= 220) {
                *bits |= 1 << column;
            }
        }
    }
    mask
}

fn normal_tab_lit(frame: &FrameBuffer) -> bool {
    [(125, 162), (127, 160), (122, 166)]
        .into_iter()
        .all(|(x, y)| pixel(frame, x, y).is_some_and(|gray| gray >= 215))
}

// Recheck after mouse travel and immediately before LEFTDOWN. In particular,
// the pink cancel button occupies the exact former position of the mint button.
#[cfg(windows)]
pub(in crate::engine) fn kitty_target_current(
    frame: &FrameBuffer,
    cache: &TemplateCache,
    action: Action,
) -> bool {
    let visible = |id: &str| cache.detect(id, frame).is_some();
    let owner = visible("baby_kitty_title");
    if action.kind == ActionKind::ClickBackdrop {
        return owner
            && visible(action.id)
            && super::shaded_backdrop(frame, action.bounds, action.x, action.y);
    }
    let Some(target) = cache
        .detect(action.id, frame)
        .and_then(|r| cache.action_rect(action.id, r))
    else {
        return false;
    };
    if !target.contains(action.x, action.y) {
        return false;
    }
    match action.id {
        KITTY_ENTRY | "baby_kitty_reward_option" => !owner,
        "baby_kitty_nest" => {
            !owner
                && !visible("baby_kitty_reward_option")
                && super::same_scene_target(frame, action.bounds, target)
                && safe_scene(frame.width, frame.height)
                    .is_some_and(|scene| encloses(scene, target))
        }
        "baby_kitty_prepare_tab" => owner && normal_tab_lit(frame) && visible("baby_kitty_album"),
        "baby_kitty_next" => owner && normal_tab_lit(frame) && visible("baby_kitty_away"),
        "baby_kitty_depart" => {
            owner && normal_tab_lit(frame) && EMPTY_SLOTS.into_iter().all(visible)
        }
        "baby_kitty_finish" => owner && normal_tab_lit(frame),
        _ => false,
    }
}

impl AutomationEngine {
    pub(super) fn kitty_scene<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        pending: PendingFollowUp,
    ) -> Result<Option<Action>> {
        if v.wait_until(pending.next_observation()) {
            return Ok(None);
        }
        self.pending = Some(PendingFollowUp {
            anchor: None,
            ..pending
        });
        // Both targets require a fresh match within the center of the playable field.
        let Some(scene) = safe_scene(v.frame.width, v.frame.height) else {
            return Ok(None);
        };
        for id in ["baby_kitty_reward_option", "baby_kitty_nest"] {
            if let Some(hit) = v.hit(id)?
                && encloses(scene, hit.rect)
            {
                return Ok(self.scene_click(v, pending, id, hit.rect));
            }
        }
        v.wait_until((v.now + CAMERA_PAN_SETTLE).min(pending.deadline()));
        Ok(None)
    }

    pub(super) fn kitty_panel<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
    ) -> Result<Option<Action>> {
        if !enabled(v.c, KITTY_ENTRY) {
            self.kitty = None;
            return Ok(None);
        }
        let visit = self.kitty.get_or_insert(KittyVisit {
            seen: v.now,
            inspected: 1,
            switching_from: None,
            last_input: None,
            closing: false,
        });
        visit.seen = v.now;
        if visit
            .last_input
            .is_some_and(|at| v.wait_until(at + PANEL_SETTLE))
        {
            return Ok(None);
        }
        let normal = normal_tab_lit(v.frame);
        if visit.closing {
            return Ok(self.kitty_close(v));
        }
        // Normalized template correlation also recognizes dimmed controls. The
        // selected cream-colored Normal tab must be lit before any panel input.
        if !normal {
            for id in ["baby_kitty_photo", "baby_kitty_magnet"] {
                if v.visible(id)? {
                    let p = self.open_panel(id, v.now);
                    if v.wait_until(p.started + PANEL_SETTLE) {
                        return Ok(None);
                    }
                    return Ok(self.dismiss(v, id, None));
                }
            }
            return Ok(self.kitty_wait(v));
        }
        if let Some(prior) = visit.switching_from {
            let changed: u32 = ordinal(v.frame)
                .iter()
                .zip(prior)
                .map(|(a, b)| (a ^ b).count_ones())
                .sum();
            if changed < 12 {
                // Allow delayed switches to finish without issuing another arrow click.
                if let Some(at) = visit.last_input
                    && v.wait_until(at + FOLLOW_TTL)
                {
                    return Ok(None);
                }
                return Ok(self.kitty_close(v));
            }
            visit.inspected += 1;
            visit.switching_from = None;
            self.panel = None;
        }
        if v.visible("baby_kitty_away")? {
            if self
                .kitty
                .is_some_and(|k| k.inspected >= v.c.tasks.baby_kitty_trips)
            {
                return Ok(self.kitty_close(v));
            }
            if let Some(hit) = v.hit("baby_kitty_next")?
                && encloses(v.region(78, 24, 18, 14), hit.rect)
            {
                let action = self.kitty_click(v, "baby_kitty_next", hit);
                if action.is_some()
                    && let Some(k) = &mut self.kitty
                {
                    k.switching_from = Some(ordinal(v.frame));
                }
                return Ok(action);
            }
        } else if v.visible("baby_kitty_album")? {
            if let Some(hit) = v.hit("baby_kitty_prepare_tab")? {
                return Ok(self.kitty_click(v, "baby_kitty_prepare_tab", hit));
            }
        } else {
            if let Some(hit) = v.hit("baby_kitty_finish")? {
                return Ok(self.kitty_click(v, "baby_kitty_finish", hit));
            }
            if let Some(hit) = v.hit("baby_kitty_depart")? {
                for slot in EMPTY_SLOTS {
                    if !v.visible(slot)? {
                        return Ok(self.kitty_wait(v));
                    }
                }
                return Ok(self.kitty_click(v, "baby_kitty_depart", hit));
            }
        }
        Ok(self.kitty_wait(v))
    }

    fn kitty_wait<D: VisionDetector + ?Sized>(&mut self, v: &mut View<'_, D>) -> Option<Action> {
        let p = self.open_panel("baby_kitty_transition", v.now);
        if v.wait_until(p.started + FOLLOW_TTL) {
            return None;
        }
        self.kitty_close(v)
    }

    fn kitty_close<D: VisionDetector + ?Sized>(&mut self, v: &mut View<'_, D>) -> Option<Action> {
        if let Some(visit) = &mut self.kitty {
            visit.closing = true;
        }
        self.dismiss(v, "baby_kitty_title", None)
    }

    fn kitty_click<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        id: &'static str,
        hit: Detection,
    ) -> Option<Action> {
        let p = self.open_panel(id, v.now);
        if p.actions >= 3 {
            return self.kitty_close(v);
        }
        if !p.settled(v, CLOSE_INTERVAL) {
            return None;
        }
        let action = self.panel_click(v, id, id, hit);
        if action.is_some()
            && let Some(visit) = &mut self.kitty
        {
            visit.last_input = Some(v.now);
        }
        action
    }
}
