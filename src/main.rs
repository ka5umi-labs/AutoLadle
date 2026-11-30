#![deny(clippy::unwrap_used, clippy::expect_used)]
use autoladle::{
    config::AppConfig,
    engine::worker::{Command, Event, Runtime, default_capture_path, save_capture},
    error::{AppError, Result},
    platform::{capture::FrameCapturer, dpi, window::WindowLocator},
    ui,
    vision::template::TemplateCache,
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::ExitCode,
};
const HELP: &str = "AutoLadle · 猫咪和汤\n  autoladle [gui]\n  autoladle inspect\n  autoladle capture [--out <png>]\n  autoladle run [--config <toml>]\n  autoladle validate [--config <toml>]\n默认读取当前目录的 config.toml；若未创建则使用内置默认值。";
fn config(path: &Path, explicit: bool) -> Result<AppConfig> {
    if !explicit && !path.try_exists()? {
        tracing::info!("未找到 config.toml，使用默认配置");
        let c = AppConfig::default();
        c.validate()?;
        Ok(c)
    } else {
        AppConfig::load(path)
    }
}
fn run_headless(config: AppConfig) -> Result<()> {
    let runtime = Runtime::start(config, || {})?;
    let ctrl = runtime.controller();
    ctrlc::set_handler(move || {
        if let Err(e) = ctrl.send(Command::Exit) {
            tracing::warn!("Ctrl+C: {e}");
        }
    })
    .map_err(|e| AppError::Platform(format!("Ctrl+C: {e}")))?;
    runtime.send(Command::Resume)?;
    loop {
        match runtime.events.recv() {
            Ok(Event::Exited) => return Ok(()),
            Ok(
                Event::Log {
                    warning: false,
                    text,
                }
                | Event::Window(text),
            ) => tracing::info!("{text}"),
            Ok(Event::Captured(path)) => tracing::info!("截图：{}", path.display()),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("引擎事件通道关闭：{e}");
                return Err(AppError::Disconnected);
            }
        }
    }
}
fn app() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let sub = args.next().unwrap_or_else(|| OsString::from("gui"));
    let name = sub.to_str().ok_or_else(|| AppError::Config(HELP.into()))?;
    if matches!(name, "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let mut path = PathBuf::from("config.toml");
    let mut explicit = false;
    let mut output = None;
    if let Some(opt) = args.next() {
        let value = args
            .next()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AppError::Config(HELP.into()))?;
        if matches!(name, "validate" | "run") && opt == "--config" {
            path = value.into();
            explicit = true;
        } else if name == "capture" && opt == "--out" {
            output = Some(PathBuf::from(value));
        } else {
            return Err(AppError::Config(HELP.into()));
        }
    }
    if args.next().is_some() {
        return Err(AppError::Config(HELP.into()));
    }
    let cfg = config(&path, explicit)?;
    if name != "validate" {
        dpi::enable()?;
    }
    match name {
        "gui" => ui::launch(cfg, path),
        "run" => run_headless(cfg),
        "inspect" => {
            let windows = WindowLocator::list(&cfg.window)?;
            println!("匹配到 {} 个窗口", windows.len());
            for w in windows {
                println!("{w:#?}");
            }
            Ok(())
        }
        "capture" => {
            let path = match output {
                Some(path) => path,
                None => default_capture_path()?,
            };
            let w = WindowLocator::locate(&cfg.window)?;
            let mut capture = FrameCapturer::default();
            let frame = capture.capture(&w)?;
            save_capture(frame, &path)?;
            println!("{} × {} → {}", frame.width, frame.height, path.display());
            Ok(())
        }
        "validate" => {
            let cache = TemplateCache::load(&cfg.templates)?;
            for s in cache.statuses() {
                println!("{s}");
            }
            cache.validate_complete()?;
            println!("配置、清单与模板文件校验通过");
            Ok(())
        }
        _ => Err(AppError::Config(HELP.into())),
    }
}
fn main() -> ExitCode {
    if let Err(e) = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .try_init()
    {
        eprintln!("无法初始化日志：{e}");
    }
    match app() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}
