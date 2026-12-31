//! Contract and result types for `inspect.scan_deviation` in `cmd/scan_deviation.rs`.

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::point_cloud_deviation::{PointCloudDeviationResult, faces, faces_schema, max_samples, max_samples_schema};
use super::surface_analysis::Analysis;
use super::types::LengthExpr;

/// Colour a scan, a mesh body, by the distance of its vertices to the exact trimmed faces of a CAD
/// body. View state: no geometry changes and no undo step. Both keep their current placements.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = needs_two_bodies)]
pub struct ScanDeviationKeys {
    /// The scan, a placed mesh body, by name. Needed unless `clear` is true.
    #[serde(default)]
    pub mesh: Option<String>,
    /// The body to measure against, by name. A mesh body is refused. Needed unless `clear` is true.
    #[serde(default)]
    pub body: Option<String>,
    /// Measure against only these faces of the body, by index as `model.faces` lists them.
    /// Default: every face. Distances to a face set have no sign.
    #[serde(default, deserialize_with = "faces")]
    #[schemars(schema_with = "faces_schema")]
    pub faces: Option<Vec<u64>>,
    /// Distances up to this have the one middle colour and count as within tolerance: a number in
    /// the design's length unit, or an expression. 0.0001 to 1000 mm (default 0.1 mm).
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    /// Where the colours end: a number in the design's length unit, or an expression. More than
    /// `tolerance`, up to 1e6 mm. Default: the largest distance measured.
    #[serde(default)]
    pub end: Option<LengthExpr>,
    /// The most vertices measured: 1 to 2000000 (default 2000000). A larger scan is measured at
    /// every n-th vertex, and the others are drawn hatched.
    #[serde(default, deserialize_with = "max_samples")]
    #[schemars(schema_with = "max_samples_schema")]
    pub max_samples: Option<f64>,
    /// `true` also measures from the body to the scan, kept apart from the scan's own distances.
    /// Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// Turn the map off.
    #[serde(default)]
    pub clear: Option<bool>,
}

/// `inspect.scan_deviation` parameters: [`ScanDeviationKeys`] with both bodies, or `clear`.
#[derive(Debug)]
pub struct ScanDeviationParams(pub ScanDeviationKeys);

impl<'de> Deserialize<'de> for ScanDeviationParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let keys: ScanDeviationKeys = super::path_de::deserialize_value(&value).map_err(|e| D::Error::custom(super::check::located(&e)))?;
        if keys.clear != Some(true) && (keys.mesh.is_none() || keys.body.is_none()) {
            return Err(D::Error::custom(whole("give the scan `mesh` and the `body` to measure against")));
        }
        Ok(ScanDeviationParams(keys))
    }
}

impl JsonSchema for ScanDeviationParams {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ScanDeviationParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        ScanDeviationKeys::json_schema(generator)
    }
}

fn needs_two_bodies(schema: &mut Schema) {
    let given = serde_json::json!({"type": "string"});
    schema.insert(
        "anyOf".into(),
        serde_json::json!([
            {"required": ["clear"], "properties": {"clear": {"const": true}}},
            {"required": ["mesh", "body"], "properties": {"mesh": given, "body": given}}
        ]),
    );
}

/// What `inspect.scan_deviation` returns: the map on, and what was measured.
#[derive(Default, Serialize, JsonSchema)]
pub struct ScanDeviationResult {
    /// The analysis on now, or `null` after `clear`.
    pub analysis: Option<Analysis>,
    /// The scan and the body, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The faces measured against. Absent for every face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<Vec<usize>>,
    /// Half the width of the middle colour's band (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tolerance_mm: Option<f64>,
    /// Where the colours end (mm). Absent until the map is measured, when no `end` was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_mm: Option<f64>,
    /// `true`: the app is measuring beside its window, and `measured` is `null`. Ask
    /// `pointcloud.deviation` for the numbers, or run this again once it is done.
    pub measuring: bool,
    /// What was measured, as `pointcloud.deviation` replies.
    pub measured: Option<PointCloudDeviationResult>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
