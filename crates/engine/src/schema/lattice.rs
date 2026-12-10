//! Contract of `solid.lattice` (`cmd/lattice.rs`).

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::types::present;

/// What fills the box.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LatticeFillParam {
    /// Struts along the cell's 12 edges.
    Cubic,
    /// Struts from the cell's centre to its 8 corners.
    BodyCentred,
    /// Struts from each face's centre to the face's corners.
    FaceCentred,
    /// The face-centred struts, and struts joining the centres of neighbouring faces.
    Octet,
    /// A network gyroid: the side `g <= level` of the gyroid function.
    Gyroid,
}

/// A linear grade: the radius or level given at `from` changes linearly to `end` at `to`, and is
/// held past both points.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LatticeGradeParam {
    /// Where the radius or level has its given value, in millimetres.
    pub from: [f64; 3],
    /// Where it reaches `end`, in millimetres.
    pub to: [f64; 3],
    /// The radius or level at `to`.
    pub end: f64,
}

fn lattice_modes(schema: &mut Schema) {
    schema.insert(
        "anyOf".into(),
        json!([
            {"properties": {"fill": {"enum": ["gyroid"]}}, "not": {"required": ["radius"]}},
            {"required": ["radius"], "properties": {"fill": {"not": {"enum": ["gyroid"]}}}, "not": {"required": ["level"]}}
        ]),
    );
}

/// Fill a box with a strut lattice or a network gyroid, as a mesh body with a proved distance to
/// the exact surface and a proved volume. Lengths are in millimetres.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = lattice_modes)]
pub struct LatticeParams {
    /// What fills the box.
    pub fill: LatticeFillParam,
    /// The cell's edge, or the gyroid's period, in millimetres.
    pub size: f64,
    /// The strut radius in millimetres, less than half of `size`. Struts only.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub radius: Option<f64>,
    /// The gyroid level, strictly between -1.5 and 1.5 (default 0). Gyroid only.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub level: Option<f64>,
    /// Makes the radius or level change linearly between two points.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "LatticeGradeParam")]
    pub grade: Option<LatticeGradeParam>,
    /// The box's lower corner, in millimetres. The lattice is anchored here.
    pub min: [f64; 3],
    /// The box's upper corner, in millimetres.
    pub max: [f64; 3],
    /// The largest distance allowed between the mesh and the exact surface, in millimetres (default
    /// 0.2).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub tolerance: Option<f64>,
    /// Timeline feature name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub name: Option<String>,
}

/// The feature, and what is proved about its body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LatticeResult {
    #[serde(flatten)]
    pub feature: super::features::FeatureResult,
    /// Every point of the mesh is within this distance of the exact surface, and every point of the
    /// surface within it of the mesh, in millimetres.
    pub deviation: f64,
    /// The exact solid's volume is at least this, in cubic millimetres.
    pub volume_min: f64,
    /// The exact solid's volume is at most this, in cubic millimetres.
    pub volume_max: f64,
}

#[cfg(test)]
#[path = "lattice_tests.rs"]
mod tests;
