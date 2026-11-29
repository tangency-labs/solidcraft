//! How smoothly the patches of a fitted Form meet (#23996): its seams sorted by kind, each kind
//! with the largest normal angle (G1) and curvature jump (G2) along its seams.
//!
//! The numbers are solidcore's ([`crate::kernel::Body::seam_extremes`]); this module only sorts
//! the seams. The kinds come from the body's topology and the cage, never from geometry: a star
//! point is a vertex where other than four seams meet (more than three on an open boundary,
//! where three is the regular count), and a crease is a seam on a creased cage edge.
use super::Definition;
use crate::Result;

/// Stations along each seam, its ends included, so a seam's star-point end is one of them.
pub const STATIONS: usize = crate::kernel::DEFAULT_SAMPLES;

/// Which kind of seam ([`seam_continuity`]), in the order the report lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeamKind {
    /// Neither face touches a star point.
    Regular,
    /// A face of it touches a star point, but the seam does not end at one.
    BesideStarPoint,
    /// The seam ends at a star point.
    EndingAtStarPoint,
    /// The seam lies on a creased cage edge, so it is sharp by design and never flagged.
    Crease,
}

impl SeamKind {
    const ALL: [SeamKind; 4] = [SeamKind::Regular, SeamKind::BesideStarPoint, SeamKind::EndingAtStarPoint, SeamKind::Crease];
}

/// One kind's seams ([`seam_continuity`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SeamKindContinuity {
    pub kind: SeamKind,
    /// Seams of this kind that measured.
    pub seams: usize,
    /// The largest angle between the faces' normals over those seams, degrees.
    pub max_normal_angle_deg: f64,
    /// The largest curvature jump over those seams, 1/mm.
    pub max_curvature_jump_per_mm: f64,
    /// Seams past either of [`thresholds`]; always 0 for creases.
    pub over_threshold: usize,
    /// Seams of this kind of which no station measured.
    pub unmeasured: usize,
}

/// The normal angle (degrees) and curvature jump (1/mm) past which a seam is flagged: Inspect
/// Continuity's defaults, one degree and 1/100 mm.
pub fn thresholds() -> (f64, f64) {
    let defaults = crate::kernel::ContinuityTolerances::default();
    (defaults.angle_deg, defaults.curvature_per_mm)
}

/// The seams between two faces of `body`, the fitted Form of `definition`, one entry per kind
/// that has any, in [`SeamKind`] order. Not measured yet: the test comes first.
pub fn seam_continuity(_definition: &Definition, _body: &crate::kernel::Body, _patch_roots: Option<&[usize]>) -> Result<Vec<SeamKindContinuity>> {
    Ok(Vec::new())
}
