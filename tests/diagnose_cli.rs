use autoladle::config::AppConfig;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn diagnose(path: &Path, args: &[&str]) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_autoladle"))
        .arg("diagnose")
        .arg(path)
        .args(args)
        .output()
}
#[test]
fn cli_png_strips_chrome_and_ranks_near_misses() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let mut cfg = AppConfig::default();
    cfg.templates.manifest_path = root.join("manifest.toml");
    cfg.templates.calibration_enabled = false;
    cfg.save(&root.join("cfg.toml"))?;
    let art = image::RgbaImage::from_fn(16, 16, |x, y| {
        let v = ((x * 7 + y * 19 + x * y * 17) % 200) as u8;
        image::Rgba([v, v, v, 255])
    });
    art.save(root.join("button.png"))?;
    let mut game = image::RgbaImage::from_fn(120, 220, |x, y| {
        let v = if y < 12 && !((98..104).contains(&x) && (4..8).contains(&y)) {
            255
        } else {
            24
        };
        image::Rgba([v, v, v, 255])
    });
    image::imageops::replace(&mut game, &art, 26, 62);
    let path = root.join("screen.png");
    game.save(&path)?;
    let mut manifest = String::from("base_width=120\nbase_height=208\n");
    for (id, extra) in [
        ("button", ""),
        ("gray_copy", "min_saturation=0.5"),
        ("red_copy", "red_dot={x=20,y=10,radius=2}"),
    ] {
        manifest.push_str(&format!("[[templates]]\nid='{id}'\nfile='button.png'\nthreshold=0.98\nroi={{anchor='FullNormalized',x=0,y=0,width=1,height=1}}\n{extra}\n"));
    }
    fs::write(&cfg.templates.manifest_path, manifest)?;
    let conf = root.join("cfg.toml");
    let args = [
        "--json",
        "--top",
        "1",
        "--config",
        conf.to_str().ok_or("path")?,
    ];
    let out = diagnose(&path, &args)?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(report["chrome_top_px"], 12);
    assert_eq!(report["canvas_size"], json!([120, 208]));
    assert_eq!(report["matches"][0]["id"], "button");
    assert_eq!(report["matches"][0]["matched_rect"]["y"], 50);
    assert_eq!(report["near_misses"].as_array().map(Vec::len), Some(1));
    assert_eq!(report["near_misses"][0]["passed_threshold"], true);
    assert!(!diagnose(&path, &["--top", "-1"])?.status.success());
    Ok(())
}
#[test]
fn cli_summarizes_incidents_and_recordings() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    for (log, marker) in [
        ("events.jsonl", "manifest.json"),
        ("timeline.jsonl", "session.json"),
    ] {
        let dir = temp.path().join(marker);
        fs::create_dir(&dir)?;
        let r = json!({"x":1,"y":2,"width":3,"height":4});
        let mut f = json!({"frame_seq":1,"scan_id":1,"timestamp_ms":100,"local_time":"20261207-120000","elapsed_ms":50,"phase":"Scan","client_size":[100,200],"canvas_size":[100,180],"chrome_top_px":20,"engine_state":"panel=None","detections":[],"ocr_reads":[],"notices":[],"action":null,"receipt":null,"image":"frames/f000000.png"});
        let mut lines = format!("{f}\n");
        f["elapsed_ms"] = json!(620);
        f["frame_seq"] = json!(2);
        f["action"] = json!({"id":"claim","kind":"Click","x":2,"y":3,"bounds":r,"hold_ms":null});
        f["notices"] = json!(["conflict"]);
        lines.push_str(&f.to_string());
        fs::write(dir.join(log), lines)?;
        fs::write(dir.join(marker), "{\"frames\":2}")?;
        let out = diagnose(&dir, &["--json"])?;
        assert!(out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout)?;
        assert_eq!(report["actions"]["claim"], 1);
        assert_eq!(report["duration_ms"], 570);
        assert_eq!(report["frames"], 2);
        assert_eq!(report["notices"][0]["frame_seq"], 2);
        assert!(String::from_utf8(diagnose(&dir, &[])?.stdout)?.contains("keyframes"));
    }
    Ok(())
}
