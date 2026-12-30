//! The packages' small `solidcraft-cli.exe` (src/bundle_stub.rs) and the app it starts, on Windows.
#![cfg(windows)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// A folder as a package installs it: the launcher as `solidcraft-cli.exe`, and as
/// `solidcraft.exe` the real CLI, which takes `--cli` as the app does.
struct Package(PathBuf);

impl Package {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("solidcraft-bundle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        put(env!("CARGO_BIN_EXE_solidcraft-cli-bundle"), &dir.join("solidcraft-cli.exe"));
        put(env!("CARGO_BIN_EXE_solidcraft-cli"), &dir.join("solidcraft.exe"));
        Self(dir)
    }

    /// The launcher, with the folders of [`crate::cli_support::command`].
    fn launcher(&self) -> Command {
        let mut command = Command::new(self.0.join("solidcraft-cli.exe"));
        for (name, value) in crate::cli_support::command().get_envs() {
            command.env(name, value.unwrap());
        }
        command
    }

    /// `solidcraft-cli mcp --headless` through the launcher once the app has answered its first
    /// message, the pipe that keeps the app waiting for the next, and a channel that hears when no
    /// program holds the app's output any more, so when the app has ended.
    fn serving(&self) -> (Child, ChildStdin, Receiver<()>) {
        let mut command = self.launcher();
        command.args(["mcp", "--headless"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut launcher = command.spawn().unwrap();
        let mut stdin = launcher.stdin.take().unwrap();
        let hello = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}});
        writeln!(stdin, "{hello}").unwrap();
        let mut stdout = BufReader::new(launcher.stdout.take().unwrap());
        let mut answer = String::new();
        stdout.read_line(&mut answer).unwrap();
        assert!(answer.contains("serverInfo"), "{answer}");
        let (ended, hears) = channel();
        std::thread::spawn(move || {
            let _ = stdout.read_to_end(&mut Vec::new());
            let _ = ended.send(());
        });
        (launcher, stdin, hears)
    }
}

impl Drop for Package {
    /// Windows can hold a program's file for a moment after the program has ended, so this tries
    /// again for up to 10 s: the app's copy is several hundred MB.
    fn drop(&mut self) {
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        eprintln!("could not remove {}", self.0.display());
    }
}

fn put(from: &str, to: &Path) {
    if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to).unwrap();
    }
}

/// #44795: an agent that ends a slow `solidcraft-cli.exe` left `solidcraft.exe` working on alone.
#[test]
fn ending_the_launcher_ends_the_app() {
    let package = Package::new("ended");
    let (mut launcher, stdin, app_ended) = package.serving();
    launcher.kill().unwrap();
    launcher.wait().unwrap();
    // `stdin` is still open, so the app has no other reason to end.
    let ended = app_ended.recv_timeout(Duration::from_secs(30));
    drop(stdin);
    assert!(ended.is_ok(), "the app was still running 30 s after its launcher was ended");
}

/// The app that ends by itself still gives the launcher its exit code.
#[test]
fn the_launcher_passes_the_apps_exit_code_on() {
    let package = Package::new("code");
    let (mut launcher, stdin, app_ended) = package.serving();
    drop(stdin);
    assert!(launcher.wait().unwrap().success());
    app_ended.recv_timeout(Duration::from_secs(30)).unwrap();
    let refused = package.launcher().args(["eval", "no-such-design.sc"]).output().unwrap();
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
}
