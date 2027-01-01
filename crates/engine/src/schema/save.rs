//! Contracts and result types for the commands in `cmd/file.rs` that save the design:
//! `file.save` and `file.save_as` (#13307), and `file.package` (#23178).
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it. `file.save_as` refuses a missing, blank or over-long `path` with its own message,
//! so there `path` is optional in the type and required in the schema. `format` and
//! `compression` are text in the type: the handler refuses a word it doesn't know, whichever of
//! the two commands was called, with a message that names `file.save` (kept as it is), so the
//! schema lists the words and the handler stays the one to refuse them. Whether the path can be
//! written, or the design has moved or changed on disk, stays the handler's to check.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::motion::require;
use super::types::not_blank_pattern;

/// `file.save_as`' `path` as `path_arg` reads it: text with something in it, under 4096 bytes;
/// anything else, `null` included, is refused with the handler's message.
fn save_as_path<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if !s.trim().is_empty() && s.len() < 4096 => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("`path` is required"))),
    }
}

fn save_as_path_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "pattern": not_blank_pattern(), "maxLength": 4095})
}

fn path_required(schema: &mut Schema) {
    require(schema, "path");
}

fn format_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["container", "json"]})
}

fn cache_location_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["file", "local", "auto"]})
}

fn cache_level_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "integer", "minimum": 1, "maximum": 9})
}

fn also_export_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "array", "items": {"type": "string", "enum": ["stl", "3mf", "step"]}, "uniqueItems": true})
}

fn compression_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["fast", "compact"]})
}

/// Write the design to a file and make that file the design's own: the next `file.save` writes
/// it again. With no `path`, the design's current file is written; a design that has none yet
/// needs a `path`. A name that opens as another kind of file (`.step`, `.stl`, `.dxf` and the
/// like) is refused: `file.export` writes those. Not an undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SaveParams {
    /// The design file to write. Default: the design's current file. A blank value counts as
    /// left out.
    #[serde(default)]
    pub path: Option<String>,
    /// container (`.sc`) or json. Default: json for a path ending in `.json`, otherwise
    /// container. The handler refuses any other word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "format_schema")]
    pub format: Option<String>,
    /// fast or compact. Default: fast. The handler refuses any other word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "compression_schema")]
    pub compression: Option<String>,
    /// How hard this save compresses the saved model (the evaluated bodies kept in a container):
    /// a whole number from 1 (fastest) to 9 (smallest). Default: 6. Only the size of the file
    /// and the time to save change; every release opens any level. The handler refuses a
    /// number outside the range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "cache_level_schema")]
    pub cache_level: Option<Value>,
    /// Where to keep the evaluated model for this save: in the file or in the local store.
    /// Auto follows the design’s choice, then local. Omission follows the design, then file
    /// for existing scripts. Only applies to containers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "cache_location_schema")]
    pub cache_location: Option<String>,
    /// Override the location. True embeds the model, false skips both copies.
    #[serde(default)]
    pub cache: Option<bool>,
    /// Keep the bodies of linked designs (Insert Design) and linked STEP files (Insert STEP) in
    /// the file, with the mesh bodies a linked design brings. false: the file keeps each link
    /// without its bodies, and opening the design reads them from the linked files again; a
    /// container then has no saved model either. A link whose file cannot be read now
    /// keeps its bodies, and the reply's warnings name it. Default: as the design was last saved
    /// or opened; true for a new design.
    #[serde(default)]
    pub linked_bodies: Option<bool>,
    /// Keep the display meshes in the file. Default: false.
    #[serde(default)]
    pub preview: Option<bool>,
    /// Replace the design's file even though another program or computer changed it since it was
    /// opened or saved; without it that save is refused. Only matters when the path is the
    /// design's own file. Default: false.
    #[serde(default)]
    pub overwrite: Option<bool>,
    /// Create any missing parent folders under `path`, inside the allowed folders. Default: false.
    #[serde(default)]
    pub create_folders: Option<bool>,
    /// Sign the saved design with GnuPG, appending one record to its provenance. Default: false.
    /// Accepted only from the app's own Save (the user chose the key); a script or agent is
    /// refused.
    #[serde(default)]
    pub sign: Option<bool>,
    /// The GnuPG key to sign with: a fingerprint or user id. Default, or a blank value: GnuPG's
    /// default signing key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_key: Option<String>,
    /// Once the design file is written, also export the design beside it with the same base
    /// name (`part.sc` → `part.stl`, `part.3mf`, `part.step`), as `file.export` writes it with
    /// nothing selected and its default options. A file already there is replaced; each is
    /// written atomically. An export that fails is listed in the reply's `also_exported` with
    /// its error and does not fail the save. A design with no bodies writes none. Default: the
    /// design's own choice (its `also_export` property), none when it has none; an empty list
    /// writes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "also_export_schema")]
    pub also_export: Option<Vec<String>>,
}

/// Write the design to a new file (a design file name, `.sc` as a rule) and make that file the
/// design's own. A name that opens as another kind of file (`.step`, `.stl`, `.dxf` and the like)
/// is refused: `file.export` writes those. A design with no name of its own, or one borrowed from
/// the file it was saved as before, takes the new file's name. Not an undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = path_required)]
pub struct SaveAsParams {
    // Optional in the type and required in the schema (`path_required`).
    /// The design file to write: text, not blank, under 4096 bytes.
    #[serde(default, deserialize_with = "save_as_path", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "save_as_path_schema")]
    pub path: Option<String>,
    /// container (`.sc`) or json. Default: json for a path ending in `.json`, otherwise
    /// container. The handler refuses any other word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "format_schema")]
    pub format: Option<String>,
    /// fast or compact. Default: fast. The handler refuses any other word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "compression_schema")]
    pub compression: Option<String>,
    /// How hard this save compresses the saved model (the evaluated bodies kept in a container):
    /// a whole number from 1 (fastest) to 9 (smallest). Default: 6. Only the size of the file
    /// and the time to save change; every release opens any level. The handler refuses a
    /// number outside the range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "cache_level_schema")]
    pub cache_level: Option<Value>,
    /// Where to keep the evaluated model for this save: in the file or in the local store.
    /// Auto follows the design’s choice, then local. Omission follows the design, then file
    /// for existing scripts. Only applies to containers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "cache_location_schema")]
    pub cache_location: Option<String>,
    /// Override the location. True embeds the model, false skips both copies.
    #[serde(default)]
    pub cache: Option<bool>,
    /// Keep the bodies of linked designs (Insert Design) and linked STEP files (Insert STEP) in
    /// the file, with the mesh bodies a linked design brings. false: the file keeps each link
    /// without its bodies, and opening the design reads them from the linked files again; a
    /// container then has no saved model either. A link whose file cannot be read now
    /// keeps its bodies, and the reply's warnings name it. Default: as the design was last saved
    /// or opened; true for a new design.
    #[serde(default)]
    pub linked_bodies: Option<bool>,
    /// Keep the display meshes in the file. Default: false.
    #[serde(default)]
    pub preview: Option<bool>,
    /// As for `file.save`, when `path` is the design's own file: replace it even though another
    /// program or computer changed it. Default: false.
    #[serde(default)]
    pub overwrite: Option<bool>,
    /// Create any missing parent folders under `path`, inside the allowed folders. Default: false.
    #[serde(default)]
    pub create_folders: Option<bool>,
    /// Sign the saved design with GnuPG, appending one record to its provenance. Default: false.
    /// Accepted only from the app's own Save (the user chose the key); a script or agent is
    /// refused.
    #[serde(default)]
    pub sign: Option<bool>,
    /// The GnuPG key to sign with: a fingerprint or user id. Default, or a blank value: GnuPG's
    /// default signing key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_key: Option<String>,
    /// Once the design file is written, also export the design beside it with the same base
    /// name (`part.sc` → `part.stl`, `part.3mf`, `part.step`), as `file.export` writes it with
    /// nothing selected and its default options. A file already there is replaced; each is
    /// written atomically. An export that fails is listed in the reply's `also_exported` with
    /// its error and does not fail the save. A design with no bodies writes none. Default: the
    /// design's own choice (its `also_export` property), none when it has none; an empty list
    /// writes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "also_export_schema")]
    pub also_export: Option<Vec<String>>,
}

/// What a signed save put in the file.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SignedSave {
    /// The signature scheme: `gpg` for an OpenPGP record made by GnuPG.
    pub method: String,
    /// The fingerprint of the (sub)key that signed, uppercase hex.
    pub fingerprint: String,
    /// The primary user id of the signing key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

/// What `file.save` and `file.save_as` return.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SaveResult {
    /// The file written.
    pub path: String,
    /// Its size in bytes.
    pub bytes: usize,
    /// The design's name once saved (a design with no name of its own takes the file's).
    pub name: String,
    /// A file a newer SolidCraft saved: the format number it keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_format: Option<String>,
    /// A requested model cache was omitted and the next open will rebuild the design (#18815).
    /// Absent when the cache was included, disabled, or the format does not support it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_not_saved: Option<String>,
    /// The display meshes asked for with `preview: true` were left out, and why: a file browser
    /// (Quick Look on macOS) then has no 3D model to show. Also one of `warnings`. Absent when they
    /// were included, not asked for, or the design has no bodies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_not_saved: Option<String>,
    /// Save notices shown in the desktop app, including an omitted model cache, unless it was
    /// omitted only because a sketch is open (`cache_not_saved` alone says that).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
    /// Saving to a new file: the component link check stopped at a link graph limit, as opening
    /// the file will say. Also the last of `warnings`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_warning: Option<String>,
    /// Saving to another file: the drawings the design kept in drawing files (`.scdwg`) of their
    /// own, by name. The new file holds them itself; the drawing files are not changed and still
    /// draw the original (#39388). Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawings_moved_in: Vec<String>,
    /// The bodies the design shows, by their shown names (each placement of a component by its
    /// own), whose print faces (`body.print_face`) the file was written without, because print
    /// faces are not kept (#11512); the design on screen keeps them. Empty when it has none or
    /// they are kept.
    pub print_faces_left_out: Vec<String>,
    /// A newer file: what could not be kept, one item each, when something could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_kept: Option<Vec<String>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// With `sign: true`: who signed the file that was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignedSave>,
    /// With `also_export`: each file exported beside the design, and why one was not written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_exported: Option<Vec<AlsoExported>>,
}

/// A file a save's `also_export` wrote beside the design, or failed to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlsoExported {
    /// The format: `stl`, `3mf` or `step`.
    pub format: String,
    /// The file beside the design.
    pub path: String,
    /// Why it was not written; absent when it was. A file already at `path` is then as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// File → Package: save a copy of the design and everything it links as one plain design file
/// for sending. Every linked design, and every design those link, all the way down, comes in as
/// a component with its own history, as Break Link brings it; the links are cut and the rebuild
/// cache is left out (opening the file rebuilds it). Imported bodies stay, since they are the
/// source. The open design, its file and its linked files are not changed, and the design stays
/// on its own file. A link whose history can't come in (its file is missing, say) keeps the
/// bodies it last read and is named in `not_included`. Not an undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = path_required)]
pub struct PackageParams {
    // Optional in the type and required in the schema (`path_required`).
    /// The new design file to write: text, not blank, under 4096 bytes. Not the design's own file
    /// or a file it links.
    #[serde(default, deserialize_with = "save_as_path", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "save_as_path_schema")]
    pub path: Option<String>,
    /// container (`.sc`) or json. Default: json for a path ending in `.json`, otherwise
    /// container. The handler refuses any other word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "format_schema")]
    pub format: Option<String>,
    /// fast or compact. Default: compact, as a package is made to be sent. The handler refuses
    /// any other word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "compression_schema")]
    pub compression: Option<String>,
    /// Keep the history: true (the default) packages the timeline, linked designs coming in with
    /// theirs; false packages the bodies only, with no timeline, each as exact B-rep, or as a
    /// mesh for the bodies `as_mesh` names.
    #[serde(default)]
    pub keep_history: Option<bool>,
    /// With `keep_history: false`: the bodies, by name, to package as meshes; the others stay
    /// exact B-rep. A name the design has no body for is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_mesh: Option<Vec<String>>,
    /// With `as_mesh`: how closely the meshes follow curved faces, as the mesh exports take it.
    /// Default: standard.
    #[serde(default)]
    pub quality: Option<super::file::MeshQualityParam>,
    /// With `as_mesh`, instead of `quality`: one chord tolerance in mm, from 0.001 to 1000, as
    /// the mesh exports take it. Refused with `quality`.
    #[serde(default, deserialize_with = "super::file::chord_mm")]
    #[schemars(schema_with = "super::file::chord_schema")]
    pub chord: Option<f64>,
}

/// What `file.package` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PackageResult {
    /// The file written.
    pub path: String,
    /// Its size in bytes.
    pub bytes: usize,
    /// The linked files whose history came in, nested ones too, as their links name them.
    pub brought_in: Vec<String>,
    /// The links whose history could not come in: each keeps the bodies it last read, without
    /// history, and the sentence says which file and why. Empty when everything came in.
    pub not_included: Vec<String>,
    /// What came in as it was: a STEP or importer link has no history and keeps its bodies.
    pub notices: Vec<String>,
    /// With `keep_history: false`: the bodies packaged as exact B-rep, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breps: Vec<String>,
    /// With `keep_history: false`: the bodies packaged as meshes, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meshes: Vec<String>,
    /// With `keep_history: false`: what a package without history leaves out (joints, drawings
    /// and the like), one sentence each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    /// Anything else to know: joints the history now places, and the save's own warnings.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Save every open design that has unsaved changes and a writable file.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveAllParams {}

/// A dirty open design skipped by `file.save_all`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SaveAllSkipped {
    /// The design's id (`document_id`).
    pub document_id: String,
    /// The design's name.
    pub name: String,
    /// The design's file path, when it has one within the caller's allowed folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Why it was not saved: `untitled`, `read_only`, `changed_on_disk`, `active_form`,
    /// `uncaptured_position`, `outside_allowed_paths`, `refreshing`, `busy`, or `error`.
    pub reason: String,
    /// Error detail when `reason` is `error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What `file.save_all` returns.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SaveAllResult {
    /// Files written, in tab order.
    pub saved: Vec<SaveResult>,
    /// Dirty tabs that were skipped without writing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SaveAllSkipped>,
    /// Number of designs saved.
    pub saved_count: usize,
    /// Number of dirty designs skipped.
    pub skipped_count: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
