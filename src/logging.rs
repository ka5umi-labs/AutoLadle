//! Synchronous per-run logging. The subscriber can be installed before a file is attached.
use std::{
    fmt,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tracing_subscriber::fmt::{format::Writer, time::FormatTime};

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static FILE: Mutex<Option<File>> = Mutex::new(None);

#[derive(Debug)]
pub struct RunTimer {
    start: Instant,
}

impl Default for RunTimer {
    fn default() -> Self {
        Self { start: *START }
    }
}

impl RunTimer {
    pub fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
}

impl FormatTime for RunTimer {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        format_timestamp(w, self.elapsed().as_secs())
    }
}

fn format_timestamp(w: &mut Writer<'_>, secs: u64) -> fmt::Result {
    #[cfg(windows)]
    {
        let t = local_time();
        write!(
            w,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )?;
    }
    #[cfg(not(windows))]
    write!(w, "{}", epoch_seconds())?;
    write!(w, " (+{:02}:{:02})", secs / 60, secs % 60)
}

#[cfg(windows)]
fn local_time() -> windows::Win32::Foundation::SYSTEMTIME {
    // SAFETY: GetLocalTime takes no arguments and returns an initialized SYSTEMTIME.
    unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }
}

/// Game automation runs on Windows. Match log dates (UTC for offline replays).
pub(crate) fn day_key() -> u32 {
    #[cfg(windows)]
    {
        let t = local_time();
        u32::from(t.wYear) * 10_000 + u32::from(t.wMonth) * 100 + u32::from(t.wDay)
    }
    #[cfg(not(windows))]
    {
        (epoch_seconds() / 86_400) as u32
    }
}

#[cfg(windows)]
pub(crate) fn file_stamp() -> String {
    let t = local_time();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

#[cfg(not(windows))]
fn epoch_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(not(windows))]
pub(crate) fn file_stamp() -> String {
    utc_file_stamp(epoch_seconds())
}

#[cfg(any(not(windows), test))]
fn utc_file_stamp(seconds: u64) -> String {
    // Gregorian civil date from days since 1970, using March-based 400-year eras.
    let days = seconds / 86400 + 719468;
    let day_of_era = days % 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = (march_month + 2) % 12 + 1;
    let year = days / 146097 * 400 + year_of_era + u64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub fn open_run_log(dir: &Path, mode: &str) -> io::Result<PathBuf> {
    attach(&FILE, dir, mode, &file_stamp())
}

fn attach(sink: &Mutex<Option<File>>, dir: &Path, mode: &str, stamp: &str) -> io::Result<PathBuf> {
    if !matches!(mode, "gui" | "run") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "未知运行模式"));
    }
    let dir = std::path::absolute(dir)?;
    fs::create_dir_all(&dir)?;
    let stem = format!("{mode}-{stamp}-{}", std::process::id());
    let mut suffix = 0u64;
    loop {
        let name = if suffix == 0 {
            format!("{stem}.log")
        } else {
            format!("{stem}-{suffix}.log")
        };
        let path = dir.join(name);
        match File::options().write(true).create_new(true).open(&path) {
            Ok(file) => {
                *sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
            Err(e) => return Err(e),
        }
    }
}

#[derive(Debug)]
struct Tee<'a, W> {
    file: &'a Mutex<Option<File>>,
    stderr: W,
}

pub fn writer() -> impl Write {
    Tee {
        file: &FILE,
        stderr: io::stderr(),
    }
}

impl<W: Write> Write for Tee<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut sink = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(file) = sink.as_mut()
            && let Err(error) = file.write_all(buf).and_then(|()| file.flush())
        {
            *sink = None;
            // Report directly: tracing here would recurse into this writer.
            let _reported = writeln!(self.stderr, "运行日志写入失败：{error}");
        }
        self.stderr.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        // Each file write is already flushed under the lock.
        self.stderr.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tee_follows_attachment_collision_and_detachment() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("logs");
        let sink = Mutex::new(None);
        let mut tee = Tee {
            file: &sink,
            stderr: Vec::new(),
        };
        tee.write_all(b"before\n")?;
        let stamp = "20240229-235959";
        let stem = format!("gui-{stamp}-{}", std::process::id());
        let first = attach(&sink, &dir, "gui", stamp)?;
        assert_eq!(first, dir.join(format!("{stem}.log")));
        tee.write_all(b"one\n")?;
        tee.write_all(b"two\n")?;
        assert_eq!(fs::read(&first)?, b"one\ntwo\n");
        let second = attach(&sink, &dir, "gui", stamp)?;
        assert_eq!(second, dir.join(format!("{stem}-1.log")));
        tee.write_all(b"three\n")?;
        *sink.lock().unwrap_or_else(|e| e.into_inner()) = None;
        tee.write_all(b"after\n")?;
        assert_eq!(fs::read(first)?, b"one\ntwo\n");
        assert_eq!(fs::read(second)?, b"three\n");
        assert_eq!(tee.stderr, b"before\none\ntwo\nthree\nafter\n");
        Ok(())
    }

    #[test]
    fn write_failure_keeps_stderr_working() -> io::Result<()> {
        let tmp = tempfile::NamedTempFile::new()?;
        let sink = Mutex::new(Some(File::open(tmp.path())?)); // read-only handle
        let mut tee = Tee {
            file: &sink,
            stderr: Vec::new(),
        };
        tee.write_all(b"one\n")?;
        tee.write_all(b"two\n")?;
        assert!(tee.stderr.starts_with("运行日志写入失败".as_bytes()));
        assert!(tee.stderr.ends_with(b"one\ntwo\n"));
        assert!(sink.lock().unwrap_or_else(|e| e.into_inner()).is_none());
        Ok(())
    }

    #[test]
    fn timestamp_has_wall_clock_and_elapsed_minutes() -> fmt::Result {
        let mut text = String::new();
        format_timestamp(&mut Writer::new(&mut text), 3661)?;
        let Some((wall, elapsed)) = text.split_once(" (+") else {
            return Err(fmt::Error);
        };
        assert_eq!(elapsed, "61:01)");
        #[cfg(windows)]
        assert_eq!(
            wall.replace(|c: char| c.is_ascii_digit(), "0"),
            "0000-00-00 00:00:00.000"
        );
        #[cfg(not(windows))]
        assert!(wall.parse::<u64>().is_ok());
        Ok(())
    }

    #[test]
    fn utc_filename_handles_epoch_and_leap_day() {
        assert_eq!(utc_file_stamp(0), "19700101-000000");
        assert_eq!(utc_file_stamp(951827696), "20000229-123456");
    }
}
