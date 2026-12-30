//! The facts about each face of a body against a pull ([`Measures::pull_side_facts`]):
//! solidcore's [`solidcore_ops::pull_side`], with each face's surface as [`face_surface`] reads
//! it. Nothing is measured here: the surfaces and the pull are handed to solidcore as they are.
//!
//! [`Measures::pull_side_facts`]: solidcraft_kernel_api::Measures::pull_side_facts

use solidcore_ops::face_surface::Analytic;
use solidcore_ops::pull_side as ps;
use solidcore_record::Vec3;
use solidcraft_kernel_api::pull_side::{Catch, FaceFacts, Lie, NormalsPast, PlaneFaces, Pull, Shape, Tangent};

use crate::{Body, FaceSurface, KernelError, Result};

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

/// The analytic surface of each face of `b`, in record order: exactly as the record holds it
/// (`surface_of`), never a torus recognised by fitting a spline, so the facts are read from
/// surfaces that are what they say.
fn surfaces(b: &Body) -> Vec<Option<Analytic>> {
    (0..b.face_count()).map(|k| analytic(crate::surface_kind::surface_of(b.record(), k))).collect()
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
/// [`KernelError::Failed`] for a mesh body; why solidcore can't take an exact body's record;
/// solidcore's refusal of a pull with no direction and its failure, a caught panic as
/// [`KernelError::Internal`].
pub fn pull_side_facts(b: &Body, pull: &Pull) -> Result<Vec<FaceFacts>> {
    let form = b.ops_body_result("pull side", || KernelError::Failed("pull side: the body has no exact faces".into()))?;
    let (body, order) = &*form;
    let side = body.pull_side(order, &surfaces(b), &ops_pull(pull, b.size())).map_err(|e| crate::body::ops_failure("pull side", e))?;
    Ok(side.faces.into_iter().map(facts).collect())
}

/// The faces of `b` in the plane `pull` starts from, over the body's box, by the way each faces.
///
/// # Errors
/// [`KernelError::Invalid`] for a pull with no direction, as [`pull_side_facts`] refuses it;
/// [`KernelError::Failed`] for a mesh body; why solidcore can't take an exact body's record, and
/// its failure.
pub fn faces_on_pull_plane(b: &Body, pull: &Pull) -> Result<PlaneFaces> {
    let form = b.ops_body_result("pull side", || KernelError::Failed("pull side: the body has no exact faces".into()))?;
    let (body, order) = &*form;
    let on = body.faces_on_plane(order, &surfaces(b), &ops_pull(pull, b.size())).map_err(|e| crate::body::ops_failure("pull side", e))?;
    let faces = on.faces.ok_or_else(|| KernelError::Invalid("pull side: a pull with no direction".into()))?;
    Ok(PlaneFaces { count: faces.count(), along: faces.along, against: faces.against })
}

/// Whether face `face` of `b` leans back against a move along `direction` by more than `slack`
/// (radians past square) anywhere on it: solidcore's [`solidcore_ops::Body::face_leans_back`].
///
/// # Errors
/// [`KernelError::Failed`] for a mesh body; why solidcore can't take an exact body's record;
/// solidcore's refusal of a face the body doesn't have, a direction with no length or a slack
/// outside a quarter turn, and its failure, a caught panic as [`KernelError::Internal`].
pub fn face_leans_back(b: &Body, face: usize, direction: Vec3, slack: f64) -> Result<Option<bool>> {
    let form = b.ops_body_result("pull side", || KernelError::Failed("pull side: the body has no exact faces".into()))?;
    let (body, order) = &*form;
    let surface = analytic(crate::surface_kind::surface_of(b.record(), face));
    body.face_leans_back(order, face, surface, arr(direction), slack).map_err(|e| crate::body::ops_failure("pull side", e))
}

/// Whether each face of `b` in `faces` (record face indices) has an outward normal that turns
/// more than `angle` (radians) from `pull`'s direction anywhere on it, in order: solidcore's
/// [`solidcore_ops::Body::normals_past`], a face it proves neither for [`NormalsPast::Unknown`].
///
/// # Errors
/// [`KernelError::Failed`] for a mesh body; why solidcore can't take an exact body's record;
/// solidcore's refusal of a face the body doesn't have, a pull with no direction or an angle
/// outside a half turn, and its failure, a caught panic as [`KernelError::Internal`].
pub fn normals_past(b: &Body, faces: &[usize], pull: &Pull, angle: f64) -> Result<Vec<NormalsPast>> {
    let form = b.ops_body_result("pull side", || KernelError::Failed("pull side: the body has no exact faces".into()))?;
    let (body, order) = &*form;
    let found = body.normals_past(order, faces, arr(pull.direction), angle).map_err(|e| crate::body::ops_failure("pull side", e))?;
    Ok(found
        .faces
        .into_iter()
        .map(|p| match p {
            Some(ps::NormalPast::Somewhere { point }) => NormalsPast::Somewhere { point: Vec3::new(point[0], point[1], point[2]) },
            Some(ps::NormalPast::Nowhere) => NormalsPast::Nowhere,
            None => NormalsPast::Unknown,
        })
        .collect())
}
