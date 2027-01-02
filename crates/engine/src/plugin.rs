//! SolidCraft policy and transactions for the shared Craft plugin host.

use crate::{EngineError, Result, Session};
pub use craft_plugin::ui;
pub use craft_plugin::{
    API, DesignToken, Effect, Entry, EntryKind, ExportOutput, FileGrant, HostError, HostLimits, Limits, LossItem, LossReport, LossSeverity,
    MAX_APPROVED_FUEL, MAX_COMPONENT_BYTES, MAX_JSON_BYTES, MAX_MANIFEST_BYTES, MAX_MEMORY_MIB, Manifest, RibbonGroup, RuntimeManifest, UiSlot,
    check_input, conditions, dialog, directory_read_fields, images, screen, shader, swatches, theme, valid_icon_path, valid_id,
};
use craft_plugin::{CommandSchema, PluginHost};
/// A live screen's runtime (`screen@0.1`), for the app's worker thread.
#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
pub use craft_plugin_wasm::{RuntimeOptions, ScreenSession, screen_thread_stack_bytes};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

static PROCESS_HOST_LIMITS: std::sync::OnceLock<HostLimits> = std::sync::OnceLock::new();
/// The command line's and headless MCP's plugins: the plugins folder of every session of the process
/// (`None`: the per-user one) and whether its grants are kept in that folder's grant store between
/// runs. Unset: the per-user folder, with grants that last for the session.
static PROCESS_PLUGINS: std::sync::OnceLock<(Option<PathBuf>, bool)> = std::sync::OnceLock::new();
/// Make every session this process opens from now on use the plugins folder `plugins` (`None`: the
/// per-user one) and, with `keep_grants`, keep approved grants in that folder's grant store and read
/// them back there, as the desktop app does. Without it, approvals last for the session, as before
/// there was a store. The command line and headless MCP call this once, before any session.
pub fn configure_process_plugins(plugins: Option<PathBuf>, keep_grants: bool) -> Result<()> {
    if let Some(dir) = &plugins
        && !dir.is_absolute()
    {
        return Err(error("the plugins folder must be an absolute path"));
    }
    PROCESS_PLUGINS.set((plugins, keep_grants)).map_err(|_| error("the process plugins folder is already configured"))
}
/// Keeps compiled plugin components between sessions in the `plugin-compile` folder of the per-user
/// cache folder ([`crate::recovery::cache_dir`]), so a large importer compiles once per version
/// rather than at the first file of every session. Call it once at startup, before any plugin runs.
pub fn configure_compile_cache() {
    #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
    craft_plugin_wasm::set_compile_cache_dir(crate::recovery::cache_dir().map(|dir| dir.join("plugin-compile")));
}
pub fn configure_process_host_limits(limits: HostLimits) -> Result<()> {
    limits.validate()?;
    PROCESS_HOST_LIMITS.set(limits).map_err(|_| error("process plugin host limits are already configured"))
}
pub(crate) fn default_host_limits() -> HostLimits {
    PROCESS_HOST_LIMITS.get().copied().unwrap_or_default()
}
fn error(s: impl Into<String>) -> EngineError {
    EngineError::Other(format!("plugin: {}", s.into()))
}

/// Approved permissions, stored by plugin id outside the design.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Grants {
    /// Exact install-time command snapshot; legacy exact-name packages need none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<BTreeSet<String>>,
    /// Exact manifest and component approved at install. Legacy records require re-approval.
    #[serde(default)]
    pub package_hash: Option<String>,
    #[serde(default)]
    pub command_groups: BTreeSet<String>,
    #[serde(default)]
    pub folders: Vec<FileGrant>,
    /// Fuel the user let this package use above Max plugin fuel: exactly its manifest request,
    /// bound to `package_hash` like memory and never above `MAX_APPROVED_FUEL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel: Option<u64>,
    /// Memory, in MiB, the user let this package use above the app's ceiling for plugins: what
    /// its manifest asks for, approved at install. Bound to `package_hash` like the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<usize>,
    /// An importer may read the other files in the folder of the file it opens (its manifest's
    /// `input_folder`), approved at install.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub input_folder: bool,
}

/// A bounded callback owned by the open-panel host, never persisted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelTimer {
    pub plugin: String,
    pub entry: String,
    pub approval: String,
    pub due_ms: u64,
    pub interval_ms: Option<u64>,
    /// A one-time timer whose callback is running. It leaves the list once its result is in, so
    /// a result that is thrown away leaves it due again.
    pub running: bool,
    /// How often its callback's answer was lost.
    pub lost: u8,
}

/// The consent and per-user settings half of [`AppState`], behind a box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserState {
    /// Sanitised grants for the authenticated running plugin, never persisted.
    pub own_grants: Option<Value>,
    /// One UI request's consent, never serialised or persisted. Consumed before entering a guest.
    pub dialog_folders: Option<folders::DialogFolders>,
    /// Trusted interactive open only; never populated from command parameters.
    pub import_prompt: Option<import_consent::Prompt>,
    /// Settings location supplied by the app or tests; otherwise the user's native settings folder.
    pub user_settings_dir: Option<PathBuf>,
    /// The authenticated command plugin for this run, only when it requests user-storage.
    pub user_storage_caller: Option<String>,
    /// Worker-local settings travel with the candidate session until the app accepts it.
    pub(crate) defer_user_settings: bool,
    pub(crate) pending_user_settings: BTreeMap<String, (PathBuf, user_storage::Pending)>,
}

/// Trusted host state, never loaded from a design or supplied by guest code.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppState {
    /// Latest window camera snapshot, never saved in the design.
    pub view_camera: Option<solidcraft_viewport::Camera>,
    // Worker runs carry host-authenticated intent; only live acceptance moves history.
    pub(crate) defer_own_undo: bool,
    pub(crate) pending_own_undo: Option<String>,
    pub(crate) step_owner: Option<String>,
    pub(crate) undo_caller: Option<String>,
    pub(crate) undo_requested: bool,
    pub(crate) own_undo_applied: bool,
    /// Host-owned panel timers, outside designs and undo history.
    pub timers: Vec<PanelTimer>,
    /// Monotonic panel-host time used when registering a timer.
    pub timer_now_ms: u64,
    /// When `timer_now_ms` was read. A run can start well after the frame that set it.
    pub timer_clock: Option<web_time::Instant>,
    /// Window-owned plugins with a requested-open panel, excluding workspace-only activity.
    pub timer_open_plugins: Option<BTreeSet<String>>,
    /// Listener failures are application state, displayed in Preferences, never design data.
    pub listener_failures: BTreeMap<String, String>,
    /// Diagnostics by package and listener entry. A different entry's success cannot clear them.
    pub listener_entry_failures: BTreeMap<String, BTreeMap<String, String>>,
    /// Each plugin's last failed run, until its next successful one: shown in its panels and read
    /// by the plugin (`plugin.last_failure`). Application state, never design data.
    pub run_failures: run_failures::RunFailures,
    /// Last successful listener result; the future panel adapter may consume this data.
    pub listener_data: std::sync::Arc<BTreeMap<String, Value>>,
    /// Latest linked-file observations, outside saved designs and undo snapshots.
    pub link_changes: std::sync::Arc<BTreeMap<u64, LinkChange>>,
    /// Successful source reads performed in this evaluation; scratch sessions start empty.
    pub(crate) link_reads: std::sync::Arc<BTreeSet<u64>>,
    /// Observations at the start of this evaluation, before any source reads or disk checks.
    pub(crate) link_read_source: std::sync::Arc<BTreeMap<u64, LinkChange>>,
    /// Restrict a panel opening hook to its own panel data.
    pub(crate) on_show_panel: Option<String>,
    /// Host-only authority marker and event payload for a listener invocation.
    pub(crate) listener_design: Option<Option<DesignToken>>,
    /// Window-owned set of plugins with an open panel or workspace.
    pub listener_open_plugins: Option<BTreeSet<String>>,
    /// Host fetch service for URL installation; native CLI/MCP use the bounded GitHub client by default.
    pub http: Option<github::Client>,
    /// Set by the host for a workspace enter or exit hook: grouped commands that reach files are
    /// refused and no folder is writable, whatever the grant store says. Never guest-visible.
    pub(crate) workspace_hook: bool,
    pub packages: BTreeMap<String, String>,
    /// Transient, host-drawn panel state. Never serialised into a design.
    pub panels: BTreeMap<String, PanelPackage>,
    /// Namespace of the component currently updating panel data.
    pub ui_caller: Option<String>,
    pub grants: BTreeMap<String, Grants>,
    /// Adapter folder grants for the active call; runtime calls use the package's approved grants.
    pub file_grants: Vec<FileGrant>,
    /// Legacy embedding state. Runtime permissions come exclusively from grants bound to package hashes.
    pub command_groups: BTreeSet<String>,
    /// This session runs a plugin dialog's live preview, whose result is thrown away: what
    /// `plugin.preview` answers to the plugin.
    pub preview: bool,
    /// Where `plugin.install` writes and `plugin.list` looks; `None`: the per-user
    /// `plugins` folder ([`crate::recovery::data_dir`]).
    pub plugins_dir: Option<PathBuf>,
    /// Folders the user allowed linked files to be read from (Preferences, General), set by the host
    /// and never by a design. A file an importer plugin reads for a link outside the design's own
    /// folder is read only from one of these.
    pub link_folders: Vec<PathBuf>,
    /// Files a caller named to Insert Design in this session: its own choice, so Update Links may
    /// read them again whatever their folder. Never saved with a design.
    pub linked_files: BTreeSet<PathBuf>,
    /// The plugin whose run is under way, when it keeps data in designs (`storage@0.1`): the only
    /// one that may change plugin data, and only its own. Set by the host for that run alone.
    pub storage_caller: Option<storage::StorageCaller>,
    /// Per-request consent and per-user settings state, boxed so a session stays small (sessions
    /// are copied by value on deep call paths).
    pub user: Box<UserState>,
    /// The design a plugin run started on, as it was before the run: what `doc.info` reports in it.
    /// Set by the host for that run alone, like `storage_caller`.
    pub caller_design: Option<crate::schema::inspect::DocInfoResult>,
    /// Set when `grants` is kept in the plugins folder's grant store between sessions (the command
    /// line and headless MCP with `--keep-plugin-approvals`): what this session last read from or wrote to it. `None`: the
    /// grants live only in this session, or the app keeps them itself (the desktop app).
    pub stored: Option<grant_store::Synced>,
    /// Tests only: see [`AppState::set_time_limit_clock_stopped`]. Scratch sessions copy it, so it
    /// follows a call onto the worker thread that runs it.
    #[cfg(any(test, feature = "test-support"))]
    time_limit_clock_stopped: ClockStopped,
}

/// Whether a test's plugin calls read a stopped time-limit clock. A session made inside this
/// crate's own tests starts with it stopped (so how busy the machine is cannot change a test's
/// result), and a test of the time limit itself sets it running. Every other session, the app's
/// included, starts running.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), derive(Default))]
struct ClockStopped(bool);

#[cfg(test)]
impl Default for ClockStopped {
    fn default() -> Self {
        Self(true)
    }
}

impl AppState {
    /// Tests only (feature `test-support`): `true` stops the clock the time limit (`deadline_ms`)
    /// of each plugin call from this session reads, so how busy the machine is cannot change a
    /// test's result. Fuel, memory and call counts still stop a plugin. A test of the time limit
    /// itself leaves it running (`false`, the default), as the app always does.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_time_limit_clock_stopped(&mut self, stopped: bool) {
        self.time_limit_clock_stopped = ClockStopped(stopped);
    }

    /// Tests only: whether this session's plugin calls read a stopped time-limit clock.
    #[cfg(any(test, feature = "test-support"))]
    pub fn time_limit_clock_stopped(&self) -> bool {
        self.time_limit_clock_stopped.0
    }

    /// A fresh host session for one of `caller`'s plugin calls (an importer's, on its own thread)
    /// reads the caller's time-limit clock. The app's clock always runs, so this does nothing there.
    /// Built only where the importers that call it are.
    #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub(crate) fn follow_time_limit_clock(&mut self, caller: &AppState) {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.time_limit_clock_stopped = caller.time_limit_clock_stopped;
        }
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = caller;
    }

    /// Compute without publishing settings. Dropping the candidate discards its changes.
    pub fn defer_user_settings(&mut self) {
        self.user.defer_user_settings = true;
    }

    /// Call after final cancellation/context checks, immediately before adopting the candidate.
    /// A conflict leaves both the live design and all settings records unchanged.
    pub fn publish_user_settings(&mut self) -> craft_plugin::Result<()> {
        user_storage::publish_all(&self.user.pending_user_settings)?;
        self.user.pending_user_settings.clear();
        self.user.defer_user_settings = false;
        Ok(())
    }

    /// History restores authored links, not observations of a different source or version.
    pub(crate) fn prune_link_changes(&mut self, doc: &solidcraft_doc::Document) {
        let current = |component: &u64, change: &LinkChange| {
            doc.links
                .get(component)
                .is_some_and(|link| link.path == change.path && change.read == (link.file_sha256.as_ref() == Some(&change.digest)))
        };
        if self.link_changes.iter().any(|(component, change)| !current(component, change)) {
            std::sync::Arc::make_mut(&mut self.link_changes).retain(|component, change| current(component, change));
        }
        let read = |component: &u64| self.link_changes.get(component).is_some_and(|change| change.read);
        if self.link_reads.iter().any(|component| !read(component)) {
            std::sync::Arc::make_mut(&mut self.link_reads).retain(read);
        }
    }

    pub fn user_settings_dir(&self) -> Option<PathBuf> {
        self.user.user_settings_dir.clone().or_else(user_storage::settings_dir)
    }

    /// Listener caches and panel frame adoption do not revoke an in-flight command's authority.
    pub(crate) fn same_execution_context(&self, other: &Self) -> bool {
        self.packages == other.packages
            && self.panels == other.panels
            && self.ui_caller == other.ui_caller
            && self.grants == other.grants
            && self.file_grants == other.file_grants
            && self.user.dialog_folders == other.user.dialog_folders
            && self.command_groups == other.command_groups
            && self.plugins_dir == other.plugins_dir
            && self.storage_caller == other.storage_caller
            && self.user.user_settings_dir == other.user.user_settings_dir
            && self.user.user_storage_caller == other.user.user_storage_caller
            && self.stored == other.stored
    }
    /// The installed plugins' folder, if this platform has one.
    pub fn plugins_dir(&self) -> Option<PathBuf> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        self.plugins_dir.clone().or_else(|| crate::recovery::data_dir().map(|p| p.join("plugins")))
    }

    /// A new session's plugin state: the process's plugins folder ([`configure_process_plugins`]),
    /// and when the process keeps grants between runs, one that reads and writes its grant store.
    pub fn for_process() -> Self {
        match PROCESS_PLUGINS.get() {
            Some((plugins, keep)) => Self { plugins_dir: plugins.clone(), stored: keep.then(Default::default), ..Default::default() },
            None => Self::default(),
        }
    }

    /// Take in grants another program stored or revoked since this session last looked. Nothing
    /// to do unless this session keeps its grants in the store.
    ///
    /// The store is read with the app's own authority, whatever the caller's file scope: what the
    /// user approved for a plugin applies whoever calls it, so an agent confined to its folders
    /// runs a plugin with its approvals, not with none. Writes still need the caller's scope.
    pub fn refresh_stored(&mut self) {
        let Some(dir) = self.plugins_dir().filter(|_| self.stored.is_some()) else { return };
        if let Some(synced) = self.stored.as_mut() {
            let grants = &mut self.grants;
            solidcraft_io::vfs::scoped(None, || synced.refresh(&dir, grants));
        }
    }

    /// Delete plugin `id`'s record from the store, when this session keeps its grants there, even
    /// one this session never read: a removed or revoked plugin leaves no approval behind.
    pub fn forget_stored(&mut self, id: &str) -> Result<()> {
        let Some(dir) = self.plugins_dir().filter(|_| self.stored.is_some()) else { return Ok(()) };
        match self.stored.as_mut() {
            Some(synced) => synced.forget(&dir, id).map_err(|e| error(format!("could not take back the approvals for later sessions: {e}"))),
            None => Ok(()),
        }
    }

    /// Write this session's changed grants to the store, when it keeps them there.
    pub fn persist_stored(&mut self) -> Result<()> {
        let Some(dir) = self.plugins_dir().filter(|_| self.stored.is_some()) else { return Ok(()) };
        match self.stored.as_mut() {
            Some(synced) => synced.persist(&dir, &self.grants).map_err(|e| error(format!("could not save the approvals for later sessions: {e}"))),
            None => Ok(()),
        }
    }

    /// Forget what was kept about the package of plugin `id` once it is replaced or removed: its
    /// last failed run, its listeners' failures and what they returned. None of it is true of what
    /// is installed afterwards.
    pub fn forget_package_results(&mut self, id: &str) {
        self.run_failures.clear(id);
        self.listener_failures.remove(id);
        self.listener_entry_failures.remove(id);
        let of_it = |key: &str| key.split_once('.').is_some_and(|(plugin, _)| plugin == id);
        if self.listener_data.keys().any(|key| of_it(key)) {
            std::sync::Arc::make_mut(&mut self.listener_data).retain(|key, _| !of_it(key));
        }
    }

    /// Discovery must not replace a package path explicitly selected by inspection.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn register_discovered(&mut self, id: String, path: String) {
        self.packages.entry(id).or_insert(path);
    }
}

pub fn parse_manifest(text: &[u8], folder: &str) -> Result<Manifest> {
    let manifest = craft_plugin::parse_manifest_for_version(text, folder, "SolidCraft", env!("CARGO_PKG_VERSION"))?;
    validate_manifest(manifest)
}

/// Parse a manifest with its package's layout files, through the caller's file scope.
pub fn parse_package_manifest(text: &[u8], folder: &str, dir: &Path) -> Result<Manifest> {
    let manifest = craft_plugin::parse_manifest_with_layouts(text, folder, "SolidCraft", env!("CARGO_PKG_VERSION"), |file| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let check = |at: &Path| -> craft_plugin::Result<()> {
                solidcraft_io::vfs::check(&at.to_string_lossy()).map_err(|e| layout_file_error(file, &e.to_string()))?;
                let meta = std::fs::symlink_metadata(at).map_err(|e| layout_file_error(file, &e.to_string()))?;
                if meta.file_type().is_symlink() {
                    return Err(layout_file_error(file, "links are not allowed"));
                }
                Ok(())
            };
            check(dir)?;
            let mut at = dir.to_path_buf();
            for part in file.split('/') {
                at.push(part);
                check(&at)?;
            }
        }
        solidcraft_io::vfs::read(&dir.join(file).to_string_lossy(), craft_plugin::ui::MAX_LAYOUT_FILE_BYTES)
            .map_err(|e| layout_file_error(file, &e.to_string()))
    })?;
    validate_manifest(manifest)
}

fn layout_file_error(file: &str, reason: &str) -> HostError {
    HostError::InvalidManifest {
        field: format!("layout {file}"),
        reason: messages::say("plugin_error.layout_file", &[("file", file), ("reason", reason)]),
    }
}

fn validate_manifest(mut manifest: Manifest) -> Result<Manifest> {
    let refuse = |field: &str, reason: String| -> EngineError { HostError::InvalidManifest { field: field.into(), reason }.into() };
    let storage = manifest.granted_capabilities().iter().any(|capability| capability.starts_with("storage@"));
    if let Some(runtime) = &mut manifest.runtime {
        let mut expanded = BTreeSet::new();
        for item in &runtime.commands {
            if let Some(prefix) = item.strip_suffix('*') {
                // A pattern never asks for more than the manifest does: a command of a group, or
                // of a capability, that the plugin doesn't ask for is left out, and the review says
                // so. An app update that adds one can't refuse the installed plugin either.
                let (matches, left_out): (BTreeSet<String>, BTreeSet<String>) = crate::command_specs()
                    .into_iter()
                    .filter(|c| c.planned.is_none() && c.id.starts_with(prefix))
                    .map(|c| c.id.to_string())
                    .partition(|id| {
                        (storage || !id.starts_with("storage."))
                            && command_group(id).is_none_or(|group| runtime.permissions.command_groups.contains(group))
                    });
                if matches.is_empty() {
                    let groups: BTreeSet<&str> = left_out.iter().filter_map(|id| command_group(id)).collect();
                    let reason = if left_out.is_empty() {
                        format!("pattern `{item}` matches no callable SolidCraft commands")
                    } else if groups.is_empty() {
                        format!("pattern `{item}` needs the storage capability: add \"storage@0.1\" to capabilities")
                    } else {
                        let groups = groups.into_iter().collect::<Vec<_>>().join(", ");
                        format!("pattern `{item}` covers nothing without its command group in runtime.permissions.command_groups: {groups}")
                    };
                    return Err(refuse("runtime.commands", reason));
                }
                runtime.commands_left_out.extend(left_out);
                expanded.extend(matches.iter().cloned());
                runtime.command_patterns.insert(item.clone(), matches);
            } else {
                expanded.insert(item.clone());
            }
        }
        runtime.commands = expanded;
        for entry in &runtime.entries {
            let id = format!("{}.{}", manifest.id, entry.name);
            if crate::find_command(&id).is_some() {
                return Err(refuse("runtime.entries", format!("entry `{id}` conflicts with a SolidCraft command")));
            }
        }
        if let Some(group) = runtime.permissions.command_groups.iter().find(|g| !COMMAND_GROUPS.contains(&g.as_str())) {
            return Err(refuse(
                "runtime.permissions.command_groups",
                format!("unknown command group `{group}`; SolidCraft has {}", COMMAND_GROUPS.join(", ")),
            ));
        }
        if runtime.is_exporter() {
            export::refuse_unreadable(runtime)?;
        }
        for command in &runtime.commands {
            // Keep declarations for unavailable optional interfaces inert. The runtime returns
            // Unsupported for these calls, by the same rule.
            let known = || catalog_command(command).is_some();
            if craft_plugin::unavailable_optional_command(&manifest.optional_capabilities, command, known).is_some() {
                continue;
            }
            if command.starts_with("storage.") && !storage {
                return Err(refuse("runtime.commands", format!("`{command}` needs the storage capability: add \"storage@0.1\" to capabilities")));
            }
            if catalog_command(command).is_none() {
                return Err(refuse(
                    "runtime.commands",
                    format!("uses `{command}`, which this version of SolidCraft does not have; update SolidCraft or the plugin"),
                ));
            }
            if let Some(group) = command_group(command)
                && !runtime.permissions.command_groups.contains(group)
            {
                return Err(refuse("runtime.commands", format!("`{command}` needs \"{group}\" in runtime.permissions.command_groups")));
            }
        }
    }
    Ok(manifest)
}

/// The sensitive command groups. Each reaches past the open design and is refused unless the
/// manifest asks for it and the user grants it, as file folders are:
/// - `file`: reads or writes files (save, export, import, insert from a file, libraries);
/// - `doc`: opens, creates, recovers or switches designs, or reads the open one's file (`doc.info`);
/// - `app`: app settings, the window and diagnostics, outside any design;
/// - `plugin`: reviews, installs, removes, inspects or runs plugins.
pub const COMMAND_GROUPS: &[&str] = &["app", "doc", "file", "plugin"];

/// Commands outside the `file.` family that read or write files.
const FILE_COMMANDS: &[&str] = &[
    "assembly.propagate",
    "canvas.insert",
    "component.insert_design",
    "component.links",
    "component.relink",
    "component.replace_with_link",
    "component.update_links",
    "drawing.image.add",
    "drawing.open_file",
    "drawing.print",
    "drawing.save_file",
    "drawing.template.import",
    "drawing.template.save",
    "inspect.where_used",
    "motion.export",
    "motion.export_animation",
    "parameters.export",
    "parameters.import",
    "parts.insert",
    "pointcloud.insert",
    "pointcloud.reload",
    "render.export",
    "sheet.export_bend_table",
    "sheet.export_dxf",
    "sketch.export_dxf",
    "sketch.export_svg",
    "timeline.export_script",
];

/// The linked designs plugins brought in (inserted, relinked, replaced with a link, or in a design
/// a plugin opened; the app adds those a model that reaches files only through it brings in), by
/// the file each link names, with the folders that plugin could read then: the app's own later
/// reads of those links stay within them. Process wide; the newest entry for
/// a file wins. Never trimmed, since a plugin could otherwise push its own entry out: once it
/// holds [`MAX_LINK_SCOPES`], plugins' file and design commands are refused instead.
static LINK_SCOPES: std::sync::Mutex<Vec<(String, solidcraft_io::vfs::PathScope)>> = std::sync::Mutex::new(Vec::new());
const MAX_LINK_SCOPES: usize = 4096;

/// Remember that a plugin brought in a link to `file` (a link path as the design keeps it in
/// memory) while it could read only within `scope`.
pub fn remember_link_scope(file: &str, scope: solidcraft_io::vfs::PathScope) {
    let Ok(mut scopes) = LINK_SCOPES.lock() else { return };
    match scopes.iter_mut().find(|(f, _)| f == file) {
        Some(entry) => entry.1 = scope,
        None => scopes.push((file.to_string(), scope)),
    }
}

/// Whether plugins have brought in as many links as are remembered ([`remember_link_scope`]).
fn link_scopes_full() -> bool {
    LINK_SCOPES.lock().map_or(true, |scopes| scopes.len() >= MAX_LINK_SCOPES)
}

/// The folders a plugin could read when it inserted the link to `file`, if one did.
pub fn link_read_scope(file: &str) -> Option<solidcraft_io::vfs::PathScope> {
    LINK_SCOPES.lock().ok()?.iter().find(|(f, _)| f == file).map(|(_, s)| s.clone())
}

/// Only reviewed input readers can access a folder granted for read without write.
/// A new command defaults to needing both permissions until its file effects are audited.
/// Even a reader that can also write (a STEP insert's `split_to_files`) never writes there:
/// its scope holds those folders read-only ([`solidcraft_io::vfs::PathScope::with_read_only`]).
fn input_only_command(id: &str) -> bool {
    matches!(
        id,
        "component.insert_design"
            | "component.links"
            | "component.relink"
            | "component.replace_with_link"
            | "component.update_links"
            | "drawing.create"
            | "drawing.image.add"
            | "drawing.open_file"
            | "drawing.template.apply"
            | "drawing.template.import"
            | "drawing.title_block.logo"
            | "inspect.where_used"
            | "file.insert_step"
            | "file.insert_mesh"
            | "file.insert_gerber"
            | "file.gerber_files"
            | "sketch.insert_dxf"
            | "sketch.insert_svg"
    )
}

/// Whether a drawing command is accessing an external file (`template`/`source` on `drawing.create`
/// or `drawing.template.apply`, non-null `path` on `drawing.export`, or non-null `file` on
/// `drawing.title_block.logo`) so it needs the `file` group and granted-folder scope without
/// forcing plugins that only perform document-only drawing operations (blank/built-in drawings,
/// inline SVG/DXF export without `path`, or removing a logo with `file: null`) to request `file`
/// (#33495).
fn drawing_file_access(name: &str, params: &Value) -> bool {
    match name {
        "drawing.create" | "drawing.template.apply" => {
            let file_template =
                params.get("template").and_then(Value::as_str).is_some_and(|t| solidcraft_doc::drawing::template::built_in(t).is_none());
            let file_source = name == "drawing.create" && params.get("source").and_then(Value::as_str).is_some();
            file_template || file_source
        }
        "drawing.export" => params.get("path").is_some_and(|v| !v.is_null()),
        "drawing.title_block.logo" => params.get("file").is_some_and(|v| !v.is_null()),
        _ => false,
    }
}

/// Whether a plugin changed the design, sketch being edited, pending moves, visibility, the
/// active component or the open drawing.
fn changed_by(live: &Session, computed: &Session) -> bool {
    !std::sync::Arc::ptr_eq(&live.doc, &computed.doc)
        || live.active_sketch != computed.active_sketch
        || live.sketching_view != computed.sketching_view
        || !computed.sketch_finish_events.is_empty()
        || computed.edit_start_sequence != 0
        || live.pending_moves != computed.pending_moves
        || live.visibility != computed.visibility
        || live.active_component != computed.active_component
        || live.active_occurrence_path != computed.active_occurrence_path
        || live.open_drawing != computed.open_drawing
}

/// The first feature of `after` that fails and did not fail the same way in `before`, or that the
/// run added or changed: a plugin run may not leave one behind.
fn newly_failing<'a>(before: &Session, after: &'a Session) -> Option<&'a solidcraft_doc::FeatureResult> {
    after.model.results.iter().find(|r| {
        r.error.is_some()
            && (before.model.result(r.id).map(|was| &was.error) != Some(&r.error) || before.doc.feature(r.id) != after.doc.feature(r.id))
    })
}

/// Publish a successful plugin transaction. Selection-only runs need a redraw and keep the live model.
fn accept_plugin_session(live: &mut Session, computed: Session) -> Result<()> {
    live.plugin_state.pending_own_undo.clone_from(&computed.plugin_state.pending_own_undo);
    live.plugin_state.panels.clone_from(&computed.plugin_state.panels);
    live.plugin_state.timers.clone_from(&computed.plugin_state.timers);
    let analysis = computed.analysis;
    let limits = computed.thickness_limits.clone();
    if changed_by(live, &computed) {
        live.accept_computed(computed)?;
        adopt_analysis(live, analysis, limits);
        return Ok(());
    }
    if live.selection != computed.selection || live.selection_all_bodies != computed.selection_all_bodies {
        live.selection = computed.selection;
        live.selection_all_bodies = computed.selection_all_bodies;
        live.refresh_display();
    }
    adopt_analysis(live, analysis, limits);
    live.plugin_state.link_changes = computed.plugin_state.link_changes;
    std::sync::Arc::make_mut(&mut live.plugin_state.link_reads).extend(computed.plugin_state.link_reads.iter().copied());
    for message in computed.log {
        live.echo(message);
    }
    Ok(())
}

/// A surface analysis the run turned on stays on, as after the same command called directly: the
/// activation counts even when the settings match the live ones, which decides what a later
/// single-analysis policy keeps. (The run starts with none, so it cannot be seen turning one off.)
fn adopt_analysis(live: &mut Session, analysis: Option<crate::SurfaceAnalysis>, limits: [Option<String>; 3]) {
    let Some(analysis) = analysis else { return };
    live.analysis = Some(analysis);
    if matches!(analysis, crate::SurfaceAnalysis::Thickness { .. }) {
        // The limits' expressions go with their values, so they follow the parameters.
        live.thickness_limits = limits;
    }
    live.analyses_off(Some(analysis.command()));
    live.status_analysis_changed(Some(crate::status_items::StatusId::SurfaceAnalysis));
    live.refresh_display();
}

/// Both the manifest and the user must approve a folder for the intended access.
/// Writers retain the existing requirement that both read and write are approved.
fn approved_file_folders(granted: &[FileGrant], requested: &[craft_plugin::FilePermission], write: bool) -> Vec<PathBuf> {
    granted
        .iter()
        .filter(|g| g.read && (!write || g.write) && requested.iter().any(|r| r.name == g.name && r.read && (!write || r.write)))
        .map(|g| g.folder.clone())
        .collect()
}

/// `params` with each string written `grant:<name>/…` replaced by that file's path in the folder
/// granted as `<name>` ([`solidcraft_io::vfs::grant_path`]), at any depth, so a plugin's `file`
/// and `doc` commands name a file without knowing where its folder is. Other strings stay as they
/// are. Parsed JSON is at most 128 levels deep (serde_json's limit), which bounds the recursion.
fn resolve_grant_paths(params: &Value, grants: &[(&str, &Path)]) -> std::io::Result<Value> {
    Ok(match params {
        Value::String(text) => match solidcraft_io::vfs::grant_path(text, grants) {
            Some(path) => Value::String(path?),
            None => params.clone(),
        },
        Value::Array(items) => Value::Array(items.iter().map(|item| resolve_grant_paths(item, grants)).collect::<std::io::Result<_>>()?),
        Value::Object(fields) => Value::Object(
            fields.iter().map(|(key, value)| resolve_grant_paths(value, grants).map(|value| (key.clone(), value))).collect::<std::io::Result<_>>()?,
        ),
        _ => params.clone(),
    })
}

/// The sensitive group of a command, or `None` when it acts on the open design alone.
pub fn command_group(id: &str) -> Option<&'static str> {
    // Whether the run is a preview, and the plugin's own last failure: they read nothing past
    // the plugin itself.
    if id == "plugin.preview" || id == "plugin.last_failure" || id == "plugin.own_grants" || id == "plugin.undo_own" {
        return None;
    }
    // Closing a design blanks the host session and drops its path, like `doc.new`.
    if id == "document.close" {
        return Some("doc");
    }
    let family = id.split_once('.').map_or(id, |(family, _)| family);
    match family {
        // The library places are app settings, so a plugin never adds a folder it was granted.
        // The weld library is the user's own, kept with the app's settings.
        _ if id.starts_with("library.places.") || id.starts_with("weld.library.") => Some("app"),
        "plugin" => Some("plugin"),
        "doc" => Some("doc"),
        // Markups are a file beside the design, with their pictures.
        "file" | "library" | "markup" => Some("file"),
        "settings" | "ui" | "diagnostics" => Some("app"),
        _ if FILE_COMMANDS.contains(&id) => Some("file"),
        _ => None,
    }
}

/// The sensitive group of a command call given its parameters, or `None` when the call acts on
/// the open design alone. `sketch.insert_*` commands accept inline `text` in memory without
/// touching disk and require `file` only when reading a file `path`; `drawing.*` file parameters
/// follow the same rule.
pub fn command_group_for(id: &str, params: &Value) -> Option<&'static str> {
    if id.starts_with("sketch.insert_") {
        let inline_text = params.get("text").is_some_and(Value::is_string) && params.get("path").is_none_or(Value::is_null);
        return (!inline_text).then_some("file");
    }
    command_group(id).or_else(|| drawing_file_access(id, params).then_some("file"))
}

/// A command of the MCP catalog: every command that is built, by its exact id.
fn catalog_command(id: &str) -> Option<&'static crate::CommandSpec> {
    crate::command_specs().into_iter().find(|c| c.id == id && c.planned.is_none())
}

pub struct Package {
    /// Limits explicitly present in the manifest, before defaults are applied.
    pub requested_limits: Option<Value>,
    pub manifest: Manifest,
    pub approval: String,
    pub component: Vec<u8>,
}

/// The entry `name` of a plugin's runtime. A name it has none of is refused with the names it
/// has, since a mistyped name in a call is the likely cause.
pub(crate) fn declared_entry<'a>(runtime: &'a RuntimeManifest, name: &str) -> Result<&'a Entry> {
    runtime.entries.iter().find(|e| e.name == name).ok_or_else(|| {
        let shown: String = name.chars().take(64).collect();
        let cut = if shown.len() < name.len() { "..." } else { "" };
        let mut has: Vec<&str> = runtime.entries.iter().map(|e| e.name.as_str()).take(20).collect();
        if runtime.entries.len() > has.len() {
            has.push("...");
        }
        let has = if has.is_empty() { "no entries".to_string() } else { has.join(", ") };
        error(format!("no entry `{shown}{cut}`; the plugin has {has}"))
    })
}

/// A file of a package, read at most `max` bytes. What goes wrong names the file: the operating
/// system's words ("No such file or directory") name none, so a removed or mistyped plugin gave
/// no hint which plugin or file it was.
fn read_package_file(path: &Path, max: usize) -> Result<Vec<u8>> {
    solidcraft_io::vfs::read(&path.to_string_lossy(), max).map_err(|e| error(format!("could not read {}: {e}", path.display())))
}

/// Reads through the caller's existing file scope; no permissions are added here.
pub fn read_package(path: &str) -> Result<Package> {
    let dir = Path::new(path);
    let folder = dir.file_name().and_then(|s| s.to_str()).ok_or_else(|| error("package needs an id folder"))?;
    let manifest_path = dir.join("plugin.json");
    let bytes = read_package_file(&manifest_path, MAX_MANIFEST_BYTES)?;
    let manifest = parse_package_manifest(&bytes, folder, dir)?;
    let component = if let Some(runtime) = &manifest.runtime {
        let module_path = dir.join(&runtime.module);
        read_package_file(&module_path, runtime.max_component_bytes())?
    } else {
        Vec::new()
    };
    let requested_limits = serde_json::from_slice::<Value>(craft_plugin::without_byte_order_mark(&bytes))
        .ok()
        .and_then(|value| value.pointer("/runtime/limits").cloned());
    let approval = resolved_package_hash(&bytes, &component, &manifest);
    Ok(Package { requested_limits, manifest, approval, component })
}

/// The commands the installed plugin `id` may call: those approved for its patterns, or the exact
/// names in its manifest. `None` when it isn't installed or its manifest can't be read.
#[cfg(not(target_arch = "wasm32"))]
pub fn installed_commands(session: &Session, plugins: &Path, id: &str) -> Option<BTreeSet<String>> {
    if let Some(commands) = session.plugin_state.grants.get(id).and_then(|grants| grants.commands.clone()) {
        return Some(commands);
    }
    let manifest = install::installed_manifest(plugins, id)?;
    Some(manifest.runtime.map(|runtime| runtime.commands).unwrap_or_default())
}

/// Freeze namespace requests to the exact command ids approved at installation.
fn apply_command_snapshot(session: &Session, package: &mut Package) -> Result<()> {
    let Some(runtime) = package.manifest.runtime.as_mut() else { return Ok(()) };
    if runtime.command_patterns.is_empty() {
        return Ok(());
    }
    let commands = session
        .plugin_state
        .grants
        .get(&package.manifest.id)
        .filter(|g| g.package_hash.as_deref() == Some(package.approval.as_str()))
        .and_then(|g| g.commands.as_ref())
        .ok_or_else(|| HostError::PermissionDenied { permission: "command namespace patterns need install approval".into() })?;
    runtime.commands = runtime.commands.intersection(commands).cloned().collect();
    Ok(())
}

/// A live-screen plugin (`screen@0.1`) ready to start, checked as a run is: the package at `path`
/// still has the approved hash, is enabled, and asks for no more than the app allows. Its code
/// runs only when the app starts the screen ([`craft_plugin_wasm::ScreenSession`]).
pub fn open_screen(session: &Session, path: &str, approval: &str) -> Result<Package> {
    let mut package = with_installed(session, path, || read_package(path))?;
    if package.approval != approval {
        return Err(
            HostError::PermissionDenied { permission: "the package changed since it was reviewed; install and review it again".into() }.into()
        );
    }
    if session.disabled_plugins.contains(&package.manifest.id) {
        return Err(error("plugin is disabled"));
    }
    if let Some(grants) = session.plugin_state.grants.get(&package.manifest.id)
        && grants.package_hash.as_deref() != Some(package.approval.as_str())
    {
        return Err(HostError::PermissionDenied {
            permission: "stored plugin grants need re-approval for this manifest and component; install and review again".into(),
        }
        .into());
    }
    apply_command_snapshot(session, &mut package)?;
    let rt = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    if rt.screen.is_none() {
        return Err(error("this plugin has no screen"));
    }
    host_limits_for(session, &package.manifest.id, &package.approval).check(&rt.limits)?;
    Ok(package)
}

/// Whether `folder` is an installed package in the app's own plugins folder (`{plugins}/<id>`).
pub fn is_installed_folder(session: &Session, folder: &str) -> bool {
    let path = Path::new(folder);
    session.plugin_state.plugins_dir().is_some_and(|root| path.parent() == Some(root.as_path()))
        && path.file_name().and_then(|n| n.to_str()).is_some_and(valid_id)
}

/// Reads an installed package with the app's authority, whatever the caller's file scope: a
/// plugin tool call names a plugin, never a path, and the plugins folder is the app's own. Any
/// other folder is read through the caller's scope, as `plugin.inspect` reads it.
pub fn with_installed<T>(session: &Session, folder: &str, read: impl FnOnce() -> T) -> T {
    if is_installed_folder(session, folder) { solidcraft_io::vfs::scoped(None, read) } else { read() }
}

/// The ceilings a package runs under: the app's, raised to the fuel and memory the user approved
/// for this exact manifest and component at install. A grant for another package hash raises nothing.
pub fn host_limits_for(session: &Session, id: &str, approval: &str) -> HostLimits {
    let mut limits = session.plugin_limits;
    if let Some(fuel) =
        session.plugin_state.grants.get(id).filter(|grants| grants.package_hash.as_deref() == Some(approval)).and_then(|grants| grants.fuel)
    {
        limits.max_fuel = limits.max_fuel.max(fuel.min(MAX_APPROVED_FUEL));
    }
    if let Some(memory) =
        session.plugin_state.grants.get(id).filter(|grants| grants.package_hash.as_deref() == Some(approval)).and_then(|grants| grants.memory_mib)
    {
        limits.max_memory_mib = limits.max_memory_mib.max(memory.min(MAX_MEMORY_MIB));
    }
    limits
}

/// Take back what was approved for plugin `id`, keeping it installed: it then runs with nothing
/// granted until it is installed again with approvals. Whether there was anything to take back.
pub fn revoke(s: &mut Session, id: &str) -> Result<bool> {
    if !valid_id(id) {
        return Err(HostError::InvalidInput { field: "id".into(), reason: "invalid plugin id".into() }.into());
    }
    s.plugin_state.refresh_stored();
    let revoked = s.plugin_state.grants.remove(id).is_some();
    s.plugin_state.persist_stored()?;
    s.plugin_state.forget_stored(id)?;
    Ok(revoked)
}

/// Path-free view of the permissions approved for this package.
fn own_grants(manifest: &Manifest, grants: &Grants) -> Value {
    let permissions = manifest.runtime.as_ref().map(|runtime| &runtime.permissions);
    let command_groups: Vec<_> = permissions.map(|p| p.command_groups.intersection(&grants.command_groups).cloned().collect()).unwrap_or_default();
    let folders: Vec<_> = grants.folders.iter().map(|folder| json!({"name": folder.name, "read": folder.read, "write": folder.write})).collect();
    json!({"clock": permissions.is_some_and(|p| p.clock), "command_groups": command_groups,
        "folders": folders, "capabilities": manifest.granted_capabilities()})
}

/// Bind observations to the callee, independently of the host's execution authority.
#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn initialise_grant_view(scratch: &mut Session, session: &Session, manifest: &Manifest) {
    let grants = session.plugin_state.grants.get(&manifest.id).cloned().unwrap_or_default();
    scratch.plugin_state.ui_caller = Some(manifest.id.clone());
    scratch.plugin_state.user.own_grants = Some(own_grants(manifest, &grants));
}

/// The most files and folders one plugin folder holds; install and removal both stop there.
pub(super) const MAX_FILES: usize = 1024;

// Keep inline approvals unchanged. File layouts are part of the reviewed package too.
pub(super) fn resolved_package_hash(text: &[u8], component: &[u8], manifest: &Manifest) -> String {
    let external = serde_json::from_slice::<Value>(craft_plugin::without_byte_order_mark(text)).ok().is_some_and(|v| {
        v.pointer("/runtime/ui/panels")
            .and_then(Value::as_array)
            .is_some_and(|panels| panels.iter().any(|panel| panel.pointer("/layout/file").is_some()))
    });
    if external {
        let mut bytes = text.to_vec();
        if let Some(ui) = manifest.runtime.as_ref().and_then(|r| r.ui.as_ref())
            && let Ok(layouts) = serde_json::to_vec(ui)
        {
            bytes.extend_from_slice(&layouts);
        }
        package_hash(&bytes, component)
    } else {
        package_hash(text, component)
    }
}

pub(super) fn package_hash(manifest: &[u8], component: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"solidcraft-plugin-approval-v1\0");
    digest.update((manifest.len() as u64).to_le_bytes());
    digest.update(manifest);
    digest.update(component);
    format!("{:x}", digest.finalize())
}

/// Who a plugin's storage reads and writes are for during its run: the plugin itself, when it has
/// the storage capability and says which data format it writes.
#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn storage_caller(manifest: &Manifest, rt: &RuntimeManifest) -> Option<storage::StorageCaller> {
    rt.data_format.filter(|_| manifest.granted_capabilities().iter().any(|c| c.starts_with("storage@"))).map(|data_format| storage::StorageCaller {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        data_format,
    })
}

/// The shared hook path for a dialog worker and plugin.run. Hook code receives a scratch host
/// with no file or edit grants. Complete calls propagate execution failures; a form retains its
/// declarative state and shows a quiet note instead.
pub fn update_dialog(
    session: &Session,
    package: &Package,
    entry: &str,
    values: &Value,
    protected: &BTreeSet<String>,
    complete: bool,
) -> Result<dialog::Update> {
    let runtime = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    let declared = declared_entry(runtime, entry)?;
    let schema = conditions::bind_file_conditions(&declared.input_schema, None)?;
    update_dialog_with_schema(session, package, entry, values, protected, complete, &schema)
}

#[allow(clippy::too_many_arguments)]
fn update_dialog_with_schema(
    session: &Session,
    package: &Package,
    entry: &str,
    values: &Value,
    protected: &BTreeSet<String>,
    complete: bool,
    schema: &Value,
) -> Result<dialog::Update> {
    if session.disabled_plugins.contains(&package.manifest.id) {
        return Err(error("plugin is disabled"));
    }
    if session.plugin_state.grants.get(&package.manifest.id).is_some_and(|g| g.package_hash.as_deref() != Some(package.approval.as_str())) {
        return Err(HostError::PermissionDenied { permission: "plugin grants need re-approval".into() }.into());
    }
    let rt = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    let declared = declared_entry(rt, entry)?;
    let baseline = dialog::apply(schema, values, protected, None, false)?.values;
    if !declared.dialog_hook {
        return dialog::apply(schema, &baseline, protected, None, complete).map_err(Into::into);
    }
    #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
    let (messages, result) = {
        let mut package = Package {
            requested_limits: package.requested_limits.clone(),
            manifest: package.manifest.clone(),
            approval: package.approval.clone(),
            component: package.component.clone(),
        };
        apply_command_snapshot(session, &mut package)?;
        let rt = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
        // The hook reads the plugin's own data the way its entry does: `storage.get {}` is its own
        // (#22038). It runs as a read entry, so a write is still refused.
        let mut scratch = session.scratch();
        initialise_grant_view(&mut scratch, session, &package.manifest);
        scratch.plugin_state.user.user_storage_caller =
            package.manifest.granted_capabilities().iter().any(|c| c.starts_with("user-storage@")).then(|| package.manifest.id.clone());
        scratch.plugin_state.storage_caller = storage_caller(&package.manifest, rt);
        let host = SolidCraftHost {
            session: scratch,
            input_folders: Vec::new(),
            transaction: None,
            sketch_exits: Vec::new(),
            view: None,
            drawing_steps: Vec::new(),
            groups: BTreeSet::new(),
            file_folders: Vec::new(),
            file_read_folders: Vec::new(),
            evaluation: None,
            forms: Vec::new(),
            form_source: None,
            messages: Vec::new(),
            usage: None,
            user_data: None,
        };
        let (host, result) = craft_plugin_wasm::dialog_fields(
            host,
            &package.manifest,
            &package.component,
            entry,
            &baseline,
            host_limits_for(session, &package.manifest.id, &package.approval),
        );
        (host.messages, result)
    };
    #[cfg(not(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    let (messages, result): (Vec<_>, craft_plugin::Result<String>) =
        (Vec::new(), Err(HostError::Trap { reason: "plugin execution requires a native build with plugins".into() }));
    match result {
        Ok(reply) => dialog::apply(schema, &baseline, protected, Some(&reply), complete).map_err(Into::into),
        Err(error) if complete => Err(messages::with_log(error, messages)),
        Err(error) => {
            let mut update = dialog::apply(schema, &baseline, protected, None, false)?;
            update.warning = Some(error.to_string());
            Ok(update)
        }
    }
}

/// Runs `entry` of `package`. A failure starts with the plugin's name.
pub fn run(session: &mut Session, package: Package, entry: &str, params: &serde_json::Value) -> Result<crate::schema::plugin::RunResult> {
    run_with_ui_event(session, package, entry, params, None)
}

/// Deliver an explicitly requested panel action while preserving the entry's ordinary input.
pub fn run_with_ui_event(
    session: &mut Session,
    package: Package,
    entry: &str,
    params: &serde_json::Value,
    ui_event: Option<&ui::UiEvent>,
) -> Result<crate::schema::plugin::RunResult> {
    let name = package.manifest.name.clone();
    let requested_limits = package.requested_limits.clone();
    run_package(session, package, entry, params, ui_event, false).map_err(messages::named_with_limits(&name, None, false, requested_limits))
}

/// What a workspace hook changed in its own plugin's panels. Nothing else leaves a hook.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelUpdates {
    pub plugin: String,
    /// The package approval the hook ran against; updates for another approval are dropped.
    pub approval: String,
    pub data: BTreeMap<String, ui::PanelData>,
    /// Panels the hook asked to show or hide.
    pub visible: BTreeMap<String, bool>,
}

impl PanelUpdates {
    pub fn is_empty(&self) -> bool {
        self.data.is_empty() && self.visible.is_empty()
    }
}

/// Run a workspace's optional enter or exit entry against a discarded snapshot.
///
/// The window calls this on its worker, so switching never waits for guest code. Hooks have
/// at most one second, one million fuel and 32 MiB, or the package's or user's lower budget.
/// The execution copy retains the original approval hash: narrowing a call's limits never
/// changes which exact package the user approved. A hook is read-only: no folder is writable
/// and no command that reaches files runs. It adopts no computed state, camera or history, even
/// if a host command classified as read changes transient session state. Its panel updates are
/// returned as [`PanelUpdates`]; [`adopt_panel_updates`] applies them to the live session.
pub fn run_workspace_hook(
    session: &mut Session,
    mut package: Package,
    workspace: &str,
    entering: bool,
) -> Result<(crate::schema::plugin::RunResult, PanelUpdates)> {
    let name = package.manifest.name.clone();
    let requested_limits = package.requested_limits.clone();
    let result = (|| {
        let mut scratch = session.scratch();
        #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
        initialise_grant_view(&mut scratch, session, &package.manifest);
        scratch.plugin_state.refresh_stored();
        if scratch.disabled_plugins.contains(&package.manifest.id) {
            return Err(error("plugin is disabled"));
        }
        let declarations = package
            .manifest
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.ui.as_ref())
            .filter(|_| package.manifest.capabilities.iter().any(|capability| capability.starts_with("ui@")))
            .ok_or_else(|| error("workspace hooks require ui@0.1"))?;
        let workspace_spec = declarations.workspaces.iter().find(|spec| spec.id == workspace).ok_or_else(|| error("unknown workspace"))?;
        let hook = if entering { &workspace_spec.on_enter } else { &workspace_spec.on_exit };
        let hook = hook.clone();
        let plugin = package.manifest.id.clone();
        let approval = package.approval.clone();
        let Some(entry) = hook else {
            return Ok((
                crate::schema::plugin::RunResult {
                    forms: vec![],
                    form_validation: None,
                    result: json!({}),
                    sketch_exits: vec![],
                    view: None,
                    drawing_steps: vec![],
                    param_warnings: vec![],
                    messages: vec![],
                    usage: None,
                },
                PanelUpdates { plugin, approval, ..Default::default() },
            ));
        };
        let ceilings = host_limits_for(&scratch, &package.manifest.id, &package.approval);
        let runtime = package.manifest.runtime.as_mut().ok_or_else(|| error("no executable runtime"))?;
        let declared = runtime.entries.iter().find(|declared| declared.name == entry).ok_or_else(|| error("unknown workspace hook entry"))?;
        if declared.kind != EntryKind::Command || declared.effect != Effect::Read {
            return Err(error("workspace hooks must be read-only command entries"));
        }
        let params = json!({"workspace": workspace});
        craft_plugin::check_input(&declared.input_schema, &params)
            .map_err(|reason| error(format!("the hook entry {entry} must accept {{\"workspace\": <id>}}: {reason}")))?;
        runtime.limits = workspace_hook_limits(&runtime.limits, ceilings);
        let before = scratch.plugin_state.panels.get(&plugin).cloned();
        let result = run_package(&mut scratch, package, &entry, &params, None, true)?;
        let mut updates = PanelUpdates { plugin: plugin.clone(), approval, ..Default::default() };
        if let Some(after) = scratch.plugin_state.panels.get(&plugin) {
            for (id, data) in &after.data {
                if before.as_ref().and_then(|b| b.data.get(id)).unwrap_or(&ui::PanelData::default()) != data {
                    updates.data.insert(id.clone(), data.clone());
                }
            }
            for (id, revision) in &after.visibility_revision {
                if before.as_ref().and_then(|b| b.visibility_revision.get(id)).copied().unwrap_or(0) != *revision {
                    updates.visible.insert(id.clone(), after.visible.get(id).copied().unwrap_or(true));
                }
            }
        }
        // A hook is observational: it adopts no form, sketch exit, camera move or sheet.
        let mut result = result;
        result.forms.clear();
        result.form_validation = None;
        result.sketch_exits.clear();
        result.view = None;
        result.drawing_steps.clear();
        Ok((result, updates))
    })();
    result.map_err(messages::named_fixed_budget(&name, requested_limits))
}

/// Apply the panel changes a workspace hook made, to the live session. Only the plugin's own
/// panels change, and only when the package is the one the hook ran against.
pub fn adopt_panel_updates(session: &mut Session, updates: PanelUpdates) {
    let Some(package) = session.plugin_state.panels.get_mut(&updates.plugin).filter(|package| package.approval == updates.approval) else { return };
    for (id, data) in updates.data {
        if let Some(slot) = package.data.get_mut(&id) {
            *slot = data;
        }
    }
    for (id, visible) in updates.visible {
        if let Some(revision) = package.visibility_revision.get_mut(&id) {
            *revision = revision.saturating_add(1);
            package.visible.insert(id, visible);
        }
    }
}

/// The most fuel a design listener or workspace hook runs on, whatever it asks for or Max plugin
/// fuel allows.
pub(crate) const FIXED_ENTRY_FUEL: u64 = 1_000_000;

fn workspace_hook_limits(requested: &Limits, ceilings: HostLimits) -> Limits {
    Limits {
        fuel: requested.fuel.min(FIXED_ENTRY_FUEL).min(ceilings.max_fuel),
        memory_mib: requested.memory_mib.min(32).min(ceilings.max_memory_mib),
        deadline_ms: requested.deadline_ms.min(ui::WORKSPACE_HOOK_DEADLINE_MS),
        host_calls: requested.host_calls.min(ceilings.max_host_calls),
        stack_kib: requested.stack_kib.map(|kib| kib.min(256)),
    }
}

fn run_package(
    session: &mut Session,
    mut package: Package,
    entry: &str,
    params: &serde_json::Value,
    ui_event: Option<&ui::UiEvent>,
    read_only: bool,
) -> Result<crate::schema::plugin::RunResult> {
    let consent = session.plugin_state.user.dialog_folders.take();
    session.plugin_state.refresh_stored();
    if session.disabled_plugins.contains(&package.manifest.id) {
        return Err(error("plugin is disabled"));
    }
    if let Some(grants) = session.plugin_state.grants.get(&package.manifest.id)
        && grants.package_hash.as_deref() != Some(package.approval.as_str())
    {
        return Err(HostError::PermissionDenied {
            permission: "stored plugin grants need re-approval for this manifest and component; install and review again".into(),
        }
        .into());
    }
    apply_command_snapshot(session, &mut package)?;
    let rt = package.manifest.runtime.as_ref().ok_or_else(|| error("no executable runtime"))?;
    host_limits_for(session, &package.manifest.id, &package.approval).check(&rt.limits)?;
    let declared = declared_entry(rt, entry)?;
    let fields = craft_plugin::directory_read_fields(&declared.input_schema)?;
    let prepared = if declared.dialog_hook {
        let protected = params.as_object().map(|v| v.keys().cloned().collect()).unwrap_or_default();
        let update = update_dialog(session, &package, entry, params, &protected, true)?;
        if let Some(warning) = &update.warning {
            session.echo(warning);
        }
        Some(craft_plugin::prepare_input(&declared.input_schema, &update.values)?)
    } else if conditions::has_conditions(&declared.input_schema) || !fields.is_empty() {
        Some(craft_plugin::prepare_input(&declared.input_schema, params)?)
    } else {
        None
    };
    let params = prepared.as_ref().unwrap_or(params);
    let input_folders = folders::for_entry(session, &package, entry, params, consent.as_ref())?;
    #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        // What this call may reach: the groups both the manifest asks for and the user granted,
        // and for `file` commands the granted folders the manifest may both read and write.
        let mut grants = session.plugin_state.grants.get(&package.manifest.id).cloned().unwrap_or_default();
        if read_only {
            // After the last grant-store refresh, so nothing can restore write access.
            for folder in &mut grants.folders {
                folder.write = false;
            }
        }
        let groups: BTreeSet<String> = if session.plugin_state.listener_design.is_some() {
            BTreeSet::new()
        } else {
            rt.permissions.command_groups.intersection(&grants.command_groups).cloned().collect()
        };
        let mut scratch = session.scratch();
        initialise_grant_view(&mut scratch, session, &package.manifest);
        panels::register_package(&mut scratch, &package)?;
        scratch.plugin_state.workspace_hook = read_only;
        scratch.plugin_state.undo_caller =
            package.manifest.granted_capabilities().iter().any(|c| c.starts_with("undo-own@")).then(|| package.manifest.id.clone());
        scratch.plugin_state.undo_requested = false;
        // Settings a run saves beside its own undo wait until the undo is sure.
        let publish_here = scratch.plugin_state.undo_caller.is_some() && !session.plugin_state.user.defer_user_settings;
        if publish_here {
            scratch.plugin_state.defer_user_settings();
        }
        scratch.plugin_state.file_grants = grants.folders;
        scratch.plugin_state.user.user_storage_caller =
            package.manifest.granted_capabilities().iter().any(|c| c.starts_with("user-storage@")).then(|| package.manifest.id.clone());
        // Only `doc.info` reads it, and only with `doc`: skip the dirty check for every other run.
        scratch.plugin_state.caller_design = groups.contains("doc").then(|| session.doc_info());
        scratch.plugin_state.storage_caller = storage_caller(&package.manifest, rt);
        let host = SolidCraftHost {
            session: scratch,
            input_folders,
            transaction: None,
            sketch_exits: Vec::new(),
            view: None,
            drawing_steps: Vec::new(),
            groups,
            file_folders: Vec::new(),
            file_read_folders: Vec::new(),
            evaluation: None,
            forms: Vec::new(),
            form_source: Some((package.manifest.id.clone(), rt.entries.clone())),
            messages: Vec::new(),
            usage: None,
            user_data: None,
        };
        let approved = host.granted_folders();
        let file_read_folders = approved_file_folders(&approved, &rt.permissions.files, false);
        let file_folders = approved_file_folders(&approved, &rt.permissions.files, true);
        let host = SolidCraftHost { file_folders, file_read_folders, ..host };
        let event = panels::event_for(&package.manifest, entry, ui_event)?;
        let (mut host, result) = match event {
            Some(event) => craft_plugin_wasm::run_ui_event(host, &package.manifest, &package.component, entry, params, &event),
            None => craft_plugin_wasm::run(host, &package.manifest, &package.component, entry, params),
        };
        // Keep what the plugin logged before it failed: after a panic it is all its author gets.
        let value = match result {
            Ok(value) => value,
            Err(error) => return Err(messages::with_log(error, host.messages)),
        };
        let undoes = host.session.plugin_state.undo_requested;
        if undoes {
            if changed_by(session, &host.session) {
                return Err(undo_refused("Undo own step must run without other edits."));
            }
            if session.plugin_state.defer_own_undo {
                if session.plugin_state.pending_own_undo.is_some() {
                    return Err(undo_refused("Only one own undo may be requested per run."));
                }
            } else {
                check_own_undo(session, &package.manifest.id)?;
            }
        }
        if publish_here {
            host.session.plugin_state.publish_user_settings()?;
        }
        session.plugin_state.user.pending_user_settings = host.session.plugin_state.user.pending_user_settings.clone();
        if undoes {
            if session.plugin_state.defer_own_undo {
                session.plugin_state.pending_own_undo = Some(package.manifest.id.clone());
            } else {
                undo_own(session, &package.manifest.id)?;
                session.plugin_state.own_undo_applied = true;
            }
            session.plugin_state.panels.clone_from(&host.session.plugin_state.panels);
        } else {
            accept_plugin_session(session, host.session)?;
            session.plugin_state.step_owner = Some(package.manifest.id.clone());
        }
        // The enclosing invocation owns its caller and request; nested runs must leave them intact.
        Ok(crate::schema::plugin::RunResult {
            result: value,
            forms: host.forms,
            form_validation: None,
            sketch_exits: host.sketch_exits,
            view: host.view,
            drawing_steps: host.drawing_steps,
            param_warnings: vec![],
            messages: host.messages,
            usage: host.usage,
        })
    }
    #[cfg(not(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    {
        let _ = (params, input_folders, ui_event, read_only);
        Err(error("plugin execution requires an x86-64 or AArch64 native build with the plugins feature"))
    }
}

pub mod check;
mod events;
mod export;
pub(crate) use events::merge_panel_timers;
pub use events::{
    LinkChange, TimerRun, advance_panel_timers, design_changed, design_notifications, panel_shown, prune_panel_timers, settle_panel_timers,
    timer_notifications, view_notifications,
};
pub(crate) use events::{record_changed_link_reads, record_link_change, record_link_reads};
pub mod folders;
mod form;
pub mod github;
#[cfg(not(target_arch = "wasm32"))]
pub mod github_http;
pub mod grant_store;
pub use form::form_errors;
mod import;
pub mod import_consent;
pub mod install;
pub mod messages;
#[cfg(not(target_arch = "wasm32"))]
mod package;
mod panels;
pub use panels::{PanelPackage, PanelSnapshot, check_retained_data, sync_panels};
pub mod run_failures;
pub mod storage;
pub mod user_storage;
#[cfg(not(target_arch = "wasm32"))]
pub use package::{remove, store_grants, validate_grants};

pub use export::{describe as describe_exporters, export_file, exporter_for, exporters};
pub use import::{
    FormatSlot, ImportDialog, ImportedBytes, Importer, ImporterStatus, describe as describe_importers, file_facts, format_slots, import_design_bytes,
    import_dialog, import_file, importer_for, importer_status, importers, open_filters,
};
pub use messages::PluginFailure;
#[cfg(test)]
mod tests;
mod tools;
pub use tools::{explain_importer, explain_named, missing_grant, structured_error as structured_tool_error, tools};

/// The application adapter owns a scratch transaction. Wasmtime sees only PluginHost.
pub struct SolidCraftHost {
    pub session: Session,
    input_folders: Vec<FileGrant>,
    transaction: Option<Session>,
    sketch_exits: Vec<Option<u64>>,
    /// The last view command in this run. Cleared on rollback, like `sketch_exits`.
    /// `accept_computed` does not copy `session.camera`, so the window applies this beside that.
    view: Option<crate::schema::plugin::PluginView>,
    /// The drawing commands in this run that change which sheets the window shows, in call
    /// order. Cleared on rollback, like `sketch_exits`.
    drawing_steps: Vec<crate::schema::plugin::PluginDrawingStep>,
    /// Granted sensitive command groups, for this call's manifest.
    groups: BTreeSet<String>,
    /// The file scope of a granted `file` command; every other command has none.
    file_folders: Vec<PathBuf>,
    /// Approved folders used only by known read-only input commands.
    file_read_folders: Vec<PathBuf>,
    /// An importer's own design, opened to check it (`evaluate@0.1`), apart from every open design,
    /// and whether it is still open: a closed one is kept for its evaluation cache alone.
    evaluation: Option<(Box<Session>, bool)>,
    forms: Vec<crate::schema::plugin::FormRequest>,
    form_source: Option<(String, Vec<Entry>)>,
    messages: Vec<crate::schema::plugin::PluginMessage>,
    /// What the finished entry used of its budgets, for the run's reply.
    usage: Option<craft_plugin::RunUsage>,
    /// User settings staged for this call; never copied into a document or undo snapshot.
    user_data: Option<user_storage::Pending>,
}

impl SolidCraftHost {
    fn user_storage_identity(&self) -> craft_plugin::Result<(PathBuf, String)> {
        let id =
            self.session.plugin_state.user.user_storage_caller.clone().filter(|id| valid_id(id)).ok_or_else(|| HostError::PermissionDenied {
                permission: "user-storage: only the plugin's own entries may access its data".into(),
            })?;
        let settings = self
            .session
            .plugin_state
            .user_settings_dir()
            .ok_or_else(|| HostError::PermissionDenied { permission: "user-storage: no user settings folder is available".into() })?;
        Ok((settings, id))
    }
    fn user_data(&mut self) -> craft_plugin::Result<&mut user_storage::Pending> {
        if self.transaction.is_none() {
            return Err(HostError::PermissionDenied { permission: "user-storage: no active plugin run".into() });
        }
        let (settings, id) = self.user_storage_identity()?;
        if self.user_data.is_none() {
            self.user_data = Some(match self.session.plugin_state.user.pending_user_settings.get(&id) {
                Some((folder, pending)) if folder == &settings => pending.clone(),
                _ => user_storage::Pending::load(&settings, &id)?,
            });
        }
        self.user_data.as_mut().ok_or_else(|| HostError::InvalidInput { field: "user-storage".into(), reason: "no active data".into() })
    }

    /// Keep the last view command. `view.fit` and `view.home` frame in the window.
    /// `view.navigate` does not store a camera; its reply is what the navigator applies.
    /// Any other command that changes `session.camera` keeps that camera.
    fn note_view(&mut self, name: &str, reply: &Value, before: Option<solidcraft_viewport::Camera>, after: Option<solidcraft_viewport::Camera>) {
        if matches!(name, "view.fit" | "view.home") {
            self.view = Some(if name == "view.home" { crate::schema::plugin::PluginView::Home } else { crate::schema::plugin::PluginView::Fit });
        } else if name == "view.navigate" {
            self.view = Some(crate::schema::plugin::PluginView::Navigate { reply: reply.clone() });
        } else if after != before
            && let Ok(camera) = serde_json::to_value(after)
        {
            self.view = Some(crate::schema::plugin::PluginView::Camera { camera });
        }
    }
}

/// A storage call's error as the plugin gets it: the host's own (a permission, a limit) as it is,
/// a bad name or range as invalid input it can act on, anything else as the call failing.
fn storage_error(call: &str, error: crate::EngineError) -> HostError {
    if let Some(host) = error.host_error() {
        return host.clone();
    }
    match error {
        crate::EngineError::BadParams { .. } => HostError::InvalidInput { field: call.into(), reason: error.to_string() },
        error => HostError::CommandFailed { command: call.into(), reason: error.to_string() },
    }
}

/// A command's error as the plugin that ran it gets it (#25682). A refusal of the plugin's
/// authority (the app's command check, a path outside its folders) is `permission_denied` and
/// cancellation is `cancelled`: both end the run. Anything else is the command's own answer,
/// `command_failed`: the command left the design as it was, and the plugin may go on.
fn command_error(command: &str, error: EngineError, refused_path: bool) -> HostError {
    // A refusal the host already typed (another plugin's data it may not read) stays as it is.
    if let Some(host) = error.host_error().filter(|host| !matches!(host, HostError::CommandFailed { .. })) {
        return host.clone();
    }
    match error {
        EngineError::Refused { reason, .. } => HostError::PermissionDenied { permission: format!("command {command}: {reason}") },
        EngineError::Cancelled(_) => HostError::Cancelled,
        error if refused_path => HostError::PermissionDenied { permission: format!("command {command}: {error}") },
        error => HostError::CommandFailed { command: command.into(), reason: error.to_string() },
    }
}

/// The commands an importer may run on its own design to check it: they read the model, and
/// `timeline.roll_to` moves only that private session's marker.
pub const EVALUATE_COMMANDS: &[&str] = &["document.inspect", "inspect.measure", "model.edges", "model.faces", "timeline.roll_to"];
impl PluginHost for SolidCraftHost {
    fn own_grants(&mut self) -> craft_plugin::Result<Value> {
        self.session
            .plugin_state
            .ui_caller
            .as_ref()
            .and(self.session.plugin_state.user.own_grants.clone())
            .ok_or_else(|| HostError::PermissionDenied { permission: "grant query requires a running plugin".into() })
    }

    fn schedule_timer(&mut self, ms: u64, entry: &str, repeating: bool) -> craft_plugin::Result<()> {
        let entries = self.form_source.as_ref().map(|(_, entries)| entries.as_slice()).unwrap_or_default();
        if !entries.iter().any(|e| e.name == entry && e.effect == Effect::Read) {
            return Err(HostError::InvalidInput { field: "timer.entry".into(), reason: "timers need a declared read entry".into() });
        }
        let session =
            self.transaction.as_mut().ok_or_else(|| HostError::PermissionDenied { permission: "timer outside a panel invocation".into() })?;
        events::register_timer(session, ms, entry, repeating)
    }

    fn cancel_timer(&mut self, entry: &str) -> craft_plugin::Result<()> {
        let session =
            self.transaction.as_mut().ok_or_else(|| HostError::PermissionDenied { permission: "timer outside a panel invocation".into() })?;
        events::cancel_timer(session, entry)
    }

    fn importer_stage(&mut self, plugin: &str, preparing: bool) {
        solidcraft_doc::progress::importer_stage(Some((plugin, preparing)));
    }

    fn open_form(&mut self, entry: &str, params: &Value) -> craft_plugin::Result<()> {
        self.request_form(entry, params)
    }
    fn user_storage_get(&mut self, key: &str) -> craft_plugin::Result<Option<Value>> {
        craft_plugin::check_user_storage_key(key)?;
        Ok(self.user_data()?.get(key))
    }
    fn user_storage_set(&mut self, key: &str, value: &Value) -> craft_plugin::Result<()> {
        craft_plugin::check_user_storage_key(key)?;
        self.user_data()?.set(key, value)
    }
    fn user_storage_remove(&mut self, key: &str) -> craft_plugin::Result<bool> {
        craft_plugin::check_user_storage_key(key)?;
        Ok(self.user_data()?.remove(key))
    }
    fn user_storage_list(&mut self) -> craft_plugin::Result<Vec<String>> {
        Ok(self.user_data()?.list())
    }

    fn design_token(&self) -> craft_plugin::Result<Option<DesignToken>> {
        match &self.session.plugin_state.listener_design {
            Some(design) => Ok(design.clone()),
            None => Ok(Some(self.transaction.as_ref().unwrap_or(&self.session).design_token())),
        }
    }
    fn evaluate_open(&mut self, design: &[u8]) -> craft_plugin::Result<()> {
        let doc = solidcraft_io::read_design(design)
            .map_err(|e| HostError::InvalidInput { field: "design".into(), reason: format!("SolidCraft can't read this design: {e}") })?;
        let validation = self.session.validation();
        // No file reaches this session: not a font, not a linked design.
        // The design checked before this one stays until now for its evaluation cache: an importer
        // trying one design after another mostly changes the last features only.
        let before = self.evaluation.take();
        let opened = solidcraft_io::vfs::scoped(Some(Default::default()), || match &before {
            Some((before, _)) => Session::opened_sharing_cache(doc, validation, &before.model).located_with(None, None),
            None => Session::opened_at_validating(doc, None, None, validation),
        });
        self.evaluation = Some((Box::new(opened), true));
        Ok(())
    }
    fn evaluate_run(&mut self, command: &str, args: &Value) -> craft_plugin::Result<Value> {
        if !EVALUATE_COMMANDS.contains(&command) {
            return Err(HostError::PermissionDenied { permission: format!("evaluate: {command} is not one of {}", EVALUATE_COMMANDS.join(", ")) });
        }
        let s = self
            .evaluation
            .as_mut()
            .and_then(|(s, open)| open.then_some(s))
            .ok_or_else(|| HostError::InvalidInput { field: "evaluate".into(), reason: "no design is open".into() })?;
        Ok(solidcraft_io::vfs::scoped(Some(Default::default()), || {
            let _frame = crate::frames::host_call();
            s.execute(command, args)
        })
        .unwrap_or_else(|e| json!({"error": e.to_string()})))
    }
    fn evaluate_close(&mut self) {
        if let Some((_, open)) = &mut self.evaluation {
            *open = false;
        }
    }
    fn storage_put_blob(&mut self, name: &str, data: &[u8], cache: bool, append: bool) -> craft_plugin::Result<u64> {
        let s = self
            .transaction
            .as_mut()
            .ok_or_else(|| HostError::CommandFailed { command: "storage.put-blob".into(), reason: "no active transaction".into() })?;
        storage::write_blob(s, name, data, cache, append).map_err(|e| storage_error("storage.put-blob", e))
    }
    fn storage_get_blob(&mut self, plugin: Option<&str>, name: &str, offset: u64, len: u32) -> craft_plugin::Result<Vec<u8>> {
        let s = self.transaction.as_ref().unwrap_or(&self.session);
        storage::read_blob(s, plugin, name, offset, len).map(|read| read.data).map_err(|e| storage_error("storage.get-blob", e))
    }
    fn storage_get_document(&mut self, plugin: Option<&str>, offset: u64, len: u32) -> craft_plugin::Result<Vec<u8>> {
        let s = self.transaction.as_ref().unwrap_or(&self.session);
        storage::read_document(s, plugin, offset, len).map(|(data, _)| data).map_err(|e| storage_error("storage.get-document", e))
    }
    fn command_catalog(&self) -> Vec<CommandSchema> {
        crate::command_specs()
            .iter()
            .filter(|c| c.planned.is_none())
            .map(|c| CommandSchema {
                name: c.id.into(),
                input_schema: c.contract.map(|c| c.input_schema().to_value()).unwrap_or_else(|| json!({"type":"object"})),
                output_schema: c.output.map(|f| crate::schema::published_output_schema(c.id, f)).unwrap_or(json!({})),
                effect: c.effect,
                group: command_group(c.id).map(String::from),
            })
            .collect()
    }
    fn run_command(&mut self, name: &str, params: &Value) -> craft_plugin::Result<Value> {
        // Directory browsing (`file.list`) and folder creation (`create_folders: true`) stay outside
        // the plugin host, including workspace hooks, whatever folder grants the plugin holds.
        if name.trim().eq_ignore_ascii_case("file.list") {
            return Err(HostError::PermissionDenied { permission: format!("command {name} is not granted") });
        }
        if params.get("create_folders").and_then(Value::as_bool) == Some(true) {
            return Err(HostError::PermissionDenied { permission: format!("command {name} cannot create folders from a plugin") });
        }
        // A deviation sweep starts its own parallel work, outside the guest's fuel/deadline.
        // It remains a read command for explicit invocations, but never starts from a listener.
        if self.session.plugin_state.listener_design.is_some() && name == "pointcloud.deviation" {
            return Err(HostError::PermissionDenied { permission: format!("work command {name} from read entry") });
        }
        let group = command_group_for(name, params);
        if self.session.plugin_state.listener_design.is_some()
            && (group.is_some()
                || name.starts_with("render.")
                || name.starts_with("jobs.")
                || catalog_command(name).is_none_or(|command| command.effect != Effect::Read))
        {
            return Err(HostError::PermissionDenied { permission: format!("edit command {name} from read entry") });
        }
        // A workspace hook may not reach files: only the input readers, which are confined to
        // read-only folders, and no other grouped command, whatever its declared effect.
        if self.session.plugin_state.workspace_hook && group.is_some_and(|group| !(matches!(group, "file" | "doc") && input_only_command(name))) {
            return Err(HostError::PermissionDenied { permission: format!("command {name} from a workspace hook") });
        }
        if let Some(caller) = &self.session.plugin_state.ui_caller
            && self.session.plugin_state.grants.get(caller).and_then(|g| g.commands.as_ref()).is_some_and(|commands| !commands.contains(name))
        {
            return Err(HostError::PermissionDenied { permission: format!("command {name} is not in the approved command snapshot") });
        }
        if catalog_command(name).is_none() {
            return Err(HostError::PermissionDenied { permission: format!("command {name} is not granted") });
        }
        if let Some(group) = group
            && !self.groups.contains(group)
        {
            return Err(HostError::PermissionDenied { permission: format!("command {name} needs the `{group}` permission, which is not granted") });
        }
        // Read-only grants apply only to known input readers. File writers retain their
        // previous read-and-write scope; unknown commands default to that stricter scope.
        let (scope, granted_params) = match group {
            Some("file" | "doc") => {
                let folders = if input_only_command(name) { &self.file_read_folders } else { &self.file_folders };
                // `grant:<name>/…` names a file in one of these folders by its grant's name.
                let named: Vec<(&str, &Path)> = self
                    .session
                    .plugin_state
                    .file_grants
                    .iter()
                    .filter(|g| folders.contains(&g.folder))
                    .map(|g| (g.name.as_str(), g.folder.as_path()))
                    .collect();
                let resolved = resolve_grant_paths(params, &named).map_err(|e| HostError::PermissionDenied { permission: e.to_string() })?;
                // An input reader reaches folders granted for reading only, but never writes in
                // them, whatever its parameters ask (a STEP insert's `split_to_files`): every file
                // write, new folder and removal there is refused by the scope itself.
                let (written, read): (Vec<PathBuf>, Vec<PathBuf>) = folders.iter().cloned().partition(|f| self.file_folders.contains(f));
                // A person picked these folders: one that a link has taken to a network share since is left out.
                let own = solidcraft_io::vfs::PathScope::of_agent([], written).and_read_only(read).without_hidden();
                let scope = match solidcraft_io::vfs::current_scope() {
                    Some(caller) => own.intersect(&caller),
                    None => own.for_plugin(),
                };
                (scope, Some(resolved))
            }
            _ => (Default::default(), None),
        };
        // A file or design command may bring in links, and the folders of each are remembered.
        let brings_links = matches!(group, Some("file" | "doc"));
        if brings_links && link_scopes_full() {
            return Err(HostError::PermissionDenied { permission: format!("command {name}: plugins brought in too many linked designs") });
        }
        let params = granted_params.as_ref().unwrap_or(params);
        let s = self.transaction.as_mut().ok_or_else(|| HostError::CommandFailed { command: name.into(), reason: "no active transaction".into() })?;
        let finish_sequence = s.sketch_finish_sequence;
        let camera_before = s.camera;
        let before = s.doc.clone();
        // Even implicit font and linked-design reads have no authority from a command grant.
        let ui_caller = s.plugin_state.ui_caller.clone();
        let own_grants = s.plugin_state.user.own_grants.clone();
        let link_scope = scope.clone();
        let refused_paths = solidcraft_io::vfs::refused_paths();
        let reply = solidcraft_io::vfs::scoped(Some(scope), || {
            let _frame = crate::frames::host_call();
            s.execute(name, params)
        });
        // Replacing the design clears ambient callers. This component still owns its
        // active transaction and may populate its panels for the newly opened design.
        s.plugin_state.ui_caller = ui_caller;
        s.plugin_state.user.own_grants = own_grants;
        let refused_path = solidcraft_io::vfs::refused_paths() != refused_paths;
        if reply.is_err() {
            // A failed command restores the session as it was once its edit started. A sketch
            // closed by that start (`sketch.edit` closes the open one first) stays closed; one the
            // command closed itself is open again, so that exit is dropped.
            let open = s.active_sketch;
            s.sketch_finish_events
                .retain(|event| event.sequence <= finish_sequence || event.domain != crate::SketchDomain::Model || Some(event.sketch) != open);
        }
        // The plugin goes on after a command's own error, so the exits stay with the run.
        for event in s.sketch_finish_events.iter().filter(|event| event.sequence > finish_sequence && event.domain == crate::SketchDomain::Model) {
            self.sketch_exits.push(Some(event.sketch));
        }
        let reply = reply.map_err(|e| command_error(name, e, refused_path))?;
        // A linked design the plugin brought in (any link its file or design command added or
        // pointed elsewhere, those of a design it opened too) is read again later, by the app,
        // within the folders the plugin could read then (`link_read_scope`).
        if brings_links {
            for (c, link) in &s.doc.links {
                if before.links.get(c).is_none_or(|was| was.path != link.path) {
                    remember_link_scope(&link.path, link_scope.clone());
                }
            }
        }
        let camera_after = s.camera;
        if matches!(name, "sketch.finish" | "sketch.cancel") {
            self.sketch_exits.push(reply.get("sketch").and_then(Value::as_u64));
        }
        // The window shows the sheet a drawing command opens, as it does for the command sent to
        // it directly (#35874); the run's reply carries the ids there. A plugin run this one
        // called passes its own on.
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
        let step =
            |drawing: Option<String>, sheet: Option<String>| crate::schema::plugin::PluginDrawingStep { command: name.to_owned(), drawing, sheet };
        match name {
            "drawing.open" | "drawing.create" => {
                self.drawing_steps.push(step(text(reply.get("id")), text(reply.pointer("/sheets/0/id"))));
            }
            "drawing.sheet.add" => self.drawing_steps.push(step(s.open_drawing.map(crate::doc::ids::encode), text(reply.get("sheet")))),
            "drawing.close" => self.drawing_steps.push(step(text(reply.get("closed")), None)),
            "plugin.run" => {
                if let Some(inner) =
                    reply.get("drawing_steps").cloned().and_then(|v| serde_json::from_value::<Vec<crate::schema::plugin::PluginDrawingStep>>(v).ok())
                {
                    self.drawing_steps.extend(inner);
                }
            }
            _ => {}
        }
        self.note_view(name, &reply, camera_before, camera_after);
        Ok(reply)
    }
    fn begin_transaction(&mut self) -> craft_plugin::Result<()> {
        if self.transaction.is_some() {
            return Err(HostError::InvalidInput { field: "transaction".into(), reason: "already active".into() });
        }
        self.user_data = None;
        self.transaction = Some(self.session.scratch());
        Ok(())
    }
    fn commit_transaction(&mut self) -> craft_plugin::Result<()> {
        let Some(computed) = &self.transaction else {
            return Err(HostError::InvalidInput { field: "transaction".into(), reason: "not active".into() });
        };
        // A feature that fails is in the command's reply, as from a script, so the plugin can
        // delete or change it (#24815); the run may not leave one behind.
        if let Some(failed) = newly_failing(&self.session, computed) {
            let reason = format!("feature `{}` fails: {}", failed.name, failed.error.as_deref().unwrap_or_default());
            return Err(HostError::CommandFailed { command: "plugin.run".into(), reason });
        }
        // What the outer session had staged before this run; anything the transaction holds beyond
        // it was staged by a nested import (`doc.open`) and must survive the commit.
        let base = self.session.plugin_state.user.pending_user_settings.clone();
        let mut keep_for_publication = false;
        if let Some(data) = &self.user_data {
            let (settings, id) = self.user_storage_identity()?;
            if self.session.plugin_state.user.defer_user_settings {
                self.session.plugin_state.user.pending_user_settings.insert(id, (settings, data.clone()));
            } else {
                // A stale record refuses the run now; the write waits for `publish_committed`, which
                // runs only after the approved files are in place.
                data.check(&settings, &id)?;
                keep_for_publication = true;
            }
        }
        if !keep_for_publication {
            self.user_data = None;
        }
        let mut computed =
            self.transaction.take().ok_or_else(|| HostError::InvalidInput { field: "transaction".into(), reason: "not active".into() })?;
        // Merge, never replace: the transaction's own staged entries (a nested import's) join the
        // outer session's. An id staged by both is resolved in favour of the later, inner (nested)
        // stage; an inner entry identical to what it started from is not a stage and never wins.
        let inner = std::mem::take(&mut computed.plugin_state.user.pending_user_settings);
        let mut merged = self.session.plugin_state.user.pending_user_settings.clone();
        for (id, entry) in inner {
            // A clean inner record (a nested read) never replaces the outer's unpublished write.
            let outer_write = merged.get(&id).is_some_and(|(_, outer)| outer.is_dirty());
            if base.get(&id) != Some(&entry) && (entry.1.is_dirty() || !outer_write) {
                merged.insert(id, entry);
            }
        }
        self.session.plugin_state.user.pending_user_settings = merged.clone();
        computed.plugin_state.user.pending_user_settings = merged;
        self.session.plugin_state.undo_requested = computed.plugin_state.undo_requested;
        computed.undo.clear();
        computed.redo.clear();
        // Session::execute(plugin.run) owns the one outer undo step.
        accept_plugin_session(&mut self.session, computed)
            .map_err(|error| HostError::InvalidInput { field: "transaction".into(), reason: error.to_string() })
    }
    fn publish_committed(&mut self) -> craft_plugin::Result<()> {
        if let Some(data) = self.user_data.take() {
            let (settings, id) = self.user_storage_identity()?;
            data.publish(&settings, &id)?;
        }
        Ok(())
    }
    fn discard_committed(&mut self) {
        self.user_data = None;
    }
    fn rollback_transaction(&mut self) -> craft_plugin::Result<()> {
        self.transaction = None;
        self.user_data = None;
        self.sketch_exits.clear();
        self.drawing_steps.clear();
        self.forms.clear();
        self.view = None;
        Ok(())
    }
    fn ui_set_data(&mut self, panel: &str, updates: &[ui::Datum]) -> craft_plugin::Result<()> {
        panels::set_data(self.transaction.as_mut(), panel, updates)
    }
    fn ui_clear_data(&mut self, panel: &str) -> craft_plugin::Result<()> {
        if self.session.plugin_state.listener_design.is_some() {
            return Err(HostError::PermissionDenied { permission: "ui.clear-data from listener".into() });
        }
        panels::clear_data(self.transaction.as_mut(), panel)
    }
    fn ui_show_panel(&mut self, panel: &str, visible: bool) -> craft_plugin::Result<()> {
        if self.session.plugin_state.listener_design.is_some() {
            return Err(HostError::PermissionDenied { permission: "ui.show-panel from listener".into() });
        }
        panels::show_panel(self.transaction.as_mut(), panel, visible)
    }
    fn granted_command_groups(&self) -> BTreeSet<String> {
        self.groups.clone()
    }
    fn request_import_folder(&mut self) -> craft_plugin::Result<bool> {
        match self.session.plugin_state.user.import_prompt.as_ref() {
            Some(prompt) => prompt.ask(),
            None => Ok(false),
        }
    }
    fn hidden_beside_import(&self, folder: &Path, relative: &Path) -> bool {
        solidcraft_io::vfs::hidden_beneath(folder, relative)
    }
    fn granted_input_folders(&self) -> Vec<FileGrant> {
        self.input_folders.clone()
    }
    fn granted_folders(&self) -> Vec<FileGrant> {
        let scope = solidcraft_io::vfs::current_scope();
        self.session
            .plugin_state
            .file_grants
            .iter()
            .filter(|g| scope.as_ref().is_none_or(|s| s.check(&g.folder.to_string_lossy()).is_ok()))
            .cloned()
            .collect()
    }
    fn authorize_file_path(&self, path: &Path, write: bool) -> craft_plugin::Result<()> {
        if let Some(scope) = solidcraft_io::vfs::current_scope() {
            // A write may make folders that do not exist yet (`write-file`): its nearest existing
            // ancestor must be in scope, as with `check_new`. A read needs the whole path to exist.
            let allowed = if write { scope.check_new(&path.to_string_lossy()) } else { scope.check(&path.to_string_lossy()) };
            return allowed.map_err(|e| HostError::PermissionDenied { permission: e.to_string() });
        }
        grant_covers(&self.session.plugin_state.file_grants, path, write)
    }
    fn authorize_input_file_path(&self, path: &Path) -> craft_plugin::Result<()> {
        if cfg!(windows)
            && let Some(reason) = solidcraft_io::vfs::windows_refusal(&path.to_string_lossy())
        {
            return Err(HostError::PermissionDenied { permission: reason.into() });
        }
        if let Some(scope) = solidcraft_io::vfs::current_scope() {
            // The session's refusal names absolute folders and `--allow-path` roots; a plugin
            // only ever sees grant names and relative paths.
            return scope.check(&path.to_string_lossy()).map_err(|_| {
                let grant = self.input_folders.iter().find(|g| path.starts_with(&g.folder)).map_or("input", |g| g.name.as_str());
                HostError::PermissionDenied { permission: format!("folders:{grant}: not allowed in this session") }
            });
        }
        grant_covers(&self.input_folders, path, false)
    }
    fn run_usage(&mut self, usage: craft_plugin::RunUsage) {
        self.usage = Some(usage);
    }
    fn log(&mut self, message: &str) {
        self.log_level(craft_plugin::LogLevel::Info, message);
    }
    fn log_level(&mut self, level: craft_plugin::LogLevel, message: &str) {
        let clean: String = message.chars().filter(|c| !c.is_control()).collect();
        if let Some(s) = self.transaction.as_mut() {
            s.echo(format!("plugin: {clean}"));
        }
        self.messages.push(crate::schema::plugin::PluginMessage { level, message: clean });
    }
    fn progress(&mut self, fraction: f32, message: &str) {
        solidcraft_doc::progress::item(Some((message, (fraction.clamp(0., 1.) * 100.) as usize, 100)));
    }
    fn is_cancelled(&self) -> bool {
        solidcraft_doc::progress::cancelled()
    }
    #[cfg(any(test, feature = "test-support"))]
    fn time_limit_clock_stopped(&self) -> bool {
        self.session.plugin_state.time_limit_clock_stopped.0
    }
}

/// Whether `path` is covered by a folder grant, for reading or for writing.
/// A refusal is the same error [`PluginHost::authorize_file_path`] returns when no caller
/// scope is set. Unannotated directory fields do not add a grant.
pub fn require_folder_grant(grants: &[FileGrant], path: &Path) -> craft_plugin::Result<()> {
    if grant_covers(grants, path, false).is_ok() || grant_covers(grants, path, true).is_ok() { Ok(()) } else { grant_covers(grants, path, false) }
}

fn grant_covers(grants: &[FileGrant], path: &Path, write: bool) -> craft_plugin::Result<()> {
    grant_covers_or(grants, path, write, || "file path has no applicable folder grant".into())
}

/// The approved root and its ancestors are explicit, even in AppData or a hidden folder.
/// Inspect only names beneath the most specific grant for this operation.
fn grant_covers_or(grants: &[FileGrant], path: &Path, write: bool, missing: impl FnOnce() -> String) -> craft_plugin::Result<()> {
    let relative = grants
        .iter()
        .filter(|grant| if write { grant.write } else { grant.read })
        .filter_map(|grant| path.strip_prefix(&grant.folder).ok().map(|relative| (grant.folder.components().count(), relative)))
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, relative)| relative)
        .ok_or_else(|| HostError::PermissionDenied { permission: missing() })?;
    if relative.components().any(|c| solidcraft_io::vfs::hidden(c.as_os_str())) {
        return Err(HostError::PermissionDenied { permission: "hidden file path requires an explicit caller scope grant".into() });
    }
    Ok(())
}

/// Resolve an inspected entry through the same approved plugin.run transaction.
/// Unknown packages remain unknown commands; inspecting a package never approves it.
pub fn resolve_call(s: &Session, id: &str, params: &Value) -> Result<Option<Value>> {
    let Some((package, entry)) = id.split_once('.') else { return Ok(None) };
    let Some(path) = s.plugin_state.packages.get(package) else { return Ok(None) };
    if crate::find_command(id).is_some() {
        return Ok(None);
    }
    if !valid_id(entry) {
        return Err(EngineError::UnknownCommand(id.into()));
    }
    let approval =
        params.get("approval").and_then(Value::as_str).ok_or_else(|| crate::params::bad(id, "approval from plugin.inspect is required"))?;
    // A key left beside `params` would be dropped and the entry run without it, so it is refused,
    // as plugin.run refuses a key it does not have.
    const CALL_KEYS: [&str; 4] = ["approval", "params", "ui_event", "expected_design"];
    if let Some(key) = params.as_object().and_then(|call| call.keys().find(|key| !CALL_KEYS.contains(&key.as_str()))) {
        let shown: String = key.chars().take(64).collect();
        return Err(crate::params::bad(
            id,
            format!("unknown key `{shown}`: the call takes {}; the entry's inputs go in `params`", CALL_KEYS.join(", ")),
        ));
    }
    let inputs = params.get("params").cloned().unwrap_or(json!({}));
    // Preserve direct calls' input pass-through; tool callers validate their listed schema.
    // `named`: a refusal comes back in words an agent can act on (`tools::explain`).
    let mut call = json!({"path":path,"approval":approval,"entry":entry,"params":inputs,"named":true});
    if let (Some(event), Some(call)) = (params.get("ui_event"), call.as_object_mut()) {
        call.insert("ui_event".into(), event.clone());
    }
    if let Some(expected) = params.get("expected_design") {
        call["expected_design"] = expected.clone();
    }
    Ok(Some(call))
}

/// `engine.describe` of an installed, enabled plugin's entry: a command entry as the
/// `<plugin>.<entry>` command, an importer as the tool that opens its files, or an exporter as
/// the tool that writes the open design; each with the
/// schema `tools/list` gives it. Read with the app's authority, whatever the caller's folders.
pub fn describe_entry(s: &Session, id: &str) -> Result<Option<Value>> {
    tools::describe(s, id)
}

/// Why a plugin's own undo is refused, in words the window shows: any other error there reads as a
/// design that changed while the plugin ran.
pub(crate) fn undo_refused(reason: impl Into<String>) -> EngineError {
    HostError::CommandFailed { command: "plugin.undo_own".into(), reason: reason.into() }.into()
}

/// Whether [`undo_own`] may undo now. Asked before anything else of the run is kept.
pub(crate) fn check_own_undo(session: &Session, plugin: &str) -> Result<()> {
    if session.active_sketch.is_some()
        || session.active_sheet_sketch.is_some()
        || session.undo.last().is_some_and(|step| step.part != session.history_part())
    {
        return Err(undo_refused("Close the current editor before undoing a plugin step."));
    }
    if session.undo.last().and_then(|step| step.plugin_owner.as_deref()) != Some(plugin) {
        return Err(undo_refused("Cannot undo: the latest step does not belong to this plugin."));
    }
    Ok(())
}

/// Undo only the newest, authenticated entry's step, without searching older history.
pub(crate) fn undo_own(session: &mut Session, plugin: &str) -> Result<Value> {
    check_own_undo(session, plugin)?;
    session.execute("edit.undo", &json!({}))
}
