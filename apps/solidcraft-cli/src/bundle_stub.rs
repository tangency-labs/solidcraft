//! The `solidcraft-cli` a macOS, Linux or FreeBSD package installs beside the app.
//!
//! Those packages hold one copy of the engine: this small program starts the app's own executable
//! as the CLI (`SolidCraft --cli …`), so the package does not carry a second, nearly identical
//! binary (`packaging/*/package.*`). Windows keeps the real `solidcraft-cli.exe`: its CLI must
//! start on a headless Server Core box, where the GUI executable's graphics libraries are not
//! available. The CLI-only downloads and the Python client get the real CLI on every platform.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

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

/// Windows and anything else build this bin for the workspace, but no package ships it there.
#[cfg(not(unix))]
fn main() -> ExitCode {
    use std::io::Write as _;
    let _ = writeln!(std::io::stderr(), "solidcraft-cli: this launcher starts the SolidCraft app's CLI on macOS, Linux and FreeBSD");
    ExitCode::FAILURE
}
