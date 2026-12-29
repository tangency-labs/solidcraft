//! Contracts and replies for the model annotation commands in `cmd/annotation.rs` (RFC 0025):
//! annotation planes, and feature control frames and datum features on them. A frame's or a
//! datum's content takes the same parameters as `drawing.gdt.*` ([`super::drawing_gdt`]), with
//! `plane` in place of `view` and a model face or edge in place of a view pick.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::drawing_dimension::{EdgeParam, FaceParam};
use super::drawing_gdt::{CharacteristicParam, DatumRefParam, MaterialParam, StandardParam};

/// What an annotation plane lies on: `{plane: "XY"}` (an origin plane, XY, XZ or YZ, or a
/// construction plane by name), `{view: "front"}` (a fixed plane square to a standard view:
/// front, back, top, bottom, right or left, through the origin), or `{face}` (a planar face by
/// persistent name, which the plane follows), each moved `offset_mm` along its normal.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PlaneOnParam {
    Plane(String),
    View(String),
    Face(FaceParam),
}

/// What `annotation.plane.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct PlaneAddParams {
    /// The component it belongs to (default 0, the design's root).
    #[serde(default)]
    pub component: u64,
    /// Its name (default: what it lies on, such as "Front" or "XY").
    #[serde(default)]
    pub name: Option<String>,
    pub on: PlaneOnParam,
    /// How far along its normal from what it lies on, in mm (default 0).
    #[serde(default)]
    pub offset_mm: f64,
}

/// An annotation plane's changes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct PlaneSet {
    pub name: Option<String>,
    /// Kept but not drawn.
    pub hidden: Option<bool>,
}

/// What `annotation.plane.edit` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct PlaneEditParams {
    pub plane: u64,
    pub set: PlaneSet,
}

/// One annotation plane by id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct PlaneParams {
    pub plane: u64,
}

/// What `annotation.plane.list` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct PlaneListParams {
    /// Only this component's planes.
    #[serde(default)]
    pub component: Option<u64>,
}

/// One annotation plane, as the list and the add command give it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlaneResult {
    pub plane: u64,
    pub component: u64,
    pub name: String,
    /// What it lies on, as saved.
    pub on: Value,
    /// `ok` or `lost` (its face or named plane is gone; it stays where it was last found).
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub frames: usize,
    pub datums: usize,
    pub dimensions: usize,
    pub hidden: bool,
}

/// What `annotation.plane.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlaneListResult {
    pub planes: Vec<PlaneResult>,
}

/// What a frame controls, or what a datum feature is, on the model: `{face}` a face (the leader
/// ends where it is picked), `{edge, along?}` an edge (the leader ends `along` it, 0 to 1 from its
/// start; default its middle), or `{dimension}` a size dimension on the same plane (its constraint
/// id).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelControlsParam {
    Face(FaceParam),
    Edge {
        edge: EdgeParam,
        #[serde(default)]
        along: Option<f64>,
    },
    Dimension(String),
}

/// What `annotation.frame.add` takes: `drawing.gdt.frame.add`'s parameters on a plane.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameAddParams {
    pub plane: u64,
    pub controls: ModelControlsParam,
    /// The frame's lower-left corner, in mm on the plane.
    pub at: [f64; 2],
    pub characteristic: CharacteristicParam,
    pub tolerance_mm: f64,
    /// A diameter (⌀) zone.
    #[serde(default)]
    pub diameter: bool,
    #[serde(default)]
    pub material: Option<MaterialParam>,
    /// A projected tolerance zone's height (Ⓟ).
    #[serde(default)]
    pub projected_height_mm: Option<f64>,
    /// Primary, secondary and tertiary, as many as it has: letters of datum features of the
    /// plane's component.
    #[serde(default)]
    pub datums: Vec<DatumRefParam>,
    /// Check and answer without adding.
    #[serde(default)]
    pub dry_run: bool,
}

/// A frame's changes: each given field replaces the frame's.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameSet {
    pub controls: Option<ModelControlsParam>,
    pub at: Option<[f64; 2]>,
    pub characteristic: Option<CharacteristicParam>,
    pub tolerance_mm: Option<f64>,
    pub diameter: Option<bool>,
    pub material: Option<MaterialParam>,
    /// A height, or 0 to take the projected zone away.
    pub projected_height_mm: Option<f64>,
    pub datums: Option<Vec<DatumRefParam>>,
}

/// What `annotation.frame.edit` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameEditParams {
    pub frame: u64,
    pub set: FrameSet,
    #[serde(default)]
    pub dry_run: bool,
}

/// One frame by id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct FrameParams {
    pub frame: u64,
}

/// What `annotation.datum.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumAddParams {
    pub plane: u64,
    pub controls: ModelControlsParam,
    /// The middle of the box's lower side, in mm on the plane.
    pub at: [f64; 2],
    /// One or two capitals without I, O and Q, not used in the component (default: the next free).
    #[serde(default)]
    pub letters: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

/// A datum's changes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumSet {
    pub controls: Option<ModelControlsParam>,
    pub at: Option<[f64; 2]>,
    pub letters: Option<String>,
}

/// What `annotation.datum.edit` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumEditParams {
    pub datum: u64,
    pub set: DatumSet,
    #[serde(default)]
    pub dry_run: bool,
}

/// One datum by id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumParams {
    pub datum: u64,
}

/// What `annotation.standard` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StandardParams {
    #[serde(default)]
    pub component: u64,
    pub standard: StandardParam,
}

/// What `annotation.standard` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StandardResult {
    pub component: u64,
    pub standard: String,
    pub changed: bool,
    /// Frames the new standard refuses (concentricity and symmetry are ISO only): kept, and they
    /// need attention.
    pub needs_attention: Vec<u64>,
}

/// What a model frame is on: a surface (a face or an edge), or a size dimension on its plane.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelPickKind {
    Surface,
    Size,
}

/// What `annotation.choices` takes: `pick` for what a kind of pick allows, or `plane` and
/// `controls` for what fits the picked face, edge or dimension itself.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ChoicesParams {
    /// With `plane`, the plane's component.
    #[serde(default)]
    pub component: u64,
    /// Needed without `controls`, which say it themselves.
    #[serde(default)]
    pub pick: Option<ModelPickKind>,
    pub characteristic: CharacteristicParam,
    /// The annotation plane the frame would go on.
    #[serde(default)]
    pub plane: Option<u64>,
    /// What the frame would control, as `annotation.frame.add` takes it.
    #[serde(default)]
    pub controls: Option<ModelControlsParam>,
    /// The datums the frame would name, in its order (default: whichever of the component's fits).
    #[serde(default)]
    pub datums: Vec<DatumRefParam>,
}

/// What `annotation.choices` returns: `drawing.gdt.choices`' reply for a component, and with
/// `controls` what the pick is and which rule each unfitting choice breaks.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChoicesResult {
    pub standard: String,
    /// With `controls`: what the pick is on the exact model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<ShapeWord>,
    pub characteristics: Vec<ModelChoiceResult>,
    pub options: Vec<ModelChoiceResult>,
    pub needs_datum: bool,
    pub letters: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_letter: Option<String>,
}

/// One choice: open, or why not.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelChoiceResult {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    /// With `controls`: the rule it doesn't fit the pick by, as `annotation.check` names it. A
    /// `why_not` without a rule is the grammar's: a frame like that is refused. One with a rule is
    /// still accepted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<CheckKind>,
    /// With `controls`: why it can't be told whether it fits. It stays open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<String>,
}

/// What a picked face, edge or dimension is on the exact model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShapeWord {
    FlatFace,
    CylinderFace,
    ConeFace,
    SphereFace,
    TorusFace,
    /// A face held as a spline surface that isn't flat.
    FreeformFace,
    StraightEdge,
    /// A circle or an arc.
    RoundEdge,
    /// A diameter or radius dimension.
    Diameter,
    /// A dimension between two flat faces.
    Width,
    /// The model doesn't say.
    Unknown,
}

/// A frame or a datum, as add, inspect and the list give it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ItemResult {
    /// `frame`, `datum` or `dimension`.
    pub kind: String,
    /// Its id; a dimension's constraint id.
    pub id: Value,
    /// The annotation plane it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// The sketch it is in, for a dimension of an ordinary sketch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sketch: Option<u64>,
    pub component: u64,
    /// The record as saved.
    pub record: Value,
    /// A frame's text (`⌖ ⌀0.1 Ⓜ | A | B | C`, its tolerance in mm), a datum's letters, a dimension's
    /// value and tolerance (`Ø12 ±0.05`, in the design's length unit).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The persistent names of the faces and edges it references, as `model.faces` gives them.
    pub references: Vec<ReferenceResult>,
    /// `ok`, `ambiguous`, `suppressed`, `failed` or `lost`: lost annotations are kept.
    pub status: String,
    /// Why it needs attention: a lost reference, a datum letter no datum has, a grammar the standard
    /// or pick refuses, a repeated letter.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attention: Vec<String>,
    /// A datum's: the frames that name its letters.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

/// One face or edge an annotation references.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReferenceResult {
    /// `face` or `edge`.
    pub kind: String,
    pub body: String,
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
}

/// What edit and delete return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangeResult {
    pub id: u64,
    pub changed: Vec<String>,
    /// Frames that now name a letter no datum of their component has: kept, and they need
    /// attention.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs_attention: Vec<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

/// What `annotation.list` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ListParams {
    #[serde(default)]
    pub component: Option<u64>,
    #[serde(default)]
    pub plane: Option<u64>,
    /// `frame`, `datum` or `dimension`.
    #[serde(default)]
    pub kind: Option<KindParam>,
}

/// An annotation kind.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KindParam {
    Frame,
    Datum,
    Dimension,
}

/// What `annotation.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResult {
    pub items: Vec<ItemResult>,
}

/// What `annotation.begin` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct BeginParams {
    /// The annotation plane the tools put annotations on (none: the first tool picks one).
    #[serde(default)]
    pub plane: Option<u64>,
}

/// What `annotation.begin`, `annotation.finish` and `annotation.cancel` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModeResult {
    /// Whether Annotate mode is open now.
    pub annotating: bool,
    /// Its active annotation plane.
    pub plane: Option<u64>,
    /// The changes made in the mode that Finish kept as one step, or Cancel took back.
    pub steps: usize,
}

/// What `annotation.check` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CheckParams {
    /// Only this component's annotations (default: every component's).
    #[serde(default)]
    pub component: Option<u64>,
}

/// What a finding of `annotation.check` is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    /// What it references is gone from the model.
    Lost,
    /// Its name finds several faces or edges, and none is chosen.
    Ambiguous,
    /// A feature it depends on is suppressed or rolled back.
    Suppressed,
    /// A feature it depends on failed.
    Failed,
    /// It can't be worked out yet (for example on a placed component).
    Unmeasurable,
    /// A frame names a datum letter no datum feature of its component has.
    MissingDatum,
    /// A frame whose grammar its component's standard or its pick refuses.
    InvalidFrame,
    /// A datum feature whose letters another of its component has too.
    DuplicateDatum,
    /// A frame or datum feature on a face or edge of a body of another component.
    OtherComponent,
    /// A frame or datum feature on a plane dimension that measures no feature of size: a
    /// location, a pitch, a length along an arc, or two faces that face the same way.
    NotASize,
    /// A form tolerance on a shape it is not the form of, such as flatness on a hole's wall.
    ShapeMismatch,
    /// A frame that names its own feature as a datum.
    SelfDatum,
    /// Parallelism or perpendicularity whose first datum with a direction isn't at 0° or 90° to its
    /// feature.
    AngleMismatch,
    /// A runout with no datum that gives an axis.
    NoDatumAxis,
    /// A diameter zone on a feature with no axis.
    ZoneShape,
}

impl CheckKind {
    pub const ALL: &'static [CheckKind] = &[
        CheckKind::Lost,
        CheckKind::Ambiguous,
        CheckKind::Suppressed,
        CheckKind::Failed,
        CheckKind::Unmeasurable,
        CheckKind::MissingDatum,
        CheckKind::InvalidFrame,
        CheckKind::DuplicateDatum,
        CheckKind::OtherComponent,
        CheckKind::NotASize,
        CheckKind::ShapeMismatch,
        CheckKind::SelfDatum,
        CheckKind::AngleMismatch,
        CheckKind::NoDatumAxis,
        CheckKind::ZoneShape,
    ];
}

/// The record a finding names.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckedRecord {
    /// `plane`, `frame`, `datum`, `dimension` or `bend_note`.
    pub kind: String,
    /// Its id; a dimension's constraint id.
    pub id: Value,
}

/// One thing `annotation.check` found.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckFinding {
    pub kind: CheckKind,
    pub object: CheckedRecord,
    /// The plane it is on (none for a bend note on no plane, or a dimension of an ordinary sketch).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// The sketch it is in, for a dimension of an ordinary sketch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sketch: Option<u64>,
    pub component: u64,
    /// What is wrong.
    pub why: String,
    /// What fixes it, with the command that does it.
    pub fix: String,
}

/// How many findings of one kind.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckCount {
    pub kind: CheckKind,
    pub count: usize,
}

/// A frame a rule of what fits what couldn't judge: not wrong, and not known to be right.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UncheckedResult {
    /// The rule, by the kind its finding would have.
    pub rule: CheckKind,
    pub object: CheckedRecord,
    pub plane: u64,
    pub component: u64,
    /// What couldn't be told.
    pub why: String,
}

/// What `annotation.check` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckResult {
    pub findings: Vec<CheckFinding>,
    pub counts: Vec<CheckCount>,
    /// What the rules couldn't judge (left out when there is none).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<UncheckedResult>,
}

/// The most requirements one reply of `annotation.compare` lists.
pub const MAX_COMPARED_ROWS: usize = 1_000;
/// How many it lists when `limit` is left out.
pub const DEFAULT_COMPARED_ROWS: usize = 200;

/// What `annotation.compare` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CompareParams {
    /// The saved design to compare with, the version before (default: this design's own file, so
    /// what changed since the last save). A relative path is read from the app's working folder.
    #[serde(default)]
    #[schemars(length(min = 1, max = 4095))]
    pub path: Option<String>,
    /// Only this component's requirements (default: every component's).
    #[serde(default)]
    pub component: Option<u64>,
    /// How many requirements to list, 1 to 1000 (default 200).
    #[serde(default)]
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<usize>,
    /// How many to leave out first: `next_offset` of the page before.
    #[serde(default)]
    pub offset: Option<usize>,
}

/// What became of a requirement, or of one part of it. The order is the reply's: what a person
/// has to decide first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompareChange {
    /// It isn't known: no certain counterpart, or a reference that isn't found. Never read as equal.
    Unresolved,
    /// It is on other faces or edges now.
    MovedToOtherFaces,
    /// Something changed that can't be called tighter or looser.
    Changed,
    /// Every part the new limits accept, the old ones accepted, and not the other way round.
    Tighter,
    /// Every part the old limits accepted, the new ones accept, and not the other way round.
    Looser,
    /// Only in the open design.
    Added,
    /// Only in the saved design.
    Removed,
    /// Only how it is shown changed: its place, its leader or how its limits are written.
    PresentationOnly,
    Unchanged,
}

impl CompareChange {
    pub const ALL: [CompareChange; 9] = [
        CompareChange::Unresolved,
        CompareChange::MovedToOtherFaces,
        CompareChange::Changed,
        CompareChange::Tighter,
        CompareChange::Looser,
        CompareChange::Added,
        CompareChange::Removed,
        CompareChange::PresentationOnly,
        CompareChange::Unchanged,
    ];
}

/// How a requirement's two versions were found to be the same one. Only `id` is certain; the
/// others are proposals for a person to confirm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    /// Its id, on the same component.
    Id,
    /// A datum feature with the same letters on the same faces.
    LettersAndFaces,
    /// A datum feature with the same letters.
    Letters,
    /// A datum feature on the same faces.
    Faces,
    /// A dimension or a frame of the same type on the same faces.
    TypeAndFaces,
}

/// What a row of `annotation.compare` is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComparedKind {
    /// The standard chosen for a component.
    Standard,
    Datum,
    Dimension,
    Frame,
}

/// The part of a requirement a cause is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComparedPart {
    /// What it is on isn't found, or not as one thing.
    Reference,
    /// The name of a face or edge may stand for another one now.
    Identity,
    /// The faces and edges it is on.
    Faces,
    /// The shape, size or place of those faces and edges.
    Scope,
    /// What kind of thing it is on: a surface, an edge or a size.
    Controls,
    /// The annotation plane it is read on.
    Plane,
    /// The number of a dimension, or of the size a frame or datum is on, as measured on the model.
    Nominal,
    /// A dimension's limits, or a frame's tolerance.
    Tolerance,
    /// How the same limits are written.
    ToleranceForm,
    /// What a dimension measures: its type, which side, corner or end of what it is on, which of two
    /// circles to its far edge, or the direction in the model it measures along.
    Measures,
    /// Normal, auxiliary or exact.
    Role,
    /// How many features a dimension counts.
    Count,
    Characteristic,
    ZoneShape,
    /// The maximum or least material condition of a frame's tolerance, or the limits of the size it
    /// is on, which decide with that condition how much room its zone gives.
    Material,
    ProjectedHeight,
    /// A frame's datum letters, their order and their modifiers.
    Datums,
    /// The datum feature behind a letter a frame names: it is another one, moved, or isn't certain.
    DatumFeature,
    /// A datum feature's own letters.
    Letters,
    /// The standard its component reads in.
    Standard,
    /// Where it is shown.
    Place,
    /// Where its leader ends.
    Leader,
}

/// One reason a requirement isn't unchanged. A row lists every one it has.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareCause {
    pub what: ComparedPart,
    pub change: CompareChange,
    /// The old value: a number in `unit`, a word, or a point or direction by its coordinates. A
    /// dimension's limits: `{text, upper, lower}` (the deviations) with `max` and `min` (the size they
    /// allow).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    /// The new value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
    /// After minus before: of a number, or of the width between a dimension's limits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<f64>,
    /// `mm`, `deg` or `mm2`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// For `scope`: the area only the old face covers, in mm² (flat faces).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lost_mm2: Option<f64>,
    /// For `scope`: the area only the new face covers, in mm² (flat faces).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_mm2: Option<f64>,
    /// What changed, in a sentence.
    pub why: String,
}

/// A requirement as one version has it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComparedRecord {
    /// Its id; a dimension's constraint id, on its plane; a standard's component.
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<u64>,
    /// As `annotation.list` shows it, both versions in the open design's unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The faces, edges and corners it is on, by persistent name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<ReferenceResult>,
    /// `ok`, `ambiguous`, `suppressed`, `failed`, `lost` or `unmeasurable`, on its own model.
    pub status: String,
}

/// One requirement in the two versions.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareRow {
    pub kind: ComparedKind,
    pub component: u64,
    /// The gravest of its causes; tighter and looser together read `changed`.
    pub change: CompareChange,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_by: Option<MatchedBy>,
    /// As the saved design has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<ComparedRecord>,
    /// As the open design has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<ComparedRecord>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<CompareCause>,
    /// Why it has no counterpart, when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The other version's requirements it could be, when that isn't certain (at most 20).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<ComparedRecord>,
}

/// How many requirements became what.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareCount {
    pub change: CompareChange,
    pub count: usize,
}

/// What `annotation.compare` returns: a page of requirements, the open ones first.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareResult {
    /// The saved design compared with.
    pub path: String,
    /// What to know about the two designs: features of either that don't rebuild, another unit, a
    /// file that isn't a version of this design.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Over all pages.
    pub counts: Vec<CompareCount>,
    /// How many requirements there are, on all pages together.
    pub total: usize,
    pub offset: usize,
    /// The `offset` of the next page; `null` on the last page.
    pub next_offset: Option<usize>,
    pub rows: Vec<CompareRow>,
}
