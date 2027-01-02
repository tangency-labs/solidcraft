//! The `solidcraft-cli` each desktop package installs beside the app.
//!
//! A package holds one copy of the engine: this small program starts the app's own executable as
//! the CLI (`SolidCraft --cli …`), so the package does not carry a second, nearly identical binary
//! (`packaging/*/package.*`). The CLI-only downloads and the Python client get the real CLI on
//! every platform.
//!
//! On Windows the app is a window program (no console of its own), so this launcher stays running:
//! it starts `solidcraft.exe --cli …` with the same standard input, output and error, lets Ctrl+C
//! reach the app (which attaches to this console; see `cli_console` in the app) instead of ending
//! this launcher first, and exits with the app's exit code. When this launcher is ended from
//! outside, the app ends with it (bundle_job.rs). The app loads OpenGL only when its window draws
//! with it (a delay-loaded import), so this also works on Windows Server Core, which has no
//! opengl32.dll.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![deny(unsafe_code)]

#[cfg(windows)]
mod bundle_job;

use std::process::ExitCode;

/// The app's executable beside this program.
#[cfg(unix)]
const APP: &str = if cfg!(target_os = "macos") { "SolidCraft" } else { "solidcraft" };

/// The app's executable beside this program. `current_exe` can name the PATH symlink a package
/// installed rather than the launcher itself, so resolve the link first and then look beside the
/// real launcher; a direct launch from inside the package resolves to itself.
#[cfg(unix)]
fn app_beside_this_program() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let app = exe.parent()?.join(APP);
    app.is_file().then_some(app)
}

#[cfg(unix)]
fn main() -> ExitCode {
    use std::io::Write as _;
    use std::os::unix::process::CommandExt as _;

    let Some(app) = app_beside_this_program() else {
        let _ = writeln!(std::io::stderr(), "solidcraft-cli: SolidCraft is not beside this program ({APP}); install the package again");
        return ExitCode::FAILURE;
    };
    // `exec` replaces this process, so the CLI keeps its standard input, output and signals.
    let error = std::process::Command::new(&app).arg("--cli").args(std::env::args_os().skip(1)).exec();
    let _ = writeln!(std::io::stderr(), "solidcraft-cli: cannot start {}: {error}", app.display());
    ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> ExitCode {
    use std::io::Write as _;

    let app = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("solidcraft.exe"))).filter(|app| app.is_file());
    let Some(app) = app else {
        let _ = writeln!(std::io::stderr(), "solidcraft-cli: SolidCraft is not beside this program (solidcraft.exe); install SolidCraft again");
        return ExitCode::FAILURE;
    };
    // Ctrl+C reaches every program on the console. The app ends on it, as the real CLI does; this
    // launcher only notes it and waits, so it can pass the app's exit code on.
    let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let mut child = match std::process::Command::new(&app).arg("--cli").args(std::env::args_os().skip(1)).spawn() {
        Ok(child) => child,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "solidcraft-cli: cannot start {}: {error}", app.display());
            return ExitCode::FAILURE;
        }
    };
    // Held until this launcher ends.
    let _job = bundle_job::holding(&child);
    match child.wait() {
        // The app's own code, also an NTSTATUS such as STATUS_CONTROL_C_EXIT after Ctrl+C.
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "solidcraft-cli: lost {}: {error}", app.display());
            ExitCode::FAILURE
        }
    }
}

/// Other platforms build this bin for the workspace, but no package ships it there.
#[cfg(not(any(unix, windows)))]
fn main() -> ExitCode {
    use std::io::Write as _;
    let _ = writeln!(std::io::stderr(), "solidcraft-cli: this launcher starts the SolidCraft app's CLI on Windows, macOS, Linux and FreeBSD");
    ExitCode::FAILURE
}
