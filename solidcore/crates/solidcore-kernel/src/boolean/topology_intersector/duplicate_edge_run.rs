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
//! The two intervals are one run along E, and are merged into one before any edge or
//! vertex definition is made ([`merge_runs_read_on_neighbour_edges`]) when all of these
//! hold:
//! - the pair is not coincident, and the intervals are adjacent ones of one curve;
//! - on B, their middles are classified to two different edges E and G of one B-rep, and
//!   their common end P to one object, which is G, E or one of E's vertices;
//! - the interval read on G ends away from P on E or one of E's two vertices;
//! - every test point of the curve over the interval read on G (its two ends and the
//!   ends of 16 equal parameter pieces) lies within E's zone tolerance of E over E's own
//!   interval (the distance to E's point at the closest parameter clamped to E's
//!   interval, an upper bound of the distance to E's trimmed curve);
//! - on A, both middles and the common end are classified to one class and object, so P
//!   is no event of A.
//!
//! The merged interval runs from the first one's start to the second one's end; its
//! middle on B is the middle of the interval read on E (a point of the merged run, read
//! on E) and its middle on A the first interval's. P is then no event on either face, the
//! curve makes E on A once, and G is left whole on B. Within the tolerance that is the
//! intersection: the curve over the interval read on G lies within E's zone of E, as the
//! interval read on E does by its classification. ARGUED, not proven: between test points
//! the curve is assumed to stay within E's zone (the same assumption the classification
//! makes between its samples; no certified curve/curve bound covers a rational E, see
//! above). Where any test point is farther, or a classification differs, the intervals
//! stay as they were.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`drop_duplicate_edge_runs`] (super) | none (own design) |
//! | [`merge_runs_read_on_neighbour_edges`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. No recursion.

use crate::error::boolean::BooleanStage;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::tol::are_parallel;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::api_queries::curve_closest_point;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertexuse, Brep, EdgeId, FaceId, VertexId};
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;
use super::p1::can_imprint;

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
        let Ok(near) = curve_closest_point(k, &edge_curve, p) else {
            return Ok(false);
        };
        let q = edge_curve.evaluate_point(k, range.clamp_value(near.parameter))?;
        // A NaN distance or tolerance refuses the merge rather than passing it.
        let d = (p - q).length();
        if d.is_nan() || tol.is_nan() || d > tol {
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

/// Merges, in each face pair that is not coincident, two adjacent intervals of one curve
/// that are one run along an edge E of a face B, which the classification on B splits
/// where the run enters the zone of a neighbour edge G of B (module docs, "A run read on
/// a neighbour edge"). The merged interval spans both and its ends are their outer ends;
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
                for (cc, on_b) in [(&mut *c1, b_is_1), (&mut *c2, !b_is_1)] {
                    let next = *cc.at(ll + 1)?;
                    let ivl = cc.at_mut(ll)?;
                    ivl.end = next.end;
                    ivl.interval = Extent1d::from_min_max(ivl.interval.min(), next.interval.max());
                    if on_b {
                        ivl.mid = e_mid;
                    }
                    cc.remove_at(ll + 1)?;
                }
                merged += 1;
            }
        }
    }
    Ok(merged)
}

/// The face a classification object names, with its B-rep.
fn face_of<O: ClassObject>(g: &impl ClassGeometry<O>, o: O) -> Option<(&Brep, FaceId)> {
    match g.topology_entity(o)? {
        (b, EntityRef::Face(f)) => Some((b, f)),
        _ => None,
    }
}

/// Whether `c` (at parameter `t_c`) is tangent to edge `e` of `b` at vertex `v` (`are_parallel`).
fn tangent_to_edge_at_vertex(
    k: &Kernel,
    c: &crate::curve::curve::Curve,
    t_c: f64,
    b: &Brep,
    e: EdgeId,
    v: VertexId,
) -> Result<bool> {
    let Ok(rec) = b.edge(e) else {
        return Ok(false);
    };
    let Some(e_curve) = rec.curve.as_ref() else {
        return Ok(false);
    };
    let v_pt = match b.vertex(v) {
        Ok(vr) => vr.point,
        Err(_) => return Ok(false),
    };
    let p_min = e_curve.evaluate_point(k, rec.interval.min())?;
    let p_max = e_curve.evaluate_point(k, rec.interval.max())?;
    let t_e = if p_min.distance(v_pt) <= p_max.distance(v_pt) {
        rec.interval.min()
    } else {
        rec.interval.max()
    };
    let dc = c.evaluate(k, t_c, 1, true, true)?;
    let de = e_curve.evaluate(k, t_e, 1, true, true)?;
    let (Some(&tc), Some(&te)) = (dc.get(1), de.get(1)) else {
        return Ok(false);
    };
    Ok(are_parallel(tc, te, None))
}

/// Drops, in each non-coincident face pair `(F1, F2)`, a tangential grazing stub along a
/// boundary edge `E` of one face (`F_e`) that enters `E`'s zone tolerance from outside `F_e`
/// (`Unknown`) right before an end vertex `V` of `E`, when `E`'s other faces `Z` have no
/// curve along `E` against the opposite face `F_f` and no other curve interval in the
/// intersection meets the stub's free interior end `P`.
///
/// The exact contact at `V` is preserved by adding `V`'s 3D point to the pair's single-point
/// intersections (if not already covered).
///
/// # Errors
///
/// Cancellation; mismatched classification lengths; curve evaluation and topology errors.
pub(super) fn drop_grazing_edge_spurs<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    // Collect drops as (pair_idx, curve_idx, ivl_idx, v_pt_to_keep).
    let mut drops: Vec<(usize, usize, usize, Point3)> = Vec::new();
    for (pi, (f1, f2, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        for (ci, (c1, c2)) in fi.cc1.iter().zip(fi.cc2.iter()).enumerate() {
            if c1.size() != c2.size() {
                return Err(SolidError::boolean_defect(
                    OP_SPUR,
                    BooleanStage::Intersect,
                    "the two classifications of one curve differ in length, though the \
                     intersection homogenizes them first",
                ));
            }
            for ll in 0..c1.size() {
                k.check_cancelled(OP_SPUR)?;
                let mut found_v_pt: Option<Point3> = None;
                for (e_is_1, (on_e, on_f), (fe_handle, ff_handle)) in
                    [(true, (c1, c2), (*f1, *f2)), (false, (c2, c1), (*f2, *f1))]
                {
                    let ivl_e = on_e.at(ll)?;
                    let ivl_f = on_f.at(ll)?;
                    if !can_imprint(ivl_f.mid.point_class()) {
                        continue;
                    }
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
                    let (vertex, p_is_start, v_t, p_t) = match (start_v, end_v) {
                        (Some(v), None)
                            if ivl_e.end.point_class() == PointClassType::Edge
                                && end_on_edge(
                                    g,
                                    ends,
                                    ivl_e.end.point_class(),
                                    ivl_e.end.object(),
                                ) =>
                        {
                            (v, false, ivl_e.interval.min(), ivl_e.interval.max())
                        }
                        (None, Some(v))
                            if ivl_e.start.point_class() == PointClassType::Edge
                                && end_on_edge(
                                    g,
                                    ends,
                                    ivl_e.start.point_class(),
                                    ivl_e.start.object(),
                                ) =>
                        {
                            (v, true, ivl_e.interval.max(), ivl_e.interval.min())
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
                    if on_e.at(adj_ll)?.mid.point_class() != PointClassType::Unknown {
                        continue;
                    }
                    // The curve must meet `E` tangentially at `vertex`.
                    let Some(curve) = on_e.curve().and_then(|h| g.curve(h)) else {
                        continue;
                    };
                    if !tangent_to_edge_at_vertex(k, curve, v_t, b_e, eid, vertex)? {
                        continue;
                    }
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
                        for (oci, (oc1, oc2)) in ofi.cc1.iter().zip(ofi.cc2.iter()).enumerate() {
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
                    found_v_pt = Some(v_pt);
                    break;
                }
                if let Some(v_pt) = found_v_pt {
                    drops.push((pi, ci, ll, v_pt));
                }
            }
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
