//! How little of an End's end face continued is enough: the distance to where the rails end.
//!
//! The end rib and the cap lie on the end face's surface continued ([`super`]) by a multiple of
//! the blend's size past every side ([`super::EXTENSION_FACTOR`]), a distance taken without
//! looking at the face. A free-form face (a loft's side) continued far past what the blend
//! reaches can get a crease where the continuation starts, and the closed result does not pass
//! the validity check (a surface with a G1 discontinuity across a knot). This gives the
//! distance the blend does need, for a caller that builds such a blend again
//! (`FilletSession::set_short_end_faces`).
//!
//! The rails are not traced yet when the topology continues the end face, so their ends are
//! taken to first order, from the corner's vertex: the blended faces are read as their tangent
//! planes there, the contacts lie in them at the size (a chamfer) or at the size times the
//! cotangent of half the angle between the faces (a ball), and the rails run on from the contacts
//! along the edge to the end face's tangent plane. How far such an end lies off the end face's
//! own surface is what has to be added past its side. The blend's size on top makes up for what
//! the curvature of the faces moves the ends.
//!
//! It never proves that the rails end on the continued face: the trace decides that as before,
//! and a rail that misses it is refused.
//!
//! Not upstream. No recursion.

use crate::blend::fillet_solver::p1::FilletSolver;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, EFF_ZERO};
use crate::nurbs::knots::Side as KnotSide;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
use crate::topology::{edge, vertex, Brep, FaceId, VertexId};

/// Whether how far `surface` is continued changes its shape past its sides: a free-form surface's
/// continuation is a fit of its own, a plane's, cylinder's, cone's, sphere's or torus's is itself.
pub(super) fn is_free_form(surface: &Surface) -> bool {
    !matches!(
        surface.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    )
}

/// The distance the end face `face` has to be continued for the blend `solver` of `size`
/// (`linear`: a chamfer) that ends at the vertex `at` (module docs), at most `asked`; `asked`
/// where it cannot be told.
///
/// # Errors
/// Those of the topology queries, of the evaluations at the vertex and of the closest points.
#[allow(clippy::too_many_arguments)] // the End as `finish_nx1_end` holds it
pub(super) fn needed_extension(
    k: &Kernel,
    target: &mut Brep,
    solver: &FilletSolver,
    face: FaceId,
    at: VertexId,
    size: f64,
    linear: bool,
    asked: f64,
) -> Result<f64> {
    let [Some(first), Some(second)] = solver.edgeuses else {
        return Ok(asked);
    };
    let Some(blended) = eu1::edge(target, first)? else {
        return Ok(asked);
    };
    let interval = edge::interval(target, blended)?;
    let t = if edge::start_vertex(target, blended)? == Some(at) {
        interval.min()
    } else {
        interval.max()
    };
    let options = eu3::BinormalOptions::default();
    let on_first = eu3::evaluate_binormal(k, target, first, t, true, &options)?;
    let on_second = eu3::evaluate_binormal(k, target, second, t, true, &options)?;
    let Some(own) = target.face(face)?.surface.as_ref() else {
        return Ok(asked);
    };
    let from = vertex::point(target, at)?;
    let over = own.natural_uv_domain_with_nurb(k)?;
    let nearest = |p: Point3| own.drop_point::<NoObject>(k, p, &over, &DropPointOptions::default());
    let foot = nearest(from)?;
    if !foot.success {
        return Ok(asked);
    }
    let normal = own.evaluate_normal(k, foot.result_uv, KnotSide::Left, KnotSide::Left)?;
    let along = on_first.tangent.unitize()?;
    let steepness = normal.dot(along);
    // the directions from the edge into the two faces, a half angle apart either side of the ball
    let cos = on_first.binormal.dot(on_second.binormal);
    if steepness.abs() <= EFF_ZERO || 1.0 - cos <= EFF_ZERO {
        return Ok(asked);
    }
    let contact = if linear {
        size
    } else {
        size * ((1.0 + cos).max(0.0) / (1.0 - cos)).sqrt()
    };
    let mut past = 0.0_f64;
    for into in [on_first.binormal, on_second.binormal] {
        let off = into * contact;
        let end = from + off - along * (normal.dot(off) / steepness);
        let foot = nearest(end)?;
        if !foot.success {
            return Ok(asked);
        }
        past = past.max(foot.gap);
    }
    let needed = past + size;
    Ok(if needed < asked { needed } else { asked })
}
