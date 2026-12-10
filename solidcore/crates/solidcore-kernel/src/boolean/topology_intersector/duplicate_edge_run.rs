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
//! ## A run along an edge that ends loose
//!
//! Not upstream (the second cause of the refusal in tangency-labs/solidcraft#29265's
//! family): a face B whose edge E leaves the surface of the other face A of a pair
//! gradually, from a point where it touches it (a full-depth chamfer over a corner arc,
//! whose setback edge E is the blend's and leaves the cylinder A lies on from the vertex V
//! where the arc meets a straight side, by up to 6.7e-4 mm), meets A only at that point.
//! Within the tolerance the surface/surface curve is the first stretch of E from V, until E
//! leaves A's zone at a point P (0.5 µm in the case found), and stops there, as the curve
//! leaves B across E. B's classification reads it as V / E / a point inside E, and A's as
//! inside the face throughout. The interval then makes an edge on A from V to P, and
//! nothing else of the intersection reaches P: a spur in A that the merge cannot place
//! among the faces around it (`make_faceuse`: "no radial sector lies between the faces",
//! or "the vertex related to the other edge use's vertex is not an end of the primary
//! edge").
//!
//! Such an interval is a touch, not a crossing, and is dropped from the pair before any
//! edge or vertex definition is made of it ([`drop_loose_edge_touches`]) when all of
//! these hold:
//! - the pair is not coincident;
//! - on B it runs along part of an edge E: its middle is classified to E, each end to E
//!   or one of E's two vertices, and it is not vertex/E/vertex;
//! - on A both its ends and its middle are classified inside the face (no event of A);
//! - at least one end is classified inside E on B, and every such end is loose: no end
//!   of any other interval of any face pair (that curve's own neighbours included), not
//!   the run's own other end (a run that closes on itself, such as a whole circle lying
//!   along a closed edge, bounds a region and is kept), and no point intersection lies
//!   within the two tolerances of it (the larger zone tolerance of what each end's two
//!   classifications name, added); an end or a tolerance that cannot be read counts as
//!   meeting it;
//! - E does not lie on A as a whole: of the ends of `RUN_PIECES` (16) equal pieces of
//!   E's parameter range, at least one lies farther from A's surface than A's zone
//!   tolerance. An edge that lies within A's zone from end to end is on A in the
//!   classification's own sense, and P on it is not loose: a through bore whose end
//!   circle E lies within the tolerance of a stock's cap A (7e-5 off a 2.5e-3 zone)
//!   meets the cap in a closed curve that hugs E all round, but only the stretch from the
//!   curve's own start P to the bore's seam vertex lies within E's zone (1e-5); the rest
//!   is classified outside the bore's face. That run is part of the hole's boundary in
//!   the cap, the merge closes the hole along E, and the run is kept (`boolean_api`,
//!   `a_nearly_axial_bore_through_a_cylinder_with_step_tolerances`).
//!
//! Dropping it changes no face of A or of B. On A the edge it would make has an end P
//! inside the face that no other edge reaches: a pendant edge, which bounds no region (a
//! loop through it runs up one side and back down the other), and its other end is V, on
//! B's boundary, which is not removed from anything else that reaches it. On B it lies
//! along E (its middle and ends are on E within E's zone) and makes nothing inside B; it
//! only splits E at P, which nothing else uses (E leaves A's zone, so it is not on A).
//! A curve that truly crosses A through B's boundary at P goes on
//! into B's neighbour across E there, and that pair's curve then has an end at P, so the
//! run is not loose and is kept. ARGUED, not proven: the classification reads the run at
//! its ends and middle only; between them it is assumed to stay along E and inside A (the
//! same assumption the classification makes between its samples), and E beyond P is read
//! at its test points only.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`drop_duplicate_edge_runs`] (super) | none (own design) |
//! | [`merge_runs_read_on_neighbour_edges`] (super) | none (own design) |
//! | [`drop_loose_edge_touches`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. No recursion.

use crate::error::boolean::BooleanStage;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::api_queries::{curve_closest_point, surface_closest_point};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face_p2;
use crate::topology::{edge, vertexuse, Brep, EdgeId, VertexId};
use crate::EntityRef;

use super::coincident_strip::FacePairIntersection;

const OP: &str = "boolean::topology_intersector::duplicate_edge_run::drop_duplicate_edge_runs";
const OP_MERGE: &str =
    "boolean::topology_intersector::duplicate_edge_run::merge_runs_read_on_neighbour_edges";
const OP_LOOSE: &str = "boolean::topology_intersector::duplicate_edge_run::drop_loose_edge_touches";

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

/// The point where `cc`'s interval `ivl` starts (`at_end` false) or ends, with the larger
/// of the zone tolerances of what the two classifications there name. `None` when the
/// curve is not there or a tolerance is unknown.
fn end_point<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    (cc, ivl): (&CurveClassification<O>, &CurveInterval<O>),
    other: &CurveInterval<O>,
    at_end: bool,
) -> Result<Option<(Point3, f64)>> {
    let (t, ends) = if at_end {
        (ivl.interval.max(), [&ivl.end, &other.end])
    } else {
        (ivl.interval.min(), [&ivl.start, &other.start])
    };
    let Some(p) = point_of(k, g, cc, t)? else {
        return Ok(None);
    };
    let mut tol: f64 = 0.0;
    for end in ends {
        match end.obj_zone_tol_3d(k, g) {
            Ok(x) => tol = tol.max(x),
            Err(_) => return Ok(None),
        }
    }
    Ok(Some((p, tol)))
}

/// Whether the point `p`, with tolerance `tol`, the start (`own_end` false) or end of
/// interval `own` (pair, curve, interval), is met by anything else of the intersection: an
/// end of another interval of any face pair, the other end of `own` itself (a run that
/// closes on itself), or a point intersection, within the two tolerances (a point's own:
/// none). An end whose point or tolerance is unknown counts as meeting it.
fn met_elsewhere<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &[FacePairIntersection<O>],
    (own, own_end): ([usize; 3], bool),
    (p, tol): (Point3, f64),
) -> Result<bool> {
    for (pi, (_, _, _, fi, int_pts)) in intersections.iter().enumerate() {
        if int_pts
            .iter()
            .chain(&fi.points_3d)
            .any(|q| (p - *q).length() <= tol)
        {
            return Ok(true);
        }
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            for ll in 0..c1.size().min(c2.size()) {
                k.check_cancelled(OP_LOOSE)?;
                let (i1, i2) = (c1.at(ll)?, c2.at(ll)?);
                for at_end in [false, true] {
                    if [pi, ci, ll] == own && at_end == own_end {
                        continue;
                    }
                    match end_point(k, g, (c1, i1), i2, at_end)? {
                        Some((q, q_tol)) if (p - q).length() > tol + q_tol => {}
                        _ => return Ok(true),
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether the whole of the edge `e` of `b` lies on the surface of the face `face` names:
/// each test point of the edge's interval (its ends and the ends of [`RUN_PIECES`] equal
/// pieces) lies within `tol`, the face's zone tolerance, of that surface (module docs).
/// `true` when anything cannot be read (the run is kept).
fn edge_lies_on_face<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    (b, e): (&Brep, EdgeId),
    face: O,
    tol: f64,
) -> Result<bool> {
    let Some((fb, EntityRef::Face(f))) = g.topology_entity(face) else {
        return Ok(true);
    };
    let Some(surface) = face_p2::surface(fb, f)? else {
        return Ok(true);
    };
    let Some(edge_curve) = edge::evaluation_curve(b, e)? else {
        return Ok(true);
    };
    let range = edge::interval(b, e)?;
    let mut worst: f64 = 0.0;
    for i in 0..=RUN_PIECES {
        k.check_cancelled(OP_LOOSE)?;
        let t = range.min() + range.length() * f64::from(i) / f64::from(RUN_PIECES);
        let q = edge_curve.evaluate_point(k, t)?;
        let Ok(near) = surface_closest_point(k, surface, q) else {
            return Ok(true);
        };
        worst = worst.max((q - near.closest.point).length());
    }
    Ok(worst <= tol)
}

/// Whether interval `ll` of a curve, classified `on_b` on face B and `on_a` on the pair's
/// other face A, is a touch along an edge E of B that ends loose (module docs, "A run
/// along an edge that ends loose"): on B a run along part of E, on A inside the face at
/// both ends and the middle, and every end of it inside E met by nothing else of the
/// intersection (its own other end included).
fn touch_along_edge<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &[FacePairIntersection<O>],
    own: [usize; 3],
    (on_b, on_a): (&CurveClassification<O>, &CurveClassification<O>),
) -> Result<bool> {
    let ll = own[2];
    let (ib, ia) = (on_b.at(ll)?, on_a.at(ll)?);
    let Some((b, e, _, _)) = partial_edge_run(g, ib) else {
        return Ok(false);
    };
    // (no event of A: inside the face at both ends and the middle)
    if [&ia.start, &ia.mid, &ia.end]
        .iter()
        .any(|pc| pc.point_class() != PointClassType::Face)
    {
        return Ok(false);
    }
    let mut loose = false;
    for (end, at_end) in [(&ib.start, false), (&ib.end, true)] {
        // (an end at one of E's vertices is a point of B's boundary graph already)
        if end.point_class() != PointClassType::Edge {
            continue;
        }
        let Some(at) = end_point(k, g, (on_b, ib), ia, at_end)? else {
            return Ok(false);
        };
        if met_elsewhere(k, g, intersections, (own, at_end), at)? {
            return Ok(false);
        }
        loose = true;
    }
    if !loose {
        return Ok(false);
    }
    // (an edge that lies in A's zone whole is on A, and reaches every end of the run)
    let (Some(face), Ok(tol_a)) = (ia.mid.object(), ia.mid.obj_zone_tol_3d(k, g)) else {
        return Ok(false);
    };
    Ok(!edge_lies_on_face(k, g, (b, e), face, tol_a)?)
}

/// Drops from each face pair that is not coincident every curve interval that touches
/// one face A of the pair only along an edge E of the other face B and ends loose inside
/// A and E (module docs, "A run along an edge that ends loose"). Decided over the
/// intersection as it stands, then removed from both faces' classifications.
///
/// Returns the number of intervals dropped.
///
/// # Errors
///
/// Cancellation; a curve whose two classifications differ in length (a defect: every
/// caller homogenizes them first); those of the curve evaluations.
pub(super) fn drop_loose_edge_touches<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    intersections: &mut [FacePairIntersection<O>],
) -> Result<usize> {
    let mut dropped: Vec<[usize; 3]> = Vec::new();
    for (pi, (_, _, are_coincident, fi, _)) in intersections.iter().enumerate() {
        if *are_coincident {
            continue;
        }
        for (ci, (c1, c2)) in fi.cc1.iter().zip(&fi.cc2).enumerate() {
            if c1.size() != c2.size() {
                return Err(SolidError::boolean_defect(
                    OP_LOOSE,
                    BooleanStage::Intersect,
                    "the two classifications of one curve differ in length, though the \
                     intersection homogenizes them first",
                ));
            }
            for ll in 0..c1.size() {
                k.check_cancelled(OP_LOOSE)?;
                let own = [pi, ci, ll];
                if touch_along_edge(k, g, intersections, own, (c2, c1))?
                    || touch_along_edge(k, g, intersections, own, (c1, c2))?
                {
                    dropped.push(own);
                }
            }
        }
    }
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
