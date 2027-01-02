//! Contract and reply for `annotation.zone` (`cmd/annotation_zone.rs`, #36626): the tolerance zone
//! a feature control frame on the model asks for, as data.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::component::OccurrencePath;

/// What `annotation.zone` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ZoneParams {
    /// The feature control frame.
    pub frame: u64,
    /// One placement of the frame's component: the zone is given where that part stands. Default:
    /// where the frame's face stands.
    #[serde(default)]
    pub occurrence: Option<OccurrencePath>,
}

/// What `annotation.zone` returns. With the status `ok` it has every field that describes the zone;
/// with any other it has `why` and none of them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ZoneResult {
    pub frame: u64,
    /// `ok`; `lost`, `ambiguous`, `suppressed`, `failed` or `unmeasurable` when its face or a datum
    /// isn't found as one flat face (`ambiguous` too when two datum features share a letter,
    /// `unmeasurable` too when a name is found, but not by its exact history); `invalid` when the
    /// frame can't have a zone as it is, such as one with a datum on another component's face;
    /// `not_yet` when a zone like it isn't described yet.
    pub status: String,
    /// Why there is no zone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The datums the frame names, by letters, primary first.
    pub datums: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub zone: Option<ZoneDescription>,
}

/// A tolerance zone where the model puts it, centred on the face. What is `free` may move from
/// there.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ZoneDescription {
    pub shape: ZoneShapeWord,
    /// The whole width in mm: half of it lies on each side of the middle plane.
    pub width_mm: f64,
    pub middle: MiddlePlane,
    /// An angularity's: the angle between the face and its first datum, 0 to 90. It is the model's,
    /// as a frame saves none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    pub covers: CoveredFace,
    /// What the datums hold of the zone, empty without a datum.
    pub held: Vec<ZoneFreedom>,
    /// What they leave free.
    pub free: Vec<ZoneFreedom>,
}

/// The shape of a tolerance zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneShapeWord {
    /// Between two parallel planes.
    BetweenTwoPlanes,
}

/// The plane halfway between a zone's two planes, in the design's frame.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MiddlePlane {
    /// The middle (centroid) of the face's area, in mm.
    pub point: [f64; 3],
    /// Its unit normal, on the side of the face's own, out of the material. For parallelism and
    /// perpendicularity it is at exactly 0° or 90° to the first datum, else it is the face's.
    pub normal: [f64; 3],
}

/// The face a zone is for.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CoveredFace {
    pub body: String,
    /// Its persistent name, as `model.faces` gives it.
    pub face: String,
    /// The occurrences its body is placed through, from the top.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
}

/// One thing of a zone the datums hold or leave free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneFreedom {
    /// Which way the zone faces, altogether.
    Direction,
    /// Only the zone's angle to the datum: it can still `turn` about the datum's normal.
    Angle,
    /// The turn about the datum's normal.
    Turn,
    /// Where the zone lies along its normal.
    Position,
}
