//! Portable read model for lights in a saved setup or an unsaved Render draft.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// Saved setup name. Mutually exclusive with settings. Neither selects the default setup.
    pub setup: Option<String>,
    /// Complete RenderSetup snapshot, including an optional typed job. Never saved or applied.
    #[schemars(with = "Option<std::collections::BTreeMap<String, Value>>")]
    pub settings: Option<Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResult {
    pub lights: Vec<Light>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Light {
    /// Family and zero-based source slot: directional:N, point:N, spot:N or area:N.
    /// Point and spot share their punctual-list index. Stable across numerical edits,
    /// not across family changes, list reordering, removal or rig replacement.
    pub id: String,
    /// English fallback for an unnamed light; clients translate name_key with number.
    pub name: String,
    pub name_key: String,
    /// One-based position in this list, for the Light {number} fallback.
    pub number: usize,
    /// Renderer-provided default/preset light, rather than an explicit saved source.
    pub implicit: bool,
    /// Relative linear intensity. For GPU radiance this is its largest RGB channel;
    /// colour * intensity reconstructs radiance. This is not a watts or Kelvin value.
    pub intensity: f64,
    /// Linear RGB, independent of display exposure and tone mapping.
    pub colour: [f64; 3],
    #[serde(flatten)]
    pub geometry: Geometry,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Geometry {
    Directional {
        /// World direction towards the source, as stored; need not be unit length.
        direction: [f64; 3],
        /// Present for a finite-disk Sun, in radians. CPU requires explicit Path transport.
        #[serde(skip_serializing_if = "Option::is_none")]
        angular_radius_rad: Option<f64>,
    },
    Point {
        position_mm: [f64; 3],
        reference_distance_mm: f64,
        minimum_distance_mm: f64,
    },
    Spot {
        position_mm: [f64; 3],
        reference_distance_mm: f64,
        minimum_distance_mm: f64,
        /// World emission direction FROM the source.
        emitted_axis: [f64; 3],
        inner_half_angle_radians: f64,
        outer_half_angle_radians: f64,
    },
    Area {
        position_mm: [f64; 3],
        /// Full world-space side vectors; U cross V is the emitting side.
        edge_u_mm: [f64; 3],
        edge_v_mm: [f64; 3],
    },
}

impl Geometry {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Directional { .. } => "directional",
            Self::Point { .. } => "point",
            Self::Spot { .. } => "spot",
            Self::Area { .. } => "area",
        }
    }
}

/// Ephemeral per-document light visibility. Never part of RenderSetup or a design.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Visibility {
    pub solo: Option<String>,
    pub muted: std::collections::BTreeSet<String>,
}

impl Visibility {
    pub fn visible(&self, id: &str) -> bool {
        !self.muted.contains(id) && self.solo.as_ref().is_none_or(|solo| solo == id)
    }

    pub fn active(&self) -> bool {
        self.solo.is_some() || !self.muted.is_empty()
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SoloParams {
    pub id: Option<String>,
    pub solo: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MuteParams {
    pub id: String,
    pub mute: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightPatch {
    pub kind: Option<String>,
    pub intensity_ev: Option<f64>,
    pub temperature_k: Option<f64>,
    pub softness: Option<f64>,
    pub azimuth_deg: Option<f64>,
    pub elevation_deg: Option<f64>,
    pub distance_mm: Option<f64>,
    pub size_mm: Option<f64>,
    pub aim_at: Option<[f64; 3]>,
    /// Full side lengths, preserving each existing edge's orientation.
    pub width_mm: Option<f64>,
    pub height_mm: Option<f64>,
    /// World-space fields, lowered to the existing renderer parameters.
    pub position_mm: Option<[f64; 3]>,
    pub direction: Option<[f64; 3]>,
    /// Spot-only world emission direction FROM the light. Conflicts with aim_at.
    pub emitted_axis: Option<[f64; 3]>,
    /// Spot half cones in radians; require 0 <= inner < outer <= pi/2.
    pub inner_half_angle_radians: Option<f64>,
    pub outer_half_angle_radians: Option<f64>,
    pub edge_u_mm: Option<[f64; 3]>,
    pub edge_v_mm: Option<[f64; 3]>,
    pub radiance: Option<[f64; 3]>,
    pub colour: Option<[f64; 3]>,
    pub reference_distance_mm: Option<f64>,
    pub minimum_distance_mm: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditParams {
    pub name: String,
    pub id: Option<String>,
    /// Complete unsaved setup, used as the edit's starting point without losing other controls.
    #[schemars(with = "Option<std::collections::BTreeMap<String, Value>>")]
    pub settings: Option<Value>,
    pub set: Option<LightPatch>,
    pub expected_revision: Option<u64>,
}

/// What a light is placed by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaceOperation {
    /// The light moves to where the picked point shows its reflection to the viewer.
    #[default]
    Reflection,
    /// The light moves onto the picked point's normal and faces straight down it.
    Normal,
    /// The light stays where it is and faces the picked point.
    Aim,
    /// The light turns about target_mm by angle_deg about axis, as far from it as it is, and faces it.
    Orbit,
}

/// A sight line in world coordinates: where it starts and the way the viewer looks.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SightLine {
    pub origin_mm: [f64; 3],
    pub direction: [f64; 3],
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceParams {
    pub name: String,
    pub id: String,
    /// Complete unsaved setup, used as the edit's starting point without losing other controls.
    #[schemars(with = "Option<std::collections::BTreeMap<String, Value>>")]
    pub settings: Option<Value>,
    pub expected_revision: Option<u64>,
    /// Default: reflection.
    #[serde(default)]
    pub operation: PlaceOperation,
    /// The place in the setup's picture to pick at, [x, y] from 0 to 1 from its upper left corner.
    /// Give this or ray, except for orbit.
    pub picture: Option<[f64; 2]>,
    /// The sight line to pick along, in place of the setup's camera.
    pub ray: Option<SightLine>,
    /// From the picked point to the light. Default: as far as it is from it now.
    pub distance_mm: Option<f64>,
    /// How an area light lies: the turn of its u edge about the direction back towards it, from the
    /// x direction that the shortest turn of +Z to that direction gives. Default: turned as little as possible.
    pub roll_deg: Option<f64>,
    /// Full side lengths of an area light.
    pub width_mm: Option<f64>,
    pub height_mm: Option<f64>,
    /// Orbit only.
    pub target_mm: Option<[f64; 3]>,
    pub axis: Option<[f64; 3]>,
    pub angle_deg: Option<f64>,
}

/// Why the outline of a reflection is an estimate. Its centre is exact all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Estimate {
    /// The surface is not flat at the picked point, so it widens or narrows the reflection.
    Curved,
    /// The finish is too rough for a sharp reflection, or the body has none.
    Rough,
}

/// Where a placed light stands, and what it lights.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Placement {
    /// The picked body and its face; absent for orbit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    /// The picked point, or the orbit's target.
    pub point_mm: [f64; 3],
    /// The surface's exact unit normal there, on the viewer's side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
    /// The sight line's angle above the surface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elevation_deg: Option<f64>,
    /// The unit direction from the point to the light.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_direction: Option<[f64; 3]>,
    /// The light's centre and its distance from the point; absent for a directional light.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_mm: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
    /// An area light's full sides and how it lies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roll_deg: Option<f64>,
    /// The light's intensity, which placing never changes: a light moved away lights less.
    pub intensity: f64,
    /// The first shown body between the point and the light's centre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<String>,
    /// Empty where the reflection's outline is exact: on a flat face with a polished finish.
    pub estimate: Vec<Estimate>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PlaceResult {
    #[serde(flatten)]
    pub edit: EditResult,
    pub placement: Placement,
}

/// A surviving source's address before and after this exact structural edit.
/// `before` verifies the mapping belongs to the caller's draft, not a different
/// settings override. New or duplicated sources never inherit an old identity.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightIdRemap {
    pub before: Light,
    pub after_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    pub id: Option<String>,
    #[schemars(length(max = 20))]
    pub id_remap: Vec<LightIdRemap>,
    pub name: String,
    pub setup: Value,
}
