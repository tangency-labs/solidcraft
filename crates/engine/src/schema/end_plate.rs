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
}

/// One end of the type: its number, the end plate's body (none while the end is skipped) and
/// the face plate's (none without one).
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectEnd {
    pub number: u32,
    pub body: Option<String>,
    pub face_body: Option<String>,
}

/// One line of the type's checks; `level`: ok, info, warn or err.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectCheck {
    pub level: String,
    pub text: String,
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
    pub ends: Vec<InspectEnd>,
    pub checks: Vec<InspectCheck>,
    /// The member ends that would fit and are free (at most 256): the editor lights them.
    pub fitting: Vec<InspectFit>,
}
