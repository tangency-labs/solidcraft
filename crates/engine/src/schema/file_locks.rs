//! Contracts and result types for the command in `cmd/file_locks.rs` that lists a folder's design
//! lock files (`.~<design>.lock`) and, when asked, removes the stale ones: `file.locks` (#24214).
//!
//! The handler reads `folder` as text and `prune_stale` as a switch, and says in its own words
//! what it refuses; a lock is judged as `solidcraft_io::design_lock::Lock::status` judges it.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::check::whole;
use super::component_link::require;
use super::types::not_blank_pattern;

/// `folder` as `cmd::file_locks::folder_arg` reads it: text with something in it, under 4096
/// bytes, and no NUL character; anything else, `null` included, is refused in the handler's words.
fn folder_required<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if !s.trim().is_empty() && s.len() < 4096 && !s.contains('\0') => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("A valid folder is required"))),
    }
}

/// `prune_stale` as `cmd::file_locks::prune_arg` reads it: true, false, or null for "not given".
fn prune_switch<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole("`prune_stale` must be true or false"))),
    }
}

fn folder_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A folder's path: text with something in it, under 4096 bytes (the schema's maxLength counts characters), and no NUL character.",
        "type": "string",
        "minLength": 1,
        "maxLength": 4095,
        "pattern": not_blank_pattern()
    })
}

/// `serde(default)` makes schemars publish `"default": null` on a key; drop it from the key the
/// schema requires.
fn drop_default(schema: &mut Schema) {
    schema.remove("default");
}

/// `folder` is required in the schema, though the type leaves a missing one to the handler, whose
/// message a caller then hears.
fn folder_is_required(schema: &mut Schema) {
    require(schema, "folder");
}

/// List the design lock files in a folder, with who holds each and whether it still does. A lock
/// is stale when the app that wrote it is gone: its process ended, its process id now belongs to
/// another program, or it was not refreshed for three minutes. With `prune_stale: true`, the
/// stale ones are deleted; a live lock, and one that can't be judged (another computer's or
/// user's), are never touched.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = folder_is_required)]
pub struct FileLocksParams {
    // Optional in the type and required in the schema (`folder_is_required`), so that the
    // handler's "A valid folder is required" is what a call without one hears.
    /// The folder to look in. Only the lock files directly in it are listed, not those of its
    /// subfolders. It must be a folder this caller may use.
    #[serde(default, deserialize_with = "folder_required")]
    #[schemars(schema_with = "folder_schema", transform = drop_default)]
    pub folder: Option<String>,
    /// Delete the stale locks the listing finds. Default: false, which changes nothing.
    #[serde(default, deserialize_with = "prune_switch")]
    pub prune_stale: Option<bool>,
}

/// What `file.locks` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct FileLocksResult {
    /// The folder that was listed, as given.
    pub folder: String,
    /// The lock files found there, by path.
    pub locks: Vec<LockEntry>,
    /// Whether more lock files were there than are listed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    /// How many stale locks were deleted; only when the call asked to (`prune_stale: true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pruned: Option<usize>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One lock file.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct LockEntry {
    /// The lock file's path.
    pub path: String,
    /// The design file it belongs to, by name (`Bracket.sc` for `.~Bracket.sc.lock`).
    pub design: String,
    /// `live`: held by this app, or by a process seen running on this computer. `stale`: left
    /// behind, `reason` says why. `unknown`: fresh, but its owner can't be looked up from here (see
    /// `note`), so it counts as held and is never deleted.
    pub status: String,
    /// For a stale lock, why: `expired` (not refreshed for too long), `dead_process` (its process
    /// is no longer running) or `recycled_pid` (its process id now belongs to another program).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// For a lock whose status is unknown, why it can't be judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who wrote the lock; absent when the file is not a readable lock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<LockOwner>,
    /// True when this call deleted the lock (`prune_stale: true`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub pruned: bool,
    /// Why a stale lock could not be deleted, when it could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prune_error: Option<String>,
}

/// What a lock file says about the app that wrote it.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct LockOwner {
    /// The computer's name.
    pub host: String,
    /// The user's name.
    pub user: String,
    /// The SolidCraft version.
    pub app: String,
    /// The process id.
    pub pid: u32,
    /// The program's name (`solidcraft.exe`); absent in a lock an older version wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
    /// When the process started (Unix seconds); absent in a lock an older version wrote, or where
    /// the system does not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    /// When the design was opened (Unix seconds).
    pub opened: u64,
    /// When the lock was last written (Unix seconds).
    pub refreshed: u64,
}
