//! Contracts and result types for `inspect.propose_timeline`, `inspect.check_timeline` and
//! `import.rebuild_timeline` in `cmd/timeline_rebuild.rs` (#37828, #37754, #37827).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::{Direction3, Point3};

/// What an imported body can be rebuilt as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineKind {
    /// A half-section turned once round one axis: straight cylinders and square shoulders.
    Turned,
    /// A profile of lines, arcs and circles extruded once: two flat ends, and walls square to them
    /// all the way from one to the other.
    Straight,
    /// A blank, straight or turned, and what was done to it, a feature each: pockets, openings and
    /// steps, holes, fillets and chamfers, drafts, a shell, ribs and webs.
    Features,
}

/// What the blank of a body read as features is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineStock {
    /// The outline: what is cut in from a side stays part of the profile where one extrusion or
    /// revolve explains the rest.
    Outline,
    /// The box or cylinder about it: every step and notch is a cut of its own.
    Box,
}

/// Where a cut or a hole ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineEnd {
    /// At the other side of the body, however thick it gets.
    ThroughAll,
    /// At a depth of its own.
    Distance,
}

/// Whether what repeats is one feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineRepeats {
    /// Each at a place of its own.
    Separate,
    /// Evenly spaced ones in rows or all round an axis as one with a pattern, and those on both
    /// sides of the middle with a mirror.
    Pattern,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EndChoice {
    /// A face of the step, by its number in the step's `faces`.
    pub face: usize,
    pub end: TimelineEnd,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DirectionChoice {
    /// A face of the step, by its number in the step's `faces`.
    pub face: usize,
    /// One of the step's `directions`: the way out of the part.
    pub out: [f64; 3],
}

/// A flat face at which the walls of a draft can keep their sizes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NeutralFace {
    pub face: usize,
    /// How far along the step's `out` it is from where the walls start, in mm.
    pub at_mm: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NeutralChoice {
    /// A face of the step, by its number in the step's `faces`.
    pub face: usize,
    /// The `face` of one of the step's `neutrals`: at which its walls keep their sizes.
    pub at: usize,
}

/// What to decide otherwise where a body can be read more than one way. Steps are named by one of
/// their faces, whose number stays while the body does.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimelineChoices {
    /// What the blank is. Default: the outline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<TimelineStock>,
    /// Steps not to make features of: what they are stays in the blank's sketch, or in the base
    /// feature with `partial`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave: Option<Vec<usize>>,
    /// Where cuts and holes end. Default: those that come out at the other side go through all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<Vec<EndChoice>>,
    /// From which side a step or notch is cut. Default: square to its largest face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directions: Option<Vec<DirectionChoice>>,
    /// At which of its two ends the walls of a draft keep their sizes. Default: where more of them
    /// are round values, else where an outer wall starts and a cavity opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neutral: Option<Vec<NeutralChoice>>,
    /// Steps to make as early as what they stand on allows, in this order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<Vec<usize>>,
    /// Whether what is alike and evenly spaced, or on both sides of the middle, becomes a pattern
    /// or a mirror. Default: each of its own, holes on one face as places of one Hole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeats: Option<TimelineRepeats>,
}

/// What a step of a plan is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// What could not be read, as a body with no history.
    Base,
    /// The blank.
    Stock,
    /// A cut with a floor and a wall all round.
    Pocket,
    /// A cut with a floor, open at a side.
    Step,
    /// A cut that comes out at the other side.
    Opening,
    /// What stands on a face.
    Boss,
    Hole,
    /// Others like an earlier step's, in rows or all round an axis.
    Pattern,
    /// Others across the middle of the part from earlier steps'.
    Mirror,
    Fillet,
    Chamfer,
    /// Walls that lean by one angle.
    Draft,
    /// A cavity whose walls are all of one thickness.
    Shell,
    /// A thin wall between others, or from one to a floor.
    Rib,
    /// Several thin walls of one thickness with their tops at one height.
    Web,
    /// Any other, as a plan from elsewhere may have.
    Other,
}

/// How a step is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// Worked out from the body's faces: the part may have been made otherwise.
    Inferred,
    /// Kept from features the design already has.
    Read,
    /// Geometry kept as it is, without features.
    Base,
}

/// How a dimension's value came about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueStatus {
    /// As measured.
    Measured,
    /// The roundest value within the tolerance of the measured one.
    Nominal,
    /// Given.
    User,
}

/// Where a face is along a direction.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanPlace {
    /// A face of the body: a flat one, or a round one by its axis.
    Face(usize),
    /// A round face's far side along the direction.
    Past(usize),
    /// A round face's near side.
    Before(usize),
    /// Halfway between two faces.
    Midway([usize; 2]),
    /// A place that stays, in mm from the design's origin along the direction.
    At(f64),
}

/// What a dimension of a plan measures on the body, for an edit to be checked by.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanMeasure {
    /// The diameter of this round face.
    Diameter(usize),
    /// The radius of this round face.
    Radius(usize),
    /// How far the second is past the first along a direction.
    Between { from: PlanPlace, to: PlanPlace, along: [f64; 3] },
    /// How far a bevel is set back on one face beside it from where that would meet the other.
    Setback { bevel: usize, on: usize, other: usize },
    /// How far a wall leans from standing square on a flat face, in degrees.
    Lean { face: usize, on: usize },
    /// Another measure of walls that lean, each taken as upright from where it crosses a flat face:
    /// the wall and that face.
    Upright { of: Box<PlanMeasure>, at: Vec<[usize; 2]> },
}

/// A parameter of a plan.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanDimension {
    /// Its name, as the commands use it.
    pub id: String,
    #[serde(default)]
    pub kind: DimensionKind,
    /// What it is on the body: in mm, and in degrees for an angle.
    pub measured_mm: f64,
    /// What it will be, in the same unit.
    pub value_mm: f64,
    pub status: ValueStatus,
    /// What it measures; without it an edit's effect on it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<PlanMeasure>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanCommand {
    /// A command that models: of `sketch`, `solid` or `construct`, and none that reads or writes a
    /// file.
    pub command: String,
    pub params: Value,
}

/// One step of a plan: what makes it, and the faces of the body it accounts for.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanStep {
    pub id: String,
    /// Its name in the timeline.
    pub label: String,
    pub kind: StepKind,
    pub status: StepStatus,
    /// In order. None for a base feature, which is what is left of the body without the other
    /// steps, and for what is kept from the design.
    #[serde(default)]
    pub commands: Vec<PlanCommand>,
    /// The body's faces it makes.
    pub faces: Vec<usize>,
    /// Its dimensions, by `id`.
    #[serde(default)]
    pub dimensions: Vec<String>,
    /// The steps it stands on, by `id`.
    #[serde(default)]
    pub needs: Vec<String>,
    /// Where it ends, for a cut or a hole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<TimelineEnd>,
    /// Where else it may end: the body does not say which was meant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ends: Vec<TimelineEnd>,
    /// The way out of the part it is cut from, or that the walls of a draft lean along.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<[f64; 3]>,
    /// The other sides it may have been cut from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directions: Vec<[f64; 3]>,
    /// How it repeats, and how else it may: what is alike and evenly spaced can be a pattern, and
    /// what is on both sides of the middle a mirror.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repeats: Vec<TimelineRepeats>,
    /// The flat face at which the walls of a draft keep their sizes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neutral: Option<NeutralFace>,
    /// The faces it may be: two where the body does not say at which height the sizes were meant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub neutrals: Vec<NeutralFace>,
    /// The faces a shell is open at.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<usize>,
}

/// The body a plan is for.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanSource {
    pub body: String,
    /// The `digest` of the body's faces it was made from: with any other the plan is refused.
    pub digest: String,
}

/// Where a plan comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanOrigin {
    /// Worked out from the body: not its original history.
    Inferred,
}

/// The features a body can be rebuilt from, in order. `inspect.check_timeline` and
/// `import.rebuild_timeline` take it as `plan`, as it is or changed, also from elsewhere: it is
/// played and compared with the body like any other.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimelinePlan {
    /// 1.
    pub version: u32,
    pub origin: PlanOrigin,
    pub source: PlanSource,
    /// The body the steps make.
    pub result: String,
    pub dimensions: Vec<PlanDimension>,
    pub steps: Vec<PlanStep>,
    /// Faces that are in no step but a base feature.
    #[serde(default)]
    pub unresolved: Vec<PlanUnresolved>,
    /// What was decided otherwise than proposed.
    #[serde(default)]
    pub choices: TimelineChoices,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanUnresolved {
    pub faces: Vec<usize>,
    pub reason: String,
}

/// Which triangles of a mesh a fitted face stands for.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct MeshRegion {
    pub face: usize,
    /// The triangles, by index: from and to, both included.
    pub triangles: Vec<[usize; 2]>,
    /// How far their corners are from the face.
    pub rms_mm: f64,
    pub max_mm: f64,
}

/// The body a proposal was made from, and where it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct SourceRecord {
    /// The design's name.
    pub design: String,
    /// The file the body was imported from, where that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The feature that made it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<String>,
    /// The placed components it is in, each by its name in the Browser, the outermost first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub occurrence: Vec<String>,
    /// The design's length unit. Values here are in mm all the same.
    pub units: String,
    /// Where it is placed, as the rows of a 4 × 4 matrix.
    pub transform: [[f64; 4]; 4],
    /// Of the body's faces, or a mesh's triangles, where they are: another one is another body.
    pub digest: String,
    /// The names of its faces, in order; none for a mesh.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<String>,
    /// What each fitted face stands for, for a mesh.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<MeshRegion>,
}

/// An edit to try on what the body would be rebuilt as.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimelineTrial {
    /// Values in mm to set, in degrees for an angle, by dimension `id`: of those that drive only.
    pub set: BTreeMap<String, f64>,
    /// Dimensions that must stay as they are, by `id`; any that does not is named in `broken`.
    /// `envelope` is the box about the body, for a body read as features.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
}

/// The axis to read the section about: X, Y, Z or a construction axis's name; a line; or a
/// straight edge or round face of the model, by a point on it.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TimelineAxis {
    Name(String),
    Line(AxisLine),
    Edge(AxisEdge),
    Face(AxisFace),
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AxisLine {
    pub origin: Point3,
    pub dir: Direction3,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AxisEdge {
    pub edge: Point3,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AxisFace {
    pub face: Point3,
}

/// Propose the features an imported body, exact or mesh, can be rebuilt from, without changing the
/// design: its axis and half-section or its direction and profile, or a blank and the cuts, holes,
/// fillets, chamfers, drafts, shells and ribs that shape it, their dimensions, and every face they
/// do not explain.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposeTimelineParams {
    /// The body, by name. Default: the selected body, or the design's only one.
    #[serde(default)]
    pub body: Option<String>,
    /// What to look for. Default: every kind.
    #[serde(default)]
    pub kinds: Option<Vec<TimelineKind>>,
    /// Points on faces of the body, in mm: on coaxial ones, the axis suggested is one they all lie
    /// about; a straight part runs square to those on flat faces and along those on round ones.
    #[serde(default)]
    pub faces: Option<Vec<Point3>>,
    /// The axis to use instead of the one suggested, or the direction a straight part runs in.
    #[serde(default)]
    pub axis: Option<TimelineAxis>,
    /// How far a value or surface may be from the body's, in mm: 0.0001 to 1. Default: 0.01 for
    /// exact faces, 0.05 for a mesh, which is also what its surfaces are fitted within.
    #[serde(default)]
    #[schemars(range(min = 0.0001, max = 1.0))]
    pub tolerance: Option<f64>,
    /// Values in mm to use for dimensions, in degrees for an angle, by their `id` in the proposal.
    /// Default: the roundest value within the tolerance of the measured one.
    #[serde(default)]
    pub values: Option<BTreeMap<String, f64>>,
    /// Dimensions to keep exactly as measured, by `id`.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
    /// For a straight part, the dimensions that drive before any others, by `id`: a straight side
    /// beside a rounded corner in place of the whole width or height, which then follows from it
    /// and the radius. Default: the whole sizes, and the straight sides follow.
    #[serde(default)]
    pub drive: Option<Vec<String>>,
    /// What to decide otherwise, for a body read as features.
    #[serde(default)]
    pub choices: Option<TimelineChoices>,
    /// Keep what cannot be read as a base feature, a body with no history, and make features of
    /// the rest. Default: false, and faces left over then stand in the way.
    #[serde(default)]
    pub partial: Option<bool>,
    /// A body of the design that already has working features and is an earlier state of this one:
    /// they are kept with their expressions, and only what is missing is made of features.
    #[serde(default)]
    pub onto: Option<String>,
}

/// Rebuild an imported body beside the design, as `import.rebuild_timeline` would, and compare the
/// two, without changing the design; then try edits on the result.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckTimelineParams {
    /// The body, by name. Default: the selected body, or the design's only one.
    #[serde(default)]
    pub body: Option<String>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub kinds: Option<Vec<TimelineKind>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub faces: Option<Vec<Point3>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub axis: Option<TimelineAxis>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    #[schemars(range(min = 0.0001, max = 1.0))]
    pub tolerance: Option<f64>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub values: Option<BTreeMap<String, f64>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub drive: Option<Vec<String>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub choices: Option<TimelineChoices>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub partial: Option<bool>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub onto: Option<String>,
    /// The plan to play instead of one worked out from the body: the `plan` of a proposal, as it is
    /// or changed. Then only `body`, `tolerance`, `values`, `keep` and `onto` go with it.
    #[serde(default)]
    pub plan: Option<TimelinePlan>,
    /// The `digest` of the body the proposal was made from: refused where the body has changed
    /// since. A `plan` holds its own.
    #[serde(default)]
    pub digest: Option<String>,
    /// Edits to try, each on the result as it is without the others: what every dimension comes to
    /// and which faces move. At most 32.
    #[serde(default)]
    pub trials: Option<Vec<TimelineTrial>>,
}

/// Rebuild an imported body as a dimensioned sketch and a Revolve or an Extrude, or as a blank and
/// the features that shape it, after comparing the result with the body: in a new design, or with `here` in a new component of this one. The body
/// stays as it is.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RebuildTimelineParams {
    /// Where to save the new design. Required without a window; with one, left out, the new design
    /// opens in a tab of its own.
    #[serde(default)]
    pub path: Option<String>,
    /// Replace a file already at `path`. Default: false.
    #[serde(default)]
    pub overwrite: Option<bool>,
    /// Put the sketch and the feature in a new component of this design, beside the body, in one
    /// undo step, instead of in a new design. Not with `path`. Default: false.
    #[serde(default)]
    pub here: Option<bool>,
    /// The body, by name. Default: the selected body, or the design's only one.
    #[serde(default)]
    pub body: Option<String>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub kinds: Option<Vec<TimelineKind>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub faces: Option<Vec<Point3>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub axis: Option<TimelineAxis>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    #[schemars(range(min = 0.0001, max = 1.0))]
    pub tolerance: Option<f64>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub values: Option<BTreeMap<String, f64>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub drive: Option<Vec<String>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub choices: Option<TimelineChoices>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub partial: Option<bool>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub onto: Option<String>,
    /// The plan to play instead of one worked out from the body: the `plan` of a proposal, as it is
    /// or changed. Then only `body`, `tolerance`, `values`, `keep` and `partial` go with it.
    #[serde(default)]
    pub plan: Option<TimelinePlan>,
    /// The `digest` of the body the proposal was made from: refused where the body has changed
    /// since. A `plan` holds its own.
    #[serde(default)]
    pub digest: Option<String>,
}

/// What the body's faces are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineSource {
    /// The body's own exact surfaces.
    Exact,
    /// Surfaces fitted to a mesh's triangles.
    Mesh,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct AxisCandidate {
    pub origin: [f64; 3],
    pub dir: [f64; 3],
    /// The share of the body's area on faces about it, 0 to 1.
    pub share: f64,
    /// Where those faces begin and end along it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<[[f64; 3]; 2]>,
    /// The faces that show it: its cylinders and square planes.
    pub faces: Vec<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DimensionKind {
    /// An outer diameter.
    Diameter,
    /// A bore's diameter.
    Bore,
    /// A shoulder's distance from the first end face.
    Position,
    /// The other end face's distance from the first.
    Length,
    /// The profile's whole size along its x.
    Width,
    /// The straight side along x that can drive in place of the whole width.
    WidthStraight,
    /// The profile's whole size along its y.
    Height,
    /// The straight side along y that can drive in place of the whole height.
    HeightStraight,
    /// How far apart the two ends are.
    Depth,
    /// A rounded corner's radius.
    Corner,
    /// A hole's centre from the sketch's y axis.
    HoleX,
    /// A hole's centre from the sketch's x axis.
    HoleY,
    /// A wall's distance from the sketch axis it runs along.
    Wall,
    /// A rounded corner's centre from the sketch's y axis.
    CornerX,
    /// A rounded corner's centre from the sketch's x axis.
    CornerY,
    /// A corner point's distance from the sketch's y axis.
    PointX,
    /// A corner point's distance from the sketch's x axis.
    PointY,
    /// How deep a cut goes.
    CutDepth,
    /// A cut's lower left corner from its sketch's y axis.
    CutX,
    /// A cut's lower left corner from its sketch's x axis.
    CutY,
    /// How far from the axis or first face the floor of a cut without a flat side to start on is.
    CutLevel,
    /// A boss's lower left corner from its sketch's y axis.
    BossX,
    /// A boss's lower left corner from its sketch's x axis.
    BossY,
    /// How high a boss stands on its face.
    BossHeight,
    /// How deep a hole goes at its full diameter.
    HoleDepth,
    /// The diameter of a counterbore, or a countersink's at the face.
    SeatDiameter,
    /// How deep a counterbore goes.
    SeatDepth,
    /// How far apart the holes of a pattern are.
    Spacing,
    /// The diameter of the circle the holes of a pattern are on.
    CircleDiameter,
    /// A fillet's radius.
    Fillet,
    /// How far a chamfer is set back.
    Chamfer,
    /// How far the walls of a draft lean, in degrees.
    DraftAngle,
    /// How thick the walls of a shell are.
    ShellThickness,
    /// How thick a rib is at its top.
    RibThickness,
    /// A rib's middle from its sketch's y axis.
    RibX,
    /// A rib's middle from its sketch's x axis.
    RibY,
    /// How far a rib's top, or the plane its edge is drawn on, is from the blank's first face.
    RibLevel,
    /// How far along its line a rib starts or ends.
    RibEnd,
    /// How far each side of a rib leans, in degrees.
    RibDraft,
    /// Any other, of a plan from elsewhere.
    #[default]
    Other,
}

impl DimensionKind {
    /// Whether its values are degrees.
    #[must_use]
    pub fn is_angle(self) -> bool {
        matches!(self, DimensionKind::DraftAngle | DimensionKind::RibDraft)
    }
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ProposedDimension {
    /// Its name in `values` and `keep`, and the parameter's in the new design.
    pub id: String,
    pub kind: DimensionKind,
    /// What it is on the body: in mm, and in degrees for an angle.
    pub measured: f64,
    /// What it will be, in the same unit. For one that follows, what it comes to: given once the body has been
    /// rebuilt, by `inspect.check_timeline` and `import.rebuild_timeline`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Whether it is a parameter that holds the sketch. If not, it follows from those that do, and
    /// is a reference dimension.
    pub drives: bool,
    /// The dimension that `drive` can exchange it with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instead: Option<String>,
    /// Whether it was asked to stay as measured.
    pub kept: bool,
    /// The faces it holds.
    pub faces: Vec<usize>,
    /// Where the edge it holds runs in the section: [radius, distance from the first end face]; for
    /// a straight part, from where to where its side runs in the profile. None for the depth.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<[[f64; 2]; 2]>,
    /// For a straight part, where to draw it in the profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<[[f64; 2]; 2]>,
    /// The step it belongs to, by `id`, for a body read as features.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnresolvedWhy {
    /// A cylinder about another axis, such as a cross hole.
    OffAxis,
    /// A plane not square to the axis, such as a keyway's side.
    Oblique,
    /// Neither a cylinder nor a plane.
    OtherSurface,
    /// Its cylinder or shoulder does not go all the way round.
    Interrupted,
    /// A plane between the two ends, such as the floor of a blind hole.
    Floor,
    /// A wall that does not run from one end to the other, such as a blind hole's.
    Short,
    /// Of nothing a body read as features can have been made by, or what it bounds could not be
    /// closed.
    Unread,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct UnresolvedFace {
    pub face: usize,
    pub why: UnresolvedWhy,
    /// For an interrupted one, the share of the whole ring that is there; for a short one, of the
    /// wall from end to end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered: Option<f64>,
    /// A point on its edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshLand {
    /// The diameter or radius it supports, by `id`.
    pub dimension: String,
    /// How many directions from its axis have a corner of the mesh.
    pub directions: usize,
    /// The widest angle without one, in degrees.
    pub largest_gap_deg: f64,
    /// How far the corners are from the fitted cylinder, in mm.
    pub rms_mm: f64,
    pub max_mm: f64,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshCut {
    /// The half-plane's angle about the axis.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// For a straight part, how far the cutting plane is from the first end, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_mm: Option<f64>,
    /// How far the mesh's cut runs from the section, in mm; none where there is no mesh.
    pub max_off_mm: Option<f64>,
    /// The cut's length as a share of the section's.
    pub covered: f64,
}

/// How well a mesh shows the section.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshSupport {
    pub triangle_count: usize,
    pub lands: Vec<MeshLand>,
    /// The mesh cut by half-planes evenly about the axis, or by planes evenly from end to end.
    pub cuts: Vec<MeshCut>,
    /// Whether every round has corners all along it, none more than 30 degrees from the next.
    pub enough: bool,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct SectionPlane {
    pub origin: [f64; 3],
    pub x_dir: [f64; 3],
    pub y_dir: [f64; 3],
}

/// What `inspect.propose_timeline` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ProposedTimeline {
    pub body: String,
    pub kind: TimelineKind,
    pub source: TimelineSource,
    /// Whether it can be rebuilt: a closed section or profile that explains every face.
    pub ready: bool,
    /// Why it is not ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub tolerance: f64,
    /// The axes its cylinders suggest, or the directions it can run in, that of the most area first.
    pub axes: Vec<AxisCandidate>,
    /// The axis or direction used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<AxisCandidate>,
    /// Where the section is drawn: y along the axis from the first end face, x away from it. For a
    /// straight part the first end, with the lower left corner of its profile at the origin; the
    /// part runs along x_dir × y_dir.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<SectionPlane>,
    /// The closed section as measured, [radius, distance from the first end face], with the
    /// material on its left. Empty for a straight part.
    pub section: Vec<[f64; 2]>,
    /// A straight part's profile as measured, the outer loop first, then the holes; arcs as points
    /// 15 degrees or less apart.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profile: Vec<Vec<[f64; 2]>>,
    pub dimensions: Vec<ProposedDimension>,
    pub unresolved: Vec<UnresolvedFace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh: Option<MeshSupport>,
    /// The body itself, and where it is.
    pub record: SourceRecord,
    /// The steps of a body read as features, the blank first. None of it is known to be how the
    /// part was made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<TimelinePlan>,
    /// What the blank can be: more than one where the body does not say.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stocks: Vec<TimelineStock>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineMatch {
    /// Every face has its counterpart and the surfaces lie on each other within the tolerance.
    Matches,
    Differs,
    /// Nothing was compared; `why` says what stood in the way.
    NotChecked,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FaceDiffers {
    /// Faces of the body, or of the rebuilt one.
    pub of: ComparedBody,
    pub faces: Vec<usize>,
    /// The dimension that holds them, by `id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<String>,
    /// The step they are of, by `id`, for a body read as features.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComparedBody {
    Source,
    Rebuilt,
}

/// What `inspect.check_timeline` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct CheckedTimeline {
    pub status: TimelineMatch,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// How many of the body's faces were compared, one by one: exactly, by surface and edges.
    pub faces_checked: usize,
    /// The first step of a plan that could not be made, by `id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_step: Option<String>,
    /// Faces without a counterpart of the same kind, place, axis and radius.
    pub differs: Vec<FaceDiffers>,
    /// How far the two surfaces are from each other at most, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_mm: Option<f64>,
    /// Where that is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_at: Option<[f64; 3]>,
    /// At how many points of the two surfaces the distance was measured: between them it is not
    /// known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sampled_points: Option<usize>,
    /// The distance allowed: the tolerance, and for a mesh also how far its flat facets lie inside
    /// the round.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_volume_mm3: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rebuilt_volume_mm3: Option<f64>,
    /// What came of each of `trials`, where the body could be rebuilt.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trials: Vec<TriedEdit>,
    pub proposal: ProposedTimeline,
}

/// What came of an edit tried on the result.
#[derive(Clone, Debug, Default, Serialize, JsonSchema)]
pub struct TriedEdit {
    pub set: BTreeMap<String, f64>,
    /// Why it cannot be made; then nothing else is given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub dimensions: Vec<TriedDimension>,
    /// The parts of the body that would lie elsewhere. One that only ends elsewhere is not named.
    pub moved: Vec<MovedFaces>,
    /// The parts of the body that would no longer be there, as a pocket's floor cut deeper than the
    /// part is thick.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<MovedFaces>,
    /// Those of `keep` that would not stay, by `id`.
    pub broken: Vec<String>,
    /// Features that could no longer be made, by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
    /// The section or profile it would have, as closed loops.
    pub profile: Vec<Vec<[f64; 2]>>,
    /// A straight part's first end and the other, along its direction from where the first is now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<[f64; 2]>,
    /// The box about the body before and after, its least and greatest corner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub envelope: Option<TriedEnvelope>,
    /// Its volume before and after, in mm³.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<[f64; 2]>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct TriedEnvelope {
    pub before: [[f64; 3]; 2],
    pub after: [[f64; 3]; 2],
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct TriedDimension {
    /// The dimension, by `id`.
    pub id: String,
    /// What it is without the edit: in mm, and in degrees for an angle.
    pub before: f64,
    /// What it would be, in the same unit.
    pub after: f64,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MovedFaces {
    /// Faces of the body.
    pub faces: Vec<usize>,
    /// The dimension that holds them, by `id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<String>,
    /// The step they are of, by `id`, for a body read as features.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Where they are now in the section or profile; empty for an end of a straight part and for a
    /// body read as features.
    pub line: Vec<[f64; 2]>,
}

/// What `import.rebuild_timeline` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct RebuiltTimeline {
    /// The file the new design was saved to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The rebuilt body.
    pub body: String,
    /// With `here`, the component it was put in, by id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// The parameters added, one for each dimension that drives.
    pub parameters: Vec<String>,
    pub check: CheckedTimeline,
}
