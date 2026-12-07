use super::{
    api, fail,
    window::{WindowInfo, checked_hwnd, geometry},
};
use crate::{
    error::Result,
    vision::{
        cat_play::{Axis, DRAG_LIMIT},
        roi::Rect,
    },
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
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
            return Err(fail(format_args!(
                "Pointer outside the verified action rectangle: actual_client={point:?}, target_client=({}, {}), bounds={:?}",
                self.x, self.y, self.bounds
            )));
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

/// Normal completion of a visually monitored press. Interruptions carry an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HoldEnd {
    Probe,
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RapidEnd {
    Probe,
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RapidReceipt {
    /// Number of LEFTDOWN/LEFTUP pairs submitted to Windows.
    pub taps: u32,
    pub last: InputReceipt,
    pub end: RapidEnd,
}

const RAPID_LIMIT: u32 = 16;
const RAPID_GROUP: u32 = 4;
const HOLD_LIMIT: Duration = Duration::from_secs(45);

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
            || Ok(()),
        )
    }
    pub(crate) fn act_bounded(
        destination: ClientTarget,
        duration: Duration,
        smooth_steps: u32,
        cancellation: &AtomicBool,
        window: &WindowInfo,
        require_foreground: bool,
        before_press: impl FnOnce() -> Result<()>,
    ) -> Result<InputReceipt> {
        let input = InputAttempt {
            destination,
            smooth_steps,
            cancellation,
            window,
            require_foreground,
        };
        let (receipt, _) =
            input.submit(hold_duration(duration), None, before_press, |_| Ok(true))?;
        Ok(receipt)
    }

    /// Position once, then sell from the same verified client rectangle. Capture
    /// runs synchronously on the caller's thread, always with the button up.
    pub(crate) fn rapid_tap(
        destination: ClientTarget,
        smooth_steps: u32,
        cancellation: &AtomicBool,
        window: &WindowInfo,
        should_continue: impl FnMut() -> Result<bool>,
    ) -> Result<RapidReceipt> {
        let input = InputAttempt {
            destination,
            smooth_steps,
            cancellation,
            window,
            require_foreground: true,
        };
        let guard = input.position().map_err(|e| rapid_error(0, &e))?;
        let started = Instant::now();
        let mut rng = rand::rng();
        rapid_batch(
            || guard.check(),
            || {
                // SAFETY: read-only query. Do not send UP for a button already held by the user.
                if unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0 {
                    return Err(fail("Left button already in use"));
                }
                send(MOUSEEVENTF_LEFTDOWN, 0, 0)?;
                let mut pressed = Pressed(true);
                Ok(move || pressed.release())
            },
            should_continue,
            || started.elapsed(),
            thread::sleep,
            || rapid_timing(&mut rng),
        )
    }

    /// The caller retains its thread-affine capture resources. Only the input
    /// thread touches the mouse and it can release it during a blocked probe.
    pub(crate) fn hold_while(
        destination: ClientTarget,
        min_hold: Duration,
        smooth_steps: u32,
        cancellation: &AtomicBool,
        window: &WindowInfo,
        should_continue: impl FnMut() -> Result<bool>,
    ) -> Result<(InputReceipt, HoldEnd)> {
        let input = InputAttempt {
            destination,
            smooth_steps,
            cancellation,
            window,
            require_foreground: true,
        };
        with_probes(
            min_hold.clamp(Duration::from_millis(250), Duration::from_secs(2)),
            || Duration::from_millis(rand::random_range(180..=240)),
            |poll| input.submit(HOLD_LIMIT, None, || Ok(()), poll),
            should_continue,
        )
    }
    pub(crate) fn drag_while(
        destination: ClientTarget,
        axis: Axis,
        smooth_steps: u32,
        cancellation: &AtomicBool,
        window: &WindowInfo,
        should_continue: impl FnMut() -> Result<bool>,
    ) -> Result<(InputReceipt, HoldEnd)> {
        let input = InputAttempt {
            destination,
            smooth_steps,
            cancellation,
            window,
            require_foreground: true,
        };
        with_probes(
            Duration::from_millis(300),
            || Duration::from_millis(300),
            |poll| input.submit(DRAG_LIMIT, Some(axis), || Ok(()), poll),
            should_continue,
        )
        .map_err(|e| {
            crate::error::AppError::Input(format!(
                "type=DragOscillate axis={axis:?} target_client=({}, {}) release_reason={e}",
                destination.x, destination.y
            ))
        })
    }
}

fn rapid_timing(rng: &mut impl rand::Rng) -> (Duration, Duration) {
    (
        Duration::from_millis(rng.random_range(35..=55)),
        Duration::from_millis(rng.random_range(35..=65)),
    )
}

fn rapid_error(sent: u32, error: &crate::error::AppError) -> crate::error::AppError {
    fail(format_args!("RapidTap sent={sent}: {}", error.detail()))
}

/// No movement after positioning. `down` gives the batch ownership of the
/// matching release. A partial failure reports all successfully submitted pairs,
/// including a press shortened by cancellation if its UP was submitted.
fn rapid_batch<Release: FnOnce() -> Result<()>>(
    guard: impl Fn() -> Result<(u32, u32)>,
    mut down: impl FnMut() -> Result<Release>,
    mut probe: impl FnMut() -> Result<bool>,
    now: impl Fn() -> Duration,
    mut sleep: impl FnMut(Duration),
    mut timing: impl FnMut() -> (Duration, Duration),
) -> Result<RapidReceipt> {
    let mut wait = |start: Duration, delay: Duration| loop {
        guard()?;
        let left = delay.saturating_sub(now().saturating_sub(start));
        if left.is_zero() {
            return Ok(());
        }
        sleep(POLL.min(left));
    };
    let mut sent = 0u32;
    let result = (|| loop {
        let (hold, gap) = timing();
        let (client_x, client_y) = guard()?;
        let release = down()?;
        let pressed = now();
        let status: Result<()> = wait(pressed, hold);
        release().map_err(|e| {
            fail(format_args!(
                "LEFTUP failed: {}; press status={status:?}",
                e.detail()
            ))
        })?;
        let released = now();
        sent += 1;
        status?;
        let last = InputReceipt {
            client_x,
            client_y,
            hold_ms: u64::try_from(released.saturating_sub(pressed).as_millis())
                .unwrap_or(u64::MAX),
        };
        if sent == RAPID_LIMIT {
            return Ok(RapidReceipt {
                taps: sent,
                last,
                end: RapidEnd::Limit,
            });
        }
        wait(released, gap)?;
        if sent.is_multiple_of(RAPID_GROUP) && !probe()? {
            return Ok(RapidReceipt {
                taps: sent,
                last,
                end: RapidEnd::Probe,
            });
        }
    })();
    result.map_err(|e| rapid_error(sent, &e))
}

/// One request may be in flight. The input thread never waits for a channel
/// operation. The caller blocks between probes, including during mouse travel.
fn with_probes<T: Send>(
    first: Duration,
    interval: impl Fn() -> Duration + Send,
    drive: impl FnOnce(&mut dyn FnMut(Duration) -> Result<bool>) -> Result<T> + Send,
    mut probe: impl FnMut() -> Result<bool>,
) -> Result<T> {
    thread::scope(|scope| {
        let (request, requests) = mpsc::sync_channel(1);
        let (answer, answers) = mpsc::sync_channel(1);
        let input = thread::Builder::new()
            .name("autoladle-hold".into())
            .spawn_scoped(scope, move || {
                let mut next = first;
                let mut pending = false;
                drive(&mut |elapsed| {
                    if pending {
                        match answers.try_recv() {
                            Ok(result) => {
                                pending = false;
                                return result;
                            }
                            Err(mpsc::TryRecvError::Empty) => (),
                            Err(mpsc::TryRecvError::Disconnected) => {
                                return Err(fail("Hold probe disconnected"));
                            }
                        }
                    } else if elapsed >= next {
                        request
                            .try_send(())
                            .map_err(|e| fail(format_args!("Hold probe request: {e}")))?;
                        // Schedule start-to-start. Never overlap probes, even if a capture
                        // takes longer than the interval on a busy renderer.
                        next = elapsed + interval();
                        pending = true;
                    }
                    Ok(true)
                })
            })?;
        while requests.recv().is_ok() {
            if let Err(late) = answer.send(probe()) {
                tracing::warn!("Hold ended before the pending probe returned: {:?}", late.0);
                break;
            }
        }
        input
            .join()
            .map_err(|_| fail("Hold input thread panicked"))?
    })
}

/// Always attempt LEFTUP before reporting the stop condition, including a
/// failed guard or probe. The caller keeps its RAII guard armed if LEFTUP fails.
fn supervise_press(
    limit: Duration,
    mut guard: impl FnMut() -> Result<()>,
    mut poll: impl FnMut(Duration) -> Result<bool>,
    elapsed: impl Fn() -> Duration,
    mut sleep: impl FnMut(Duration),
    release: impl FnOnce() -> Result<()>,
) -> Result<(u64, HoldEnd)> {
    let outcome = (|| loop {
        guard()?;
        let held = elapsed();
        if held >= limit {
            return Ok(HoldEnd::Limit);
        }
        if !poll(held)? {
            return Ok(HoldEnd::Probe);
        }
        sleep(POLL.min(limit.saturating_sub(elapsed())));
    })();
    let released = release();
    let hold_ms = u64::try_from(elapsed().as_millis()).unwrap_or(u64::MAX);
    if let Err(e) = released {
        return Err(fail(format_args!(
            "LEFTUP failed: {}; hold_ms={hold_ms}; stop={outcome:?}",
            e.detail()
        )));
    }
    outcome
        .map(|end| (hold_ms, end))
        .map_err(|e: crate::error::AppError| {
            tracing::warn!(hold_ms, "LEFTUP after interrupted press: {e}");
            fail(format_args!(
                "{}; LEFTUP submitted, hold_ms={hold_ms}",
                e.detail()
            ))
        })
}

struct InputAttempt<'a> {
    destination: ClientTarget,
    smooth_steps: u32,
    cancellation: &'a AtomicBool,
    window: &'a WindowInfo,
    require_foreground: bool,
}
fn oscillation_point(d: ClientTarget, axis: Axis, elapsed: Duration, amplitude: u32) -> (u32, u32) {
    let phase = (elapsed.as_secs_f64() * std::f64::consts::TAU / 0.300).sin();
    let coordinate = |start: u32, lo: u32, size: u32| {
        let travel = if phase >= 0.0 {
            lo + size - 1 - start
        } else {
            start - lo
        };
        (f64::from(start) + phase * f64::from(travel.min(amplitude))).round() as u32
    };
    match axis {
        Axis::Horizontal => (coordinate(d.x, d.bounds.x, d.bounds.width), d.y),
        Axis::Vertical => (d.x, coordinate(d.y, d.bounds.y, d.bounds.height)),
    }
}

struct PointerGuard<'a, 'w> {
    input: &'a InputAttempt<'w>,
    hwnd: HWND,
    origin: POINT,
    expected: POINT,
}
impl PointerGuard<'_, '_> {
    fn check(&self) -> Result<(u32, u32)> {
        let Self {
            input,
            hwnd,
            origin,
            expected: end,
        } = *self;
        let InputAttempt {
            window,
            require_foreground,
            destination,
            cancellation,
            ..
        } = *input;

        checked_hwnd(window, require_foreground)?;
        if client_origin(hwnd, window)? != origin {
            return Err(fail("Client origin moved"));
        }
        let actual = cursor()?;
        if !near_target(actual, end) {
            return Err(fail("Pointer moved more than 2px from target"));
        }
        let client = client_position(actual, origin, window.client_width, window.client_height)?;
        destination.check(client)?;
        hit(hwnd, actual)?;
        check_cancel(cancellation)?;
        Ok(client)
    }
    fn advance(&mut self, axis: Axis, elapsed: Duration) -> Result<()> {
        let d = self.input.destination;
        let (x, y) = oscillation_point(d, axis, elapsed, self.input.window.client_width / 6);
        d.check((x, y))?;
        let point = target(self.origin, self.input.window, x, y)?;
        hit(self.hwnd, point)?;
        move_to(point)?;
        self.expected = point;
        Ok(())
    }
}
impl InputAttempt<'_> {
    fn position(&self) -> Result<PointerGuard<'_, '_>> {
        let Self {
            destination,
            smooth_steps,
            cancellation,
            window,
            require_foreground,
        } = *self;
        let (x, y) = (destination.x, destination.y);
        destination.check((x, y))?;
        check_cancel(cancellation)?;
        let hwnd = checked_hwnd(window, require_foreground)?;
        let origin = client_origin(hwnd, window)?;
        let end = target(origin, window, x, y)?;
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
        Ok(PointerGuard {
            input: self,
            hwnd,
            origin,
            expected: end,
        })
    }

    fn submit(
        self,
        limit: Duration,
        axis: Option<Axis>,
        before_press: impl FnOnce() -> Result<()>,
        poll: impl FnMut(Duration) -> Result<bool>,
    ) -> Result<(InputReceipt, HoldEnd)> {
        let begin = || {
            let guard = self.position()?;
            before_press()?;
            // SAFETY: query only key state; never release a button already held by the user.
            if unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0 {
                return Err(fail("Left button already in use"));
            }
            let client = guard.check()?;
            send(MOUSEEVENTF_LEFTDOWN, 0, 0)?;
            Ok((Pressed(true), Instant::now(), client, guard))
        };
        let (mut pressed, started, (client_x, client_y), mut guard) = begin().map_err(|e| {
            fail(format_args!(
                "LEFTDOWN not submitted, hold_ms=0: {}",
                e.detail()
            ))
        })?;
        let (hold_ms, end) = supervise_press(
            limit,
            || {
                guard.check()?;
                if let Some(axis) = axis {
                    guard.advance(axis, started.elapsed())?;
                }
                Ok(())
            },
            poll,
            || started.elapsed(),
            thread::sleep,
            || pressed.release(),
        )?;
        if end == HoldEnd::Limit && limit == HOLD_LIMIT {
            tracing::info!(hold_ms, "已达到持续长按安全上限，已释放左键");
        }
        let receipt = InputReceipt {
            client_x,
            client_y,
            hold_ms,
        };
        // Both input events are already submitted. Cancellation now skips only
        // the remaining inter-tap delay; reporting failure could cause a retry.
        wait_uncancelled(
            Duration::from_millis(rand::random_range(10..=20)),
            self.cancellation,
        );
        Ok((receipt, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_stays_in_the_verified_client_rectangle_through_every_turn() {
        let target = ClientTarget {
            x: 110,
            y: 125,
            bounds: Rect {
                x: 100,
                y: 120,
                width: 90,
                height: 95,
            },
        };
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let point = |ms| oscillation_point(target, axis, Duration::from_millis(ms), 50);
            for ms in 0..=300 {
                let (x, y) = point(ms);
                assert!(target.bounds.contains(x, y));
            }
            assert_eq!(point(0), (110, 125));
            assert_eq!(point(300), (110, 125));
            match axis {
                Axis::Horizontal => assert_eq!((point(75), point(225)), ((160, 125), (100, 125))),
                Axis::Vertical => assert_eq!((point(75), point(225)), ((110, 175), (110, 120))),
            }
        }
    }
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
    // The simulated probe can only return after the input thread submits UP.
    // The virtual clock advances without a wall-clock sleep. A timeout on the
    // test rendezvous turns a regression into a failure instead of a hung test.
    fn stalled_probe(cancel_during_probe: bool) -> Result<()> {
        use std::cell::Cell;
        let first = Duration::from_millis(250);
        let timeout = Duration::from_secs(3);
        let flag = AtomicBool::new(false);
        let cancellation = &flag;
        let (started, probe_started) = mpsc::sync_channel(1);
        let (release, released) = mpsc::sync_channel(1);
        let saw_release = Cell::new(false);
        let result = with_probes(
            first,
            || Duration::from_millis(200),
            move |poll| {
                let clock = Cell::new(Duration::ZERO);
                supervise_press(
                    HOLD_LIMIT,
                    || check_cancel(cancellation),
                    poll,
                    || clock.get(),
                    |delay| {
                        assert!(delay <= POLL);
                        if clock.get() == first {
                            assert!(probe_started.recv_timeout(timeout).is_ok());
                        }
                        clock.set(clock.get() + delay);
                    },
                    || release.send(()).map_err(fail),
                )
            },
            || {
                flag.store(cancel_during_probe, Ordering::Release);
                started.send(()).map_err(fail)?;
                released.recv_timeout(timeout).map_err(fail)?;
                saw_release.set(true);
                Ok(true)
            },
        );
        assert!(saw_release.get());
        if cancel_during_probe {
            let reason = result
                .err()
                .ok_or_else(|| fail("Expected cancellation"))?
                .to_string();
            assert!(reason.contains("Input cancelled"));
            assert!(reason.contains("LEFTUP submitted, hold_ms=255"));
        } else {
            assert_eq!(result?, (45_000, HoldEnd::Limit));
        }
        Ok(())
    }

    #[test]
    fn cancel_releases_during_blocked_probe() -> Result<()> {
        stalled_probe(true)
    }

    #[test]
    fn deadline_releases_during_blocked_probe() -> Result<()> {
        stalled_probe(false)
    }

    #[test]
    fn probe_stop_and_error_both_release_once() -> Result<()> {
        use std::cell::Cell;
        for error in [false, true] {
            let clock = Cell::new(Duration::ZERO);
            let release_count = Cell::new(0);
            let result = supervise_press(
                HOLD_LIMIT,
                || Ok(()),
                |held| {
                    if held < POLL {
                        Ok(true)
                    } else if error {
                        Err(fail("Capture failed"))
                    } else {
                        Ok(false)
                    }
                },
                || clock.get(),
                |delay| clock.set(clock.get() + delay),
                || {
                    release_count.set(release_count.get() + 1);
                    Ok(())
                },
            );
            assert_eq!(release_count.get(), 1);
            if error {
                let reason = result
                    .err()
                    .ok_or_else(|| fail("Expected capture error"))?
                    .to_string();
                assert!(reason.contains("Capture failed"));
                assert!(reason.contains("hold_ms=5"));
                assert_eq!(reason.matches("窗口或系统操作失败").count(), 1);
            } else {
                assert_eq!(result?, (5, HoldEnd::Probe));
            }
        }
        Ok(())
    }
    #[test]
    fn rapid_tap_and_drag_already_cancelled_never_position_or_probe() -> Result<()> {
        let window = WindowInfo {
            hwnd: 0,
            pid: 0,
            process_name: String::new(),
            class_name: String::new(),
            title: String::new(),
            window_rect: (0, 0, 1, 1),
            client_width: 1,
            client_height: 1,
            dpi: 96,
            foreground: false,
            minimized: false,
            client_x: 0,
            client_y: 0,
        };
        let destination = ClientTarget {
            x: 0,
            y: 0,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
        };
        let drag = Win32InputController::drag_while(
            destination,
            Axis::Horizontal,
            8,
            &AtomicBool::new(true),
            &window,
            || Err(fail("Unexpected probe")),
        );
        assert!(
            matches!(drag, Err(crate::error::AppError::Input(ref msg)) if msg.contains("Input cancelled") && msg.contains("DragOscillate") && msg.matches("窗口或系统操作失败").count() == 1)
        );
        let result = Win32InputController::rapid_tap(
            destination,
            0,
            &AtomicBool::new(true),
            &window,
            || Err(fail("Unexpected probe")),
        );
        let error = result
            .err()
            .ok_or_else(|| fail("Expected cancellation before positioning"))?;
        assert!(error.to_string().contains("sent=0"));
        assert!(error.to_string().contains("Input cancelled"));
        Ok(())
    }

    #[test]
    fn rapid_batch_probes_with_button_up_and_observes_timing_and_cap() -> Result<()> {
        use rand::{SeedableRng, rngs::SmallRng};
        use std::cell::Cell;
        for stop in [4, 8, 12, 16] {
            let clock = Cell::new(Duration::ZERO);
            let held = Cell::new(false);
            let downs = Cell::new(0);
            let mut probes = Vec::new();
            let mut rng = SmallRng::seed_from_u64(17);
            let mut events = Vec::new();
            let receipt = rapid_batch(
                || Ok((29, 940)),
                || {
                    assert!(!held.replace(true));
                    downs.set(downs.get() + 1);
                    events.push(clock.get());
                    Ok(|| {
                        assert!(held.replace(false));
                        Ok(())
                    })
                },
                || {
                    assert!(!held.get());
                    probes.push(downs.get());
                    Ok(downs.get() < stop)
                },
                || clock.get(),
                |delay| {
                    assert!(delay > Duration::ZERO && delay <= POLL);
                    clock.set(clock.get() + delay);
                },
                || rapid_timing(&mut rng),
            )?;
            assert_eq!(receipt.taps, stop);
            assert_eq!(downs.get(), stop);
            assert_eq!(
                receipt.end,
                if stop == 16 {
                    RapidEnd::Limit
                } else {
                    RapidEnd::Probe
                }
            );
            assert_eq!(probes, (4..=stop.min(12)).step_by(4).collect::<Vec<_>>());
            assert_eq!((receipt.last.client_x, receipt.last.client_y), (29, 940));
            assert!(!held.get());
            let mut expected = Duration::ZERO;
            let mut rng = SmallRng::seed_from_u64(17);
            for (index, start) in events.into_iter().enumerate() {
                let (hold, gap) = rapid_timing(&mut rng);
                assert!((35..=55).contains(&hold.as_millis()));
                assert!((35..=65).contains(&gap.as_millis()));
                assert_eq!(start, expected);
                expected += hold;
                if index + 1 == stop as usize {
                    assert_eq!(u128::from(receipt.last.hold_ms), hold.as_millis());
                }
                if index + 1 < RAPID_LIMIT as usize {
                    expected += gap;
                }
            }
            assert_eq!(clock.get(), expected);
        }
        Ok(())
    }

    #[test]
    fn rapid_guard_interrupts_hold_gap_and_first_down_after_probe() -> Result<()> {
        use std::cell::Cell;
        // With 40 ms down and 40 ms up, t=80 is the second LEFTDOWN. A
        // cancellation during a slow probe is checked before the fifth DOWN.
        for (interrupt, pairs) in [(0, 0), (13, 1), (47, 1), (93, 2), (350, 4)] {
            let clock = Cell::new(Duration::ZERO);
            let flag = AtomicBool::new(false);
            let downs = Cell::new(0);
            let ups = Cell::new(0);
            let set_time = |time: Duration| {
                clock.set(time);
                flag.store(time.as_millis() >= interrupt, Ordering::Release);
            };
            set_time(Duration::ZERO);
            let result = rapid_batch(
                || {
                    check_cancel(&flag)?;
                    Ok((1, 2))
                },
                || {
                    downs.set(downs.get() + 1);
                    Ok(|| {
                        ups.set(ups.get() + 1);
                        Ok(())
                    })
                },
                || {
                    assert_eq!(downs.get(), ups.get());
                    set_time(clock.get() + Duration::from_millis(100));
                    Ok(true)
                },
                || clock.get(),
                |delay| set_time(clock.get() + delay),
                || (Duration::from_millis(40), Duration::from_millis(40)),
            );
            let message = result
                .err()
                .ok_or_else(|| fail("Expected cancellation"))?
                .to_string();
            assert!(message.contains("Input cancelled"));
            assert!(message.contains(&format!("sent={pairs}")));
            assert_eq!((downs.get(), ups.get()), (pairs, pairs));
            if interrupt < 350 {
                assert!(clock.get().as_millis() <= interrupt + POLL.as_millis());
            }
        }
        Ok(())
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
