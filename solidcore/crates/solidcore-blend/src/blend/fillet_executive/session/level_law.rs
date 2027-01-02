//! Where a variable round's law levels off past its edge (not upstream,
//! tangency-labs/solidcraft#43473).
//!
//! The faces of a part cut down from a much larger block keep the block's planes, and the round is
//! traced over the whole of them, tens of edge lengths past a short edge. The law continued that
//! far is no radius of the round: a line's falls below 0 or grows past the faces, and a cubic's
//! reaches thousands of times the round's. So where the planes reach that far, the law levels off
//! ([`LevelOff`]), past the last place the end faces need it.
//!
//! How far that is follows from the end. Where a flat face ends the edge and nothing of the body is
//! near on its other side, the round stops at that face, and no point of it lies further past the
//! edge's end than its rails do: not at all where the face is square to the edge, further where it
//! leans outward. Past any other end the law goes on as it is.

use super::trace_reach::{largest_law_radius, leaving_tangent, straight_side};
use crate::blend::band_room::plane_normal;
use crate::blend::fillet_law::{FilletLaw, FilletLawKind, LevelOff};
use crate::blend::fillet_standard_solver::p1::VariableRadiusFs;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, EFF_ZERO_RAD};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{brep, edge, face, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::fillet_executive::session::level_law::level_past_ends";

/// How many edge lengths past an end the planes must reach for the law to level off. The trace
/// always looked for its place on the edge that far past it, and no further.
const FAR: f64 = 2.0;

/// The law's own parameter moves on by this many edge lengths while it levels off
/// ([`LevelOff::over`]). MEASURED on 240 random parts of one to three radii: a tenth, a quarter and
/// a half all build every one.
const OVER: f64 = 0.25;

/// The filleted edge and the two surfaces beside it.
pub(super) struct FarPlanes<'a> {
    /// The edge's curve.
    pub(super) curve: &'a Curve,
    /// The edge's interval on it.
    pub(super) interval: Extent1d,
    /// The base surfaces of the solver's offsets.
    pub(super) bases: [&'a Surface; 2],
    /// The two faces beside the edge.
    pub(super) faces: [Option<FaceId>; 2],
    /// The tangent of half the angle between the faces.
    pub(super) half_tan: f64,
    /// The distance between the edge's ends.
    pub(super) length: f64,
    /// How far the trace runs past a surface's own domain, as a share of it.
    pub(super) factor: f64,
}

/// Sets where the law of `vr` levels off past the ends of `edge_id`, and tells whether it does:
/// only a law that may ([`FilletLaw::may_level`]) and that is not [`straight_with_corners`], of a
/// straight edge between two planes that both reach more than [`FAR`] edge lengths past one of its
/// ends, and past an end that a flat face makes ([`stops_at_a_flat_face`]).
///
/// `needed` is how far past an end, in the edge's parameter, the rails meet the sides of the end
/// face (`along_edge_reach`); `None` for a law that outgrows them, which is left as it is.
///
/// # Errors
///
/// Those of the topology, the surfaces' evaluation and the law's.
pub(super) fn level_past_ends(
    k: &Kernel,
    target: &Brep,
    vr: &mut VariableRadiusFs,
    edge_id: EdgeId,
    planes: &FarPlanes<'_>,
    needed: Option<f64>,
) -> Result<bool> {
    let law_ivl = vr.fillet_law_interval();
    let size = law_ivl.length();
    let Some(needed) = needed else {
        return Ok(false);
    };
    let measurable = size > 0.0 && planes.length > 0.0 && planes.length.is_finite();
    if !vr.law.may_level
        || !measurable
        || law_ivl != planes.interval
        || !straight_side(planes.curve, planes.length)
        || straight_with_corners(&vr.law, &law_ivl, vr.law_orientation)?
        || !planes.reach_far(k)?
    {
        return Ok(false);
    }
    let (Some(start), Some(end)) = edge::start_end_vertices(target, edge_id)? else {
        return Ok(false);
    };
    if start == end {
        return Ok(false);
    }
    // the round's rails lie within this of the end's corner, and the round between them
    let stretch = Extent1d::from_min_max(law_ivl.min() - needed, law_ivl.max() + needed);
    let rail = largest_law_radius(vr, &stretch, 0.0)? / planes.half_tan;
    let near = rail + needed * planes.length / size;
    let tol = vr.curve_based.solver.approx_tol_3d;
    let stops = |v| -> Result<bool> {
        stops_at_a_flat_face(k, target, edge_id, planes.faces, v, near, tol)
    };
    let before = stops(start)?.then_some(law_ivl.min() - needed);
    let after = stops(end)?.then_some(law_ivl.max() + needed);
    if before.is_none() && after.is_none() {
        return Ok(false);
    }
    vr.law.level = Some(LevelOff {
        before,
        after,
        over: OVER * size,
    });
    Ok(true)
}

/// Whether `law` is straight between corners. Its round is built in pieces from corner to corner,
/// each on one cone, and ended where the piece's own line runs out of radius, so the line continued
/// without end does no harm. Levelled, the piece would be no cone past the edge.
fn straight_with_corners(law: &FilletLaw, edge: &Extent1d, reverse: bool) -> Result<bool> {
    let FilletLawKind::BSpline { law_curve, .. } = &law.kind else {
        return Ok(false);
    };
    Ok(law_curve.degree()? == 1 && !law.corner_parameters(edge, reverse)?.is_empty())
}

impl FarPlanes<'_> {
    /// Whether both surfaces are planes and both reach more than [`FAR`] edge lengths past the
    /// same end of the edge, as far as the trace runs on them.
    fn reach_far(&self, k: &Kernel) -> Result<bool> {
        let ends = [
            self.curve.evaluate_point(k, self.interval.min())?,
            self.curve.evaluate_point(k, self.interval.max())?,
        ];
        let [start, end] = ends;
        let along = (end - start) / self.length;
        let mut least = [f64::INFINITY; 2];
        for surface in self.bases {
            if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
                return Ok(false);
            }
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            if !domain.is_bounded() {
                continue;
            }
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for corner in [
                domain.min,
                domain.max,
                Point2::new(domain.min.x, domain.max.y),
                Point2::new(domain.max.x, domain.min.y),
            ] {
                let s = (surface.evaluate_point(k, corner)? - start).dot(along);
                (lo, hi) = (lo.min(s), hi.max(s));
            }
            let run_on = self.factor * (hi - lo);
            let past = [run_on - lo, hi + run_on - self.length];
            for (l, p) in least.iter_mut().zip(past) {
                *l = l.min(p);
            }
        }
        Ok(least.into_iter().any(|p| p > FAR * self.length))
    }
}

/// Whether the round of `edge_id` stops at `v` at one flat face: three edges and three faces meet
/// there, the third face is a plane that crosses the edge, and no face of the body comes within
/// `near` of `v` on the far side of that plane. That half of the ball about `v` is then all outside
/// the body or all inside it, so the round, which lies in the ball there, ends on the plane.
///
/// `tol` is what a face may lie past the plane and still be on it. Decided by enclosures: a face
/// none is known for counts as one that comes near.
fn stops_at_a_flat_face(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    beside: [Option<FaceId>; 2],
    v: VertexId,
    near: f64,
    tol: f64,
) -> Result<bool> {
    let [Some(one), Some(other)] = beside else {
        return Ok(false);
    };
    let faces = vertex::faces(target, v)?;
    if faces.len() != 3
        || !faces.contains(&one)
        || !faces.contains(&other)
        || vertex::edges(target, v, None)?.len() != 3
    {
        return Ok(false);
    }
    let Some(&across) = faces.iter().find(|&&f| f != one && f != other) else {
        return Ok(false);
    };
    let (Some(normal), Some(along)) = (
        plane_normal(k, target, across)?,
        leaving_tangent(k, target, edge_id, v)?,
    ) else {
        return Ok(false);
    };
    let outward = if normal.dot(along) > 0.0 {
        -normal
    } else {
        normal
    };
    let crosses = outward.dot(along) < -EFF_ZERO_RAD;
    if !crosses {
        return Ok(false);
    }
    let corner = vertex::point(target, v)?;
    let tol = 2.0 * tol.max(vertex::tolerance(target, v)?);
    for f in brep::faces(target, None)? {
        k.check_cancelled(OP)?;
        if f == across {
            continue;
        }
        let Some(hulls) = face_hulls(k, target, f)? else {
            return Ok(false);
        };
        let mut all = Extent3d::new();
        let mut past = false;
        for points in &hulls {
            for &p in points {
                all.add_point(p);
                let on_this_side = (p - corner).dot(outward) <= tol;
                past |= !on_this_side;
            }
        }
        if past && all.may_reach_point(corner, near) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Points whose convex hull holds the face `f`: of a plane, those of its edges, a straight edge's
/// its two ends and another's the corners of its certified box; of any other surface the corners of
/// its certified box over the face. `None` where no such box is known.
fn face_hulls(k: &Kernel, target: &Brep, f: FaceId) -> Result<Option<Vec<Vec<Point3>>>> {
    let Some(surface) = target.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        let Some(domain) = face::p1::certified_uv_trim_domain(k, target, f)? else {
            return Ok(None);
        };
        let held = surface.certified_bounding_box(k, &domain)?;
        return Ok(held.map(|b| vec![corners(&b)]));
    }
    let mut hulls = Vec::new();
    for e in face::edges(target, f, None, false, None)? {
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(None);
        };
        let interval = edge::interval(target, e)?;
        let ends = vec![
            curve.evaluate_point(k, interval.min())?,
            curve.evaluate_point(k, interval.max())?,
        ];
        let chord = match ends.as_slice() {
            &[a, b] => a.distance(b),
            _ => 0.0,
        };
        if straight_side(curve, chord) {
            hulls.push(ends);
        } else if let Some(held) = curve.certified_bounding_box(k, &interval)? {
            hulls.push(corners(&held));
        } else {
            return Ok(None);
        }
    }
    Ok(Some(hulls))
}

/// The corners of a box.
fn corners(b: &Extent3d) -> Vec<Point3> {
    let (lo, hi) = (b.min, b.max);
    (0..8)
        .map(|i| {
            let pick = |bit: u32, lo: f64, hi: f64| if i & bit == 0 { lo } else { hi };
            Point3::new(
                pick(1, lo.x, hi.x),
                pick(2, lo.y, hi.y),
                pick(4, lo.z, hi.z),
            )
        })
        .collect()
}
