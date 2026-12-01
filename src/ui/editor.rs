use std::path::PathBuf;

use crate::config::{AppConfig, UpgradeMode};
use eframe::egui::{self, RichText, Ui};

use super::style::{
    self, accent, accent_surface, card, heading, pill, surface_tile, toggle_grid, warn_surface,
};

pub(super) fn features(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    let mut changed = false;
    heading(
        ui,
        "02  /  FEATURES",
        "功能与特权",
        "选择自动执行的任务；修改草稿后点击底部「保存并热更新」立即生效。",
    );
    card(ui, "免广告特权", |ui| {
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .checkbox(
                    &mut cfg.privileges.ad_free_pass,
                    "我已在游戏中购买免广告特权",
                )
                .changed();
            if cfg.privileges.ad_free_pass {
                pill(ui, "权益已声明", accent_surface(ui), accent(ui));
            } else {
                pill(
                    ui,
                    "安全锁定中",
                    warn_surface(ui),
                    ui.visuals().warn_fg_color,
                );
            }
        });
        if cfg.privileges.ad_free_pass {
            ui.weak("仅在游戏内权益有效时启用。此开关不会购买或解锁任何游戏权益。");
        } else {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "已锁定 · 青蛙王子、蝴蝶、活动蜗牛、罐子精灵、离线与双倍奖励及标记为免广的入口不会执行。",
            );
        }
    });
    card(ui, "挂机功能总开关", |ui| {
        let f = &mut cfg.features;
        changed |= toggle_grid(
            ui,
            "features-grid",
            &mut [
                ("自动升级", None, &mut f.auto_upgrade),
                ("研究食谱", None, &mut f.auto_recipe_upgrade),
                (
                    "第一格连点售卖料理",
                    Some("底栏出现可售料理时，保持鼠标在左下角第一格原地连点售卖。"),
                    &mut f.auto_collect_dishes,
                ),
                ("日常与常驻玩法", None, &mut f.auto_daily_tasks),
                ("随机事件", None, &mut f.auto_random_events),
                (
                    "异常弹窗恢复",
                    Some("误入商城、设置、活动推广或邀请好友弹窗时自动点击暗色遮罩退出。"),
                    &mut f.auto_popup_recovery,
                ),
            ],
        );
    });
    card(ui, "设施与食谱升级", |ui| {
        let up = &mut cfg.upgrade;
        ui.add_enabled_ui(
            cfg.features.auto_upgrade || cfg.features.auto_recipe_upgrade,
            |ui| {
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
                    if ui
                        .add(
                            egui::Slider::new(&mut first_probe_ms, 250..=2000)
                                .text("首次检查按钮")
                                .suffix(" ms"),
                        )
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
            },
        );
    });
    card(ui, "任务与常驻玩法", |ui| {
        ui.add_enabled_ui(cfg.features.auto_daily_tasks, |ui| {
            changed |= toggle_grid(
                ui,
                "tasks-grid",
                &mut [
                    ("每日任务", None, &mut cfg.tasks.daily_mission),
                    ("成就", None, &mut cfg.tasks.achievement),
                    ("邮件与礼物", None, &mut cfg.tasks.mail_or_gift),
                    (
                        "蓝天旅行社（领奖与一键派出）",
                        Some("自动领取完成旅行奖励，进入出发页后一键选择猫咪并确定派出；不点击底部刷新与广告补次。"),
                        &mut cfg.tasks.travel_agency,
                    ),
                ],
            );
        });
    });
    card(ui, "随机事件", |ui| {
        let r = &mut cfg.random_events;
        ui.weak("开启免广、随机事件及对应开关后，优先领取离线收益和罐子精灵，再处理其他奖励、面板或主页操作。");
        ui.add_enabled_ui(cfg.features.auto_random_events, |ui| {
            ui.label(
                RichText::new("常规事件（无需免广告）")
                    .small()
                    .color(accent(ui)),
            );
            changed |= toggle_grid(
                ui,
                "events-free-grid",
                &mut [
                    ("热气球", None, &mut r.hot_air_balloon),
                    (
                        "猫咪礼物（免广可全部领取）",
                        Some("自动挑选礼盒；未开启免广告时领取 1 份免费礼物后安全关闭。"),
                        &mut r.cat_gift,
                    ),
                    (
                        "毛球玩耍",
                        Some("自动选择毛球玩具并按黄色箭头方向在框内安全拖动，完成后衔接喂食。"),
                        &mut r.cat_play,
                    ),
                    ("摄影任务", None, &mut r.camera_mission),
                    (
                        "自动喂食（无免广仅免费）",
                        Some("有免广权益时选择绿色喂食 x2；无权益只选择青绿色免费按钮。"),
                        &mut r.cat_feed,
                    ),
                    ("收取闪电食谱泡泡", None, &mut r.recipe_bubble),
                ],
            );
            ui.add_space(4.0);
            surface_tile(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("免广告特权专属").small().color(accent(ui)));
                    if !cfg.privileges.ad_free_pass {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "（当前未声明免广权益，以下条目不会运行）",
                        );
                    }
                });
                ui.add_enabled_ui(cfg.privileges.ad_free_pass, |ui| {
                    changed |= toggle_grid(
                        ui,
                        "events-ad-grid",
                        &mut [
                            ("青蛙王子", None, &mut r.frog_prince),
                            ("蝴蝶", None, &mut r.butterfly),
                            ("活动蜗牛", None, &mut r.event_snail),
                            ("离线收益", None, &mut r.offline_reward),
                            ("罐子精灵", None, &mut r.jar_fairy),
                            ("双倍奖励", None, &mut r.double_reward),
                        ],
                    );
                });
            });
        });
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
        egui::Grid::new("scan-grid")
            .num_columns(2)
            .spacing([20.0, 6.0])
            .show(ui, |ui| {
                changed |= number(ui, "最短扫描间隔", &mut a.scan_interval_min_ms, " ms");
                changed |= number(ui, "最长扫描间隔", &mut a.scan_interval_max_ms, " ms");
                ui.end_row();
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
        egui::Grid::new("window-grid")
            .num_columns(2)
            .spacing([20.0, 6.0])
            .show(ui, |ui| {
                changed |= text(ui, "进程名称", &mut w.process_name);
                changed |= text(ui, "标题关键词", &mut w.title_keyword);
                ui.end_row();
            });
        let mut class = w.class_filter.as_deref().unwrap_or_default().to_owned();
        if text(ui, "窗口类名（可空）", &mut class) {
            w.class_filter = (!class.is_empty()).then_some(class);
            changed = true;
        }
        changed |= style::toggle_grid(
            ui,
            "window-toggles",
            &mut [
                (
                    "仅在游戏窗口位于前台时执行",
                    None,
                    &mut w.require_foreground,
                ),
                ("自动调整客户区尺寸", None, &mut w.auto_resize),
            ],
        );
        ui.add_enabled_ui(w.auto_resize, |ui| {
            ui.horizontal_wrapped(|ui| {
                changed |= number(ui, "目标宽度", &mut w.target_client_width, " px");
                changed |= number(ui, "目标高度", &mut w.target_client_height, " px");
            });
        });
    });
    card(ui, "全局快捷键", |ui| {
        ui.weak("使用 F1–F12，可与 Ctrl、Alt、Shift 组合，如 Ctrl+F8。");
        egui::Grid::new("hotkey-grid")
            .num_columns(2)
            .spacing([20.0, 6.0])
            .show(ui, |ui| {
                changed |= text(ui, "启动 / 暂停", &mut cfg.hotkeys.toggle_pause);
                changed |= text(ui, "安全退出", &mut cfg.hotkeys.safe_exit);
                ui.end_row();
                changed |= text(ui, "快速截图", &mut cfg.hotkeys.quick_capture);
                ui.end_row();
            });
    });
    changed
}
