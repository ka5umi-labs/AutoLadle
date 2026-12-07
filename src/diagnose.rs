//! Offline inspection of the same game-canvas pixels used by the engine.
use autoladle::{
    config::AppConfig,
    diagnostics::{FramePhase, read_timeline},
    error::{AppError, Result},
    vision::{FrameBuffer, template::TemplateCache},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

pub(super) fn inspect(path: &Path, cfg: &AppConfig, top: usize) -> Result<Value> {
    if path.is_dir() {
        return session(path, cfg.diagnostics.stall_scan_threshold);
    }
    let image = image::open(path)?.into_rgba8();
    let mut frame = FrameBuffer {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
        gray: Vec::new(),
    };
    if !frame.refresh_gray() {
        return Err(AppError::Config("PNG 画布无效".into()));
    }
    let chrome = frame.strip_wechat_chrome();
    let mut cache = TemplateCache::load(&cfg.templates)?;
    cache.prepare(frame.width, frame.height)?;
    let (hits, mut misses): (Vec<_>, Vec<_>) = cache
        .diagnose_frame(&frame)
        .into_iter()
        .partition(|d| d.matched);
    let near =
        |score: Option<f64>, threshold: f64| score.map_or(f64::NEG_INFINITY, |s| s - threshold);
    misses.sort_by(|a, b| {
        near(b.best_raw_score, b.threshold).total_cmp(&near(a.best_raw_score, a.threshold))
    });
    misses.truncate(top);
    let misses: Vec<_> = misses
        .into_iter()
        .map(|d| {
            let mut reasons = vec![];
            if d.best_raw_score.is_none() {
                reasons.push("no_raw_candidate_above_floor");
            } else {
                for (ok, label) in [
                    (d.passed_threshold, "threshold"),
                    (d.passed_red_dot, "red_dot"),
                    (d.passed_color_filter, "color_filter"),
                    (d.passed_saturation, "saturation"),
                ] {
                    if ok == Some(false) {
                        reasons.push(label);
                    }
                }
                if reasons.is_empty() {
                    reasons.push("live_candidate_selection_or_context");
                }
            }
            let mut row = serde_json::to_value(d)?;
            row["reasons"] = json!(reasons);
            Ok(row)
        })
        .collect::<Result<_>>()?;
    Ok(
        json!({"path":path,"chrome_top_px":chrome,"canvas_size":[frame.width,frame.height],"matches":hits,"near_misses":misses}),
    )
}
fn session(path: &Path, threshold: u32) -> Result<Value> {
    let incident = path.join("events.jsonl").is_file();
    let timeline = path.join(if incident {
        "events.jsonl"
    } else {
        "timeline.jsonl"
    });
    let frames = read_timeline(&timeline)?;
    let mut actions = BTreeMap::<&str, usize>::new();
    let mut warnings = vec![];
    let mut keyframes = vec![];
    let mut stalls = vec![];
    let mut idle = 0u32;
    for (i, t) in frames.iter().enumerate() {
        if let Some(a) = &t.action {
            *actions.entry(&a.id).or_default() += 1;
            idle = 0;
        } else if t.phase == FramePhase::Scan {
            idle += 1;
            if threshold > 0 && idle == threshold {
                stalls.push(json!({"frame_seq":t.frame_seq,"image":t.image}));
            }
        }
        if !t.notices.is_empty() || t.receipt.as_ref().is_some_and(|r| r.error.is_some()) {
            warnings.push(json!({"frame_seq":t.frame_seq,"notices":t.notices,"receipt":t.receipt,"image":t.image}));
        }
        if (i == 0 || i + 1 == frames.len() || t.action.is_some() || !t.notices.is_empty())
            && let Some(image) = &t.image
        {
            keyframes.push(image);
        }
    }
    let metadata = path.join(if incident {
        "manifest.json"
    } else {
        "session.json"
    });
    let metadata: Option<Value> = if metadata.is_file() {
        Some(serde_json::from_slice(&fs::read(metadata)?)?)
    } else {
        None
    };
    let video = path.join("replay.mp4");
    Ok(
        json!({"path":path,"frames":frames.len(),"duration_ms":frames.last().zip(frames.first()).map_or(0,|(last,first)|last.elapsed_ms.saturating_sub(first.elapsed_ms)),"actions":actions,"notices":warnings,"stall_points":stalls,"keyframes":keyframes,"video":video.is_file().then_some(video),"metadata":metadata}),
    )
}
pub(super) fn print(report: &Value, machine: bool) -> Result<()> {
    if machine {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else if let Some(fields) = report.as_object() {
        for (name, value) in fields {
            if let Some(entries) = value.as_array() {
                println!("{name} ({})", entries.len());
                for entry in entries {
                    println!("  {entry}");
                }
            } else {
                println!("{name}  {value}");
            }
        }
    }
    Ok(())
}
