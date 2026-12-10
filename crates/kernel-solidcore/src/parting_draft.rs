//! How a draft away from a parting plane treats each face of a body (Parting Draft): solidcore's
//! [`solidcore_ops::parting_draft`], with each face's surface as [`face_surface`] reads it.
//! Nothing is measured here: the surfaces and the plane are handed to solidcore as they are.

use solidcore_ops::parting_draft::{self as pd, Parting, Surface};
pub use solidcore_ops::parting_draft::{Done, PartingSide, Pull, Role, Why};
use solidcore_record::Vec3;

use crate::{Body, FaceSurface, KernelError, Result, face_surface};

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// `s` as solidcore's Parting Draft takes it.
fn surface(s: Option<FaceSurface>) -> Surface {
    match s {
        Some(FaceSurface::Plane { normal, point }) => Surface::Plane { normal: arr(normal.vec()), point: arr(point) },
        Some(FaceSurface::Cylinder { origin, axis, radius }) => Surface::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        Some(FaceSurface::Cone { apex, axis, .. }) => Surface::Cone { apex: arr(apex), axis: arr(axis.vec()) },
        Some(FaceSurface::Sphere { center, .. }) => Surface::Sphere { center: arr(center) },
        Some(FaceSurface::Torus { center, axis, major, minor }) => Surface::Torus { center: arr(center), axis: arr(axis.vec()), major, minor },
        None => Surface::Other,
    }
}

/// The surface of each face of `b`, in record order.
fn surfaces(b: &Body) -> Vec<Surface> {
    (0..b.face_count()).map(|k| surface(face_surface(b, k))).collect()
}

/// The parting plane through `origin`, square to the unit `normal`; a round's axis within
/// `on_plane` (mm) of it lies in it.
fn parting(origin: Vec3, normal: Vec3, on_plane: f64) -> Parting {
    Parting { origin: arr(origin), normal: arr(normal), on_plane }
}

/// What a draft away from the plane through `origin` square to the unit `normal` does with a
/// face of surface `s`, from the surface alone: drafted, left alone, natural draft, or refused
/// unless it already has the draft.
#[must_use]
pub fn parting_role(s: Option<FaceSurface>, origin: Vec3, normal: Vec3, on_plane: f64) -> Role {
    pd::role(&surface(s), &parting(origin, normal, on_plane))
}

/// How many faces of `b` lie in the plane through `origin` square to the unit `normal`.
#[must_use]
pub fn parting_faces_in(b: &Body, origin: Vec3, normal: Vec3, on_plane: f64) -> usize {
    pd::faces_in(&surfaces(b), &parting(origin, normal, on_plane))
}

/// Whether face `k` of `b` is shaped as a full-round end: a cylinder tangent to two planes on
/// opposite sides of it.
#[must_use]
pub fn parting_full_round(b: &Body, k: usize) -> bool {
    pd::full_round_shape(&surfaces(b), k)
}

/// Whether directions `a` and `b` point to the same side.
#[must_use]
pub fn same_side(a: Vec3, b: Vec3) -> bool {
    pd::same_side(arr(a), arr(b))
}

impl Body {
    /// How a draft away from the plane through `origin` square to the unit `normal` treats each
    /// face of this body, one side of the plane (`pull`): the faces that can't be drafted, with
    /// why, and when there are none, what is done with each, by record face index. `kept` are
    /// the faces kept exactly as drawn; a round's axis within `on_plane` (mm) of the plane lies
    /// in it. Exact, from the faces' surfaces and solidcore's queries; never a mesh.
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body, a record solidcore can't take and solidcore's
    /// failure.
    pub fn parting_draft_side(&self, origin: Vec3, normal: Vec3, on_plane: f64, pull: Pull, kept: &[usize]) -> Result<PartingSide> {
        let Some(form) = self.ops_body() else {
            return Err(KernelError::Failed("parting draft: the body has no exact faces".into()));
        };
        let (body, order) = &*form;
        body.parting_draft_side(order, &surfaces(self), &parting(origin, normal, on_plane), &pull, kept)
            .map_err(|e| KernelError::Failed(format!("parting draft: {e}")))
    }
}
