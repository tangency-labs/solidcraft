//! Command contracts for Endplate Connectors.
use super::edit::FeatureRef;
use super::end_cap::Direction;
use super::features::FeatureResult;
use super::{FeatureCommon, LengthExpr, Point3, feature_common};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A member end picked in the view (a face pick, as End Cap's), and its number in the plate names
/// (`EP-1.3`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EndPick {
    pub face: Point3,
    pub body: String,
    pub index: usize,
    #[serde(default)]
    #[schemars(length(max = 64))]
    pub path: Option<Vec<u64>>,
    /// The end's number; default: one past the highest the type has.
    #[serde(default)]
    #[schemars(range(min = 1, max = 1_000_000))]
    pub number: Option<u32>,
    /// How far the end's plates are turned in their plane about the profile's centre, in degrees,
    /// anticlockwise seen from outside the member (default 0; 180 flips them). The member doesn't move.
    #[serde(default)]
    #[schemars(range(min = -3600.0, max = 3600.0))]
    pub turn: Option<f64>,
}

/// A plate's chamfers (default 0: none).
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChamfersParams {
    /// The four corners, 45°.
    #[serde(default)]
    pub corner: Option<LengthExpr>,
    /// The Bottom Chamfer: the outline's edges on the face away from the member, towards the beam
    /// it bolts to (named `top` in older files).
    #[serde(default)]
    pub top: Option<LengthExpr>,
    /// The Top Chamfer: the outline's edges on the member side, the face welded to the member.
    #[serde(default)]
    pub bottom: Option<LengthExpr>,
    /// The Hole Bottom Chamfer: the holes' edges on the face away from the member.
    #[serde(default)]
    pub hole_top: Option<LengthExpr>,
    /// The Hole Top Chamfer: the holes' edges on the member side.
    #[serde(default)]
    pub hole_bottom: Option<LengthExpr>,
}

/// The end plate: its outline from the profile's centre along its x and y, thickness, hole
/// diameter and chamfers.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlateParams {
    pub x0: LengthExpr,
    pub x1: LengthExpr,
    pub y0: LengthExpr,
    pub y1: LengthExpr,
    pub thickness: LengthExpr,
    /// The hole diameter; default: the bolt's clearance (ISO 273 medium below M12, the bolt + 2 mm from M12).
    #[serde(default)]
    pub hole: Option<LengthExpr>,
    /// The Hole Edge Limit: the least distance from a hole's edge to the plate's edge, for editing
    /// and the checks (default 0).
    #[serde(default)]
    pub edge_limit: Option<LengthExpr>,
    #[serde(default)]
    pub chamfer: Option<ChamfersParams>,
}

/// The face plate: the end plate's fields, its own, and its own slot length.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FacePlateParams {
    pub x0: LengthExpr,
    pub x1: LengthExpr,
    pub y0: LengthExpr,
    pub y1: LengthExpr,
    pub thickness: LengthExpr,
    /// The hole diameter; default: the end plate's.
    #[serde(default)]
    pub hole: Option<LengthExpr>,
    /// The Hole Edge Limit: the least distance from a hole's edge to the plate's edge, for editing
    /// and the checks (default 0).
    #[serde(default)]
    pub edge_limit: Option<LengthExpr>,
    #[serde(default)]
    pub chamfer: Option<ChamfersParams>,
    /// The slot length, centre to centre (default 0: round holes).
    #[serde(default)]
    pub slot: Option<LengthExpr>,
}

/// The Mating Surface: holes cut through the member face each end plate bolts to, at the plate's
/// hole positions.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MatingParams {
    /// The hole diameter; default (or null): the end plate's.
    #[serde(default)]
    pub hole: Option<LengthExpr>,
    /// The slot length, centre to centre (default 0: round holes).
    #[serde(default)]
    pub slot: Option<LengthExpr>,
    /// The chamfer on the face against the end plate (default 0).
    #[serde(default)]
    pub hole_top: Option<LengthExpr>,
    /// The chamfer where the hole leaves the member (default 0).
    #[serde(default)]
    pub hole_bottom: Option<LengthExpr>,
}

/// A hole's centre on the plates, and whether its slot runs along y.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HoleParams {
    pub x: LengthExpr,
    pub y: LengthExpr,
    #[serde(default)]
    pub vertical: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EndPlateParams {
    /// The member ends to fit, each a planar end face of a frame member.
    #[schemars(length(min = 1, max = 256))]
    pub faces: Vec<EndPick>,
    /// The type's mark (default: the next free `EP-n`).
    #[serde(default)]
    #[schemars(length(min = 1, max = 64))]
    pub mark: Option<String>,
    /// Default: the section's bounding box and 20 mm all round, 10 mm thick.
    #[serde(default)]
    pub plate: Option<PlateParams>,
    #[serde(default)]
    #[schemars(length(max = 64))]
    pub holes: Vec<HoleParams>,
    /// The bolt diameter (default 16).
    #[serde(default)]
    pub bolt: Option<LengthExpr>,
    /// The end plate's slot length, centre to centre (default 0: round holes).
    #[serde(default)]
    pub slot: Option<LengthExpr>,
    /// Default: none.
    #[serde(default)]
    pub face_plate: Option<FacePlateParams>,
    /// Default none; a redefine that leaves it out keeps the type's, unless it gives a face plate.
    #[serde(default)]
    pub mating: Option<MatingParams>,
    /// Cut off the parts of the plates that have nothing underneath at any end, worked out again
    /// whenever the model changes (default false; a redefine that leaves it out keeps the type's).
    #[serde(default)]
    pub trim_unsupported: Option<bool>,
    /// Default inward: the member is cut back by the plates' thickness.
    #[serde(default)]
    pub direction: Option<Direction>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// An end the command left out, by its place in `faces`, and why.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct LeftOut {
    pub index: usize,
    pub reason: String,
}

/// What `frame.end_plate` returns: a feature command's reply, with the ends it left out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EndPlateResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    pub left_out: Vec<LeftOut>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectParams {
    pub feature: FeatureRef,
    /// The kind of mating face (its place in the reply's `mating`) to give scan lines and hole
    /// clearances for; none: no kind's.
    #[serde(default)]
    pub mating_kind: Option<usize>,
}

/// One end of the type: its number, the end plate's body (none while the end is skipped) and
/// the face plate's (none without one).
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectEnd {
    pub number: u32,
    pub body: Option<String>,
    pub face_body: Option<String>,
    /// How far its plates are turned, in degrees (0: not).
    pub turn: f64,
}

/// One line of the type's checks; `level`: ok, info, warn or err.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectCheck {
    pub level: String,
    pub text: String,
    /// A line of the Mating Surface's (not the plates' own).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mating: bool,
    /// A Mating Surface line about one kind of mating face: its place in the reply's `mating`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<usize>,
}

/// A member end face that would fit the type and no Endplate Connector has yet: its body, face
/// index and a point on it, as a pick in the view gives them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectFit {
    pub body: String,
    pub index: usize,
    pub point: [f64; 3],
}

/// What `frame.end_plate.inspect` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectResult {
    pub mark: String,
    /// The profile and the cut the type fits: `Rect Tube 40x40x3, square cut`.
    pub variant: String,
    /// The section on the end face in plate mm: the outline first, then its holes.
    pub section: Vec<Vec<[f64; 2]>>,
    /// The faces facing the first end's plates of the nearest body in front of them (up to the
    /// plates' larger side away, at most 2000 mm), in plate mm: each region's outline, then its
    /// holes. The editor draws them beside the plate.
    pub beside: Vec<Vec<[f64; 2]>>,
    pub ends: Vec<InspectEnd>,
    pub checks: Vec<InspectCheck>,
    /// The member ends that would fit and are free (at most 256): the editor lights them.
    pub fitting: Vec<InspectFit>,
    /// The kinds of mating face, most ends first (none without a Mating Surface).
    pub mating: Vec<InspectMating>,
    /// The parts of the plates with nothing underneath, whether they are cut off or not.
    pub unsupported: InspectUnsupported,
}

/// The parts of the type's plates that nothing touches from below, as the design is now.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct InspectUnsupported {
    /// Whether any end has something underneath: `trim_unsupported` does nothing without.
    pub can_trim: bool,
    /// Why the parts unsupported everywhere can't be cut off; none: they can, or there are none.
    pub reason: Option<String>,
    pub parts: Vec<InspectPart>,
}

/// One unsupported part of a plate, in plate mm.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectPart {
    /// The face plate's (else the end plate's).
    pub face: bool,
    /// Unsupported at every end that has something underneath: what `trim_unsupported` cuts off.
    pub everywhere: bool,
    /// The ends it is unsupported at, by number; empty when `everywhere`.
    pub ends: Vec<u32>,
    /// Its loops, outer first then its holes.
    pub outline: Vec<Vec<[f64; 2]>>,
    /// Hatch lines across it, for the editor to draw.
    pub hatch: Vec<[[f64; 2]; 2]>,
}

/// One kind of mating face, in plate mm. Verdicts: flat, root_radius, corner_radius, behind, off,
/// open or proud.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectMating {
    /// The mating body's profile and the face's role (`I-Beam 200x200x8 flange`), else `face of <body>`.
    pub label: String,
    /// The ends' numbers.
    pub ends: Vec<u32>,
    /// The first wall's thickness.
    pub thickness: f64,
    /// A closed section: the holes go through both walls.
    pub tube: bool,
    /// A tapered flange: taper washers needed.
    pub taper: bool,
    /// How far the plate stands off the face.
    pub gap: f64,
    /// The face's loops, outer first then its holes, per region.
    pub outline: Vec<Vec<[f64; 2]>>,
    /// The scan lines across the face, each way: only for the kind asked for (`mating_kind`).
    pub lines: Vec<InspectScanLine>,
    /// One per hole of the type.
    pub holes: Vec<InspectMatingHole>,
    /// The verdicts at a grid of points over the plate.
    pub plate: Vec<String>,
    /// The holes that aren't clear or shared, and what the plate runs onto.
    pub conflicts: usize,
}

/// A scan line from `from` to `to`, and its runs.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectScanLine {
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub runs: Vec<InspectRun>,
}

/// A run along a scan line: where it starts (0 at the line's `from`, 1 at its `to`) and its
/// verdict up to the next run.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectRun {
    pub at: f64,
    pub verdict: String,
}

/// A mating hole: its state (clear, shared, on_root, on_corner, behind, off, no_partner or
/// overlap) and, when clear on the kind asked for (`mating_kind`), its clearance to the nearest
/// area that isn't flat plate.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectMatingHole {
    pub state: String,
    pub clearance: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitParams {
    pub feature: FeatureRef,
    /// The numbers of the ends to move to the new type.
    #[schemars(length(min = 1, max = 256))]
    pub ends: Vec<u32>,
}

/// What `frame.end_plate.split` returns: the new Endplate Connector and its mark.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SplitResult {
    pub feature: u64,
    pub mark: String,
    /// The features that fail now because they used a moved plate's old name.
    pub would_fail: Vec<String>,
}
