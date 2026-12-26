//! Typed contracts for the bend note commands (RFC 0025, §4.6).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::ids::ObjectId;

/// Add a note on every bend of a sheet-metal body, as one undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BendNotesAddParams {
    /// The sheet-metal body (default: the last one).
    #[serde(default)]
    pub body: Option<String>,
}

/// The result of `sheet.bend_notes.add`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BendNotesAdded {
    pub body: String,
    /// The new notes' ids, in the bend table's order. A bend that already has a note gets none.
    #[schemars(with = "Vec<u64>")]
    pub notes: Vec<ObjectId>,
}

/// Say how the design's bend notes read their angles, or ask.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BendNoteAnglesParams {
    /// `bend` (how far the sheet turns from flat) or `included` (the angle left between a bend's two
    /// sides, 180° less it, as a press brake is set), ignoring case and surrounding blanks. Left out:
    /// only the reply, nothing changes.
    #[serde(default)]
    pub display: Option<super::sheet::AngleDisplayParam>,
}

/// The result of `sheet.bend_notes.angles`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BendNoteAngles {
    /// How the design's bend notes read their angles now: `bend` or `included`.
    pub display: String,
}

/// Move a bend note's label. What is left out stays as it is.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BendNotePlaceParams {
    /// The note's id.
    pub id: u64,
    /// The label's offset from the bend, `[x, y, z]` mm in the design's frame.
    #[serde(default)]
    pub at: Option<[f64; 3]>,
    /// True: back to the default place first.
    #[serde(default)]
    pub reset: Option<bool>,
}

/// The result of `bend_note.place`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BendNotePlaced {
    #[schemars(with = "u64")]
    pub id: ObjectId,
    /// The offset, left out at the default place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
}

/// Delete a bend note: its placement only, never the bend.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BendNoteDeleteParams {
    /// The note's id.
    pub id: u64,
}

/// The result of `bend_note.delete`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BendNoteDeleted {
    #[schemars(with = "u64")]
    pub deleted: ObjectId,
}

/// List the design's bend notes (takes nothing).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BendNoteListParams {}

/// One bend note as `bend_note.list` gives it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BendNoteItem {
    #[schemars(with = "u64")]
    pub id: ObjectId,
    pub component: u64,
    pub body: String,
    /// The bend's inner face, by persistent name.
    pub face: String,
    /// ok, lost, ambiguous, suppressed, failed or unmeasurable.
    pub status: String,
    /// Why, when it isn't ok.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The bend's note, read from the bend now (`B1 UP 90° R1`, its radius in the design's length
    /// unit, none written); left out unless ok.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Where it points: the middle of the bend on its face, `[x, y, z]` mm; left out unless ok.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[f64; 3]>,
    /// The label's offset, left out at the default place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    pub hidden: bool,
}

/// The result of `bend_note.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BendNotesList {
    pub notes: Vec<BendNoteItem>,
}
