//! The app's side: start the browser window as a child process of the same executable, read its
//! events on a thread, and bring it to the front again instead of starting a second one.
//!
//! The browser runs in its own process so its web engine and its main loop (GTK's on Linux) never
//! share the app's window thread, and a crash in the web view cannot take a design with it.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;

use crate::protocol::{self, Event, Request};

/// The argument that starts the executable as the browser window.
pub const ARG: &str = "--mcmaster-browser";

/// A window that ends this soon after it started, having said nothing, never opened.
const EARLY: std::time::Duration = std::time::Duration::from_secs(4);

/// The program that shows the window on Linux: the `solidcraft-mcmaster` helper (so the app never
/// links WebKitGTK), in `../lib/solidcraft` as the packages install it (`/usr/bin/solidcraft` and
/// `/usr/lib/solidcraft/solidcraft-mcmaster`) or beside `exe` as a build leaves it. `None`
/// elsewhere, or without it: `exe` itself, which then needs the window built in.
pub fn window_program(exe: &Path) -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let dir = exe.parent()?;
    let packaged = dir.parent().map(|usr| usr.join("lib/solidcraft/solidcraft-mcmaster"));
    packaged.into_iter().chain([dir.join("solidcraft-mcmaster")]).find(|p| p.is_file())
}

/// Where the browser keeps its files.
#[derive(Clone, Debug)]
pub struct Folders {
    /// The STEP files and the recent list.
    pub parts: PathBuf,
    /// The web view's own data (cookies, so a McMaster sign-in is kept between runs).
    pub profile: PathBuf,
}

impl Folders {
    /// Under SolidCraft's per-user data folder.
    pub fn under(data_dir: &Path) -> Self {
        let root = data_dir.join("mcmaster");
        Self { parts: root.join("parts"), profile: root.join("webview") }
    }
}

/// The running browser window.
pub struct Browser {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Browser {
    /// Start `exe ARG <parts> <profile>`; its events go to `events` until it ends.
    pub fn spawn(exe: &Path, folders: &Folders, events: Sender<Event>) -> std::io::Result<Self> {
        let mut child = Command::new(exe)
            .arg(ARG)
            .arg(&folders.parts)
            .arg(&folders.profile)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take();
        if let Some(stdout) = child.stdout.take() {
            let started = std::time::Instant::now();
            std::thread::Builder::new().name("mcmaster-events".into()).spawn(move || {
                let mut heard = false;
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if let Some(event) = protocol::parse::<Event>(&line) {
                        heard = true;
                        if events.send(event).is_err() {
                            return;
                        }
                    }
                }
                // Its output closed: the window ended. At once and silent, it never opened.
                if !heard && started.elapsed() < EARLY {
                    let _ = events.send(Event::NoWindow);
                }
            })?;
        }
        Ok(Self { child, stdin })
    }

    /// Whether the window is still open.
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Bring the window to the front.
    pub fn show(&mut self) -> std::io::Result<()> {
        self.send(&Request::Show)
    }

    fn send(&mut self, request: &Request) -> std::io::Result<()> {
        let Some(stdin) = self.stdin.as_mut() else { return Err(std::io::Error::other("the browser window has no input")) };
        writeln!(stdin, "{}", protocol::line(request))?;
        stdin.flush()
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The app is closing: close the window with it.
        let _ = self.send(&Request::Quit);
        self.stdin = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packaged layout first, then beside the executable; nothing on other systems.
    #[test]
    fn the_helper_is_found_where_packages_and_builds_put_it() {
        let root = std::env::temp_dir().join(format!("solidcraft-mcmaster-helper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let exe = root.join("usr/bin/solidcraft");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        assert_eq!(window_program(&exe), None);
        let beside = root.join("usr/bin/solidcraft-mcmaster");
        std::fs::write(&beside, "").unwrap();
        let packaged = root.join("usr/lib/solidcraft/solidcraft-mcmaster");
        if cfg!(target_os = "linux") {
            assert_eq!(window_program(&exe), Some(beside));
            std::fs::create_dir_all(packaged.parent().unwrap()).unwrap();
            std::fs::write(&packaged, "").unwrap();
            assert_eq!(window_program(&exe), Some(packaged));
        } else {
            assert_eq!(window_program(&exe), None);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
