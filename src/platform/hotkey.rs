//! System-wide hotkeys, registered on a dedicated thread. The OS waits for
//! either keyboard messages or our shutdown event; no periodic polling.
use super::{api, fail};
use crate::{config::Hotkeys, error::Result};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_FAILED, WAIT_OBJECT_0},
        System::Threading::{CreateEventW, INFINITE, SetEvent},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::PCWSTR,
};

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum HotkeyAction {
    Toggle,
    Exit,
    Capture,
}

/// Canonical (modifier mask, virtual key); MOD_NOREPEAT is a registration
/// policy, not part of the binding identity. The final token must be F1..F12.
pub fn parse(text: &str) -> Result<(u32, u32)> {
    let invalid = || {
        fail(format_args!(
            "Invalid hotkey {text:?}; expected [Ctrl+][Alt+][Shift+]F1..F12"
        ))
    };
    let mut tokens = text.split('+').map(str::trim);
    let key = tokens.next_back().ok_or_else(invalid)?;
    let vk = (1..=12u32)
        .find(|n| key.eq_ignore_ascii_case(&format!("F{n}")))
        .ok_or_else(invalid)?
        + u32::from(VK_F1.0)
        - 1;
    let mut modifiers = 0;
    for s in tokens {
        let m = if s.eq_ignore_ascii_case("ctrl") {
            MOD_CONTROL
        } else if s.eq_ignore_ascii_case("alt") {
            MOD_ALT
        } else if s.eq_ignore_ascii_case("shift") {
            MOD_SHIFT
        } else {
            return Err(invalid());
        };
        if modifiers & m.0 != 0 {
            return Err(invalid());
        }
        modifiers |= m.0;
    }
    Ok((modifiers, vk))
}

#[derive(Debug)]
struct Registrations(usize);
impl Drop for Registrations {
    fn drop(&mut self) {
        for id in 1..=self.0 {
            // SAFETY: this guard lives and dies on the registering message-loop thread.
            if let Err(e) = unsafe { UnregisterHotKey(None, id as i32) } {
                tracing::warn!(id, "UnregisterHotKey failed: {e}");
            }
        }
    }
}
fn register(keys: &[(u32, u32); 3]) -> Result<Registrations> {
    let mut bound = Registrations(0);
    for (n, &(m, vk)) in keys.iter().enumerate() {
        let id = (n + 1) as i32;
        // SAFETY: thread-local binding with unique nonzero ID and validated VK.
        unsafe { RegisterHotKey(None, id, HOT_KEY_MODIFIERS(m) | MOD_NOREPEAT, vk) }.map_err(
            |e| {
                tracing::warn!(id, vk, "RegisterHotKey failed: {e}");
                api("RegisterHotKey", &e)
            },
        )?;
        bound.0 += 1;
    }
    Ok(bound)
}
fn pump(stop: &OwnedHandle, callback: &impl Fn(HotkeyAction)) {
    let handles = [HANDLE(stop.as_raw_handle())];
    loop {
        // SAFETY: stop is held for the entire wait; thread has no windows, only
        // thread messages. Drain before waiting so unread messages aren't lost.
        let wait =
            unsafe { MsgWaitForMultipleObjects(Some(&handles), false, INFINITE, QS_ALLINPUT) };
        if wait == WAIT_OBJECT_0 {
            return;
        }
        if wait == WAIT_FAILED {
            tracing::warn!("Hotkey wait failed: {}", windows::core::Error::from_win32());
            return;
        }
        if wait.0 != WAIT_OBJECT_0.0 + 1 {
            tracing::warn!(?wait, "Unexpected hotkey wait result");
            return;
        }
        let mut msg = MSG::default();
        // SAFETY: caller owns MSG storage and dequeues only its own messages.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                return;
            }
            if msg.message == WM_HOTKEY {
                match msg.wParam.0 {
                    1 => callback(HotkeyAction::Toggle),
                    2 => callback(HotkeyAction::Exit),
                    3 => callback(HotkeyAction::Capture),
                    other => tracing::warn!(other, "Unknown hotkey ID"),
                }
            }
        }
    }
}
#[derive(Debug)]
pub struct HotkeyThread {
    stop: Arc<OwnedHandle>,
    join: Option<JoinHandle<()>>,
}
impl HotkeyThread {
    /// Atomic startup: either all bindings are live, or all are rolled back.
    pub fn start(
        config: &Hotkeys,
        callback: impl Fn(HotkeyAction) + Send + 'static,
    ) -> Result<Self> {
        let keys = [
            parse(&config.toggle_pause)?,
            parse(&config.safe_exit)?,
            parse(&config.quick_capture)?,
        ];
        if keys[0] == keys[1] || keys[0] == keys[2] || keys[1] == keys[2] {
            return Err(fail("Duplicate global hotkey bindings"));
        }
        // SAFETY: creates an unnamed manual-reset event; ownership is transferred
        // exactly once to OwnedHandle. Both threads retain it through Arc.
        let stop = unsafe {
            let h = CreateEventW(None, true, false, PCWSTR::null())
                .map_err(|e| api("CreateEventW", &e))?;
            Arc::new(OwnedHandle::from_raw_handle(h.0))
        };
        let signal = Arc::clone(&stop);
        let (ready, rx) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("autoladle-hotkeys".into())
            .spawn(move || match register(&keys) {
                Ok(_registered) => {
                    if let Err(e) = ready.send(Ok(())) {
                        tracing::warn!("Hotkey owner disappeared: {e}");
                        return;
                    }
                    pump(&signal, &callback);
                }
                Err(e) => {
                    if let Err(send) = ready.send(Err(e)) {
                        tracing::warn!("Unable to report registration failure: {send}");
                    }
                }
            })
            .map_err(|e| fail(format_args!("Hotkey thread spawn: {e}")))?;
        let worker = Self {
            stop,
            join: Some(join),
        };
        rx.recv()
            .map_err(|e| fail(format_args!("Hotkey initialization: {e}")))??;
        Ok(worker)
    }
}
impl Drop for HotkeyThread {
    fn drop(&mut self) {
        // SAFETY: Arc retains the shutdown handle until both threads are finished.
        if let Err(e) = unsafe { SetEvent(HANDLE(self.stop.as_raw_handle())) } {
            tracing::warn!("Hotkey shutdown signal failed: {e}");
            return;
        }
        if let Some(join) = self.join.take()
            && join.thread().id() != thread::current().id()
            && join.join().is_err()
        {
            tracing::warn!("Hotkey thread panicked");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_function_keys() -> Result<()> {
        for n in 1..=12 {
            assert_eq!(parse(&format!("F{n}"))?, (0, 0x70 + n - 1));
        }
        Ok(())
    }
    #[test]
    fn equivalent_chords_normalize() -> Result<()> {
        let a = parse(" Ctrl + alt +SHIFT + f10 ")?;
        assert_eq!(a, parse("Shift+Ctrl+Alt+F10")?);
        assert_eq!(a, (7, 0x79));
        Ok(())
    }
    #[test]
    fn invalid_bindings_are_rejected() {
        for s in [
            "",
            "F0",
            "F13",
            "F01",
            "F+1",
            "F1+F2",
            "F1+Ctrl",
            "Ctrl",
            "Ctrl+",
            "Ctrl++F8",
            "+F1",
            "Cmd+F1",
            "Ctrl+ctrl+F2",
            "Alt+A",
            "F２",
        ] {
            assert!(parse(s).is_err(), "accepted {s:?}");
        }
    }
}
