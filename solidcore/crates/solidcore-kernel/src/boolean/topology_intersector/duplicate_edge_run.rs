//! Not upstream (WR-647, tangency-labs/solidcraft#18166): a surface/surface curve of a
//! face pair that runs along part of an edge E of one face, where another curve of the
//! same pair already runs along the whole of E, is a second copy of E: that interval is
//! dropped from the pair before any edge or vertex definition is made of it
//! ([`drop_duplicate_edge_runs`]).
//!
//! Two faces that meet tangentially near E (a G2 round and the body it was rounded on)
//! are within the intersection tolerance of each other over a band around E. The
//! marching can then return E twice: once as a curve C1 whose classification on face A
//! is vertex/edge E/vertex (C1 is E, end to end), and once as a curve C2 that runs along
//! E only from a point inside E to one of its ends (its interval there is classified to
//! E in the middle and at that inner end, which is not a vertex). C2's run makes nothing
//! new: its interior is E, which C1 already imprints on both faces. But its inner end is
//! a point of E that is not a vertex, and the merge must split E there for C2 while C1
//! keeps E whole, so the two definitions of one edge conflict (the merge's
//! `RelateConflict`).
//!
//! A run is dropped only when all of these hold on face A:
//! - its middle is classified to E, and each of its ends is classified either to E
//!   itself or to one of E's own two vertices (so the run starts and ends on E, and is
//!   not a single-point middle sample of a curve that merely touches E);
//! - it is not itself vertex/edge/vertex;
//! - another curve of the pair has an interval on A that is E whole: its middle is E and
//!   its ends are E's own two vertices;
//!
//! and on face B the run is not vertex/edge/vertex, its middle is classified as the other
//! curve's interval there (same class and object, or to nothing; an unknown middle is
//! undecided and keeps the run), and every
//! end of it classified to an edge or a vertex of B is an end of that interval or of its
//! two neighbours with the same object that is the same point: for a vertex, the vertex
//! itself; for an edge G, a point within G's zone tolerance of the run's, or an end that
//! on A is classified to the same vertex as the run's end there (the merge splits G at
//! that one vertex for both). So dropping the run removes no imprint or split of B that
//! C1 does not make too. An interval already dropped never justifies a drop.
//!
//! Within the tolerance C2's run and C1 are then one intersection. ARGUED, not proven:
//! the run's ends and middle are on E within the classification tolerance, and C1 is E
//! from vertex to vertex, so the run lies within the tolerance of a part of C1 wherever
//! the run's classification samples it; between samples it rests on the curve staying
//! within the tolerance of E, which the classification does not check pointwise. No
//! certified bound covers it today: `coincidence_bound` bounds only two lines or two
//! B-splines, comparing them at equal parameter values and refusing rational ones, and in
//! #18166 the whole-edge curve is a rational B-spline parametrised apart from the run (it
//! gives no bound). Without the
//! drop that case fails with `RelateConflict`, so a gate on that bound would refuse valid
//! input again. On B,
//! C1's interval covers the same part of 3D space up to the tolerance, so B keeps E's
//! imprint from C1. The interval is removed from both faces' classifications; C2's
//! other intervals (where it leaves E) stay, with the end they share with the run.
//!
//! An interval that is itself vertex/edge/vertex is never dropped (it is the whole of an
//! edge, a copy only of an equal interval, which the merge relates as one edge), so of
//! two curves that both run along the whole of E neither is dropped, and a run is
//! dropped only for a curve other than its own.
//!
//! Not covered: when the interval of C2 next to the run is itself imprinted on E's other
//! face, the vertex it ends at is still a point inside E and a `RelateConflict` can
//! remain; no case is known.
//!
//! ## A run read on a neighbour edge
//!
//! Not upstream (tangency-labs/solidcraft#29265): a face B with two edges E and G that
//! meet at a vertex V and run within G's zone tolerance of each other near V (a sliver
//! face a full-depth chamfer leaves between the rim and its setback, whose setback edge G
//! comes back to the rim edge E at V) meets the other face A of a pair along E. The
//! surface/surface curve is E from end to end, but B's classification reads it on E only
//! until it enters G's zone at a point P, and on G from P to V: it splits the run at P
//! into an interval with middle E and one with middle G. The interval read on G then
//! makes an edge on A that is E's piece from P to V a second time (E itself being
//! imprinted on A whole, here by a coincident pair), and it ends at P inside A, where
//! nothing else meets it: a spur in A's loop that the merge cannot place among the faces
//! around E (`make_faceuse`: "no radial sector lies between the faces").
//!
//! A variant occurs when the run enters and stays on E on both sides of P, so both
//! adjacent intervals have middle E while their common split point P is classified to a
//! neighbour edge G of the same B-rep (`tangency-labs/solidcraft#29753`, where a
//! chamfer's top edge grazes a circular pocket rim before closing onto it). Leaving that
//! split creates an unmated vertex at P on E and the same `make_faceuse` refusal.
//!
//! Two adjacent intervals of one curve are merged into one before any edge or vertex
//! definition is made ([`merge_runs_read_on_neighbour_edges`]) when either:
//! 1. (`#29265`, two different edges E and G):
//!    - the pair is not coincident;
//!    - on B, their middles are classified to two different edges E and G of one B-rep,
//!      and their common end P to one object, which is G, E or one of E's vertices;
//!    - the interval read on G ends away from P on E or one of E's two vertices;
//!    - every test point of the curve over the interval read on G (its two ends and the
//!      ends of 16 equal parameter pieces) lies within E's zone tolerance of E over E's
//!      own interval (the distance to E's point at the closest parameter clamped to E's
//!      interval, an upper bound of the distance to E's trimmed curve);
//!    - on A, both middles and the common end are classified to one class and object, so P
//!      is no event of A.
//! 2. (`#29753`, same edge E split at neighbour edge G):
//!    - the pair is not coincident;
//!    - on B, both middles are classified to the same edge E of one B-rep, and their
//!      common split point P to one edge G != E of the same B-rep;
//!    - P (evaluated at both adjacent interval ends when distinct, within E's zone
//!      tolerance of each other) lies within E's zone tolerance of E over E's own interval;
//!    - on A, both middles and the common end are classified to one imprintable class and
//!      object, so P is no event of A;
//!    - no other curve interval end or single-point intersection in the face pairs
//!      reaches P within tolerance.
//!
//! The merged interval runs from the first one's start to the second one's end; its
//! middle on B is the middle of the interval read on E (a point of the merged run, read
//! on E) and its middle on A the first interval's. P is then no event on either face, the
//! curve makes E on A once, and G is left whole on B. Within the tolerance that is the
//! intersection: the curve over the merged run lies within E's zone of E, as the
//! interval read on E does by its classification. ARGUED, not proven: between test points
//! the curve is assumed to stay within E's zone (the same assumption the classification
//! makes between its samples; no certified curve/curve bound covers a rational E, see
//! above). Where any test point is farther, a classification differs, or another event
//! meets P, the intervals stay as they were.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`drop_duplicate_edge_runs`] (super) | none (own design) |
//! | [`merge_runs_read_on_neighbour_edges`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. No recursion.

use crate::curve::curve::Curve;
use crate::error::boolean::BooleanStage;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::math::gamma;
use crate::query::api_queries::curve_closest_point;
use crate::surface::surface::p2::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, VertexId};
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;
use super::p1::can_imprint;
use super::p2::IntersectorBrepP2;

const OP: &str = "boolean::topology_intersector::duplicate_edge_run::drop_duplicate_edge_runs";
const OP_MERGE: &str =
    "boolean::topology_intersector::duplicate_edge_run::merge_runs_read_on_neighbour_edges";
const OP_SPUR: &str = "boolean::topology_intersector::duplicate_edge_run::drop_grazing_edge_spurs";

/// The edge a classification object names (an edge or its use), with its B-rep.
pub(super) fn edge_of<O: ClassObject>(g: &impl ClassGeometry<O>, o: O) -> Option<(&Brep, EdgeId)> {
    match g.topology_entity(o)? {
        (b, EntityRef::Edge(e)) => Some((b, e)),
        (b, EntityRef::Edgeuse(eu)) => Some((b, eu1::edge(b, eu).ok()??)),
        _ => None,
    }
}

/// The vertex a classification object of B-rep `b` names (a vertex or its use).
pub(super) fn vertex_of<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    b: &Brep,
    o: O,
) -> Option<VertexId> {
    match g.topology_entity(o)? {
        (ob, EntityRef::Vertex(v)) if core::ptr::eq(ob, b) => Some(v),
        (ob, EntityRef::Vertexuse(vu)) if core::ptr::eq(ob, b) => vertexuse::vertex(b, vu).ok()?,
        _ => None,
    }
}

/// The two vertices of the edge `o` names, with its B-rep and the edge.
pub(super) fn edge_ends<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    o: O,
) -> Option<(&Brep, EdgeId, VertexId, VertexId)> {
    let (b, e) = edge_of(g, o)?;
    let v1 = edge::vertex(b, e).ok()??;
    let v2 = edge::other_vertex(b, e, Some(v1)).ok()??;
    Some((b, e, v1, v2))
}

/// Whether the end classified `class` to `object` lies on the edge `ends` names: it is
/// classified to that edge itself or to one of its two vertices.
pub(super) fn end_on_edge<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    ends: (&Brep, EdgeId, VertexId, VertexId),
    class: PointClassType,
    object: Option<O>,
) -> bool {
    let (b, e, v1, v2) = ends;
    let Some(o) = object else {
        return false;
    };
    match class {
        PointClassType::Edge => {
            edge_of(g, o).is_some_and(|(ob, oe)| core::ptr::eq(ob, b) && oe == e)
        }
        PointClassType::Vertex => vertex_of(g, b, o).is_some_and(|v| v == v1 || v == v2),
        _ => false,
    }
}

/// Whether `ivl` runs along part of an edge E: its middle is classified to E, each end to
/// E or one of E's vertices, and it is not vertex/E/vertex. Returns E's ends if so.
fn partial_edge_run<'g, O: ClassObject>(
    g: &'g impl ClassGeometry<O>,
    ivl: &CurveInterval<O>,
) -> Option<(&'g Brep, EdgeId, VertexId, VertexId)> {
    if ivl.mid.point_class() != PointClassType::Edge
        || (ivl.start.point_class() == PointClassType::Vertex
            && ivl.end.point_class() == PointClassType::Vertex)
    {
        return None;
    }
    let ends = edge_ends(g, ivl.mid.object()?)?;
    (end_on_edge(g, ends, ivl.start.point_class(), ivl.start.object())
        && end_on_edge(g, ends, ivl.end.point_class(), ivl.end.object()))
    .then_some(ends)
}

/// Whether `ivl` is the whole of the edge `ends` names: its middle is that edge and its
/// ends are the edge's own two vertices.
pub(super) fn is_whole_edge<O: ClassObject>(
    g: &impl ClassGeometry<O>,
    ivl: &CurveInterval<O>,
    ends: (&Brep, EdgeId, VertexId, VertexId),
) -> bool {
    let (b, _, v1, v2) = ends;
    let vertex = |class: PointClassType, object: Option<O>| {
        if class != PointClassType::Vertex {
            return None;
        }
        vertex_of(g, b, object?)
    };
    ivl.mid.point_class() == PointClassType::Edge
        && end_on_edge(g, ends, PointClassType::Edge, ivl.mid.object())
        && matches!(
            (
                vertex(ivl.start.point_class(), ivl.start.object()),
                vertex(ivl.end.point_class(), ivl.end.object()),
            ),
            (Some(a), Some(z)) if (a == v1 && z == v2) || (a == v2 && z == v1)
        )
}

/// The 3D point of curve classification `cc` at parameter `t`, `None` when its curve is
/// not there.
pub(super) fn point_of<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    t: f64,
) -> Result<Option<Point3>> {
    let Some(curve) = cc.curve().and_then(|h| g.curve(h)) else {
        return Ok(None);
    };
    Ok(curve.evaluate(k, t, 0, false, false)?.first().copied())
}

/// Whether dropping interval `ll` of `run_cc` (the run, on face B) loses nothing of B that
/// interval `m` of `whole` (the curve that is the whole edge on A, here on B) does not
/// make. `run_a` and `whole_a` are the same two curves' classifications on face A (each
/// interval of one curve is the same parameter range on both faces):
/// - the run's middle is classified as `whole`'s interval `m` (same class and object), or
///   to nothing (no imprint); an unknown middle is undecided and keeps the run;
/// - every end of the run classified to a vertex is an end of interval `m - 1`, `m` or
///   `m + 1` of `whole` classified to the same vertex;
/// - every end of the run classified to an edge G is such an end classified to G that is
///   the same point: either the two curves' points there lie within G's zone tolerance
///   of each other, or on face A both ends are classified to one vertex (each lies within
///   that vertex's tolerance of it, and the merge splits G at that one vertex for both).
///   A curve that is not there keeps the run.
fn kept_by<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    (run_cc, run_a): (&CurveClassification<O>, &CurveClassification<O>),
    ll: usize,
    (whole, whole_a): (&CurveClassification<O>, &CurveClassification<O>),
    m: usize,
) -> Result<bool> {
    let run = run_cc.at(ll)?;
    let run_on_a = run_a.at(ll)?;
    let mate = whole.at(m)?;
    let mid = run.mid.point_class();
    let differs = mid != mate.mid.point_class() || run.mid.object() != mate.mid.object();
    if differs && mid != PointClassType::Nothing {
        return Ok(false);
    }
    for (end, end_a, t) in [
        (&run.start, &run_on_a.start, run.interval.min()),
        (&run.end, &run_on_a.end, run.interval.max()),
    ] {
        let class = end.point_class();
        if class != PointClassType::Edge && class != PointClassType::Vertex {
            continue;
        }
        let at = if class == PointClassType::Edge {
            let Some(p) = point_of(k, g, run_cc, t)? else {
                return Ok(false);
            };
            Some((p, end.obj_zone_tol_3d(k, g)?))
        } else {
            None
        };
        let mut found = false;
        for n in m.saturating_sub(1)..=m.saturating_add(1) {
            if n >= whole.size() {
                continue;
            }
            let w = whole.at(n)?;
            let w_a = whole_a.at(n)?;
            for (b, b_a, tw) in [
                (&w.start, &w_a.start, w.interval.min()),
                (&w.end, &w_a.end, w.interval.max()),
            ] {
                if b.point_class() != class || b.object() != end.object() {
                    continue;
                }
                match at {
                    None => found = true,
                    Some((p, tol)) => {
                        // (one vertex of A for both: one point of G)
                        if end_a.point_class() == PointClassType::Vertex
                            && b_a.point_class() == PointClassType::Vertex
                            && end_a.object().is_some()
                            && end_a.object() == b_a.object()
                        {
                            found = true;
                        } else if let Some(q) = point_of(k, g, whole, tw)? {
                            if (p - q).length() <= tol {
                                found = true;
                            }
                        }
                    }
                }
            }
        }
        if !found {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `ivl` is vertex/edge/vertex: the whole of some edge.
fn is_vertex_edge_vertex<O: ClassObject>(ivl: &CurveInterval<O>) -> bool {
    ivl.start.point_class() == PointClassType::Vertex
        && ivl.mid.point_class() == PointClassType::Edge
        && ivl.end.point_class() == PointClassType::Vertex
}

/// Drops from each face pair that is not coincident every curve interval that runs along
/// part of an edge of one of the pair's faces when another curve of the same pair has an
/// interval that is that whole edge on the same face, and keeps every edge or vertex end
/// the run has on the other face (module docs). The interval is removed from both faces'
/// classifications.
///
/// Returns the number of intervals dropped.
///
/// # Errors
///
/// Cancellation; a curve whose two classifications differ in length (a defect: every
/// caller homogenizes them first).
pub(super) fn drop_duplicate_edge_runs<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    // (decided over the intersection as it stands, then removed)
    let mut dropped: Vec<[usize; 3]> = Vec::new();
    for (pi, (_, _, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        k.check_cancelled(OP)?;
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            if c1.size() != c2.size() {
                return Err(SolidError::boolean_defect(
                    OP,
                    BooleanStage::Intersect,
                    "the two classifications of one curve differ in length, though the \
                     intersection homogenizes them first",
                ));
            }
            for ll in 0..c1.size() {
                let (i1, i2) = (c1.at(ll)?, c2.at(ll)?);
                let mut duplicate = false;
                for (ivl, ivl_b, side) in [(i1, i2, 0), (i2, i1, 1)] {
                    // (an interval that is a whole edge on the other face is kept: it may
                    // be the only copy of that edge)
                    if is_vertex_edge_vertex(ivl_b) {
                        continue;
                    }
                    let Some(ends) = partial_edge_run(g, ivl) else {
                        continue;
                    };
                    for (cj, (d1, d2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
                        if cj == ci {
                            continue;
                        }
                        let (other, other_b) = if side == 0 { (d1, d2) } else { (d2, d1) };
                        let (run_a, run_b) = if side == 0 { (c1, c2) } else { (c2, c1) };
                        for m in 0..other.size() {
                            // (never against an interval already dropped)
                            if dropped.contains(&[pi, cj, m]) {
                                continue;
                            }
                            if is_whole_edge(g, other.at(m)?, ends)
                                && kept_by(k, g, (run_b, run_a), ll, (other_b, other), m)?
                            {
                                duplicate = true;
                            }
                        }
                    }
                }
                if duplicate {
                    dropped.push([pi, ci, ll]);
                }
            }
        }
    }
    // (pushed in increasing order: removed from the last, so the earlier indices hold)
    for &[pi, ci, ll] in dropped.iter().rev() {
        let Some((_, _, _, fi, _)) = intersections.get_mut(pi) else {
            continue;
        };
        if let Some(c) = fi.cc1.get_mut(ci) {
            c.remove_at(ll)?;
        }
        if let Some(c) = fi.cc2.get_mut(ci) {
            c.remove_at(ll)?;
        }
    }
    Ok(dropped.len())
}

/// Pieces a run is cut into to test that it lies within an edge's zone: each piece end
/// is tested (module docs).
const RUN_PIECES: u32 = 16;

/// Propagates cancellation and maps any other check failure to `None`, so a failed
/// optional merge-rule check stays on the unmerged path rather than failing the boolean.
fn optional_check<T>(res: Result<T>) -> Result<Option<T>> {
    match res {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Whether `p` lies within `tol` of `edge_curve` over `range`: `p`'s distance to the
/// curve's point at the closest parameter, clamped to `range`, is at most `tol`.
/// A non-cancellation check failure or non-finite value gives `false`; cancellation propagates.
fn point_within_edge_curve(
    k: &Kernel,
    edge_curve: &Curve,
    range: Extent1d,
    p: Point3,
    tol: f64,
) -> Result<bool> {
    let Some(near) = optional_check(curve_closest_point(k, edge_curve, p))? else {
        return Ok(false);
    };
    let Some(q) = optional_check(edge_curve.evaluate_point(k, range.clamp_value(near.parameter)))?
    else {
        return Ok(false);
    };
    // A non-finite distance or tolerance refuses the merge rather than passing it.
    let d = (p - q).length();
    Ok(d.is_finite() && tol.is_finite() && d <= tol)
}

/// Whether `p` lies within `tol` of the edge `e` of `b` over the edge's own interval.
/// A missing curve, non-cancellation check failure, or non-finite value gives `false`;
/// cancellation propagates.
fn point_within_edge(k: &Kernel, (b, e): (&Brep, EdgeId), p: Point3, tol: f64) -> Result<bool> {
    let Some(Some(edge_curve)) = optional_check(edge::evaluation_curve(b, e))? else {
        return Ok(false);
    };
    let Some(range) = optional_check(edge::interval(b, e))? else {
        return Ok(false);
    };
    point_within_edge_curve(k, &edge_curve, range, p, tol)
}

/// Whether every test point of `cc`'s curve over `ivl` (its ends and the ends of
/// [`RUN_PIECES`] equal pieces) lies within `tol` of the edge `e` of `b` over the edge's
/// own interval: each point's distance to the edge curve's point at the closest parameter,
/// clamped to that interval, is at most `tol`. A curve that is not there, or a closest
/// point solve that fails, gives `false` (the run is kept as it is).
fn run_within_edge<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    ivl: Extent1d,
    (b, e): (&Brep, EdgeId),
    tol: f64,
) -> Result<bool> {
    let Some(edge_curve) = edge::evaluation_curve(b, e)? else {
        return Ok(false);
    };
    let range = edge::interval(b, e)?;
    for i in 0..=RUN_PIECES {
        k.check_cancelled(OP_MERGE)?;
        let t = ivl.min() + ivl.length() * f64::from(i) / f64::from(RUN_PIECES);
        let Some(p) = point_of(k, g, cc, t)? else {
            return Ok(false);
        };
        if !point_within_edge_curve(k, &edge_curve, range, p, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The edge, with its B-rep, that classification `pc` names when it is an edge.
fn edge_class<'g, O: ClassObject>(
    g: &'g impl ClassGeometry<O>,
    pc: &PointClassification<O>,
) -> Option<(&'g Brep, EdgeId)> {
    if pc.point_class() != PointClassType::Edge {
        return None;
    }
    edge_of(g, pc.object()?)
}

/// Whether `a` and `b` name the same class and object.
fn same_class<O: ClassObject>(a: &PointClassification<O>, b: &PointClassification<O>) -> bool {
    a.point_class() == b.point_class() && a.object() == b.object()
}

/// Merges interval `ll` of `cc` with interval `ll + 1`, optionally updating its middle.
fn merge_interval_with_next<O: ClassObject>(
    cc: &mut CurveClassification<O>,
    ll: usize,
    new_mid: Option<PointClassification<O>>,
) -> Result<()> {
    let next = *cc.at(ll + 1)?;
    let ivl = cc.at_mut(ll)?;
    ivl.end = next.end;
    ivl.interval = Extent1d::from_min_max(ivl.interval.min(), next.interval.max());
    if let Some(mid) = new_mid {
        ivl.mid = mid;
    }
    cc.remove_at(ll + 1)?;
    Ok(())
}

/// When the adjacent intervals `ll` and `ll + 1` of one curve are one run along an edge
/// E of face B that the classification on B splits where the curve enters the zone of a
/// neighbour edge G (module docs, "A run read on a neighbour edge"), the middle of the
/// interval read on E. `on_b` and `on_a` are the curve's classifications on B and on the
/// pair's other face A.
fn run_read_on_neighbour<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    on_b: &CurveClassification<O>,
    on_a: &CurveClassification<O>,
    ll: usize,
) -> Result<Option<PointClassification<O>>> {
    let (b0, b1) = (on_b.at(ll)?, on_b.at(ll + 1)?);
    let (a0, a1) = (on_a.at(ll)?, on_a.at(ll + 1)?);
    // (on A the split point is no event: one class and object over both intervals)
    if !(same_class(&a0.mid, &a1.mid)
        && same_class(&a0.end, &a0.mid)
        && same_class(&a1.start, &a0.mid))
    {
        return Ok(None);
    }
    let (Some(m0), Some(m1)) = (edge_class(g, &b0.mid), edge_class(g, &b1.mid)) else {
        return Ok(None);
    };
    // (two different edges of one B-rep, and one split point read alike on both sides)
    if !core::ptr::eq(m0.0, m1.0) || m0.1 == m1.1 || !same_class(&b0.end, &b1.start) {
        return Ok(None);
    }
    let split = &b0.end;
    // Either interval may be the one read on E; the other, read on G, ends away from the
    // split point on E or one of E's vertices.
    for (on_e, on_g, g_far) in [(b0, b1, &b1.end), (b1, b0, &b0.start)] {
        let (Some(e_obj), Some(g_obj)) = (on_e.mid.object(), on_g.mid.object()) else {
            continue;
        };
        let Some(ends) = edge_ends(g, e_obj) else {
            continue;
        };
        // (the split point is read on G or on E)
        let split_on = end_on_edge(g, ends, split.point_class(), split.object())
            || (split.point_class() == PointClassType::Edge && split.object() == Some(g_obj));
        if !split_on || !end_on_edge(g, ends, g_far.point_class(), g_far.object()) {
            continue;
        }
        let tol = on_e.mid.obj_zone_tol_3d(k, g)?;
        if run_within_edge(k, g, on_b, on_g.interval, (ends.0, ends.1), tol)? {
            return Ok(Some(on_e.mid));
        }
    }
    Ok(None)
}

/// Whether any single-point intersection or other curve interval's imprinting end in
/// `intersections` (excluding intervals `ll` and `ll + 1` of curve `(pi, ci)` named by
/// `at = (pi, ci, ll)`) lies within tolerance of `p`. Missing curve evaluations,
/// non-cancellation check errors, or non-finite tolerances or distances conservatively
/// return `true`; cancellation propagates.
fn other_event_at_point<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &[FacePairIntersection<O>],
    at: (usize, usize, usize),
    p: Point3,
    base_tol: f64,
) -> Result<bool> {
    if !base_tol.is_finite() {
        return Ok(true);
    }
    let (pi, ci, ll) = at;
    for (opi, (_, _, _, ofi, o_pts)) in intersections.iter().enumerate() {
        for &pt in o_pts {
            let d = p.distance(pt);
            if !d.is_finite() || d <= base_tol {
                return Ok(true);
            }
        }
        for (oci, (oc1, oc2)) in ofi.cc1.iter().zip(ofi.cc2.iter()).enumerate() {
            if oc1.size() != oc2.size() {
                continue;
            }
            for oll in 0..oc1.size() {
                if opi == pi && oci == ci && (oll == ll || oll == ll + 1) {
                    continue;
                }
                k.check_cancelled(OP_MERGE)?;
                let (Some(oi1), Some(oi2)) =
                    (optional_check(oc1.at(oll))?, optional_check(oc2.at(oll))?)
                else {
                    return Ok(true);
                };
                if !can_imprint(oi1.mid.point_class()) || !can_imprint(oi2.mid.point_class()) {
                    continue;
                }
                for (t_end, pc1, pc2) in [
                    (oi1.interval.min(), &oi1.start, &oi2.start),
                    (oi1.interval.max(), &oi1.end, &oi2.end),
                ] {
                    if !can_imprint(pc1.point_class()) || !can_imprint(pc2.point_class()) {
                        continue;
                    }
                    let Some(Some(q)) = optional_check(point_of(k, g, oc1, t_end))? else {
                        return Ok(true);
                    };
                    let (Some(t1), Some(t2)) = (
                        optional_check(pc1.obj_zone_tol_3d(k, g))?,
                        optional_check(pc2.obj_zone_tol_3d(k, g))?,
                    ) else {
                        return Ok(true);
                    };
                    if !t1.is_finite() || !t2.is_finite() {
                        return Ok(true);
                    }
                    let q_tol = base_tol.max(t1).max(t2);
                    let d = p.distance(q);
                    if !d.is_finite() || d <= q_tol {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether adjacent intervals `ll` and `ll + 1` of curve `at = (pi, ci, ll)` have both
/// middles on the same edge `E` of face `B`, a common split point `P` classified on a
/// different edge `G != E` of the same B-rep within `E`'s zone tolerance, one imprintable
/// class and object on face `A`, and no other event meeting `P` across `intersections`
/// (module docs, variant 2). Non-cancellation check errors return `false`; cancellation
/// propagates.
fn same_edge_split_on_neighbour<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &[FacePairIntersection<O>],
    at: (usize, usize, usize),
    on_b: &CurveClassification<O>,
    on_a: &CurveClassification<O>,
) -> Result<bool> {
    let (_, _, ll) = at;
    let (Some(b0), Some(b1), Some(a0), Some(a1)) = (
        optional_check(on_b.at(ll))?,
        optional_check(on_b.at(ll + 1))?,
        optional_check(on_a.at(ll))?,
        optional_check(on_a.at(ll + 1))?,
    ) else {
        return Ok(false);
    };
    if !(can_imprint(a0.mid.point_class())
        && same_class(&a0.mid, &a1.mid)
        && same_class(&a0.end, &a0.mid)
        && same_class(&a1.start, &a0.mid))
    {
        return Ok(false);
    }
    let (Some((eb, e_id)), Some((eb1, e_id1))) = (edge_class(g, &b0.mid), edge_class(g, &b1.mid))
    else {
        return Ok(false);
    };
    if !core::ptr::eq(eb, eb1) || e_id != e_id1 || !same_class(&b0.end, &b1.start) {
        return Ok(false);
    }
    let Some((gb, g_id)) = edge_class(g, &b0.end) else {
        return Ok(false);
    };
    if !core::ptr::eq(gb, eb) || g_id == e_id {
        return Ok(false);
    }
    let (Some(e_tol), Some(split_tol)) = (
        optional_check(b0.mid.obj_zone_tol_3d(k, g))?,
        optional_check(b0.end.obj_zone_tol_3d(k, g))?,
    ) else {
        return Ok(false);
    };
    if !e_tol.is_finite() || !split_tol.is_finite() {
        return Ok(false);
    }
    let Some(Some(p)) = optional_check(point_of(k, g, on_b, b0.interval.max()))? else {
        return Ok(false);
    };
    if !point_within_edge(k, (eb, e_id), p, e_tol)? {
        return Ok(false);
    }
    let base_tol = e_tol.max(split_tol);
    if other_event_at_point(k, g, intersections, at, p, base_tol)? {
        return Ok(false);
    }
    if b1.interval.min() != b0.interval.max() {
        let Some(Some(p2)) = optional_check(point_of(k, g, on_b, b1.interval.min()))? else {
            return Ok(false);
        };
        let gap = p.distance(p2);
        if !gap.is_finite()
            || gap > e_tol
            || !point_within_edge(k, (eb, e_id), p2, e_tol)?
            || other_event_at_point(k, g, intersections, at, p2, base_tol)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Merges adjacent intervals whose middles both lie on one edge `E` of face `B` while
/// their common split point `P` is classified on a different edge `G` of the same B-rep
/// and isolated across `intersections` (module docs, variant 2).
fn merge_same_edge_splits_on_neighbour<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    let mut merges: Vec<(usize, usize, usize)> = Vec::new();
    for (pi, (_, _, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        for (ci, (c1, c2)) in fi.cc1.iter().zip(fi.cc2.iter()).enumerate() {
            if c1.size() != c2.size() {
                return Err(SolidError::boolean_defect(
                    OP_MERGE,
                    BooleanStage::Intersect,
                    "the two classifications of one curve differ in length, though the \
                     intersection homogenizes them first",
                ));
            }
            for ll in 0..c1.size().saturating_sub(1) {
                k.check_cancelled(OP_MERGE)?;
                if same_edge_split_on_neighbour(k, g, intersections, (pi, ci, ll), c2, c1)?
                    || same_edge_split_on_neighbour(k, g, intersections, (pi, ci, ll), c1, c2)?
                {
                    merges.push((pi, ci, ll));
                }
            }
        }
    }
    let mut merged = 0;
    for (pi, ci, ll) in merges.into_iter().rev() {
        let Some((_, _, _, fi, _)) = intersections.get_mut(pi) else {
            continue;
        };
        let (Some(c1), Some(c2)) = (fi.cc1.get_mut(ci), fi.cc2.get_mut(ci)) else {
            continue;
        };
        merge_interval_with_next(c1, ll, None)?;
        merge_interval_with_next(c2, ll, None)?;
        merged += 1;
    }
    Ok(merged)
}

/// Merges, in each face pair that is not coincident, two adjacent intervals of one curve
/// that are one run along an edge E of a face B, which the classification on B splits
/// where the run enters the zone of a neighbour edge G of B (either as two intervals E
/// and G, or as two intervals on E split at a point read on G; module docs, "A run read
/// on a neighbour edge"). The merged interval spans both and its ends are their outer ends;
/// its middle on B is the middle of the interval read on E (a point of the merged run on
/// E), and on the other face A the first interval's middle (both read alike there).
/// Runs before [`drop_duplicate_edge_runs`], which then judges the merged run.
///
/// Returns the number of merges.
///
/// # Errors
///
/// Cancellation; a curve whose two classifications differ in length (a defect: every
/// caller homogenizes them first); those of the curve evaluations and the zone
/// tolerances.
pub(super) fn merge_runs_read_on_neighbour_edges<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    let mut merged = 0;
    for (_, _, are_coincident, fi, _) in intersections.iter_mut() {
        if *are_coincident {
            continue;
        }
        for (c1, c2) in fi.cc1.iter_mut().zip(fi.cc2.iter_mut()) {
            if c1.size() != c2.size() {
                return Err(SolidError::boolean_defect(
                    OP_MERGE,
                    BooleanStage::Intersect,
                    "the two classifications of one curve differ in length, though the \
                     intersection homogenizes them first",
                ));
            }
            let mut ll = 0;
            while ll + 1 < c1.size() {
                k.check_cancelled(OP_MERGE)?;
                // (B is the face whose classification reads the two edges)
                let found = match run_read_on_neighbour(k, g, c2, c1, ll)? {
                    Some(m) => Some((m, false)),
                    None => run_read_on_neighbour(k, g, c1, c2, ll)?.map(|m| (m, true)),
                };
                let Some((e_mid, b_is_1)) = found else {
                    ll += 1;
                    continue;
                };
                merge_interval_with_next(c1, ll, b_is_1.then_some(e_mid))?;
                merge_interval_with_next(c2, ll, (!b_is_1).then_some(e_mid))?;
                merged += 1;
            }
        }
    }
    merged += merge_same_edge_splits_on_neighbour(k, g, intersections)?;
    Ok(merged)
}

/// The face a classification object names, with its B-rep.
pub(super) fn face_of<O: ClassObject>(g: &impl ClassGeometry<O>, o: O) -> Option<(&Brep, FaceId)> {
    match g.topology_entity(o)? {
        (b, EntityRef::Face(f)) => Some((b, f)),
        _ => None,
    }
}

/// The unique edge use of `e` on `fa` when `e` meets `fa` once (not a seam).
fn single_edgeuse_on(b: &Brep, e: EdgeId, fa: FaceId) -> Result<Option<EdgeuseId>> {
    let mut found: Option<(EdgeuseId, Option<EdgeuseId>)> = None;
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::face(b, eu)? != Some(fa) {
            continue;
        }
        match found {
            None => found = Some((eu, eu1::mate(b, eu)?)),
            Some((first, mate)) => {
                if eu != first && Some(eu) != mate {
                    return Ok(None);
                }
            }
        }
    }
    Ok(found.map(|(eu, _)| eu))
}

/// Certified 3D half-space proof that the intersection curve piece `curve_3d` over `interval`
/// and its adjacent exterior interval `adj_interval` stay out of `fe_id`'s interior across a
/// planar neighbour face `Z` of edge `eid`:
/// - `E`'s curve lies in `Z`'s plane within `plane_eps <= e_tol`,
/// - every hull point of `interval` and of `adj_interval` stays at or outside `E`'s tolerance
///   band (`s <= e_tol + round_err`, so the approximate SSI curve never enters `fe_id` beyond
///   `E`'s zone), and
/// - `adj_interval`'s midpoint lies strictly outside `Z`'s tolerance band
///   (`s < -(e_tol + round_err)`).
#[allow(clippy::too_many_arguments)]
fn proved_outside_planar_neighbour<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    b_e: &Brep,
    eid: EdgeId,
    fe_id: FaceId,
    e_tol: f64,
    binorm_3d: Vec3,
    binorm_len: f64,
    curve_3d_handle: O,
    interval: Extent1d,
    adj_interval: Extent1d,
) -> Result<bool> {
    let Some(curve_3d) = brep.curve(curve_3d_handle) else {
        return Ok(false);
    };
    let Some(hull_3d) = curve_3d.piece_hull_points(&interval) else {
        return Ok(false);
    };
    if hull_3d.is_empty() {
        return Ok(false);
    }
    let Some(adj_hull_3d) = curve_3d.piece_hull_points(&adj_interval) else {
        return Ok(false);
    };
    if adj_hull_3d.is_empty() {
        return Ok(false);
    }
    let Ok(e_rec) = b_e.edge(eid) else {
        return Ok(false);
    };
    let Some(e_curve) = e_rec.curve.as_ref() else {
        return Ok(false);
    };
    let Some(e_hull) = e_curve.piece_hull_points(&e_rec.interval) else {
        return Ok(false);
    };
    if e_hull.is_empty() {
        return Ok(false);
    }
    let q_adj_mid = curve_3d.evaluate_point(k, 0.5 * (adj_interval.min() + adj_interval.max()))?;

    let e_faces = edge::faces(b_e, eid, None)?;
    for z_id in e_faces.into_iter().filter(|&f| f != fe_id) {
        let Some(z_surf) = b_e.face(z_id)?.surface.as_ref() else {
            continue;
        };
        let SurfaceKind::Plane(plane) = z_surf.kind() else {
            continue;
        };
        let pos = plane.position();
        let n_raw = pos.z_axis();
        if !n_raw.is_initialized() {
            continue;
        }
        let n_len = n_raw.length();
        if !n_len.is_finite() || n_len <= EFF_ZERO {
            continue;
        }
        let n_z = n_raw / n_len;
        let p0 = pos.origin();

        // Orient `n_in` toward `fe`'s interior along `E`.
        let dot_b = binorm_3d.dot(n_z) / binorm_len;
        if !dot_b.is_finite() || dot_b.abs() <= 1e-3 {
            continue;
        }
        let n_in = if dot_b > 0.0 { n_z } else { -n_z };

        // Certify `E`'s curve piece lies in `Z`'s plane within `plane_eps <= e_tol`.
        let mut plane_eps = 0.0_f64;
        let mut e_in_plane = true;
        for &(h, herr) in &e_hull {
            let d = (h - p0).dot(n_in).abs() + 2.0 * herr;
            if !d.is_finite() || d > e_tol {
                e_in_plane = false;
                break;
            }
            if d > plane_eps {
                plane_eps = d;
            }
        }
        if !e_in_plane {
            continue;
        }

        let round_err = |q: Point3, err: f64| {
            let d = q - p0;
            plane_eps + 2.0 * err + (d.x.abs() + d.y.abs() + d.z.abs()) * gamma(6)
        };
        // Adjacent interval must move strictly outside `Z`'s tolerance band.
        let s_adj_mid = (q_adj_mid - p0).dot(n_in);
        if !s_adj_mid.is_finite() || s_adj_mid >= -(e_tol + round_err(q_adj_mid, 0.0)) {
            continue;
        }
        // Neither the stub nor the adjacent interval may enter `fe`'s interior past `E`'s zone.
        let stays_out_of_interior = |hull: &[(Point3, f64)]| {
            hull.iter().all(|&(q, qerr)| {
                let s = (q - p0).dot(n_in);
                let err = e_tol + round_err(q, qerr);
                s.is_finite() && err.is_finite() && s <= err
            })
        };
        if stays_out_of_interior(&hull_3d) && stays_out_of_interior(&adj_hull_3d) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Certified proof that the intersection curve piece over `interval` (and its adjacent
/// exterior interval `adj_interval`) stays out of `fe_handle`'s interior across boundary edge
/// `e_handle` and leaves strictly to the exterior side on `adj_interval`.
///
/// First tries a certified 3D half-space proof against any planar neighbour face `Z` of `E`
/// ([`proved_outside_planar_neighbour`], which handles curved planar-section boundary edges
/// such as mitre ellipses on tori/cones), and otherwise falls back to a certified UV-space
/// half-space proof when `E`'s UV trim on `fe` is a straight UV line (iso-curves and linear
/// UV trims). Returns `Ok(false)` whenever neither proof certifies exterior placement.
#[allow(clippy::too_many_arguments)]
fn proved_outside_trim<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    e_handle: O,
    fe_handle: O,
    curve_3d_handle: O,
    uv_handle: Option<O>,
    e_tol: f64,
    interval: Extent1d,
    adj_interval: Extent1d,
    v_t: f64,
    v_pt: Point3,
) -> Result<bool> {
    // 1. Evaluate the exact 3D inward binormal of `fe` along `E` near `V` (requires `&mut brep`).
    let Some(eu_handle) = brep.edge_edgeuse_of_face(e_handle, fe_handle)? else {
        return Ok(false);
    };
    let Some(e_ivl) = brep.edge_interval(e_handle) else {
        return Ok(false);
    };
    let eval_t = {
        let near_min = match edge_of(brep, e_handle)
            .and_then(|(b, eid)| b.edge(eid).ok())
            .and_then(|rec| rec.curve.as_ref())
        {
            Some(c) => {
                let p0 = c.evaluate_point(k, e_ivl.min())?;
                let p1 = c.evaluate_point(k, e_ivl.max())?;
                p0.distance(v_pt) <= p1.distance(v_pt)
            }
            None => true,
        };
        let span = e_ivl.max() - e_ivl.min();
        if near_min {
            e_ivl.min() + 0.01 * span
        } else {
            e_ivl.max() - 0.01 * span
        }
    };
    let binorm_3d = match brep.edgeuse_evaluate_binormal(k, eu_handle, eval_t) {
        Ok(b) if b.is_initialized() => b,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        _ => return Ok(false),
    };
    let binorm_len = binorm_3d.length();
    if !binorm_len.is_finite() || binorm_len <= EFF_ZERO {
        return Ok(false);
    }

    let Some((b_e, eid)) = edge_of(brep, e_handle) else {
        return Ok(false);
    };
    let Some((fe_brep, fe_id)) = face_of(brep, fe_handle) else {
        return Ok(false);
    };
    if !core::ptr::eq(b_e, fe_brep) {
        return Ok(false);
    }

    // 2. Certified 3D half-space proof against any planar neighbour face `Z` of `E`.
    if proved_outside_planar_neighbour(
        k,
        brep,
        b_e,
        eid,
        fe_id,
        e_tol,
        binorm_3d,
        binorm_len,
        curve_3d_handle,
        interval,
        adj_interval,
    )? {
        return Ok(true);
    }

    // 3. Certified UV-space half-space proof when `E`'s UV trim on `fe` is a straight UV line.
    let Some(uv_handle) = uv_handle else {
        return Ok(false);
    };
    let Some(eu) = single_edgeuse_on(b_e, eid, fe_id)? else {
        return Ok(false);
    };
    let Some(trim_uv) = eu1::uv_trim_curve(b_e, eu)?.0 else {
        return Ok(false);
    };
    let trim_ivl = trim_uv.natural_interval();
    let Some(trim_hull) = trim_uv.piece_hull_points(&trim_ivl) else {
        return Ok(false);
    };
    let (Some(&(a_uv, _)), Some(&(b_uv, _))) = (trim_hull.first(), trim_hull.last()) else {
        return Ok(false);
    };
    let dx = b_uv.x - a_uv.x;
    let dy = b_uv.y - a_uv.y;
    let seg_len = (dx * dx + dy * dy).sqrt();
    if !seg_len.is_finite() || seg_len <= EFF_ZERO {
        return Ok(false);
    }
    let n_left = (-dy / seg_len, dx / seg_len);
    let mut trim_eps = 0.0_f64;
    for &(h, herr) in &trim_hull {
        let dev = ((h.x - a_uv.x) * n_left.0 + (h.y - a_uv.y) * n_left.1).abs() + 2.0 * herr;
        if !dev.is_finite() {
            return Ok(false);
        }
        if dev > trim_eps {
            trim_eps = dev;
        }
    }
    if trim_eps > 1e-10 * seg_len.max(1.0) {
        return Ok(false);
    }

    let Some(surf) = b_e.face(fe_id)?.surface.as_ref() else {
        return Ok(false);
    };
    let mid_uv = Point2::new(0.5 * (a_uv.x + b_uv.x), 0.5 * (a_uv.y + b_uv.y));
    let (_, su, sv) = surf.evaluate_1st_derivatives(k, mid_uv, false, false)?;
    let d_left_3d = su * n_left.0 + sv * n_left.1;
    let d_left_len = d_left_3d.length();
    if !d_left_len.is_finite() || d_left_len <= EFF_ZERO {
        return Ok(false);
    }
    let cos_align = d_left_3d.dot(binorm_3d) / (d_left_len * binorm_len);
    if !cos_align.is_finite() || cos_align.abs() <= 0.5 {
        return Ok(false);
    }
    let n_in = if cos_align > 0.0 {
        n_left
    } else {
        (-n_left.0, -n_left.1)
    };

    let Some(uv_crv) = brep.curve(uv_handle) else {
        return Ok(false);
    };
    let Some(uv_hull) = uv_crv.piece_hull_points(&interval) else {
        return Ok(false);
    };
    if uv_hull.is_empty() {
        return Ok(false);
    }
    let Some(adj_uv_hull) = uv_crv.piece_hull_points(&adj_interval) else {
        return Ok(false);
    };
    if adj_uv_hull.is_empty() {
        return Ok(false);
    }
    let uv_tol = e_tol / d_left_len;
    if !uv_tol.is_finite() {
        return Ok(false);
    }
    let signed_inward = |q: Point3| (q.x - a_uv.x) * n_in.0 + (q.y - a_uv.y) * n_in.1;
    let round_err = |q: Point3, err: f64| {
        trim_eps + 2.0 * err + ((q.x - a_uv.x).abs() + (q.y - a_uv.y).abs()) * gamma(6)
    };

    // Ensure `uv_crv` lies on the same periodic copy of `trim_uv` at vertex `V`.
    let q_v = uv_crv.evaluate_point(k, v_t)?;
    let t_along = ((q_v.x - a_uv.x) * dx + (q_v.y - a_uv.y) * dy) / (seg_len * seg_len);
    if !t_along.is_finite()
        || !(-0.01..=1.01).contains(&t_along)
        || signed_inward(q_v).abs() > 1e-3 * seg_len.max(1.0)
    {
        return Ok(false);
    }

    // Adjacent interval must move strictly outside `fe`'s UV trim band.
    let q_adj_mid = uv_crv.evaluate_point(k, 0.5 * (adj_interval.min() + adj_interval.max()))?;
    let s_adj_mid = signed_inward(q_adj_mid);
    if !s_adj_mid.is_finite() || s_adj_mid >= -(uv_tol + round_err(q_adj_mid, 0.0)) {
        return Ok(false);
    }

    // Neither the stub nor the adjacent interval may enter `fe`'s interior past `E`'s zone.
    let stays_out_of_interior = |hull: &[(Point3, f64)]| {
        hull.iter().all(|&(q, qerr)| {
            let s = signed_inward(q);
            let err = uv_tol + round_err(q, qerr);
            s.is_finite() && err.is_finite() && s <= err
        })
    };
    Ok(stays_out_of_interior(&uv_hull) && stays_out_of_interior(&adj_uv_hull))
}

/// Drops, in each non-coincident face pair `(F1, F2)`, a grazing stub along a boundary edge
/// `E` of one face (`F_e`) right before an end vertex `V` of `E`, when:
/// - the adjacent interval across the free end `P` leaves `F_e` (`Unknown`),
/// - the intersection curve over the stub and its adjacent interval is certified by
///   convex-hull enclosure to stay out of `F_e`'s interior past `E`'s tolerance band (via a
///   planar neighbour face `Z` in 3D or a straight UV trim line) and the adjacent interval's
///   midpoint lies strictly outside `E`'s tolerance band on the exterior side
///   ([`proved_outside_trim`]),
/// - `E`'s other faces `Z` have no curve along `E` against the opposite face `F_f`, and
/// - no other curve interval in the intersection meets `P`.
///
/// The exact contact at `V` is preserved by adding `V`'s 3D point to the pair's single-point
/// intersections (if not already covered). Any case whose side cannot be certified is kept.
///
/// # Errors
///
/// Cancellation; mismatched classification lengths; curve evaluation and topology errors.
pub(super) fn drop_grazing_edge_spurs<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    // Collect candidates under `&*brep` first so the UV side proof can borrow `&mut brep`
    // for `edgeuse_evaluate_binormal` without aliasing `intersections`.
    struct Candidate<O> {
        pi: usize,
        ci: usize,
        ll: usize,
        e_handle: O,
        fe_handle: O,
        curve_3d_handle: O,
        uv_handle: Option<O>,
        e_tol: f64,
        interval: Extent1d,
        adj_interval: Extent1d,
        v_t: f64,
        v_pt: Point3,
    }
    let mut candidates: Vec<Candidate<O>> = Vec::new();
    {
        let g = &*brep;
        for (pi, (f1, f2, are_coincident, fi, _)) in intersections.iter().enumerate() {
            if *are_coincident {
                continue;
            }
            let [cc_3d, cc_uv1, cc_uv2] = &fi.cc_curves;
            for (ci, (c1, c2)) in fi.cc1.iter().zip(fi.cc2.iter()).enumerate() {
                if c1.size() != c2.size() {
                    return Err(SolidError::boolean_defect(
                        OP_SPUR,
                        BooleanStage::Intersect,
                        "the two classifications of one curve differ in length, though the \
                         intersection homogenizes them first",
                    ));
                }
                let at = cc_3d.iter().position(|&h| Some(h) == c1.curve());
                let uv_on = |list: &[O]| at.and_then(|j| list.get(j).copied());
                for ll in 0..c1.size() {
                    k.check_cancelled(OP_SPUR)?;
                    for (e_is_1, (on_e, on_f), (fe_handle, ff_handle), uv_handle) in [
                        (true, (c1, c2), (*f1, *f2), uv_on(cc_uv1)),
                        (false, (c2, c1), (*f2, *f1), uv_on(cc_uv2)),
                    ] {
                        let Some(curve_3d_handle) = on_e.curve() else {
                            continue;
                        };
                        let ivl_e = on_e.at(ll)?;
                        let ivl_f = on_f.at(ll)?;
                        if !can_imprint(ivl_f.mid.point_class()) {
                            continue;
                        }
                        let Some(e_handle) = ivl_e.mid.object() else {
                            continue;
                        };
                        let Some(ends) = partial_edge_run(g, ivl_e) else {
                            continue;
                        };
                        let (b_e, eid, v1, v2) = ends;
                        let start_v = (ivl_e.start.point_class() == PointClassType::Vertex)
                            .then(|| ivl_e.start.object().and_then(|o| vertex_of(g, b_e, o)))
                            .flatten()
                            .filter(|&v| v == v1 || v == v2);
                        let end_v = (ivl_e.end.point_class() == PointClassType::Vertex)
                            .then(|| ivl_e.end.object().and_then(|o| vertex_of(g, b_e, o)))
                            .flatten()
                            .filter(|&v| v == v1 || v == v2);
                        let (p_is_start, v_t, p_t) = match (start_v, end_v) {
                            (Some(_), None)
                                if ivl_e.end.point_class() == PointClassType::Edge
                                    && end_on_edge(
                                        g,
                                        ends,
                                        ivl_e.end.point_class(),
                                        ivl_e.end.object(),
                                    ) =>
                            {
                                (false, ivl_e.interval.min(), ivl_e.interval.max())
                            }
                            (None, Some(_))
                                if ivl_e.start.point_class() == PointClassType::Edge
                                    && end_on_edge(
                                        g,
                                        ends,
                                        ivl_e.start.point_class(),
                                        ivl_e.start.object(),
                                    ) =>
                            {
                                (true, ivl_e.interval.max(), ivl_e.interval.min())
                            }
                            _ => continue,
                        };
                        // Adjacent interval across the free end `p_end` must leave `fe` outside.
                        let adj_ll = if p_is_start {
                            ll.checked_sub(1)
                        } else {
                            (ll + 1 < on_e.size()).then_some(ll + 1)
                        };
                        let Some(adj_ll) = adj_ll else {
                            continue;
                        };
                        let adj_ivl = on_e.at(adj_ll)?;
                        if adj_ivl.mid.point_class() != PointClassType::Unknown {
                            continue;
                        }
                        let adj_interval = adj_ivl.interval;
                        // `E` must be a non-seam manifold edge of `fe` with at least one other face `Z`.
                        let Some((fe_brep, fe_id)) = face_of(g, fe_handle) else {
                            continue;
                        };
                        if !core::ptr::eq(fe_brep, b_e) {
                            continue;
                        }
                        let e_faces = edge::faces(b_e, eid, None)?;
                        if e_faces.iter().filter(|&&f| f == fe_id).count() != 1 {
                            continue;
                        }
                        let zs: Vec<FaceId> = e_faces.into_iter().filter(|&f| f != fe_id).collect();
                        if zs.is_empty() {
                            continue;
                        }
                        // Check that no `(ff, z)` pair in `intersections` runs along `E`.
                        let Some((ff_brep, ff_id)) = face_of(g, ff_handle) else {
                            continue;
                        };
                        let mut supported_by_z = false;
                        for (of1, of2, _, ofi, _) in intersections.iter() {
                            let (z_handle, f_handle, z_is_1) = if e_is_1 {
                                (*of1, *of2, true)
                            } else {
                                (*of2, *of1, false)
                            };
                            let Some((ob_f, of_id)) = face_of(g, f_handle) else {
                                continue;
                            };
                            let Some((ob_z, oz_id)) = face_of(g, z_handle) else {
                                continue;
                            };
                            if !core::ptr::eq(ob_f, ff_brep)
                                || of_id != ff_id
                                || !core::ptr::eq(ob_z, b_e)
                                || !zs.contains(&oz_id)
                            {
                                continue;
                            }
                            let ccs = if z_is_1 { &ofi.cc1 } else { &ofi.cc2 };
                            for occ in ccs {
                                for oll in 0..occ.size() {
                                    if let Some((ob, oe)) =
                                        occ.at(oll)?.mid.object().and_then(|o| edge_of(g, o))
                                    {
                                        if core::ptr::eq(ob, b_e) && oe == eid {
                                            supported_by_z = true;
                                            break;
                                        }
                                    }
                                }
                                if supported_by_z {
                                    break;
                                }
                            }
                            if supported_by_z {
                                break;
                            }
                        }
                        if supported_by_z {
                            continue;
                        }
                        // Check that no other interval anywhere in `intersections` has an end near `p_pt`.
                        let Some(p_pt) = point_of(k, g, on_e, p_t)? else {
                            continue;
                        };
                        let Some(v_pt) = point_of(k, g, on_e, v_t)? else {
                            continue;
                        };
                        let e_tol = ivl_e.mid.obj_zone_tol_3d(k, g)?;
                        let mut other_event_at_p = false;
                        'scan: for (opi, (_, _, _, ofi, _)) in intersections.iter().enumerate() {
                            for (oci, (oc1, oc2)) in ofi.cc1.iter().zip(ofi.cc2.iter()).enumerate()
                            {
                                if oc1.size() != oc2.size() {
                                    continue;
                                }
                                for oll in 0..oc1.size() {
                                    if opi == pi && oci == ci && (oll == ll || oll == adj_ll) {
                                        continue;
                                    }
                                    let (oi1, oi2) = (oc1.at(oll)?, oc2.at(oll)?);
                                    if !can_imprint(oi1.mid.point_class())
                                        || !can_imprint(oi2.mid.point_class())
                                    {
                                        continue;
                                    }
                                    for (t_end, pc1, pc2) in [
                                        (oi1.interval.min(), &oi1.start, &oi2.start),
                                        (oi1.interval.max(), &oi1.end, &oi2.end),
                                    ] {
                                        if !can_imprint(pc1.point_class())
                                            || !can_imprint(pc2.point_class())
                                        {
                                            continue;
                                        }
                                        let Some(q) = point_of(k, g, oc1, t_end)? else {
                                            continue;
                                        };
                                        let q_tol = e_tol
                                            .max(pc1.obj_zone_tol_3d(k, g)?)
                                            .max(pc2.obj_zone_tol_3d(k, g)?);
                                        if q.distance(p_pt) <= q_tol {
                                            other_event_at_p = true;
                                            break 'scan;
                                        }
                                    }
                                }
                            }
                        }
                        if other_event_at_p {
                            continue;
                        }
                        candidates.push(Candidate {
                            pi,
                            ci,
                            ll,
                            e_handle,
                            fe_handle,
                            curve_3d_handle,
                            uv_handle,
                            e_tol,
                            interval: ivl_e.interval,
                            adj_interval,
                            v_t,
                            v_pt,
                        });
                        break;
                    }
                }
            }
        }
    }

    // Certify each candidate's exterior side before removing it.
    let mut drops: Vec<(usize, usize, usize, Point3)> = Vec::new();
    for cand in candidates {
        if proved_outside_trim(
            k,
            brep,
            cand.e_handle,
            cand.fe_handle,
            cand.curve_3d_handle,
            cand.uv_handle,
            cand.e_tol,
            cand.interval,
            cand.adj_interval,
            cand.v_t,
            cand.v_pt,
        )? {
            drops.push((cand.pi, cand.ci, cand.ll, cand.v_pt));
        }
    }
    // Remove in reverse index order so earlier indices stay valid.
    let mut dropped = 0;
    for (pi, ci, ll, v_pt) in drops.into_iter().rev() {
        let Some((_, _, _, fi, int_pts)) = intersections.get_mut(pi) else {
            continue;
        };
        let (Some(c1), Some(c2)) = (fi.cc1.get_mut(ci), fi.cc2.get_mut(ci)) else {
            continue;
        };
        c1.remove_at(ll)?;
        c2.remove_at(ll)?;
        let tol = crate::geom::tol::zone_tol3d(k, crate::geom::tol::USE_DEFAULT);
        if !int_pts.iter().any(|p| p.distance(v_pt) <= tol) {
            int_pts.push(v_pt);
        }
        dropped += 1;
    }
    Ok(dropped)
}

#[cfg(test)]
mod tests {
    use super::optional_check;
    use crate::error::SolidError;

    #[test]
    fn optional_check_maps_non_cancel_errors_and_propagates_cancellation() {
        assert_eq!(optional_check(Ok(42)).unwrap(), Some(42));
        let non_cancel = SolidError::invalid_input("test", "failed check");
        assert_eq!(optional_check::<i32>(Err(non_cancel)).unwrap(), None);

        let cancelled = SolidError::cancelled("test");
        assert!(optional_check::<i32>(Err(cancelled))
            .unwrap_err()
            .is_cancelled());

        let out_of_fuel = SolidError::OutOfFuel {
            operation: "test",
            spent: 1,
            limit: 1,
        };
        assert!(optional_check::<i32>(Err(out_of_fuel))
            .unwrap_err()
            .is_cancelled());
    }
}
