//! The router's measurements ([`solidcraft_kernel_api::Measures`]): a body's volume, area, centre,
//! box, topology counts and inertia, and how far it reaches along a plane's normal or past a point.
//! The build without solidcore measures nothing and refuses.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Measures;
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::pull_side::{FaceFacts, NormalsPast, Pull};
use solidcraft_kernel_api::record::{Plane, Vec3};

pub use solidcraft_kernel_api::measure::{BodyMeasure, MassMeasure, TopoCounts};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Body, KernelError, Result, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The stub build's answer: no kernel measures a body.
#[cfg(not(feature = "solidcore"))]
fn unbuilt(what: &str) -> KernelError {
    KernelError::Failed(format!("{what}: {NO_KERNEL}"))
}

/// Measure a body: volume, area, centre, box and topology counts.
///
/// # Errors
/// A body the kernel cannot measure.
pub fn measure(b: &Body) -> Result<BodyMeasure> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.measure(b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("measure")),
    }
}

/// [`measure`]'s volume, area, centre and box alone, for callers that need no topology counts.
///
/// # Errors
/// A body the kernel cannot measure.
pub fn measure_mass(b: &Body) -> Result<MassMeasure> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.measure_mass(b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("measure_mass")),
    }
}

/// The inertia tensor of `b` about its centre of mass at unit density (mm⁵; world axes, row by
/// row), or `None` where the kernel integrates no exact inertia for that kind of body.
///
/// # Errors
/// A body with no material, or one whose integration is not finite.
pub fn measure_inertia(b: &Body) -> Result<Option<[[f64; 3]; 3]>> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.measure_inertia(b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("measure_inertia")),
    }
}

/// Maximum worker threads used by [`measure_many`] and [`measure_mass_many`].
const MEASURE_THREADS: usize = 16;

/// `f` on every body, on up to [`MEASURE_THREADS`] threads (one body on this thread), results in
/// input order. A body not started before the watch cancelled is a cancelled error.
fn on_each<R: Send>(bodies: &[&Body], f: impl Fn(&Body) -> Result<R> + Sync) -> Vec<Result<R>> {
    let one = |b: &Body| if crate::watch::cancelled() { Err(KernelError::Failed("measure cancelled".into())) } else { f(b) };
    if let [body] = bodies {
        return vec![one(body)];
    }
    crate::map_on_threads(bodies, MEASURE_THREADS, |&b| one(b))
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err(KernelError::Internal("parallel measure worker failed".into()))))
        .collect()
}

/// Every body [`measure`]d, in parallel on desktop, results in input order and the same as
/// measuring them one by one.
#[must_use]
pub fn measure_many(bodies: &[&Body]) -> Vec<Result<BodyMeasure>> {
    on_each(bodies, measure)
}

/// Every body's [`measure_mass`], in parallel on desktop, results in input order and the same as
/// measuring them one by one.
#[must_use]
pub fn measure_mass_many(bodies: &[&Body]) -> Vec<Result<MassMeasure>> {
    on_each(bodies, measure_mass)
}

/// How far `b` reaches along `plane`'s normal, measured from the plane: the least and greatest
/// level of its points, `[low, high]`.
///
/// # Errors
/// A body the kernel cannot measure along a plane (a mesh body).
pub fn levels_along(b: &Body, plane: &Plane) -> Result<[f64; 2]> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.levels_along(b, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("levels_along")),
    }
}

/// [`levels_along`] the plane through `at` square to `dir`: how far `b` reaches along `dir`,
/// measured from `at`.
///
/// # Errors
/// `dir` is not a direction, or [`levels_along`]'s.
pub fn levels_along_direction(b: &Body, at: Vec3, dir: Vec3) -> Result<[f64; 2]> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.levels_along_direction(b, at, dir),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("levels_along_direction")),
    }
}

/// How far `b`'s exact box reaches along `plane`'s normal from it, `[low, high]`: never less than
/// the body's own reach ([`levels_along`]).
///
/// # Errors
/// A body with no exact box.
pub fn box_levels(b: &Body, plane: &Plane) -> Result<[f64; 2]> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.box_levels(b, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("box_levels")),
    }
}

/// Whether a solid's exact box is strictly behind the plane, clear of the half-space,
/// edge-fitting and model tolerances. A mesh or surface never authorizes skipping a cut.
///
/// # Errors
/// A body with no exact box or no available measurement backend.
pub fn box_clear_behind_plane(b: &Body, plane: &Plane) -> Result<bool> {
    if b.is_mesh() || b.is_surface() {
        return Ok(false);
    }
    let bounds = b.exact_bounds()?;
    let clearance = [b.planar_edges_tolerance(), b.tolerance()];
    Ok(bounds.half_space_side(box_levels(b, plane)?, Some(clearance)) == Some(false))
}

/// Whether some of `b` lies more than `tol` past `plane` (along its normal).
///
/// # Errors
/// A body the kernel cannot measure along a plane.
pub fn reaches_past_plane(b: &Body, plane: &Plane, tol: f64) -> Result<bool> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.reaches_past_plane(b, plane, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("reaches_past_plane")),
    }
}

/// How far `b` runs past `end` along `toward` (mm); 0 when none of it lies past.
///
/// # Errors
/// A body the kernel cannot measure (a mesh body).
pub fn reach_past(b: &Body, end: Vec3, toward: Vec3) -> Result<f64> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.reach_past(b, end, toward),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("reach_past")),
    }
}

/// The facts about each face of `b` against `pull`, in the body's face order: how it lies
/// against the pull, its normals' proved angles to it, what keeps it from pulling free and the
/// faces it is tangent to ([`FaceFacts`]).
///
/// # Errors
/// A body the kernel cannot read exactly (a mesh body), a pull with no direction.
pub fn pull_side_facts(b: &Body, pull: &Pull) -> Result<Vec<FaceFacts>> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.pull_side_facts(b, pull),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("pull_side_facts")),
    }
}

/// Whether each face of `b` in `faces` (its face order) has an outward normal that turns more
/// than `angle` (radians) from `pull`'s direction anywhere on it, in order ([`NormalsPast`]).
///
/// # Errors
/// A body the kernel cannot read exactly (a mesh body), a pull with no direction, an angle
/// outside a half turn, a face the body doesn't have.
pub fn normals_past(b: &Body, faces: &[usize], pull: &Pull, angle: f64) -> Result<Vec<NormalsPast>> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.normals_past(b, faces, pull, angle),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("normals_past")),
    }
}

/// Whether face `face` of `b` leans back against a move along `direction` by more than `slack`
/// (radians past square) anywhere on it, for a face [`normals_past`] does not settle (a round, a
/// corner, a ball). `None` where neither is proved.
///
/// # Errors
/// A body the kernel cannot read exactly (a mesh body), a direction with no length, a slack
/// outside a quarter turn, a face the body doesn't have.
pub fn face_leans_back(b: &Body, face: usize, direction: Vec3, slack: f64) -> Result<Option<bool>> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.face_leans_back(b, face, direction, slack),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("face_leans_back")),
    }
}

/// The faces of `b` in the plane `pull` starts from, by the way each faces.
///
/// # Errors
/// A build without a kernel.
pub fn faces_on_pull_plane(b: &Body, pull: &Pull) -> Result<crate::pull_side::PlaneFaces> {
    match which(OpKind::Measure) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.faces_on_pull_plane(b, pull),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("faces_on_pull_plane")),
    }
}
