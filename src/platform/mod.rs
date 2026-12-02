//! Win32 boundary. Handles passed between threads are snapshots, never owned HWNDs.
#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod console;
#[cfg(windows)]
pub mod dpi;
#[cfg(windows)]
pub mod hotkey;
#[cfg(windows)]
pub mod input;
pub mod ocr;
#[cfg(windows)]
pub mod window;

#[cfg(windows)]
use crate::error::AppError;
#[cfg(windows)]
use std::fmt::Display;

#[cfg(windows)]
fn fail(message: impl Display) -> AppError {
    AppError::Platform(message.to_string())
}
#[cfg(windows)]
fn api(name: &str, error: &windows::core::Error) -> AppError {
    fail(format_args!("{name}: {error}"))
}
