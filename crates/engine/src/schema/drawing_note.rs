//! Contracts and result types for the commands in `cmd/drawing_note.rs` (#4896, W19e).
//!
//! What a note points at is picked as a dimension's edge or corner is, and saved by name.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_doc::drawing::note::LeaderShape;
use solidcraft_geom::cell::{Content, HAlign, Part, Source};

use super::drawing_dimension::{ArrowResult, CandidateResult, CentrePickParam, CornerParam, EdgeParam};
use super::drawing_sheet::sheet_ref;
use super::drawing_view::ViewIdParam;

/// A note, by its id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteIdParam(pub u64);

impl<'de> Deserialize<'de> for NoteIdParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => solidcraft_doc::ids::decode(&s).map(NoteIdParam).ok_or_else(|| D::Error::custom("must be a note's id")),
            _ => Err(D::Error::custom("must be a note's id")),
        }
    }
}

impl JsonSchema for NoteIdParam {
    fn schema_name() -> Cow<'static, str> {
        "DrawingNoteId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A note's id: 13 characters of lowercase Crockford base32.", "type": "string"})
    }
}

/// What a note says: plain text, or a list of text and field parts.
#[derive(Clone, Debug, PartialEq)]
pub struct ContentParam(pub Content);

impl<'de> Deserialize<'de> for ContentParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(text) => Ok(ContentParam(Content(vec![Part::Text(text)]))),
            parts => {
                let content: Content = serde_json::from_value(parts).map_err(D::Error::custom)?;
                // Refused when given; a drawing saved with one still opens, and the field reads unknown.
                match solidcraft_doc::drawing::fields::unknown_field(&content) {
                    Some(why) => Err(D::Error::custom(why)),
                    None => Ok(ContentParam(content)),
                }
            }
        }
    }
}

impl JsonSchema for ContentParam {
    fn schema_name() -> Cow<'static, str> {
        "NoteContent".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What a note says: plain text, or a list of {text} and {field: {source: component|drawing|sheet|revision, key, format?}}.",
            "anyOf": [{"type": "string"}, {"type": "array"}]
        })
    }
}

/// A note's alignment as a command takes it: `left`, `centre` (or `center`) or `right`, the title
/// block's [`HAlign`]. Present when the key is.
fn align<'de, D: Deserializer<'de>>(d: D) -> Result<Option<HAlign>, D::Error> {
    match String::deserialize(d)?.as_str() {
        "left" => Ok(Some(HAlign::Left)),
        "centre" | "center" => Ok(Some(HAlign::Centre)),
        "right" => Ok(Some(HAlign::Right)),
        other => Err(D::Error::unknown_variant(other, &["left", "centre", "right"])),
    }
}

/// The schema of an alignment: a word.
fn align_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["left", "centre", "center", "right"]})
}

/// What a note belongs to.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AnchorParam {
    /// A sheet, by id or name.
    Sheet(#[serde(deserialize_with = "sheet_ref")] String),
    /// A view id or unambiguous label in the open drawing; ids take priority.
    View(ViewIdParam),
    /// An edge of the view's model: its leader ends on the edge's middle.
    Edge {
        /// A view id or unambiguous label in the open drawing; ids take priority.
        view: ViewIdParam,
        edge: EdgeParam,
    },
    /// A corner or a centre of the view's model: its leader ends there.
    Corner {
        /// A view id or unambiguous label in the open drawing; ids take priority.
        view: ViewIdParam,
        corner: CornerParam,
    },
    /// A centre annotation of the view, by its id: {mark}, {line}, {line_end: {line, end: a or b}}
    /// or {circle}. Its leader ends on the mark's or the circle's centre, the line's own end, or the
    /// line's middle.
    Centre { view: ViewIdParam, centre: CentrePickParam },
}

/// Another leader of a note on a view, picked as its anchor's edge, corner or centre annotation is.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum BranchParam {
    /// Its leader ends on the edge's middle.
    Edge(EdgeParam),
    /// Its leader ends on the corner or the centre.
    Corner(CornerParam),
    /// Its leader ends on a centre annotation of the note's view, as an anchor's does.
    Centre(CentrePickParam),
}

/// The line a leader draws through its points.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LeaderShapeParam {
    /// A straight piece from each point to the next.
    Straight,
    /// One smooth curve through the same points.
    Curve,
}

impl From<LeaderShapeParam> for LeaderShape {
    fn from(shape: LeaderShapeParam) -> Self {
        match shape {
            LeaderShapeParam::Straight => LeaderShape::Straight,
            LeaderShapeParam::Curve => LeaderShape::Curve,
        }
    }
}

/// How one of a note's leaders runs from its arrow to its text. What isn't given stays as it is: a new
/// leader is straight, with no bend.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct LeaderParam {
    /// Which leader: 0 is the anchor's, and the branches' follow in order from 1.
    #[serde(default)]
    pub leader: usize,
    /// Up to 4 points it runs through, in order from its arrow to its text, each in millimetres of paper
    /// from the note's `at`, so they move with the text. An empty list takes its bends out.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<[f64; 2]>")]
    pub bends: Option<Vec<[f64; 2]>>,
    /// `straight` (a new leader's) or `curve`: one smooth curve through the same points.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "LeaderShapeParam")]
    pub shape: Option<LeaderShapeParam>,
}

/// What `drawing.note.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AddParams {
    pub anchor: AnchorParam,
    /// Where it sits on paper, in millimetres from its sheet's lower-left corner, or from its view's centre.
    pub at: [f64; 2],
    pub content: ContentParam,
    /// The height of its capitals on paper, in millimetres: 0.5 to 100.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 0.5, max = 100.0))]
    pub cap_mm: Option<f64>,
    /// The width its lines wrap to on paper, in millimetres: 1 to 5000. A line longer than that breaks
    /// between words; a word wider stands on a line of its own. None: each line is as long as its text.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", range(min = 1.0, max = 5000.0))]
    pub wrap_mm: Option<f64>,
    /// Which end of its text sits at its place: `left` (the default: the note starts where it is placed), `centre` or `right`.
    /// Each line of a note with several stands the same way: starting at the place for `left`, centred on it for `centre`, ending at it for `right`.
    #[serde(default, deserialize_with = "align", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "align_schema")]
    pub align: Option<HAlign>,
    /// How far its text is turned about its place, in degrees anticlockwise, kept as 0 up to 360, to 0.01. None: level.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub rotation: Option<f64>,
    /// More leaders, for a note on a view: 16 leaders in all, its anchor's included.
    #[serde(default)]
    pub branches: Vec<BranchParam>,
    /// How its leaders run, each named once: one not named is straight, with no bend.
    #[serde(default)]
    pub leaders: Vec<LeaderParam>,
    /// Where an edge anchor's leader ends on the edge: `middle` (the default) or `picked`, the
    /// edge's `point`. Branches end on their edges' middles.
    #[serde(default)]
    pub at_edge: super::drawing_balloon::AtEdge,
}

/// What `drawing.note.inspect` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct InspectParams {
    pub note: NoteIdParam,
}

/// What `drawing.note.edit` takes: the note, and what to change.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    pub note: NoteIdParam,
    pub set: NoteSet,
}

/// What `drawing.note.edit` changes, each only when given. What a note belongs to isn't one of them:
/// to point at something else, add a new one.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct NoteSet {
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[f64; 2]")]
    pub at: Option<[f64; 2]>,
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ContentParam")]
    pub content: Option<ContentParam>,
    /// Its text height, or `null` for the drawing's.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>", range(min = 0.5, max = 100.0))]
    pub cap_mm: Option<Option<f64>>,
    /// The width its lines wrap to, or `null` for lines as long as its text.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>", range(min = 1.0, max = 5000.0))]
    pub wrap_mm: Option<Option<f64>>,
    /// Which end of its text sits at its place: `left`, `centre` or `right`.
    #[serde(default, deserialize_with = "align", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "align_schema")]
    pub align: Option<HAlign>,
    /// How far its text is turned about its place, in degrees anticlockwise; 0 makes it level again.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub rotation: Option<f64>,
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BranchesSet")]
    pub branches: Option<BranchesSet>,
    /// How its leaders run, each named once, by their numbers once `branches` is done; one not named
    /// stays as it is.
    #[serde(deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<LeaderParam>")]
    pub leaders: Option<Vec<LeaderParam>>,
}

/// The branches an edit takes out and adds, as a dimension set's targets edit does.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct BranchesSet {
    /// Branches taken out, by their numbers from 0 as the list is now; each once.
    pub remove: Vec<usize>,
    /// Branches added after those that stay.
    pub add: Vec<BranchParam>,
}

/// What `drawing.note.delete` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DeleteParams {
    pub note: NoteIdParam,
}

/// What `drawing.note.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteResult {
    pub note: String,
}

/// What `drawing.note.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    pub note: String,
    /// The fields the edit changed.
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A note as the model has it now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteResult {
    pub note: String,
    /// The record, as the drawing saves it. It has no `align` for a note saved before alignments.
    pub record: Value,
    /// Which end of its text sits at its place; absent for a note saved before alignments, whose block is centred
    /// on it with its lines starting at the block's left edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "align_schema")]
    pub align: Option<HAlign>,
    /// `ok`, `ambiguous`, `suppressed` or `lost`. A note that points at nothing is always `ok`.
    pub status: String,
    /// Why it is lost.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Where its leader ends, in the design's frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
    /// What it points at was found by exact history.
    pub exact: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
    /// Each branch, in order, as the model has it now: one lost loses only its own leader.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<BranchResult>,
    /// What it says now, each field read for its sheet: a field with no value says nothing.
    pub text: String,
    /// Each field it reads, in order, as its sheet reads it now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldResult>,
    /// Where it sits on its sheet now, the model read as it is now; none when it isn't drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<NoteLayoutResult>,
    /// Why it has no layout, or no box for its text or a leader, when `status` doesn't already say it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_why: Option<String>,
    /// What to know about it: a view edited since to leave out what its leader points at, or its
    /// text running off the paper.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Where a note's parts sit on its sheet, in paper millimetres from the sheet's lower-left corner (the
/// frame of `drawing.scene`), as the sheet draws them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoteLayoutResult {
    /// Each leader found, in order (its anchor's first, then its branches'): from its arrow's tip
    /// through its bends and its elbow to its end by the text, its landing included, before the arrowhead
    /// stops its line at its base. A curved one runs smoothly through the same points.
    pub leaders: Vec<Vec<[f64; 2]>>,
    /// Each leader's arrowhead, in the same order.
    pub arrows: Vec<ArrowResult>,
    /// Its set text's box (its lines' height and measured width): start and end along its foot, then
    /// end and start along its top. None when its text can't be set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_box: Option<[[f64; 2]; 4]>,
}

/// One branch of a note, as the model has it now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BranchResult {
    /// `ok`, `ambiguous`, `suppressed` or `lost`.
    pub status: String,
    /// Why it is lost.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Where its leader ends, in the design's frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
    /// What it points at was found by exact history.
    pub exact: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<CandidateResult>,
}

/// One field a note, or a placed symbol's text, reads.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FieldResult {
    /// `component`, `drawing`, `sheet`, `revision`, or `prompt` for a placed symbol's.
    #[schemars(with = "String")]
    pub source: Source,
    pub key: String,
    /// `shown`; `empty`: its source has no value for it; `lost`: its sheet documents a component
    /// the design no longer has; or `unknown`: its source has no such field.
    pub state: String,
    /// What it shows, when shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Why it is unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}
