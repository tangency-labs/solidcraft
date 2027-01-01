//! SolidCraft MCP server.
//!
//! SolidCraft's tools, instructions and resources, served over JSON-RPC 2.0 on stdio by the
//! shared MCP server (`solidcraft-mcp-server`: the lifecycle, tool schemas and argument checks).
//! Tools map onto the control-channel methods (`engine.execute`, `document.inspect`,
//! `ui.render`…, see `docs/control-protocol.md`), served either by an in-process headless
//! [`Headless`] session or by a running app through its loopback control port ([`Remote`]), so a
//! person can watch the agent model. Every modelling step is an engine command; tools never open
//! dialogs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]
// The json! of the export tool's arguments is past the default of 128.
#![recursion_limit = "256"]

mod backend;
mod batch_report;
mod code_mode;
mod conjure;
mod feedback;
mod find;
#[cfg(not(target_arch = "wasm32"))]
pub mod http;
mod mesh_warnings;
mod options;
mod own_steps;
mod plugin_tools;
mod prompts;
mod resources;
mod server;
mod shared_design;
mod skill_reference;
mod step_delta;
mod step_log;
mod tools;

#[cfg(not(target_arch = "wasm32"))]
pub use backend::Auto;
pub use backend::Backend;
pub use backend::BatchCallError;
#[cfg(not(target_arch = "wasm32"))]
pub use backend::ChangeEvent;
pub use backend::DesignState;
pub use backend::DesignStructure;
pub use backend::Headless;
#[cfg(not(target_arch = "wasm32"))]
pub use backend::Remote;
#[cfg(not(target_arch = "wasm32"))]
pub use backend::SubscribeOutcome;
pub use conjure::CheckpointStore;
pub use feedback::PREFIX as FEEDBACK_PREFIX;
pub use options::ALL_TOOLS_ENV;
pub use options::ALL_TOOLS_FLAG;
pub use options::COMPACT_ENV;
pub use options::COMPACT_FLAG;
pub use options::CONJURE_FLAG;
pub use options::CONJURE_TEXT_ONLY_FLAG;
pub use options::DESIGN_FEEDBACK_FLAG;
pub use options::Options;
pub use options::STEP_MODE_ENV;
pub use options::STEP_MODE_FLAG;
pub use options::STRUCTURED_FLAG;
pub use server::MAX_RESOURCE_SUBSCRIPTIONS;
pub use server::NotificationSink;
pub use server::Server;
pub use skill_reference::skill_file;
pub use skill_reference::skills;
#[cfg(not(target_arch = "wasm32"))]
pub use solidcraft_control::client::not_loopback;
pub use solidcraft_mcp_server::PROTOCOL_VERSION;
pub use solidcraft_mcp_server::SUPPORTED_VERSIONS;
pub use solidcraft_mcp_server::requests_in_progress;
pub use solidcraft_mcp_server::servers_holding_work;
pub use solidcraft_mcp_server::stop_when_idle;
pub use step_log::STEP_LOG_ENV;
pub use step_log::STEP_LOG_FLAG;
pub use step_log::StepLog;
pub use tools::ASSISTANT_TOOLS;
pub use tools::CONJURE_TOOLS;
pub use tools::CORE_TOOLS;
pub use tools::CallContext;
pub use tools::call_tool;
pub use tools::call_tool_with;
pub use tools::call_tool_with_context;
pub use tools::tool_definitions;
pub use tools::tool_definitions_with;

use std::path::PathBuf;

use solidcraft_engine::io::vfs::{self, PathScope};

/// The folders `solidcraft-cli mcp` limits its agent to when it is started with `--allow-path`
/// (without it there is no limit): the app's own recovery folder, this server's private scratch folder (screenshots), and each
/// `allowed` folder (`--allow-path`). The open design's folder joins on every call when it is a
/// safe one (`vfs::design_folder_refusal`; the server adds it), and stays for the rest of the run
/// like the folder of every design a call opens or saves (#7181). The working folder, the home
/// folder and anything above it never count by themselves, so `~/.ssh`, `~/.bashrc` and other
/// dotfiles are out of reach unless a folder holding them is allowed on purpose.
pub fn agent_scope(allowed: impl IntoIterator<Item = PathBuf>) -> PathScope {
    agent_scope_with(solidcraft_engine::recovery::default_dir(), allowed)
}

/// [`agent_scope`] with the recovery folder given (tests).
pub fn agent_scope_with(recovery: Option<PathBuf>, allowed: impl IntoIterator<Item = PathBuf>) -> PathScope {
    let allowed: Vec<PathBuf> = allowed.into_iter().collect();
    // Only a scope without any explicit `--allow-path` follows whichever design is open
    // in a bridged desktop app; naming `--allow-path` confines the session to those folders (#26031).
    let follow_open_design = allowed.is_empty();
    let (work, named) = solidcraft_engine::recovery::own_and_named(allowed);
    let own = recovery.filter(|d| std::fs::create_dir_all(d).is_ok()).into_iter().chain(scratch_dir()).chain(work);
    PathScope::of_agent(own, named).with_follow_open_design(follow_open_design)
}

static SCRATCH_DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

/// This server's own folder for screenshots it reads back and deletes (`screenshot` without a
/// `path`): a new `<temp>/solidcraft-mcp-<pid>-<n>` made when the path scope is built, or on the
/// first screenshot without a scope. Never reuse an existing folder, which could be someone
/// else's. It is private to the user on Unix. `<temp>` is spelled with long names (`vfs::temp_dir`),
/// since the scope refuses short (8.3) ones.
pub fn scratch_dir() -> Option<PathBuf> {
    SCRATCH_DIR
        .get_or_init(|| {
            use solidcraft_engine::recovery::SCRATCH_PREFIX;
            let b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            let mut b = b;
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
            let made = (0..16u32).find_map(|i| {
                let d = vfs::temp_dir().join(format!("{SCRATCH_PREFIX}{}-{:x}", std::process::id(), seed.wrapping_add(i)));
                b.create(&d).ok().map(|()| d)
            });
            if let Some(d) = &made {
                remove_at_exit(d);
            }
            made
        })
        .clone()
}

/// The scratch folder, held open until the process ends, [`cleanup_scratch_dir`] lets it go or a call
/// names it ([`let_go_if_named`]) (Windows only).
#[cfg(windows)]
static SCRATCH_HOLD: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);

/// Have Windows remove the scratch folder when this process ends, however it ends, if it is empty
/// then: a client that stops its MCP server by terminating it (as clients on Windows do) never
/// lets [`cleanup_scratch_dir`] run, and each such run left an empty folder in the temp folder.
/// The folder is held open with delete-on-close until the process ends; everyone may still read,
/// write and delete in it, but Windows refuses to rename a file into it, which is how a file is
/// saved whole (`vfs::write`): pictures go in folders inside it ([`ScratchPicture`]), and a call that
/// names the folder has it let go first ([`let_go_if_named`]). Elsewhere
/// [`cleanup_scratch_dir`] at shutdown is all there is.
#[cfg(windows)]
fn remove_at_exit(dir: &std::path::Path) {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x1 | 0x2 | 0x4;
    // A folder opens only with backup semantics; delete-on-close removes it as the last handle
    // closes, and leaves it if a file is still in it.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let held = std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ_WRITE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_DELETE_ON_CLOSE)
        .open(dir);
    if let (Ok(file), Ok(mut hold)) = (held, SCRATCH_HOLD.lock()) {
        *hold = Some(file);
    }
}

#[cfg(not(windows))]
fn remove_at_exit(_dir: &std::path::Path) {}

/// Close the handle [`remove_at_exit`] keeps, which removes the folder now if it is empty: a
/// removal asked for while it is held would only mark the folder to go when the process ends.
#[cfg(windows)]
fn let_go() {
    if let Ok(mut hold) = SCRATCH_HOLD.lock() {
        drop(hold.take());
    }
}

#[cfg(not(windows))]
fn let_go() {}

/// Let the scratch folder go when `args`, a call's arguments or a script file's steps, name it: an
/// agent may save a file straight in it, which Windows refuses while it is held ([`remove_at_exit`],
/// #42749). It stays let go for the rest of the run: [`cleanup_scratch_dir`] still removes it if it
/// is empty at shutdown, but a server that is terminated then leaves it, empty or not.
pub(crate) fn let_go_if_named(args: &serde_json::Value) {
    if let Some(Some(dir)) = SCRATCH_DIR.get()
        && is_held()
        && names_folder(args, dir)
    {
        let_go_and_keep(dir);
    }
}

#[cfg(windows)]
fn is_held() -> bool {
    SCRATCH_HOLD.lock().is_ok_and(|hold| hold.is_some())
}

#[cfg(not(windows))]
fn is_held() -> bool {
    false
}

/// Whether some text in `args` holds the name of the folder `dir`, in any case, as Windows reads it.
fn names_folder(args: &serde_json::Value, dir: &std::path::Path) -> bool {
    use serde_json::Value;
    fn holds(v: &Value, name: &str) -> bool {
        match v {
            Value::String(s) => s.to_ascii_lowercase().contains(name),
            Value::Array(a) => a.iter().any(|v| holds(v, name)),
            Value::Object(o) => o.values().any(|v| holds(v, name)),
            _ => false,
        }
    }
    dir.file_name().is_some_and(|name| holds(args, &name.to_string_lossy().to_ascii_lowercase()))
}

/// Close the handle [`remove_at_exit`] keeps, but leave the folder there. Windows removes it as the
/// handle closes only if it is empty, so a file stands in it for that moment.
#[cfg(windows)]
fn let_go_and_keep(dir: &std::path::Path) {
    let Ok(mut hold) = SCRATCH_HOLD.lock() else { return };
    if hold.is_none() {
        return;
    }
    let stands_in = dir.join("in-use");
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&stands_in) {
        Ok(file) => {
            drop(file);
            drop(hold.take());
            let _ = std::fs::remove_file(&stands_in);
        }
        // A file of that name is there already: it keeps the folder as well.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => drop(hold.take()),
        // Without one the folder would go with the handle: the call then says what Windows refused.
        Err(_) => {}
    }
}

#[cfg(not(windows))]
fn let_go_and_keep(_dir: &std::path::Path) {}

/// Best-effort cleanup at process shutdown, after all MCP activity has stopped. Only remove
/// this process's empty scratch folder: saved files, other processes' folders and the recovery
/// folder must survive. Looking up the cached path never creates a folder just to clean it up.
pub fn cleanup_scratch_dir() {
    if let Some(Some(dir)) = SCRATCH_DIR.get() {
        if let Ok(mut unsettled) = UNSETTLED.lock() {
            unsettled.clear();
        }
        let_go();
        let _ = std::fs::remove_dir(dir);
    }
}

/// A picture this server has written, reads back and deletes: a file in a new folder of its own
/// inside [`scratch_dir`], since on Windows no file can be saved in the held folder itself
/// ([`remove_at_exit`]). Both go when this is dropped, which [`ScratchPicture::done`] puts off
/// while the app may still write it.
pub(crate) struct ScratchPicture {
    folder: Option<PathBuf>,
    path: String,
}

/// Pictures whose request was still running in the app when its call returned: the app writes them
/// when it finishes, and `pending` gives that result.
static UNSETTLED: std::sync::Mutex<Vec<ScratchPicture>> = std::sync::Mutex::new(Vec::new());

impl ScratchPicture {
    /// The place for the picture `<name>.png`; `name` is used once per process. Without a scratch
    /// folder it is a file in the temporary folder.
    pub(crate) fn new(name: &str) -> Result<ScratchPicture, String> {
        let folder = scratch_dir().map(|d| d.join(name));
        if let Some(d) = &folder {
            std::fs::create_dir(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let path = folder.clone().unwrap_or_else(vfs::temp_dir).join(format!("{name}.png")).to_string_lossy().into_owned();
        Ok(ScratchPicture { folder, path })
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// The call that asked for the picture has ended, with this error if it failed. A picture whose
    /// request may still run is kept until a later one succeeds, since a call waits for the
    /// request before it, or until the server ends.
    pub(crate) fn done(self, error: Option<&str>) {
        let Ok(mut unsettled) = UNSETTLED.lock() else { return };
        match error {
            None => unsettled.clear(),
            Some(e) if e.contains(backend::STILL_RUNNING) => unsettled.push(self),
            Some(_) => {}
        }
    }
}

impl Drop for ScratchPicture {
    fn drop(&mut self) {
        let _ = vfs::remove(&self.path);
        if let Some(d) = &self.folder {
            let _ = std::fs::remove_dir(d);
        }
    }
}

#[cfg(test)]
mod tests;
