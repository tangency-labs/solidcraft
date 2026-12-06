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

use std::collections::{BTreeMap, BTreeSet};

use super::tolerance_defects::curve_as_bspline;
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::CurveKind;
use crate::error::{Result, SolidError};
use crate::geom::certified::next_up;
use crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::heal::gap::{Gap, VertexEdgeGap, VertexFaceGap};
use crate::heal::stitch::bounds;
use crate::kernel::Kernel;
use crate::math::{Point3, UNDEF_DOUBLE};
use crate::query::curve_surface_gap::{
    curve_face_gap_bound_within, line_evaluation_slack, point_face_gap_bound,
};
use crate::topology::brep::validation::{
    edge_tube_reaches_trimmed_cached, face_passes_test34, vertex_ball_reaches_cached,
    ClearanceCache, GROWTH_PAST_RATIO,
};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, vertexuse, Brep, EdgeId, FaceId, VertexId, VertexuseId};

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

/// Why an edge or vertex failing `Bad Gap` was not repaired.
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
    /// Edge curve kind has no certified enclosure.
    UncertifiedCurve,
    /// Incident face surface or gap has no certified enclosure.
    UncertifiedSurface,
    /// Missing curve, surface, domain, or invalid interval.
    MissingGeometry,
}

/// Summary of certified `Bad Gap` repairs attempted on a `Brep`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BadGapHealed {
    /// Vertices re-centered onto their incident curve ends.
    pub moved_vertices: Vec<VertexMove>,
    /// Edges whose tolerances grew to certified edge-to-face bounds.
    pub grown_edges: Vec<GrownEdge>,
    /// Vertices whose tolerances grew to cover gaps or incident edge tolerances.
    pub grown_vertices: Vec<GrownVertex>,
    /// Edges that failed `Test #4` and could not be repaired safely.
    pub refused_edges: Vec<(EdgeId, GapRefusal)>,
    /// Vertices that failed `Test #0–#3` and could not be repaired safely.
    pub refused_vertices: Vec<(VertexId, GapRefusal)>,
}

fn bump_ulps(x: f64, count: usize) -> f64 {
    let mut v = x;
    for _ in 0..count {
        v = next_up(v);
    }
    v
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

fn probe_edge_tube_reaches_trimmed(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    cache: &mut ClearanceCache,
) -> Result<bool> {
    cache.invalidate_edge(b, e)?;
    edge_tube_reaches_trimmed_cached(k, b, e, Some(cache))
}

fn probe_vertex_ball_reaches(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    cache: &mut ClearanceCache,
) -> Result<bool> {
    cache.invalidate_vertex(b, v)?;
    vertex_ball_reaches_cached(k, b, v, Some(cache))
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
    cache: &mut ClearanceCache,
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
    Ok(!probe_vertex_ball_reaches(k, b, v, cache)?)
}

fn vertex_incident_faces(b: &Brep, v: VertexId) -> Result<Vec<FaceId>> {
    let mut faces = BTreeSet::new();
    for e in vertex::edges(b, v, None)? {
        for &eu in &b.edge(e)?.edgeuses {
            if let Some(f) = eu1::face(b, eu)? {
                faces.insert(f);
            }
        }
    }
    Ok(faces.into_iter().collect())
}

fn passing_test34_faces(k: &Kernel, b: &Brep, faces: &[FaceId]) -> Result<Vec<FaceId>> {
    let mut passing = Vec::new();
    for &f in faces {
        if face_passes_test34(k, b, f)? {
            passing.push(f);
        }
    }
    Ok(passing)
}

fn try_recenter_vertex(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    max_gap: f64,
    cache: &mut ClearanceCache,
) -> Result<Option<f64>> {
    let cur_tol = b.vertex(v)?.tolerance;
    let (old_worst, ends) = vertex_gaps_and_ends(k, b, v)?;
    if !(old_worst.is_finite() && old_worst > cur_tol / 2.0 && old_worst <= max_gap) {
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
    let inc_faces = vertex_incident_faces(b, v)?;
    let passing_before = passing_test34_faces(k, b, &inc_faces)?;
    b.vertex_mut(v)?.point = target;
    let revert = |b: &mut Brep, cache: &mut ClearanceCache| -> Result<()> {
        b.vertex_mut(v)?.point = old_point;
        reset_vertex_gap_caches(b, v)?;
        cache.invalidate_vertex(b, v)?;
        Ok(())
    };
    match recenter_move_passes(
        k, b, v, target, old_worst, old_trim, cur_tol, max_gap, cache,
    ) {
        Ok(true) => {
            for f in passing_before {
                if !face_passes_test34(k, b, f)? {
                    revert(b, cache)?;
                    return Ok(None);
                }
            }
            Ok(Some(move_dist))
        }
        Ok(false) => {
            revert(b, cache)?;
            Ok(None)
        }
        Err(e) => {
            let _ = b.vertex_mut(v).map(|vr| vr.point = old_point);
            let _ = reset_vertex_gap_caches(b, v);
            let _ = cache.invalidate_vertex(b, v);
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
fn try_heal_edge(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    max_gap: f64,
    edge_ratio_limit: f64,
    vertex_ratio_limit: f64,
    initial_v_tols: &BTreeMap<VertexId, f64>,
    grown_edges: &mut Vec<GrownEdge>,
    grown_vertices: &mut BTreeMap<VertexId, VertexRecordState>,
    refused_edges: &mut Vec<(EdgeId, GapRefusal)>,
    cache: &mut ClearanceCache,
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
    if faces.is_empty() {
        refused_edges.push((e, GapRefusal::MissingGeometry));
        return Ok(());
    }
    let Some(bs) = curve_as_bspline(k, &curve)? else {
        refused_edges.push((e, GapRefusal::UncertifiedCurve));
        return Ok(());
    };

    let range = [interval.min(), interval.max()];
    if !(range[0].is_finite() && range[1].is_finite() && range[0] < range[1]) {
        refused_edges.push((e, GapRefusal::MissingGeometry));
        return Ok(());
    }
    let line_slack = match curve.kind() {
        CurveKind::Line(l) => match line_evaluation_slack(l, false) {
            Some(s) if s.is_finite() && s >= 0.0 => s,
            _ => {
                refused_edges.push((e, GapRefusal::UncertifiedCurve));
                return Ok(());
            }
        },
        _ => 0.0,
    };
    if line_slack > max_gap {
        refused_edges.push((e, GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
        return Ok(());
    }
    let net_over = (Ivl::from(max_gap) - Ivl::from(line_slack)).lo.max(0.0);

    let floor = (b.tolerance() * 1.0e-3).max(1.0e-12);
    let mut certified_max = 0.0_f64;
    for f in faces {
        k.check_cancelled(OP)?;
        let Some(bound) =
            curve_face_gap_bound_within(k, b, f, bs.as_ref(), range, floor, [cur_tol, net_over])?
        else {
            refused_edges.push((e, GapRefusal::UncertifiedSurface));
            return Ok(());
        };
        if !bound.is_finite() {
            refused_edges.push((e, GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
            return Ok(());
        }
        let total = if line_slack > 0.0 {
            (Ivl::from(bound) + Ivl::from(line_slack)).hi
        } else {
            bound
        };
        if !total.is_finite() {
            refused_edges.push((e, GapRefusal::NotCertifiedWithinMaxGap { max_gap }));
            return Ok(());
        }
        if total > max_gap {
            refused_edges.push((
                e,
                GapRefusal::ExceedsMaxGap {
                    gap: total,
                    max_gap,
                },
            ));
            return Ok(());
        }
        certified_max = certified_max.max(total);
    }

    let bumped = bump_ulps(certified_max, GUARD_ULPS);
    let new_e_tol = bumped.max(cur_tol).max(b.tolerance());
    if new_e_tol > MAX_ZONE_TOL {
        refused_edges.push((
            e,
            GapRefusal::ExceedsMaxZone {
                needed: new_e_tol,
                limit: MAX_ZONE_TOL,
            },
        ));
        return Ok(());
    }
    if new_e_tol >= edge_ratio_limit {
        refused_edges.push((
            e,
            GapRefusal::ExceedsRatioLimit {
                needed: new_e_tol,
                limit: edge_ratio_limit,
            },
        ));
        return Ok(());
    }
    let edge_length = match curve.approximate_length(k, &interval, 5, false) {
        Ok((len, _)) => len,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => {
            refused_edges.push((e, GapRefusal::MissingGeometry));
            return Ok(());
        }
    };
    if !edge_length.is_finite() || new_e_tol >= edge_length {
        refused_edges.push((
            e,
            GapRefusal::ExceedsEdgeLength {
                needed: new_e_tol,
                edge_length,
            },
        ));
        return Ok(());
    }

    let (start_v, end_v) = edge::start_end_vertices(b, e)?;
    let mut end_verts = Vec::new();
    for v in [start_v, end_v].into_iter().flatten() {
        if !end_verts.iter().any(|(existing, _)| *existing == v) {
            let old_v = b.vertex(v)?.tolerance;
            let needed_v = old_v.max(new_e_tol);
            if needed_v > MAX_ZONE_TOL {
                refused_edges.push((
                    e,
                    GapRefusal::ExceedsMaxZone {
                        needed: needed_v,
                        limit: MAX_ZONE_TOL,
                    },
                ));
                return Ok(());
            }
            if needed_v >= vertex_ratio_limit {
                refused_edges.push((
                    e,
                    GapRefusal::ExceedsRatioLimit {
                        needed: needed_v,
                        limit: vertex_ratio_limit,
                    },
                ));
                return Ok(());
            }
            end_verts.push((v, old_v));
        }
    }

    // Apply transactionally, then verify tube and incident vertex-ball clearances.
    b.edge_mut(e)?.tolerance = new_e_tol;
    for &(v, old_v) in &end_verts {
        b.vertex_mut(v)?.tolerance = old_v.max(new_e_tol);
    }

    let restore = |b: &mut Brep, cache: &mut ClearanceCache| -> Result<()> {
        b.edge_mut(e)?.tolerance = cur_tol;
        for &(v, old_v) in &end_verts {
            b.vertex_mut(v)?.tolerance = old_v;
        }
        cache.invalidate_edge(b, e)?;
        Ok(())
    };

    let clearance: Result<Option<GapRefusal>> =
        match probe_edge_tube_reaches_trimmed(k, b, e, cache) {
            Ok(true) => Ok(Some(GapRefusal::TubeReachesOtherTopology)),
            Ok(false) => {
                let mut res = Ok(None);
                for &(v, old_v) in &end_verts {
                    if b.vertex(v).is_ok_and(|vr| vr.tolerance > old_v) {
                        match probe_vertex_ball_reaches(k, b, v, cache) {
                            Ok(true) => {
                                res = Ok(Some(GapRefusal::BallReachesOtherTopology));
                                break;
                            }
                            Ok(false) => {}
                            Err(e) => {
                                res = Err(e);
                                break;
                            }
                        }
                    }
                }
                res
            }
            Err(e) => Err(e),
        };

    match clearance {
        Ok(None) => {
            if new_e_tol > cur_tol {
                grown_edges.push(GrownEdge {
                    edge: e,
                    old_tolerance: cur_tol,
                    new_tolerance: new_e_tol,
                    certified_gap: certified_max,
                });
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
            restore(b, cache)?;
            refused_edges.push((e, reason));
            Ok(())
        }
        Err(err) => {
            let _ = restore(b, cache);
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
    cache: &mut ClearanceCache,
) -> Result<()> {
    let cur_tol = b.vertex(v)?.tolerance;
    let mut max_inc_e_tol = b.tolerance();
    for e in vertex::edges(b, v, None)? {
        max_inc_e_tol = max_inc_e_tol.max(b.edge(e)?.tolerance);
    }

    let gaps = VertexGaps::read(k, b, v)?;
    let v_pt = b.vertex(v)?.point;
    let trim_end_gap = max_trim_end_distance(k, b, v, v_pt)?;
    let trim_end_exceeds = matches!(trim_end_gap, Some(d) if !d.is_finite() || d > cur_tol / 2.0);
    if !(cur_tol < max_inc_e_tol || gaps.exceeds(cur_tol / 2.0) || trim_end_exceeds) {
        return Ok(());
    }
    let mut certified_max = match gaps.bound(k, b, v)? {
        Ok(bound) => bound,
        Err(why) => {
            refused_vertices.push((v, why));
            return Ok(());
        }
    };

    if matches!(trim_end_gap, Some(d) if d.is_finite() && d > cur_tol / 2.0) {
        for e in vertex::edges(b, v, None)? {
            let (start, end) = edge::start_end_vertices(b, e)?;
            for &eu in &b.edge(e)?.edgeuses {
                let Some(trim) = b.edgeuse(eu)?.uv_trim_curve.as_ref() else {
                    continue;
                };
                let Some(f) = eu1::face(b, eu)? else {
                    continue;
                };
                let domain = trim.natural_interval();
                for (here, t) in [(start, domain.min()), (end, domain.max())] {
                    if here != Some(v) {
                        continue;
                    }
                    let pt = trim.evaluate_point(k, t)?;
                    let uv = Point2::new(pt.x, pt.y);
                    if !uv.x.is_finite() || !uv.y.is_finite() {
                        refused_vertices.push((v, GapRefusal::MissingGeometry));
                        return Ok(());
                    }
                    let Some(bound) = point_face_gap_bound(k, b, f, v_pt, uv)? else {
                        refused_vertices.push((v, GapRefusal::UncertifiedSurface));
                        return Ok(());
                    };
                    if !bound.is_finite() {
                        refused_vertices.push((v, GapRefusal::UncertifiedSurface));
                        return Ok(());
                    }
                    certified_max = certified_max.max(bound);
                }
            }
        }
    }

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
    match probe_vertex_ball_reaches(k, b, v, cache) {
        Ok(false) => {
            record_vertex_growth(grown_vertices, initial_v_tols, v, new_v_tol, certified_max);
            Ok(())
        }
        Ok(true) => {
            b.vertex_mut(v)?.tolerance = cur_tol;
            let _ = cache.invalidate_vertex(b, v);
            refused_vertices.push((v, GapRefusal::BallReachesOtherTopology));
            Ok(())
        }
        Err(err) => {
            let _ = b.vertex_mut(v).map(|vr| vr.tolerance = cur_tol);
            let _ = cache.invalidate_vertex(b, v);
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

/// Remove the importer's margins only from widths the check refuses. The edge's
/// tube covers both the distance to each surface and the distance to every trim;
/// at each end, the vertex bounds the two incident curve ends' separation by
/// twice its largest gap. All curves, trims, surfaces and points stay in place.
pub(super) fn tighten_wide_tolerances(k: &Kernel, b: &mut Brep) -> Result<(usize, usize)> {
    let limit = LARGE_SMALL_SIZE_RATIO * b.tolerance();
    let mut ends = BTreeMap::new();
    let mut tightened_edges = 0;
    for e in b.edge_list().to_vec() {
        let width = b.edge(e)?.tolerance;
        if !width.is_finite() || width < limit {
            continue;
        }
        k.check_cancelled(OP)?;
        let Some(gap) = super::heal_data::p2::certified_edge_face_gap(k, b, e, limit / 100.0)?
        else {
            continue;
        };
        // A mated pair can store its common trim on either use.
        let mut all_trimmed = true;
        for &eu in &b.edge(e)?.edgeuses {
            if eu1::is_loop_edgeuse(b, eu)? && eu1::uv_trim_curve(b, eu)?.0.is_none() {
                all_trimmed = false;
            }
        }
        if !all_trimmed {
            continue;
        }
        let Some(trim_gap) = crate::query::api_queries::edge_trim_gap_bound(k, b, e, limit)? else {
            continue;
        };
        let mut needed = b.tolerance().max(gap).max(trim_gap);
        for f in edge::faces(b, e, None)? {
            needed = needed.max(b.face(f)?.tolerance);
        }
        let vertices = edge::vertices(b, e, None)?;
        let mut proved = Vec::new();
        for &v in vertices.iter().flatten() {
            let gaps = VertexGaps::read(k, b, v)?;
            if gaps.missing_curve {
                continue;
            }
            if let Ok(bound) = gaps.bound(k, b, v)? {
                // Both curve ends at this vertex lie within bound of its point.
                needed = needed.max((Ivl::from(2.0) * Ivl::from(bound)).hi);
                proved.push((v, bound));
            }
        }
        if !vertices.is_empty() && proved.len() == vertices.len() && needed < limit {
            edge::set_tolerance(b, e, needed, false, false)?;
            ends.extend(proved);
            tightened_edges += 1;
        }
    }
    let mut tightened_vertices = 0;
    for (v, gap) in ends {
        let width = b.vertex(v)?.tolerance;
        if !width.is_finite() || width < limit {
            continue;
        }
        let mut needed = b.tolerance().max((Ivl::from(2.0) * Ivl::from(gap)).hi);
        for e in vertex::edges(b, v, None)? {
            needed = needed.max(b.edge(e)?.tolerance);
        }
        if needed < limit && trim_ends_within(k, b, v, needed)? {
            vertex::set_tolerance(b, v, needed, false, false)?;
            tightened_vertices += 1;
        }
    }
    Ok((tightened_edges, tightened_vertices))
}

/// Repairs `SmBrep::Test #0–#4 Bad Gap` defects on `b` up to `max_gap` by:
/// 1. Re-centering displaced vertices onto their incident curve ends' bounding-box midpoint when it
///    strictly shrinks their worst vertex gap and stays within `max_gap` and trim bounds.
/// 2. Growing failing edge tolerances (`Test #4`) to certified edge-to-face gap bounds after
///    proving tube clearance, edge-length (`Test #7`), and ratio limits (`Test #59`).
/// 3. Growing failing vertex tolerances (`Test #0–#3`) and enforcing vertex >= incident edge
///    tolerance (`Invariant 5`) to certified vertex-to-edge/face bounds after proving ball clearance
///    and ratio limits (`Test #82`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for non-positive or non-finite `max_gap`, dangling topology, or
/// kernel cancellation / out-of-fuel / unported errors.
pub fn heal_bad_gaps(k: &Kernel, b: &mut Brep, max_gap: f64) -> Result<BadGapHealed> {
    if !(max_gap.is_finite() && max_gap > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "max_gap must be finite and positive",
        ));
    }

    let edge_ratio_limit = LARGE_SMALL_SIZE_RATIO * b.tolerance();
    let vertex_ratio_limit = GROWTH_PAST_RATIO * LARGE_SMALL_SIZE_RATIO * b.tolerance();

    let mut initial_v_tols = BTreeMap::new();
    let vertices = b.vertex_list().to_vec();
    for &v in &vertices {
        initial_v_tols.insert(v, b.vertex(v)?.tolerance);
    }

    let mut clearance_cache = ClearanceCache::default();
    let mut moved_vertices = Vec::new();
    for &v in &vertices {
        k.check_cancelled(OP)?;
        if let Some(distance) = try_recenter_vertex(k, b, v, max_gap, &mut clearance_cache)? {
            moved_vertices.push(VertexMove {
                vertex: v,
                distance,
            });
        }
    }

    let mut grown_edges = Vec::new();
    let mut grown_vertex_map = BTreeMap::new();
    let mut refused_edges = Vec::new();
    let edges = b.edge_list().to_vec();
    for &e in &edges {
        k.check_cancelled(OP)?;
        try_heal_edge(
            k,
            b,
            e,
            max_gap,
            edge_ratio_limit,
            vertex_ratio_limit,
            &initial_v_tols,
            &mut grown_edges,
            &mut grown_vertex_map,
            &mut refused_edges,
            &mut clearance_cache,
        )?;
    }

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
            &mut clearance_cache,
        )?;
    }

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
        refused_edges,
        refused_vertices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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

        let healed = heal_bad_gaps(&k, &mut b, 0.2).unwrap();
        assert!(!healed.moved_vertices.is_empty());
        assert!(!healed.grown_edges.is_empty());

        let after = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(
            after.is_valid(),
            "expected valid brep after heal_bad_gaps, failed: {:?}",
            after
                .reports
                .reports()
                .iter()
                .chain(after.pointer_reports.reports().iter())
                .filter(|r| !r.ok)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn heals_v_direction_trim_endpoint_gap_on_vertex() {
        use crate::curve::curve::Curve;

        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();

        // Pick an edgeuse whose uv_trim_curve is a BSplineCurve and perturb only its start UV in V
        // by 2.5e-4 (beyond vertex/edge tolerance 1e-5 -> SmTrimmingTools / SmBrep #0/#2 V-dir gap).
        let target_eu = b
            .edge_list()
            .iter()
            .flat_map(|&e| b.edge(e).unwrap().edgeuses.iter().copied())
            .find(|&eu| {
                eu1::uv_trim_curve(&b, eu)
                    .unwrap()
                    .0
                    .is_some_and(|c| matches!(c.kind(), CurveKind::BSpline(_)))
            })
            .unwrap();
        let (Some(trim_curve), Some(owner_eu)) = eu1::uv_trim_curve(&b, target_eu).unwrap() else {
            panic!("missing owner edgeuse for uv trim curve");
        };
        let shifted = match trim_curve.kind() {
            CurveKind::BSpline(bs) => {
                let mut nurb = bs.nurb_ref().unwrap().clone();
                let cpts = nurb.cpts_mut();
                let first = cpts[0];
                let w = if first.w == crate::nurbs::math::NOW {
                    1.0
                } else {
                    first.w
                };
                cpts[0].y += 2.5e-4 * w;
                Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
                    nurb, 2, false,
                ))
            }
            other => panic!("expected BSpline trim curve, got {other:?}"),
        };
        eu1::set_uv_trim_curve(
            &mut b,
            owner_eu,
            eu1::UvTrimCurveArg::New(Box::new(shifted)),
            0.0,
            true,
            None,
        )
        .unwrap();

        let before = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(!before.is_valid(), "expected trim gap failure before heal");

        let healed = heal_bad_gaps(&k, &mut b, 0.2).unwrap();
        assert!(
            !healed.grown_vertices.is_empty(),
            "vertex tolerance should grow to cover the V-dir UV trim endpoint gap: {healed:?}"
        );

        let after = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(
            after.is_valid(),
            "expected valid brep after healing V-dir trim endpoint gap, failed: {:?}",
            after
                .reports
                .reports()
                .iter()
                .chain(after.pointer_reports.reports().iter())
                .filter(|r| !r.ok)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn heals_displaced_vertex_near_thin_cylindrical_strip() {
        let mut k = Kernel::default();
        let box_brep =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        // Thin cylindrical strip (height 0.017 mm, radius 1.6 mm, 280 deg arc) sitting 0.021 mm
        // from the box corner at (0, 0, 0).
        let cyl = crate::primitive::api_primitives::create_partial_cylinder(
            &mut k,
            Point3::new(-1.621, 0.0, 0.0),
            1.6,
            0.017,
            0.0,
            280.0,
        )
        .unwrap();
        let mut b =
            crate::boolean::api_brep::combine_disjoint_breps(&mut k, vec![box_brep, cyl]).unwrap();

        // Raise body/edge/vertex tolerances to 5e-3 mm and displace (0,0,0) by 4.5e-3 mm away from
        // the cylinder so its worst vertex gap exceeds cur_tol/2 while the cylinder sits > 0.02 mm
        // away (clear of both cur_tol and any grown ball).
        b.set_tolerance(5.0e-3);
        for &f in &b.face_list().to_vec() {
            b.face_mut(f).unwrap().tolerance = 5.0e-3;
        }
        for &e in &b.edge_list().to_vec() {
            b.edge_mut(e).unwrap().tolerance = 5.0e-3;
        }
        for &v in &b.vertex_list().to_vec() {
            b.vertex_mut(v).unwrap().tolerance = 5.0e-3;
        }
        let v_corner = b
            .vertex_list()
            .iter()
            .copied()
            .find(|&v| b.vertex(v).unwrap().point.distance(Point3::ZERO) < 1e-9)
            .unwrap();
        b.vertex_mut(v_corner).unwrap().point = Point3::new(4.5e-3, 0.0, 0.0);
        // Reset vertex gap caches so check_brep sees the displaced vertex.
        reset_vertex_gap_caches(&mut b, v_corner).unwrap();

        let before = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(!before.is_valid(), "expected Bad Gap failures before heal");

        let healed = heal_bad_gaps(&k, &mut b, 0.2).unwrap();
        assert!(
            healed.refused_vertices.is_empty(),
            "thin cylindrical strip at 0.021 mm must prove clear instead of BallReachesOtherTopology: {:?}",
            healed.refused_vertices
        );
        assert!(!healed.moved_vertices.is_empty());

        let after = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(
            after.is_valid(),
            "expected valid brep after healing vertex near thin cylindrical strip, failed: {:?}",
            after
                .reports
                .reports()
                .iter()
                .chain(after.pointer_reports.reports().iter())
                .filter(|r| !r.ok)
                .collect::<Vec<_>>()
        );
    }
}
