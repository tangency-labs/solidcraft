//! The facts about each face of a body against a pull ([`Measures::pull_side_facts`]):
//! solidcore's [`solidcore_ops::pull_side`], with each face's surface as [`face_surface`] reads
//! it. Nothing is measured here: the surfaces and the pull are handed to solidcore as they are.
//!
//! [`Measures::pull_side_facts`]: solidcraft_kernel_api::Measures::pull_side_facts

use solidcore_ops::face_surface::Analytic;
use solidcore_ops::pull_side as ps;
use solidcore_record::Vec3;
use solidcraft_kernel_api::pull_side::{Catch, FaceFacts, Lie, Pull, Shape, Tangent};

use crate::{Body, FaceSurface, KernelError, Result, face_surface};

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// `s` as solidcore's analytic surface; `None` for any other surface.
fn analytic(s: Option<FaceSurface>) -> Option<Analytic> {
    Some(match s? {
        FaceSurface::Plane { normal, point } => Analytic::Plane { point: arr(point), normal: arr(normal.vec()) },
        FaceSurface::Cylinder { origin, axis, radius } => Analytic::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        FaceSurface::Cone { apex, axis, half_angle } => Analytic::Cone { apex: arr(apex), axis: arr(axis.vec()), half_angle },
        FaceSurface::Sphere { center, radius } => Analytic::Sphere { centre: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => Analytic::Torus { centre: arr(center), axis: arr(axis.vec()), major, minor },
    })
}

/// The analytic surface of each face of `b`, in record order.
fn surfaces(b: &Body) -> Vec<Option<Analytic>> {
    (0..b.face_count()).map(|k| analytic(face_surface(b, k))).collect()
}

fn ops_pull(pull: &Pull, size: f64) -> ps::Pull {
    ps::Pull { origin: arr(pull.origin), direction: arr(pull.direction), on_plane: pull.on_plane, size }
}

/// solidcore's facts as the interface's.
fn facts(f: ps::FaceFacts) -> FaceFacts {
    FaceFacts {
        lie: match f.lie {
            ps::Lie::Along => Lie::Along,
            ps::Lie::Across => Lie::Across,
            ps::Lie::CutThroughAxis => Lie::CutThroughAxis,
            ps::Lie::RoundAcross => Lie::RoundAcross,
            ps::Lie::Other => Lie::Other,
        },
        shape: match f.shape {
            ps::Shape::Plane => Shape::Plane,
            ps::Shape::Cylinder => Shape::Cylinder,
            ps::Shape::Cone => Shape::Cone,
            ps::Shape::Sphere => Shape::Sphere,
            ps::Shape::Torus => Shape::Torus,
            ps::Shape::Other => Shape::Other,
        },
        normals: f.normals,
        catch: match f.catch {
            ps::Catch::Free => Catch::Free,
            ps::Catch::Overhang => Catch::Overhang,
            ps::Catch::Hole => Catch::Hole,
            ps::Catch::FacesBack => Catch::FacesBack,
        },
        tangent: f.tangent.into_iter().map(|t| Tangent { face: t.face, shares_edge: t.shares_edge }).collect(),
        plane: f.plane,
        full_round: f.full_round,
    }
}

/// The facts about each face of `b` against `pull`, by record face index.
///
/// # Errors
/// [`KernelError::Failed`] for a mesh body, a record solidcore can't take, a pull with no
/// direction and solidcore's failure.
pub fn pull_side_facts(b: &Body, pull: &Pull) -> Result<Vec<FaceFacts>> {
    let Some(form) = b.ops_body() else {
        return Err(KernelError::Failed("pull side: the body has no exact faces".into()));
    };
    let (body, order) = &*form;
    let side = body.pull_side(order, &surfaces(b), &ops_pull(pull, b.size())).map_err(|e| KernelError::Failed(format!("pull side: {e}")))?;
    Ok(side.faces.into_iter().map(facts).collect())
}

/// How many faces of `b` are planes lying in the plane `pull` starts from.
///
/// # Errors
/// None in practice: a body with no exact faces has none.
pub fn faces_on_pull_plane(b: &Body, pull: &Pull) -> Result<usize> {
    Ok(ps::faces_on_plane(&surfaces(b), &ops_pull(pull, b.size())))
}
