use super::{api, fail};
use crate::{config::Window, error::Result};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_SUCCESS, GetLastError, HANDLE, HWND, LPARAM, POINT, RECT, SetLastError,
        },
        Graphics::Gdi::ClientToScreen,
        System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
    core::{BOOL, PWSTR},
};

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub process_name: String,
    pub class_name: String,
    pub title: String,
    /// Physical screen coordinates, (left, top, right-exclusive, bottom-exclusive).
    pub window_rect: (i32, i32, i32, i32),
    pub client_width: u32,
    pub client_height: u32,
    pub dpi: u32,
    pub foreground: bool,
    pub minimized: bool,
    pub client_x: i32,
    pub client_y: i32,
}

#[derive(Debug)]
pub struct WindowLocator;

unsafe extern "system" fn collect(hwnd: HWND, state: LPARAM) -> BOOL {
    // SAFETY: EnumWindows calls synchronously on this thread. `list` supplies the
    // exclusive borrow of this exact Vec for the entire enumeration.
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            (&mut *(state.0 as *mut Vec<HWND>)).push(hwnd);
        }
    }
    true.into()
}

fn pid_of(hwnd: HWND) -> Result<u32> {
    let mut pid = 0;
    // SAFETY: pid points to writable storage; invalid/stale HWNDs fail in Win32.
    if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) } == 0 || pid == 0 {
        return Err(fail("Window no longer exists"));
    }
    Ok(pid)
}
fn process_name(pid: u32) -> Result<String> {
    // SAFETY: OpenProcess returns an owned kernel handle, immediately transferred
    // exactly once to OwnedHandle. Query gets a live handle and bounded buffer.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|e| api("OpenProcess", &e))?;
        let owned = OwnedHandle::from_raw_handle(handle.0);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        QueryFullProcessImageNameW(
            HANDLE(owned.as_raw_handle()),
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .map_err(|e| api("QueryFullProcessImageNameW", &e))?;
        let path = String::from_utf16_lossy(&path[..len as usize]);
        Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_owned)
            .ok_or_else(|| fail("Process image has no filename"))
    }
}
fn without_exe(name: &str) -> &str {
    name.rsplit_once('.')
        .filter(|(_, ext)| ext.eq_ignore_ascii_case("exe"))
        .map_or(name, |(stem, _)| stem)
}

pub(super) fn geometry(hwnd: HWND) -> Result<(RECT, POINT, u32, u32)> {
    let (mut outer, mut client, mut origin) = (RECT::default(), RECT::default(), POINT::default());
    // SAFETY: all out parameters refer to initialized local storage.
    unsafe {
        GetWindowRect(hwnd, &mut outer).map_err(|e| api("GetWindowRect", &e))?;
        GetClientRect(hwnd, &mut client).map_err(|e| api("GetClientRect", &e))?;
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return Err(fail("ClientToScreen failed"));
        }
    }
    Ok((
        outer,
        origin,
        client.right.abs_diff(client.left),
        client.bottom.abs_diff(client.top),
    ))
}

pub(super) fn checked_hwnd(info: &WindowInfo, foreground: bool) -> Result<HWND> {
    let hwnd = HWND(info.hwnd as *mut _);
    if pid_of(hwnd)? != info.pid {
        return Err(fail("Window identity changed"));
    }
    // SAFETY: these functions only query window-manager state.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return Err(fail("Window is hidden or minimized"));
        }
        if foreground && GetForegroundWindow() != hwnd {
            return Err(fail("Target is not the foreground window"));
        }
    }
    Ok(hwnd)
}

fn inspect(hwnd: HWND, cfg: &Window) -> Result<Option<WindowInfo>> {
    // SAFETY: local buffers stay valid during each synchronous API call. A zero
    // caption length is normal; clear last error to distinguish that from failure.
    let (title, class_name) = unsafe {
        SetLastError(ERROR_SUCCESS);
        let n = GetWindowTextLengthW(hwnd);
        if n == 0 && GetLastError() != ERROR_SUCCESS {
            return Err(api(
                "GetWindowTextLengthW",
                &windows::core::Error::from_win32(),
            ));
        }
        let mut text = vec![0u16; n as usize + 1];
        SetLastError(ERROR_SUCCESS);
        let written = GetWindowTextW(hwnd, &mut text) as usize;
        if written == 0 && GetLastError() != ERROR_SUCCESS {
            return Err(api("GetWindowTextW", &windows::core::Error::from_win32()));
        }
        let title = String::from_utf16_lossy(&text[..written]);
        if !title.contains(&cfg.title_keyword) {
            return Ok(None);
        }
        let mut class = [0; 256];
        let count = GetClassNameW(hwnd, &mut class) as usize;
        if count == 0 {
            return Err(api("GetClassNameW", &windows::core::Error::from_win32()));
        }
        (title, String::from_utf16_lossy(&class[..count]))
    };
    if cfg
        .class_filter
        .as_deref()
        .is_some_and(|c| !c.is_empty() && c != class_name)
    {
        return Ok(None);
    }
    let pid = pid_of(hwnd)?;
    let process_name = process_name(pid)?;
    if !without_exe(&process_name).eq_ignore_ascii_case(without_exe(&cfg.process_name)) {
        return Ok(None);
    }
    let (r, p, client_width, client_height) = geometry(hwnd)?;
    // SAFETY: query-only APIs on the enumerated HWND.
    let (foreground, minimized, dpi) = unsafe {
        (
            GetForegroundWindow() == hwnd,
            IsIconic(hwnd).as_bool(),
            GetDpiForWindow(hwnd),
        )
    };
    if dpi == 0 || pid_of(hwnd)? != pid {
        return Err(fail("Window disappeared during inspection"));
    }
    Ok(Some(WindowInfo {
        hwnd: hwnd.0 as isize,
        pid,
        process_name,
        class_name,
        title,
        window_rect: (r.left, r.top, r.right, r.bottom),
        client_width,
        client_height,
        dpi,
        foreground,
        minimized,
        client_x: p.x,
        client_y: p.y,
    }))
}
impl WindowLocator {
    pub fn list(config: &Window) -> Result<Vec<WindowInfo>> {
        let mut handles: Vec<HWND> = Vec::new();
        // SAFETY: the Vec and its borrow outlive all synchronous callbacks.
        unsafe { EnumWindows(Some(collect), LPARAM((&raw mut handles) as isize)) }
            .map_err(|e| api("EnumWindows", &e))?;
        let mut found = Vec::new();
        for hwnd in handles {
            match inspect(hwnd, config) {
                Ok(Some(w)) => found.push(w),
                Ok(None) => {}
                Err(e) => tracing::warn!(?hwnd, "Window inspection skipped: {e}"),
            }
        }
        Ok(found)
    }
    pub fn locate(config: &Window) -> Result<WindowInfo> {
        Self::list(config)?
            .into_iter()
            .min_by_key(|w| (w.minimized, !w.foreground))
            .ok_or_else(|| fail("No matching visible game window"))
    }
}

pub fn resize_client_area(info: &WindowInfo, width: u32, height: u32) -> Result<()> {
    let hwnd = checked_hwnd(info, false)?;
    if width == 0 || height == 0 {
        return Err(fail("Empty resize target"));
    }
    let (r, _, cw, ch) = geometry(hwnd)?;
    let dim = |outer: u32, actual: u32, target: u32| {
        outer
            .checked_sub(actual)
            .and_then(|v| v.checked_add(target))
            .and_then(|v| i32::try_from(v).ok())
            .ok_or_else(|| fail("Invalid resize geometry"))
    };
    let w = dim(r.right.abs_diff(r.left), cw, width)?;
    let h = dim(r.bottom.abs_diff(r.top), ch, height)?;
    // SAFETY: preserve position, focus and z-order; all dimensions checked above.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .map_err(|e| api("SetWindowPos", &e))?;
    let (_, _, cw, ch) = geometry(hwnd)?;
    if (cw, ch) != (width, height) {
        return Err(fail(format_args!(
            "Requested {width}x{height}, window accepted {cw}x{ch}"
        )));
    }
    Ok(())
}
