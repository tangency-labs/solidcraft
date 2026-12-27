//! Contract for `solid.parting_draft` (`cmd/parting_draft.rs`). It replies with the feature
//! reply, [`super::features::FeatureResult`], and what it did with each face
//! ([`PartingDraftResult`]).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::features::FeatureResult;

use super::types::{AngleExpr, FaceRef, FeatureCommon, PlaneParam, feature_common};

/// How the walls are drafted.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PartingDraftMethod {
    /// Both sides grow to one outline at the parting line. The side that needs more growth
    /// keeps its size at the far end. The draft adds material.
    Enlarge,
    /// The walls keep their size at the parting line and get smaller toward the far ends. The
    /// draft removes material.
    Shrink,
}

/// Draft every wall of a body away from a parting plane, on both sides, with no face picking.
/// `body_names` (with `split`) names the side on the plane's normal first, then the other.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartingDraftParams {
    /// The parting plane. Each side is drafted away from it. A plane that misses the body is
    /// refused; one on a face of it (a flat-back pattern) drafts the whole body away from it.
    pub plane: PlaneParam,
    /// The angle on the side the plane normal points to, more than 0 deg and less than 45 deg.
    pub angle: AngleExpr,
    /// The angle on the opposite side, in the same range. Omit to use `angle` on both sides.
    #[serde(default)]
    pub angle2: Option<AngleExpr>,
    /// How the walls are drafted. Default: enlarge.
    #[serde(default)]
    pub method: Option<PartingDraftMethod>,
    /// Split the part into two bodies at the parting plane, one for each side. Default: false (one body).
    #[serde(default)]
    pub split: Option<bool>,
    /// The body to draft, by name. Default: the only body.
    #[serde(default)]
    pub body: Option<String>,
    /// Keep undrafted: faces left exactly as drawn (a cored bore, a machined face), picked by a
    /// point on each, at most 1000; empty is the same as none. A kept face tangent to a drafted
    /// wall is refused. Default: none.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub exclude: Option<Vec<FaceRef>>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// What `solid.parting_draft` returns: the feature reply, and what it did with each face.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PartingDraftResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// What it did with each face of the body before it.
    pub faces: PartingDraftFaces,
}

/// What Parting Draft did with each face of the body before it, by face name. A face the plane
/// cut is listed once, under the first list it belongs to on either side.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct PartingDraftFaces {
    /// Faces kept exactly as drawn (Keep undrafted).
    pub kept: Vec<String>,
    /// Walls tilted by the angle.
    pub drafted: Vec<String>,
    /// Full rounds remade to follow the walls drafted on both sides of them: a new round tangent
    /// to both drafted walls, its tip where it was.
    pub followed: Vec<String>,
    /// Faces that already had the angle's draft, kept as they were: tapered planes, cones
    /// drafted before, domes, and rounds riding drafted planes.
    pub kept_taper: Vec<String>,
    /// Rounds cut through their axis by the parting plane, which have natural draft, and holes
    /// and inside rounds cut through their axis, left as drawn (the reply's `note` names the
    /// features that may need a core).
    pub natural_draft: Vec<String>,
    /// Tops and bottoms (planes that face along the pull), left as they were.
    pub left_alone: Vec<String>,
}
