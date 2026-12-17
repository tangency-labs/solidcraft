//! Lets Windows ask this window program to close while it runs as the CLI (Windows, #21067).
//!
//! An installer that replaces a program in use has Restart Manager close it first. Restart Manager
//! asks a window program through its windows and a console program with Ctrl+C. `solidcraft.exe --cli`
//! (an MCP server, for one) is a window program that shows no window, so there was nothing to ask:
//! Restart Manager then closed none of the programs in use, and the update failed or needed a restart.
//!
//! So the CLI keeps a hidden window, on a thread of its own, that ends the process when Windows says
//! to, as Ctrl+C ends it. Nothing else changes: no window shows, and without this one (no desktop to
//! put it on) the CLI runs as before.
//!
//! Windows has no safe API for this, hence the `unsafe_code` allowance on this module (the app crate
//! denies it; see Cargo.toml).
#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, STATUS_CONTROL_C_EXIT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassW, WM_CLOSE, WM_ENDSESSION, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows_sys::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("SolidCraftCliClose");

/// Start answering Windows' requests to close. The thread lives as long as the process.
pub fn answer_close_requests() {
    if let Err(error) = std::thread::Builder::new().name("cli close".into()).spawn(serve) {
        log::warn!("the CLI cannot answer requests to close: {error}");
    }
}

fn serve() {
    // SAFETY: plain Win32 calls; the class and its name are constants, the window belongs to this
    // thread, and `message` outlives each call that uses it.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: CLASS, ..std::mem::zeroed() };
        if RegisterClassW(&class) == 0 {
            return;
        }
        // A top-level window, never shown: Restart Manager doesn't see message-only windows.
        let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let none = std::ptr::null_mut();
        if CreateWindowExW(style, CLASS, w!("SolidCraft"), WS_OVERLAPPED, 0, 0, 0, 0, none, none, instance, std::ptr::null()).is_null() {
            return;
        }
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

/// `DefWindowProcW` agrees to `WM_QUERYENDSESSION`. `WM_ENDSESSION` then says whether the session
/// (or, for Restart Manager, this program) really ends: another program may have refused.
unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_CLOSE || (message == WM_ENDSESSION && wparam != 0) {
        // What Ctrl+C ends a program with; the launcher passes it on.
        std::process::exit(STATUS_CONTROL_C_EXIT);
    }
    // SAFETY: the arguments are the ones Windows called this window procedure with.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, IsWindowVisible, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_QUERYENDSESSION,
    };

    use super::*;

    const CHILD: &str = "SOLIDCRAFT_CLI_CLOSE_CHILD";

    /// The child half: a program that would run on for a minute.
    #[test]
    fn child() {
        if std::env::var_os(CHILD).is_some() {
            answer_close_requests();
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    /// Ends the child even when an assertion fails.
    struct Running(Child);

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn start() -> (Running, HWND) {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cli_close::tests::child", "--test-threads=1"])
            .env(CHILD, "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let running = Running(child);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(window) = window_of(running.0.id()) {
                return (running, window);
            }
            assert!(Instant::now() < deadline, "the hidden window never came");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The close window of process `id`; other SolidCraft programs may have theirs open too.
    fn window_of(id: u32) -> Option<HWND> {
        let mut window = std::ptr::null_mut();
        loop {
            // SAFETY: looks up top-level windows by a constant class name.
            window = unsafe { FindWindowExW(std::ptr::null_mut(), window, CLASS, std::ptr::null()) };
            if window.is_null() {
                return None;
            }
            let mut owner = 0;
            // SAFETY: `owner` outlives the call.
            unsafe { GetWindowThreadProcessId(window, &mut owner) };
            if owner == id {
                return Some(window);
            }
        }
    }

    /// Sends `message`; `None` when the window went away before it answered.
    fn send(window: HWND, message: u32, wparam: WPARAM) -> Option<usize> {
        let mut answer = 0;
        // SAFETY: sends a message without pointers; `answer` outlives the call.
        let sent = unsafe { SendMessageTimeoutW(window, message, wparam, 0, SMTO_ABORTIFHUNG, 10_000, &mut answer) };
        (sent != 0).then_some(answer)
    }

    fn exit_code(running: &mut Running) -> Option<i32> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(status) = running.0.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// #21067: what Restart Manager does to a window program, in its order.
    #[test]
    fn a_request_to_close_ends_the_cli_and_a_withdrawn_one_does_not() {
        let (mut running, window) = start();
        // SAFETY: asks about a window; a stale handle only answers 0.
        assert_eq!(unsafe { IsWindowVisible(window) }, 0, "the window must stay hidden");
        assert_eq!(send(window, WM_QUERYENDSESSION, 0), Some(1), "the CLI agrees to close");
        // Another program refused, so the session goes on.
        assert_eq!(send(window, WM_ENDSESSION, 0), Some(0));
        assert!(running.0.try_wait().unwrap().is_none(), "a withdrawn request must not end the CLI");
        send(window, WM_ENDSESSION, 1);
        assert_eq!(exit_code(&mut running), Some(STATUS_CONTROL_C_EXIT));
    }

    #[test]
    fn closing_the_hidden_window_ends_the_cli() {
        let (mut running, window) = start();
        send(window, WM_CLOSE, 0);
        assert_eq!(exit_code(&mut running), Some(STATUS_CONTROL_C_EXIT));
    }
}
