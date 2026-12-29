//! Layered customization directories (`SOLIDCRAFT_CUSTOM_DIRS`, `SOLIDCRAFT_CUSTOM_DIRS_FILE`,
//! `--custom-dirs`, `--custom-dirs-file`) for managed multi-seat CAD deployments (#42504).
//!
//! Organizations maintain an ordered stack of read-only customization layers (such as Corporate /
//! Site, Department / Discipline, and Project) alongside each person's writable per-user data
//! folder. Each layer may contain any subset of well-known subdirectories ([`Slot`]); missing
//! directories or subdirectories are skipped cleanly with structured diagnostics and never crash
//! or block startup.
//!
//! Precedence is deterministic and varies by asset type:
//! - **Plugins (`plugins/`):** higher-precedence (first-listed) layer wins on duplicate IDs.
//! - **Libraries & templates (`libraries/`, `templates/`):** combined additively with origin.
//! - **Themes, UI layouts & keyboard profiles (`themes/`, `ui/`, `keyboard-profiles/`):**
//!   latest-listed (more-specific) layer wins.
//!
//! Network (UNC), device, and NT namespace paths are refused from text before any filesystem
//! call, reusing [`crate::vfs::remote`]. On `wasm32`, filesystem discovery is a no-op returning
//! an empty [`LayerStack`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Environment variable listing customization directories separated by the OS path-list separator
/// (`;` on Windows, `:` on Unix).
pub const ENV_DIRS: &str = "SOLIDCRAFT_CUSTOM_DIRS";

/// Environment variable pointing to a UTF-8 file listing customization directories (line-oriented
/// text or versioned JSON).
pub const ENV_DIRS_FILE: &str = "SOLIDCRAFT_CUSTOM_DIRS_FILE";

/// Optional metadata file inside a customization directory root (`layer.json`).
pub const LAYER_META_FILE: &str = "layer.json";

/// Maximum number of non-user layers accepted in one stack.
pub const MAX_LAYERS: usize = 32;

/// Maximum byte size of a `SOLIDCRAFT_CUSTOM_DIRS_FILE`.
pub const MAX_FILE_BYTES: usize = 64 << 10;

/// Maximum byte size of an optional `layer.json` metadata file.
pub const MAX_LAYER_META_BYTES: usize = 16 << 10;

/// Maximum byte length of any single path entry.
pub const MAX_PATH_BYTES: usize = 4096;

/// Maximum character length of a layer display name.
pub const MAX_NAME_CHARS: usize = 64;

/// Where a customization layer originated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerSource {
    /// OS admin policy (`CustomDirs` / `CustomDirsFile`).
    Policy,
    /// Command-line flag (`--custom-dirs` / `--custom-dirs-file`).
    Cli,
    /// Environment variable (`SOLIDCRAFT_CUSTOM_DIRS` / `SOLIDCRAFT_CUSTOM_DIRS_FILE`).
    Env,
    /// Implicit per-user writable data directory.
    User,
}

/// Optional semantic scope for UI provenance labels and governance tiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerScope {
    Site,
    Group,
    Project,
    User,
    Custom,
}

/// Availability status observed when resolving a layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LayerStatus {
    Active,
    Missing,
    Unreadable,
    Refused { reason: String },
}

/// Standardized optional subdirectories inside any customization directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Slot {
    Plugins,
    Ui,
    Config,
    Templates,
    Libraries,
    Themes,
    KeyboardProfiles,
}

impl Slot {
    /// Subdirectory name under a customization layer root.
    pub const fn subdir(self) -> &'static str {
        match self {
            Slot::Plugins => "plugins",
            Slot::Ui => "ui",
            Slot::Config => "config",
            Slot::Templates => "templates",
            Slot::Libraries => "libraries",
            Slot::Themes => "themes",
            Slot::KeyboardProfiles => "keyboard-profiles",
        }
    }

    /// All standardized slots in canonical order.
    pub const ALL: &'static [Slot] = &[Slot::Plugins, Slot::Ui, Slot::Config, Slot::Templates, Slot::Libraries, Slot::Themes, Slot::KeyboardProfiles];
}

/// Compact provenance attached to items discovered from a layer (plugins, templates, libraries).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerOrigin {
    /// Human-readable display label (e.g. `"Corporate"`, `"Sheet Metal"`, `"User"`).
    pub name: String,
    pub scope: LayerScope,
    pub source: LayerSource,
    /// True only for the per-user writable layer; shared enterprise layers are always read-only.
    pub writable: bool,
    /// Normalized root path of the layer.
    pub root: String,
}

/// One resolved customization layer in precedence order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    pub root: PathBuf,
    pub source: LayerSource,
    pub scope: LayerScope,
    pub writable: bool,
    pub status: LayerStatus,
}

impl Layer {
    /// Provenance summary for items loaded from this layer.
    pub fn origin(&self) -> LayerOrigin {
        LayerOrigin {
            name: self.name.clone(),
            scope: self.scope,
            source: self.source,
            writable: self.writable,
            root: self.root.to_string_lossy().into_owned(),
        }
    }

    /// Path to `slot` inside this layer if the layer is active and the subdirectory exists as a
    /// directory. On `wasm32`, always returns `None`.
    pub fn slot_dir(&self, slot: Slot) -> Option<PathBuf> {
        if self.status != LayerStatus::Active {
            return None;
        }
        slot_dir_native(&self.root, slot)
    }
}

/// Category of a non-fatal resolution diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKind {
    MissingDir,
    UnreadableDir,
    RefusedPath,
    UndefinedVariable,
    InvalidSyntax,
    InvalidFile,
    DuplicateLayer,
    LayerLimitReached,
    InvalidMetadata,
}

/// One non-fatal warning recorded while resolving customization directories.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerDiagnostic {
    pub source: LayerSource,
    pub kind: DiagnosticKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub message: String,
}

/// Ordered customization layer stack and its startup diagnostics.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerStack {
    /// Layers ordered from highest-precedence (first-listed, e.g. Policy / Site) to lowest
    /// (writable User layer).
    pub layers: Vec<Layer>,
    /// Non-fatal diagnostics recorded during resolution.
    pub diagnostics: Vec<LayerDiagnostic>,
}

impl LayerStack {
    /// Active layers in highest-to-lowest precedence order.
    pub fn active_layers(&self) -> impl Iterator<Item = &Layer> {
        self.layers.iter().filter(|layer| layer.status == LayerStatus::Active)
    }

    /// Existing subdirectory paths for `slot` in highest-to-lowest precedence order
    /// (e.g. for `Slot::Plugins` where higher precedence wins, or `Slot::Libraries` /
    /// `Slot::Templates` where all layers are combined).
    pub fn slot_dirs(&self, slot: Slot) -> Vec<(LayerOrigin, PathBuf)> {
        self.active_layers().filter_map(|layer| layer.slot_dir(slot).map(|dir| (layer.origin(), dir))).collect()
    }

    /// Existing subdirectory paths for `slot` in latest-to-earliest order (for slots where the
    /// most-specific / latest-listed layer wins, such as `Slot::Themes`, `Slot::Ui`, and
    /// `Slot::KeyboardProfiles`).
    pub fn slot_dirs_latest_first(&self, slot: Slot) -> Vec<(LayerOrigin, PathBuf)> {
        let mut dirs = self.slot_dirs(slot);
        dirs.reverse();
        dirs
    }

    /// The writable per-user layer, if present.
    pub fn user_layer(&self) -> Option<&Layer> {
        self.layers.iter().find(|layer| layer.writable)
    }

    /// Whether any non-user customization layer is configured (active or otherwise).
    pub fn has_custom_layers(&self) -> bool {
        self.layers.iter().any(|layer| layer.source != LayerSource::User)
    }
}

/// Inputs for [`resolve`].
#[derive(Clone, Debug, Default)]
pub struct ResolveInput {
    pub policy_files: Vec<PathBuf>,
    pub policy_dirs: Vec<PathBuf>,
    pub cli_files: Vec<PathBuf>,
    pub cli_dirs: Vec<PathBuf>,
    pub env_file: Option<PathBuf>,
    pub env_dirs: Option<OsString>,
    pub user_data_dir: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
}

/// Resolve customization directories from process environment variables and optional CLI arguments.
/// On `wasm32`, returns an empty [`LayerStack`].
pub fn resolve_from_env(cli_files: Vec<PathBuf>, cli_dirs: Vec<PathBuf>, user_data_dir: Option<PathBuf>) -> LayerStack {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (cli_files, cli_dirs, user_data_dir);
        LayerStack::default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let env_file = std::env::var_os(ENV_DIRS_FILE).filter(|v| !v.is_empty()).map(PathBuf::from);
        let env_dirs = std::env::var_os(ENV_DIRS).filter(|v| !v.is_empty());
        let cwd = std::env::current_dir().ok();
        let input = ResolveInput { cli_files, cli_dirs, env_file, env_dirs, user_data_dir, cwd, ..ResolveInput::default() };
        resolve(&input, &|name| std::env::var(name).ok())
    }
}

/// Resolve a [`LayerStack`] deterministically from `input` and an environment-variable lookup.
pub fn resolve(input: &ResolveInput, env_lookup: &dyn Fn(&str) -> Option<String>) -> LayerStack {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (input, env_lookup);
        LayerStack::default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        resolve_native(input, env_lookup)
    }
}

#[cfg(target_arch = "wasm32")]
fn slot_dir_native(_root: &Path, _slot: Slot) -> Option<PathBuf> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn slot_dir_native(root: &Path, slot: Slot) -> Option<PathBuf> {
    let dir = root.join(slot.subdir());
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink() {
        // Follow only if the resolved target stays inside `root`.
        let canon_root = std::fs::canonicalize(root).ok()?;
        let canon_dir = std::fs::canonicalize(&dir).ok()?;
        if !canon_dir.is_dir() || !canon_dir.starts_with(&canon_root) {
            return None;
        }
        return Some(canon_dir);
    }
    meta.is_dir().then_some(dir)
}

/// Expand `${VAR_NAME}` references using `lookup` with built-in SolidCraft virtual fallbacks.
///
/// Only ASCII `[A-Za-z_][A-Za-z0-9_]*` names are expanded. Undefined variables are never replaced
/// with an empty string; instead, their names are returned in `Err(undefined)`.
pub fn expand_vars(raw: &str, lookup: &dyn Fn(&str) -> Option<String>, user_data_dir: Option<&Path>) -> Result<String, Vec<String>> {
    let mut out = String::with_capacity(raw.len());
    let mut missing = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'$') && bytes.get(i + 1) == Some(&b'{') {
            if let Some(rel_end) = raw.get(i + 2..).and_then(|rest| rest.find('}')) {
                let name = &raw[i + 2..i + 2 + rel_end];
                if is_valid_var_name(name) {
                    if let Some(val) = lookup(name).or_else(|| virtual_var(name, user_data_dir)) {
                        out.push_str(&val);
                    } else if !missing.iter().any(|m: &String| m == name) {
                        missing.push(name.to_string());
                    }
                    i += 2 + rel_end + 1;
                    continue;
                }
            }
        }
        if let Some(ch) = raw.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    if missing.is_empty() { Ok(out) } else { Err(missing) }
}

fn is_valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    (first.is_ascii_alphabetic() || first == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn virtual_var(name: &str, user_data_dir: Option<&Path>) -> Option<String> {
    match name {
        "SOLIDCRAFT_VERSION" => Some(env!("CARGO_PKG_VERSION").to_string()),
        "SOLIDCRAFT_OS" => Some(std::env::consts::OS.to_string()),
        "SOLIDCRAFT_ARCH" => Some(std::env::consts::ARCH.to_string()),
        "SOLIDCRAFT_DATA_DIR" => user_data_dir.map(|p| p.to_string_lossy().into_owned()),
        _ => None,
    }
}

/// Clean a layer display name: trimmed, single-line, no control characters, at most
/// [`MAX_NAME_CHARS`] characters.
#[cfg(not(target_arch = "wasm32"))]
fn clean_name(raw: &str) -> Option<String> {
    if raw.chars().any(|c| c.is_control()) {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(MAX_NAME_CHARS).collect())
}

/// Validate a raw path string before any filesystem call.
///
/// Refuses empty strings, control characters, oversized strings, and network (UNC) / device / NT
/// namespace paths via [`crate::vfs::remote`].
#[cfg(not(target_arch = "wasm32"))]
fn validate_path_text(raw: &str) -> Result<String, String> {
    if raw.chars().any(|c| c.is_control()) {
        return Err("path contains control characters".into());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("path is empty".into());
    }
    if trimmed.len() > MAX_PATH_BYTES {
        return Err(format!("path exceeds {MAX_PATH_BYTES} bytes"));
    }
    if let Some(remote) = crate::vfs::remote(trimmed) {
        return Err(match remote {
            crate::vfs::Remote::Network(host) => format!("network (UNC) path on `{host}` is not allowed in customization directories"),
            crate::vfs::Remote::Device => "device or NT namespace path is not allowed in customization directories".into(),
        });
    }
    Ok(trimmed.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
struct Candidate {
    raw_path: String,
    base_dir: Option<PathBuf>,
    name: Option<String>,
    scope: Option<LayerScope>,
    source: LayerSource,
    require_absolute: bool,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
struct CustomDirsFileJson {
    schema_version: u32,
    layers: Vec<CustomDirsFileEntry>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
struct CustomDirsFileEntry {
    path: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    scope: Option<LayerScope>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Deserialize)]
struct LayerMetaJson {
    schema_version: u32,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    scope: Option<LayerScope>,
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_native(input: &ResolveInput, env_lookup: &dyn Fn(&str) -> Option<String>) -> LayerStack {
    let mut stack = LayerStack::default();
    let mut candidates = Vec::new();

    // 1. Policy layers (highest precedence; policy paths must be absolute).
    for file in &input.policy_files {
        load_dirs_file(file, LayerSource::Policy, true, &mut candidates, &mut stack.diagnostics);
    }
    for dir in &input.policy_dirs {
        candidates.push(Candidate {
            raw_path: dir.to_string_lossy().into_owned(),
            base_dir: None,
            name: None,
            scope: None,
            source: LayerSource::Policy,
            require_absolute: true,
        });
    }

    // 2. CLI layers.
    for file in &input.cli_files {
        load_dirs_file(file, LayerSource::Cli, false, &mut candidates, &mut stack.diagnostics);
    }
    for dir in &input.cli_dirs {
        candidates.push(Candidate {
            raw_path: dir.to_string_lossy().into_owned(),
            base_dir: input.cwd.clone(),
            name: None,
            scope: None,
            source: LayerSource::Cli,
            require_absolute: false,
        });
    }

    // 3. Environment variable layers.
    if let Some(file) = &input.env_file {
        load_dirs_file(file, LayerSource::Env, false, &mut candidates, &mut stack.diagnostics);
    }
    if let Some(dirs) = &input.env_dirs {
        for dir in std::env::split_paths(dirs) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            candidates.push(Candidate {
                raw_path: dir.to_string_lossy().into_owned(),
                base_dir: input.cwd.clone(),
                name: None,
                scope: None,
                source: LayerSource::Env,
                require_absolute: false,
            });
        }
    }

    let user_canon = input.user_data_dir.as_deref().and_then(|d| std::fs::canonicalize(d).ok().or_else(|| Some(d.to_path_buf())));
    let mut seen_keys: Vec<PathBuf> = Vec::new();
    let mut custom_count = 0usize;
    let mut user_already_added = false;

    for cand in candidates {
        if custom_count >= MAX_LAYERS {
            stack.diagnostics.push(LayerDiagnostic {
                source: cand.source,
                kind: DiagnosticKind::LayerLimitReached,
                entry: Some(cand.raw_path),
                message: format!("maximum of {MAX_LAYERS} customization layers reached; remaining entries ignored"),
            });
            break;
        }

        let expanded = match expand_vars(&cand.raw_path, env_lookup, input.user_data_dir.as_deref()) {
            Ok(s) => s,
            Err(missing) => {
                stack.diagnostics.push(LayerDiagnostic {
                    source: cand.source,
                    kind: DiagnosticKind::UndefinedVariable,
                    entry: Some(cand.raw_path),
                    message: format!("undefined environment variable(s): {}", missing.join(", ")),
                });
                continue;
            }
        };

        let validated = match validate_path_text(&expanded) {
            Ok(s) => s,
            Err(reason) => {
                stack.diagnostics.push(LayerDiagnostic {
                    source: cand.source,
                    kind: DiagnosticKind::RefusedPath,
                    entry: Some(expanded.clone()),
                    message: reason.clone(),
                });
                stack.layers.push(Layer {
                    name: cand.name.as_deref().and_then(clean_name).unwrap_or_else(|| fallback_name(Path::new(&expanded))),
                    root: PathBuf::from(&expanded),
                    source: cand.source,
                    scope: cand.scope.unwrap_or(LayerScope::Custom),
                    writable: false,
                    status: LayerStatus::Refused { reason },
                });
                custom_count += 1;
                continue;
            }
        };

        let raw_pb = PathBuf::from(&validated);
        if cand.require_absolute && !raw_pb.is_absolute() {
            let reason = "policy customization directory must be an absolute path".to_string();
            stack.diagnostics.push(LayerDiagnostic {
                source: cand.source,
                kind: DiagnosticKind::RefusedPath,
                entry: Some(validated.clone()),
                message: reason.clone(),
            });
            stack.layers.push(Layer {
                name: cand.name.as_deref().and_then(clean_name).unwrap_or_else(|| fallback_name(&raw_pb)),
                root: raw_pb,
                source: cand.source,
                scope: cand.scope.unwrap_or(LayerScope::Custom),
                writable: false,
                status: LayerStatus::Refused { reason },
            });
            custom_count += 1;
            continue;
        }

        let resolved = if raw_pb.is_absolute() {
            raw_pb
        } else if let Some(base) = &cand.base_dir {
            base.join(&raw_pb)
        } else {
            raw_pb
        };

        // Re-check resolved path in case base_dir + relative formed something invalid.
        if let Err(reason) = validate_path_text(&resolved.to_string_lossy()) {
            stack.diagnostics.push(LayerDiagnostic {
                source: cand.source,
                kind: DiagnosticKind::RefusedPath,
                entry: Some(resolved.to_string_lossy().into_owned()),
                message: reason.clone(),
            });
            stack.layers.push(Layer {
                name: cand.name.as_deref().and_then(clean_name).unwrap_or_else(|| fallback_name(&resolved)),
                root: resolved,
                source: cand.source,
                scope: cand.scope.unwrap_or(LayerScope::Custom),
                writable: false,
                status: LayerStatus::Refused { reason },
            });
            custom_count += 1;
            continue;
        }

        let (status, dedup_key, root_final) = probe_dir(&resolved, cand.source, &mut stack.diagnostics);
        if seen_keys.contains(&dedup_key) {
            stack.diagnostics.push(LayerDiagnostic {
                source: cand.source,
                kind: DiagnosticKind::DuplicateLayer,
                entry: Some(root_final.to_string_lossy().into_owned()),
                message: "duplicate customization directory ignored (already listed at higher precedence)".into(),
            });
            continue;
        }
        seen_keys.push(dedup_key.clone());

        let is_user = user_canon.as_ref().is_some_and(|u| u == &dedup_key);
        if is_user {
            user_already_added = true;
        }

        let (meta_name, meta_scope) =
            if status == LayerStatus::Active { read_layer_meta(&root_final, cand.source, &mut stack.diagnostics) } else { (None, None) };

        let name = cand
            .name
            .as_deref()
            .and_then(clean_name)
            .or(meta_name)
            .unwrap_or_else(|| if is_user { "User".to_string() } else { fallback_name(&root_final) });
        let scope = cand.scope.or(meta_scope).unwrap_or(if is_user { LayerScope::User } else { LayerScope::Custom });

        stack.layers.push(Layer { name, root: root_final, source: cand.source, scope, writable: is_user, status });
        custom_count += 1;
    }

    // 4. Implicit per-user writable data layer (always last unless explicitly included above).
    if !user_already_added && let Some(user_dir) = &input.user_data_dir {
        let user_root = std::fs::canonicalize(user_dir).unwrap_or_else(|_| user_dir.clone());
        let status = match std::fs::metadata(&user_root) {
            Ok(meta) if meta.is_dir() => LayerStatus::Active,
            // The user data folder may not exist yet on a fresh install; treat it as Active so
            // writable targets (plugins/, etc.) still resolve to it.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => LayerStatus::Active,
            Ok(_) => LayerStatus::Unreadable,
            Err(_) => LayerStatus::Unreadable,
        };
        stack.layers.push(Layer {
            name: "User".to_string(),
            root: user_root,
            source: LayerSource::User,
            scope: LayerScope::User,
            writable: true,
            status,
        });
    }

    stack
}

#[cfg(not(target_arch = "wasm32"))]
fn probe_dir(path: &Path, source: LayerSource, diagnostics: &mut Vec<LayerDiagnostic>) -> (LayerStatus, PathBuf, PathBuf) {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => match std::fs::read_dir(path) {
            Ok(_) => {
                let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                (LayerStatus::Active, canon.clone(), canon)
            }
            Err(e) => {
                diagnostics.push(LayerDiagnostic {
                    source,
                    kind: DiagnosticKind::UnreadableDir,
                    entry: Some(path.to_string_lossy().into_owned()),
                    message: format!("customization directory is not readable: {e}"),
                });
                (LayerStatus::Unreadable, path.to_path_buf(), path.to_path_buf())
            }
        },
        Ok(_) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::UnreadableDir,
                entry: Some(path.to_string_lossy().into_owned()),
                message: "customization path is not a directory".into(),
            });
            (LayerStatus::Unreadable, path.to_path_buf(), path.to_path_buf())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::MissingDir,
                entry: Some(path.to_string_lossy().into_owned()),
                message: "customization directory does not exist".into(),
            });
            (LayerStatus::Missing, path.to_path_buf(), path.to_path_buf())
        }
        Err(e) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::UnreadableDir,
                entry: Some(path.to_string_lossy().into_owned()),
                message: format!("could not inspect customization directory: {e}"),
            });
            (LayerStatus::Unreadable, path.to_path_buf(), path.to_path_buf())
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_dirs_file(file: &Path, source: LayerSource, require_absolute: bool, out: &mut Vec<Candidate>, diagnostics: &mut Vec<LayerDiagnostic>) {
    let raw_str = file.to_string_lossy();
    if let Err(reason) = validate_path_text(&raw_str) {
        diagnostics.push(LayerDiagnostic { source, kind: DiagnosticKind::RefusedPath, entry: Some(raw_str.into_owned()), message: reason });
        return;
    }
    if require_absolute && !file.is_absolute() {
        diagnostics.push(LayerDiagnostic {
            source,
            kind: DiagnosticKind::RefusedPath,
            entry: Some(raw_str.into_owned()),
            message: "policy customization directories file must be an absolute path".into(),
        });
        return;
    }
    let bytes = match read_bounded_regular_file(file, MAX_FILE_BYTES) {
        Ok(b) => b,
        Err(msg) => {
            diagnostics.push(LayerDiagnostic { source, kind: DiagnosticKind::InvalidFile, entry: Some(raw_str.into_owned()), message: msg });
            return;
        }
    };
    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t.strip_prefix('\u{feff}').unwrap_or(t),
        Err(_) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::InvalidFile,
                entry: Some(raw_str.into_owned()),
                message: "customization directories file is not valid UTF-8".into(),
            });
            return;
        }
    };

    let base_dir = file.parent().map(Path::to_path_buf);
    let trimmed = text.trim_start();
    if trimmed.starts_with('{') {
        match serde_json::from_str::<CustomDirsFileJson>(trimmed) {
            Ok(parsed) if parsed.schema_version == 1 => {
                for entry in parsed.layers {
                    out.push(Candidate {
                        raw_path: entry.path,
                        base_dir: base_dir.clone(),
                        name: entry.name,
                        scope: entry.scope,
                        source,
                        require_absolute,
                    });
                }
            }
            Ok(parsed) => {
                diagnostics.push(LayerDiagnostic {
                    source,
                    kind: DiagnosticKind::InvalidFile,
                    entry: Some(raw_str.into_owned()),
                    message: format!("unsupported customization directories schema_version {} (expected 1)", parsed.schema_version),
                });
            }
            Err(e) => {
                diagnostics.push(LayerDiagnostic {
                    source,
                    kind: DiagnosticKind::InvalidSyntax,
                    entry: Some(raw_str.into_owned()),
                    message: format!("invalid JSON in customization directories file: {e}"),
                });
            }
        }
    } else {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            out.push(Candidate { raw_path: line.to_string(), base_dir: base_dir.clone(), name: None, scope: None, source, require_absolute });
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_layer_meta(root: &Path, source: LayerSource, diagnostics: &mut Vec<LayerDiagnostic>) -> (Option<String>, Option<LayerScope>) {
    let meta_path = root.join(LAYER_META_FILE);
    let meta = match std::fs::symlink_metadata(&meta_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (None, None),
        Err(e) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::InvalidMetadata,
                entry: Some(meta_path.to_string_lossy().into_owned()),
                message: format!("could not inspect {LAYER_META_FILE}: {e}"),
            });
            return (None, None);
        }
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        diagnostics.push(LayerDiagnostic {
            source,
            kind: DiagnosticKind::InvalidMetadata,
            entry: Some(meta_path.to_string_lossy().into_owned()),
            message: format!("{LAYER_META_FILE} must be a regular file, not a link"),
        });
        return (None, None);
    }
    let bytes = match read_bounded_regular_file(&meta_path, MAX_LAYER_META_BYTES) {
        Ok(b) => b,
        Err(msg) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::InvalidMetadata,
                entry: Some(meta_path.to_string_lossy().into_owned()),
                message: msg,
            });
            return (None, None);
        }
    };
    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t.strip_prefix('\u{feff}').unwrap_or(t),
        Err(_) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::InvalidMetadata,
                entry: Some(meta_path.to_string_lossy().into_owned()),
                message: format!("{LAYER_META_FILE} is not valid UTF-8"),
            });
            return (None, None);
        }
    };
    match serde_json::from_str::<LayerMetaJson>(text) {
        Ok(parsed) if parsed.schema_version == 1 => (parsed.name.as_deref().and_then(clean_name), parsed.scope),
        Ok(parsed) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::InvalidMetadata,
                entry: Some(meta_path.to_string_lossy().into_owned()),
                message: format!("unsupported {LAYER_META_FILE} schema_version {} (expected 1)", parsed.schema_version),
            });
            (None, None)
        }
        Err(e) => {
            diagnostics.push(LayerDiagnostic {
                source,
                kind: DiagnosticKind::InvalidMetadata,
                entry: Some(meta_path.to_string_lossy().into_owned()),
                message: format!("invalid {LAYER_META_FILE}: {e}"),
            });
            (None, None)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_bounded_regular_file(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let meta = std::fs::metadata(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > max as u64 {
        return Err(format!("{} exceeds maximum size of {max} bytes", path.display()));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("could not open {}: {e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let mut out = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut out).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    if out.len() > max {
        return Err(format!("{} exceeds maximum size of {max} bytes", path.display()));
    }
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
fn fallback_name(path: &Path) -> String {
    path.file_name().and_then(|n| n.to_str()).and_then(clean_name).unwrap_or_else(|| "Custom".to_string())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> tempfile::TempDir {
        tempfile::Builder::new().prefix(&format!("solidcraft-custom-dirs-{tag}-")).tempdir().unwrap()
    }

    #[test]
    fn empty_input_produces_only_writable_user_layer() {
        let tmp = temp_root("user-only");
        let user = tmp.path().join("user");
        std::fs::create_dir_all(user.join("plugins")).unwrap();
        let stack = resolve(&ResolveInput { user_data_dir: Some(user.clone()), ..Default::default() }, &|_| None);
        assert_eq!(stack.layers.len(), 1);
        assert!(stack.diagnostics.is_empty());
        assert!(!stack.has_custom_layers());
        let layer = &stack.layers[0];
        assert_eq!(layer.name, "User");
        assert_eq!(layer.source, LayerSource::User);
        assert_eq!(layer.scope, LayerScope::User);
        assert!(layer.writable);
        assert_eq!(layer.status, LayerStatus::Active);
        let plugins = stack.slot_dirs(Slot::Plugins);
        assert_eq!(plugins.len(), 1);
        assert!(plugins[0].0.writable);
    }

    #[test]
    fn precedence_orders_policy_cli_env_user_and_deduplicates() {
        let tmp = temp_root("precedence");
        let site = tmp.path().join("site");
        let dept = tmp.path().join("dept");
        let proj = tmp.path().join("proj");
        let user = tmp.path().join("user");
        for d in [&site, &dept, &proj, &user] {
            std::fs::create_dir_all(d.join("plugins")).unwrap();
        }
        std::fs::write(site.join(LAYER_META_FILE), r#"{"schema_version":1,"name":"Corporate","scope":"site"}"#).unwrap();

        let env_dirs = std::env::join_paths([&proj, &site]).unwrap();
        let stack = resolve(
            &ResolveInput {
                policy_dirs: vec![site.clone()],
                cli_dirs: vec![dept.clone()],
                env_dirs: Some(env_dirs),
                user_data_dir: Some(user.clone()),
                ..Default::default()
            },
            &|_| None,
        );
        let names: Vec<&str> = stack.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, vec!["Corporate", "dept", "proj", "User"]);
        assert_eq!(stack.layers[0].scope, LayerScope::Site);
        assert_eq!(stack.layers[0].source, LayerSource::Policy);
        assert!(!stack.layers[0].writable);
        assert!(stack.layers[3].writable);
        assert!(stack.diagnostics.iter().any(|d| d.kind == DiagnosticKind::DuplicateLayer));

        // Highest-first vs latest-first slot ordering.
        let high_first: Vec<String> = stack.slot_dirs(Slot::Plugins).into_iter().map(|(o, _)| o.name).collect();
        let latest_first: Vec<String> = stack.slot_dirs_latest_first(Slot::Themes).into_iter().map(|(o, _)| o.name).collect();
        assert_eq!(high_first, vec!["Corporate", "dept", "proj", "User"]);
        assert!(latest_first.is_empty());
    }

    #[test]
    fn dirs_file_supports_text_comments_bom_json_relative_paths_and_var_expansion() {
        let tmp = temp_root("files");
        let site = tmp.path().join("cad/site");
        let dept = tmp.path().join("cad/dept_sm");
        let rel = tmp.path().join("cfg/local_proj");
        for d in [&site, &dept, &rel] {
            std::fs::create_dir_all(d).unwrap();
        }
        let cfg_dir = tmp.path().join("cfg");
        let text_file = cfg_dir.join("custom_dirs.txt");
        let json_file = cfg_dir.join("custom_dirs.json");

        // UTF-8 BOM + comments + env var + relative path + undefined var.
        std::fs::write(&text_file, "\u{feff}# Corporate stack\n\n${CAD_ROOT}/site\n./local_proj\n${MISSING_VAR}/nope\n").unwrap();
        std::fs::write(&json_file, r#"{"schema_version":1,"layers":[{"path":"${CAD_ROOT}/dept_sm","name":"Sheet Metal","scope":"group"}]}"#).unwrap();

        let cad_root = tmp.path().join("cad").to_string_lossy().into_owned();
        let stack = resolve(
            &ResolveInput { cli_files: vec![text_file, json_file], user_data_dir: Some(tmp.path().join("user")), ..Default::default() },
            &|k| (k == "CAD_ROOT").then(|| cad_root.clone()),
        );
        let active_names: Vec<&str> = stack.active_layers().map(|l| l.name.as_str()).collect();
        assert_eq!(active_names, vec!["site", "local_proj", "Sheet Metal", "User"]);
        assert_eq!(stack.layers[2].scope, LayerScope::Group);
        assert!(stack.diagnostics.iter().any(|d| d.kind == DiagnosticKind::UndefinedVariable && d.message.contains("MISSING_VAR")));
    }

    #[test]
    fn refuses_unc_device_and_control_char_paths_without_crashing() {
        let tmp = temp_root("refused");
        let list = [r"\\corp-server\cad\site", r"\\?\UNC\corp-server\cad\dept", r"\\.\pipe\cad", "bad\npath"];
        let stack = resolve(
            &ResolveInput { cli_dirs: list.iter().map(PathBuf::from).collect(), user_data_dir: Some(tmp.path().join("user")), ..Default::default() },
            &|_| None,
        );
        assert_eq!(stack.layers.iter().filter(|l| matches!(l.status, LayerStatus::Refused { .. })).count(), 4);
        assert_eq!(stack.diagnostics.iter().filter(|d| d.kind == DiagnosticKind::RefusedPath).count(), 4);
        assert_eq!(stack.active_layers().count(), 1); // Only the writable User layer remains active.
    }

    #[test]
    fn missing_directories_and_layer_limit_are_non_fatal() {
        let tmp = temp_root("missing-and-cap");
        let missing = tmp.path().join("does-not-exist");
        let mut dirs = vec![missing];
        for i in 0..(MAX_LAYERS + 5) {
            let d = tmp.path().join(format!("layer-{i}"));
            std::fs::create_dir_all(&d).unwrap();
            dirs.push(d);
        }
        let stack = resolve(&ResolveInput { cli_dirs: dirs, user_data_dir: Some(tmp.path().join("user")), ..Default::default() }, &|_| None);
        assert_eq!(stack.layers[0].status, LayerStatus::Missing);
        assert!(stack.diagnostics.iter().any(|d| d.kind == DiagnosticKind::MissingDir));
        assert!(stack.diagnostics.iter().any(|d| d.kind == DiagnosticKind::LayerLimitReached));
        // MAX_LAYERS custom + 1 implicit User layer.
        assert_eq!(stack.layers.len(), MAX_LAYERS + 1);
    }

    #[test]
    fn virtual_variables_expand_without_os_env() {
        let data = Path::new("/tmp/sc-data");
        let expanded = expand_vars("${SOLIDCRAFT_OS}/${SOLIDCRAFT_ARCH}/${SOLIDCRAFT_VERSION}", &|_| None, Some(data)).unwrap();
        assert!(expanded.contains(std::env::consts::OS));
        assert!(expanded.contains(std::env::consts::ARCH));
        assert!(expanded.contains(env!("CARGO_PKG_VERSION")));
    }
}
