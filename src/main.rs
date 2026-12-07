#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used)]
mod diagnose;
use autoladle::{
    config::AppConfig,
    error::{AppError, Result},
    logging,
    vision::template::TemplateCache,
};
#[cfg(windows)]
use autoladle::{
    engine::worker::{Command, Event, Runtime, default_capture_path, save_capture},
    platform::{capture::FrameCapturer, dpi, window::WindowLocator},
    ui,
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::ExitCode,
};
const HELP: &str = "AutoLadle · 猫咪和汤\n  autoladle [gui]\n  autoladle inspect\n  autoladle capture [--out <png>]\n  autoladle run [--config <toml>] [--record]\n  autoladle diagnose <path> [--config <toml>] [--top <N>] [--json]\n  autoladle validate [--config <toml>]\n默认读取应用根目录的 config.toml；若未创建则使用内置默认值。";
fn executable_dirs(exe: &Path) -> impl Iterator<Item = &Path> {
    exe.ancestors().skip(1).take(3)
}

fn app_root<'a>(cwd: &'a Path, exe: &'a Path) -> &'a Path {
    std::iter::once(cwd)
        .chain(executable_dirs(exe))
        .find(|dir| {
            dir.join("config.toml").is_file()
                || dir.join("assets/templates/manifest.toml").is_file()
        })
        .unwrap_or(cwd)
}

fn launch_path(cwd: &Path, value: &Path) -> std::io::Result<PathBuf> {
    if value.is_absolute() {
        Ok(value.to_owned())
    } else {
        std::path::absolute(cwd.join(value))
    }
}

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
#[cfg(windows)]
fn run_headless(config: AppConfig, record: bool) -> Result<()> {
    let runtime = Runtime::start(config, || {})?;
    let ctrl = runtime.controller();
    ctrlc::set_handler(move || {
        if let Err(e) = ctrl.send(Command::Exit) {
            tracing::warn!("Ctrl+C: {e}");
        }
    })
    .map_err(|e| AppError::Platform(format!("Ctrl+C: {e}")))?;
    if record {
        runtime.send(Command::SetRecording(true))?;
    }
    runtime.send(Command::Resume)?;
    loop {
        match runtime.events.recv() {
            Ok(Event::Exited) => return Ok(()),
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
    #[cfg(windows)]
    if matches!(
        name,
        "diagnose" | "inspect" | "capture" | "run" | "validate" | "help" | "--help" | "-h"
    ) {
        autoladle::platform::console::attach_parent_console();
    }
    if matches!(name, "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let cwd = std::env::current_dir()?;
    let mut path = PathBuf::from("config.toml");
    let mut explicit = false;
    #[cfg(windows)]
    let mut output = None;
    let input = if name == "diagnose" {
        Some(launch_path(
            &cwd,
            Path::new(&args.next().ok_or_else(|| AppError::Config(HELP.into()))?),
        )?)
    } else {
        None
    };
    let mut record = false;
    let mut json = false;
    let mut top = 10;
    while let Some(opt) = args.next() {
        if name == "run" && opt == "--record" && !record {
            record = true;
            continue;
        }
        if name == "diagnose" && opt == "--json" && !json {
            json = true;
            continue;
        }
        let value = args
            .next()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AppError::Config(HELP.into()))?;
        if matches!(name, "validate" | "run" | "diagnose") && opt == "--config" && !explicit {
            path = launch_path(&cwd, Path::new(&value))?;
            explicit = true;
        } else if name == "diagnose" && opt == "--top" {
            top = value
                .to_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| AppError::Config("--top 须为非负整数".into()))?;
        } else if name == "capture" && opt == "--out" {
            #[cfg(windows)]
            {
                output = Some(launch_path(&cwd, Path::new(&value))?);
            }
        } else {
            return Err(AppError::Config(HELP.into()));
        }
    }

    let exe = std::env::current_exe()?;
    let root = app_root(&cwd, &exe);
    std::env::set_current_dir(root)?;
    let log_path = if matches!(name, "gui" | "run") {
        let log_path = match logging::open_run_log(Path::new("logs"), name) {
            Ok(path) => Some(path),
            Err(error) => {
                tracing::warn!("无法创建运行日志：{error}");
                None
            }
        };
        tracing::info!(
            mode = name,
            log = %log_path.as_deref().unwrap_or(Path::new("（未保存）")).display(),
            config = %root.join(&path).display(),
            "AutoLadle 启动"
        );
        log_path
    } else {
        None
    };
    let mut cfg = config(&path, explicit)?;
    // A portable config may sit beside the EXE while the stock assets are still
    // installed in the repository. Resolve only the missing bundled manifest.
    let stock = Path::new("assets/templates/manifest.toml");
    if Some(root) == exe.parent()
        && cfg.templates.manifest_path == stock
        && !root.join(stock).try_exists()?
        && let Some(packaged) = executable_dirs(&exe)
            .map(|dir| dir.join(stock))
            .find(|path| path.is_file())
    {
        cfg.templates.manifest_path = packaged;
    }
    if let Some(input) = input {
        return diagnose::print(&diagnose::inspect(&input, &cfg, top)?, json);
    }
    #[cfg(windows)]
    if name != "validate" {
        dpi::enable()?;
    }
    #[cfg(not(windows))]
    drop(log_path);
    match name {
        #[cfg(windows)]
        "gui" => ui::launch(cfg, path, log_path),
        #[cfg(windows)]
        "run" => run_headless(cfg, record),
        #[cfg(windows)]
        "inspect" => {
            let windows = WindowLocator::list(&cfg.window)?;
            println!("匹配到 {} 个窗口", windows.len());
            for w in windows {
                println!("{w:#?}");
            }
            Ok(())
        }
        #[cfg(windows)]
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
        .with_max_level(tracing::Level::TRACE)
        .with_timer(logging::RunTimer::default())
        .with_writer(logging::writer)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn release_launch_and_cwd_precedence() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path();
        let release = repo.join("target/release");
        let exe = release.join("autoladle.exe");
        fs::create_dir_all(&release)?;
        fs::create_dir_all(repo.join("assets/templates"))?;
        fs::write(repo.join("assets/templates/manifest.toml"), "")?;
        assert_eq!(app_root(&release, &exe), repo);
        let other = repo.join("other");
        fs::create_dir(&other)?;
        fs::write(other.join("config.toml"), "")?;
        assert_eq!(app_root(&other, &exe), other);
        fs::write(release.join("config.toml"), "")?;
        assert_eq!(app_root(&release, &exe), release);
        Ok(())
    }

    #[test]
    fn explicit_paths_keep_the_launch_directory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cwd = dir.path().join("target/release");
        let abs = dir.path().join("custom.toml");
        assert_eq!(launch_path(&cwd, &abs)?, abs);
        for name in ["custom.toml", "frame.png"] {
            assert_eq!(launch_path(&cwd, Path::new(name))?, cwd.join(name));
        }
        Ok(())
    }
}
