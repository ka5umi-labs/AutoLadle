//! Optional pixel replay. No live window, template directory or mouse input.
use autoladle::{
    config::AppConfig,
    engine::state_machine::{ActionKind, AutomationEngine, Detection, VisionDetector},
    error::Result,
    vision::FrameBuffer,
};
use std::{
    io::{self, Read},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

struct NoTemplates;
impl VisionDetector for NoTemplates {
    fn detect(&mut self, _: &FrameBuffer, _: &'static str) -> Result<Option<Detection>> {
        Ok(None)
    }
}

#[test]
#[ignore = "requires the 548×1010 client screenshot of the stalled three-hat game"]
fn three_hat_glow_after_shuffle_dispatches_once() -> Result<()> {
    let client = image::open("captures/client-1797504598318171500.png")?;
    let game = client.crop_imm(0, 55, 548, 955);
    let cfg = AppConfig::default();
    for width in [548, 400, 522, 592] {
        let height = 955 * width / 548;
        let rgba = game
            .resize_exact(width, height, image::imageops::FilterType::Triangle)
            .into_rgba8();
        let mut frame = FrameBuffer {
            width,
            height,
            rgba: rgba.into_raw(),
            gray: vec![],
        };
        assert!(frame.refresh_gray());
        let mut engine = AutomationEngine::new();
        let origin = Instant::now();
        // The still cannot tell us the prize location. Check the selection
        // gate, bounds and single dispatch, not which of the hats was picked.
        for ms in [0, 65, 130, 1500] {
            let now = origin + Duration::from_millis(ms);
            let plan = engine.plan(&cfg, &frame, &mut NoTemplates, now, true)?;
            assert_eq!(plan.is_some(), ms == 65, "width={width} ms={ms}");
            if let Some(plan) = plan {
                let a = plan.action();
                assert_eq!((a.id, a.kind), ("santa_hat", ActionKind::Click));
                assert!(
                    [(274, 448), (201, 577), (343, 577)]
                        .into_iter()
                        .any(|(x, y)| {
                            a.x.abs_diff(x * width / 548) < 16 && a.y.abs_diff(y * width / 548) < 16
                        })
                );
                assert!(engine.finish_at(plan, Ok(()), now)?.is_some());
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires ffmpeg and the three original captures/圣诞老人 videos"]
fn santa_recordings() -> Result<()> {
    // Ground truth from the final candy reveal, not the opening position.
    for (name, expected_x, first_glow) in [
        ("73b815c61bbd3f9c8560ce2f43e7ac50", 216, 329),
        ("95f304e439ea79f8100f811f1d5a7140", 372, 290),
        ("d67df4eb0982b216e10ead9425ec1e8b", 372, 280),
    ] {
        for (width, height) in [(592, 1280), (522, 930), (400, 710)] {
            let mut video = Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-i",
                    &format!("captures/圣诞老人/{name}.mp4"),
                    "-vf",
                    &format!("scale={width}:-2,crop={width}:{height}"),
                    "-frames:v",
                    "390",
                    "-pix_fmt",
                    "rgba",
                    "-f",
                    "rawvideo",
                    "-",
                ])
                .stdout(Stdio::piped())
                .spawn()?;
            let stdout = video
                .stdout
                .as_mut()
                .ok_or_else(|| io::Error::other("ffmpeg stdout"))?;
            let mut frame = FrameBuffer {
                width,
                height,
                rgba: vec![0; (width * height * 4) as usize],
                gray: vec![],
            };
            let config = AppConfig::default();
            let mut engines = [
                AutomationEngine::new(),
                AutomationEngine::new(),
                AutomationEngine::new(),
            ];
            let mut counts = [0; 3];
            let origin = Instant::now();
            for i in 0..390 {
                stdout.read_exact(&mut frame.rgba)?;
                assert!(frame.refresh_gray());
                let now = origin + Duration::from_micros(i * 33367);
                // All frames (~30 fps), and both phases of every second frame (~15 fps).
                for (index, engine) in engines.iter_mut().enumerate() {
                    if index != 0 && i as usize % 2 != index - 1 {
                        continue;
                    }
                    if let Some(plan) =
                        engine.plan(&config, &frame, &mut NoTemplates, now, false)?
                    {
                        let a = plan.action();
                        assert_eq!((a.id, a.kind), ("santa_hat", ActionKind::Click));
                        assert!(
                            (first_glow..first_glow + 7).contains(&i),
                            "{name} frame={i}"
                        );
                        assert!(a.x.abs_diff(expected_x * width / 592) < 18);
                        assert!(a.y.abs_diff(height / 2 + 108 * width / 592) < 18);
                        counts[index] += 1;
                        assert!(engine.finish_at(plan, Ok(()), now)?.is_some());
                    }
                }
            }
            assert!(video.wait()?.success());
            eprintln!("{name} {width}x{height}: {counts:?}");
            assert_eq!(counts, [1, 1, 1]);
        }
    }
    Ok(())
}

// Exercise the shipping templates and the ordinary priority queue together.
struct Stock(autoladle::vision::template::TemplateCache);
impl VisionDetector for Stock {
    fn notice(&mut self, message: &str) {
        eprintln!("{message}");
    }
    fn detect(&mut self, frame: &FrameBuffer, id: &'static str) -> Result<Option<Detection>> {
        Ok(self
            .0
            .detect(id, frame)
            .and_then(|r| self.0.action_rect(id, r))
            .map(|rect| Detection {
                rect,
                requires_ad_free: self.0.requires_ad_free(id),
            }))
    }
}

fn sample(name: &str, time: &str, width: u32, height: u32) -> Result<FrameBuffer> {
    let result = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            time,
            "-i",
            &format!("captures/圣诞老人/{name}.mp4"),
            "-vf",
            &format!("scale={width}:-2,crop={width}:{height}"),
            "-frames:v",
            "1",
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()?;
    assert!(result.status.success());
    let mut frame = FrameBuffer {
        width,
        height,
        rgba: result.stdout,
        gray: vec![],
    };
    assert!(frame.refresh_gray());
    Ok(frame)
}

#[test]
#[ignore = "requires ffmpeg and the three original captures/圣诞老人 videos"]
fn santa_entry_and_settlement() -> Result<()> {
    let day = "73b815c61bbd3f9c8560ce2f43e7ac50";
    let night = "95f304e439ea79f8100f811f1d5a7140";
    let mut cfg = AppConfig::default();
    let empty = tempfile::tempdir()?;
    cfg.templates.override_dir = empty.path().into();
    let mut detector = Stock(autoladle::vision::template::TemplateCache::load(
        &cfg.templates,
    )?);
    let origin = Instant::now();
    for (w, h) in [(592, 1280), (522, 930), (400, 710)] {
        detector.0.prepare(w, h)?;
        for (name, time, y) in [(day, "0.30", 646), (night, "16.65", 767)] {
            let mut frame = sample(name, time, w, h)?;
            let mut engine = AutomationEngine::new();
            for (ms, id) in [(0, "santa_entry"), (950, "santa_entity")] {
                let now = origin + Duration::from_millis(ms);
                let plan = engine
                    .plan(&cfg, &frame, &mut detector, now, false)?
                    .ok_or_else(|| io::Error::other(format!("{name} {w}: missing {id}")))?;
                let a = plan.action();
                assert_eq!(a.id, id);
                if ms == 0 {
                    assert!(a.x.abs_diff(44 * w / 592) < 13);
                } else {
                    assert!(
                        a.x.abs_diff(w / 2) < 17 && a.y.abs_diff(h / 2 + (y - 640) * w / 592) < 15
                    );
                }
                assert!(engine.finish_at(plan, Ok(()), now)?.is_some());
            }
            for p in &mut frame.rgba {
                *p /= 2;
            }
            assert!(frame.refresh_gray());
            assert!(detector.detect(&frame, "santa_entry")?.is_none());
        }
        for (name, time) in [
            (day, "16.6"),
            (night, "12.96"),
            ("d67df4eb0982b216e10ead9425ec1e8b", "13.6"),
        ] {
            let frame = sample(name, time, w, h)?;
            for pass in [true, false] {
                cfg.privileges.ad_free_pass = pass;
                let mut engine = AutomationEngine::new();
                let plan = engine
                    .plan(&cfg, &frame, &mut detector, origin, false)?
                    .ok_or_else(|| {
                        io::Error::other(format!("{name} {w}: missing reward pass={pass}"))
                    })?;
                let a = plan.action();
                if pass {
                    assert_eq!((a.id, a.kind), ("santa_reward_x2", ActionKind::Click));
                    assert!(a.x.abs_diff(w / 2) < 40 && a.y.abs_diff(h / 2 + 68 * w / 592) < 16);
                } else {
                    assert_eq!(
                        (a.id, a.kind),
                        ("santa_reward_marker", ActionKind::ClickBackdrop)
                    );
                    assert!(a.x < w / 10 || a.x > w * 9 / 10);
                }
                assert!(engine.finish_at(plan, Ok(()), origin)?.is_some());
                assert!(
                    engine
                        .plan(
                            &cfg,
                            &frame,
                            &mut detector,
                            origin + Duration::from_secs(3),
                            false
                        )?
                        .is_none()
                );
            }
        }
        eprintln!("{w}x{h}: day/night entry and both reward paths passed");
    }
    Ok(())
}

#[test]
#[ignore = "requires the Dec 18 three-hat rotation recording"]
fn three_hat_rotation_between_bottom_swaps() -> Result<()> {
    #[derive(Default)]
    struct Trace(String);
    impl VisionDetector for Trace {
        fn notice(&mut self, message: &str) {
            self.0 = message.to_owned();
        }
        fn detect(&mut self, _: &FrameBuffer, _: &'static str) -> Result<Option<Detection>> {
            Ok(None)
        }
    }
    let dir = std::path::Path::new("diagnostics/recordings/20261218-200605-33660");
    let rows = autoladle::diagnostics::read_timeline(&dir.join("timeline.jsonl"))?;
    let cfg = AppConfig::default();
    let origin = Instant::now();
    let mut engines: [AutomationEngine; 4] = Default::default();
    let mut traces: [Trace; 4] = Default::default();
    let mut picks = [0; 4];
    let load = |i: usize| -> Result<FrameBuffer> {
        let img = image::open(dir.join(format!("frames/r{i:06}.png")))?.into_rgba8();
        let mut frame = FrameBuffer {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
            gray: vec![],
        };
        assert!(frame.refresh_gray());
        Ok(frame)
    };
    // Include the opening reveal, the entire shuffle and the first glows.
    // Frames 224..228 carry the candy from lower right to lower left.
    // The next pair returns it to lower right, the final pair leaves it there.
    for (i, row) in rows.iter().enumerate().take(280) {
        let frame = load(i)?;
        let now = origin + Duration::from_millis(row.elapsed_ms - rows[0].elapsed_ms);
        for (index, engine) in engines.iter_mut().enumerate() {
            // The live click ended the selectable state after two frames.
            // Subsample the shuffle, preserving both confirmation frames.
            if i < 273 && (1..=2).contains(&index) && i % 2 != index - 1 {
                continue;
            }
            // Reverse just the rotation to test the opposite direction.
            // Lower right -> top -> top -> lower left.
            let reversed;
            let sample = if index == 3 && (224..=228).contains(&i) {
                reversed = load(228 - (i - 224))?;
                &reversed
            } else {
                &frame
            };
            let trace = &mut traces[index];
            if let Some(plan) = engine.plan(&cfg, sample, trace, now, true)? {
                let action = plan.action();
                eprintln!("sample={index} frame={i} {} {action:?}", trace.0);
                assert_eq!((action.id, action.kind), ("santa_hat", ActionKind::Click));
                assert_eq!(i, 274);
                assert!(trace.0.contains("7 次换位，跟踪完成"));
                let expected_x = if index == 3 { 203 } else { 345 };
                assert!(action.x.abs_diff(expected_x) < 16 && action.y.abs_diff(577) < 16);
                picks[index] += 1;
                assert!(engine.finish_at(plan, Ok(()), now)?.is_some());
            }
        }
    }
    assert_eq!(picks, [1, 1, 1, 1]);
    Ok(())
}

// Use the native recorder's PNGs and timestamps: the MP4 can duplicate or drop
// frames. This particular low-rate capture exercises the best-effort path.
#[test]
#[ignore = "requires the local four-hat diagnostic recording"]
fn santa_four_hats() -> Result<()> {
    let dir = std::path::Path::new("diagnostics/recordings/20261217-173340-25388");
    let timeline = std::fs::read_to_string(dir.join("timeline.jsonl"))?;
    let mut cfg = AppConfig::default();
    cfg.features.auto_random_events = false;
    cfg.privileges.ad_free_pass = true;
    let empty = tempfile::tempdir()?;
    cfg.templates.override_dir = empty.path().into();
    let mut detector = Stock(autoladle::vision::template::TemplateCache::load(
        &cfg.templates,
    )?);
    let mut engine = AutomationEngine::new();
    let origin = Instant::now();
    let mut start = None;
    let mut actions = Vec::new();
    for (index, line) in timeline.lines().enumerate().take(56) {
        let row: serde_json::Value = serde_json::from_str(line)?;
        let ms = row["timestamp_ms"]
            .as_u64()
            .ok_or_else(|| io::Error::other("timestamp_ms"))?;
        let now = origin + Duration::from_millis(ms - *start.get_or_insert(ms));
        let img = image::open(dir.join(format!("frames/r{index:06}.png")))?.into_rgba8();
        let mut frame = FrameBuffer {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
            gray: vec![],
        };
        assert!(frame.refresh_gray());
        detector.0.prepare(frame.width, frame.height)?;
        if let Some(plan) = engine.plan(&cfg, &frame, &mut detector, now, false)? {
            let a = plan.action();
            eprintln!("frame={index} {a:?}");
            if a.id == "santa_hat" {
                assert!((43..=45).contains(&index));
                // The opening reveal is lower left, the final reveal is upper left.
                assert!(a.x.abs_diff(198) < 16 && a.y.abs_diff(448) < 16);
            }
            actions.push(a.id);
            assert!(engine.finish_at(plan, Ok(()), now)?.is_some());
        }
    }
    assert_eq!(
        actions,
        [
            "santa_entry",
            "santa_entity",
            "santa_hat",
            "santa_reward_x2"
        ]
    );
    Ok(())
}
