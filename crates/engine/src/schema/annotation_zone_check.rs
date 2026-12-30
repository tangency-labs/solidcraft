//! Contract and reply for `annotation.zone.check` (`cmd/annotation_zone_check.rs`, #36630): whether
//! points measured on a flat face lie within the tolerance a feature control frame asks for.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::annotation_zone::ZoneFreedom;
use super::component::OccurrencePath;
use super::types::Point3;

/// The most points one check takes.
pub const MAX_POINTS: usize = 100_000;
/// The largest coordinate of a point, in mm.
const MAX_COORDINATE: f64 = 1e6;
/// The largest uncertainty of a point, in mm.
const MAX_UNCERTAINTY: f64 = 1000.0;

/// What `annotation.zone.check` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ZoneCheckParams {
    /// The feature control frame.
    pub frame: u64,
    /// Which filters were applied before supplying these points. The checker applies none.
    #[serde(default)]
    #[schemars(schema_with = "super::annotation::filters_schema")]
    pub applied_filters: Vec<solidcraft_doc::annotations::FlatnessFilter>,
    /// One placement of the frame's component: the points were measured on that part. Default:
    /// where the frame's face stands.
    #[serde(default)]
    pub occurrence: Option<OccurrencePath>,
    /// The points measured on the frame's face, in mm in the design's frame, already aligned to the
    /// part's datums as the model has them. At most 100000, each coordinate from -1000000 to
    /// 1000000.
    #[serde(deserialize_with = "points")]
    #[schemars(schema_with = "points_schema")]
    pub points: Vec<Point3>,
    /// How far a measured point can be from the place on the surface it stands for, any way, in mm:
    /// 0 to 1000. The width can then be wrong by twice that. Default: the points count as exact.
    #[serde(default, deserialize_with = "uncertainty")]
    #[schemars(range(min = 0.0, max = 1000.0))]
    pub point_uncertainty_mm: Option<f64>,
}

/// What [`points`] takes: points as elsewhere, each coordinate within [`MAX_COORDINATE`].
fn points_schema(generator: &mut SchemaGenerator) -> Schema {
    let near = json!({"minimum": -MAX_COORDINATE, "maximum": MAX_COORDINATE});
    // The first of these is for a point given as a list, the second for one given as an object.
    let within = json!({"items": near, "properties": {"x": near, "y": near, "z": near}});
    json_schema!({
        "type": "array",
        "items": {"allOf": [generator.subschema_for::<Point3>(), within]},
        "maxItems": MAX_POINTS
    })
}

fn points<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Point3>, D::Error> {
    let value = Value::deserialize(d)?;
    let list = value.as_array().ok_or_else(|| D::Error::custom("must be a list of points"))?;
    if list.len() > MAX_POINTS {
        return Err(D::Error::custom(format!("must have at most {MAX_POINTS} points")));
    }
    let point = |(i, p): (usize, &Value)| {
        serde_json::from_value::<Point3>(p.clone())
            .ok()
            .filter(|p| [p.0.x, p.0.y, p.0.z].iter().all(|c| c.abs() <= MAX_COORDINATE))
            .ok_or_else(|| D::Error::custom(format!("point {i} must be [x, y, z] in mm, each from -{MAX_COORDINATE} to {MAX_COORDINATE}")))
    };
    list.iter().enumerate().map(point).collect()
}

fn uncertainty<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .filter(|x| (0.0..=MAX_UNCERTAINTY).contains(x))
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("must be a number from 0 to {MAX_UNCERTAINTY}"))),
    }
}

/// What `annotation.zone.check` returns. It judges the points given: what lies between them isn't
/// known.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ZoneCheckResult {
    pub frame: u64,
    pub verdict: ZoneVerdict,
    /// Why the verdict is `undecided`. A status of `annotation.zone` when there is no zone to check
    /// against, `unmeasurable` too for a point that can't be measured to the face; else
    /// `filter_mismatch`, `too_few_points`, `off_the_face`, `not_along_the_face`, `missing_sector`, `uncertainty` (the
    /// points' uncertainty covers the limit) or `not_settled` (the tolerance is between the two
    /// bounds the search for the least width stopped at, or closer to the width than the points'
    /// coordinates have digits for).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The same in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The datums the frame names, by letters, primary first.
    pub datums: Vec<String>,
    /// What the datums hold of the zone, as `annotation.zone` says. The zone was turned and moved
    /// only by what they leave `free`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<Vec<ZoneFreedom>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free: Option<Vec<ZoneFreedom>>,
    /// The width the frame allows, in mm.
    pub tolerance_mm: f64,
    /// The least width of a zone, held by the datums as above, that has every point in it, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    /// Only when the search stopped at its limit: the least width is no less than this, in mm, and
    /// no more than `width_mm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_at_least_mm: Option<f64>,
    /// The middle plane of that zone, in the design's frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub middle: Option<FoundPlane>,
    /// How many points were given.
    pub points: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point_uncertainty_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<ZoneCoverage>,
    /// The points farthest from the middle plane, up to 10, the farthest first.
    pub worst: Vec<ZonePoint>,
}

/// Whether the points lie within the tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneVerdict {
    /// They do. The limit itself counts as within.
    Fits,
    /// No zone of the tolerance's width that the datums allow has every point in it.
    DoesNotFit,
    /// It can't be told: `reason` and `why` say what is missing.
    Undecided,
}

/// The middle plane of the zone found for the points.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundPlane {
    /// Its point nearest the middle of the face, in mm.
    pub point: [f64; 3],
    /// Its unit normal, out of the material.
    pub normal: [f64; 3],
}

/// Which parts of the face have a measured point. The box around the face, in its own plane, is cut
/// into 3 by 3 equal parts, and those the face reaches by more than a hundredth of a part count.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ZoneCoverage {
    /// How many of the parts the face reaches, up to 9.
    pub parts: usize,
    /// How many of these have a point.
    pub measured: usize,
    /// For each part without one, a place on the face in it, in mm in the design's frame.
    pub empty: Vec<[f64; 3]>,
}

/// A measured point and its place in the zone found.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ZonePoint {
    /// Its place in the list given, from 0.
    pub index: usize,
    pub point: [f64; 3],
    /// How far it is from the middle plane, in mm: above zero out of the material, below zero into
    /// it. None is more than half of `width_mm` either way.
    pub deviation_mm: f64,
}
