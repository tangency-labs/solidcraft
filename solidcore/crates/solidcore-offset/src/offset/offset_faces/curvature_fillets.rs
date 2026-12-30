//! (not in the fork, solidcraft#43144) The curvature fillets beside a flat face, told by their
//! shape.
//!
//! The section of a curvature-continuous fillet is no circle, so
//! [`identify_along`](super::identify_along) reads no radius off it, and one read from a file has
//! no definition either: it can not be taken off and put back, and the flat left it behind on a
//! strip of wall. It is known here by what makes it a fillet ([`curvature_fillet`]): it joins the
//! flat to a wall parallel to the move, as far down the wall as in from it, and bends as they do
//! along both contact lines, by a proof over each whole line ([`bends_as_support`], from the net's
//! own rows there; [`g2_all_along`] for a straight line that is none of the net's). A chamfer, an arc
//! or a spline that somebody drew into the flat meets one of the two with a jump and is left to
//! the caller. No section is made again: the surface is moved as it is
//! ([`slide_with_curvature_fillets`](super::slide_with_curvature_fillets)), on an outside corner as
//! on an inside one.

use super::slide::is_upright;
use super::{consumed, face_across, face_edges, holes, OP};
use crate::blend::fillet_section::definition_box::definition_enclosable;
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::query::tangent_edge::{bends_as_support, g2_all_along, Support, G2};
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// The largest angle between a curvature fillet's normal and its neighbour's along a contact line,
/// and the largest jump between their curvatures as a share of one over the fillet's size: the half
/// degree by which SolidCraft calls an edge smooth and its faces alike in curvature. An arc of the
/// fillet's size jumps by the whole.
const ALIKE: f64 = 0.5 * crate::math::PI / 180.0;

/// The largest share of the larger curvature that [`bends_as_beside`] lets the two differ by,
/// however long the edge: under the whole, by which an arc differs from a flat face.
const MOST_ALIKE: f64 = 0.5;

/// The shares of an edge its places are read at.
const PLACES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// The straight move of the flat face `f` of `b` out of the body by `distance`, into it where that is
/// negative; `None` for a face on another surface.
///
/// # Errors
///
/// Those of the topology queries.
pub fn straight_move(b: &Brep, f: FaceId, distance: f64) -> Result<Option<Vec3>> {
    Ok(consumed::plane(b, f)?.map(|p| p.normal * distance))
}

/// Whether curvature fillets lie beside the flat face `picked` of `b`, moved by the part of `by`
/// along its normal ([`curvature_fillet`]), and if so whether the moved plane still crosses every
/// one of them: there the flat moved without them can end on each, trimming it, where past one that
/// fillet is left on a strip of wall. `None` where there are none, or the face is no plane or does
/// not leave it.
///
/// # Errors
///
/// A cancellation; those of the topology queries.
pub fn curvature_fillets_beside(
    k: &Kernel,
    b: &mut Brep,
    picked: FaceId,
    by: Vec3,
) -> Result<Option<bool>> {
    let Some((along, reach, _)) = off_its_plane(b, picked, by)? else {
        return Ok(None);
    };
    let fillets = curvature_fillets(k, b, picked, along, reach)?;
    let past = reach + b.tolerance();
    Ok((!fillets.is_empty()).then(|| fillets.iter().all(|&(_, far)| far > past)))
}

/// The part of `by` along the normal of the flat face `f`: the unit vector it goes along, how far,
/// and whether that is out of the body. `None` where the face is no plane or does not leave it.
pub(super) fn off_its_plane(b: &Brep, f: FaceId, by: Vec3) -> Result<Option<(Vec3, f64, bool)>> {
    let Some(plane) = consumed::plane(b, f)? else {
        return Ok(None);
    };
    let out = plane.normal.dot(by);
    if !out.is_finite() || out.abs() <= b.tolerance() {
        return Ok(None);
    }
    Ok(Some((plane.normal * out.signum(), out.abs(), out > 0.0)))
}

/// The curvature fillets beside the flat face `picked` moved `reach` along the unit vector `along`
/// ([`curvature_fillet`]), each once with the height of its far contact line along the move. A face
/// that cannot be read is none.
///
/// # Errors
///
/// A cancellation; those of the topology queries.
pub(super) fn curvature_fillets(
    k: &Kernel,
    b: &mut Brep,
    picked: FaceId,
    along: Vec3,
    reach: f64,
) -> Result<Vec<(FaceId, f64)>> {
    let mut found: Vec<(FaceId, f64)> = Vec::new();
    for e in face_edges(b, picked)? {
        k.check_cancelled(OP)?;
        if !edge::is_manifold(b, e)? {
            continue;
        }
        let Some(beside) = face_across(b, e, picked)? else {
            continue;
        };
        if beside == picked || found.iter().any(|&(f, _)| f == beside) {
            continue;
        }
        match curvature_fillet(k, b, [picked, beside], e, along, reach) {
            Ok(Some(far)) => found.push((beside, far)),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(found)
}

/// Whether `f`, the face beside the flat face `picked` along `rail`, is a curvature fillet between it
/// and a wall parallel to the move: the height along the move of its other contact line, `None`
/// for any other face. That line runs level with the flat, as far from it as `rail` is from the
/// wall, and along the whole of both lines the fillet bends as the face it runs into
/// ([`bends_as_beside`]). What its ends run into is not asked here: they must slide too.
///
/// # Errors
///
/// Those of the topology queries, the evaluations and the proofs; a cancellation.
fn curvature_fillet(
    k: &Kernel,
    b: &mut Brep,
    [picked, f]: [FaceId; 2],
    rail: EdgeId,
    along: Vec3,
    reach: f64,
) -> Result<Option<f64>> {
    let tol = b.tolerance();
    let Some(flat) = consumed::plane(b, picked)? else {
        return Ok(None);
    };
    if consumed::plane(b, f)?.is_some() {
        return Ok(None);
    }
    // A rolling ball's round that keeps its definition: its section is an arc by that, which jumps by
    // one over its radius. The proof from the net's rows does not read a definition, and the one for
    // two faces of any kind encloses it at every point.
    if b.face(f)?
        .surface
        .as_ref()
        .is_some_and(definition_enclosable)
    {
        return Ok(None);
    }
    for other in face_edges(b, f)? {
        if other == rail || !edge::is_manifold(b, other)? {
            continue;
        }
        let Some(wall) = face_across(b, other, f)?.filter(|&w| w != picked && w != f) else {
            continue;
        };
        let level = along_edge(k, b, other, tol, |p| along.dot(p - flat.origin))?;
        let Some(far) = level.filter(|h| h.abs() > tol) else {
            continue;
        };
        if !is_upright(k, b, wall, along, reach, tol)? {
            continue;
        }
        let flat_wall = consumed::plane(b, wall)?.is_some();
        let (set_back, support) = if let Some(w) = consumed::plane(b, wall)? {
            let off = along_edge(k, b, rail, tol, |p| w.normal.dot(p - w.origin).abs())?;
            (off, on_plane(w))
        } else if let Some(c) = holes::cylinder_of(k, b, wall, tol)? {
            let off = along_edge(k, b, rail, tol, |p| (c.off_axis(p) - c.radius()).abs())?;
            let support = Support::Cylinder {
                origin: c.origin,
                axis: c.axis,
                radius: c.radius,
            };
            (off, support)
        } else {
            continue;
        };
        let size = far.abs();
        if set_back.is_none_or(|near| (near - size).abs() > tol) {
            continue;
        }
        if bends_as_beside(k, b, [f, picked], (rail, flat_wall), &on_plane(flat), size)?
            && bends_as_beside(k, b, [f, wall], (other, flat_wall), &support, size)?
        {
            return Ok(Some(far));
        }
    }
    Ok(None)
}

/// What `read` gives along edge `e`, at its ends and three places between, where that is one value
/// within `tol`.
fn along_edge(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    tol: f64,
    read: impl Fn(Vec3) -> f64,
) -> Result<Option<f64>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let over = edge::interval(b, e)?;
    let mut value = None;
    for share in PLACES {
        let here = read(curve.evaluate_point(k, over.evaluate(share))?);
        let first = *value.get_or_insert(here);
        // (a value that is no number is none)
        let same = (here - first).abs() <= tol;
        if !same {
            return Ok(None);
        }
    }
    Ok(value)
}

/// The plane of a flat face as the surface a fillet runs into.
fn on_plane(p: consumed::Plane) -> Support {
    Support::Plane {
        origin: p.origin,
        normal: p.normal,
    }
}

/// Whether the fillet `f` of size `size` is proved to meet `beside`, the face on the other side of
/// its contact line `e`, smoothly and to bend as it does across the line all along it: both within
/// [`ALIKE`], of `1 / size` for the bend, whatever the edge's length. `beside` lies on `support`.
///
/// A fillet's contact line is a line of its net, and there the net's first rows tell
/// ([`bends_as_support`]). Any other line takes the proof for two faces of any kind
/// ([`g2_all_along`]), but only a line between two flat walls, `straight`: the cost of that proof grows
/// with the net's degrees and the turn of the line, to minutes round a boss. A turning line that is
/// none of the net's is not proved, and the fillet is left to the caller.
fn bends_as_beside(
    k: &Kernel,
    b: &mut Brep,
    [f, beside]: [FaceId; 2],
    (e, straight): (EdgeId, bool),
    support: &Support,
    size: f64,
) -> Result<bool> {
    // the proofs read both faces' UV curves: made where the body lacks them
    for face in [f, beside] {
        let _ = edge::uv_trim_curve_of_surface(k, b, e, Some(face))?;
    }
    if let Some(proved) = bends_as_support(k, b, e, f, support, ALIKE, ALIKE / size)? {
        return Ok(proved);
    }
    if !straight {
        return Ok(false);
    }
    // The proof takes a share of the larger curvature, or of one over the edge's length where both
    // are flatter. The face beside is straight across the line, so the jump is the fillet's own
    // bend there, and under a share of less than the whole only the length can let it pass: at
    // `ALIKE length / size` that is a jump of `ALIKE / size`, and at a smaller share a smaller one.
    let length = crate::mass::integrator::properties::edge_length(k, b, e, 1e-6)?;
    let jump = (ALIKE * length / size).min(MOST_ALIKE);
    Ok(g2_all_along(k, b, e, ALIKE, jump)? == Some(G2::Continuous))
}
