//! What every CLI test starts from: the `solidcraft-cli` command and the engine app's sessions.
//!
//! The binary and an in-process session keep what they import (and the binary the plugins it
//! compiles) in the per-user folders, so a test that started either bare filled the real ones: the
//! data folder's `imports` (`*.step-import`, kept designs) and the cache folder's `plugin-compile`.
//! These start them with those folders inside one folder of this test process in the system's
//! temporary folder instead, a fresh one per process, so a kept import from an earlier run cannot
//! change what a test sees (#35180). A test that wants its own folders sets the same variables
//! after it.

// Each test binary that takes this file uses some of its functions.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// This process's folder for what the binary keeps: nothing outside it is written. It is made
/// here, new: a folder an earlier run left under the same process id (the system reuses ids) is
/// not taken over, so what that run kept cannot change what a test sees.
fn kept_here() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let base = std::env::temp_dir();
        for attempt in 0_u32.. {
            let folder = base.join(format!("solidcraft-cli-test-kept-{}-{attempt}", std::process::id()));
            match std::fs::create_dir(&folder) {
                Ok(()) => return folder,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("cannot make {}: {e}", folder.display()),
            }
        }
        unreachable!("an unsigned counter does not end")
    })
}

/// `solidcraft-cli`, with its import cache and its per-user cache and data folders (where plugins
/// are compiled) inside [`kept_here`].
pub fn command() -> Command {
    let kept = kept_here();
    let mut command = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli"));
    command.env("SOLIDCRAFT_IMPORT_CACHE_DIR", kept.join("imports"));
    // `recovery::cache_dir()` and `data_dir()` name these per system: `%LOCALAPPDATA%` on Windows,
    // `$HOME/Library` on macOS, `$XDG_CACHE_HOME` and `$XDG_DATA_HOME` elsewhere.
    if cfg!(windows) {
        command.env("LOCALAPPDATA", kept.join("local-app-data"));
    } else if cfg!(target_os = "macos") {
        command.env("HOME", kept.join("home"));
    } else {
        command.env("XDG_CACHE_HOME", kept.join("cache")).env("XDG_DATA_HOME", kept.join("data"));
    }
    command
}

/// The engine app's `session()`, with this process's imports kept in the same folder as the
/// binary's: a session in a test process opens designs and STEP files through the engine, which
/// otherwise keeps them in the real per-user data folder.
pub fn session() -> solidcraft_engine::Session {
    solidcraft_engine::io::set_evaluation_source(solidcraft_cli::EVALUATION_SOURCE);
    solidcraft_engine::use_import_cache_dir(kept_here().join("imports"));
    solidcraft_engine_app::session()
}

/// The engine app's `session_new(doc)`, with this process's imports kept as in [`session`].
pub fn session_new(doc: solidcraft_engine::doc::Document) -> solidcraft_engine::Session {
    solidcraft_engine::io::set_evaluation_source(solidcraft_cli::EVALUATION_SOURCE);
    solidcraft_engine::use_import_cache_dir(kept_here().join("imports"));
    solidcraft_engine_app::session_new(doc)
}

/// The engine app's `session_opened_at(doc, saved, path)`, with this process's imports kept as in
/// [`session`].
pub fn session_opened_at(
    doc: solidcraft_engine::doc::Document,
    saved: Option<&solidcraft_engine::doc::SavedModel>,
    path: Option<&str>,
) -> solidcraft_engine::Session {
    solidcraft_engine::io::set_evaluation_source(solidcraft_cli::EVALUATION_SOURCE);
    solidcraft_engine::use_import_cache_dir(kept_here().join("imports"));
    solidcraft_engine_app::session_opened_at(doc, saved, path)
}
