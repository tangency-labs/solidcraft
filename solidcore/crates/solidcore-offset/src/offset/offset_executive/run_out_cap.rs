//! Not upstream: the small flat a round is ended by where it runs out, used up by an inset
//! (solidcraft#25734).
//!
//! Upstream: none (solidcore-native).
//!
//! **The event.** A round R along the curved edge of a flat F runs past a corner onto the flat N
//! beside it. Its tangent line T on F, a circle, never reaches N, so the round is ended there by a
//! plane face C between T, N and R itself: a face of three edges. Its inset C' is bounded by F',
//! N' and R'. R' touches F' along T', the image of T, and rises from there to N'. So C' is widest
//! on F', from T' to N', and once T' has reached N' in the plane of C' nothing of it is left: F',
//! N' and R' meet in the point where T' crosses N', before they come to C'.
//!
//! **How it is decided**, from the surfaces, before anything is built. R is a torus, so T' is a
//! circle in F' and its points in the planes of C' and N' are worked out in closed form. C' is
//! empty where its point of T' is no deeper under N' than the body's tolerance.
//!
//! **What is built.** C joins the executive's collapsed faces and gets no offset. No two of its
//! neighbours are mated across it, as each two of them meet in an edge of their own already. Those
//! three edges end in the point where T' crosses N', worked out here: R' only touches F' there, so
//! their offsets don't fix it. The edges along C, shrunk to that point, are squeezed out as the
//! ends of an eliminated strip are.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::consumed::plane;
use super::eliminated_strip::neighbour;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::exact::circle_round_torus;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::p2 as face;
use crate::topology::{vertex, Brep, EdgeId, FaceId, VertexId};

/// The least sine of the angle between two planes that cross.
const CROSSES: f64 = 1.0e-6;

/// The centre, in the flat of outward normal `flat`, of the circle in which the convex round on
/// face `f` touches it at `at`; `None` where `f` is no torus that lies so, or none that keeps an
/// inset by `d`.
fn foot_centre(b: &Brep, f: FaceId, flat: Vec3, at: Point3, d: f64) -> Result<Option<Point3>> {
    let Some(surface) = face::surface(b, f)? else {
        return Ok(None);
    };
    let (centre, axis, minor) = match AnalyticSupport::of(surface).map(|a| a.implicit()) {
        Some(Implicit::Torus {
            centre,
            axis,
            minor,
            ..
        }) => (centre, axis, minor),
        _ => match circle_round_torus(surface)? {
            Some((centre, axis, _, minor)) => (centre, axis, minor),
            None => return Ok(None),
        },
    };
    let depth = (at - centre).dot(flat);
    let lies = axis.cross(flat).length() <= CROSSES * axis.length()
        && (depth - minor).abs() <= 10.0 * b.tolerance();
    Ok((lies && minor > d).then(|| centre + flat * depth))
}

/// The points in which the plane through `on` of normal `wall` cuts the circle about `centre` of
/// the square radius `square` in the flat of normal `flat`.
fn crossings(centre: Point3, square: f64, flat: Vec3, on: Point3, wall: Vec3) -> Vec<Point3> {
    // in the flat's plane: `u` across the wall, `v` along it
    let u = wall - flat * wall.dot(flat);
    let rate = u.length();
    if rate <= CROSSES {
        return Vec::new();
    }
    let u = u * (1.0 / rate);
    let v = flat.cross(u);
    let x = (on - centre).dot(wall) / rate;
    let rest = square - x * x;
    if rest <= 0.0 {
        return Vec::new();
    }
    let y = rest.sqrt();
    vec![centre + u * x + v * y, centre + u * x - v * y]
}

/// The vertex edges `e` and `f` share, if they share one only.
fn shared(b: &Brep, e: EdgeId, f: EdgeId) -> Result<Option<VertexId>> {
    let ends = |e| -> Result<[Option<VertexId>; 2]> {
        Ok([edge::start_vertex(b, e)?, edge::end_vertex(b, e)?])
    };
    let others = ends(f)?;
    let mut found = None;
    for v in ends(e)?.into_iter().flatten() {
        if others.contains(&Some(v)) && found.replace(v).is_some() {
            return Ok(None);
        }
    }
    Ok(found)
}

/// Whether only `faces` stand at vertex `v`.
fn only(b: &Brep, v: VertexId, faces: [FaceId; 3]) -> Result<bool> {
    let at = vertex::faces(b, v)?;
    Ok(at.iter().all(|f| faces.contains(f)) && faces.iter().all(|f| at.contains(f)))
}

/// The end of a round that an inset uses up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct UsedUp {
    /// Its corners.
    pub(super) corners: [VertexId; 3],
    /// Where its neighbours' offsets meet.
    pub(super) point: Point3,
}

/// Face `p` where it is the flat end of a round that an inset by `d` leaves nothing of (the module
/// notes); `unmoved` are the faces the offset leaves in place, `tan_tol_deg` is the tangency
/// tolerance. `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries, the tangency test and the evaluations.
pub(super) fn used_up(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<UsedUp>> {
    let Some(cap) = plane(b, p)? else {
        return Ok(None);
    };
    // on the body's outside, where `plane` gives the normal out of the material
    let Some(fu) = face::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    let &[lu] = b.faceuse(fu)?.loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, lu)?;
    if !outside || uses.len() != 3 {
        return Ok(None);
    }
    let mut beside = Vec::new();
    for u in uses {
        let Some((e, f)) = neighbour(b, p, u)? else {
            return Ok(None);
        };
        if unmoved.contains(&f) {
            return Ok(None);
        }
        beside.push((e, f));
    }
    let &[a, m, z] = beside.as_slice() else {
        return Ok(None);
    };
    if a.1 == m.1 || m.1 == z.1 || z.1 == a.1 {
        return Ok(None);
    }
    for [(e1, f1), (e2, f2), (er, round)] in [
        [a, m, z],
        [m, a, z],
        [m, z, a],
        [z, m, a],
        [z, a, m],
        [a, z, m],
    ] {
        let (Some(flat), Some(side)) = (plane(b, f1)?, plane(b, f2)?) else {
            continue;
        };
        let (Some(foot), Some(corner), Some(top)) =
            (shared(b, e1, er)?, shared(b, e1, e2)?, shared(b, e2, er)?)
        else {
            continue;
        };
        if !(only(b, foot, [p, f1, round])?
            && only(b, corner, [p, f1, f2])?
            && only(b, top, [p, f2, round])?)
        {
            continue;
        }
        let tolerance = b.tolerance();
        let at = b.vertex(foot)?.point;
        // convex at the flat and at the side: the end's corners lie inside each
        if (side.origin - at).dot(side.normal) <= tolerance
            || (flat.origin - b.vertex(top)?.point).dot(flat.normal) <= tolerance
        {
            continue;
        }
        let Some(centre) = foot_centre(b, round, flat.normal, at, d)? else {
            continue;
        };
        if !runs_in_front(k, b, [f1, round], foot, cap.normal, tan_tol_deg)? {
            continue;
        }
        // T' in the plane of C', the point nearest the end
        let square = (at - centre).dot(at - centre);
        let centre = centre - flat.normal * d;
        let behind = at - cap.normal * d;
        let near = |a: &Point3, b: &Point3| a.distance(behind).total_cmp(&b.distance(behind));
        let Some(met) = crossings(centre, square, flat.normal, behind, cap.normal)
            .into_iter()
            .min_by(near)
        else {
            continue;
        };
        let wall = side.origin - side.normal * d;
        if (wall - met).dot(side.normal) > tolerance {
            return Ok(None);
        }
        // and T' on N', the first from there on along the round
        let ahead = |p: &Point3| (*p - met).dot(cap.normal);
        return Ok(crossings(centre, square, flat.normal, wall, side.normal)
            .into_iter()
            .filter(|p| ahead(p) >= -tolerance)
            .min_by(|a, b| ahead(a).total_cmp(&ahead(b)))
            .map(|point| UsedUp {
                corners: [foot, corner, top],
                point,
            }));
    }
    Ok(None)
}

/// Whether `faces` run smoothly into each other along an edge from vertex `from` that sets out on
/// the outward side of the end of normal `cap`: the round is on that side of its end.
fn runs_in_front(
    k: &Kernel,
    b: &mut Brep,
    faces: [FaceId; 2],
    from: VertexId,
    cap: Vec3,
    tan_tol_deg: f64,
) -> Result<bool> {
    let at = b.vertex(from)?.point;
    for e in vertex::edges(b, from, None)? {
        let on = edge::faces(b, e, None)?;
        if !faces.iter().all(|f| on.contains(f)) {
            continue;
        }
        let Some(&u) = edge::edgeuses(b, e, None, None)?.first() else {
            return Ok(false);
        };
        if !eu2::is_tangent_sector(k, b, u, tan_tol_deg, false, true)? {
            return Ok(false);
        }
        let starts = edge::start_vertex(b, e)? == Some(from);
        let near = edge::interval(b, e)?.evaluate(if starts { 0.125 } else { 0.875 });
        let next = eu2::binormal_ignoring_status(k, b, u, near, false)?.point;
        return Ok((next - at).dot(cap) > 0.0);
    }
    Ok(false)
}
