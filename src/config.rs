use crate::error::{AppError, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// Canonical (modifier mask, virtual key); MOD_NOREPEAT is a registration
/// policy, not part of the binding identity. The final token must be F1..F12.
pub fn parse_hotkey(text: &str) -> Result<(u32, u32)> {
    let invalid = || {
        AppError::Platform(format!(
            "Invalid hotkey {text:?}; expected [Ctrl+][Alt+][Shift+]F1..F12"
        ))
    };
    let mut tokens = text.split('+').map(str::trim);
    let key = tokens.next_back().ok_or_else(invalid)?;
    let vk = (1..=12u32)
        .find(|n| key.eq_ignore_ascii_case(&format!("F{n}")))
        .ok_or_else(invalid)?
        + 0x70
        - 1;
    let mut modifiers = 0;
    for s in tokens {
        let m = if s.eq_ignore_ascii_case("ctrl") {
            2
        } else if s.eq_ignore_ascii_case("alt") {
            1
        } else if s.eq_ignore_ascii_case("shift") {
            4
        } else {
            return Err(invalid());
        };
        if modifiers & m != 0 {
            return Err(invalid());
        }
        modifiers |= m;
    }
    Ok((modifiers, vk))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpgradeMode {
    Click,
    #[default]
    LongPress,
}
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub privileges: Privileges,
    pub features: Features,
    pub upgrade: Upgrade,
    pub tasks: Tasks,
    pub random_events: RandomEvents,
    pub map_events: MapEvents,
    pub anti_detect: AntiDetect,
    pub window: Window,
    pub hotkeys: Hotkeys,
    pub diagnostics: Diagnostics,
    pub templates: Templates,
}
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Privileges {
    pub ad_free_pass: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Features {
    pub auto_upgrade: bool,
    pub auto_recipe_upgrade: bool,
    pub auto_collect_dishes: bool,
    pub auto_daily_tasks: bool,
    pub auto_random_events: bool,
    pub auto_popup_recovery: bool,
}
impl Default for Features {
    fn default() -> Self {
        Self {
            auto_upgrade: true,
            auto_recipe_upgrade: true,
            auto_collect_dishes: true,
            auto_daily_tasks: true,
            auto_random_events: true,
            auto_popup_recovery: true,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Upgrade {
    pub mode: UpgradeMode,
    pub long_press_min_ms: u64,
    pub long_press_max_ms: u64,
    pub cooldown_ms: u64,
}
impl Default for Upgrade {
    fn default() -> Self {
        Self {
            mode: UpgradeMode::LongPress,
            long_press_min_ms: 450,
            long_press_max_ms: 900,
            cooldown_ms: 1600,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tasks {
    pub daily_treasure_chest: bool,
    pub daily_free_gems: bool,
    pub daily_mission: bool,
    pub achievement: bool,
    pub mail_or_gift: bool,
    pub travel_agency: bool,
    pub travel_max_cats: u32,
    pub baby_kitty_home: bool,
    pub baby_kitty_trips: u32,
}
impl Default for Tasks {
    fn default() -> Self {
        Self {
            daily_treasure_chest: false,
            daily_free_gems: false,
            daily_mission: true,
            achievement: true,
            mail_or_gift: true,
            travel_agency: true,
            travel_max_cats: 3,
            baby_kitty_home: true,
            baby_kitty_trips: 3,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RandomEvents {
    pub butterfly: bool,
    pub event_snail: bool,
    pub offline_reward: bool,
    pub recipe_bubble: bool,
    pub cat_feed: bool,
    pub cat_gift: bool,
    pub cat_play: bool,
    pub hot_air_balloon: bool,
    pub camera_mission: bool,
    pub frog_prince: bool,
    pub jar_fairy: bool,
    pub double_reward: bool,
}
impl Default for RandomEvents {
    fn default() -> Self {
        Self {
            butterfly: false,
            event_snail: false,
            offline_reward: false,
            recipe_bubble: true,
            cat_feed: true,
            cat_gift: true,
            cat_play: true,
            hot_air_balloon: true,
            camera_mission: true,
            frog_prince: false,
            jar_fairy: false,
            double_reward: false,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MapEvents {
    pub santa_hat: bool,
    pub fairy_bottle: bool,
}
impl Default for MapEvents {
    fn default() -> Self {
        Self {
            santa_hat: true,
            fairy_bottle: false,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AntiDetect {
    pub scan_interval_min_ms: u64,
    pub scan_interval_max_ms: u64,
    pub click_inner_margin_ratio: f32,
    pub smooth_move: bool,
    pub smooth_move_steps: u32,
    pub micro_break_enabled: bool,
    pub micro_break_interval_secs: u64,
    pub micro_break_min_ms: u64,
    pub micro_break_max_ms: u64,
}
impl Default for AntiDetect {
    fn default() -> Self {
        Self {
            scan_interval_min_ms: 800,
            scan_interval_max_ms: 1500,
            click_inner_margin_ratio: 0.18,
            smooth_move: true,
            smooth_move_steps: 5,
            micro_break_enabled: true,
            micro_break_interval_secs: 300,
            micro_break_min_ms: 2200,
            micro_break_max_ms: 5500,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub process_name: String,
    pub title_keyword: String,
    pub require_foreground: bool,
    pub auto_resize: bool,
    pub target_client_width: u32,
    pub target_client_height: u32,
    pub class_filter: Option<String>,
}
impl Default for Window {
    fn default() -> Self {
        Self {
            process_name: "WeChatAppEx".into(),
            title_keyword: "猫咪和汤".into(),
            require_foreground: true,
            auto_resize: false,
            target_client_width: 720,
            target_client_height: 1280,
            class_filter: None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hotkeys {
    pub toggle_pause: String,
    pub safe_exit: String,
    pub mark_incident: String,
    pub quick_capture: String,
}
impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            toggle_pause: "F8".into(),
            safe_exit: "F9".into(),
            mark_incident: "F11".into(),
            quick_capture: "F10".into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Diagnostics {
    pub flight_recorder_enabled: bool,
    pub ring_buffer_frames: u32,
    pub stall_scan_threshold: u32,
    pub auto_dump_cooldown_secs: u64,
    pub output_dir: PathBuf,
    pub max_disk_mb: u64,
    pub recording_fps: u32,
    pub recording_max_secs: u64,
    pub recording_export_mp4: bool,
}
impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            flight_recorder_enabled: true,
            ring_buffer_frames: 20,
            stall_scan_threshold: 20,
            auto_dump_cooldown_secs: 15,
            output_dir: "diagnostics".into(),
            max_disk_mb: 512,
            recording_fps: 4,
            recording_max_secs: 300,
            recording_export_mp4: true,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Templates {
    pub manifest_path: PathBuf,
    pub override_dir: PathBuf,
    pub calibration_enabled: bool,
}
impl Default for Templates {
    fn default() -> Self {
        Self {
            manifest_path: "assets/templates/manifest.toml".into(),
            override_dir: "assets/templates_override".into(),
            calibration_enabled: true,
        }
    }
}
impl AppConfig {
    pub fn load(path: &Path) -> Result<Self> {
        // Before map events were independent, either switch could disable Santa.
        // Migrate in memory; the next explicit save writes only the new key.
        let mut table: toml::Table = toml::from_str(&fs::read_to_string(path)?)?;
        let legacy = table
            .get_mut("random_events")
            .and_then(toml::Value::as_table_mut)
            .and_then(|events| events.remove("santa_hat"))
            .map(toml::Value::try_into::<bool>)
            .transpose()?;
        let has_map_events = table.contains_key("map_events");
        let mut cfg: Self = table.try_into()?;
        if !has_map_events {
            cfg.map_events.santa_hat = cfg.features.auto_random_events && legacy.unwrap_or(true);
        }
        cfg.validate()?;
        Ok(cfg)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| AppError::Io(e.error))?;
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        fn range(label: &str, low: u64, high: u64, min: u64, max: u64) -> Result<()> {
            if low < min || low > high || high > max {
                return Err(AppError::Config(format!(
                    "{label}: 应满足 {min} ≤ 最小值 ≤ 最大值 ≤ {max}"
                )));
            }
            Ok(())
        }
        if !(1..=10).contains(&self.tasks.baby_kitty_trips) {
            return Err(AppError::Config(
                "小奶猫的家巡检只数应在 1 到 10 之间".into(),
            ));
        }
        if !(1..=10).contains(&self.tasks.travel_max_cats) {
            return Err(AppError::Config(
                "旅行社同时派出的小猫数量必须在 1 到 10 之间".into(),
            ));
        }
        let a = &self.anti_detect;
        range(
            "扫描间隔",
            a.scan_interval_min_ms,
            a.scan_interval_max_ms,
            80,
            120_000,
        )?;
        range(
            "微休顿",
            a.micro_break_min_ms,
            a.micro_break_max_ms,
            1,
            600_000,
        )?;
        range(
            "微休顿周期",
            a.micro_break_interval_secs,
            a.micro_break_interval_secs,
            1,
            86400,
        )?;
        range(
            "长按",
            self.upgrade.long_press_min_ms,
            self.upgrade.long_press_max_ms,
            1,
            10_000,
        )?;
        range(
            "升级冷却",
            self.upgrade.cooldown_ms,
            self.upgrade.cooldown_ms,
            100,
            600_000,
        )?;
        if !(0.0..0.5).contains(&a.click_inner_margin_ratio)
            || !(1..=128).contains(&a.smooth_move_steps)
        {
            return Err(AppError::Config(
                "随机边距须属于 [0,0.5)，移动步数须为 1..128".into(),
            ));
        }
        let w = &self.window;
        if w.process_name.trim().is_empty()
            || !(100..=8192).contains(&w.target_client_width)
            || !(100..=8192).contains(&w.target_client_height)
        {
            return Err(AppError::Config(
                "请指定进程及有效客户区尺寸 (100..8192)".into(),
            ));
        }
        if self.templates.manifest_path.as_os_str().is_empty()
            || self.templates.override_dir.as_os_str().is_empty()
        {
            return Err(AppError::Config("模板路径不能为空".into()));
        }
        let d = &self.diagnostics;
        if !(4..=60).contains(&d.ring_buffer_frames) {
            return Err(AppError::Config(
                "diagnostics.ring_buffer_frames 须在 4..=60 范围内".into(),
            ));
        }
        if !(0..=600).contains(&d.stall_scan_threshold) {
            return Err(AppError::Config(
                "diagnostics.stall_scan_threshold 须在 0..=600 范围内".into(),
            ));
        }
        if !(1..=3600).contains(&d.auto_dump_cooldown_secs) {
            return Err(AppError::Config(
                "diagnostics.auto_dump_cooldown_secs 须在 1..=3600 范围内".into(),
            ));
        }
        if !(32..=16384).contains(&d.max_disk_mb) {
            return Err(AppError::Config(
                "diagnostics.max_disk_mb 须在 32..=16384 范围内".into(),
            ));
        }
        if !(1..=15).contains(&d.recording_fps) {
            return Err(AppError::Config(
                "diagnostics.recording_fps 须在 1..=15 范围内".into(),
            ));
        }
        if !(10..=3600).contains(&d.recording_max_secs) {
            return Err(AppError::Config(
                "diagnostics.recording_max_secs 须在 10..=3600 范围内".into(),
            ));
        }
        if d.output_dir.as_os_str().is_empty() {
            return Err(AppError::Config("诊断目录不能为空".into()));
        }
        let mut keys = std::collections::HashSet::new();
        for text in [
            &self.hotkeys.toggle_pause,
            &self.hotkeys.safe_exit,
            &self.hotkeys.quick_capture,
            &self.hotkeys.mark_incident,
        ] {
            if !keys.insert(parse_hotkey(text)?) {
                return Err(AppError::Config(format!("热键重复: {text}")));
            }
        }
        if !self.privileges.ad_free_pass
            && (self.tasks.daily_treasure_chest
                || self.tasks.daily_free_gems
                || self.map_events.fairy_bottle
                || self.random_events.frog_prince
                || self.random_events.jar_fairy
                || self.random_events.butterfly
                || self.random_events.event_snail
                || self.random_events.offline_reward
                || self.random_events.double_reward)
        {
            tracing::warn!(
                "未开启免广告权限，每日宝箱、每日免费钻石、闪光精灵瓶、青蛙、罐子、蝴蝶、蜗牛、离线与双倍奖励均不会执行"
            );
        }
        Ok(())
    }
    /// Only the worker consumes the effective snapshot; preserve the user's preferences on disk.
    pub fn enforce_privileges(&mut self) {
        if !self.privileges.ad_free_pass {
            self.tasks.daily_treasure_chest = false;
            self.tasks.daily_free_gems = false;
            self.map_events.fairy_bottle = false;
            self.random_events.frog_prince = false;
            self.random_events.jar_fairy = false;
            self.random_events.double_reward = false;
            self.random_events.butterfly = false;
            self.random_events.event_snail = false;
            self.random_events.offline_reward = false;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn santa_migration_preserves_effective_state_until_explicitly_changed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.toml");
        for (master, old, expected) in [
            (true, true, true),
            (false, true, false),
            (true, false, false),
        ] {
            fs::write(
                &path,
                format!(
                    "[features]\nauto_random_events = {master}\n[random_events]\nsanta_hat = {old}"
                ),
            )?;
            let mut cfg = AppConfig::load(&path)?;
            assert_eq!(cfg.map_events.santa_hat, expected);
            cfg.map_events.santa_hat = true;
            cfg.save(&path)?;
            assert_eq!(AppConfig::load(&path)?, cfg);
            assert_eq!(fs::read_to_string(&path)?.matches("santa_hat").count(), 1);
        }
        Ok(())
    }

    #[test]
    fn example_roundtrip_and_privileges() -> Result<()> {
        let mut cfg: AppConfig = toml::from_str(include_str!("../config.example.toml"))?;
        assert_eq!(cfg, AppConfig::default());
        cfg.tasks.daily_treasure_chest = true;
        cfg.tasks.daily_free_gems = true;
        cfg.map_events.fairy_bottle = true;
        cfg.random_events.frog_prince = true;
        cfg.random_events.jar_fairy = true;
        cfg.random_events.double_reward = true;
        cfg.random_events.butterfly = true;
        cfg.random_events.event_snail = true;
        cfg.random_events.offline_reward = true;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.toml");
        cfg.save(&path)?;
        let mut read = AppConfig::load(&path)?;
        assert_eq!(read, cfg);
        read.enforce_privileges();
        assert!(!read.tasks.daily_treasure_chest && !read.tasks.daily_free_gems);
        assert_eq!(AppConfig::load(&path)?, cfg);
        assert!(
            !read.random_events.frog_prince
                && !read.random_events.jar_fairy
                && !read.random_events.butterfly
                && !read.random_events.event_snail
                && !read.random_events.offline_reward
                && read.random_events.cat_gift
                && read.random_events.cat_play
                && read.map_events.santa_hat
                && !read.map_events.fairy_bottle
                && read.random_events.cat_feed
                && read.random_events.recipe_bubble
                && !read.random_events.double_reward
        );
        cfg.privileges.ad_free_pass = true;
        cfg.save(&path)?;
        assert_eq!(AppConfig::load(&path)?, cfg);
        Ok(())
    }
    #[test]
    fn travel_max_cats_defaults_for_existing_configs_and_checks_bounds() -> Result<()> {
        let mut cfg: AppConfig = toml::from_str("[tasks]\ntravel_agency = true")?;
        assert!(!cfg.tasks.daily_treasure_chest && !cfg.tasks.daily_free_gems);
        assert_eq!(cfg.tasks.travel_max_cats, 3);
        for cats in [0, 1, 10, 11] {
            cfg.tasks.travel_max_cats = cats;
            assert_eq!(cfg.validate().is_ok(), (1..=10).contains(&cats));
        }
        Ok(())
    }
    #[test]
    fn baby_kitty_legacy_defaults_and_trip_bounds() -> Result<()> {
        let mut cfg: AppConfig = toml::from_str("[tasks]\ntravel_agency = false")?;
        assert!(cfg.tasks.baby_kitty_home);
        assert_eq!(cfg.tasks.baby_kitty_trips, 3);
        for trips in [0, 1, 10, 11] {
            cfg.tasks.baby_kitty_trips = trips;
            assert_eq!(cfg.validate().is_ok(), (1..=10).contains(&trips));
        }
        Ok(())
    }
    #[test]
    fn diagnostics_limits_and_fourth_hotkey() -> Result<()> {
        let legacy: AppConfig = toml::from_str("")?;
        assert_eq!(legacy, AppConfig::default());
        for (field, min, max) in [
            ("ring_buffer_frames", 4, 60),
            ("stall_scan_threshold", 0, 600),
            ("auto_dump_cooldown_secs", 1, 3600),
            ("max_disk_mb", 32, 16384),
            ("recording_fps", 1, 15),
            ("recording_max_secs", 10, 3600),
        ] {
            for n in [min - 1, min, max, max + 1] {
                let text = format!("[diagnostics]\n{field}={n}");
                assert_eq!(
                    toml::from_str::<AppConfig>(&text).is_ok_and(|c| c.validate().is_ok()),
                    (min..=max).contains(&n),
                    "{text}"
                );
            }
        }
        for text in [
            "[diagnostics]\noutput_dir=''",
            "[hotkeys]\nmark_incident='F13'",
            "[hotkeys]\nmark_incident=' f10 '",
            "[diagnostics]\ntypo=true",
        ] {
            assert!(!toml::from_str::<AppConfig>(text).is_ok_and(|c| c.validate().is_ok()));
        }
        Ok(())
    }
    #[test]
    fn rejects_inverted_interval_and_alias_hotkeys() {
        let mut c = AppConfig::default();
        c.anti_detect.scan_interval_max_ms = 5;
        assert!(c.validate().is_err());
        c.anti_detect = AntiDetect::default();
        c.hotkeys.safe_exit = "f8".into();
        assert!(c.validate().is_err());
    }
}
