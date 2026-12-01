//! Win32 boundary. Handles passed between threads are snapshots, never owned HWNDs.
pub mod capture;
pub mod console;
pub mod dpi;
pub mod hotkey;
pub mod input;
pub mod window;

use crate::error::AppError;
use std::fmt::Display;

fn fail(message: impl Display) -> AppError {
    AppError::Platform(message.to_string())
}
fn api(name: &str, error: &windows::core::Error) -> AppError {
    fail(format_args!("{name}: {error}"))
}
