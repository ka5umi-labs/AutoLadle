use crate::error::Result;
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 as V2,
    GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
};

/// Call before creating windows, graphics devices or worker threads.
pub fn enable() -> Result<()> {
    // SAFETY: V2 is a documented pseudo-handle. Neither API retains a pointer.
    unsafe {
        match SetProcessDpiAwarenessContext(V2) {
            Ok(()) => Ok(()),
            Err(_)
                if AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), V2).as_bool() =>
            {
                Ok(())
            }
            Err(e) => Err(super::api("SetProcessDpiAwarenessContext", &e)),
        }
    }
}
