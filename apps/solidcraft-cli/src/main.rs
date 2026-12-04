//! The `solidcraft-cli` program: the CLI in [`solidcraft_cli::run`].
//!
//! Kept to this one line because the same code also runs from the desktop app on macOS, where the
//! app bundle ships one engine binary under two names (packaging/macos/package.sh).

fn main() -> std::process::ExitCode {
    solidcraft_cli::run()
}
