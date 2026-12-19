//! Certified repair of `SmBrep::Test #0–#4 Bad Gap` defects (edge/surface, vertex/edge, and
//! vertex/face gaps exceeding local tolerances).
//!
//! Follows `docs/validity-and-tolerances.md` §8:
//! - Certified bounds only (`curve_face_gap_bound_within`, `bounds::point_at_curve`,
//!   `point_face_gap_bound`), never 20-sample estimates.
//! - Clearance proofs (`edge_tube_reaches`, `vertex_ball_reaches`) and size/length caps
//!   (`LARGE_SMALL_SIZE_RATIO`, `GROWTH_PAST_RATIO`, edge length, `MAX_ZONE_TOL`) before keeping
//!   any tolerance growth.
//! - Recorded moves, grown entities, old/new tolerances, and refusal reasons.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, native_failure, Result, SolidError};
use crate::geom::assert_array::AssertArray;
use crate::geom::certified::next_up;
use crate::geom::extent1d::Extent1d;
use crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::heal::gap::{EdgeEdgeGap, EdgeFaceGap, Gap, VertexEdgeGap, VertexFaceGap};
use crate::heal::stitch::bounds;
use crate::heal::tolerance_defects::{planar_trim, plane_map, re_ended_ends};
use crate::kernel::Kernel;
use crate::math::{Point3, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::query::curve_surface_gap::{
    curve_face_gap_bound_within, line_evaluation_slack, point_face_gap_bound,
};
use crate::surface::surface::p2::DropCurveFail;
use crate::surface::surface::Surface;
use crate::topology::brep::validation::{
    edge_tube_reaches_trimmed, vertex_ball_reaches, GROWTH_PAST_RATIO,
};
use crate::topology::edge::NotifyEnv;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::{
    edge, face, loopuse, trimming_tools, vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId,
    LoopId, ObjectHandle, VertexId, VertexuseId,
};

const OP: &str = "heal::bad_gaps";

/// Maximum zone tolerance allowed by record conversion (`MAX_TOLERANCE / 2.0`).
const MAX_ZONE_TOL: f64 = 0.5;

/// ULPs added on top of an outward-rounded certified gap bound so SMLib's `<=` checks tolerate
/// evaluator/record round-trip rounding.
const GUARD_ULPS: usize = 4;

/// A vertex moved to the center of its incident curve endpoints to shrink vertex gaps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexMove {
    /// Moved vertex id.
    pub vertex: VertexId,
    /// Euclidean distance the vertex moved, mm.
    pub distance: f64,
}

/// An edge whose tolerance was grown to a certified edge-to-face gap bound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrownEdge {
    /// Edge whose tolerance grew.
    pub edge: EdgeId,
    /// Zone tolerance before repair, mm.
    pub old_tolerance: f64,
    /// Zone tolerance after repair, mm.
    pub new_tolerance: f64,
    /// Certified upper bound on edge-to-face gap covered, mm.
    pub certified_gap: f64,
}

/// A vertex whose tolerance was grown to cover certified vertex gaps and/or incident edge tolerances.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrownVertex {
    /// Vertex whose tolerance grew.
    pub vertex: VertexId,
    /// Zone tolerance before repair, mm.
    pub old_tolerance: f64,
    /// Zone tolerance after repair, mm.
    pub new_tolerance: f64,
    /// Largest certified vertex gap covered, mm.
    pub certified_gap: f64,
}

/// An edge whose 3D curve endpoint(s) and UV trims were snapped onto its vertex(es).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeSnap {
    /// Snapped edge id.
    pub edge: EdgeId,
    /// Largest 3D endpoint move distance, mm.
    pub distance: f64,
}

/// Why an edge, vertex, or loop failing `Bad Gap` or trimming checks was not repaired.
#[derive(Debug, Clone, PartialEq)]
pub enum GapRefusal {
    /// Certified gap exceeds caller's repair limit.
    ExceedsMaxGap {
        /// Certified gap bound, mm.
        gap: f64,
        /// Caller limit, mm.
        max_gap: f64,
    },
    /// Gap could not be certified within caller's repair limit (`max_gap`).
    NotCertifiedWithinMaxGap {
        /// Caller limit, mm.
        max_gap: f64,
    },
    /// Required tolerance reaches `LARGE_SMALL_SIZE_RATIO` / `GROWTH_PAST_RATIO` cap.
    ExceedsRatioLimit {
        /// Tolerance needed, mm.
        needed: f64,
        /// Ratio cap for the body tolerance, mm.
        limit: f64,
    },
    /// Required tolerance exceeds kernel's maximum zone tolerance.
    ExceedsMaxZone {
        /// Tolerance needed, mm.
        needed: f64,
        /// Maximum zone tolerance, mm.
        limit: f64,
    },
    /// Required tolerance is not strictly less than the edge's length (`SmEdge::Test #7`).
    ExceedsEdgeLength {
        /// Tolerance needed, mm.
        needed: f64,
        /// Approximate curve length of the edge, mm.
        edge_length: f64,
    },
    /// Grown edge tolerance tube may reach non-incident topology.
    TubeReachesOtherTopology,
    /// Grown vertex tolerance ball may reach non-incident topology.
    BallReachesOtherTopology,
    /// Edge curve endpoint is farther from its vertex than `vertex.tolerance + edge.tolerance`.
    EdgeEndOffVertex {
        /// Endpoint distance to vertex, mm.
        distance: f64,
        /// Allowed vertex + edge zone tolerance, mm.
        tolerance: f64,
    },
    /// Loop UV trimming junction gap exceeds its loop tolerance (`SmTrimmingTools::Test #0–#2`).
    TrimmingGap {
        /// Measured junction gap (3D mm or UV units depending on failing test).
        gap: f64,
        /// Loop tolerance limit for the failing check.
        tolerance: f64,
    },
    /// Edge curve kind has no certified enclosure.
    UncertifiedCurve,
    /// Incident face surface or gap has no certified enclosure.
    UncertifiedSurface,
    /// Missing curve, surface, domain, or invalid interval.
    MissingGeometry,
}

/// Summary of certified `Bad Gap` and trimming repairs attempted on a `Brep`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BadGapHealed {
    /// Vertices re-centered onto their incident curve ends.
    pub moved_vertices: Vec<VertexMove>,
    /// Edges whose tolerances grew to certified edge-to-face bounds.
    pub grown_edges: Vec<GrownEdge>,
    /// Vertices whose tolerances grew to cover gaps or incident edge tolerances.
    pub grown_vertices: Vec<GrownVertex>,
    /// Edges whose 3D curve endpoints were snapped onto their vertices (with rebuilt UV trims).
    pub snapped_edges: Vec<EdgeSnap>,
    /// Number of edgeuses whose stale UV trim curves were rebuilt on failing loops.
    pub rebuilt_trims: usize,
    /// Edges that failed `Test #4` or `Test #61` and could not be repaired safely.
    pub refused_edges: Vec<(EdgeId, GapRefusal)>,
    /// Vertices that failed `Test #0–#3` and could not be repaired safely.
    pub refused_vertices: Vec<(VertexId, GapRefusal)>,
    /// Loops that failed `SmTrimmingTools::Test #0–#2` and could not be repaired safely.
    pub refused_loops: Vec<(LoopId, GapRefusal)>,
}

fn bump_ulps(x: f64, count: usize) -> f64 {
    let mut v = x;
    for _ in 0..count {
        v = next_up(v);
    }
    v
}

/// Extracts a `BSplineCurve` sharing the exact parameterisation of `c`, if supported.
fn curve_as_bspline<'a>(k: &Kernel, c: &'a Curve) -> Result<Option<Cow<'a, BSplineCurve>>> {
    match c.kind() {
        CurveKind::BSpline(bs) => Ok(Some(Cow::Borrowed(bs))),
        CurveKind::Line(l) => Ok(Some(l.base_with_nurb()?)),
        CurveKind::Ellipse(e) => {
            if e.base().nurb.is_some() {
                Ok(Some(Cow::Borrowed(e.base())))
            } else {
                let mut copy = e.clone();
                if let Err(err) = copy.ensure_nurb_for_assert(k) {
                    if err.is_unported_or_cancelled() {
                        return Err(err);
                    }
                    return Ok(None);
                }
                Ok(copy
                    .base()
                    .nurb
                    .is_some()
                    .then(|| Cow::Owned(copy.base().clone())))
            }
        }
        CurveKind::Hyperbola(h) => {
            if h.base().nurb.is_some() {
                Ok(Some(Cow::Borrowed(h.base())))
            } else {
                let mut copy = h.clone();
                if let Err(err) = copy.make_nurb(c.owner()) {
                    if err.is_unported_or_cancelled() {
                        return Err(err);
                    }
                    return Ok(None);
                }
                Ok(copy
                    .base()
                    .nurb
                    .is_some()
                    .then(|| Cow::Owned(copy.base().clone())))
            }
        }
        CurveKind::Parabola(p) => {
            if p.base().nurb.is_some() {
                Ok(Some(Cow::Borrowed(p.base())))
            } else {
                let mut copy = p.clone();
                if let Err(err) = copy.make_nurb(c.owner()) {
                    if err.is_unported_or_cancelled() {
                        return Err(err);
                    }
                    return Ok(None);
                }
                Ok(copy
                    .base()
                    .nurb
                    .is_some()
                    .then(|| Cow::Owned(copy.base().clone())))
            }
        }
        _ => Ok(None),
    }
}

/// Largest distance from vertex `v`'s point to every incident UV trim endpoint evaluated on its face.
fn max_trim_end_distance(k: &Kernel, b: &Brep, v: VertexId, at: Point3) -> Result<Option<f64>> {
    let mut worst = 0.0_f64;
    for e in vertex::edges(b, v, None)? {
        let (start, end) = edge::start_end_vertices(b, e)?;
        for &eu in &b.edge(e)?.edgeuses {
            let Some(trim) = b.edgeuse(eu)?.uv_trim_curve.as_ref() else {
                continue;
            };
            let Some(f) = eu1::face(b, eu)? else {
                continue;
            };
            let Some(surface) = b.face(f)?.surface.as_ref() else {
                continue;
            };
            let domain = trim.natural_interval();
            for (here, t) in [(start, domain.min()), (end, domain.max())] {
                if here != Some(v) {
                    continue;
                }
                let uv = match trim.evaluate_point(k, t) {
                    Ok(p) => p,
                    Err(err) if err.is_unported_or_cancelled() => return Err(err),
                    Err(_) => return Ok(None),
                };
                let sp = match surface.evaluate_point(k, Point2::new(uv.x, uv.y)) {
                    Ok(p) => p,
                    Err(err) if err.is_unported_or_cancelled() => return Err(err),
                    Err(_) => return Ok(None),
                };
                let d = sp.distance(at);
                if !d.is_finite() {
                    return Ok(None);
                }
                worst = worst.max(d);
            }
        }
    }
    Ok(Some(worst))
}

fn reset_vertex_gap_caches(b: &mut Brep, v: VertexId) -> Result<()> {
    for vu in vertex::vertexuses(b, v)? {
        let u = b.vertexuse_mut(vu)?;
        u.vertex_edge_gap.reset();
        u.vertex_face_gap.reset();
    }
    Ok(())
}

/// Fresh worst gap and 3D curve endpoints for vertex `v`.
fn vertex_gaps_and_ends(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<(f64, Vec<Point3>)> {
    let mut worst = 0.0_f64;
    let mut ends = Vec::new();
    for vu in vertex::vertexuses(b, v)? {
        if let Some(g) = vertexuse::vertex_edge_gap(k, b, vu, true)? {
            if g.gap_3d.is_finite() {
                worst = worst.max(g.gap_3d);
            }
            if g.edge_t != UNDEF_DOUBLE && g.edge_t.is_finite() {
                if let Ok((_, end_pt)) = Gap::VertexEdge(g).gap_end_points(k, b) {
                    ends.push(end_pt);
                }
            }
        }
        if let Some(g) = vertexuse::vertex_face_gap(k, b, vu, true)? {
            if g.gap_3d.is_finite() {
                worst = worst.max(g.gap_3d);
            }
        }
    }
    Ok((worst, ends))
}

fn probe_edge_tube_reaches_trimmed(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    b.with_local_rollback(|probe| edge_tube_reaches_trimmed(k, probe, e), |_| false)
}

fn probe_vertex_ball_reaches(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<bool> {
    b.with_local_rollback(|probe| vertex_ball_reaches(k, probe, v), |_| false)
}

#[allow(clippy::too_many_arguments)]
fn recenter_move_passes(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    target: Point3,
    old_worst: f64,
    old_trim: f64,
    cur_tol: f64,
    max_gap: f64,
    vertex_ratio_limit: f64,
) -> Result<bool> {
    reset_vertex_gap_caches(b, v)?;
    let (new_worst, _) = vertex_gaps_and_ends(k, b, v)?;
    let Some(new_trim) = max_trim_end_distance(k, b, v, target)? else {
        return Ok(false);
    };
    if !(new_worst < old_worst
        && new_trim <= max_gap
        && new_trim <= old_trim.max(old_worst).max(cur_tol))
    {
        return Ok(false);
    }
    let needed_tol = if new_worst > cur_tol / 2.0 {
        bump_ulps((Ivl::from(2.0) * Ivl::from(new_worst)).hi, GUARD_ULPS).max(cur_tol)
    } else {
        cur_tol
    };
    if needed_tol > MAX_ZONE_TOL || (needed_tol > cur_tol && needed_tol >= vertex_ratio_limit) {
        return Ok(false);
    }
    if needed_tol > cur_tol {
        b.vertex_mut(v)?.tolerance = needed_tol;
        let reaches = probe_vertex_ball_reaches(k, b, v);
        b.vertex_mut(v)?.tolerance = cur_tol;
        return Ok(!reaches?);
    }
    Ok(!probe_vertex_ball_reaches(k, b, v)?)
}

fn try_recenter_vertex(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    max_gap: f64,
    vertex_ratio_limit: f64,
) -> Result<Option<f64>> {
    let cur_tol = b.vertex(v)?.tolerance;
    let (old_worst, ends) = vertex_gaps_and_ends(k, b, v)?;
    if !(old_worst.is_finite() && old_worst > cur_tol / 2.0) {
        return Ok(None);
    }
    let Some((&first, rest)) = ends.split_first() else {
        return Ok(None);
    };
    if rest.is_empty() {
        return Ok(None);
    }
    let (mut lo, mut hi) = (first, first);
    for p in rest {
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let target = (lo + hi) / 2.0;
    let old_point = b.vertex(v)?.point;
    let move_dist = old_point.distance(target);
    if !(move_dist.is_finite() && move_dist > 0.0 && move_dist <= max_gap) {
        return Ok(None);
    }
    let Some(old_trim) = max_trim_end_distance(k, b, v, old_point)? else {
        return Ok(None);
    };
    b.vertex_mut(v)?.point = target;
    match recenter_move_passes(
        k,
        b,
        v,
        target,
        old_worst,
        old_trim,
        cur_tol,
        max_gap,
        vertex_ratio_limit,
    ) {
        Ok(true) => Ok(Some(move_dist)),
        Ok(false) => {
            b.vertex_mut(v)?.point = old_point;
            reset_vertex_gap_caches(b, v)?;
            Ok(None)
        }
        Err(e) => {
            let _ = b.vertex_mut(v).map(|vr| vr.point = old_point);
            let _ = reset_vertex_gap_caches(b, v);
            Err(e)
        }
    }
}

struct VertexRecordState {
    old_tolerance: f64,
    new_tolerance: f64,
    certified_gap: f64,
}

fn record_vertex_growth(
    grown: &mut BTreeMap<VertexId, VertexRecordState>,
    initial: &BTreeMap<VertexId, f64>,
    v: VertexId,
    new_tol: f64,
    certified_gap: f64,
) {
    let old_tol = initial.get(&v).copied().unwrap_or(new_tol);
    let entry = grown.entry(v).or_insert(VertexRecordState {
        old_tolerance: old_tol,
        new_tolerance: old_tol,
        certified_gap: 0.0,
    });
    entry.new_tolerance = entry.new_tolerance.max(new_tol);
    entry.certified_gap = entry.certified_gap.max(certified_gap);
}

#[allow(clippy::too_many_arguments)]
fn certify_curve_face_gaps(
    k: &Kernel,
    b: &Brep,
    faces: &BTreeSet<FaceId>,
    curve: &Curve,
    interval: Extent1d,
    min_bound: f64,
    max_gap: f64,
) -> Result<std::result::Result<f64, GapRefusal>> {
    if faces.is_empty() {
        return Ok(Err(GapRefusal::MissingGeometry));
    }
    let Some(bs) = curve_as_bspline(k, curve)? else {
        return Ok(Err(GapRefusal::UncertifiedCurve));
    };
    let range = [interval.min(), interval.max()];
    if !(range[0].is_finite() && range[1].is_finite() && range[0] < range[1]) {
        return Ok(Err(GapRefusal::MissingGeometry));
    }
    let line_slack = match curve.kind() {
        CurveKind::Line(l) => match line_evaluation_slack(l, false) {
            Some(s) if s.is_finite() && s >= 0.0 => s,
            _ => return Ok(Err(GapRefusal::UncertifiedCurve)),
        },
        _ => 0.0,
    };
    if line_slack > max_gap {
        return Ok(Err(GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
    }
    let net_over = (Ivl::from(max_gap) - Ivl::from(line_slack)).lo.max(0.0);

    let floor = (b.tolerance() * 1.0e-3).max(1.0e-12);
    let mut certified_max = 0.0_f64;
    for &f in faces {
        k.check_cancelled(OP)?;
        let Some(bound) =
            curve_face_gap_bound_within(k, b, f, bs.as_ref(), range, floor, [min_bound, net_over])?
        else {
            return Ok(Err(GapRefusal::UncertifiedSurface));
        };
        if !bound.is_finite() {
            return Ok(Err(GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
        }
        let total = if line_slack > 0.0 {
            (Ivl::from(bound) + Ivl::from(line_slack)).hi
        } else {
            bound
        };
        if !total.is_finite() {
            return Ok(Err(GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
        }
        if total > max_gap {
            return Ok(Err(GapRefusal::ExceedsMaxGap {
                gap: total,
                max_gap,
            }));
        }
        certified_max = certified_max.max(total);
    }
    Ok(Ok(certified_max))
}

struct EdgeRecordState {
    old_tolerance: f64,
    new_tolerance: f64,
    certified_gap: f64,
}

fn record_edge_growth(
    grown: &mut BTreeMap<EdgeId, EdgeRecordState>,
    initial: &BTreeMap<EdgeId, f64>,
    e: EdgeId,
    new_tol: f64,
    certified_gap: f64,
) {
    let old_tol = initial.get(&e).copied().unwrap_or(new_tol);
    let entry = grown.entry(e).or_insert(EdgeRecordState {
        old_tolerance: old_tol,
        new_tolerance: old_tol,
        certified_gap: 0.0,
    });
    entry.new_tolerance = entry.new_tolerance.max(new_tol);
    entry.certified_gap = entry.certified_gap.max(certified_gap);
}

fn check_edge_tolerance_caps(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    curve: &Curve,
    interval: Extent1d,
    new_e_tol: f64,
    edge_ratio_limit: f64,
    vertex_ratio_limit: f64,
) -> Result<std::result::Result<Vec<(VertexId, f64)>, GapRefusal>> {
    if new_e_tol > MAX_ZONE_TOL {
        return Ok(Err(GapRefusal::ExceedsMaxZone {
            needed: new_e_tol,
            limit: MAX_ZONE_TOL,
        }));
    }
    if new_e_tol >= edge_ratio_limit {
        return Ok(Err(GapRefusal::ExceedsRatioLimit {
            needed: new_e_tol,
            limit: edge_ratio_limit,
        }));
    }
    let edge_length = match curve.approximate_length(k, &interval, 5, false) {
        Ok((len, _)) => len,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => return Ok(Err(GapRefusal::MissingGeometry)),
    };
    if !edge_length.is_finite() || new_e_tol >= edge_length {
        return Ok(Err(GapRefusal::ExceedsEdgeLength {
            needed: new_e_tol,
            edge_length,
        }));
    }

    let (start_v, end_v) = edge::start_end_vertices(b, e)?;
    let mut end_verts = Vec::new();
    for v in [start_v, end_v].into_iter().flatten() {
        if !end_verts.iter().any(|(existing, _)| *existing == v) {
            let old_v = b.vertex(v)?.tolerance;
            let needed_v = old_v.max(new_e_tol);
            if needed_v > MAX_ZONE_TOL {
                return Ok(Err(GapRefusal::ExceedsMaxZone {
                    needed: needed_v,
                    limit: MAX_ZONE_TOL,
                }));
            }
            if needed_v >= vertex_ratio_limit {
                return Ok(Err(GapRefusal::ExceedsRatioLimit {
                    needed: needed_v,
                    limit: vertex_ratio_limit,
                }));
            }
            end_verts.push((v, old_v));
        }
    }
    Ok(Ok(end_verts))
}

#[allow(clippy::too_many_arguments)]
fn try_heal_edge(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    max_gap: f64,
    edge_ratio_limit: f64,
    vertex_ratio_limit: f64,
    initial_e_tols: &BTreeMap<EdgeId, f64>,
    initial_v_tols: &BTreeMap<VertexId, f64>,
    grown_edges: &mut BTreeMap<EdgeId, EdgeRecordState>,
    grown_vertices: &mut BTreeMap<VertexId, VertexRecordState>,
    refused_edges: &mut Vec<(EdgeId, GapRefusal)>,
) -> Result<()> {
    let cur_tol = b.edge(e)?.tolerance;
    let edgeuses = b.edge(e)?.edgeuses.clone();
    let mut needs_cover = false;
    for &eu in &edgeuses {
        if let Some(gap) = eu1::max_edge_face_gap(k, b, eu, true)? {
            if !gap.gap_3d.is_finite() || gap.gap_3d > cur_tol {
                needs_cover = true;
            }
        }
    }
    if !needs_cover {
        return Ok(());
    }

    let (curve_opt, interval) = {
        let ed = b.edge(e)?;
        (ed.curve.clone(), ed.interval)
    };
    let Some(curve) = curve_opt else {
        refused_edges.push((e, GapRefusal::MissingGeometry));
        return Ok(());
    };
    let mut faces = BTreeSet::<FaceId>::new();
    for &eu in &edgeuses {
        if let Some(f) = eu1::face(b, eu)? {
            faces.insert(f);
        }
    }
    let certified_max =
        match certify_curve_face_gaps(k, b, &faces, &curve, interval, cur_tol, max_gap)? {
            Ok(g) => g,
            Err(reason) => {
                refused_edges.push((e, reason));
                return Ok(());
            }
        };

    let bumped = bump_ulps(certified_max, GUARD_ULPS);
    let new_e_tol = bumped.max(cur_tol).max(b.tolerance());
    let end_verts = match check_edge_tolerance_caps(
        k,
        b,
        e,
        &curve,
        interval,
        new_e_tol,
        edge_ratio_limit,
        vertex_ratio_limit,
    )? {
        Ok(v) => v,
        Err(reason) => {
            refused_edges.push((e, reason));
            return Ok(());
        }
    };

    // Apply transactionally, then verify tube and incident vertex-ball clearances.
    b.edge_mut(e)?.tolerance = new_e_tol;
    for &(v, old_v) in &end_verts {
        b.vertex_mut(v)?.tolerance = old_v.max(new_e_tol);
    }

    let restore = |b: &mut Brep| -> Result<()> {
        b.edge_mut(e)?.tolerance = cur_tol;
        for &(v, old_v) in &end_verts {
            b.vertex_mut(v)?.tolerance = old_v;
        }
        Ok(())
    };

    match verify_edge_clearance(k, b, e, &end_verts) {
        Ok(None) => {
            if new_e_tol > cur_tol {
                record_edge_growth(grown_edges, initial_e_tols, e, new_e_tol, certified_max);
            }
            for &(v, old_v) in &end_verts {
                let final_v = b.vertex(v)?.tolerance;
                if final_v > old_v {
                    record_vertex_growth(grown_vertices, initial_v_tols, v, final_v, 0.0);
                }
            }
            Ok(())
        }
        Ok(Some(reason)) => {
            restore(b)?;
            refused_edges.push((e, reason));
            Ok(())
        }
        Err(err) => {
            let _ = restore(b);
            Err(err)
        }
    }
}

/// The gap parameters the vertex check uses, shared by widening a tolerance to
/// cover a defect and tightening an over-wide tolerance to proved bounds.
struct VertexGaps {
    missing_curve: bool,
    edges: Vec<(VertexuseId, VertexEdgeGap)>,
    faces: Vec<(VertexuseId, VertexFaceGap)>,
}

impl VertexGaps {
    fn read(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<Self> {
        let mut gaps = Self {
            missing_curve: false,
            edges: Vec::new(),
            faces: Vec::new(),
        };
        for vu in vertex::vertexuses(b, v)? {
            if let Some(g) = vertexuse::vertex_edge_gap(k, b, vu, true)? {
                gaps.edges.push((vu, g));
            } else if vertexuse::is_edge_vertexuse(b, vu)? {
                gaps.missing_curve = true;
            }
            if let Some(g) = vertexuse::vertex_face_gap(k, b, vu, true)? {
                gaps.faces.push((vu, g));
            }
        }
        Ok(gaps)
    }

    fn exceeds(&self, distance: f64) -> bool {
        self.edges
            .iter()
            .map(|(_, g)| g.gap_3d)
            .chain(self.faces.iter().map(|(_, g)| g.gap_3d))
            .any(|g| !g.is_finite() || g > distance)
    }

    fn bound(
        self,
        k: &Kernel,
        b: &Brep,
        v: VertexId,
    ) -> Result<std::result::Result<f64, GapRefusal>> {
        let v_pt = b.vertex(v)?.point;
        let mut certified_max = 0.0_f64;

        for (vu, g) in self.edges {
            if g.edge_t == UNDEF_DOUBLE || !g.edge_t.is_finite() {
                return Ok(Err(GapRefusal::MissingGeometry));
            }
            let Some(eu) = vertexuse::edgeuse(b, vu)? else {
                return Ok(Err(GapRefusal::MissingGeometry));
            };
            let Some(e) = eu1::edge(b, eu)? else {
                return Ok(Err(GapRefusal::MissingGeometry));
            };
            let Some(curve) = b.edge(e)?.curve.as_ref() else {
                return Ok(Err(GapRefusal::MissingGeometry));
            };
            let bound = match bounds::point_at_curve(v_pt, curve, g.edge_t) {
                Ok(d) => d,
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(_) => {
                    return Ok(Err(GapRefusal::UncertifiedCurve));
                }
            };
            if !bound.is_finite() {
                return Ok(Err(GapRefusal::UncertifiedCurve));
            }
            certified_max = certified_max.max(bound);
        }

        for (vu, g) in self.faces {
            if g.face_uv == Point2::UNDEF || !g.face_uv.x.is_finite() || !g.face_uv.y.is_finite() {
                return Ok(Err(GapRefusal::MissingGeometry));
            }
            let Some(eu) = vertexuse::edgeuse(b, vu)? else {
                return Ok(Err(GapRefusal::MissingGeometry));
            };
            let Some(f) = eu1::face(b, eu)? else {
                return Ok(Err(GapRefusal::MissingGeometry));
            };
            let Some(bound) = point_face_gap_bound(k, b, f, v_pt, g.face_uv)? else {
                return Ok(Err(GapRefusal::UncertifiedSurface));
            };
            if !bound.is_finite() {
                return Ok(Err(GapRefusal::UncertifiedSurface));
            }
            certified_max = certified_max.max(bound);
        }
        Ok(Ok(certified_max))
    }
}

fn verify_edge_clearance(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    end_verts: &[(VertexId, f64)],
) -> Result<Option<GapRefusal>> {
    if probe_edge_tube_reaches_trimmed(k, b, e)? {
        return Ok(Some(GapRefusal::TubeReachesOtherTopology));
    }
    for &(v, old_v) in end_verts {
        if b.vertex(v).is_ok_and(|vr| vr.tolerance > old_v) && probe_vertex_ball_reaches(k, b, v)? {
            return Ok(Some(GapRefusal::BallReachesOtherTopology));
        }
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn try_heal_vertex(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    max_gap: f64,
    vertex_ratio_limit: f64,
    initial_v_tols: &BTreeMap<VertexId, f64>,
    grown_vertices: &mut BTreeMap<VertexId, VertexRecordState>,
    refused_vertices: &mut Vec<(VertexId, GapRefusal)>,
) -> Result<()> {
    let cur_tol = b.vertex(v)?.tolerance;
    let mut max_inc_e_tol = b.tolerance();
    for e in vertex::edges(b, v, None)? {
        max_inc_e_tol = max_inc_e_tol.max(b.edge(e)?.tolerance);
    }

    let gaps = VertexGaps::read(k, b, v)?;
    if !(cur_tol < max_inc_e_tol || gaps.exceeds(cur_tol / 2.0)) {
        return Ok(());
    }
    let certified_max = match gaps.bound(k, b, v)? {
        Ok(bound) => bound,
        Err(why) => {
            refused_vertices.push((v, why));
            return Ok(());
        }
    };

    if certified_max > max_gap {
        refused_vertices.push((
            v,
            GapRefusal::ExceedsMaxGap {
                gap: certified_max,
                max_gap,
            },
        ));
        return Ok(());
    }

    let needed_for_gap = if certified_max > 0.0 {
        bump_ulps((Ivl::from(2.0) * Ivl::from(certified_max)).hi, GUARD_ULPS)
    } else {
        0.0
    };
    let new_v_tol = cur_tol.max(needed_for_gap).max(max_inc_e_tol);
    if !new_v_tol.is_finite() || new_v_tol > MAX_ZONE_TOL {
        refused_vertices.push((
            v,
            GapRefusal::ExceedsMaxZone {
                needed: new_v_tol,
                limit: MAX_ZONE_TOL,
            },
        ));
        return Ok(());
    }
    if new_v_tol >= vertex_ratio_limit {
        refused_vertices.push((
            v,
            GapRefusal::ExceedsRatioLimit {
                needed: new_v_tol,
                limit: vertex_ratio_limit,
            },
        ));
        return Ok(());
    }
    if new_v_tol <= cur_tol {
        return Ok(());
    }

    b.vertex_mut(v)?.tolerance = new_v_tol;
    match probe_vertex_ball_reaches(k, b, v) {
        Ok(false) => {
            record_vertex_growth(grown_vertices, initial_v_tols, v, new_v_tol, certified_max);
            Ok(())
        }
        Ok(true) => {
            b.vertex_mut(v)?.tolerance = cur_tol;
            refused_vertices.push((v, GapRefusal::BallReachesOtherTopology));
            Ok(())
        }
        Err(err) => {
            let _ = b.vertex_mut(v).map(|vr| vr.tolerance = cur_tol);
            Err(err)
        }
    }
}

/// A smaller vertex tolerance must still cover the trim ends on all incident
/// edges, including edges whose own tolerance was already inside the limit.
fn trim_ends_within(k: &Kernel, b: &Brep, v: VertexId, width: f64) -> Result<bool> {
    let point = b.vertex(v)?.point;
    for e in vertex::edges(b, v, None)? {
        let (start, end) = edge::start_end_vertices(b, e)?;
        let reach = (Ivl::from(width) + Ivl::from(b.edge(e)?.tolerance)).lo;
        for &eu in &b.edge(e)?.edgeuses {
            if !eu1::is_loop_edgeuse(b, eu)? {
                continue;
            }
            let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Ok(false);
            };
            // Each shared trim is proved on the face of the use which stores it.
            if b.edgeuse(eu)?.uv_trim_curve.is_none() {
                continue;
            }
            let Some(f) = eu1::face(b, eu)? else {
                return Ok(false);
            };
            let Some(surface) = b.face(f)?.surface.as_ref() else {
                return Ok(false);
            };
            let active = b.edge(e)?.interval;
            let domain = trim.natural_interval();
            for (here, t, active_t) in [
                (start, domain.min(), active.min()),
                (end, domain.max(), active.max()),
            ] {
                if here != Some(v) {
                    continue;
                }
                // A pcurve runs on the edge's interval but its spline may extend past it.
                for t in std::iter::once(t).chain((active_t != t).then_some(active_t)) {
                    match crate::surface::surface::exact_pieces::point_at_trim(
                        k, point, surface, trim, t,
                    ) {
                        Ok(d) if d.is_finite() && d <= reach => {}
                        Err(err) if err.is_unported_or_cancelled() => return Err(err),
                        _ => return Ok(false),
                    }
                }
            }
        }
    }
    Ok(true)
}

/// Re-enclose a copied boundary whose old width exceeds the result's limit.
/// Build missing trims on the copy before proving the widths it will keep.
pub(crate) fn tighten_copied_edge_tolerances(
    k: &mut Kernel,
    b: &mut Brep,
    copied: &BTreeSet<EdgeId>,
) -> Result<()> {
    let limit = LARGE_SMALL_SIZE_RATIO * b.tolerance();
    for &e in copied {
        k.check_cancelled(OP)?;
        if !b
            .edges()
            .get(e)
            .is_some_and(|edge| edge.tolerance.is_finite() && edge.tolerance >= limit)
        {
            continue;
        }
        // A failed tightening leaves the boundary as the merge produced it.
        let _ = native_failure(b.with_rollback(
            |b| {
                if !prepare_copied_edge_trims(k, b, e)? {
                    return Ok(false);
                }
                Ok(tighten_wide_edges(k, b, [e])?.0 != 0)
            },
            |r| matches!(r, Ok(true)),
        ))?;
    }
    Ok(())
}

/// Give the edge and its ends the trims the tolerance proof will check.
fn prepare_copied_edge_trims(k: &Kernel, b: &mut Brep, candidate: EdgeId) -> Result<bool> {
    let mut edges = BTreeSet::from([candidate]);
    for v in edge::vertices(b, candidate, None)?.into_iter().flatten() {
        edges.extend(vertex::edges(b, v, None)?);
    }
    for e in edges {
        k.check_cancelled(OP)?;
        for f in edge::faces(b, e, None)? {
            // These gap bounds can read a surface on its net. A separate definition
            // needs its own bound before this pass can tighten the copied edge.
            if b.face(f)?
                .surface
                .as_ref()
                .and_then(Surface::procedural_definition)
                .is_some_and(|definition| definition.bound() != 0.0)
            {
                return Ok(false);
            }
        }
        let edge = b.edge(e)?;
        let (interval, width) = (edge.interval, edge.tolerance);
        let mut built_trim = false;
        for eu in b.edge(e)?.edgeuses.clone() {
            if eu1::is_loop_edgeuse(b, eu)? && eu1::uv_trim_curve(b, eu)?.0.is_none() {
                let fetch = k.with_held_trim_raise_ref(|k| {
                    eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)
                })?;
                fetch.status?;
                built_trim = true;
            }
        }
        if b.edge(e)?.interval != interval {
            return Ok(false);
        }
        // The candidate's trims enter the tightening proof below. A neighbour
        // keeps its width, so prove that its new trims would raise nothing.
        if e != candidate
            && built_trim
            && crate::query::api_queries::edge_trim_gap_bound(k, b, e, width / 2.0)?.is_none()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What [`tighten_wide_tolerances`] lowered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Tightened {
    /// Edges whose tolerance went down.
    pub edges: usize,
    /// Vertices whose tolerance went down.
    pub vertices: usize,
    /// Whether the body's own tolerance went down.
    pub body: bool,
}

/// Remove proved excess width from tolerances; nothing grows, and all curves, trims, surfaces
/// and points stay in place.
///
/// First every candidate edge at or past the body's limit ([`tighten_wide_edges`]). Then, where
/// the body's tolerance is still wider than the context's zone tolerance and a face's coincident
/// edge tests (`SmFace` #33, #34) or a loop's side test (`SmLoop` #2) fail, every edge, vertex and
/// face goes to the width its geometry is proved to need, and the body to the smallest
/// tolerance those widths allow ([`tighten_to_proved_widths`]): an import's uniform tolerance
/// can be wider than the features it holds apart. A face that still fails then stays reported.
/// The candidate list may include edges that cleanup removed from the body.
pub(super) fn tighten_wide_tolerances(
    k: &mut Kernel,
    b: &mut Brep,
    candidates: impl IntoIterator<Item = EdgeId>,
) -> Result<Tightened> {
    let (edges, vertices) = tighten_wide_edges(k, b, candidates)?;
    let mut tightened = Tightened {
        edges,
        vertices,
        body: false,
    };
    if let Some((edges, vertices)) = tighten_to_proved_widths(k, b)? {
        tightened.edges += edges;
        tightened.vertices += vertices;
        tightened.body = true;
    }
    Ok(tightened)
}

/// Whether a face's coincident edge tests (`SmFace` #33, #34) or one of its loops' side test
/// (`SmLoop` #2) fails: the defects a tolerance wider than the face's features causes.
fn fails_spacing_tests(k: &mut Kernel, b: &Brep, f: FaceId) -> Result<bool> {
    use crate::topology::brep::validation::assert_test_face34;
    use crate::topology::face::assert_tests::assert_test_face33;
    if !assert_test_face33(k, b, f)? || !assert_test_face34(k, b, f)? {
        return Ok(true);
    }
    for l in face::p2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        if !loopuse::is_loopuse_side_in_surface(k, b, lu, None, None)?.in_surface {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Lower a body whose tolerance is wider than its features to the widths its geometry is proved
/// to need ([`tighten_wide_tolerances`]' second step). Each edge goes to its certified width
/// ([`certified_edge_width`]) and each vertex to the widest of its edges where its own width is
/// certified ([`certified_vertex_width`]), never under the context's zone tolerance; an entity
/// whose width is not proved keeps its tolerance. A face goes to its narrowest edge's width. The
/// body then goes to the smallest tolerance that keeps every entity inside the check's ratio
/// band (over 0.99 times the body's, under [`LARGE_SMALL_SIZE_RATIO`] times it), and an entity
/// under it rises to it. Nothing ends wider than it was: where the band would need that, nothing
/// changes. The change stands only where the checks of every face and edge do not regress.
///
/// Returns the edges and vertices lowered, `None` where nothing changed.
fn tighten_to_proved_widths(k: &mut Kernel, b: &mut Brep) -> Result<Option<(usize, usize)>> {
    use crate::topology::brep::p1 as brep1;
    const BAND_LOW: f64 = 0.99;
    let zone = k.tolerances.zone_tol_3d;
    let body_old = b.tolerance();
    if !body_old.is_finite() || !zone.is_finite() || zone <= 0.0 || body_old <= zone {
        return Ok(None);
    }
    let faces = brep1::faces(b, None)?;
    let mut failing = false;
    for &f in &faces {
        k.check_cancelled(OP)?;
        if fails_spacing_tests(k, b, f)? {
            failing = true;
            break;
        }
    }
    if !failing {
        return Ok(None);
    }
    let edges = brep1::edges(b, None)?;
    let vertices = brep1::vertices(b, None)?;
    // Band feasibility pre-check: `lower_to_widths` requires the final body tolerance `body` to
    // satisfy `body < body_old && body <= narrowest_old`, where
    // `body >= widest / (BAND_LOW * LARGE_SMALL_SIZE_RATIO)` and `body >= zone`. Any finite edge
    // whose final width `new_e` still violates that band makes `lower_to_widths` mathematically
    // guaranteed to return `Ok(None)`, so test those blocking edges first before certifying the
    // rest of the body.
    let band_div = BAND_LOW * LARGE_SMALL_SIZE_RATIO;
    let mut narrowest_old = f64::INFINITY;
    for &e in &edges {
        narrowest_old = narrowest_old.min(b.edge(e)?.tolerance);
    }
    for &v in &vertices {
        narrowest_old = narrowest_old.min(b.vertex(v)?.tolerance);
    }
    for &f in &faces {
        narrowest_old = narrowest_old.min(b.face(f)?.tolerance);
    }
    if zone >= body_old || zone > narrowest_old {
        return Ok(None);
    }
    let band_ok = |w: f64| -> bool {
        let b_min = w / band_div;
        b_min.is_finite() && b_min < body_old && b_min <= narrowest_old
    };
    let mut blocking: Vec<(usize, EdgeId, f64)> = Vec::new();
    let mut non_blocking: Vec<(usize, EdgeId, f64)> = Vec::new();
    for (idx, &e) in edges.iter().enumerate() {
        let old = b.edge(e)?.tolerance;
        if old.is_finite() && !band_ok(old) {
            blocking.push((idx, e, old));
        } else {
            non_blocking.push((idx, e, old));
        }
    }
    let mut edge_widths: Vec<(EdgeId, f64, f64)> = Vec::with_capacity(edges.len());
    for &e in &edges {
        let old = b.edge(e)?.tolerance;
        edge_widths.push((e, old, old));
    }
    for &(idx, e, old) in &blocking {
        k.check_cancelled(OP)?;
        let proved = if old > zone {
            certified_edge_width(k, b, e, old)?
        } else {
            None
        };
        let new_e = proved.map_or(old, |w| w.max(zone).min(old));
        if !band_ok(new_e) {
            return Ok(None);
        }
        if let Some(slot) = edge_widths.get_mut(idx) {
            slot.2 = new_e;
        }
    }
    let mut edge_geom: Vec<(usize, EdgeId, f64, Option<f64>)> =
        Vec::with_capacity(non_blocking.len());
    let mut need_gap: Vec<(usize, EdgeId, f64, f64)> = Vec::new();
    let trim_items: Vec<(EdgeId, f64)> = non_blocking
        .iter()
        .filter(|&&(_, _, old)| old.is_finite() && old > zone)
        .map(|&(_, e, old)| (e, old))
        .collect();
    let mut trim_pre = precompute_trim_gaps(k, b, &trim_items);
    let mut trim_cursor = 0usize;
    let mut vertex_bounds: BTreeMap<VertexId, Option<f64>> = BTreeMap::new();
    for &(idx, e, old) in &non_blocking {
        k.check_cancelled(OP)?;
        let needed = if old.is_finite() && old > zone {
            let pre = trim_pre.get_mut(trim_cursor).and_then(Option::take);
            trim_cursor += 1;
            geometric_needs_cached(k, b, e, old, pre, &mut vertex_bounds)?.map(|(n, _)| n)
        } else {
            None
        };
        let pos = edge_geom.len();
        if let Some(n) = needed {
            need_gap.push((pos, e, old, n));
        }
        edge_geom.push((idx, e, old, needed));
    }
    let mut gaps: Vec<Option<f64>> = vec![None; need_gap.len()];
    if need_gap.len() >= 4 && !crate::beside::declines(k) {
        let b_ref: &Brep = b;
        if let Some(made) = crate::beside::work_beside(k, need_gap.len(), |wk, idx| {
            let Some(&(_, e, old, needed)) = need_gap.get(idx) else {
                return Ok((idx, None));
            };
            let g = super::heal_data::p2::certified_edge_face_gap_capped(
                wk,
                b_ref,
                e,
                old / 100.0,
                Some(needed),
            )?;
            Ok((idx, g))
        }) {
            for (res, counted) in made {
                k.work_counters.add_counted(&counted);
                let (idx, g) = res?;
                if let Some(slot) = gaps.get_mut(idx) {
                    *slot = g;
                }
            }
        } else {
            for (slot, &(_, e, old, needed)) in gaps.iter_mut().zip(&need_gap) {
                k.check_cancelled(OP)?;
                *slot = super::heal_data::p2::certified_edge_face_gap_capped(
                    k,
                    b,
                    e,
                    old / 100.0,
                    Some(needed),
                )?;
            }
        }
    } else {
        for (slot, &(_, e, old, needed)) in gaps.iter_mut().zip(&need_gap) {
            k.check_cancelled(OP)?;
            *slot = super::heal_data::p2::certified_edge_face_gap_capped(
                k,
                b,
                e,
                old / 100.0,
                Some(needed),
            )?;
        }
    }
    let mut gap_by_pos: Vec<Option<f64>> = vec![None; edge_geom.len()];
    for (&(pos, _, _, _), &g) in need_gap.iter().zip(&gaps) {
        if let Some(slot) = gap_by_pos.get_mut(pos) {
            *slot = g;
        }
    }
    for ((idx, _e, old, needed), gap) in edge_geom.into_iter().zip(gap_by_pos) {
        let proved = match (needed, gap) {
            (Some(n), Some(g)) => {
                let w = n.max(g);
                (w < old).then_some(w)
            }
            _ => None,
        };
        let new_e = proved.map_or(old, |w| w.max(zone).min(old));
        if let Some(slot) = edge_widths.get_mut(idx) {
            slot.2 = new_e;
        }
    }
    if edge_widths.iter().all(|&(_, old, new)| new >= old) {
        return Ok(None);
    }
    let kept = b.with_local_rollback(
        |b| {
            use super::tolerance_defects::{is_fatal_error, local_check};
            let before = local_check(k, b, &faces, &edges)?;
            let lowered = match lower_to_widths(k, b, &edge_widths, &vertices, &faces, body_old) {
                Ok(Some(lowered)) => lowered,
                Err(err) if is_fatal_error(&err) => return Err(err),
                Ok(None) | Err(_) => return Ok(None),
            };
            let after = match local_check(k, b, &faces, &edges) {
                Ok(after) => after,
                Err(err) if is_fatal_error(&err) => return Err(err),
                Err(_) => return Ok(None),
            };
            let regressed = match (before.as_ref(), after.as_ref()) {
                (Some(before), Some(after)) => after.regressed_from(before),
                _ => false,
            };
            Ok((!regressed).then_some(lowered))
        },
        |r| matches!(r, Ok(Some(_))),
    )?;
    Ok(kept)
}

/// [`tighten_to_proved_widths`]' edit: the edges to their widths, then the vertices, faces and
/// body. `None`, part done, where the body's band would widen an entity or nothing narrows.
fn lower_to_widths(
    k: &Kernel,
    b: &mut Brep,
    edge_widths: &[(EdgeId, f64, f64)],
    vertices: &[VertexId],
    faces: &[FaceId],
    body_old: f64,
) -> Result<Option<(usize, usize)>> {
    use crate::topology::face::p3 as face3;
    // (the check's band for a face, edge or vertex: over this times the body's tolerance)
    const BAND_LOW: f64 = 0.99;
    let zone = k.tolerances.zone_tol_3d;
    for &(e, _, new) in edge_widths {
        edge::set_tolerance(b, e, new, false, false)?;
    }
    let mut vertex_widths = Vec::new();
    for &v in vertices {
        let old = b.vertex(v)?.tolerance;
        let mut width = zone;
        for e in vertex::edges(b, v, None)? {
            width = width.max(b.edge(e)?.tolerance);
        }
        let new = if width < old && certified_vertex_width(k, b, v, width)? {
            width
        } else {
            old
        };
        vertex_widths.push((v, old, new));
    }
    for &(v, _, new) in &vertex_widths {
        vertex::set_tolerance(b, v, new, false, false)?;
        super::tolerance_defects::reset_vertex_gap_caches(b, v)?;
    }
    let mut face_widths = Vec::new();
    for &f in faces {
        // (an edge's width covers its face's, so a face is no wider than its narrowest edge)
        let old = b.face(f)?.tolerance;
        let mut width = old;
        for e in crate::topology::topology_traverser::face_edges(b, f)? {
            width = width.min(b.edge(e)?.tolerance);
        }
        face_widths.push((f, old, width.max(zone).min(old)));
    }
    for &(f, _, new) in &face_widths {
        face3::set_tolerance(b, f, new, false, false)?;
    }
    // The band: every entity over BAND_LOW times the body's tolerance and under the ratio times
    // it. The body takes the finest entity's width, or a ratio-th of the widest's with the
    // band's margin where that is more.
    let all = || {
        edge_widths
            .iter()
            .copied()
            .map(|(_, old, new)| (old, new))
            .chain(vertex_widths.iter().map(|&(_, old, new)| (old, new)))
            .chain(face_widths.iter().map(|&(_, old, new)| (old, new)))
    };
    let (finest, widest, narrowest_old) = all().fold(
        (f64::INFINITY, 0.0_f64, f64::INFINITY),
        |(lo, hi, old_lo), (old, new)| (lo.min(new), hi.max(new), old_lo.min(old)),
    );
    let body = finest
        .max(widest / (BAND_LOW * LARGE_SMALL_SIZE_RATIO))
        .max(zone);
    // (raising an entity to the body's tolerance must not widen it past what it was)
    if !body.is_finite() || body >= body_old || body > narrowest_old {
        return Ok(None);
    }
    crate::topology::brep::p2::set_tolerance(k, b, body, false, false)?;
    Ok(Some((
        edge_widths
            .iter()
            .filter(|&&(e, old, _)| b.edge(e).is_ok_and(|d| d.tolerance < old))
            .count(),
        vertex_widths
            .iter()
            .filter(|&&(v, old, _)| b.vertex(v).is_ok_and(|d| d.tolerance < old))
            .count(),
    )))
}

/// Remove excess width only from edge tolerances at or past the body's limit. The edge's
/// tube covers both the distance to each surface and the distance to every trim;
/// at each end, the vertex bounds the two incident curve ends' separation by
/// twice its largest gap. All curves, trims, surfaces and points stay in place.
/// The candidate list may include edges that cleanup removed from the body.
pub(super) fn tighten_wide_edges(
    k: &mut Kernel,
    b: &mut Brep,
    candidates: impl IntoIterator<Item = EdgeId>,
) -> Result<(usize, usize)> {
    // Pre-screen candidates serially (computing vertex/trim needs, which depend on fixed
    // geometry and body/face tolerances, never on other edges' tolerances), then evaluate the
    // read-only `certified_edge_face_gap_capped` bounds in parallel across workers before
    // applying edits in exact candidate order.
    enum WideScreen {
        NeedGap {
            e: EdgeId,
            needed: f64,
            proved: Vec<(VertexId, f64)>,
        },
        ErrorCheck {
            e: EdgeId,
            err: SolidError,
        },
    }
    // Neither a tolerance change nor a gap cache reset changes any list or owner.
    // Share their index across candidates, never a check result or a gap measurement.
    let index = crate::topology::brep::validation::LocalIndex::default();
    let limit = LARGE_SMALL_SIZE_RATIO * b.tolerance();
    let mut ends = BTreeMap::new();
    let mut tightened_edges = 0;

    let wide_candidates: Vec<EdgeId> = candidates
        .into_iter()
        .filter(|&e| {
            b.edges()
                .get(e)
                .is_some_and(|edge| edge.tolerance.is_finite() && edge.tolerance >= limit)
        })
        .collect();
    let trim_items: Vec<(EdgeId, f64)> = wide_candidates.iter().map(|&e| (e, limit)).collect();
    let mut trim_pre = precompute_trim_gaps(k, b, &trim_items);
    let mut vertex_bounds: BTreeMap<VertexId, Option<f64>> = BTreeMap::new();
    let mut screened: Vec<WideScreen> = Vec::new();
    for (ci, e) in wide_candidates.into_iter().enumerate() {
        k.check_cancelled(OP)?;
        let pre = trim_pre.get_mut(ci).and_then(Option::take);
        match other_needs_cached(k, b, e, limit, pre, &mut vertex_bounds) {
            Ok(Some((needed, proved))) => {
                screened.push(WideScreen::NeedGap { e, needed, proved });
            }
            Ok(None) => {}
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(err) => {
                screened.push(WideScreen::ErrorCheck { e, err });
            }
        }
    }

    let gap_work: Vec<(usize, EdgeId, Option<f64>)> = screened
        .iter()
        .enumerate()
        .map(|(idx, item)| match item {
            WideScreen::NeedGap { e, needed, .. } => (idx, *e, Some(*needed)),
            WideScreen::ErrorCheck { e, .. } => (idx, *e, None),
        })
        .collect();
    let mut gap_results: Vec<Option<Result<Option<f64>>>> =
        (0..screened.len()).map(|_| None).collect();
    if gap_work.len() >= 4 && !crate::beside::declines(k) {
        let b_ref: &Brep = b;
        if let Some(made) = crate::beside::work_beside(k, gap_work.len(), |wk, pos| {
            let Some(&(idx, e, cap)) = gap_work.get(pos) else {
                return (usize::MAX, Ok(None));
            };
            let res = super::heal_data::p2::certified_edge_face_gap_capped(
                wk,
                b_ref,
                e,
                limit / 100.0,
                cap,
            );
            (idx, res)
        }) {
            for ((idx, res), counted) in made {
                k.work_counters.add_counted(&counted);
                if let Some(slot) = gap_results.get_mut(idx) {
                    *slot = Some(res);
                }
            }
        }
    }

    for (idx, item) in screened.into_iter().enumerate() {
        k.check_cancelled(OP)?;
        match item {
            WideScreen::ErrorCheck { e, err } => {
                let g = match gap_results.get_mut(idx).and_then(Option::take) {
                    Some(res) => res?,
                    None => super::heal_data::p2::certified_edge_face_gap(k, b, e, limit / 100.0)?,
                };
                if g.is_none() {
                    continue;
                }
                return Err(err);
            }
            WideScreen::NeedGap { e, needed, proved } => {
                if !b
                    .edges()
                    .get(e)
                    .is_some_and(|ed| ed.tolerance.is_finite() && ed.tolerance >= limit)
                {
                    continue;
                }
                let gap = match gap_results.get_mut(idx).and_then(Option::take) {
                    Some(res) => res?,
                    None => super::heal_data::p2::certified_edge_face_gap_capped(
                        k,
                        b,
                        e,
                        limit / 100.0,
                        Some(needed),
                    )?,
                };
                let Some(gap) = gap else {
                    continue;
                };
                let needed = needed.max(gap);
                if needed < limit {
                    let faces = edge::faces(b, e, None)?;
                    if super::tolerance_defects::try_non_regressing_local(
                        k,
                        b,
                        &index,
                        &faces,
                        &[e],
                        |b| edge::set_tolerance(b, e, needed, false, false),
                    )? {
                        ends.extend(proved);
                        tightened_edges += 1;
                    }
                }
            }
        }
    }
    let mut tightened_vertices = 0;
    for (v, gap) in ends {
        k.check_cancelled(OP)?;
        let width = b.vertex(v)?.tolerance;
        if !width.is_finite() || width < limit {
            continue;
        }
        let mut needed = b.tolerance().max((Ivl::from(2.0) * Ivl::from(gap)).hi);
        for e in vertex::edges(b, v, None)? {
            needed = needed.max(b.edge(e)?.tolerance);
        }
        if needed < limit && trim_ends_within(k, b, v, needed)? {
            let edges = vertex::edges(b, v, None)?;
            let faces = super::tolerance_defects::affected_faces(b, &edges, &[v])?;
            if super::tolerance_defects::try_non_regressing_local(
                k,
                b,
                &index,
                &faces,
                &edges,
                |b| {
                    vertex::set_tolerance(b, v, needed, false, false)?;
                    super::tolerance_defects::reset_vertex_gap_caches(b, v)
                },
            )? {
                tightened_vertices += 1;
            }
        }
    }
    Ok((tightened_edges, tightened_vertices))
}

/// The proved width edge `e`'s geometry needs, below `limit`: its trims' gap, twice its
/// vertices' gaps and its curve's gap to its faces, each enclosed ([`other_needs_cached`] without the
/// body's and faces' tolerances, and the edge/face gap of [`tighten_wide_tolerances`]). `None`
/// where any of them is not proved, or not below `limit`. Nothing is changed.
///
/// # Errors
///
/// Those of the enclosures (the kernel's unported and cancelled statuses).
pub(super) fn certified_edge_width(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    limit: f64,
) -> Result<Option<f64>> {
    if !limit.is_finite() || limit <= 0.0 {
        return Ok(None);
    }
    let Some((needed, _)) = geometric_needs(k, b, e, limit)? else {
        return Ok(None);
    };
    let Some(gap) =
        super::heal_data::p2::certified_edge_face_gap_capped(k, b, e, limit / 100.0, Some(needed))?
    else {
        return Ok(None);
    };
    let needed = needed.max(gap);
    Ok((needed < limit).then_some(needed))
}

/// Whether `width` is proved wide enough for vertex `v`: twice its enclosed gap to its edges
/// and faces, and its incident trims' ends ([`tighten_wide_tolerances`]'s vertex rule). The
/// incident edges' tolerances are read as they stand.
///
/// # Errors
///
/// Those of the enclosures (the kernel's unported and cancelled statuses).
pub(super) fn certified_vertex_width(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    width: f64,
) -> Result<bool> {
    if !width.is_finite() || width <= 0.0 {
        return Ok(false);
    }
    let gaps = VertexGaps::read(k, b, v)?;
    if gaps.missing_curve {
        return Ok(false);
    }
    let Ok(bound) = gaps.bound(k, b, v)? else {
        return Ok(false);
    };
    if (Ivl::from(2.0) * Ivl::from(bound)).hi > width {
        return Ok(false);
    }
    trim_ends_within(k, b, v, width)
}

/// The width an edge needs without its edge/face gap and the bounds at its vertices that
/// prove it ([`other_needs_cached`]).
type OtherNeeds = (f64, Vec<(VertexId, f64)>);

/// Precomputes read-only [`crate::query::api_queries::edge_trim_gap_bound`] across candidate
/// edges via [`crate::beside::work_beside`] before applying serial screening in exact order.
fn precompute_trim_gaps(
    k: &Kernel,
    b: &Brep,
    items: &[(EdgeId, f64)],
) -> Vec<Option<Result<Option<f64>>>> {
    let mut out: Vec<Option<Result<Option<f64>>>> = (0..items.len()).map(|_| None).collect();
    if items.len() < 4 || crate::beside::declines(k) {
        return out;
    }
    let mut work: Vec<(usize, EdgeId, f64)> = Vec::new();
    for (idx, &(e, limit)) in items.iter().enumerate() {
        let Ok(edge) = b.edge(e) else {
            continue;
        };
        let mut all_trims = true;
        for &eu in &edge.edgeuses {
            match eu1::is_loop_edgeuse(b, eu) {
                Ok(true) => {
                    if !matches!(eu1::uv_trim_curve(b, eu), Ok((Some(_), _))) {
                        all_trims = false;
                        break;
                    }
                }
                Ok(false) => {}
                Err(_) => {
                    all_trims = false;
                    break;
                }
            }
        }
        if all_trims {
            work.push((idx, e, limit));
        }
    }
    if work.len() < 4 {
        return out;
    }
    if let Some(made) = crate::beside::work_beside(k, work.len(), |wk, pos| {
        let Some(&(idx, e, limit)) = work.get(pos) else {
            return (usize::MAX, Ok(None));
        };
        let res = crate::query::api_queries::edge_trim_gap_bound(wk, b, e, limit);
        (idx, res)
    }) {
        for ((idx, res), counted) in made {
            k.work_counters.add_counted(&counted);
            if let Some(slot) = out.get_mut(idx) {
                *slot = Some(res);
            }
        }
    }
    out
}

/// The width edge `e` needs for [`tighten_wide_tolerances`] but for its edge/face gap, and the
/// bounds at its vertices that prove it, or `None` where the edge is not tightened whatever
/// that gap is: a required trim is missing, a stored trim's gap is not enclosed, a vertex's
/// bound is not enclosed, or the required width reaches `limit`.
fn other_needs_cached(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    limit: f64,
    precomputed_trim: Option<Result<Option<f64>>>,
    vertex_bounds: &mut BTreeMap<VertexId, Option<f64>>,
) -> Result<Option<OtherNeeds>> {
    let Some((mut needed, proved)) =
        geometric_needs_cached(k, b, e, limit, precomputed_trim, vertex_bounds)?
    else {
        return Ok(None);
    };
    needed = needed.max(b.tolerance());
    for f in edge::faces(b, e, None)? {
        needed = needed.max(b.face(f)?.tolerance);
    }
    Ok((needed < limit).then_some((needed, proved)))
}

/// [`other_needs_cached`] from the geometry alone: the trims' gap and twice each vertex's gap.
fn geometric_needs(k: &Kernel, b: &mut Brep, e: EdgeId, limit: f64) -> Result<Option<OtherNeeds>> {
    let mut vertex_bounds = BTreeMap::new();
    geometric_needs_cached(k, b, e, limit, None, &mut vertex_bounds)
}

fn geometric_needs_cached(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    limit: f64,
    precomputed_trim: Option<Result<Option<f64>>>,
    vertex_bounds: &mut BTreeMap<VertexId, Option<f64>>,
) -> Result<Option<OtherNeeds>> {
    // A mated pair can store its common trim on either use.
    for &eu in &b.edge(e)?.edgeuses {
        if eu1::is_loop_edgeuse(b, eu)? && eu1::uv_trim_curve(b, eu)?.0.is_none() {
            return Ok(None);
        }
    }
    let trim_gap = match precomputed_trim {
        Some(res) => res?,
        None => crate::query::api_queries::edge_trim_gap_bound(k, b, e, limit)?,
    };
    let Some(trim_gap) = trim_gap else {
        return Ok(None);
    };
    let mut needed = trim_gap;
    let vertices = edge::vertices(b, e, None)?;
    let mut proved = Vec::new();
    for &v in vertices.iter().flatten() {
        let bound_opt = if let Some(&cached) = vertex_bounds.get(&v) {
            cached
        } else {
            let gaps = VertexGaps::read(k, b, v)?;
            let computed = if gaps.missing_curve {
                None
            } else {
                gaps.bound(k, b, v)?.ok()
            };
            vertex_bounds.insert(v, computed);
            computed
        };
        if let Some(bound) = bound_opt {
            // Both curve ends at this vertex lie within bound of its point.
            needed = needed.max((Ivl::from(2.0) * Ivl::from(bound)).hi);
            proved.push((v, bound));
        }
    }
    // (the gap only raises the width)
    Ok(
        (!vertices.is_empty() && proved.len() == vertices.len() && needed < limit)
            .then_some((needed, proved)),
    )
}

struct EdgeuseTrimSnapshot {
    eu: EdgeuseId,
    uv_trim_curve: Option<Curve>,
    max_edge_face_gap: EdgeFaceGap,
    edge_ccw_edge_gap: EdgeEdgeGap,
    drop_curve_fail: Option<Box<DropCurveFail<ObjectHandle>>>,
}

impl EdgeuseTrimSnapshot {
    fn capture(b: &Brep, eu: EdgeuseId) -> Result<Self> {
        let rec = b.edgeuse(eu)?;
        Ok(Self {
            eu,
            uv_trim_curve: rec.uv_trim_curve.clone(),
            max_edge_face_gap: rec.max_edge_face_gap,
            edge_ccw_edge_gap: rec.edge_ccw_edge_gap,
            drop_curve_fail: rec.drop_curve_fail.clone(),
        })
    }

    fn restore(self, b: &mut Brep) -> Result<()> {
        let rec = b.edgeuse_mut(self.eu)?;
        rec.uv_trim_curve = self.uv_trim_curve;
        rec.max_edge_face_gap = self.max_edge_face_gap;
        rec.edge_ccw_edge_gap = self.edge_ccw_edge_gap;
        rec.drop_curve_fail = self.drop_curve_fail;
        Ok(())
    }
}

struct EdgeSnapSnapshot {
    edge: EdgeId,
    curve: Option<Curve>,
    interval: Extent1d,
    e_tol: f64,
    v_tols: Vec<(VertexId, f64)>,
    trims: Vec<EdgeuseTrimSnapshot>,
}

impl EdgeSnapSnapshot {
    fn capture(b: &Brep, e: EdgeId) -> Result<Self> {
        let ed = b.edge(e)?;
        let (start_v, end_v) = edge::start_end_vertices(b, e)?;
        let mut v_tols = Vec::new();
        for v in [start_v, end_v].into_iter().flatten() {
            if !v_tols.iter().any(|(existing, _)| *existing == v) {
                v_tols.push((v, b.vertex(v)?.tolerance));
            }
        }
        let mut trims = Vec::new();
        for &eu in &ed.edgeuses {
            trims.push(EdgeuseTrimSnapshot::capture(b, eu)?);
        }
        Ok(Self {
            edge: e,
            curve: ed.curve.clone(),
            interval: ed.interval,
            e_tol: ed.tolerance,
            v_tols,
            trims,
        })
    }

    fn restore(self, b: &mut Brep, env: &mut NotifyEnv<'_>) -> Result<()> {
        let had_curve = self.curve.is_some();
        edge::replace_3d_curve(b, self.edge, self.curve, env)?;
        if had_curve {
            edge::set_interval(b, self.edge, &self.interval)?;
        }
        b.edge_mut(self.edge)?.tolerance = self.e_tol;
        for (v, tol) in self.v_tols {
            b.vertex_mut(v)?.tolerance = tol;
            reset_vertex_gap_caches(b, v)?;
        }
        for trim in self.trims {
            trim.restore(b)?;
        }
        Ok(())
    }
}

fn loop_trim_failures(
    k: &Kernel,
    b: &mut Brep,
    surface: &Surface,
    l: LoopId,
    face_tol: f64,
) -> Result<Vec<(u64, f64, f64)>> {
    let mut arr = AssertArray::default();
    ignored(trimming_tools::check_loop(
        k,
        b,
        surface,
        l,
        face_tol,
        Some(&mut arr),
    ))?;
    Ok(arr
        .reports()
        .iter()
        .filter(|r| !r.ok && !r.is_warning() && matches!(r.test_index, 0..=2))
        .map(|r| (r.test_index, r.value, r.tol3d))
        .collect())
}

fn faces_loop_failures(
    k: &Kernel,
    b: &mut Brep,
    faces: &BTreeSet<FaceId>,
) -> Result<BTreeMap<LoopId, usize>> {
    let mut counts = BTreeMap::new();
    for &f in faces {
        let (surface_opt, face_tol) = {
            let rec = b.face(f)?;
            (rec.surface.clone(), rec.tolerance)
        };
        let Some(surface) = surface_opt else {
            continue;
        };
        for l in face::p2::loops(b, f, false, None)? {
            let fails = loop_trim_failures(k, b, &surface, l, face_tol)?;
            counts.insert(l, fails.len());
        }
    }
    Ok(counts)
}

fn rebuild_edgeuse_trim(k: &Kernel, b: &mut Brep, e: EdgeId, eu: EdgeuseId) -> Result<()> {
    eu1::delete_uv_trim_curve(b, eu)?;
    let Some(f) = eu1::face(b, eu)? else {
        return Ok(());
    };
    let (surface_opt, domain) = {
        let rec = b.face(f)?;
        (rec.surface.clone(), rec.uv_domain)
    };
    let curve_opt = b.edge(e)?.curve.clone();
    let exact = match (surface_opt.as_ref(), curve_opt.as_ref()) {
        (Some(surface), Some(curve)) => match plane_map(k, surface, &domain)? {
            Some(map) => {
                let trimmed = if let CurveKind::Line(_) = curve.kind() {
                    let ivl = b.edge(e)?.interval;
                    if ivl.min().is_finite() && ivl.max().is_finite() && ivl.min() < ivl.max() {
                        let p0 = curve.evaluate_point(k, ivl.min())?;
                        let p1 = curve.evaluate_point(k, ivl.max())?;
                        crate::curve::line::Line::create_line_segment(3, p0, p1, Some(&ivl))
                            .ok()
                            .map(Curve::from)
                    } else {
                        None
                    }
                } else {
                    edge::create_trimmed_nurbs_curve(k, b, e)?
                };
                match trimmed.as_ref() {
                    Some(tc) => planar_trim(tc, &map)?,
                    None => None,
                }
            }
            None => None,
        },
        _ => None,
    };
    match exact {
        Some(trim) => {
            eu1::set_uv_trim_curve(
                b,
                eu,
                eu1::UvTrimCurveArg::New(Box::new(trim)),
                0.0,
                true,
                None,
            )?;
        }
        None => {
            k.with_held_trim_raise_ref(|k| {
                eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)
            })?
            .status?;
        }
    }
    Ok(())
}

/// Verifies every loop edgeuse on `e` holds a UV trim curve and proves an enclosed upper bound
/// on `||S(uv(t)) - C(t)||` over `e`'s active interval within `max_gap`.
fn prove_edge_trim_gap(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    target_tol: f64,
    max_gap: f64,
) -> Result<std::result::Result<f64, GapRefusal>> {
    let ed = b.edge(e)?;
    if ed.curve.is_none()
        || !(ed.interval.min().is_finite()
            && ed.interval.max().is_finite()
            && ed.interval.min() < ed.interval.max())
    {
        return Ok(Err(GapRefusal::MissingGeometry));
    }
    let mut has_loop_use = false;
    for &eu in &ed.edgeuses {
        if eu1::is_loop_edgeuse(b, eu)? {
            has_loop_use = true;
            if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                return Ok(Err(GapRefusal::MissingGeometry));
            }
        }
    }
    if !has_loop_use {
        return Ok(Err(GapRefusal::MissingGeometry));
    }
    let check_tol = target_tol.min(max_gap);
    if check_tol > 0.0 {
        if let Some(bound) = crate::query::api_queries::edge_trim_gap_bound(k, b, e, check_tol)? {
            if bound.is_finite() && bound <= max_gap {
                return Ok(Ok(bound));
            }
        }
    }
    let Some(mut hi) = crate::query::api_queries::edge_trim_gap_bound(k, b, e, max_gap)? else {
        return Ok(Err(GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
    };
    if !hi.is_finite() {
        return Ok(Err(GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
    }
    if hi > max_gap {
        return Ok(Err(GapRefusal::ExceedsMaxGap { gap: hi, max_gap }));
    }
    let mut lo = check_tol.max(0.0);
    if hi > lo {
        for _ in 0..8 {
            let mid = if lo > 0.0 { (lo * hi).sqrt() } else { 0.5 * hi };
            if !(mid > lo && mid < hi) || hi <= lo * 1.05 {
                break;
            }
            match crate::query::api_queries::edge_trim_gap_bound(k, b, e, mid)? {
                Some(bound) if bound.is_finite() && bound <= hi => hi = bound,
                _ => lo = mid,
            }
        }
    }
    Ok(Ok(hi))
}

struct EdgeEndTargets {
    snap_start: Option<Point3>,
    snap_end: Option<Point3>,
    worst_off_vertex: Option<(f64, f64)>,
}

/// Returns endpoint snap targets and worst `SmBrep::Test #61` violation for edge `e`.
/// When `half_tol_vertex` is `Some(v)`, an end at `v` is also flagged if its distance exceeds
/// `v.tolerance / 2.0`.
fn edge_off_vertex_ends(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    half_tol_vertex: Option<VertexId>,
) -> Result<EdgeEndTargets> {
    let (start_v, end_v) = edge::start_end_vertices(b, e)?;
    let ed = b.edge(e)?;
    let Some(curve) = ed.curve.as_ref() else {
        return Ok(EdgeEndTargets {
            snap_start: None,
            snap_end: None,
            worst_off_vertex: None,
        });
    };
    let ivl = ed.interval;
    if !(ivl.min().is_finite() && ivl.max().is_finite()) {
        return Ok(EdgeEndTargets {
            snap_start: None,
            snap_end: None,
            worst_off_vertex: None,
        });
    }
    let e_tol = ed.tolerance;
    let p0 = curve.evaluate_point(k, ivl.min())?;
    let p1 = curve.evaluate_point(k, ivl.max())?;

    let mut snap_start = None;
    let mut snap_end = None;
    let mut worst_off_vertex: Option<(f64, f64)> = None;

    for (v_opt, pt, slot) in [(start_v, p0, &mut snap_start), (end_v, p1, &mut snap_end)] {
        let Some(v) = v_opt else {
            continue;
        };
        let vr = b.vertex(v)?;
        let d = pt.distance(vr.point);
        let tol61 = vr.tolerance + e_tol;
        if !d.is_finite() || d > tol61 {
            if worst_off_vertex.is_none_or(|(prev_d, _)| d > prev_d) {
                worst_off_vertex = Some((d, tol61));
            }
            *slot = Some(vr.point);
        } else if half_tol_vertex == Some(v) && d > vr.tolerance / 2.0 {
            *slot = Some(vr.point);
        }
    }
    Ok(EdgeEndTargets {
        snap_start,
        snap_end,
        worst_off_vertex,
    })
}

#[allow(clippy::too_many_arguments)]
fn try_snap_edge_ends(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    snap_start: Option<Point3>,
    snap_end: Option<Point3>,
    max_gap: f64,
    edge_ratio_limit: f64,
    vertex_ratio_limit: f64,
    initial_e_tols: &BTreeMap<EdgeId, f64>,
    initial_v_tols: &BTreeMap<VertexId, f64>,
    grown_edges: &mut BTreeMap<EdgeId, EdgeRecordState>,
    grown_vertices: &mut BTreeMap<VertexId, VertexRecordState>,
) -> Result<std::result::Result<EdgeSnap, GapRefusal>> {
    if snap_start.is_none() && snap_end.is_none() {
        return Ok(Err(GapRefusal::MissingGeometry));
    }
    let (start_v, end_v) = edge::start_end_vertices(b, e)?;
    let (old_curve, old_ivl, cur_e_tol, edgeuses) = {
        let ed = b.edge(e)?;
        (
            ed.curve.clone(),
            ed.interval,
            ed.tolerance,
            ed.edgeuses.clone(),
        )
    };
    let Some(old_curve) = old_curve else {
        return Ok(Err(GapRefusal::MissingGeometry));
    };

    let mut snap_dist = 0.0_f64;
    for (pt_opt, t) in [(snap_start, old_ivl.min()), (snap_end, old_ivl.max())] {
        let Some(target) = pt_opt else {
            continue;
        };
        let end_pt = old_curve.evaluate_point(k, t)?;
        let d = end_pt.distance(target);
        if !d.is_finite() {
            return Ok(Err(GapRefusal::MissingGeometry));
        }
        if d > max_gap {
            return Ok(Err(GapRefusal::ExceedsMaxGap { gap: d, max_gap }));
        }
        snap_dist = snap_dist.max(d);
    }

    let Some(new_curve) = re_ended_ends(k, b, e, snap_start, snap_end)? else {
        return Ok(Err(GapRefusal::UncertifiedCurve));
    };
    let new_ivl = new_curve.natural_interval();
    if !(new_ivl.min().is_finite() && new_ivl.max().is_finite() && new_ivl.min() < new_ivl.max()) {
        return Ok(Err(GapRefusal::MissingGeometry));
    }
    let new_len = match new_curve.approximate_length(k, &new_ivl, 5, false) {
        Ok((len, _)) => len,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => return Ok(Err(GapRefusal::UncertifiedCurve)),
    };
    if !new_len.is_finite() || new_len <= b.tolerance() {
        return Ok(Err(GapRefusal::ExceedsEdgeLength {
            needed: cur_e_tol.max(b.tolerance()),
            edge_length: new_len,
        }));
    }

    for (v_opt, snapped, t) in [
        (start_v, snap_start.is_some(), new_ivl.min()),
        (end_v, snap_end.is_some(), new_ivl.max()),
    ] {
        let Some(v) = v_opt else {
            continue;
        };
        let vr = b.vertex(v)?;
        let d = match bounds::point_at_curve(vr.point, &new_curve, t) {
            Ok(d) => d,
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => return Ok(Err(GapRefusal::UncertifiedCurve)),
        };
        let limit = if snapped {
            vr.tolerance / 2.0
        } else {
            vr.tolerance + cur_e_tol
        };
        if !d.is_finite() || d > limit {
            return Ok(Err(GapRefusal::EdgeEndOffVertex {
                distance: d,
                tolerance: limit,
            }));
        }
    }

    let mut faces = BTreeSet::<FaceId>::new();
    for &eu in &edgeuses {
        if let Some(f) = eu1::face(b, eu)? {
            faces.insert(f);
        }
    }
    let certified_max =
        match certify_curve_face_gaps(k, b, &faces, &new_curve, new_ivl, cur_e_tol, max_gap)? {
            Ok(g) => g,
            Err(reason) => return Ok(Err(reason)),
        };
    let new_e_tol = bump_ulps(certified_max, GUARD_ULPS)
        .max(cur_e_tol)
        .max(b.tolerance());
    let mut end_verts = match check_edge_tolerance_caps(
        k,
        b,
        e,
        &new_curve,
        new_ivl,
        new_e_tol,
        edge_ratio_limit,
        vertex_ratio_limit,
    )? {
        Ok(v) => v,
        Err(reason) => return Ok(Err(reason)),
    };

    let snapshot = EdgeSnapSnapshot::capture(b, e)?;
    let before_loops = faces_loop_failures(k, b, &faces)?;

    let apply: Result<std::result::Result<(f64, f64), GapRefusal>> = (|| {
        edge::replace_3d_curve(b, e, Some(new_curve.clone()), env)?;
        b.edge_mut(e)?.tolerance = new_e_tol;
        for &(v, old_v) in &end_verts {
            b.vertex_mut(v)?.tolerance = old_v.max(new_e_tol);
        }
        for &eu in &edgeuses {
            eu1::delete_uv_trim_curve(b, eu)?;
        }
        for &eu in &edgeuses {
            if eu1::uv_trim_curve(b, eu)?.0.is_some() {
                continue;
            }
            if let Err(err) = rebuild_edgeuse_trim(k, b, e, eu) {
                if err.is_unported_or_cancelled() {
                    return Err(err);
                }
                return Ok(Err(GapRefusal::UncertifiedSurface));
            }
        }

        for &eu in &edgeuses {
            b.edgeuse_mut(eu)?.max_edge_face_gap.reset();
        }
        // Neutralize any uncertified tolerance raise inside `edgeuse::p3::finish` before checking
        // the certified trim-image enclosure.
        b.edge_mut(e)?.tolerance = new_e_tol;
        for &(v, pre_v) in &snapshot.v_tols {
            b.vertex_mut(v)?.tolerance = pre_v.max(new_e_tol);
        }

        let trim_gap = match prove_edge_trim_gap(k, b, e, new_e_tol, max_gap)? {
            Ok(g) => g,
            Err(reason) => return Ok(Err(reason)),
        };
        let final_gap = certified_max.max(trim_gap);
        let final_e_tol = bump_ulps(final_gap, GUARD_ULPS).max(new_e_tol);
        let final_ivl = b.edge(e)?.interval;
        if final_e_tol > new_e_tol {
            end_verts = match check_edge_tolerance_caps(
                k,
                b,
                e,
                &new_curve,
                final_ivl,
                final_e_tol,
                edge_ratio_limit,
                vertex_ratio_limit,
            )? {
                Ok(v) => v,
                Err(reason) => return Ok(Err(reason)),
            };
            b.edge_mut(e)?.tolerance = final_e_tol;
            for &(v, pre_v) in &snapshot.v_tols {
                b.vertex_mut(v)?.tolerance = pre_v.max(final_e_tol);
            }
        }
        end_verts.clone_from(&snapshot.v_tols);
        for &(v, _) in &end_verts {
            reset_vertex_gap_caches(b, v)?;
        }
        if let Some(reason) = verify_edge_clearance(k, b, e, &end_verts)? {
            return Ok(Err(reason));
        }
        let after_loops = faces_loop_failures(k, b, &faces)?;
        for (l, &before_n) in &before_loops {
            let after_n = after_loops.get(l).copied().unwrap_or(0);
            if after_n > before_n {
                let mut worst = (0.0_f64, 0.0_f64);
                let f = b.loop_(*l)?.face;
                if let Some(surface) = b.face(f)?.surface.clone() {
                    let face_tol = b.face(f)?.tolerance;
                    if let Some((_, val, lim)) = loop_trim_failures(k, b, &surface, *l, face_tol)?
                        .into_iter()
                        .next()
                    {
                        worst = (val, lim);
                    }
                }
                return Ok(Err(GapRefusal::TrimmingGap {
                    gap: worst.0,
                    tolerance: worst.1,
                }));
            }
        }
        Ok(Ok((final_e_tol, final_gap)))
    })();

    match apply {
        Ok(Ok((final_e_tol, final_gap))) => {
            if final_e_tol > cur_e_tol {
                record_edge_growth(grown_edges, initial_e_tols, e, final_e_tol, final_gap);
            }
            for &(v, old_v) in &end_verts {
                let final_v = b.vertex(v)?.tolerance;
                if final_v > old_v {
                    record_vertex_growth(grown_vertices, initial_v_tols, v, final_v, 0.0);
                }
            }
            Ok(Ok(EdgeSnap {
                edge: e,
                distance: snap_dist,
            }))
        }
        Ok(Err(reason)) => {
            snapshot.restore(b, env)?;
            Ok(Err(reason))
        }
        Err(err) => {
            let _ = snapshot.restore(b, env);
            Err(err)
        }
    }
}

fn vertex_still_has_bad_gap(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<bool> {
    reset_vertex_gap_caches(b, v)?;
    let cur_tol = b.vertex(v)?.tolerance;
    for e in vertex::edges(b, v, None)? {
        if cur_tol < b.edge(e)?.tolerance {
            return Ok(true);
        }
    }
    for vu in vertex::vertexuses(b, v)? {
        if let Some(g) = vertexuse::vertex_edge_gap(k, b, vu, true)? {
            if !g.gap_3d.is_finite() || g.gap_3d > cur_tol / 2.0 {
                return Ok(true);
            }
        }
        if let Some(g) = vertexuse::vertex_face_gap(k, b, vu, true)? {
            if !g.gap_3d.is_finite() || g.gap_3d > cur_tol / 2.0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn find_loop_offender_edgeuses(
    k: &Kernel,
    b: &mut Brep,
    surface: &Surface,
    l: LoopId,
) -> Result<Vec<EdgeuseId>> {
    let eus = loopuse::loop_edgeuses(b, l)?;
    let Some(&last_eu) = eus.last() else {
        return Ok(Vec::new());
    };
    let mut bad = Vec::new();
    let mut all_gap_eus = Vec::new();
    let mut prev = last_eu;
    for &cur in &eus {
        let cur_uv = trimming_tools::edge_uv_extremes(k, b, cur)?;
        let prev_uv = trimming_tools::edge_uv_extremes(k, b, prev)?;
        if prev_uv.end.distance(cur_uv.start) > 1.0e-10 {
            all_gap_eus.push(prev);
            all_gap_eus.push(cur);
            let prev_3d = surface.evaluate_point(k, prev_uv.end)?;
            let cur_3d = surface.evaluate_point(k, cur_uv.start)?;
            let mut junction_off = false;
            if let Some(v) = loopuse::junction_vertex(b, prev, cur)? {
                let vr = b.vertex(v)?;
                if prev_3d.distance(vr.point) > vr.tolerance / 2.0
                    || cur_3d.distance(vr.point) > vr.tolerance / 2.0
                {
                    junction_off = true;
                }
            }
            if junction_off {
                bad.push(prev);
                bad.push(cur);
            }
        }
        prev = cur;
    }
    let chosen = if bad.is_empty() { all_gap_eus } else { bad };
    let mut dedup = Vec::new();
    for eu in chosen {
        if !dedup.contains(&eu) {
            dedup.push(eu);
        }
    }
    Ok(dedup)
}

#[allow(clippy::too_many_arguments)]
fn try_rebuild_loop_trims(
    k: &Kernel,
    b: &mut Brep,
    surface: &Surface,
    l: LoopId,
    face_tol: f64,
    before_count: usize,
    pass2_refused: &BTreeSet<EdgeId>,
    max_gap: f64,
    edge_ratio_limit: f64,
    vertex_ratio_limit: f64,
    initial_e_tols: &BTreeMap<EdgeId, f64>,
    initial_v_tols: &BTreeMap<VertexId, f64>,
    grown_edges: &mut BTreeMap<EdgeId, EdgeRecordState>,
    grown_vertices: &mut BTreeMap<VertexId, VertexRecordState>,
) -> Result<usize> {
    let candidates = find_loop_offender_edgeuses(k, b, surface, l)?;
    let mut edge_eus: Vec<(EdgeuseId, EdgeId)> = Vec::new();
    for eu in candidates {
        let Some(e) = eu1::edge(b, eu)? else {
            continue;
        };
        if pass2_refused.contains(&e) {
            continue;
        }
        edge_eus.push((eu, e));
    }
    if edge_eus.is_empty() {
        return Ok(0);
    }

    // Snapshot every edgeuse (including all radial uses on affected edges), edge interval &
    // tolerance, and end-vertex tolerances before editing.
    let mut trim_snaps = Vec::new();
    let mut seen_eus = BTreeSet::new();
    let mut seen_edges: BTreeMap<EdgeId, (f64, Extent1d)> = BTreeMap::new();
    let mut seen_verts = BTreeMap::new();
    for &(_, e) in &edge_eus {
        let ed = b.edge(e)?;
        for &candidate_eu in &ed.edgeuses {
            if seen_eus.insert(candidate_eu) {
                trim_snaps.push(EdgeuseTrimSnapshot::capture(b, candidate_eu)?);
            }
        }
        seen_edges.entry(e).or_insert((ed.tolerance, ed.interval));
        let (sv, ev) = edge::start_end_vertices(b, e)?;
        for v in [sv, ev].into_iter().flatten() {
            seen_verts.entry(v).or_insert(b.vertex(v)?.tolerance);
        }
    }

    let restore_all = |b: &mut Brep,
                       trims: Vec<EdgeuseTrimSnapshot>,
                       edges: &BTreeMap<EdgeId, (f64, Extent1d)>,
                       verts: &BTreeMap<VertexId, f64>|
     -> Result<()> {
        for (&e, &(tol, ivl)) in edges {
            if b.edge(e)?.curve.is_some() {
                edge::set_interval(b, e, &ivl)?;
            }
            b.edge_mut(e)?.tolerance = tol;
        }
        for snap in trims {
            snap.restore(b)?;
        }
        for (&v, &tol) in verts {
            b.vertex_mut(v)?.tolerance = tol;
            reset_vertex_gap_caches(b, v)?;
        }
        Ok(())
    };

    let attempt: Result<bool> = (|| {
        for &(eu, _) in &edge_eus {
            eu1::delete_uv_trim_curve(b, eu)?;
        }
        for &(eu, e) in &edge_eus {
            if eu1::uv_trim_curve(b, eu)?.0.is_some() {
                continue;
            }
            if let Err(err) = rebuild_edgeuse_trim(k, b, e, eu) {
                if err.is_unported_or_cancelled() {
                    return Err(err);
                }
                return Ok(false);
            }
        }

        // Restore pre-attempt edge/vertex tolerances so uncertified `edgeuse::p3::finish` raises
        // do not leak into subsequent clearance checks or tolerance caps.
        for (&e, &(old_e_tol, _)) in &seen_edges {
            b.edge_mut(e)?.tolerance = old_e_tol;
        }
        for (&v, &pre_v_tol) in &seen_verts {
            b.vertex_mut(v)?.tolerance = pre_v_tol;
        }

        let mut grown_updates = Vec::new();
        for (&e, &(old_e_tol, _)) in &seen_edges {
            let (curve_opt, interval, eus) = {
                let ed = b.edge(e)?;
                (ed.curve.clone(), ed.interval, ed.edgeuses.clone())
            };
            let Some(curve) = curve_opt else {
                return Ok(false);
            };
            for &eu in &eus {
                b.edgeuse_mut(eu)?.max_edge_face_gap.reset();
            }
            let Ok(trim_gap) = prove_edge_trim_gap(k, b, e, old_e_tol, max_gap)? else {
                return Ok(false);
            };
            let needed_tol = if trim_gap > old_e_tol {
                bump_ulps(trim_gap, GUARD_ULPS).max(old_e_tol)
            } else {
                old_e_tol
            };
            let Ok(end_verts) = check_edge_tolerance_caps(
                k,
                b,
                e,
                &curve,
                interval,
                needed_tol,
                edge_ratio_limit,
                vertex_ratio_limit,
            )?
            else {
                return Ok(false);
            };
            b.edge_mut(e)?.tolerance = needed_tol;
            for &(v, _) in &end_verts {
                let cur_v = b.vertex(v)?.tolerance;
                b.vertex_mut(v)?.tolerance = cur_v.max(needed_tol);
                reset_vertex_gap_caches(b, v)?;
            }
            let clearance_verts: Vec<(VertexId, f64)> = end_verts
                .iter()
                .map(|&(v, old_v)| (v, seen_verts.get(&v).copied().unwrap_or(old_v)))
                .collect();
            if verify_edge_clearance(k, b, e, &clearance_verts)?.is_some() {
                return Ok(false);
            }
            grown_updates.push((e, old_e_tol, needed_tol, trim_gap, clearance_verts));
        }

        let after_fails = loop_trim_failures(k, b, surface, l, face_tol)?;
        if after_fails.len() >= before_count {
            return Ok(false);
        }

        for (e, old_e_tol, needed_tol, max_face_gap, end_verts) in grown_updates {
            if needed_tol > old_e_tol {
                record_edge_growth(grown_edges, initial_e_tols, e, needed_tol, max_face_gap);
            }
            for (v, old_v) in end_verts {
                let final_v = b.vertex(v)?.tolerance;
                if final_v > old_v {
                    record_vertex_growth(grown_vertices, initial_v_tols, v, final_v, 0.0);
                }
            }
        }
        Ok(true)
    })();

    match attempt {
        Ok(true) => Ok(edge_eus.len()),
        Ok(false) => {
            restore_all(b, trim_snaps, &seen_edges, &seen_verts)?;
            Ok(0)
        }
        Err(err) => {
            let _ = restore_all(b, trim_snaps, &seen_edges, &seen_verts);
            Err(err)
        }
    }
}

/// Repairs `SmBrep::Test #0–#4 Bad Gap`, `SmBrep::Test #61`, and `SmTrimmingTools::Test #0–#2`
/// defects on `b` up to `max_gap` by:
/// 1. Re-centering displaced vertices onto their incident curve ends' bounding-box midpoint when it
///    strictly shrinks their worst vertex gap and stays within `max_gap` and trim bounds.
/// 2. Growing failing edge tolerances (`Test #4`) to certified edge-to-face gap bounds after
///    proving tube clearance, edge-length (`Test #7`), and ratio limits (`Test #59`).
/// 3. Growing failing vertex tolerances (`Test #0–#3`) and enforcing vertex >= incident edge
///    tolerance (`Invariant 5`) to certified vertex-to-edge/face bounds after proving ball clearance
///    and ratio limits (`Test #82`).
/// 4. Snapping off-vertex 3D curve endpoints (when vertex tolerance growth is refused or `#61` /
///    loop trimming fails) and rebuilding stale UV trim curves within certified gaps and clearances.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for non-positive or non-finite `max_gap`, dangling topology, or
/// kernel cancellation / out-of-fuel / unported errors.
pub fn heal_bad_gaps(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    max_gap: f64,
) -> Result<BadGapHealed> {
    if !(max_gap.is_finite() && max_gap > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "max_gap must be finite and positive",
        ));
    }

    let edge_ratio_limit = LARGE_SMALL_SIZE_RATIO * b.tolerance();
    let vertex_ratio_limit = GROWTH_PAST_RATIO * LARGE_SMALL_SIZE_RATIO * b.tolerance();

    let mut initial_e_tols = BTreeMap::new();
    let edges = b.edge_list().to_vec();
    for &e in &edges {
        initial_e_tols.insert(e, b.edge(e)?.tolerance);
    }
    let mut initial_v_tols = BTreeMap::new();
    let vertices = b.vertex_list().to_vec();
    for &v in &vertices {
        initial_v_tols.insert(v, b.vertex(v)?.tolerance);
    }

    let mut moved_vertices = Vec::new();
    for &v in &vertices {
        k.check_cancelled(OP)?;
        if let Some(distance) = try_recenter_vertex(k, b, v, max_gap, vertex_ratio_limit)? {
            moved_vertices.push(VertexMove {
                vertex: v,
                distance,
            });
        }
    }

    let mut grown_edge_map = BTreeMap::new();
    let mut grown_vertex_map = BTreeMap::new();
    let mut refused_edges = Vec::new();
    for &e in &edges {
        k.check_cancelled(OP)?;
        try_heal_edge(
            k,
            b,
            e,
            max_gap,
            edge_ratio_limit,
            vertex_ratio_limit,
            &initial_e_tols,
            &initial_v_tols,
            &mut grown_edge_map,
            &mut grown_vertex_map,
            &mut refused_edges,
        )?;
    }

    let pass2_refused: BTreeSet<EdgeId> = refused_edges.iter().map(|&(e, _)| e).collect();

    let mut refused_vertices = Vec::new();
    for &v in &vertices {
        k.check_cancelled(OP)?;
        try_heal_vertex(
            k,
            b,
            v,
            max_gap,
            vertex_ratio_limit,
            &initial_v_tols,
            &mut grown_vertex_map,
            &mut refused_vertices,
        )?;
    }

    // Pass 4a: collect edges whose curve ends miss a refused vertex (> v_tol / 2) or fail #61.
    let mut snap_targets: BTreeMap<EdgeId, (Option<Point3>, Option<Point3>)> = BTreeMap::new();
    let merge_snap = |targets: &mut BTreeMap<EdgeId, (Option<Point3>, Option<Point3>)>,
                      e: EdgeId,
                      s: Option<Point3>,
                      t: Option<Point3>| {
        let entry = targets.entry(e).or_insert((None, None));
        if entry.0.is_none() {
            entry.0 = s;
        }
        if entry.1.is_none() {
            entry.1 = t;
        }
    };

    for &(v, _) in &refused_vertices {
        for e in vertex::edges(b, v, None)? {
            if pass2_refused.contains(&e) {
                continue;
            }
            let t = edge_off_vertex_ends(k, b, e, Some(v))?;
            if t.snap_start.is_some() || t.snap_end.is_some() {
                merge_snap(&mut snap_targets, e, t.snap_start, t.snap_end);
            }
        }
    }
    for &e in &edges {
        if pass2_refused.contains(&e) {
            continue;
        }
        let t = edge_off_vertex_ends(k, b, e, None)?;
        if t.worst_off_vertex.is_some() && (t.snap_start.is_some() || t.snap_end.is_some()) {
            merge_snap(&mut snap_targets, e, t.snap_start, t.snap_end);
        }
    }

    let mut snapped_edges = Vec::new();
    let mut snap_refusals: BTreeMap<EdgeId, GapRefusal> = BTreeMap::new();
    for (e, (snap_s, snap_t)) in snap_targets {
        k.check_cancelled(OP)?;
        match try_snap_edge_ends(
            k,
            b,
            env,
            e,
            snap_s,
            snap_t,
            max_gap,
            edge_ratio_limit,
            vertex_ratio_limit,
            &initial_e_tols,
            &initial_v_tols,
            &mut grown_edge_map,
            &mut grown_vertex_map,
        )? {
            Ok(snapped) => snapped_edges.push(snapped),
            Err(reason) => {
                snap_refusals.insert(e, reason);
            }
        }
    }

    // Pass 4b: re-evaluate refused vertices after edge snapping.
    let prev_refused_vertices = core::mem::take(&mut refused_vertices);
    for (v, _) in prev_refused_vertices {
        k.check_cancelled(OP)?;
        if vertex_still_has_bad_gap(k, b, v)? {
            try_heal_vertex(
                k,
                b,
                v,
                max_gap,
                vertex_ratio_limit,
                &initial_v_tols,
                &mut grown_vertex_map,
                &mut refused_vertices,
            )?;
        }
    }

    // Pass 4c: check and repair SmTrimmingTools::Test #0-#2 on loops.
    let mut rebuilt_trims = 0usize;
    let mut refused_loops = Vec::new();
    let snapped_set: BTreeSet<EdgeId> = snapped_edges.iter().map(|s| s.edge).collect();
    let faces = b.face_list().to_vec();
    for f in faces {
        k.check_cancelled(OP)?;
        let (surface_opt, face_tol) = {
            let rec = b.face(f)?;
            (rec.surface.clone(), rec.tolerance)
        };
        let Some(surface) = surface_opt else {
            continue;
        };
        for l in face::p2::loops(b, f, false, None)? {
            let mut fails = loop_trim_failures(k, b, &surface, l, face_tol)?;
            if fails.is_empty() {
                continue;
            }
            // First try snapping any remaining off-vertex curve ends at the loop's junctions.
            for eu in find_loop_offender_edgeuses(k, b, &surface, l)? {
                let Some(e) = eu1::edge(b, eu)? else {
                    continue;
                };
                if pass2_refused.contains(&e) || snapped_set.contains(&e) {
                    continue;
                }
                let t = edge_off_vertex_ends(k, b, e, None)?;
                if t.snap_start.is_some() || t.snap_end.is_some() {
                    match try_snap_edge_ends(
                        k,
                        b,
                        env,
                        e,
                        t.snap_start,
                        t.snap_end,
                        max_gap,
                        edge_ratio_limit,
                        vertex_ratio_limit,
                        &initial_e_tols,
                        &initial_v_tols,
                        &mut grown_edge_map,
                        &mut grown_vertex_map,
                    )? {
                        Ok(snapped) => snapped_edges.push(snapped),
                        Err(reason) => {
                            snap_refusals.entry(e).or_insert(reason);
                        }
                    }
                }
            }
            fails = loop_trim_failures(k, b, &surface, l, face_tol)?;
            if !fails.is_empty() {
                rebuilt_trims += try_rebuild_loop_trims(
                    k,
                    b,
                    &surface,
                    l,
                    face_tol,
                    fails.len(),
                    &pass2_refused,
                    max_gap,
                    edge_ratio_limit,
                    vertex_ratio_limit,
                    &initial_e_tols,
                    &initial_v_tols,
                    &mut grown_edge_map,
                    &mut grown_vertex_map,
                )?;
                fails = loop_trim_failures(k, b, &surface, l, face_tol)?;
            }
            if let Some((_, gap, tolerance)) = fails.into_iter().next() {
                refused_loops.push((l, GapRefusal::TrimmingGap { gap, tolerance }));
            }
        }
    }

    // Record any remaining #61 off-vertex edge failures not already in refused_edges.
    for &e in &edges {
        if pass2_refused.contains(&e) {
            continue;
        }
        let targets = edge_off_vertex_ends(k, b, e, None)?;
        if let Some((distance, tolerance)) = targets.worst_off_vertex {
            let reason = snap_refusals
                .remove(&e)
                .unwrap_or(GapRefusal::EdgeEndOffVertex {
                    distance,
                    tolerance,
                });
            refused_edges.push((e, reason));
        }
    }

    let grown_edges = grown_edge_map
        .into_iter()
        .filter(|(_, s)| s.new_tolerance > s.old_tolerance)
        .map(|(edge, s)| GrownEdge {
            edge,
            old_tolerance: s.old_tolerance,
            new_tolerance: s.new_tolerance,
            certified_gap: s.certified_gap,
        })
        .collect();

    let grown_vertices = grown_vertex_map
        .into_iter()
        .filter(|(_, s)| s.new_tolerance > s.old_tolerance)
        .map(|(vertex, s)| GrownVertex {
            vertex,
            old_tolerance: s.old_tolerance,
            new_tolerance: s.new_tolerance,
            certified_gap: s.certified_gap,
        })
        .collect();

    Ok(BadGapHealed {
        moved_vertices,
        grown_edges,
        grown_vertices,
        snapped_edges,
        rebuilt_trims,
        refused_edges,
        refused_vertices,
        refused_loops,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::brep::p3::edit_brep;
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    #[test]
    fn heals_lifted_edge_and_displaced_vertex_on_box() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();

        // Displace vertex 0 by 3e-4 mm (fails #0-#3, within 0.2 mm max_gap and within 1000 * tol).
        let v0 = b.vertex_list()[0];
        let old_pt = b.vertex(v0).unwrap().point;
        b.vertex_mut(v0).unwrap().point = old_pt + Vec3::new(3.0e-4, 0.0, 0.0);

        // Lift an edge's curve far from vertex 0 so Test #4 fails cleanly.
        let e_target = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                s != Some(v0) && t != Some(v0)
            })
            .unwrap();
        let shift = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::new(0.0, 0.0, 2.5e-4),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        b.edge_mut(e_target)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .transform(&k, &shift, None)
            .unwrap();

        let before = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(!before.is_valid(), "expected Bad Gap failures before heal");

        let healed = edit_brep(&mut k, &mut b, |k, b, scope| {
            heal_bad_gaps(k, b, scope.env, 0.2)
        })
        .unwrap();
        assert!(!healed.moved_vertices.is_empty());
        assert!(!healed.grown_edges.is_empty());

        let after_check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(
            after_check.is_valid(),
            "expected valid brep after heal_bad_gaps, failed: {:?}",
            after_check
                .reports
                .reports()
                .iter()
                .chain(after_check.pointer_reports.reports().iter())
                .filter(|r| !r.ok)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn rebuild_edgeuse_trim_preserves_non_unit_line_interval() {
        use crate::curve::line::Line;

        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let e = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                matches!(
                    b.edge(e).unwrap().curve.as_ref().map(Curve::kind),
                    Some(CurveKind::Line(_))
                )
            })
            .unwrap();
        let (sv, ev) = edge::start_end_vertices(&b, e).unwrap();
        let p0 = vertex::point(&b, sv.unwrap()).unwrap();
        let p1 = vertex::point(&b, ev.unwrap()).unwrap();
        let custom_ivl = Extent1d::from_min_max(2.0, 4.0);
        let new_line = Line::create_line_segment(3, p0, p1, Some(&custom_ivl)).unwrap();
        let eus = b.edge(e).unwrap().edgeuses.clone();
        edit_brep(&mut k, &mut b, |k, b, scope| {
            edge::replace_3d_curve(b, e, Some(Curve::from(new_line)), scope.env)?;
            edge::set_interval(b, e, &custom_ivl)?;
            for &eu in &eus {
                rebuild_edgeuse_trim(k, b, e, eu)?;
            }
            Ok(())
        })
        .unwrap();

        for &eu in &eus {
            if let Some(trim) = eu1::uv_trim_curve(&b, eu).unwrap().0 {
                assert_eq!(trim.natural_interval(), custom_ivl);
            }
        }
        assert!(check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .is_valid());
    }
}
