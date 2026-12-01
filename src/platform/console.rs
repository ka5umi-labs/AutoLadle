//! Preserve inherited CLI pipes and use the parent's console when launched there.
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};

pub fn attach_parent_console() {
    // SAFETY: These are documented standard-handle selectors and a parent process
    // pseudo-ID. We neither close inherited handles nor pass any memory to Win32.
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_err() && GetStdHandle(STD_ERROR_HANDLE).is_err() {
            // A shell without a console is also a valid caller.
            if let Err(error) = AttachConsole(ATTACH_PARENT_PROCESS) {
                tracing::trace!(%error, "parent console unavailable");
            }
        }
    }
}
