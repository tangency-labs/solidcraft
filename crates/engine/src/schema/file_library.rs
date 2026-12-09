//! Contracts and result types for the saved-design file commands in `cmd/file_library.rs`:
//! `file.copy`, `file.move` and `file.trash`.
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it and fails with the handler's message. Whether the file exists, keeps a design
//! extension, or belongs to a design that is open stays the handler's to check. A key the handler
//! refuses when it is left out (`path`, `destination`) is optional in the type and required in
//! the schema, so that the handler's message, not the check's "is required", is what a caller
//! sees.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::component_link::require;
use super::types::not_blank_pattern;

/// A design file's path as `cmd::file_library::arg` reads it: text with something in it, under
/// 4096 bytes, and no NUL character. `message` is that reader's own, for anything else, `null`
/// included. Whether the path keeps a supported design extension is the command's to refuse.
fn design_path<'de, D: Deserializer<'de>>(d: D, message: &str) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if !s.trim().is_empty() && s.len() < 4096 && !s.contains('\0') => Ok(Some(s)),
        _ => Err(D::Error::custom(whole(message))),
    }
}

fn folder_path_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A folder path: text with something in it, under 4096 bytes (the schema's maxLength counts characters), and no NUL character.",
        "type": "string",
        "minLength": 1,
        "maxLength": 4095,
        "pattern": not_blank_pattern()
    })
}

fn path_required<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    design_path(d, "A valid path is required")
}

fn destination_required<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    design_path(d, "A valid destination is required")
}

/// The schema for those two keys: what a path looks like, not which files the command takes.
fn path_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A design file's path: text with something in it, under 4096 bytes (the schema's maxLength counts characters), and no NUL character. The command itself refuses a path that does not keep a supported design extension.",
        "type": "string",
        "minLength": 1,
        "maxLength": 4095,
        "pattern": not_blank_pattern()
    })
}

/// `serde(default)` makes schemars publish `"default": null` on a key; drop it from a key the
/// schema requires.
fn drop_default(schema: &mut Schema) {
    schema.remove("default");
}

/// Both paths are required in the schema, though the type leaves them to the handler, whose
/// message a caller then hears.
fn transfer_required(schema: &mut Schema) {
    require(schema, "path");
    require(schema, "destination");
}

fn path_only_required(schema: &mut Schema) {
    require(schema, "path");
}

/// Copy or move a saved design file, as `file.copy` and `file.move` read their parameters. The
/// design that is open is not changed, and neither command makes an undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = transfer_required)]
pub struct FileTransferParams {
    // Optional in the type and required in the schema (`transfer_required`), so that the handler's
    // "A valid path is required" is what a call without one hears.
    /// The saved design file to copy or move.
    #[serde(default, deserialize_with = "path_required")]
    #[schemars(schema_with = "folder_path_schema", transform = drop_default)]
    pub path: Option<String>,
    /// Where to put it, which also renames the file when the folder stays the same. Nothing is
    /// replaced: a call whose destination already exists is refused. Both ends must keep a
    /// supported design extension, and a design whose components or drawings link other files
    /// keeps those links pointing at the same originals in the new place.
    #[serde(default, deserialize_with = "destination_required")]
    #[schemars(schema_with = "path_schema", transform = drop_default)]
    pub destination: Option<String>,
    /// Create any missing parent folders under `destination`, inside the allowed folders.
    /// Default: false.
    #[serde(default)]
    pub create_folders: Option<bool>,
}

fn pattern_optional<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= 256 && !s.contains('\0') => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("A valid pattern must be a non-empty string under 257 bytes"))),
    }
}

fn pattern_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Optional case-insensitive wildcard filter on entry names supporting `*` and `?`, up to 256 UTF-8 bytes (the schema's maxLength counts characters).",
        "type": "string",
        "minLength": 1,
        "maxLength": 256,
        "pattern": not_blank_pattern()
    })
}

fn limit_optional<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=1000).contains(n))
            .map(Some)
            .ok_or_else(|| D::Error::custom(whole("`limit` must be an integer between 1 and 1000"))),
    }
}

/// List the files and folders directly inside an allowed folder (`file.list`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = path_only_required)]
pub struct FileListParams {
    // Optional in the type and required in the schema (`path_only_required`).
    /// The folder to list inside the allowed paths.
    #[serde(default, deserialize_with = "path_required")]
    #[schemars(schema_with = "folder_path_schema", transform = drop_default)]
    pub path: Option<String>,
    /// Optional case-insensitive wildcard filter (`*` and `?`) applied to entry names.
    #[serde(default, deserialize_with = "pattern_optional", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "pattern_schema")]
    pub pattern: Option<String>,
    /// Maximum number of matching entries returned (`1..=1000`; default `200`).
    #[serde(default, deserialize_with = "limit_optional", skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<usize>,
}

/// One folder or regular file returned by `file.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FileListEntry {
    /// File or folder name inside `path`.
    pub name: String,
    /// Either `"folder"` or `"file"`.
    pub kind: String,
    /// Size in bytes for regular files; omitted for folders or unreadable metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Last modification timestamp in ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`), when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
}

/// What `file.list` returns: sorted direct children of `path`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FileListResult {
    /// The listed folder path.
    pub path: String,
    /// Matching folders and regular files, folders first then sorted by name.
    pub entries: Vec<FileListEntry>,
    /// Number of matching entries found up to the scan cap before `limit` truncation.
    pub total: usize,
    /// Whether entries were omitted because `limit` or the scan cap was reached.
    pub truncated: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move a saved design file to the system Trash, as `file.trash` reads its parameters. What is
/// open, and what its components link, is never trashed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = path_only_required)]
pub struct FileTrashParams {
    // Optional in the type and required in the schema (`path_only_required`).
    /// The saved design file to move to the system Trash.
    #[serde(default, deserialize_with = "path_required")]
    #[schemars(schema_with = "folder_path_schema", transform = drop_default)]
    pub path: Option<String>,
}

/// What `file.copy` and `file.move` return: the design file and where it is now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FileTransferResult {
    /// The design file that was copied or moved.
    pub path: String,
    /// Where that file is now. For a copy this is a second file with the same contents; for a
    /// move the original name is gone.
    pub destination: String,
    /// Set when the check for link cycles reached its limit before it finished: the file is
    /// filed, and no cycle was found in the links checked. A move also names here each saved
    /// design, in the moved file's old folder or the folder above it, whose component link to
    /// the file is now missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `file.trash` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FileTrashResult {
    /// The design file that was moved to the system Trash.
    pub path: String,
    /// Always true: the file is in the system Trash, where the operating system can put it back.
    /// SolidCraft never deletes a design file for good.
    pub trashed: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
