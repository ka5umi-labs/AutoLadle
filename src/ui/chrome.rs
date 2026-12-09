//! Windows system theme detection and Win11 DWM seamless titlebar integration.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, HWND},
        Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
            DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
        },
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    },
    core::w,
};

/// Convert an RGB triple into Win32 `COLORREF` (`0x00BBGGRR`) byte order.
pub(super) const fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Detect whether Windows apps are configured to use Dark Mode via `AppsUseLightTheme`.
pub(super) fn detect_system_dark_mode() -> bool {
    let mut value: u32 = 1;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    // SAFETY: `value` and `size` are valid stack locals of size 4 bytes matching `RRF_RT_REG_DWORD`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut size),
        )
    };
    status == ERROR_SUCCESS && value == 0
}

fn set_dwm_dword(hwnd: HWND, attr: DWMWINDOWATTRIBUTE, value: u32) {
    let size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    // SAFETY: `hwnd` belongs to the live Slint window and `value` stays alive for the call duration.
    let res = unsafe { DwmSetWindowAttribute(hwnd, attr, (&raw const value).cast(), size) };
    if let Err(err) = res {
        tracing::debug!("跳过 DWM 窗口属性 {} 设置：{err}", attr.0);
    }
}

/// Match the native Win32/Win11 titlebar chrome colors and dark mode to `Theme.bg-chrome`.
/// Safely no-ops on headless test adapters or older Windows builds without DWM caption theming.
pub(super) fn apply_window_chrome(window: &slint::Window, dark_mode: bool) {
    let handle_owner = window.window_handle();
    let Ok(win_handle) = HasWindowHandle::window_handle(&handle_owner) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = win_handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);

    let (caption, text, border) = if dark_mode {
        (
            rgb_to_colorref(0x13, 0x18, 0x15), // Theme.bg-chrome dark (#131815)
            rgb_to_colorref(0xec, 0xf1, 0xed), // Theme.text-primary dark (#ecf1ed)
            rgb_to_colorref(0x27, 0x31, 0x2b), // Dark hairline window border (#27312b)
        )
    } else {
        (
            rgb_to_colorref(0xef, 0xec, 0xe4), // Theme.bg-chrome light (#efece4)
            rgb_to_colorref(0x1c, 0x24, 0x1f), // Theme.text-primary light (#1c241f)
            rgb_to_colorref(0xd6, 0xd0, 0xc3), // Light hairline window border (#d6d0c3)
        )
    };

    set_dwm_dword(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(dark_mode));
    set_dwm_dword(hwnd, DWMWA_CAPTION_COLOR, caption);
    set_dwm_dword(hwnd, DWMWA_TEXT_COLOR, text);
    set_dwm_dword(hwnd, DWMWA_BORDER_COLOR, border);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_rgb_to_win32_colorref_bgr_order() {
        assert_eq!(rgb_to_colorref(0xef, 0xec, 0xe4), 0x00e4_ecef);
        assert_eq!(rgb_to_colorref(0x1c, 0x24, 0x1f), 0x001f_241c);
        assert_eq!(rgb_to_colorref(0x13, 0x18, 0x15), 0x0015_1813);
        assert_eq!(rgb_to_colorref(0xec, 0xf1, 0xed), 0x00ed_f1ec);
    }
}
