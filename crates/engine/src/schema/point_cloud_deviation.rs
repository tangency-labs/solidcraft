//! Contract and result types for `pointcloud.deviation` in `cmd/point_cloud_deviation.rs`.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::{located, whole};
use super::types::IdOrName;

/// Measure a point cloud or the vertices of a mesh body against the exact trimmed faces of
/// a CAD body, including their edges and vertices. Both inputs keep their current placements.
/// Distances say nothing about parts of the body that no sample lies near.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = one_source)]
pub struct PointCloudDeviationKeys {
    /// The point cloud, by id or name. Give exactly one of `cloud` and `mesh`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub cloud: Option<IdOrName>,
    /// The placed mesh body, by name. Measure its shared vertices in mesh index order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub mesh: Option<String>,
    /// The body to measure against, by name. A mesh body is refused: its triangles are not
    /// exact faces.
    pub body: String,
    /// Measure against only these faces of the body, by index as `model.faces` lists them.
    /// Default: every face. Distances to a face set are always unsigned.
    #[serde(default, deserialize_with = "faces")]
    #[schemars(schema_with = "faces_schema")]
    pub faces: Option<Vec<u64>>,
    /// A point within this distance of the body counts as within tolerance, in mm: 0.0001 to
    /// 1000 (default 0.1).
    #[serde(default, deserialize_with = "tolerance")]
    #[schemars(schema_with = "tolerance_schema")]
    pub tolerance: Option<f64>,
    /// The most points measured: 1 to 2000000 (default 100000). A larger scan is
    /// sampled at every n-th point, with n the smallest whole number that keeps the count within
    /// this limit, starting at the first point.
    #[serde(default, deserialize_with = "max_samples")]
    #[schemars(schema_with = "max_samples_schema")]
    pub max_samples: Option<f64>,
    /// `true` gives each distance a sign: positive outside the body's material, negative inside
    /// it, zero on its boundary. Only a body that encloses a volume, measured on all its faces,
    /// has an inside; `true` is refused for any other. Default: `true` when the body encloses a
    /// volume and `faces` is not given, else `false`.
    #[serde(default)]
    pub signed: Option<bool>,
    /// How many of the farthest points to list in `worst`: 0 to 1000 (default 10).
    #[serde(default, deserialize_with = "worst")]
    #[schemars(schema_with = "worst_schema")]
    pub worst: Option<f64>,
    /// `true` adds `distances`: one entry per sampled point in order, null for a failure. Default: false.
    #[serde(default)]
    pub per_point: Option<bool>,
    /// For a mesh, `true` adds `reverse`: how far the body lies from the scan, measured from points
    /// on its exact faces and kept apart from the scan's own distances. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// For a point cloud, apply visibility and up to four point filters before sampling. Default false.
    #[serde(default)]
    pub shown_only: Option<bool>,
}

/// `pointcloud.deviation` parameters: [`PointCloudDeviationKeys`] with exactly one of `cloud` and
/// `mesh`. The handler also enforces this for callers that skip parameter checks.
#[derive(Debug)]
pub struct PointCloudDeviationParams(pub PointCloudDeviationKeys);

impl<'de> Deserialize<'de> for PointCloudDeviationParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let keys: PointCloudDeviationKeys = super::path_de::deserialize_value(&value).map_err(|e| D::Error::custom(located(&e)))?;
        // As the handler counts them: a key given as `null` is given.
        let both = value.get("cloud").is_some() && value.get("mesh").is_some();
        if both || (keys.cloud.is_none() && keys.mesh.is_none()) {
            return Err(D::Error::custom(whole("give exactly one of `cloud` and `mesh`")));
        }
        if keys.mesh.is_some() && keys.shown_only == Some(true) {
            return Err(D::Error::custom(whole("`shown_only` needs a point cloud")));
        }
        if keys.cloud.is_some() && keys.reverse == Some(true) {
            return Err(D::Error::custom(whole("`reverse` needs a scan mesh")));
        }
        Ok(PointCloudDeviationParams(keys))
    }
}

impl JsonSchema for PointCloudDeviationParams {
    fn schema_name() -> Cow<'static, str> {
        "PointCloudDeviationParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        PointCloudDeviationKeys::json_schema(generator)
    }
}

fn one_source(schema: &mut Schema) {
    schema.insert(
        "anyOf".into(),
        serde_json::json!([
            {"required": ["cloud"], "properties": {"reverse": {"enum": [false, null]}}},
            {"required": ["mesh"], "properties": {"shown_only": {"enum": [false, null]}}}
        ]),
    );
    schema.insert("not".into(), serde_json::json!({"required": ["cloud", "mesh"]}));
}

/// A number in `lo..=hi` with the handler's message, `null` none, for each ranged key.
macro_rules! ranged {
    ($read:ident, $schema:ident, $lo:literal, $hi:literal) => {
        pub(super) fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
            match Value::deserialize(d)? {
                Value::Null => Ok(None),
                v => v
                    .as_f64()
                    .filter(|x| x.is_finite() && ($lo..=$hi).contains(x))
                    .map(Some)
                    .ok_or_else(|| D::Error::custom(format!("must be a number from {} to {}", $lo, $hi))),
            }
        }

        pub(super) fn $schema(_: &mut SchemaGenerator) -> Schema {
            json_schema!({"type": ["number", "null"], "minimum": $lo, "maximum": $hi})
        }
    };
}

ranged!(tolerance, tolerance_schema, 0.0001, 1000.0);
ranged!(max_samples, max_samples_schema, 1.0, 2000000.0);
ranged!(worst, worst_schema, 0.0, 1000.0);

/// The most face indices `faces` takes.
pub const MAX_FACES: usize = 100_000;

/// A list of face indices, with the handler's message for anything else; `null` is none.
pub(super) fn faces<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u64>>, D::Error> {
    let fail = || D::Error::custom(format!("must be a list of face indices (whole numbers from 0), at most {MAX_FACES}"));
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Array(a) if a.len() <= MAX_FACES => a.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>().map(Some).ok_or_else(fail),
        _ => Err(fail()),
    }
}

pub(super) fn faces_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["array", "null"], "items": {"type": "integer", "minimum": 0}, "maxItems": MAX_FACES})
}

/// One measured point.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DeviationPoint {
    /// The point index in the cloud or vertex index in the placed mesh body.
    pub index: usize,
    /// The point in the design (mm).
    pub point: [f64; 3],
    /// The closest point on the body's faces (mm).
    pub closest: [f64; 3],
    /// The distance from `point` to `closest` (mm), with the sign of `sign_convention` when the
    /// result is signed.
    pub distance_mm: f64,
}

/// A point that could not be measured.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct DeviationFailure {
    /// The point index in the cloud or vertex index in the placed mesh body.
    pub index: usize,
    /// Why the point has no distance.
    pub reason: String,
}

/// Source-specific fields. Cloud calls retain their original reply, including the precision
/// bound for the cloud's 32-bit coordinates. A mesh has no such bound.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum DeviationSource {
    Cloud {
        /// The cloud, by id.
        #[schemars(with = "u64")]
        cloud: solidcraft_doc::ids::ObjectId,
        /// How many points the cloud has.
        cloud_points: usize,
        /// How far a point may lie from its file value due to 32-bit storage (mm).
        point_precision_mm: f64,
    },
    Mesh {
        /// The placed mesh body, by name.
        mesh: String,
        /// How many shared vertices the mesh has before sampling.
        mesh_vertices: usize,
    },
}

/// The farthest point of the body from the scan.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ReversePoint {
    /// The body face it lies on.
    pub face: usize,
    /// The point on that face (mm).
    pub point: [f64; 3],
    /// The closest point of the scan (mm).
    pub closest: [f64; 3],
    pub distance_mm: f64,
}

/// How far a body lies from a scan mesh, measured from points on its exact faces to the scan's
/// triangles, without a sign. A point the scan has nothing opposite counts as not scanned, never as
/// a distance. A point is scanned when the scan's nearest point to it lies about as far from the
/// body's surface, to within a tenth, straight off the face the point is on and with no other face
/// between: past the scan's rim it does not, nor on the far side of a thin wall. The statistics cover
/// the scanned points, each weighted by the area it stands for, and are `null` when there is none.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ReverseDeviation {
    /// How far apart the points on the faces are (mm).
    pub spacing_mm: f64,
    /// How many points were taken: `measured` + `failed` + `not_scanned`.
    pub points: usize,
    /// How many of them have the scan opposite, and so a distance.
    pub measured: usize,
    /// How many of them could not be measured.
    pub failed: usize,
    /// How many of them have no scan opposite.
    pub not_scanned: usize,
    /// The area the points stand for (mm²), the part of it with a distance and the part without a
    /// scan opposite, as the points estimate them.
    pub area_mm2: f64,
    pub scanned_area_mm2: f64,
    pub not_scanned_area_mm2: f64,
    /// The faces no point could be taken on.
    pub unsampled_faces: Vec<usize>,
    pub mean_abs_mm: Option<f64>,
    pub rms_mm: Option<f64>,
    /// The largest distance among the scanned points (mm).
    pub max_abs_mm: Option<f64>,
    /// How many scanned points lie within the tolerance of the scan.
    pub within_tolerance: usize,
    /// The share of `scanned_area_mm2` within the tolerance of the scan.
    pub within_tolerance_fraction: Option<f64>,
    /// The scanned point farthest from the scan.
    pub farthest: Option<ReversePoint>,
}

/// What `pointcloud.deviation` returns. The statistics cover the measured points only, each
/// point counted once (not weighted by area). Each is `null` when no point was measured, never 0.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct PointCloudDeviationResult {
    #[serde(flatten)]
    pub source: DeviationSource,
    /// The body, by name.
    pub body: String,
    /// The faces measured against, or `null` for every face.
    pub faces: Option<Vec<u64>>,
    /// Whether the distances carry a sign.
    pub signed: bool,
    /// What the sign means, or `null` for unsigned distances.
    pub sign_convention: Option<String>,
    /// The tolerance used (mm).
    pub tolerance_mm: f64,
    /// Every n-th point was taken: 1 when every point was.
    pub sample_step: usize,
    /// How many points were taken to measure.
    pub sampled: usize,
    /// With shown_only, points excluded before sampling, regardless of max_samples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<usize>,
    /// With shown_only, active point filter names or visibility if the cloud or its folder is hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out_by: Option<Vec<String>>,
    /// Source point indices in distances order with shown_only and per_point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_indices: Option<Vec<usize>>,
    /// How many of them were measured.
    pub measured: usize,
    /// How many of them could not be measured: `sampled` = `measured` + `failed`.
    pub failed: usize,
    /// The mean of the distances without their sign (mm).
    pub mean_abs_mm: Option<f64>,
    /// The mean of the signed distances (mm), or `null` when unsigned.
    pub mean_signed_mm: Option<f64>,
    /// The root mean square of the distances (mm).
    pub rms_mm: Option<f64>,
    /// The largest distance without its sign among the measured points (mm). It is a sampled
    /// maximum: a point missing from the scan or skipped by sampling may lie farther.
    pub max_abs_mm: Option<f64>,
    /// How many measured points lie within `tolerance_mm` of the body.
    pub within_tolerance: usize,
    /// `within_tolerance` / `measured`.
    pub within_tolerance_fraction: Option<f64>,
    /// With a signed result: how many measured points lie outside the material, inside it and on
    /// its boundary. `null` when unsigned.
    pub outside: Option<usize>,
    pub inside: Option<usize>,
    pub on_boundary: Option<usize>,
    /// The farthest measured points, farthest first.
    pub worst: Vec<DeviationPoint>,
    /// The first points that could not be measured (at most 100), with the reason.
    pub failures: Vec<DeviationFailure>,
    /// With `per_point`: one distance per sampled point, in order (mm, signed as `signed` says),
    /// `null` for a point that could not be measured. Otherwise absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distances: Option<Vec<Option<f64>>>,
    /// With `reverse`: how far the body lies from the scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverse: Option<ReverseDeviation>,
    /// The body's own tolerance (mm): the kernel solves each distance on the exact geometry,
    /// and a point within this distance of a face counts as on it.
    pub body_tolerance_mm: f64,
    /// What makes the result less certain or less complete.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
