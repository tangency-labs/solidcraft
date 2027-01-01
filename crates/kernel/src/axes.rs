//! The router's faces about an axis and surfaces carried on
//! ([`solidcraft_kernel_api::SurfaceAxes`]): a face's section by a plane through its axis, the
//! axis faces share, how faces lie about an axis, points round one, the levels where a line meets
//! a surface carried on, whether two surfaces are one, the faces beside a face and the draft of
//! the walls round it. The build without solidcore answers none of them.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use cad_geom::Aabb3;
use solidcraft_kernel_api::FaceExact;
use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::SurfaceAxes;
use solidcraft_kernel_api::face_surface::FaceSurface;
use solidcraft_kernel_api::record::brep::Surface;
use solidcraft_kernel_api::record::{Plane, Vec2, Vec3};

pub use solidcraft_kernel_api::axes::{AxialPiece, AxisSpread, CommonAxis};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Body, Result, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The body's outer radius along an axis, laid into the sketch plane.
/// `None` if a tilted body exceeds the exact section budget.
pub fn spun_profile(body: &Body, origin: Vec3, direction: Vec3, plane: &Plane, intervals: u16) -> Result<Option<Vec<Vec<Vec2>>>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.spun_profile(body, origin, direction, plane, intervals),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("spun_profile: {NO_KERNEL}"))),
    }
}

/// The section of face `face` of `body` by `plane` when its surface is one of revolution the
/// record holds and the plane holds its axis wherever it passes the body's box. `Ok(None)` for any
/// other face or plane, a plane face, a mesh body or an index out of range; `Ok(Some(vec![]))`
/// when the plane misses the face.
///
/// # Errors
/// The kernel's failure to box the body, cross an edge with the plane or place a point on the face.
pub fn axial_face_section(body: &Body, face: usize, plane: &Plane) -> Result<Option<Vec<AxialPiece>>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.axial_face_section(body, face, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("axial_face_section: {NO_KERNEL}"))),
    }
}

/// [`axial_face_section`], and a plane face too: the line where `plane` meets it, when its normal
/// lies in `plane`.
///
/// # Errors
/// As [`axial_face_section`].
pub fn revolved_face_section(body: &Body, face: usize, plane: &Plane) -> Result<Option<Vec<AxialPiece>>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.revolved_face_section(body, face, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("revolved_face_section: {NO_KERNEL}"))),
    }
}

/// Gives the ends of `pieces`, the [`revolved_face_section`]s of `body`'s faces by one plane,
/// that lie within a few model tolerances of each other one shared point, in place, so two faces
/// that find their shared vertex each from its own edge give one point. A mesh body, and the build
/// without solidcore, move nothing.
pub fn weld_section_ends(body: &Body, pieces: &mut [AxialPiece]) {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.weld_section_ends(body, pieces),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("weld_section_ends", ()),
    }
}

/// The axis faces `faces` (each a body and a face of it; several bodies may take part) are all
/// revolved about, within the zone tolerance over each body's exact box.
///
/// # Errors
/// An index past a body's faces, a mesh body, or the kernel's failure to box a body.
pub fn common_axis(faces: &[(&Body, usize)]) -> Result<CommonAxis> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.common_axis(faces),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("common_axis: {NO_KERNEL}"))),
    }
}

/// The axis `body` is a whole solid of revolution about, as a point on it and its unit direction:
/// every face turned about it or a plane square to it, and the shell closed, so a turn about it
/// leaves the space the body fills as it was. `Ok(None)` for any other body, such as one turned
/// only part of the way round (a half cylinder) or a sheet.
///
/// # Errors
/// A mesh body, or the kernel's failure to box the body.
pub fn revolution_axis(body: &Body) -> Result<Option<([f64; 3], [f64; 3])>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.revolution_axis(body),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("revolution_axis: {NO_KERNEL}"))),
    }
}

/// How faces `faces` of `body` lie about the line through `on` along `dir`: their least and
/// greatest distance from it, the widest turn about it they leave empty, and the most their normal
/// leans along it, sampled on their exact edges and surfaces.
///
/// # Errors
/// A mesh body, a face that is not there, an edge or surface that does not evaluate, an axis that
/// is not finite or of no length.
pub fn faces_about_axis(body: &Body, faces: &[usize], on: Vec3, dir: Vec3) -> Result<AxisSpread> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.faces_about_axis(body, faces, on, dir),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("faces_about_axis: {NO_KERNEL}"))),
    }
}

/// How far `body` goes round the line through `on` along `axis` from the side `towards` lies on: the
/// greatest angle (radians, right-hand rule) at a vertex or where an exact edge or an exact face stops
/// rising. A whole turn when a curved face, or an edge that is curved or beside one, crosses that side,
/// or when an edge or a face can't be read; a flat face with straight edges across it counts by its
/// corners.
///
/// # Errors
/// A mesh body, an axis or point that is not usable, or the kernel's stop.
pub fn farthest_turn_about(body: &Body, on: Vec3, axis: Vec3, towards: Vec3) -> Result<f64> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.farthest_turn_about(body, on, axis, towards),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("farthest_turn_about: {NO_KERNEL}"))),
    }
}

/// `count` points `radius` from the line through `on` along `dir`, at `level` along it from `on`,
/// evenly round it: where to probe the material round a hole. `None` for a number that is not
/// finite or a `dir` of no length.
#[must_use]
pub fn points_round_axis(on: Vec3, dir: Vec3, level: f64, radius: f64, count: usize) -> Option<Vec<Vec3>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.points_round_axis(on, dir, level, radius, count),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("points_round_axis", None),
    }
}

/// The levels along `plane`'s normal where the line through each of `points` along it meets
/// `surface` carried on without end (a torus: the span of its bounding sphere): where an extrusion
/// over those points must run to reach it. Empty for a plane that spans none.
#[must_use]
pub fn extended_levels(surface: &FaceSurface, plane: &Plane, points: &[Vec3]) -> Vec<f64> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.extended_levels(surface, plane, points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("extended_levels", Vec::new()),
    }
}

/// As [`extended_levels`], and for a torus the meetings with its tube in place of its bounding
/// span. Empty for a plane that spans none.
#[must_use]
pub fn meeting_levels(surface: &FaceSurface, plane: &Plane, points: &[Vec3]) -> Vec<f64> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.meeting_levels(surface, plane, points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("meeting_levels", Vec::new()),
    }
}

/// [`meeting_levels`] for the single line through `on` along `dir`: the levels along `dir`, from
/// `on`. `None` for a `dir` that is no direction.
#[must_use]
pub fn meeting_levels_on_axis(surface: &FaceSurface, on: Vec3, dir: Vec3) -> Option<Vec<f64>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.meeting_levels_on_axis(surface, on, dir),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("meeting_levels_on_axis", None),
    }
}

/// Whether `a` and `b` are one surface within `tol` inside `region`, the box of the faces
/// compared. A surface or box the kernel refuses is not one surface with any.
#[must_use]
pub fn same_surface(a: &FaceSurface, b: &FaceSurface, tol: f64, region: &Aabb3) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.same_surface(a, b, tol, region),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("same_surface", false),
    }
}

/// Whether two faces' exact surfaces, of bodies any kernel holds, are one surface within `tol`.
#[must_use]
pub fn same_exact_surface(a: &FaceExact, b: &FaceExact, tol: f64) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.same_exact_surface(a, b, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("same_exact_surface", false),
    }
}

/// Whether the record surface `surface` is one of revolution about the line through `origin`
/// along `axis`, within `tol` over `reach`.
#[must_use]
pub fn turns_about(surface: &Surface, origin: Vec3, axis: Vec3, tol: f64, reach: f64) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.turns_about(surface, origin, axis, tol, reach),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("turns_about", false),
    }
}

/// The faces of `body` that share an edge with face `face`, each once, in face order (none for a
/// face out of range, and never `face` itself).
#[must_use]
pub fn face_neighbours(body: &Body, face: usize) -> Vec<usize> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.face_neighbours(body, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("face_neighbours", Vec::new()),
    }
}

/// The draft the faces beside the planar face `face` of `body` follow it with: `Some(Some(a))`
/// when they all lean by one angle `a` (radians), `Some(None)` when they do not. `None` when
/// `face` is not a plane (or out of range, or of a mesh body).
#[must_use]
pub fn walls_draft_to(body: &Body, face: usize) -> Option<Option<f64>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.walls_draft_to(body, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("walls_draft_to", None),
    }
}
