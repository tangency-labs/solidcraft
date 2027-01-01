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
    /// What the note follows as the model changes (default: nothing, a point in space).
    #[serde(default)]
    pub link: Option<NoteLinkParam>,
    /// Part of the requirements: an instruction for whoever makes or checks the part. Default:
    /// false, a personal note.
    #[serde(default)]
    pub requirement: bool,
}

/// What a note follows. True: the corner, edge or face its anchor lies on, by persistent name (a
/// point on none of them stays a point). False: nothing. Or a body or a feature by name or id,
/// with the note at its anchor, or at an offset in what it is linked to's own frame.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum NoteLinkParam {
    What(bool),
    Body(NoteBodyParam),
    Feature(NoteFeatureParam),
}

/// A body a note follows.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteBodyParam {
    /// The body, as the design names it.
    pub body: String,
    /// The occurrences it is placed through, from the top (default: its first placement).
    #[serde(default)]
    pub path: Vec<u64>,
    /// The note's place in the body's own frame, in place of `anchor`: `[x, y, z]` (mm).
    #[serde(default)]
    pub offset: Option<Point3>,
}

/// A feature a note follows.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteFeatureParam {
    /// The feature's id. A construction plane is followed by its plane.
    pub feature: u64,
    /// The occurrences its component is placed through, from the top (default: the first placement).
    #[serde(default)]
    pub path: Vec<u64>,
    /// The note's place in the feature's frame, in place of `anchor`: `[x, y, z]` (mm). A
    /// construction plane's is its origin, x, y and normal; another feature's is its component's.
    #[serde(default)]
    pub offset: Option<Point3>,
}

/// Change a note's text, anchor, color, link, or its hidden or requirement flag.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NoteUpdateParams {
    /// The note's id.
    pub note: u64,
    /// The new text (may span lines).
    #[serde(default)]
    pub text: Option<String>,
    /// The new anchor point: `[x, y, z]` (mm). A linked note stays linked: to the body or feature it
    /// follows, or to the corner, edge or face at the new point.
    #[serde(default)]
    pub anchor: Option<Point3>,
    /// What the note follows from now on, as `note.add` takes it: true links it where it is, and
    /// false lets its link go.
    #[serde(default)]
    pub link: Option<NoteLinkParam>,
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

/// What a note is linked to, as `note.list` returns it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteLinkItem {
    /// `face`, `edge`, `corner`, `body`, `plane` or `feature`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The persistent name of a face or an edge; a corner's edges, joined with `+`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The id of a construction plane or another feature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<u64>,
    /// The occurrences it is placed through, from the top.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
    /// `ok`, `ambiguous` (it was split: the note is on the nearest piece) or `lost` (not found: the
    /// note stays at its last good place).
    pub status: String,
    /// Why it is ambiguous or lost.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// One note as `note.list` returns it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteItem {
    #[schemars(with = "u64")]
    pub id: ObjectId,
    /// The anchor point `[x, y, z]` (mm), where a linked note is now.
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
    /// What it follows, when it is linked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<NoteLinkItem>,
}

/// The result of `note.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotesList {
    pub notes: Vec<NoteItem>,
}
