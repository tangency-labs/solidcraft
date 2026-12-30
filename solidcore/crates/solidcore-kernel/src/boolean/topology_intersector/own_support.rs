//! Not upstream: a curvature-continuous round and a surface it rounds off to (one of its two
//! supports) meet along the round's contact edge alone, which is decided from the round's
//! definition before the face pair is intersected.
//!
//! A round of order 2 or more leaves its support as the third or a higher power of the
//! distance from the contact edge (a lead-in as the fourth), so it stays within the
//! intersection tolerance of it over a strip that is wide beside the tolerance (MEASURED 0.3
//! wide for a lead-in that reaches 7, at 5e-6). There the two surfaces' crossing is fixed only
//! to that strip. The marching found curves anywhere in it: some ended inside both faces, some
//! met none of the other pairs' curves, so the merge was refused or kept faces that bound no
//! material, and the tangent tracer could run for an hour on one pair.
//!
//! Such a pair turns up whenever a tool's face lies on the plane or the round wall a round was
//! made on: a slot cut beside a rounded boss, a rib put on the plate it stands on. The contact
//! edge is an edge of the round's face, and the round's neighbour across it meets the tool
//! too: coincident with the tool's face it imprints the edge, crossing it there it cuts it. So the pair
//! itself adds nothing, and makes no curve, no edge and no vertex definition.
//!
//! The decision ([`touches_at_its_foot`]) is a certificate over the round's face, not a sample
//! and not the marching's result:
//! - the other face's surface is one of the definition's two supports, a plane, a cylinder or a
//!   cone, to rounding ([`same_support`]). A surface that only lies near the support crosses
//!   the round for real, and is intersected as before;
//! - the round's face is cut by one line across the section, `w` from the contact edge, and past
//!   that into pieces, halved until each is decided. Between the edge and the line the round is
//!   within the smaller zone tolerance of the two faces of the support, its net's error counted:
//!   there the two are one place for the merge, which is the contact edge's own strip;
//! - each piece past the line is clear of the support by more than its net's certified distance
//!   from the definition and the rounding above, so they do not meet there; or it is within the
//!   zone tolerance as the strip is, and no farther from the edge than four of its widths. The
//!   net ripples about its definition by up to its bound, so no one line parts the two kinds
//!   all along the round. The bound is under half the zone, so a small enough piece is one kind
//!   or the other, and a round that bends back to its support is neither.
//!
//! **The support's edges.** An edge of the tool on the support runs under the round within the
//! tolerance for as long as the strip is wide, so the curve in which the round meets the tool's
//! face across that edge is read as running along it from the contact edge on, though the round
//! lifts off it there. By the same certificate the round meets the support, and so that edge,
//! on the contact edge alone. Where the curve leaves the tool's face at the end of that run, the
//! face and the round have no more in common than the point on the contact edge: the run is
//! dropped, and that point kept ([`drop_runs_on_own_support`]). A single point found on such an
//! edge under the inside of the round is dropped as well. Where the curve goes on inside the
//! face the run stays: the edge the curve makes there begins at the contact edge, and the run
//! is its first part.
//!
//! Both bounds are [`off_surface_range`]'s, the Bernstein coefficients of the support's equation
//! over the net's own patch with their rounding counted. Where a piece stays neither (a net
//! fitted too loosely, a round that bends back to its support), the pair is intersected as before.
//!
//! A circular round (order 1) leaves its support as the square of the distance. Its strip is
//! some hundredths wide and the marching finds the contact, so it is left to that.

use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, EFF_ZERO};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{NOW, NOZ};
use crate::surface::implicit::{off_surface_range, AnalyticSupport, Implicit};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::edge;
use crate::topology::face::p4::vertices;
use crate::topology::proto_topology::p2::ProtoBrep;
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;
use super::curved_strip::{edge_of, net_cut, net_of, remove_run};
use super::p1::ignore_soft;
use super::p2::IntersectorBrepP2;

const OP: &str = "boolean::topology_intersector::own_support::touches_own_support";

/// The pair as (round, support) when one of the two faces is a curvature-continuous round's, the
/// other lies on a surface it rounds off to, and they meet along the round's contact edge alone
/// (module docs).
///
/// # Errors
///
/// Those of the topology reads and of [`off_surface_range`]; cancellation.
pub(super) fn touches_own_support<O: Copy>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    [f1, f2]: [O; 2],
) -> Result<Option<(O, O)>> {
    #[cfg(test)]
    if k.strip_probe.lock().is_ok_and(|p| p.keeps_own_support) {
        return Ok(None);
    }
    let zone = |f: O| ProtoBrep::topology_tolerance(brep, f);
    let (Some(z1), Some(z2)) = (zone(f1), zone(f2)) else {
        return Ok(None);
    };
    let zone = z1.min(z2);
    for pair @ (round, support) in [(f1, f2), (f2, f1)] {
        let Some((b, EntityRef::Face(face))) = ClassGeometry::topology_entity(brep, round) else {
            continue;
        };
        let face = b.face(face)?;
        let other = brep
            .face_surface(support)
            .flatten()
            .and_then(|s| ClassGeometry::surface(brep, s));
        if let (Some(round), Some(other)) = (face.surface.as_ref(), other) {
            if touches_at_its_foot(k, round, &face.uv_domain, other, zone)? {
                return Ok(Some(pair));
            }
        }
    }
    Ok(None)
}

/// Drops the runs of a curve along an edge that lies on a round's own support, where the round
/// only stands within the tolerance over that edge, down to the points on the round's own edges
/// they end at, and the single points on such an edge inside the round (module docs, "The
/// support's edges"). `touching` are the pairs [`touches_own_support`] found. Returns the
/// number of runs and points dropped.
///
/// # Errors
///
/// Those of the topology walks; cancellation.
pub(super) fn drop_runs_on_own_support<O: ClassObject + PartialEq>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    intersections: &mut [FacePairIntersection<O>],
    touching: &[(O, O)],
    tol: f64,
) -> Result<usize> {
    let mut dropped = 0;
    for &(round, support) in touching {
        for (f1, f2, are_coincident, fi, points) in &mut *intersections {
            let side_is_1 = *f2 == round;
            if *are_coincident || !(side_is_1 || *f1 == round) {
                continue;
            }
            k.check_cancelled(OP)?;
            let side = if side_is_1 { *f1 } else { *f2 };
            if !of_one_body(brep, side, support) {
                continue;
            }
            // the points found alone
            let mut kept = Vec::new();
            for p in core::mem::take(points) {
                if in_face(k, brep, round, p)? && on_boundary_with(k, brep, side, support, p)? {
                    dropped += 1;
                } else {
                    kept.push(p);
                }
            }
            *points = kept;
            for ci in 0..fi.cc1.len().min(fi.cc2.len()) {
                let mut runs = Vec::new();
                if let (Some(c1), Some(c2)) = (fi.cc1.get(ci), fi.cc2.get(ci)) {
                    let (on_side, on_round) = if side_is_1 { (c1, c2) } else { (c2, c1) };
                    let size = on_side.size().min(on_round.size());
                    let outside = |l: Option<usize>| -> Result<bool> {
                        match l.filter(|&l| l < size) {
                            Some(l) => {
                                Ok(on_side.at(l)?.mid.point_class() == PointClassType::Unknown)
                            }
                            None => Ok(true),
                        }
                    };
                    for l in 0..size {
                        let mid = &on_side.at(l)?.mid;
                        if mid.point_class() != PointClassType::Edge
                            || on_round.at(l)?.mid.point_class() != PointClassType::Face
                            || !outside(l.checked_sub(1))?
                            || !outside(l.checked_add(1))?
                        {
                            continue;
                        }
                        if !mid
                            .object()
                            .map_or(Ok(false), |o| bounds(brep, o, support))?
                        {
                            continue;
                        }
                        let run = on_round.at(l)?;
                        let mut ends = Vec::new();
                        for (end, t) in [
                            (&run.start, run.interval.min()),
                            (&run.end, run.interval.max()),
                        ] {
                            if matches!(
                                end.point_class(),
                                PointClassType::Edge | PointClassType::Vertex
                            ) {
                                if let Some(curve) =
                                    on_round.curve().and_then(|c| ClassGeometry::curve(brep, c))
                                {
                                    ends.push(curve.evaluate_point(k, t)?);
                                }
                            }
                        }
                        runs.push((l, ends));
                    }
                }
                for (l, ends) in runs.into_iter().rev() {
                    remove_run(fi, [ci, l, l], side_is_1, tol)?;
                    dropped += 1;
                    for p in ends {
                        if !points.iter().any(|q| q.distance(p) <= tol) {
                            points.push(p);
                        }
                    }
                }
            }
        }
    }
    Ok(dropped)
}

/// Whether two faces are of one body.
fn of_one_body<O: Copy>(brep: &impl IntersectorBrepP2<O>, f1: O, f2: O) -> bool {
    let body = |f: O| match ClassGeometry::topology_entity(brep, f) {
        Some((b, EntityRef::Face(_))) => Some(b),
        _ => None,
    };
    matches!((body(f1), body(f2)), (Some(a), Some(b)) if core::ptr::eq(a, b))
}

/// Whether `object` is an edge or a vertex of the face `f` of its own body.
fn bounds<O: ClassObject>(brep: &impl IntersectorBrepP2<O>, object: O, f: O) -> Result<bool> {
    let Some((b, EntityRef::Face(f))) = ClassGeometry::topology_entity(brep, f) else {
        return Ok(false);
    };
    if let Some(e) = edge_of(brep, b, object) {
        return Ok(edge::faces(b, e, None)?.contains(&f));
    }
    match ClassGeometry::topology_entity(brep, object) {
        Some((ob, EntityRef::Vertex(v))) if core::ptr::eq(ob, b) => {
            Ok(vertices(b, f, None, false, None)?.contains(&v))
        }
        _ => Ok(false),
    }
}

/// What `p` is on of the face `f`, within its zone tolerance.
fn place<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    f: O,
    p: Point3,
) -> Result<Option<PointClassification<O>>> {
    let Some(tol) = ProtoBrep::topology_tolerance(brep, f) else {
        return Ok(None);
    };
    let mut class = PointClassification::new(tol);
    let done = brep.face_point_3d_classify(k, f, p, tol, true, &mut class, None);
    Ok(ignore_soft(done)?.map(|_| class))
}

/// Whether `p` is inside the face `f`, off its edges.
fn in_face<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    f: O,
    p: Point3,
) -> Result<bool> {
    Ok(place(k, brep, f, p)?.is_some_and(|c| c.point_class() == PointClassType::Face))
}

/// Whether `p` is on an edge or a vertex of the face `f` that also bounds the face `with`.
fn on_boundary_with<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    f: O,
    with: O,
    p: Point3,
) -> Result<bool> {
    match place(k, brep, f, p)?.and_then(|c| c.object()) {
        Some(object) => bounds(brep, object, with),
        None => Ok(false),
    }
}

/// The most halvings of the strip's width.
const HALVINGS: usize = 24;
/// The most cuts of the rest of the round.
const CUTS: usize = 4096;
/// How many strips from the contact edge a part of the rest may still be near the support.
const STRIPS: f64 = 4.0;
/// A part of the rest taller than this share of its way from the contact edge is cut across,
/// a thinner one along. A lead-in's distance grows by an eighth over it.
const THIN: f64 = 0.03;

/// The certificate (module docs) for the round's face over `domain` of `round` and the surface
/// `other`, of two faces with the zone tolerance `zone`.
fn touches_at_its_foot(
    k: &Kernel,
    round: &Surface,
    domain: &Extent2d,
    other: &Surface,
    zone: f64,
) -> Result<bool> {
    let SurfaceKind::ProceduralBlend(blend) = round.kind() else {
        return Ok(false);
    };
    if blend.def.order < 2 {
        return Ok(false);
    }
    let Some(equation) = AnalyticSupport::of(other).map(|s| s.implicit()) else {
        return Ok(false);
    };
    if !matches!(equation, Implicit::Plane { .. } | Implicit::Cone { .. }) {
        return Ok(false);
    }
    let Some((net, net_bound)) = net_of(round) else {
        return Ok(false);
    };
    let mut region = None;
    for (foot, support) in [0.0, 1.0].into_iter().zip(blend.supports()) {
        if AnalyticSupport::of(support).is_none() {
            continue;
        }
        let region = match &region {
            Some(region) => region,
            None => match hull_of(&net, domain) {
                Some(hull) => region.insert(hull),
                None => return Ok(false),
            },
        };
        let Some(apart) = same_support(support, other, region) else {
            continue;
        };
        // the section runs from its foot on the first support to the one on the second as the
        // definition's second parameter runs from 0 to 1: a part of the face's domain is given
        // by its share across, from the face's end nearer the foot, and its share along
        let to_foot = |p: Point2| (blend.definition_parameters(p).y - foot).abs();
        let (lo, hi) = (domain.min(), domain.max());
        let from_lo = to_foot(lo) <= to_foot(hi);
        let range = |across: [f64; 2], along: [f64; 2]| -> Option<[f64; 2]> {
            let at = |i: usize| {
                let (c, l) = if from_lo {
                    (across[i], along[i])
                } else {
                    (1.0 - across[1 - i], along[i])
                };
                let [x, y] = if blend.def.swapped { [c, l] } else { [l, c] };
                Point2::new(lo.x + x * (hi.x - lo.x), lo.y + y * (hi.y - lo.y))
            };
            let part = Extent2d::from_points(at(0), at(1));
            let cut = BSplineSurface::from_nurb(net_cut(&net, &part)?, true);
            // (a bound that cannot be made decides nothing)
            off_surface_range(&cut, &equation, &net).ok().flatten()
        };
        let error = net_bound + apart;
        if error >= 0.5 * zone {
            return Ok(false);
        }
        let near = |[_, most]: [f64; 2]| most + error <= zone;
        let whole = [0.0, 1.0];
        let mut w = 0.5 / STRIPS;
        let mut halvings = 0;
        while !range([0.0, w], whole).is_some_and(near) {
            k.check_cancelled(OP)?;
            w *= 0.5;
            halvings += 1;
            if halvings >= HALVINGS {
                return Ok(false);
            }
        }
        // each piece of the rest is clear of the support, or still near it beside the strip: a
        // piece small enough is one or the other, as `error` is under half the zone
        let mut pieces = vec![([w, 1.0], whole)];
        let mut cuts = 0;
        while let Some((across, along)) = pieces.pop() {
            k.check_cancelled(OP)?;
            let Some(off) = range(across, along) else {
                return Ok(false);
            };
            if off[0] > error || (near(off) && across[1] <= STRIPS * w) {
                continue;
            }
            cuts += 1;
            if cuts > CUTS {
                return Ok(false);
            }
            // the distance grows as a power of the way across and hardly changes along
            let halves = |[a, b]: [f64; 2]| [[a, 0.5 * (a + b)], [0.5 * (a + b), b]];
            if across[1] - across[0] > THIN * across[1] {
                pieces.extend(halves(across).map(|h| (h, along)));
            } else {
                pieces.extend(halves(along).map(|h| (across, h)));
            }
        }
        return Ok(true);
    }
    Ok(false)
}

/// How far `support` and `other` may lie apart over `region` when they are one plane or one
/// cone (a cylinder included) to the rounding of placing them there; `None` when they are not.
fn same_support(support: &Surface, other: &Surface, region: &Extent3d) -> Option<f64> {
    let corners = region.corners();
    let size = corners.iter().fold(1.0_f64, |s, p| s.max(p.length()));
    let reach = 16.0 * EFF_ZERO * size;
    let one = match (
        AnalyticSupport::of(support)?.implicit(),
        AnalyticSupport::of(other)?.implicit(),
    ) {
        (
            Implicit::Plane { origin, normal },
            Implicit::Plane {
                origin: o,
                normal: n,
            },
        ) => {
            // the difference of the two signed distances is affine, so it is largest at a
            // corner of the box, and it is how far a point of one is from the other
            let n = if normal.dot(n) < 0.0 { -n } else { n };
            corners
                .iter()
                .all(|&p| ((p - origin).dot(normal) - (p - o).dot(n)).abs() <= reach)
        }
        (Implicit::Cone { .. }, Implicit::Cone { .. }) => {
            support.same_analytic_surface(other, reach, region) == Some(true)
        }
        _ => false,
    };
    one.then_some(reach)
}

/// The box of the net's control points over `domain`: it holds the net there.
fn hull_of(net: &BSplineSurface, domain: &Extent2d) -> Option<Extent3d> {
    let cut = net_cut(net, domain)?;
    let points: Vec<Point3> = cut
        .rows()
        .flatten()
        .map(|c| {
            let w = if c.w == NOW { 1.0 } else { c.w };
            let z = if c.z == NOZ { 0.0 } else { c.z };
            Point3::new(c.x / w, c.y / w, z / w)
        })
        .collect();
    let mut hull = Extent3d::from_point(*points.first()?);
    for &p in &points {
        hull.add_point(p);
    }
    Some(hull)
}
