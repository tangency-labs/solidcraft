//! The console of `solidcraft-cli.exe`, for this window program when it runs as the CLI (Windows).
//!
//! `solidcraft.exe` is a window program, so Windows gives it no console. The CLI launcher
//! (apps/solidcraft-cli/src/bundle_stub.rs) starts it with `--cli` and the launcher's standard
//! input, output and error. Attaching to the launcher's console lets Ctrl+C reach the CLI and end
//! it, as it ends the real `solidcraft-cli.exe`, and lets output reach the console when it isn't
//! redirected. Handles the launcher passed (a file, a pipe) stay as they are. A launcher without a
//! console (an MCP client's pipes) leaves nothing to attach to; the handles still work.
//!
//! Attaching has no safe API, hence the `unsafe_code` allowance on this module (the app crate
//! denies it; see Cargo.toml).
#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};

pub fn attach_to_the_launchers_console() {
    const STD: [STD_HANDLE; 3] = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
    // SAFETY: plain Win32 calls with constant arguments; handles are only read and written back.
    unsafe {
        let given: [HANDLE; 3] = STD.map(|std| GetStdHandle(std));
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        // Attaching may point the standard handles at the console; keep the ones the launcher passed.
        for (std, handle) in STD.into_iter().zip(given) {
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                SetStdHandle(std, handle);
            }
        }
    }
}
