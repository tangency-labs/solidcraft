//! Typed contracts for the note commands (#1631).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::ids::ObjectId;

use super::types::{Point3, present};

/// The colours a note's callout can be filled with.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoteColorParam {
    /// No colour of its own.
    Default,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
}

/// Anchor a new note to a point in model space.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NoteAddParams {
    /// The point the note is anchored to: `[x, y, z]` (mm). Without it the note lands where
    /// the selection points (the picked point, a body, a construction point or a sketch point),
    /// or at the origin when nothing is selected.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Point3")]
    pub anchor: Option<Point3>,
    /// The note's text (may span lines).
    pub text: String,
    /// Save the note hidden: kept with the design but not drawn.
    #[serde(default)]
    pub hidden: bool,
    /// The colour its callout is filled with (default: none of its own).
    #[serde(default)]
    pub color: Option<NoteColorParam>,
    /// The component it belongs to (default: the plane's, else 0, the root).
    #[serde(default)]
    pub component: Option<u64>,
    /// The annotation plane it lies on (RFC 0025): listed under the plane, hidden with it and
    /// removed with it.
    #[serde(default)]
    pub plane: Option<u64>,
    /// Part of the requirements: an instruction for whoever makes or checks the part. Default:
    /// false, a personal note.
    #[serde(default)]
    pub requirement: bool,
}

/// Change a note's text, anchor, color, or its hidden or requirement flag.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NoteUpdateParams {
    /// The note's id.
    pub note: u64,
    /// The new text (may span lines).
    #[serde(default)]
    pub text: Option<String>,
    /// The new anchor point: `[x, y, z]` (mm).
    #[serde(default)]
    pub anchor: Option<Point3>,
    /// Show or hide the note.
    #[serde(default)]
    pub hidden: Option<bool>,
    /// Make the note part of the requirements, or a personal note again.
    #[serde(default)]
    pub requirement: Option<bool>,
    /// The colour its callout is filled with; `default` takes it away.
    #[serde(default)]
    pub color: Option<NoteColorParam>,
}

/// Delete a note.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NoteDeleteParams {
    /// The note's id.
    pub note: u64,
}

/// List the design's notes, all of them or one kind.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NoteListParams {
    /// `true`: only the notes that are part of the requirements; `false`: only the personal ones.
    /// Default: every note.
    #[serde(default)]
    pub requirement: Option<bool>,
}

/// The result of `note.add` and `note.update`: the note's id.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteId {
    #[schemars(with = "u64")]
    pub note: ObjectId,
}

/// The result of `note.delete`: the id that was removed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteDeleted {
    #[schemars(with = "u64")]
    pub deleted: ObjectId,
}

/// One note as `note.list` returns it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteItem {
    #[schemars(with = "u64")]
    pub id: ObjectId,
    /// The anchor point `[x, y, z]` (mm).
    pub anchor: [f64; 3],
    pub text: String,
    pub hidden: bool,
    /// The component it belongs to (0 = the root).
    pub component: u64,
    /// The annotation plane it lies on, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// Part of the requirements; false for a personal note.
    pub requirement: bool,
    /// The colour its callout is filled with, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<&'static str>,
}

/// The result of `note.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotesList {
    pub notes: Vec<NoteItem>,
}
