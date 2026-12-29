//! Process-level customization directory configuration (#42504).
//!
//! Wraps [`solidcraft_io::custom_dirs`] with SolidCraft's per-user data directory
//! ([`crate::recovery::data_dir`]) and a process-wide [`OnceLock`] set once by the desktop app or
//! CLI after parsing `--custom-dirs` / `--custom-dirs-file` and environment variables.

use std::path::PathBuf;
use std::sync::OnceLock;

use solidcraft_io::custom_dirs::{LayerStack, resolve_from_env};

use crate::{EngineError, Result};

static PROCESS_CUSTOM_DIRS: OnceLock<LayerStack> = OnceLock::new();

/// Configure the process-wide customization layer stack once at startup.
pub fn configure_process_custom_dirs(stack: LayerStack) -> Result<()> {
    PROCESS_CUSTOM_DIRS.set(stack).map_err(|_| EngineError::Other("custom_dirs: process customization directories are already configured".into()))
}

/// Return the process-wide layer stack if [`configure_process_custom_dirs`] was called.
pub fn process_custom_dirs() -> Option<LayerStack> {
    PROCESS_CUSTOM_DIRS.get().cloned()
}

/// Resolve customization directories from process environment variables and optional CLI inputs,
/// appending SolidCraft's per-user data directory as the writable user layer.
pub fn resolve_default(cli_files: Vec<PathBuf>, cli_dirs: Vec<PathBuf>) -> LayerStack {
    resolve_from_env(cli_files, cli_dirs, crate::recovery::data_dir())
}
