//! The `solidcraft-cli` inside SolidCraft.app.
//!
//! The app bundle holds one copy of the engine: this small program starts the app's own
//! executable as the CLI (`SolidCraft --cli …`), so the bundle does not carry a second, nearly
//! identical 0.5 GB binary (packaging/macos/package.sh). `solidcraft-cli` in the standalone
//! archives and the Python wheels is the CLI itself, not this launcher.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::process::ExitCode;

/// The app's executable beside this program. `current_exe` names the program itself, so a link
/// in `/opt/homebrew/bin` still finds the app; a canonicalized path covers a `current_exe` that
/// kept the link.
fn app_beside_this_program() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let direct = exe.parent()?.join("SolidCraft");
    if direct.is_file() {
        return Some(direct);
    }
    let real = std::fs::canonicalize(&exe).ok()?;
    let beside = real.parent()?.join("SolidCraft");
    beside.is_file().then_some(beside)
}

#[cfg(unix)]
fn main() -> ExitCode {
    use std::os::unix::process::CommandExt as _;

    let Some(app) = app_beside_this_program() else {
        eprintln!("solidcraft-cli: SolidCraft is not beside this program; run the CLI from the app bundle");
        return ExitCode::FAILURE;
    };
    // `exec` replaces this process, so the CLI keeps its standard input, output and signals.
    let error = std::process::Command::new(&app).arg("--cli").args(std::env::args_os().skip(1)).exec();
    eprintln!("solidcraft-cli: cannot start {}: {error}", app.display());
    ExitCode::FAILURE
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("solidcraft-cli: this launcher runs the SolidCraft app's CLI on macOS");
    ExitCode::FAILURE
}
