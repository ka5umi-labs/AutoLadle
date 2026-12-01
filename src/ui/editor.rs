use std::path::PathBuf;

use crate::config::{AppConfig, UpgradeMode};
use eframe::egui::{self, Ui};

use super::style::{card, heading};

pub(super) fn features(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    let mut changed = false;
    heading(
        ui,
        "02  /  FEATURES",
        "功能与特权",
        "选择自动执行的任务；设置需保存后才会应用到引擎。",
    );
    card(ui, "免广告特权", |ui| {
        changed |= ui
            .checkbox(
                &mut cfg.privileges.ad_free_pass,
                "我已在游戏中购买免广告特权",
            )
            .changed();
        if cfg.privileges.ad_free_pass {
            ui.weak("仅在游戏内权益有效时启用。此开关不会购买或解锁任何游戏权益。");
        } else {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "已锁定 · 青蛙王子、蝴蝶、活动蜗牛、罐子精灵、离线与双倍奖励及标记为免广的入口不会执行。",
            );
        }
    });
    card(ui, "挂机功能", |ui| {
        let f = &mut cfg.features;
        ui.horizontal_wrapped(|ui| {
            for (label, value) in [
                ("自动升级", &mut f.auto_upgrade),
                ("研究食谱", &mut f.auto_recipe_upgrade),
                ("第一格连点售卖料理", &mut f.auto_collect_dishes),
                ("日常任务", &mut f.auto_daily_tasks),
                ("随机事件", &mut f.auto_random_events),
                ("异常弹窗恢复", &mut f.auto_popup_recovery),
            ] {
                changed |= ui.checkbox(value, label).changed();
            }
        });
    });
    card(ui, "设施与食谱升级", |ui| {
        let up = &mut cfg.upgrade;
        ui.add_enabled_ui(cfg.features.auto_upgrade || cfg.features.auto_recipe_upgrade, |ui| {
            ui.horizontal(|ui| {
                ui.label("操作方式");
                if ui
                    .selectable_label(matches!(up.mode, UpgradeMode::Click), "单击")
                    .on_hover_text("每次升级短按一次，按住 45–85 ms。")
                    .clicked()
                {
                    up.mode = UpgradeMode::Click;
                    changed = true;
                }
                if ui
                    .selectable_label(matches!(up.mode, UpgradeMode::LongPress), "持续长按")
                    .clicked()
                {
                    up.mode = UpgradeMode::LongPress;
                    changed = true;
                }
            });
            if matches!(up.mode, UpgradeMode::LongPress) {
                ui.label("一次按住，白闪和金闪期间继续升级。食谱连续三次确认灰态、设施连续四次确认卡片消失后松开。单次最长 45 秒。");
                ui.weak("暂停、退出、窗口失焦或移开鼠标会中断长按。设施升级也会为可领取的离线收益和罐子精灵让位。");
                let mut first_probe_ms = up.long_press_min_ms.clamp(250, 2000);
                if ui.add(egui::Slider::new(&mut first_probe_ms, 250..=2000)
                    .text("首次检查按钮")
                    .suffix(" ms"))
                    .on_hover_text("从按下开始计时。首次检查后约每 200 ms 检查一次，结合按钮底色和卡片光效决定是否松开。输入保护从按下时即生效。")
                    .changed()
                {
                    up.long_press_min_ms = first_probe_ms;
                    // Keep the min/max pair valid for existing config validators.
                    up.long_press_max_ms = up.long_press_max_ms.max(first_probe_ms);
                    changed = true;
                }
            }
            changed |= number(ui, "升级冷却", &mut up.cooldown_ms, " ms");
        });
    });
    card(ui, "任务领取", |ui| {
        ui.add_enabled_ui(cfg.features.auto_daily_tasks, |ui| {
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .checkbox(&mut cfg.tasks.daily_mission, "每日任务")
                    .changed();
                changed |= ui.checkbox(&mut cfg.tasks.achievement, "成就").changed();
                changed |= ui
                    .checkbox(&mut cfg.tasks.mail_or_gift, "邮件与礼物")
                    .changed();
            });
        });
    });
    card(ui, "随机事件", |ui| {
        let r = &mut cfg.random_events;
        ui.weak("开启免广、随机事件及对应开关后，优先领取离线收益和罐子精灵，再处理其他奖励、面板或主页操作。");
        ui.add_enabled_ui(cfg.features.auto_random_events, |ui| {
            ui.horizontal_wrapped(|ui| {
                changed |= ui.checkbox(&mut r.hot_air_balloon, "热气球").changed();
                changed |= ui
                    .checkbox(&mut r.cat_gift, "猫咪礼物（免广可全部领取）")
                    .changed();
                changed |= ui.checkbox(&mut r.cat_play, "毛球玩耍").changed();
                changed |= ui.checkbox(&mut r.camera_mission, "摄影任务").changed();
                changed |= ui
                    .checkbox(&mut r.cat_feed, "自动喂食（无免广仅免费）")
                    .on_hover_text("有免广权益时选择绿色喂食 x2；无权益只选择青绿色免费按钮。")
                    .changed();
                changed |= ui
                    .checkbox(&mut r.recipe_bubble, "收取闪电食谱泡泡")
                    .changed();
            });
            ui.add_enabled_ui(cfg.privileges.ad_free_pass, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (label, value) in [
                        ("青蛙王子", &mut r.frog_prince),
                        ("蝴蝶", &mut r.butterfly),
                        ("活动蜗牛", &mut r.event_snail),
                        ("离线收益", &mut r.offline_reward),
                        ("罐子精灵", &mut r.jar_fairy),
                        ("双倍奖励", &mut r.double_reward),
                    ] {
                        changed |= ui.checkbox(value, label).changed();
                    }
                });
            });
        });
        if !cfg.privileges.ad_free_pass {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "免广专属项目已锁定，即使之前勾选也不会运行。",
            );
        }
    });
    changed
}

fn number<V: egui::emath::Numeric>(ui: &mut Ui, label: &str, value: &mut V, unit: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::DragValue::new(value).suffix(unit)).changed()
    })
    .inner
}

fn text(ui: &mut Ui, label: &str, value: &mut String) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.text_edit_singleline(value).changed()
    })
    .inner
}

fn path_field(ui: &mut Ui, label: &str, path: &mut PathBuf) -> bool {
    let mut s = path.to_string_lossy().into_owned();
    if text(ui, label, &mut s) {
        *path = PathBuf::from(s);
        true
    } else {
        false
    }
}

pub(super) fn template_options(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    card(ui, "模板来源", |ui| {
        let t = &mut cfg.templates;
        let mut changed = path_field(ui, "清单文件", &mut t.manifest_path);
        changed |= path_field(ui, "本地覆盖目录", &mut t.override_dir);
        changed |= ui
            .checkbox(&mut t.calibration_enabled, "根据客户区尺寸进行多尺度校准")
            .changed();
        changed
    })
}

pub(super) fn settings(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    let mut changed = false;
    heading(
        ui,
        "03  /  SETTINGS",
        "防检测与窗口",
        "在两次扫描之间休眠；增大扫描间隔可进一步降低后台占用。",
    );
    card(ui, "扫描与输入节奏", |ui| {
        let a = &mut cfg.anti_detect;
        ui.horizontal_wrapped(|ui| {
            changed |= number(ui, "最短扫描间隔", &mut a.scan_interval_min_ms, " ms");
            changed |= number(ui, "最长扫描间隔", &mut a.scan_interval_max_ms, " ms");
        });
        changed |= ui
            .add(
                egui::Slider::new(&mut a.click_inner_margin_ratio, 0.0..=0.49)
                    .text("点击内缩边距比例"),
            )
            .changed();
        ui.horizontal_wrapped(|ui| {
            changed |= ui.checkbox(&mut a.smooth_move, "平滑移动").changed();
            ui.add_enabled_ui(a.smooth_move, |ui| {
                changed |= number(ui, "移动步数", &mut a.smooth_move_steps, " 步");
            });
        });
        changed |= ui
            .checkbox(&mut a.micro_break_enabled, "定期微休息")
            .changed();
        ui.add_enabled_ui(a.micro_break_enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                changed |= number(ui, "休息间隔", &mut a.micro_break_interval_secs, " 秒");
                changed |= number(ui, "最短休息", &mut a.micro_break_min_ms, " ms");
                changed |= number(ui, "最长休息", &mut a.micro_break_max_ms, " ms");
            });
        });
    });
    card(ui, "游戏窗口", |ui| {
        let w = &mut cfg.window;
        changed |= text(ui, "进程名称", &mut w.process_name);
        changed |= text(ui, "标题关键词", &mut w.title_keyword);
        let mut class = w.class_filter.as_deref().unwrap_or_default().to_owned();
        if text(ui, "窗口类名（可空）", &mut class) {
            w.class_filter = (!class.is_empty()).then_some(class);
            changed = true;
        }
        changed |= ui
            .checkbox(&mut w.require_foreground, "仅在游戏窗口位于前台时执行")
            .changed();
        changed |= ui
            .checkbox(&mut w.auto_resize, "自动调整客户区尺寸")
            .changed();
        ui.add_enabled_ui(w.auto_resize, |ui| {
            ui.horizontal_wrapped(|ui| {
                changed |= number(ui, "目标宽度", &mut w.target_client_width, " px");
                changed |= number(ui, "目标高度", &mut w.target_client_height, " px");
            });
        });
    });
    card(ui, "全局快捷键", |ui| {
        ui.weak("使用 F1–F12，可与 Ctrl、Alt、Shift 组合，如 Ctrl+F8。");
        changed |= text(ui, "启动 / 暂停", &mut cfg.hotkeys.toggle_pause);
        changed |= text(ui, "安全退出", &mut cfg.hotkeys.safe_exit);
        changed |= text(ui, "快速截图", &mut cfg.hotkeys.quick_capture);
    });
    changed
}
