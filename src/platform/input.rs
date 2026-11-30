use super::{
    api, fail,
    window::{WindowInfo, checked_hwnd, geometry},
};
use crate::{error::Result, vision::roi::Rect};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Debug)]
pub struct Win32InputController;

/// Requested point and allowed landing rectangle, both in physical client pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClientTarget {
    pub x: u32,
    pub y: u32,
    pub bounds: Rect,
}
impl ClientTarget {
    fn check(self, point: (u32, u32)) -> Result<()> {
        if !self.bounds.contains(point.0, point.1) {
            return Err(fail("Pointer outside the verified action rectangle"));
        }
        Ok(())
    }
}

/// A tap submitted to the OS (not an acknowledgement from the game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputReceipt {
    /// Physical client pixels sampled immediately before LEFTDOWN.
    pub client_x: u32,
    pub client_y: u32,
    /// Elapsed time from successful LEFTDOWN submission through successful LEFTUP.
    pub hold_ms: u64,
}

fn send(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32) -> Result<()> {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    // SAFETY: SendInput copies exactly one live INPUT with its mouse union arm initialized.
    if unsafe { SendInput(&[input], size_of::<INPUT>() as i32) } != 1 {
        return Err(api(
            "SendInput (possibly blocked by UIPI)",
            &windows::core::Error::from_win32(),
        ));
    }
    Ok(())
}
fn absolute(value: i32, start: i32, length: i32) -> Result<i32> {
    let offset = i64::from(value) - i64::from(start);
    if length <= 0 || offset < 0 || offset >= i64::from(length) {
        return Err(fail("Point outside virtual desktop"));
    }
    Ok((((offset * 2 + 1) * 32768 / i64::from(length)).min(65535)) as i32)
}
fn move_to(p: POINT) -> Result<()> {
    // SAFETY: GetSystemMetrics takes only documented virtual desktop selectors.
    let (x, y) = unsafe {
        (
            absolute(
                p.x,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
            )?,
            absolute(
                p.y,
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )?,
        )
    };
    send(
        MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE,
        x,
        y,
    )
}
fn cursor() -> Result<POINT> {
    let mut p = POINT::default();
    // SAFETY: valid writable out-pointer.
    unsafe { GetCursorPos(&mut p) }.map_err(|e| api("GetCursorPos", &e))?;
    Ok(p)
}
fn client_origin(hwnd: HWND, window: &WindowInfo) -> Result<POINT> {
    let (_, p, w, h) = geometry(hwnd)?;
    if (w, h) != (window.client_width, window.client_height) {
        return Err(fail("Client resized"));
    }
    Ok(p)
}
fn target(p: POINT, window: &WindowInfo, x: u32, y: u32) -> Result<POINT> {
    if x >= window.client_width || y >= window.client_height {
        return Err(fail("Input point outside client"));
    }
    let add = |v: i32, d: u32| {
        i32::try_from(i64::from(v) + i64::from(d)).map_err(|_| fail("Client coordinate overflow"))
    };
    Ok(POINT {
        x: add(p.x, x)?,
        y: add(p.y, y)?,
    })
}
fn near_target(actual: POINT, end: POINT) -> bool {
    actual.x.abs_diff(end.x) <= 2 && actual.y.abs_diff(end.y) <= 2
}
fn client_position(actual: POINT, origin: POINT, width: u32, height: u32) -> Result<(u32, u32)> {
    let x = i64::from(actual.x) - i64::from(origin.x);
    let y = i64::from(actual.y) - i64::from(origin.y);
    if !(0..i64::from(width)).contains(&x) || !(0..i64::from(height)).contains(&y) {
        return Err(fail("Actual pointer outside client"));
    }
    Ok((x as u32, y as u32))
}
fn hold_duration(requested: Duration) -> Duration {
    if requested.is_zero() {
        Duration::from_millis(rand::random_range(45..=85))
    } else {
        requested
    }
}
const POLL: Duration = Duration::from_millis(5);
/// False if interrupted. After LEFTUP this only shortens the cooldown.
fn wait_uncancelled(delay: Duration, flag: &AtomicBool) -> bool {
    let start = Instant::now();
    while !flag.load(Ordering::Acquire) {
        let left = delay.saturating_sub(start.elapsed());
        if left.is_zero() {
            return true;
        }
        thread::sleep(left.min(POLL));
    }
    false
}
fn hit(hwnd: HWND, p: POINT) -> Result<()> {
    // SAFETY: read-only OS hit test; allow child render surfaces but not another
    // top-level window or an overlapping popup, even with foreground guard off.
    if unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) } != hwnd {
        return Err(fail("Input point obscured or off screen"));
    }
    Ok(())
}
fn check_cancel(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Acquire) {
        return Err(fail("Input cancelled"));
    }
    Ok(())
}
struct Pressed(bool);
impl Pressed {
    fn release(&mut self) -> Result<()> {
        send(MOUSEEVENTF_LEFTUP, 0, 0)?;
        self.0 = false;
        Ok(())
    }
}
impl Drop for Pressed {
    fn drop(&mut self) {
        if self.0
            && let Err(e) = self.release()
        {
            tracing::warn!("Emergency mouse release failed: {e}");
        }
    }
}
impl Win32InputController {
    /// Coordinates are relative to the captured client area. `true` cancels;
    /// zero movement steps jumps directly. Does not activate or raise a window.
    pub fn act(
        x: u32,
        y: u32,
        duration: Duration,
        smooth_steps: u32,
        cancellation: &AtomicBool,
        window: &WindowInfo,
        require_foreground: bool,
    ) -> Result<InputReceipt> {
        Self::act_bounded(
            ClientTarget {
                x,
                y,
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: window.client_width,
                    height: window.client_height,
                },
            },
            duration,
            smooth_steps,
            cancellation,
            window,
            require_foreground,
        )
    }
    pub(crate) fn act_bounded(
        destination: ClientTarget,
        duration: Duration,
        smooth_steps: u32,
        cancellation: &AtomicBool,
        window: &WindowInfo,
        require_foreground: bool,
    ) -> Result<InputReceipt> {
        let (x, y) = (destination.x, destination.y);
        destination.check((x, y))?;
        check_cancel(cancellation)?;
        let hwnd = checked_hwnd(window, require_foreground)?;
        let origin = client_origin(hwnd, window)?;
        let end = target(origin, window, x, y)?;
        let duration = hold_duration(duration);
        hit(hwnd, end)?;
        let start = cursor()?;
        let steps = smooth_steps.clamp(1, 128);
        let bend = if steps > 1 {
            rand::random_range(-5.0f64..=5.0)
        } else {
            0.0
        };
        for i in 1..=steps {
            check_cancel(cancellation)?;
            checked_hwnd(window, require_foreground)?;
            let p = if i == steps {
                end
            } else {
                let t = f64::from(i) / f64::from(steps);
                let s = t * t * (3.0 - 2.0 * t);
                let b = bend * 4.0 * t * (1.0 - t);
                let coord = |a: i32, z: i32, curve: f64| {
                    (f64::from(a) + (f64::from(z) - f64::from(a)) * s + curve).round() as i32
                };
                POINT {
                    x: coord(start.x, end.x, b),
                    y: coord(start.y, end.y, -b),
                }
            };
            move_to(p)?;
            if i < steps {
                thread::sleep(Duration::from_millis(rand::random_range(2..=6)));
            }
        }
        if !wait_uncancelled(
            Duration::from_millis(rand::random_range(15..=25)),
            cancellation,
        ) {
            return Err(fail("Input cancelled during pointer settle"));
        }
        let guard = || -> Result<(u32, u32)> {
            checked_hwnd(window, require_foreground)?;
            if client_origin(hwnd, window)? != origin {
                return Err(fail("Client origin moved"));
            }
            let actual = cursor()?;
            if !near_target(actual, end) {
                return Err(fail("Pointer moved more than 2px from target"));
            }
            let client =
                client_position(actual, origin, window.client_width, window.client_height)?;
            destination.check(client)?;
            hit(hwnd, actual)?;
            check_cancel(cancellation)?;
            Ok(client)
        };
        // SAFETY: query only key state; never release a button already held by the user.
        if unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0 {
            return Err(fail("Left button already in use"));
        }
        let (client_x, client_y) = guard()?;
        send(MOUSEEVENTF_LEFTDOWN, 0, 0)?;
        let mut pressed = Pressed(true);
        let started = Instant::now();
        loop {
            guard()?;
            let left = duration.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            thread::sleep(left.min(POLL));
        }
        pressed.release()?;
        let receipt = InputReceipt {
            client_x,
            client_y,
            hold_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        };
        // Both input events are already submitted. Cancellation now skips only
        // the remaining inter-tap delay; reporting failure could cause a retry.
        wait_uncancelled(
            Duration::from_millis(rand::random_range(10..=20)),
            cancellation,
        );
        Ok(receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tolerance_does_not_expand_action_bounds_into_adjacent_control() -> Result<()> {
        let canvas = Rect {
            x: 383,
            y: 769,
            width: 21,
            height: 28,
        };
        let b = canvas
            .to_client(55, 535, 1008)
            .ok_or_else(|| fail("bad fixture"))?;
        let t = ClientTarget {
            x: b.x,
            y: b.y,
            bounds: b,
        };
        let origin = POINT { x: -400, y: -20 };
        let intended = POINT { x: -17, y: 804 };
        let accepted = POINT { x: -16, y: 805 };
        let rejected = POINT { x: -18, y: 804 };
        assert!(near_target(accepted, intended) && near_target(rejected, intended));
        t.check(client_position(accepted, origin, 535, 1008)?)?;
        assert!(
            t.check(client_position(rejected, origin, 535, 1008)?)
                .is_err()
        );
        assert!(t.check((b.x + b.width, b.y)).is_err());
        assert!(canvas.to_client(u32::MAX, 535, 1008).is_none());
        assert!(canvas.to_client(55, 535, 820).is_none());
        Ok(())
    }
    #[test]
    fn pointer_tolerance_is_two_pixels_per_axis_even_at_extremes() {
        let end = POINT { x: -50, y: 20 };
        for dx in -3i32..=3 {
            for dy in -3i32..=3 {
                assert_eq!(
                    near_target(
                        POINT {
                            x: end.x + dx,
                            y: end.y + dy
                        },
                        end
                    ),
                    dx.abs() <= 2 && dy.abs() <= 2
                );
            }
        }
        assert!(!near_target(
            POINT {
                x: i32::MIN,
                y: i32::MAX
            },
            POINT {
                x: i32::MAX,
                y: i32::MIN
            }
        ));
    }
    #[test]
    fn actual_position_must_still_be_inside_client() -> Result<()> {
        let origin = POINT { x: -100, y: -20 };
        assert_eq!(
            client_position(POINT { x: -91, y: -1 }, origin, 10, 20)?,
            (9, 19)
        );
        for p in [
            POINT { x: -101, y: -20 },
            POINT { x: -100, y: -21 },
            POINT { x: -90, y: -20 },
            POINT { x: -100, y: 0 },
        ] {
            assert!(client_position(p, origin, 10, 20).is_err());
        }
        Ok(())
    }
    #[test]
    fn zero_hold_selects_click_range_but_explicit_holds_are_unchanged() {
        for _ in 0..256 {
            assert!((45..=85).contains(&hold_duration(Duration::ZERO).as_millis()));
        }
        for requested in [Duration::from_nanos(1), Duration::from_secs(3)] {
            assert_eq!(hold_duration(requested), requested);
        }
    }
    #[test]
    fn cancelled_delay_does_not_wait_for_deadline() {
        let flag = AtomicBool::new(true);
        assert!(!wait_uncancelled(Duration::MAX, &flag));
    }
    #[test]
    fn negative_virtual_origin_roundtrips() -> Result<()> {
        for pixel in -1920..2560 {
            let normalized = absolute(pixel, -1920, 4480)?;
            assert_eq!(normalized * 4480 / 65536 - 1920, pixel);
        }
        assert!(absolute(-1921, -1920, 4480).is_err());
        assert!(absolute(2560, -1920, 4480).is_err());
        Ok(())
    }
}
