use std::path::PathBuf;

use crate::config::{AppConfig, UpgradeMode};
use eframe::egui::{self, RichText, Ui};

use super::style::{
    Palette, Tone, callout, card, card_with_header, divider, kbd_chip, page_header, pill,
    segmented_choice, subtle_well, toggle_grid, toggle_row, toggle_switch,
};

pub(super) fn features(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    let p = Palette::from_ui(ui);
    let mut changed = false;

    page_header(
        ui,
        "02  /  FEATURES & PRIVILEGES",
        "功能与特权",
        "按需启停自动化模块；所有修改先保存在草稿中，点击底栏「保存并热更新」后即时生效。",
    );

    let ad_free_before = cfg.privileges.ad_free_pass;
    card_with_header(
        ui,
        "免广告特权声明",
        Some("控制需要免广资格的随机事件与多倍奖励入口"),
        |ui| {
            if ad_free_before {
                pill(ui, "权益已声明", Tone::Accent, true);
            } else {
                pill(ui, "安全锁定中", Tone::Warm, true);
            }
        },
        |ui| {
            changed |= toggle_row(
                ui,
                "我已在游戏中购买免广告特权",
                Some("仅在游戏内免广告权益有效时开启；此开关不会购买或解锁任何游戏权益。"),
                &mut cfg.privileges.ad_free_pass,
            );
            ui.add_space(6.0);
            if cfg.privileges.ad_free_pass {
                callout(
                    ui,
                    Tone::Accent,
                    "免广告专属入口已解锁。若游戏内特权到期，请及时关闭此开关以免触发广告弹窗。",
                );
            } else {
                callout(
                    ui,
                    Tone::Warm,
                    "已锁定 · 青蛙王子、蝴蝶、活动蜗牛、罐子精灵、离线与双倍奖励及标记为免广的入口不会执行。",
                );
            }
        },
    );

    ui.add_space(10.0);

    card(
        ui,
        "挂机功能总开关",
        Some("顶层模块开关；关闭总开关将暂停对应子模块调度"),
        |ui| {
            let f = &mut cfg.features;
            changed |= toggle_grid(
                ui,
                &mut [
                    (
                        "自动升级",
                        Some("自动升级已就绪的烹饪与休息设施。"),
                        &mut f.auto_upgrade,
                    ),
                    (
                        "研究食谱",
                        Some("食谱点数充足时自动研究升级。"),
                        &mut f.auto_recipe_upgrade,
                    ),
                    (
                        "第一格连点售卖料理",
                        Some("底栏出现可售料理时，保持鼠标在左下角第一格原地连点售卖。"),
                        &mut f.auto_collect_dishes,
                    ),
                    (
                        "日常与常驻玩法",
                        Some("每日任务、成就、邮件与蓝天旅行社。"),
                        &mut f.auto_daily_tasks,
                    ),
                    (
                        "随机事件",
                        Some("气泡、热气球、猫咪互动及免广事件。"),
                        &mut f.auto_random_events,
                    ),
                    (
                        "异常弹窗恢复",
                        Some("误入商城、设置、活动推广或邀请好友弹窗时自动点击暗色遮罩退出。"),
                        &mut f.auto_popup_recovery,
                    ),
                ],
            );
        },
    );

    ui.add_space(10.0);

    let upgrade_enabled = cfg.features.auto_upgrade || cfg.features.auto_recipe_upgrade;
    card_with_header(
        ui,
        "设施与食谱升级",
        Some("配置升级交互节奏与持续长按探测策略"),
        |ui| {
            if !upgrade_enabled {
                pill(ui, "升级模块未启用", Tone::Muted, false);
            }
        },
        |ui| {
            let up = &mut cfg.upgrade;
            ui.add_enabled_ui(upgrade_enabled, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("操作方式").size(13.0).color(p.ink_secondary));
                    ui.add_space(4.0);
                    changed |= segmented_choice(
                        ui,
                        &mut up.mode,
                        &[
                            (
                                UpgradeMode::Click,
                                "单击",
                                Some("每次升级短按一次，按住 45–85 ms。"),
                            ),
                            (
                                UpgradeMode::LongPress,
                                "持续长按",
                                Some("持续按住并在光效与灰态变化时自动松开。"),
                            ),
                        ],
                    );
                });

                if matches!(up.mode, UpgradeMode::LongPress) {
                    ui.add_space(8.0);
                    subtle_well(ui, |ui| {
                        ui.label(
                            RichText::new("一次按住，白闪和金闪期间继续升级。食谱连续三次确认灰态、设施连续四次确认卡片消失后松开。单次最长 45 秒。")
                                .size(12.2)
                                .color(p.ink_primary),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("暂停、退出、窗口失焦或移开鼠标会中断长按。设施升级也会为可领取的离线收益和罐子精灵让位。")
                                .size(11.5)
                                .color(p.ink_muted),
                        );
                        ui.add_space(8.0);
                        let mut first_probe_ms = up.long_press_min_ms.clamp(250, 2000);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("首次检查按钮")
                                    .size(12.8)
                                    .color(p.ink_secondary),
                            );
                            if ui
                                .add(
                                    egui::Slider::new(&mut first_probe_ms, 250..=2000)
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
                        });
                    });
                }

                ui.add_space(8.0);
                changed |= number_field(ui, "升级冷却", &mut up.cooldown_ms, " ms", 100..=600_000);
            });
        },
    );

    ui.add_space(10.0);

    card_with_header(
        ui,
        "任务与常驻玩法",
        Some("每日例行领奖与蓝天旅行社自动化"),
        |ui| {
            if !cfg.features.auto_daily_tasks {
                pill(ui, "总开关已关闭", Tone::Muted, false);
            }
        },
        |ui| {
            ui.add_enabled_ui(cfg.features.auto_daily_tasks, |ui| {
                changed |= toggle_grid(
                    ui,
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
        },
    );

    ui.add_space(10.0);

    card_with_header(
        ui,
        "随机事件",
        Some("按优先级自动响应场景内气泡、猫咪互动与特权事件"),
        |ui| {
            if !cfg.features.auto_random_events {
                pill(ui, "总开关已关闭", Tone::Muted, false);
            }
        },
        |ui| {
            let r = &mut cfg.random_events;
            ui.label(
                RichText::new("开启免广、随机事件及对应开关后，优先领取离线收益和罐子精灵，再处理其他奖励、面板或主页操作。")
                    .size(12.0)
                    .color(p.ink_muted),
            );
            ui.add_space(8.0);
            ui.add_enabled_ui(cfg.features.auto_random_events, |ui| {
                ui.label(
                    RichText::new("常规事件（无需免广告）")
                        .size(12.5)
                        .strong()
                        .color(p.accent),
                );
                ui.add_space(4.0);
                changed |= toggle_grid(
                    ui,
                    &mut [
                        ("热气球", None, &mut r.hot_air_balloon),
                        (
                            "猫咪礼物（免广可全部领取）",
                            Some("自动挑选礼盒；未开启免广告时领取 1 份免费礼物后安全关闭。"),
                            &mut r.cat_gift,
                        ),
                        (
                            "毛球玩耍",
                            Some(
                                "自动选择毛球玩具并按黄色箭头方向在框内安全拖动，完成后衔接喂食。",
                            ),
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

                ui.add_space(10.0);

                subtle_well(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("免广告特权专属").size(12.5).strong().color(
                            if cfg.privileges.ad_free_pass {
                                p.accent
                            } else {
                                p.warm_ink
                            },
                        ));
                        if cfg.privileges.ad_free_pass {
                            pill(ui, "可用", Tone::Accent, false);
                        } else {
                            pill(ui, "未声明免广权益 · 不会运行", Tone::Warm, false);
                        }
                    });
                    ui.add_space(6.0);
                    ui.add_enabled_ui(cfg.privileges.ad_free_pass, |ui| {
                        changed |= toggle_grid(
                            ui,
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
        },
    );

    changed
}

fn number_field<V: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut V,
    unit: &str,
    range: std::ops::RangeInclusive<V>,
) -> bool {
    let p = Palette::from_ui(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.8).color(p.ink_secondary));
        ui.add(egui::DragValue::new(value).range(range).suffix(unit))
            .changed()
    })
    .inner
}

fn text_field(ui: &mut Ui, label: &str, value: &mut String, hint: &str) -> bool {
    let p = Palette::from_ui(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(label).size(12.0).color(p.ink_secondary));
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        )
        .changed()
    })
    .inner
}

fn path_field(ui: &mut Ui, label: &str, path: &mut PathBuf, hint: &str) -> bool {
    let mut text = path.to_string_lossy().into_owned();
    if text_field(ui, label, &mut text, hint) {
        *path = PathBuf::from(text);
        true
    } else {
        false
    }
}

pub(super) fn template_options(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    card(
        ui,
        "模板来源与校准",
        Some("指定内置清单路径、自定义覆盖目录与多尺度适配开关"),
        |ui| {
            let t = &mut cfg.templates;
            let mut changed = false;
            if ui.available_width() >= 560.0 {
                ui.columns(2, |cols| {
                    changed |= path_field(
                        &mut cols[0],
                        "清单文件",
                        &mut t.manifest_path,
                        "assets/templates/manifest.toml",
                    );
                    changed |= path_field(
                        &mut cols[1],
                        "本地覆盖目录",
                        &mut t.override_dir,
                        "assets/templates_override",
                    );
                });
            } else {
                changed |= path_field(
                    ui,
                    "清单文件",
                    &mut t.manifest_path,
                    "assets/templates/manifest.toml",
                );
                ui.add_space(6.0);
                changed |= path_field(
                    ui,
                    "本地覆盖目录",
                    &mut t.override_dir,
                    "assets/templates_override",
                );
            }
            ui.add_space(8.0);
            changed |= toggle_row(
                ui,
                "根据客户区尺寸进行多尺度校准",
                Some("当游戏窗口分辨率与基准画布不同时，自动在附近缩放倍率中匹配模板。"),
                &mut t.calibration_enabled,
            );
            changed
        },
    )
}

pub(super) fn settings(ui: &mut Ui, cfg: &mut AppConfig) -> bool {
    let p = Palette::from_ui(ui);
    let mut changed = false;

    page_header(
        ui,
        "03  /  ANTI-DETECT & WINDOW",
        "防检测与窗口",
        "在两次视觉扫描之间休眠；适度增大扫描间隔可进一步降低后台 CPU 占用。",
    );

    card(
        ui,
        "扫描与输入节奏",
        Some("随机化扫描间隔、点击落点与光标轨迹，并支持周期性微休息"),
        |ui| {
            let a = &mut cfg.anti_detect;
            ui.horizontal_wrapped(|ui| {
                changed |= number_field(
                    ui,
                    "最短扫描间隔",
                    &mut a.scan_interval_min_ms,
                    " ms",
                    80..=120_000,
                );
                ui.add_space(12.0);
                changed |= number_field(
                    ui,
                    "最长扫描间隔",
                    &mut a.scan_interval_max_ms,
                    " ms",
                    80..=120_000,
                );
            });
            if a.scan_interval_min_ms > a.scan_interval_max_ms {
                ui.add_space(4.0);
                callout(
                    ui,
                    Tone::Warm,
                    "最短扫描间隔大于最长扫描间隔，保存前请保持「最短 ≤ 最长」。",
                );
            }

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("点击内缩边距比例")
                        .size(12.8)
                        .color(p.ink_secondary),
                );
                changed |= ui
                    .add(
                        egui::Slider::new(&mut a.click_inner_margin_ratio, 0.0..=0.49)
                            .fixed_decimals(2),
                    )
                    .on_hover_text("向按钮中心收缩采样框，避免点在按钮边缘。")
                    .changed();
            });

            ui.add_space(8.0);
            divider(ui);
            ui.add_space(8.0);

            ui.horizontal_wrapped(|ui| {
                changed |= toggle_switch(ui, &mut a.smooth_move).changed();
                ui.label(RichText::new("平滑移动").size(13.0).color(p.ink_primary));
                ui.add_space(14.0);
                ui.add_enabled_ui(a.smooth_move, |ui| {
                    changed |=
                        number_field(ui, "移动步数", &mut a.smooth_move_steps, " 步", 1..=128);
                });
            });

            ui.add_space(8.0);
            divider(ui);
            ui.add_space(8.0);

            ui.horizontal_wrapped(|ui| {
                changed |= toggle_switch(ui, &mut a.micro_break_enabled).changed();
                ui.label(RichText::new("定期微休息").size(13.0).color(p.ink_primary));
                ui.label(
                    RichText::new("按周期插入短暂自然停顿")
                        .size(11.5)
                        .color(p.ink_muted),
                );
            });
            ui.add_space(6.0);
            ui.add_enabled_ui(a.micro_break_enabled, |ui| {
                subtle_well(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        changed |= number_field(
                            ui,
                            "休息间隔",
                            &mut a.micro_break_interval_secs,
                            " 秒",
                            1..=86_400,
                        );
                        ui.add_space(10.0);
                        changed |= number_field(
                            ui,
                            "最短休息",
                            &mut a.micro_break_min_ms,
                            " ms",
                            1..=600_000,
                        );
                        ui.add_space(10.0);
                        changed |= number_field(
                            ui,
                            "最长休息",
                            &mut a.micro_break_max_ms,
                            " ms",
                            1..=600_000,
                        );
                    });
                    if a.micro_break_min_ms > a.micro_break_max_ms {
                        ui.add_space(4.0);
                        callout(
                            ui,
                            Tone::Warm,
                            "最短休息时长大于最长休息时长，保存前请保持「最短 ≤ 最长」。",
                        );
                    }
                });
            });
        },
    );

    ui.add_space(10.0);

    card(
        ui,
        "游戏窗口绑定",
        Some("仅向匹配的目标游戏客户区发送视觉识别与输入动作"),
        |ui| {
            let w = &mut cfg.window;
            if ui.available_width() >= 560.0 {
                ui.columns(2, |cols| {
                    changed |=
                        text_field(&mut cols[0], "进程名称", &mut w.process_name, "WeChatAppEx");
                    changed |=
                        text_field(&mut cols[1], "标题关键词", &mut w.title_keyword, "猫咪和汤");
                });
            } else {
                changed |= text_field(ui, "进程名称", &mut w.process_name, "WeChatAppEx");
                ui.add_space(6.0);
                changed |= text_field(ui, "标题关键词", &mut w.title_keyword, "猫咪和汤");
            }
            ui.add_space(6.0);
            let mut class = w.class_filter.as_deref().unwrap_or_default().to_owned();
            if text_field(ui, "窗口类名（可空）", &mut class, "留空则不限制窗口类名")
            {
                w.class_filter = (!class.is_empty()).then_some(class);
                changed = true;
            }
            ui.add_space(10.0);
            changed |= toggle_grid(
                ui,
                &mut [
                    (
                        "仅在游戏窗口位于前台时执行",
                        Some("切换至其他应用时自动暂停输入，保障日常办公安全。"),
                        &mut w.require_foreground,
                    ),
                    (
                        "自动调整客户区尺寸",
                        Some("锁定窗口后自动将客户区调整到指定分辨率。"),
                        &mut w.auto_resize,
                    ),
                ],
            );
            ui.add_space(8.0);
            ui.add_enabled_ui(w.auto_resize, |ui| {
                subtle_well(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        changed |= number_field(
                            ui,
                            "目标宽度",
                            &mut w.target_client_width,
                            " px",
                            100..=8192,
                        );
                        ui.add_space(12.0);
                        changed |= number_field(
                            ui,
                            "目标高度",
                            &mut w.target_client_height,
                            " px",
                            100..=8192,
                        );
                    });
                });
            });
        },
    );

    ui.add_space(10.0);

    card(
        ui,
        "全局快捷键",
        Some("使用 F1–F12，可与 Ctrl、Alt、Shift 组合，例如 Ctrl+F8"),
        |ui| {
            let h = &mut cfg.hotkeys;
            let mut hotkey_tile = |ui: &mut Ui, title: &str, value: &mut String, hint: &str| {
                subtle_well(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).size(12.5).color(p.ink_secondary));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let preview = if value.trim().is_empty() {
                                "未设置"
                            } else {
                                value.trim()
                            };
                            kbd_chip(ui, preview);
                        });
                    });
                    ui.add_space(5.0);
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(value)
                                .hint_text(hint)
                                .desired_width(f32::INFINITY),
                        )
                        .changed();
                });
            };

            if ui.available_width() >= 600.0 {
                ui.columns(3, |cols| {
                    hotkey_tile(&mut cols[0], "启动 / 暂停", &mut h.toggle_pause, "F8");
                    hotkey_tile(&mut cols[1], "安全退出", &mut h.safe_exit, "F9");
                    hotkey_tile(&mut cols[2], "快速截图", &mut h.quick_capture, "F10");
                });
            } else {
                hotkey_tile(ui, "启动 / 暂停", &mut h.toggle_pause, "F8");
                ui.add_space(6.0);
                hotkey_tile(ui, "安全退出", &mut h.safe_exit, "F9");
                ui.add_space(6.0);
                hotkey_tile(ui, "快速截图", &mut h.quick_capture, "F10");
            }
        },
    );

    changed
}
