//! Contracts and replies for the model annotation commands in `cmd/annotation.rs` (RFC 0025):
//! annotation planes, and feature control frames and datum features on them. A frame's or a
//! datum's content takes the same parameters as `drawing.gdt.*` ([`super::drawing_gdt`]), with
//! `plane` in place of `view` and a model face or edge in place of a view pick.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::annotations::FlatnessFilter;
use solidcraft_geom::gdt::Standard;

use super::annotation_standard::{ComponentStandard, StandardInUse};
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
    /// `ok`, `lost` (its face or named plane is gone), or `suppressed` or `failed` (away with the
    /// feature that made its face). It stays where it was last found.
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

/// The same declarations are used for a frame and for the filter applied to measured points.
pub(super) fn filters_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": "array", "maxItems": 2,
        "items": {
            "type": "object", "additionalProperties": false,
            "required": ["kind", "owner", "parameters"],
            "properties": {
                "kind": {"type": "string", "enum": ["gaussian"]},
                "owner": {"type": "string", "enum": ["feature", "tolerance"]},
                "parameters": {
                    "description": "Cut-off length first. Keep subsequent length and count parameters in order.",
                    "type": "array", "minItems": 1, "maxItems": 8,
                    "items": {
                        "type": "object", "additionalProperties": false, "minProperties": 1, "maxProperties": 1,
                        "properties": {
                            "mm": {"type": "number", "exclusiveMinimum": 0},
                            "um": {"type": "number", "exclusiveMinimum": 0},
                            "count": {"type": "integer", "minimum": 1, "maximum": 4294967295u64}
                        }
                    }
                }
            }
        }
    })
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
    /// Filter declarations for flatness on a face. Omitted means no filter.
    #[serde(default)]
    #[schemars(schema_with = "filters_schema")]
    pub filters: Vec<FlatnessFilter>,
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
    /// Replace the filter declarations. An empty list clears them.
    #[serde(default)]
    #[schemars(schema_with = "filters_schema")]
    pub filters: Option<Vec<FlatnessFilter>>,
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

/// Which model frames to read for `annotation.datum_system.list`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DatumSystemListParams {
    /// Omit for all components. Zero is the root.
    #[serde(default)]
    pub component: Option<u64>,
}

/// The match of one letter designation to a saved datum feature in the frame's component.
/// This says nothing about the condition of the geometry the datum refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DatumLink {
    Resolved { datum: u64 },
    Missing,
    Ambiguous,
}

/// One reference in precedence order, with the modifier on that reference.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct DatumMember {
    pub letters: String,
    pub material: MaterialParam,
    #[serde(flatten)]
    pub link: DatumLink,
}

/// Frames sharing exactly this ordered list of datum features and modifiers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DatumSystem {
    pub component: u64,
    pub datums: Vec<DatumMember>,
    pub frames: Vec<u64>,
}

/// A frame that cannot be assigned to a system without guessing.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnresolvedFrame {
    pub component: u64,
    pub frame: u64,
    pub datums: Vec<DatumMember>,
}

/// What `annotation.datum_system.list` returns. Frames without references use no system.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DatumSystemListResult {
    pub systems: Vec<DatumSystem>,
    pub unresolved: Vec<UnresolvedFrame>,
}

/// What `annotation.standard` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StandardParams {
    #[serde(default)]
    pub component: u64,
    /// `iso` or `asme`; or `automatic`, which takes the component's choice away, so that its
    /// standard goes with the design's units again.
    #[serde(deserialize_with = "super::annotation_standard::chosen")]
    #[schemars(with = "ComponentStandard")]
    pub standard: Option<StandardParam>,
    /// Check and answer without changing anything.
    #[serde(default)]
    pub dry_run: bool,
}

/// What `annotation.standard` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StandardResult {
    /// What the component's annotations read in now (would read in, with `dry_run`).
    #[serde(flatten)]
    pub now: StandardInUse,
    /// Whether what the component has chosen changed (would change, with `dry_run`).
    pub changed: bool,
    /// Frames the new standard refuses (concentricity and symmetry are ISO only): kept, and they
    /// need attention.
    pub needs_attention: Vec<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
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

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckApplicability {
    MatchesRequirement,
    Historical,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FlatnessInspection {
    /// The component's current standard including its edition.
    #[schemars(with = "String")]
    pub standard: Standard,
    /// In record.checks order. A match compares the requirement, not the condition of a manufactured part.
    pub checks: Vec<CheckApplicability>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspection: Option<FlatnessInspection>,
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

/// One face, edge or corner an annotation references.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ReferenceResult {
    /// `face` or `edge`, or in `annotation.query` `vertex`, a corner a dimension is taken from.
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
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KindParam {
    Frame,
    Datum,
    Dimension,
}

/// What `annotation.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResult {
    /// What each component asked about that has an annotation plane or has chosen a standard reads
    /// in, by component id.
    pub standards: Vec<StandardInUse>,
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
    /// Include the per-occurrence rule report for annotation.check.compare.
    #[serde(default)]
    pub coverage: bool,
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
    /// A plane with dimensions that an older version put on a face of a part standing turned: they measure
    /// the face as if seen from another side.
    TurnedPart,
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
        CheckKind::TurnedPart,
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
    /// The standard each component's annotations are checked by, as `annotation.list` gives it.
    pub standards: Vec<StandardInUse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<CoverageReport>,
    pub findings: Vec<CheckFinding>,
    pub counts: Vec<CheckCount>,
    /// What the rules couldn't judge (left out when there is none).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<UncheckedResult>,
}

/// Snapshot of the checks actually offered by this checker. No inspection or compliance result.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoverageReport {
    pub format: u32,
    /// SHA-256 of the saved file, or `unsaved:` plus a digest valid only for this checker version.
    pub design_sha256: String,
    /// `all` or `component:<id>`.
    pub scope: String,
    pub standards: Vec<CoverageStandard>,
    pub checker_version: String,
    pub rows: Vec<CoverageRow>,
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoverageStandard {
    pub component: u64,
    pub standard: String,
    pub edition: String,
}

/// Stable within one design. Neither the order of the rows nor a rule revision identifies a check.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoverageKey {
    pub component: u64,
    /// Full path of occurrence IDs. Empty at the root.
    pub occurrence: Vec<u64>,
    pub plane: Option<u64>,
    pub sketch: Option<u64>,
    pub kind: String,
    pub id: String,
    /// Target kind and a digest of its saved reference, without paths or body names in clear text.
    pub target: String,
    pub rule: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Evaluated,
    Finding(String),
    NotApplicable,
    Unchecked(String),
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoverageRow {
    pub key: CoverageKey,
    pub revision: u32,
    pub outcome: Outcome,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareChecks {
    pub before: CoverageReport,
    pub after: CoverageReport,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CoverageChange {
    pub key: CoverageKey,
    /// Null means that the report did not include this row.
    pub before: Option<Outcome>,
    pub after: Option<Outcome>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct CoverageDiff {
    /// Any entry prevents comparison.
    pub incompatible: Vec<String>,
    pub lost_coverage: Vec<CoverageChange>,
    pub newly_evaluated: Vec<CoverageChange>,
    pub changed_findings: Vec<CoverageChange>,
    pub unknown: Vec<CoverageChange>,
}
