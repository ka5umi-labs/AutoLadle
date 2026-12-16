//! A round owns the modal even when automatic selection is disabled. Never
//! infer the prize from a final screenshot, or retry after an attempted pick.
use super::{Action, ActionKind, AutomationEngine, View, VisionDetector};
use crate::vision::santa::{Board, Observation};
use std::time::{Duration, Instant};

pub(in crate::engine) const ENTRY: &str = "santa_entry";
pub(super) const ENTITY: &str = "santa_entity";
pub(in crate::engine) const REWARD: &str = "santa_reward_marker";
pub(in crate::engine) const DOUBLE: &str = "santa_reward_x2";
const PICK: &str = "santa_hat";
const SWAPS: usize = 7; // three exchanges, a pause, then four in the recorded variant

#[derive(Debug, Default)]
pub(super) struct Round {
    started: Option<Instant>,
    last: Option<Instant>,
    reveal: Option<usize>,
    prize: Option<usize>,
    settled: bool,
    moving: Option<(usize, usize)>,
    swaps: usize,
    glowing: bool,
    done: bool,
}

impl Round {
    #[cfg(windows)]
    pub(super) fn delay(&self) -> Option<Duration> {
        if self.started.is_none() || self.done {
            None
        } else if self.prize.is_none() {
            Some(Duration::from_millis(65))
        } else {
            Some(Duration::from_millis(16))
        }
    }

    fn advance(&mut self, obs: Observation, now: Instant) -> Result<Option<usize>, &'static str> {
        let start = *self.started.get_or_insert(now);
        if now.duration_since(start) > Duration::from_secs(14) {
            return Err("未确认三帽布局或完整换位，请手动选择");
        }
        let last = self.last.replace(now);
        if self.prize.is_some()
            && last.is_some_and(|t| now.duration_since(t) > Duration::from_millis(150))
        {
            return Err("跟踪中断，请手动选择");
        }
        if !matches!(obs, Observation::Reveal(_)) {
            self.reveal = None;
        }
        let glowing = std::mem::replace(&mut self.glowing, obs == Observation::Selectable);
        match obs {
            Observation::Reveal(i) if self.prize.is_none() => {
                if self.reveal.replace(i) == Some(i) {
                    self.prize = Some(i);
                }
            }
            Observation::Reveal(i) if self.swaps > 0 || self.prize != Some(i) => {
                return Err("帽子已被揭开或礼物位置不一致，停止跟踪");
            }
            Observation::Seated => {
                self.settled = self.prize.is_some();
                self.moving = None;
            }
            Observation::Swap(a, b) if self.settled => {
                if let Some(pair) = self.moving {
                    if pair != (a, b) {
                        return Err("换位之间未确认落位，请手动选择");
                    }
                } else {
                    self.moving = Some((a, b));
                    self.swaps += 1;
                    if self.swaps > SWAPS {
                        return Err("换位次数异常，请手动选择");
                    }
                    self.prize = match self.prize {
                        Some(i) if i == a => Some(b),
                        Some(i) if i == b => Some(a),
                        other => other,
                    };
                }
            }
            Observation::Selectable if glowing => {
                if self.swaps == SWAPS && self.moving.is_none() {
                    return Ok(self.prize);
                }
                return Err("未看全礼物展示或七次换位，请手动选择");
            }
            _ => {}
        }
        Ok(None)
    }
}

#[cfg(windows)]
pub(in crate::engine) fn target_current(
    frame: &super::FrameBuffer,
    cache: &crate::vision::template::TemplateCache,
    cfg: &super::AppConfig,
    action: Action,
) -> bool {
    if !super::enabled(cfg, ENTRY) {
        return false;
    }
    let visible = |id: &str| cache.detect(id, frame).is_some();
    let current = || {
        cache
            .detect(action.id, frame)
            .and_then(|r| cache.action_rect(action.id, r))
            .is_some_and(|r| r.contains(action.x, action.y))
    };
    match action.id {
        PICK => Board::find(frame).is_some_and(|board| {
            board.read() == Observation::Selectable
                && (0..3).any(|i| board.target(i).contains(action.x, action.y))
        }),
        ENTRY => current() && !visible(REWARD) && Board::find(frame).is_none(),
        ENTITY => visible(ENTRY) && current() && !visible(REWARD) && Board::find(frame).is_none(),
        DOUBLE => cfg.privileges.ad_free_pass && visible(REWARD) && current(),
        REWARD => {
            !cfg.privileges.ad_free_pass
                && action.kind == ActionKind::ClickBackdrop
                && visible(REWARD)
                && super::shaded_backdrop(frame, action.bounds, action.x, action.y)
        }
        _ => false,
    }
}

impl AutomationEngine {
    pub(super) fn santa_reward<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
    ) -> super::Result<Option<Action>> {
        self.pending = None;
        let panel = *self.open_panel(REWARD, v.now);
        if !super::enabled(v.c, ENTRY) || panel.actions != 0 || panel.closes != 0 {
            return Ok(None);
        }
        // There is no separate single-claim control in the recordings. The
        // non-ad path only dismisses the reward card via a checked dark corner.
        let action = if !v.c.privileges.ad_free_pass {
            self.dismiss(v, REWARD, None)
        } else if let Some(hit) = v.hit(DOUBLE)? {
            self.panel_click(v, REWARD, DOUBLE, hit)
        } else {
            v.wait_until(v.now + super::PANEL_SETTLE);
            None
        };
        if action.is_some() {
            // The avatar can linger under the reward animation after settlement.
            v.cooldown_on_success = Some(ENTRY);
        }
        Ok(action)
    }

    pub(super) fn santa_panel<D: VisionDetector + ?Sized>(
        &mut self,
        v: &mut View<'_, D>,
        board: &Board<'_>,
    ) -> Option<Action> {
        self.pending = None;
        self.panel = None;
        let round = &mut self.santa;
        if round.done {
            return None;
        }
        if !super::enabled(v.c, ENTRY) {
            round.done = true;
            v.notice(PICK, "圣诞帽自动选择已关闭，请手动完成");
            return None;
        }
        if round.started.is_none() {
            v.notice(PICK, "发现圣诞帽面板，等待礼物展示");
        }
        let before = round.prize;
        match round.advance(board.read(), v.now) {
            Ok(Some(i)) => {
                round.done = true;
                let position = ["上方", "左下", "右下"][i];
                v.notice(PICK, &format!("已跟踪七次换位，准备选择{position}圣诞帽"));
                Self::action(v, PICK, board.target(i), ActionKind::Click)
            }
            Ok(None) => {
                if before.is_none() && round.prize.is_some() {
                    v.notice(PICK, "已定位棒棒糖，正在跟踪换位");
                }
                None
            }
            Err(reason) => {
                round.done = true;
                v.notice(PICK, reason);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Observation::{Reveal, Seated, Selectable, Swap, Unclear};

    #[test]
    fn follows_pairs_instead_of_assuming_a_fixed_permutation() -> Result<(), &'static str> {
        for (start, end) in [(0, 1), (1, 0), (2, 2)] {
            let mut r = Round::default();
            let mut now = Instant::now();
            let mut feed = |obs| {
                now += Duration::from_millis(33);
                r.advance(obs, now)
            };
            for obs in [Reveal(start), Reveal(start), Seated] {
                assert_eq!(feed(obs)?, None);
            }
            for pair in [
                Swap(0, 2),
                Swap(0, 2),
                Swap(1, 2),
                Swap(0, 1),
                Swap(0, 1),
                Swap(1, 2),
                Swap(0, 1),
            ] {
                for obs in [pair, Unclear, pair, Seated] {
                    assert_eq!(feed(obs)?, None);
                }
            }
            assert_eq!(feed(Selectable)?, None);
            assert_eq!(feed(Selectable)?, Some(end));
        }
        Ok(())
    }

    #[test]
    fn missed_frames_or_incomplete_round_never_authorize_a_pick() -> Result<(), &'static str> {
        let mut now = Instant::now();
        for missing in [
            vec![],
            vec![Reveal(1)],
            vec![Reveal(1), Reveal(1), Seated, Swap(1, 2), Seated],
        ] {
            let mut r = Round::default();
            for obs in missing {
                now += Duration::from_millis(33);
                assert_eq!(r.advance(obs, now)?, None);
            }
            assert_eq!(r.advance(Selectable, now)?, None);
            assert!(r.advance(Selectable, now).is_err());
        }
        let mut r = Round::default();
        for obs in [Reveal(0), Reveal(0), Seated, Swap(0, 1)] {
            assert_eq!(r.advance(obs, now)?, None);
        }
        assert!(r.advance(Swap(1, 2), now).is_err());
        assert!(r.advance(Seated, now + Duration::from_millis(200)).is_err());
        Ok(())
    }
}
