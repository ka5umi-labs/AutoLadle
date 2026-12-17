//! Bidirectional mapping between `AppConfig`/backend events and Slint UI properties.
use std::path::PathBuf;

use crate::{
    config::{AppConfig, UpgradeMode},
    error::{AppError, Result},
};
use slint::SharedString;

use super::generated::{AppState, TemplateRow};

pub(super) fn parse_u64_field(label: &str, text: &str) -> Result<u64> {
    text.trim()
        .parse::<u64>()
        .map_err(|_| AppError::Config(format!("{label} 须为非负整数")))
}

pub(super) fn parse_u32_field(label: &str, text: &str) -> Result<u32> {
    text.trim()
        .parse::<u32>()
        .map_err(|_| AppError::Config(format!("{label} 须为非负整数")))
}

pub(super) fn nudge_u64(current: &str, fallback: u64, delta: i64, min: u64, max: u64) -> u64 {
    let base = current.trim().parse::<u64>().unwrap_or(fallback);
    let next = if delta < 0 {
        base.saturating_sub(delta.unsigned_abs())
    } else {
        base.saturating_add(delta.unsigned_abs())
    };
    next.clamp(min, max)
}

pub(super) fn nudge_u32(current: &str, fallback: u32, delta: i64, min: u32, max: u32) -> u32 {
    let base = u64::from(current.trim().parse::<u32>().unwrap_or(fallback));
    let next = if delta < 0 {
        base.saturating_sub(delta.unsigned_abs())
    } else {
        base.saturating_add(delta.unsigned_abs())
    };
    let clamped = next.clamp(u64::from(min), u64::from(max));
    u32::try_from(clamped).unwrap_or(max)
}

pub(super) fn split_window_info(info: &str) -> (String, String, bool) {
    let locked = !info.starts_with("未锁定") && !info.starts_with("等待");
    let mut lines = info.lines();
    let line1 = lines.next().unwrap_or(info).to_owned();
    let line2 = lines.collect::<Vec<_>>().join("  ");
    (line1, line2, locked)
}

pub(super) fn parse_template_row(entry: &str) -> TemplateRow {
    let missing = entry.contains("缺失");
    let overridden = entry.contains("覆盖生效");
    let parts: Vec<&str> = entry.split(" · ").collect();
    if parts.len() == 5 {
        let ad_free = parts[4].contains("是");
        TemplateRow {
            id: SharedString::from(parts[0]),
            state: SharedString::from(parts[1]),
            anchor: SharedString::from(parts[2]),
            threshold: SharedString::from(parts[3]),
            ad_free,
            missing,
            overridden,
            raw: SharedString::from(entry),
        }
    } else {
        TemplateRow {
            id: SharedString::new(),
            state: SharedString::new(),
            anchor: SharedString::new(),
            threshold: SharedString::new(),
            ad_free: false,
            missing,
            overridden,
            raw: SharedString::from(entry),
        }
    }
}

pub(super) fn format_elapsed(secs: u64) -> String {
    format!("+{:02}:{:02}", secs / 60, secs % 60)
}

pub(super) fn push_active_summary(state: &AppState<'_>, active: &AppConfig) {
    state.set_active_ad_free(active.privileges.ad_free_pass);
    state.set_active_upgrade_tag(SharedString::from(match active.upgrade.mode {
        UpgradeMode::LongPress => "升级：持续长按",
        UpgradeMode::Click => "升级：单击",
    }));
    state.set_active_travel_max_cats(active.tasks.travel_max_cats.to_string().into());
    state.set_active_travel_enabled(active.features.auto_daily_tasks && active.tasks.travel_agency);
    state.set_active_baby_kitty_trips(active.tasks.baby_kitty_trips.to_string().into());
    state.set_active_baby_kitty_enabled(
        active.features.auto_daily_tasks && active.tasks.baby_kitty_home,
    );
    state.set_active_daily_chest_enabled(
        active.features.auto_daily_tasks
            && active.privileges.ad_free_pass
            && active.tasks.daily_treasure_chest,
    );
    state.set_active_daily_gems_enabled(
        active.features.auto_daily_tasks
            && active.privileges.ad_free_pass
            && active.tasks.daily_free_gems,
    );
    state.set_active_blackbox_enabled(active.diagnostics.flight_recorder_enabled);
    state.set_active_hotkey_mark(active.hotkeys.mark_incident.as_str().into());
    state.set_active_hotkey_toggle(SharedString::from(active.hotkeys.toggle_pause.as_str()));
    state.set_active_hotkey_exit(SharedString::from(active.hotkeys.safe_exit.as_str()));
    state.set_active_hotkey_capture(SharedString::from(active.hotkeys.quick_capture.as_str()));
}

pub(super) fn push_draft_to_ui(state: &AppState<'_>, cfg: &AppConfig) {
    state.set_draft_ad_free_pass(cfg.privileges.ad_free_pass);

    let f = &cfg.features;
    state.set_draft_auto_upgrade(f.auto_upgrade);
    state.set_draft_auto_recipe_upgrade(f.auto_recipe_upgrade);
    state.set_draft_auto_collect_dishes(f.auto_collect_dishes);
    state.set_draft_auto_daily_tasks(f.auto_daily_tasks);
    state.set_draft_auto_random_events(f.auto_random_events);
    state.set_draft_auto_popup_recovery(f.auto_popup_recovery);

    let up = &cfg.upgrade;
    state.set_draft_upgrade_long_press(matches!(up.mode, UpgradeMode::LongPress));
    let clamped_probe = i32::try_from(up.long_press_min_ms.clamp(250, 2000)).unwrap_or(450);
    state.set_draft_long_press_min_ms(clamped_probe);
    state.set_draft_upgrade_cooldown_ms(SharedString::from(up.cooldown_ms.to_string()));

    let t = &cfg.tasks;
    state.set_draft_task_daily_treasure_chest(t.daily_treasure_chest);
    state.set_draft_task_daily_free_gems(t.daily_free_gems);
    state.set_draft_task_daily_mission(t.daily_mission);
    state.set_draft_task_achievement(t.achievement);
    state.set_draft_task_mail_or_gift(t.mail_or_gift);
    state.set_draft_task_travel_agency(t.travel_agency);
    state.set_draft_task_travel_max_cats(t.travel_max_cats.to_string().into());
    state.set_draft_task_baby_kitty_home(t.baby_kitty_home);
    state.set_draft_task_baby_kitty_trips(t.baby_kitty_trips.to_string().into());

    let r = &cfg.random_events;
    state.set_draft_event_hot_air_balloon(r.hot_air_balloon);
    state.set_draft_event_cat_gift(r.cat_gift);
    state.set_draft_event_cat_play(r.cat_play);
    state.set_draft_map_santa_hat(cfg.map_events.santa_hat);
    state.set_draft_map_fairy_bottle(cfg.map_events.fairy_bottle);
    state.set_draft_event_camera_mission(r.camera_mission);
    state.set_draft_event_cat_feed(r.cat_feed);
    state.set_draft_event_recipe_bubble(r.recipe_bubble);
    state.set_draft_event_frog_prince(r.frog_prince);
    state.set_draft_event_butterfly(r.butterfly);
    state.set_draft_event_event_snail(r.event_snail);
    state.set_draft_event_offline_reward(r.offline_reward);
    state.set_draft_event_jar_fairy(r.jar_fairy);
    state.set_draft_event_double_reward(r.double_reward);

    let a = &cfg.anti_detect;
    state.set_draft_scan_min_ms(SharedString::from(a.scan_interval_min_ms.to_string()));
    state.set_draft_scan_max_ms(SharedString::from(a.scan_interval_max_ms.to_string()));
    let margin_pct = (a.click_inner_margin_ratio * 100.0).round() as i32;
    state.set_draft_click_margin_pct(margin_pct.clamp(0, 49));
    state.set_draft_smooth_move(a.smooth_move);
    state.set_draft_smooth_move_steps(SharedString::from(a.smooth_move_steps.to_string()));
    state.set_draft_micro_break_enabled(a.micro_break_enabled);
    state.set_draft_micro_break_interval_secs(SharedString::from(
        a.micro_break_interval_secs.to_string(),
    ));
    state.set_draft_micro_break_min_ms(SharedString::from(a.micro_break_min_ms.to_string()));
    state.set_draft_micro_break_max_ms(SharedString::from(a.micro_break_max_ms.to_string()));

    let w = &cfg.window;
    state.set_draft_window_process(SharedString::from(w.process_name.as_str()));
    state.set_draft_window_title(SharedString::from(w.title_keyword.as_str()));
    state.set_draft_window_class(SharedString::from(w.class_filter.as_deref().unwrap_or("")));
    state.set_draft_window_require_fg(w.require_foreground);
    state.set_draft_window_auto_resize(w.auto_resize);
    state.set_draft_window_target_w(SharedString::from(w.target_client_width.to_string()));
    state.set_draft_window_target_h(SharedString::from(w.target_client_height.to_string()));

    state.set_draft_hotkey_mark(cfg.hotkeys.mark_incident.as_str().into());
    state.set_draft_flight_recorder_enabled(cfg.diagnostics.flight_recorder_enabled);
    state.set_draft_ring_buffer_frames(cfg.diagnostics.ring_buffer_frames.to_string().into());
    state.set_draft_stall_scan_threshold(cfg.diagnostics.stall_scan_threshold.to_string().into());
    state.set_draft_auto_dump_cooldown_secs(
        cfg.diagnostics.auto_dump_cooldown_secs.to_string().into(),
    );
    state.set_draft_output_dir(cfg.diagnostics.output_dir.to_string_lossy().as_ref().into());
    state.set_draft_max_disk_mb(cfg.diagnostics.max_disk_mb.to_string().into());
    state.set_draft_recording_fps(cfg.diagnostics.recording_fps.to_string().into());
    state.set_draft_recording_max_secs(cfg.diagnostics.recording_max_secs.to_string().into());
    state.set_draft_recording_export_mp4(cfg.diagnostics.recording_export_mp4);
    let h = &cfg.hotkeys;
    state.set_draft_hotkey_toggle(SharedString::from(h.toggle_pause.as_str()));
    state.set_draft_hotkey_exit(SharedString::from(h.safe_exit.as_str()));
    state.set_draft_hotkey_capture(SharedString::from(h.quick_capture.as_str()));

    let tpl = &cfg.templates;
    state.set_draft_manifest_path(SharedString::from(
        tpl.manifest_path.to_string_lossy().as_ref(),
    ));
    state.set_draft_override_dir(SharedString::from(
        tpl.override_dir.to_string_lossy().as_ref(),
    ));
    state.set_draft_calibration_enabled(tpl.calibration_enabled);
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct SliderTouches {
    pub(super) long_press_min_ms: bool,
    pub(super) click_margin_pct: bool,
}

pub(super) fn read_draft_from_ui(
    state: &AppState<'_>,
    base: &AppConfig,
    touches: SliderTouches,
) -> Result<AppConfig> {
    let mut cfg = base.clone();

    cfg.privileges.ad_free_pass = state.get_draft_ad_free_pass();

    cfg.features.auto_upgrade = state.get_draft_auto_upgrade();
    cfg.features.auto_recipe_upgrade = state.get_draft_auto_recipe_upgrade();
    cfg.features.auto_collect_dishes = state.get_draft_auto_collect_dishes();
    cfg.features.auto_daily_tasks = state.get_draft_auto_daily_tasks();
    cfg.features.auto_random_events = state.get_draft_auto_random_events();
    cfg.features.auto_popup_recovery = state.get_draft_auto_popup_recovery();

    cfg.upgrade.mode = if state.get_draft_upgrade_long_press() {
        UpgradeMode::LongPress
    } else {
        UpgradeMode::Click
    };
    let slider_ms = u64::try_from(state.get_draft_long_press_min_ms().clamp(250, 2000))
        .unwrap_or(base.upgrade.long_press_min_ms);
    if touches.long_press_min_ms || slider_ms != base.upgrade.long_press_min_ms.clamp(250, 2000) {
        cfg.upgrade.long_press_min_ms = slider_ms;
        cfg.upgrade.long_press_max_ms = cfg.upgrade.long_press_max_ms.max(slider_ms);
    }
    cfg.upgrade.cooldown_ms =
        parse_u64_field("升级冷却", state.get_draft_upgrade_cooldown_ms().as_str())?;

    cfg.tasks.daily_treasure_chest = state.get_draft_task_daily_treasure_chest();
    cfg.tasks.daily_free_gems = state.get_draft_task_daily_free_gems();
    cfg.tasks.daily_mission = state.get_draft_task_daily_mission();
    cfg.tasks.achievement = state.get_draft_task_achievement();
    cfg.tasks.mail_or_gift = state.get_draft_task_mail_or_gift();
    cfg.tasks.travel_agency = state.get_draft_task_travel_agency();
    cfg.tasks.travel_max_cats = parse_u32_field(
        "同时派出小猫",
        state.get_draft_task_travel_max_cats().as_str(),
    )?;
    cfg.tasks.baby_kitty_home = state.get_draft_task_baby_kitty_home();
    cfg.tasks.baby_kitty_trips = parse_u32_field(
        "小奶猫的家巡检次数",
        state.get_draft_task_baby_kitty_trips().as_str(),
    )?;

    cfg.random_events.hot_air_balloon = state.get_draft_event_hot_air_balloon();
    cfg.random_events.cat_gift = state.get_draft_event_cat_gift();
    cfg.random_events.cat_play = state.get_draft_event_cat_play();
    cfg.map_events.santa_hat = state.get_draft_map_santa_hat();
    cfg.map_events.fairy_bottle = state.get_draft_map_fairy_bottle();
    cfg.random_events.camera_mission = state.get_draft_event_camera_mission();
    cfg.random_events.cat_feed = state.get_draft_event_cat_feed();
    cfg.random_events.recipe_bubble = state.get_draft_event_recipe_bubble();
    cfg.random_events.frog_prince = state.get_draft_event_frog_prince();
    cfg.random_events.butterfly = state.get_draft_event_butterfly();
    cfg.random_events.event_snail = state.get_draft_event_event_snail();
    cfg.random_events.offline_reward = state.get_draft_event_offline_reward();
    cfg.random_events.jar_fairy = state.get_draft_event_jar_fairy();
    cfg.random_events.double_reward = state.get_draft_event_double_reward();

    cfg.anti_detect.scan_interval_min_ms =
        parse_u64_field("最短扫描间隔", state.get_draft_scan_min_ms().as_str())?;
    cfg.anti_detect.scan_interval_max_ms =
        parse_u64_field("最长扫描间隔", state.get_draft_scan_max_ms().as_str())?;
    let slider_pct = state.get_draft_click_margin_pct().clamp(0, 49);
    let base_pct =
        ((base.anti_detect.click_inner_margin_ratio * 100.0).round() as i32).clamp(0, 49);
    if touches.click_margin_pct || slider_pct != base_pct {
        cfg.anti_detect.click_inner_margin_ratio = (slider_pct as f32) / 100.0;
    }
    cfg.anti_detect.smooth_move = state.get_draft_smooth_move();
    cfg.anti_detect.smooth_move_steps =
        parse_u32_field("移动步数", state.get_draft_smooth_move_steps().as_str())?;
    cfg.anti_detect.micro_break_enabled = state.get_draft_micro_break_enabled();
    cfg.anti_detect.micro_break_interval_secs = parse_u64_field(
        "休息间隔",
        state.get_draft_micro_break_interval_secs().as_str(),
    )?;
    cfg.anti_detect.micro_break_min_ms =
        parse_u64_field("最短休息", state.get_draft_micro_break_min_ms().as_str())?;
    cfg.anti_detect.micro_break_max_ms =
        parse_u64_field("最长休息", state.get_draft_micro_break_max_ms().as_str())?;

    cfg.window.process_name = state.get_draft_window_process().into();
    cfg.window.title_keyword = state.get_draft_window_title().into();
    let class = state.get_draft_window_class();
    cfg.window.class_filter = (!class.is_empty()).then(|| class.into());
    cfg.window.require_foreground = state.get_draft_window_require_fg();
    cfg.window.auto_resize = state.get_draft_window_auto_resize();
    cfg.window.target_client_width =
        parse_u32_field("目标宽度", state.get_draft_window_target_w().as_str())?;
    cfg.window.target_client_height =
        parse_u32_field("目标高度", state.get_draft_window_target_h().as_str())?;

    cfg.hotkeys.mark_incident = state.get_draft_hotkey_mark().into();
    cfg.diagnostics.flight_recorder_enabled = state.get_draft_flight_recorder_enabled();
    cfg.diagnostics.ring_buffer_frames =
        parse_u32_field("缓冲帧数", state.get_draft_ring_buffer_frames().as_str())?;
    cfg.diagnostics.stall_scan_threshold = parse_u32_field(
        "停滞扫描次数（0 关闭）",
        state.get_draft_stall_scan_threshold().as_str(),
    )?;
    cfg.diagnostics.auto_dump_cooldown_secs = parse_u64_field(
        "自动导出冷却（秒）",
        state.get_draft_auto_dump_cooldown_secs().as_str(),
    )?;
    cfg.diagnostics.output_dir = PathBuf::from(state.get_draft_output_dir().as_str());
    cfg.diagnostics.max_disk_mb =
        parse_u64_field("磁盘配额（MiB）", state.get_draft_max_disk_mb().as_str())?;
    cfg.diagnostics.recording_fps =
        parse_u32_field("补采帧率（FPS）", state.get_draft_recording_fps().as_str())?;
    cfg.diagnostics.recording_max_secs = parse_u64_field(
        "最长录制时间（秒）",
        state.get_draft_recording_max_secs().as_str(),
    )?;
    cfg.diagnostics.recording_export_mp4 = state.get_draft_recording_export_mp4();
    cfg.hotkeys.toggle_pause = state.get_draft_hotkey_toggle().into();
    cfg.hotkeys.safe_exit = state.get_draft_hotkey_exit().into();
    cfg.hotkeys.quick_capture = state.get_draft_hotkey_capture().into();

    cfg.templates.manifest_path = PathBuf::from(state.get_draft_manifest_path().as_str());
    cfg.templates.override_dir = PathBuf::from(state.get_draft_override_dir().as_str());
    cfg.templates.calibration_enabled = state.get_draft_calibration_enabled();

    Ok(cfg)
}

fn commit_nudge(current: &str, next: String, set: impl FnOnce(SharedString)) -> bool {
    if current == next {
        return false;
    }
    set(SharedString::from(next));
    true
}

pub(super) fn apply_nudge(state: &AppState<'_>, base: &AppConfig, field: &str, delta: i32) -> bool {
    let delta = i64::from(delta);
    match field {
        "ring_buffer_frames" => {
            let cur = state.get_draft_ring_buffer_frames();
            let val = nudge_u32(
                cur.as_str(),
                base.diagnostics.ring_buffer_frames,
                delta,
                4,
                60,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_ring_buffer_frames(s);
            })
        }
        "stall_scan_threshold" => {
            let cur = state.get_draft_stall_scan_threshold();
            let val = nudge_u32(
                cur.as_str(),
                base.diagnostics.stall_scan_threshold,
                delta,
                0,
                600,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_stall_scan_threshold(s);
            })
        }
        "auto_dump_cooldown_secs" => {
            let cur = state.get_draft_auto_dump_cooldown_secs();
            let val = nudge_u64(
                cur.as_str(),
                base.diagnostics.auto_dump_cooldown_secs,
                delta,
                1,
                3600,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_auto_dump_cooldown_secs(s);
            })
        }
        "max_disk_mb" => {
            let cur = state.get_draft_max_disk_mb();
            let val = nudge_u64(cur.as_str(), base.diagnostics.max_disk_mb, delta, 32, 16384);
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_max_disk_mb(s);
            })
        }
        "recording_fps" => {
            let cur = state.get_draft_recording_fps();
            let val = nudge_u32(cur.as_str(), base.diagnostics.recording_fps, delta, 1, 15);
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_recording_fps(s);
            })
        }
        "recording_max_secs" => {
            let cur = state.get_draft_recording_max_secs();
            let val = nudge_u64(
                cur.as_str(),
                base.diagnostics.recording_max_secs,
                delta,
                10,
                3600,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_recording_max_secs(s);
            })
        }

        "upgrade_cooldown_ms" => {
            let cur = state.get_draft_upgrade_cooldown_ms();
            let val = nudge_u64(cur.as_str(), base.upgrade.cooldown_ms, delta, 100, 600_000);
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_upgrade_cooldown_ms(s);
            })
        }
        "scan_interval_min_ms" => {
            let cur = state.get_draft_scan_min_ms();
            let val = nudge_u64(
                cur.as_str(),
                base.anti_detect.scan_interval_min_ms,
                delta,
                80,
                120_000,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_scan_min_ms(s);
            })
        }
        "scan_interval_max_ms" => {
            let cur = state.get_draft_scan_max_ms();
            let val = nudge_u64(
                cur.as_str(),
                base.anti_detect.scan_interval_max_ms,
                delta,
                80,
                120_000,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_scan_max_ms(s);
            })
        }
        "travel_max_cats" => {
            let cur = state.get_draft_task_travel_max_cats();
            let val = nudge_u32(cur.as_str(), base.tasks.travel_max_cats, delta, 1, 10);
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_task_travel_max_cats(s);
            })
        }
        "baby_kitty_trips" => {
            let cur = state.get_draft_task_baby_kitty_trips();
            let val = nudge_u32(cur.as_str(), base.tasks.baby_kitty_trips, delta, 1, 10);
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_task_baby_kitty_trips(s);
            })
        }
        "smooth_move_steps" => {
            let cur = state.get_draft_smooth_move_steps();
            let val = nudge_u32(
                cur.as_str(),
                base.anti_detect.smooth_move_steps,
                delta,
                1,
                128,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_smooth_move_steps(s);
            })
        }
        "micro_break_interval_secs" => {
            let cur = state.get_draft_micro_break_interval_secs();
            let val = nudge_u64(
                cur.as_str(),
                base.anti_detect.micro_break_interval_secs,
                delta,
                1,
                86_400,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_micro_break_interval_secs(s);
            })
        }
        "micro_break_min_ms" => {
            let cur = state.get_draft_micro_break_min_ms();
            let val = nudge_u64(
                cur.as_str(),
                base.anti_detect.micro_break_min_ms,
                delta,
                1,
                600_000,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_micro_break_min_ms(s);
            })
        }
        "micro_break_max_ms" => {
            let cur = state.get_draft_micro_break_max_ms();
            let val = nudge_u64(
                cur.as_str(),
                base.anti_detect.micro_break_max_ms,
                delta,
                1,
                600_000,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_micro_break_max_ms(s);
            })
        }
        "target_client_width" => {
            let cur = state.get_draft_window_target_w();
            let val = nudge_u32(
                cur.as_str(),
                base.window.target_client_width,
                delta,
                100,
                8192,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_window_target_w(s);
            })
        }
        "target_client_height" => {
            let cur = state.get_draft_window_target_h();
            let val = nudge_u32(
                cur.as_str(),
                base.window.target_client_height,
                delta,
                100,
                8192,
            );
            commit_nudge(cur.as_str(), val.to_string(), |s| {
                state.set_draft_window_target_h(s);
            })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_structured_and_fallback_template_status() {
        let ready = parse_template_row("upgrade · 已就绪 · BottomLeft · 阈值 0.86 · 需免广告 否");
        assert_eq!(ready.id.as_str(), "upgrade");
        assert_eq!(ready.state.as_str(), "已就绪");
        assert_eq!(ready.anchor.as_str(), "BottomLeft");
        assert_eq!(ready.threshold.as_str(), "阈值 0.86");
        assert!(!ready.ad_free);
        assert!(!ready.missing);
        assert!(!ready.overridden);

        let missing = parse_template_row("jar_fairy · 缺失 · Full · 阈值 0.88 · 需免广告 是");
        assert!(missing.missing);
        assert!(missing.ad_free);

        let overridden =
            parse_template_row("collect_dishes · 覆盖生效 · BottomLeft · 阈值 0.84 · 需免广告 否");
        assert!(overridden.overridden);
        assert!(!overridden.missing);

        let raw = parse_template_row("unexpected format line");
        assert_eq!(raw.id.as_str(), "");
        assert_eq!(raw.raw.as_str(), "unexpected format line");
    }

    #[test]
    fn splits_window_status_and_detects_lock() {
        let (l1, l2, locked) = split_window_info("未锁定窗口：未找到匹配窗口");
        assert!(!locked);
        assert_eq!(l1, "未锁定窗口：未找到匹配窗口");
        assert_eq!(l2, "");

        let (l1, l2, locked) = split_window_info(
            "猫咪和汤  ·  WeChatAppEx  ·  PID 1234\n客户区 720 × 1280 px  ·  DPI 96 (100%)  ·  前景",
        );
        assert!(locked);
        assert!(l1.contains("PID 1234"));
        assert!(l2.contains("720 × 1280"));
    }

    #[test]
    fn numeric_parsing_and_nudging_clamp_safely() {
        assert_eq!(parse_u64_field("冷却", " 1600 ").ok(), Some(1600));
        assert!(parse_u64_field("冷却", "").is_err());
        assert!(parse_u64_field("冷却", "-10").is_err());
        assert!(parse_u32_field("步数", "abc").is_err());

        assert_eq!(nudge_u64("100", 800, -50, 80, 120_000), 80);
        assert_eq!(nudge_u64("bad", 800, 50, 80, 120_000), 850);
        assert_eq!(nudge_u32("1", 5, -5, 1, 128), 1);
        assert_eq!(nudge_u32("127", 5, 10, 1, 128), 128);
    }

    #[test]
    fn elapsed_formatting_handles_zero_and_hours() {
        assert_eq!(format_elapsed(0), "+00:00");
        assert_eq!(format_elapsed(65), "+01:05");
        assert_eq!(format_elapsed(3661), "+61:01");
    }
}
