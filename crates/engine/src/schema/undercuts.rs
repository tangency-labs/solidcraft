//! Contract and reply types for `inspect.undercuts` in `cmd/undercuts.rs` (#39288).

use std::num::NonZeroU64;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::Direction3;

/// `inspect.undercuts`: which areas of a body can't come free along a pull direction.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndercutsParams {
    /// The body to check (default: the only visible solid body).
    #[serde(default)]
    pub body: Option<String>,
    /// The pull direction, not zero (default `[0, 0, 1]`). The part is pulled both ways along
    /// it. Give all its digits: a wall, flat or curved, more than 0.000001 radians off it is no
    /// longer upright.
    #[serde(default)]
    pub pull: Option<Direction3>,
    /// The most steps the check may take; the faces it doesn't reach are listed under
    /// `unchecked`. It doesn't bound the whole time: the faces' own areas and boxes are read
    /// first and are not counted. Reading the faces themselves counts, millions of steps for a
    /// cone, ball, ring or free-form face, and comes before the first face is judged.
    #[serde(default)]
    pub max_steps: Option<NonZeroU64>,
}

/// The areas of the whole body in mm², by group. A face whose area isn't known is in none.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UndercutAreas {
    /// Comes free along the pull.
    pub side_a: f64,
    /// Comes free against the pull.
    pub side_b: f64,
    /// Runs along the pull and comes free at least one way.
    pub straight: f64,
    /// Can't come free.
    pub undercut: f64,
    /// An undercut no larger than the method's own error, or under 1% of a face that is neither
    /// flat nor a round cylinder: it may be real or not.
    pub possible_undercut: f64,
    /// Lies in a hollow without a way out.
    pub sealed: f64,
    /// Not known.
    pub unchecked: f64,
    /// Whether any of these areas is approximate.
    pub approximate: bool,
}

/// A face with an area that can't come free, or may not.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UndercutFace {
    /// The face's index, as in `model.faces`.
    pub face: usize,
    /// The area that can't come free, in mm².
    pub area_mm2: f64,
    /// The whole face's area in mm².
    pub face_area_mm2: f64,
    /// A point of that area, which can be used as a face pick.
    pub at: [f64; 3],
    /// The faces found above or below it, by index. A face may block itself.
    pub blocked_by: Vec<usize>,
    /// Whether the face's areas are approximate.
    pub approximate: bool,
    /// An estimate, not a bound, of how far off `area_mm2` is, in mm²: 0 when it is exact,
    /// `null` when it could not be worked out, and on every face that is neither flat nor a round
    /// cylinder.
    pub error_estimate_mm2: Option<f64>,
}

/// Why a face, or part of one, could not be judged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UncheckedReason {
    /// The face or one of its edges can't be read, or its outline has a gap; or it is a curved face
    /// that would need too many flat pieces, by itself or with the body's others.
    Unreadable,
    /// Its outline doesn't match its surface or its area, or what could be read of a curved face
    /// doesn't add up to it.
    NotCovered,
    /// A face that is itself unchecked may block it.
    BehindUnchecked,
    /// The limit on the work ran out first.
    WorkLimit,
}

/// A face, or part of one, that could not be judged.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UncheckedFace {
    /// The face's index, as in `model.faces`.
    pub face: usize,
    /// The area not judged in mm², `null` when the face's area isn't known.
    pub area_mm2: Option<f64>,
    /// Why.
    pub reason: UncheckedReason,
}

/// A face with some free area where "free" is coarser than usual.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CoarserFace {
    /// The face's index, as in `model.faces`.
    pub face: usize,
    /// "Free" means free down to this size on this face, in mm.
    pub free_tolerance_mm: f64,
}

/// `inspect.undercuts`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Undercuts {
    /// The body checked.
    pub body: String,
    /// The pull, as a unit direction.
    pub pull: [f64; 3],
    /// The areas by group.
    pub areas_mm2: UndercutAreas,
    /// The faces with an area that can't come free.
    pub undercuts: Vec<UndercutFace>,
    /// The faces to look at: the area found may be a real undercut or the method's own error.
    pub possible_undercuts: Vec<UndercutFace>,
    /// The faces of hollows without a way out, by index.
    pub sealed: Vec<usize>,
    /// The faces, or parts of faces, that could not be judged.
    pub unchecked: Vec<UncheckedFace>,
    /// "Free" means free down to this size, in mm, always 0.004. It is the finest promise, not one
    /// for the whole body: for each face in `coarser_faces` only the size given there holds, so read
    /// both. Beside a sharp inner corner or a round face a wider strip of a wall can be missed.
    pub free_tolerance_mm: f64,
    /// The faces with some free area where "free" is coarser than that: cones, balls, rings and
    /// free-form faces with 0.2 or a little more, what lies near them, and tall walls that lean a
    /// little off the pull.
    pub coarser_faces: Vec<CoarserFace>,
    /// The steps the check took.
    pub steps: u64,
    /// The limit on the work ran out. `unchecked` may still be empty, when only the work on the
    /// errors was left: read `complete`.
    pub limit_reached: bool,
    /// Every face was judged and the limit was not reached.
    pub complete: bool,
    /// The verdict: `complete`, and nothing undercut, possibly undercut or sealed.
    pub clear: bool,
}
