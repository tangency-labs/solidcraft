//! The `solidcraft-cli` a package installs beside the app.
//!
//! Every package holds one copy of the engine: this small program starts the app's own executable
//! as the CLI (`SolidCraft --cli …`), so the package does not carry a second, nearly identical
//! binary (`packaging/*/package.*`). The CLI-only downloads and the Python client still get the
//! real CLI, which is built and archived beside each package.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

/// The app's executable beside this program.
#[cfg(target_os = "macos")]
const APP: &str = "SolidCraft";
#[cfg(windows)]
const APP: &str = "solidcraft.exe";
#[cfg(not(any(target_os = "macos", windows)))]
const APP: &str = "solidcraft";

/// The app's executable beside this program. `current_exe` can name the PATH symlink a package
/// installed rather than the launcher itself, so resolve the link first and then look beside the
/// real launcher; a direct launch from inside the package resolves to itself.
#[cfg(any(unix, windows))]
fn app_beside_this_program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let app = exe.parent()?.join(APP);
    app.is_file().then_some(app)
}

fn not_beside() -> ExitCode {
    eprintln!("solidcraft-cli: SolidCraft is not beside this program ({APP}); install the package again");
    ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> ExitCode {
    // The launcher has the console subsystem and the app is a GUI program: inherited standard
    // input, output and error are the terminal's, so the CLI's output and the MCP protocol work.
    let Some(app) = app_beside_this_program() else { return not_beside() };
    match std::process::Command::new(&app).arg("--cli").args(std::env::args_os().skip(1)).status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("solidcraft-cli: cannot start {}: {error}", app.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(unix)]
fn main() -> ExitCode {
    use std::os::unix::process::CommandExt as _;

    let Some(app) = app_beside_this_program() else { return not_beside() };
    // `exec` replaces this process, so the CLI keeps its standard input, output and signals.
    let error = std::process::Command::new(&app).arg("--cli").args(std::env::args_os().skip(1)).exec();
    eprintln!("solidcraft-cli: cannot start {}: {error}", app.display());
    ExitCode::FAILURE
}

#[cfg(not(any(unix, windows)))]
fn main() -> ExitCode {
    eprintln!("solidcraft-cli: this launcher starts the SolidCraft app's CLI");
    ExitCode::FAILURE
}
