//! Certified repair of `SmSurface::Test #5 Bad Surf Pole Approximation` defects:
//!
//! 1. **Near-singular spline boundaries (`SurfaceKind::BSpline`)**: when a natural boundary side
//!    (`SS_UMIN`, `SS_UMAX`, `SS_VMIN`, `SS_VMAX`) is flagged `approx_singular` without being
//!    `singular`, clamps the end knot if needed, collapses that boundary row or column to a single
//!    exact pole point (preferring an incident face vertex when within the certified deviation
//!    limit, else the centroid or bounding-box midpoint), keeping every control-point weight
//!    unchanged so the surface moves by at most the largest control-point displacement (proved by
//!    convexity of the rational basis over positive weights).
//! 2. **Narrow open analytic domains (`SurfaceKind::Plane`, `SurfaceKind::Cone` cylinder)**: when
//!    an unbounded parameter range (`Plane` U/V, cylinder V) or non-full periodic arc (cylinder U)
//!    is narrower than the surface's approximation tolerance, widens the analytic UV domain
//!    without moving the underlying surface or raising any tolerance.
//!
//! Every edit runs inside `Brep::with_rollback_untouched`: edge/vertex face-gap bounds are
//! certified via [`curve_face_gap_bound`] and [`point_face_gap_bound`], UV trims are preserved
//! or rebuilt when required, any edge or vertex tolerance growth is refused, and any regression in
//! `check_brep_local` rolls the face back cleanly.

use std::collections::BTreeMap;

use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::AttributeStore;
use crate::geom::extent2d::{Extent2d, SS_NONE, SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
use crate::geom::tol::{approx_tol3d, approx_tol_3d, SmallTopoType, ZONE_TOL_3D};
use crate::geom::vector2d::Point2;
use crate::heal::bad_gaps::curve_as_bspline;
use crate::heal::stitch::bounds;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_curve::ControlPointForm;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::iges::clamp_surface;
use crate::nurbs::math::{gamma, NOW};
use crate::query::curve_surface_gap::{
    curve_face_gap_bound, line_evaluation_slack, point_face_gap_bound,
};
use crate::query::face::p2::face_vertices;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1;
use crate::topology::brep::p3::{collapse_two_edge_face_pair, TwoEdgeLoopArea};
use crate::topology::brep::validation::{check_brep_local, BrepCheck, CheckLevel};
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
use crate::topology::face::{p1 as face1, p2 as face2, p3 as face3, p4 as face4};
use crate::topology::loopuse as lu1;
use crate::topology::topology::NotifyRecords;
use crate::topology::{vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, NamingScheme, VertexId};

const OP: &str = "heal::surface_poles";

/// Minimum 3D span for widened non-singular analytic domains (`Plane`, `Cylinder`).
const MIN_OPEN_SPAN_3D: f64 = 1.0e-3;

/// A spline surface boundary side collapsed cleanly to an exact pole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplinePoleCollapse {
    /// Face whose surface was tightened.
    pub face: FaceId,
    /// Boundary side bit (`SS_UMIN`, `SS_VMIN`, `SS_UMAX`, or `SS_VMAX`).
    pub side: u32,
    /// Exact pole point placed on the boundary row/column.
    pub pole: Point3,
    /// Certified upper bound on surface deviation `|S_new - S_old|`, mm.
    pub deviation: f64,
}

/// An unbounded analytic surface domain widened to eliminate `SmSurface::Test #5` without
/// changing the surface geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DomainWiden {
    /// Face whose surface domain was widened.
    pub face: FaceId,
    /// Analytic UV domain before repair.
    pub old_domain: Extent2d,
    /// Analytic UV domain after repair.
    pub new_domain: Extent2d,
}

/// A thin two-edge face failing `SmSurface::Test #5` whose edges are certified coincident and
/// collapsed into one shared edge without growing any tolerance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliverFaceCollapse {
    /// Face removed by the collapse.
    pub face: FaceId,
    /// Edge kept after the collapse.
    pub kept_edge: EdgeId,
    /// Certified upper bound on the distance between the two collapsed edges, mm.
    pub deviation: f64,
}

/// Why a face failing `SmSurface::Test #5` was left unchanged.
#[derive(Debug, Clone, PartialEq)]
pub enum PoleRefusal {
    /// Surface is closed in the direction of the near-singular boundary.
    ClosedDirection,
    /// Boundary knots could not be clamped cleanly.
    UnclampedBoundary,
    /// Collapsing the side would leave a degenerate or uniformly thin surface.
    DegenerateSurface,
    /// Rational spline surface has a non-positive or non-finite weight.
    NonPositiveWeight,
    /// Certified surface deviation exceeds the allowed limit.
    ExceedsDeviation {
        /// Certified surface deviation bound, mm.
        deviation: f64,
        /// Allowed deviation limit, mm.
        limit: f64,
    },
    /// An incident edge's curve fails the certified gap bound or worsens on the modified surface.
    EdgeOffFace(EdgeId, Option<f64>),
    /// An incident vertex fails the certified gap bound or worsens on the modified surface.
    VertexOffFace(VertexId, Option<f64>),
    /// Rebuilding UV trim curves failed or would grow an edge/vertex tolerance.
    TrimRebuildFailed,
    /// Local validity checks regressed or failed to clear `SmSurface::Test #5`.
    WorsenedValidation,
    /// Surface kind does not support certified pole tightening or domain widening.
    UnsupportedSurface,
}

/// Summary of `SmSurface::Test #5` repairs attempted on a `Brep`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SurfacePolesHealed {
    /// Spline boundary sides tightened to exact poles.
    pub collapsed_poles: Vec<SplinePoleCollapse>,
    /// Analytic face domains widened without changing geometry.
    pub widened_domains: Vec<DomainWiden>,
    /// Thin two-edge faces collapsed onto one shared edge when tightening would leave a degenerate surface.
    pub collapsed_slivers: Vec<SliverFaceCollapse>,
    /// Faces failing `SmSurface::Test #5` that could not be repaired safely.
    pub refused_faces: Vec<(FaceId, PoleRefusal)>,
}

fn approx_tol_for_face(k: &Kernel, surface: &Surface, face_tol: f64) -> f64 {
    if surface.face_zone_tol_3d().ok().flatten().is_some() {
        return approx_tol3d(k, 0.5 * face_tol);
    }
    if face_tol.is_finite() && face_tol > 0.0 {
        approx_tol3d(k, 0.5 * face_tol)
    } else {
        approx_tol_3d(k, SmallTopoType::NormalSize)
    }
}

fn bad_pole_sides(k: &Kernel, surface: &Surface) -> Result<u32> {
    let sing = surface.get_singularities(k, false, false)?;
    Ok(sing.approx_singular & !sing.singular)
}

fn point_ivl_dist_bound(a: [Ivl; 3], b: [Ivl; 3]) -> Option<f64> {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    let sq = dx * dx + dy * dy + dz * dz;
    let hi = sq.hi;
    if !hi.is_finite() || hi < 0.0 {
        return None;
    }
    let root = Ivl::from(hi).sqrt().hi;
    root.is_finite().then_some(root)
}

fn euclidean_ivl(x: f64, y: f64, z: f64, w: f64) -> Option<[Ivl; 3]> {
    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
        return None;
    }
    if w == NOW || w == 1.0 {
        return Some([Ivl::from(x), Ivl::from(y), Ivl::from(z)]);
    }
    if !(w.is_finite() && w > 0.0) {
        return None;
    }
    let iw = Ivl::from(w);
    let px = Ivl::from(x) / iw;
    let py = Ivl::from(y) / iw;
    let pz = Ivl::from(z) / iw;
    if !(px.lo.is_finite()
        && px.hi.is_finite()
        && py.lo.is_finite()
        && py.hi.is_finite()
        && pz.lo.is_finite()
        && pz.hi.is_finite())
    {
        return None;
    }
    Some([px, py, pz])
}

fn max_dist_bound(pole: Point3, line: &[[f64; 4]], is_rational: bool) -> Option<f64> {
    if !(pole.x.is_finite() && pole.y.is_finite() && pole.z.is_finite()) || line.is_empty() {
        return None;
    }
    let p_ivl = [Ivl::from(pole.x), Ivl::from(pole.y), Ivl::from(pole.z)];
    let mut worst = 0.0_f64;
    for &[x, y, z, w] in line {
        let q_ivl = euclidean_ivl(x, y, z, w)?;
        let d = point_ivl_dist_bound(p_ivl, q_ivl)?;
        // Account for writing `pole * w` and reading back `fl(pole * w) / w` on rational nets.
        let slack = if is_rational && w != 1.0 {
            let mag = (pole.x.abs().max(pole.y.abs()).max(pole.z.abs())).max(1.0);
            gamma(4) * mag
        } else {
            0.0
        };
        let total = (Ivl::from(d) + Ivl::from(slack)).hi;
        if !total.is_finite() {
            return None;
        }
        worst = worst.max(total);
    }
    Some(worst)
}

fn line_points_euclidean(line: &[[f64; 4]]) -> Option<Vec<Point3>> {
    let mut out = Vec::new();
    for &[x, y, z, w] in line {
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return None;
        }
        let inv = if w == NOW || w == 1.0 {
            1.0
        } else if w.is_finite() && w > 0.0 {
            1.0 / w
        } else {
            return None;
        };
        let p = Point3::new(x * inv, y * inv, z * inv);
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return None;
        }
        out.push(p);
    }
    Some(out)
}

fn line_spread(pts: &[Point3]) -> f64 {
    let Some((&first, rest)) = pts.split_first() else {
        return 0.0;
    };
    let mut sum = first;
    for &p in rest {
        sum = Point3::new(sum.x + p.x, sum.y + p.y, sum.z + p.z);
    }
    let n = pts.len() as f64;
    let c = Point3::new(sum.x / n, sum.y / n, sum.z / n);
    pts.iter().map(|p| p.distance(c)).fold(0.0, f64::max)
}

fn pick_pole_point(
    line: &[[f64; 4]],
    vertices: &[Point3],
    limit: f64,
    is_rational: bool,
) -> Option<(Point3, f64)> {
    let pts = line_points_euclidean(line)?;
    let (&first, rest) = pts.split_first()?;
    let (mut lo, mut hi) = (first, first);
    let mut sum = first;
    for &p in rest {
        lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        sum = Point3::new(sum.x + p.x, sum.y + p.y, sum.z + p.z);
    }
    let n = pts.len() as f64;
    let centroid = Point3::new(sum.x / n, sum.y / n, sum.z / n);
    let bbox_mid = Point3::new(
        0.5 * (lo.x + hi.x),
        0.5 * (lo.y + hi.y),
        0.5 * (lo.z + hi.z),
    );

    // Prefer an incident vertex when collapsing to it stays within `limit`.
    let mut best_vertex: Option<(Point3, f64)> = None;
    for &v in vertices {
        if let Some(d) = max_dist_bound(v, line, is_rational) {
            if d <= limit && best_vertex.is_none_or(|(_, prev)| d < prev) {
                best_vertex = Some((v, d));
            }
        }
    }
    if let Some(found) = best_vertex {
        return Some(found);
    }

    let d_cent = max_dist_bound(centroid, line, is_rational);
    let d_mid = max_dist_bound(bbox_mid, line, is_rational);
    match (d_cent, d_mid) {
        (Some(dc), Some(dm)) => Some(if dm < dc {
            (bbox_mid, dm)
        } else {
            (centroid, dc)
        }),
        (Some(dc), None) => Some((centroid, dc)),
        (None, Some(dm)) => Some((bbox_mid, dm)),
        (None, None) => None,
    }
}

fn is_clamped_end(bs: &BSplineSurface, dir: SurfParamType, is_max: bool) -> Result<bool> {
    let deg = bs.degree(dir);
    let (_, mults) = bs.knots(dir, None)?;
    let mult = if is_max { mults.last() } else { mults.first() };
    Ok(mult.is_some_and(|&m| m > deg))
}

fn clamp_bspline_if_needed(bs: &BSplineSurface) -> Result<Option<BSplineSurface>> {
    let need = !is_clamped_end(bs, SurfParamType::U, false)?
        || !is_clamped_end(bs, SurfParamType::U, true)?
        || !is_clamped_end(bs, SurfParamType::V, false)?
        || !is_clamped_end(bs, SurfParamType::V, true)?;
    if !need {
        return Ok(Some(bs.clone()));
    }
    let dom = bs.natural_uv_domain();
    let Some(nurb_ref) = bs.gw_nurb() else {
        return Ok(None);
    };
    let mut nurb = nurb_ref.clone();
    if clamp_surface(
        &mut nurb,
        [dom.u_min(), dom.u_max()],
        [dom.v_min(), dom.v_max()],
    )
    .is_err()
    {
        return Ok(None);
    }
    Ok(Some(BSplineSurface::from_nurb(nurb, false)))
}

fn snapshot_face_tolerances(
    b: &Brep,
    f: FaceId,
) -> Result<(BTreeMap<EdgeId, f64>, BTreeMap<VertexId, f64>)> {
    let mut edges = BTreeMap::new();
    let mut verts = BTreeMap::new();
    for e in face4::edges(b, f, None, false, None)? {
        edges.insert(e, b.edge(e)?.tolerance);
    }
    for v in face_vertices(b, f, false, None)? {
        verts.insert(v, b.vertex(v)?.tolerance);
    }
    Ok((edges, verts))
}

fn tolerances_grew(
    b: &Brep,
    old_edges: &BTreeMap<EdgeId, f64>,
    old_verts: &BTreeMap<VertexId, f64>,
) -> Result<bool> {
    for (&e, &old) in old_edges {
        let now = b.edge(e)?.tolerance;
        if !now.is_finite() || now > old {
            return Ok(true);
        }
    }
    for (&v, &old) in old_verts {
        let now = b.vertex(v)?.tolerance;
        if !now.is_finite() || now > old {
            return Ok(true);
        }
    }
    Ok(false)
}

fn edge_gap_bound_on_face(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    floor: f64,
) -> Result<Option<f64>> {
    let ed = b.edge(e)?;
    let Some(curve) = ed.curve.as_ref() else {
        return Ok(None);
    };
    let Some(bs) = curve_as_bspline(k, curve)? else {
        return Ok(None);
    };
    let line_slack = match curve.kind() {
        CurveKind::Line(l) => match line_evaluation_slack(l, false) {
            Some(s) if s.is_finite() && s >= 0.0 => s,
            _ => return Ok(None),
        },
        _ => 0.0,
    };
    let ivl = ed.interval;
    let range = [ivl.min(), ivl.max()];
    if !(range[0].is_finite() && range[1].is_finite() && range[0] < range[1]) {
        return Ok(None);
    }
    let Some(bound) = curve_face_gap_bound(k, b, f, bs.as_ref(), range, floor)? else {
        return Ok(None);
    };
    if !bound.is_finite() {
        return Ok(None);
    }
    let total = if line_slack > 0.0 {
        (Ivl::from(bound) + Ivl::from(line_slack)).hi
    } else {
        bound
    };
    Ok(total.is_finite().then_some(total))
}

#[derive(Default)]
struct FaceGapSnapshot {
    edge_bounds: BTreeMap<EdgeId, Option<f64>>,
    edge_sampled: BTreeMap<EdgeId, f64>,
    vertex_bounds: BTreeMap<VertexId, Option<f64>>,
}

fn collect_face_gaps(k: &Kernel, b: &mut Brep, f: FaceId, floor: f64) -> Result<FaceGapSnapshot> {
    let mut snap = FaceGapSnapshot::default();
    let edges = face4::edges(b, f, None, false, None)?;
    for e in edges {
        let bound = edge_gap_bound_on_face(k, b, f, e, floor)?;
        snap.edge_bounds.insert(e, bound);
        let mut worst_s = 0.0_f64;
        for eu in edge::edgeuses(b, e, None, None)? {
            if eu1::face(b, eu)? == Some(f) {
                if let Some(g) = eu1::max_edge_face_gap(k, b, eu, true)? {
                    if g.gap_3d.is_finite() {
                        worst_s = worst_s.max(g.gap_3d);
                    }
                }
            }
        }
        snap.edge_sampled.insert(e, worst_s);
    }
    for v in face_vertices(b, f, false, None)? {
        let v_pt = b.vertex(v)?.point;
        let mut worst_v: Option<f64> = None;
        for vu in vertex::vertexuses(b, v)? {
            let Some(eu) = vertexuse::edgeuse(b, vu)? else {
                continue;
            };
            if eu1::face(b, eu)? != Some(f) {
                continue;
            }
            if let Some(g) = vertexuse::vertex_face_gap(k, b, vu, true)? {
                if g.face_uv != Point2::UNDEF && g.face_uv.x.is_finite() && g.face_uv.y.is_finite()
                {
                    if let Some(bound) = point_face_gap_bound(k, b, f, v_pt, g.face_uv)? {
                        if bound.is_finite() {
                            worst_v = Some(worst_v.map_or(bound, |w| w.max(bound)));
                        }
                    }
                }
            }
        }
        snap.vertex_bounds.insert(v, worst_v);
    }
    Ok(snap)
}

fn verify_face_gaps_after(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    floor: f64,
    before: &FaceGapSnapshot,
) -> Result<std::result::Result<(), PoleRefusal>> {
    for (&e, &old_bound) in &before.edge_bounds {
        let edge_tol = b.edge(e)?.tolerance;
        let new_bound = edge_gap_bound_on_face(k, b, f, e, floor)?;
        match (old_bound, new_bound) {
            (Some(old_g), Some(new_g)) => {
                let limit = (0.5 * edge_tol).max(old_g);
                if new_g > limit {
                    return Ok(Err(PoleRefusal::EdgeOffFace(e, Some(new_g))));
                }
            }
            // the edge's gap to the edited surface has no enclosure: a sample below the limit
            // proves nothing, so the edit is refused
            (_, None) => {
                return Ok(Err(PoleRefusal::EdgeOffFace(e, None)));
            }
            (None, Some(new_g)) => {
                let old_s = before.edge_sampled.get(&e).copied().unwrap_or(0.0);
                let limit = (0.5 * edge_tol).max(old_s);
                if new_g > limit {
                    return Ok(Err(PoleRefusal::EdgeOffFace(e, Some(new_g))));
                }
            }
        }
    }
    for (&v, &old_bound) in &before.vertex_bounds {
        let v_tol = b.vertex(v)?.tolerance;
        let v_pt = b.vertex(v)?.point;
        for vu in vertex::vertexuses(b, v)? {
            let Some(eu) = vertexuse::edgeuse(b, vu)? else {
                continue;
            };
            if eu1::face(b, eu)? != Some(f) {
                continue;
            }
            if let Some(g) = vertexuse::vertex_face_gap(k, b, vu, true)? {
                let bound = if g.face_uv != Point2::UNDEF
                    && g.face_uv.x.is_finite()
                    && g.face_uv.y.is_finite()
                {
                    point_face_gap_bound(k, b, f, v_pt, g.face_uv)?
                } else {
                    None
                };
                match (old_bound, bound) {
                    (Some(old_g), Some(new_g)) => {
                        if new_g > (0.5 * v_tol).max(old_g) {
                            return Ok(Err(PoleRefusal::VertexOffFace(v, Some(new_g))));
                        }
                    }
                    (Some(_), None) => {
                        return Ok(Err(PoleRefusal::VertexOffFace(v, None)));
                    }
                    (None, Some(new_g)) => {
                        if new_g > 0.5 * v_tol {
                            return Ok(Err(PoleRefusal::VertexOffFace(v, Some(new_g))));
                        }
                    }
                    (None, None) => {
                        if g.gap_3d.is_finite() && g.gap_3d > 0.5 * v_tol {
                            return Ok(Err(PoleRefusal::VertexOffFace(v, Some(g.gap_3d))));
                        }
                    }
                }
            }
        }
    }
    Ok(Ok(()))
}

fn local_check_faces(k: &mut Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<Option<BrepCheck>> {
    if b.naming() == NamingScheme::Unknown {
        return Ok(None);
    }
    let mut live_faces = Vec::new();
    let mut edges = Vec::new();
    for &f in faces {
        if b.face(f).is_err() {
            continue;
        }
        live_faces.push(f);
        for e in face4::edges(b, f, None, false, None)? {
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
    }
    let was = b.validate_only();
    b.set_validate_only(true);
    let chk = check_brep_local(k, b, CheckLevel::Level2, &live_faces, &edges);
    b.set_validate_only(was);
    Ok(Some(chk?))
}

fn local_check(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<Option<BrepCheck>> {
    local_check_faces(k, b, &[f])
}

fn local_improved(before: Option<&BrepCheck>, after: Option<&BrepCheck>) -> bool {
    match (before, after) {
        (Some(b), Some(a)) => {
            a.failures_beyond(b).is_empty() && a.failure_count() < b.failure_count()
        }
        _ => true,
    }
}

fn face_owner_ref(b: &Brep, f: FaceId) -> Result<crate::geom::object::ObjectRef> {
    if let Some(owner) = b.face(f)?.surface.as_ref().and_then(Surface::owner) {
        return Ok(owner);
    }
    Ok(b.owner_identity(EntityRef::Face(f)))
}

fn snapshot_face_trims(b: &Brep, f: FaceId) -> Result<Vec<(EdgeuseId, Curve)>> {
    let mut saved = Vec::new();
    for eu in face4::upward_edgeuses(b, f, false, None)? {
        if let Some(trim) = b.edgeuse(eu)?.uv_trim_curve.as_ref() {
            saved.push((eu, trim.clone_for_evaluation()?));
        }
    }
    Ok(saved)
}

fn restore_face_trims(b: &mut Brep, saved: &[(EdgeuseId, Curve)]) -> Result<()> {
    for (eu, trim) in saved {
        eu1::set_uv_trim_curve(
            b,
            *eu,
            eu1::UvTrimCurveArg::New(Box::new(trim.clone_for_evaluation()?)),
            0.0,
            true,
            None,
        )?;
    }
    Ok(())
}

fn rebuild_face_trims_preserving_tols(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    old_edges: &BTreeMap<EdgeId, f64>,
    old_verts: &BTreeMap<VertexId, f64>,
) -> Result<bool> {
    face1::remove_uv_trim_curves(b, f)?;
    match face3::create_uv_trim_curves(k, b, f, false, None) {
        // a stop is the caller's, never a failed trim
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(false),
        Ok(_) => {}
    }
    if tolerances_grew(b, old_edges, old_verts)? {
        return Ok(false);
    }
    Ok(true)
}

fn try_heal_bspline_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    bs: &BSplineSurface,
    bad_sides: u32,
    face_tol: f64,
    approx_tol: f64,
    max_dev: f64,
) -> Result<std::result::Result<Vec<SplinePoleCollapse>, PoleRefusal>> {
    let Some(mut candidate) = clamp_bspline_if_needed(bs)? else {
        return Ok(Err(PoleRefusal::UnclampedBoundary));
    };
    let domain = candidate.natural_uv_domain();
    let surf_tmp = Surface::from(candidate.clone());
    for (dir, mask) in [
        (SurfParamType::U, SS_UMIN | SS_UMAX),
        (SurfParamType::V, SS_VMIN | SS_VMAX),
    ] {
        if (bad_sides & mask) != 0
            && surf_tmp
                .is_closed(k, &domain, dir, Some(face_tol), false)?
                .0
        {
            return Ok(Err(PoleRefusal::ClosedDirection));
        }
    }

    let vertices: Vec<Point3> = {
        let mut pts = Vec::new();
        for v in face_vertices(b, f, false, None)? {
            pts.push(b.vertex(v)?.point);
        }
        pts
    };

    let limit = max_dev.min(face_tol.max(2.0 * approx_tol));
    let mut planned = Vec::new();

    for (side, dir, is_max) in [
        (SS_UMIN, SurfParamType::U, false),
        (SS_UMAX, SurfParamType::U, true),
        (SS_VMIN, SurfParamType::V, false),
        (SS_VMAX, SurfParamType::V, true),
    ] {
        if (bad_sides & side) == 0 {
            continue;
        }
        let Some(nurb) = candidate.gw_nurb() else {
            return Ok(Err(PoleRefusal::UnclampedBoundary));
        };
        let nu = nurb.n().saturating_add(1);
        let nv = nurb.m().saturating_add(1);
        if nu < 2 || nv < 2 {
            return Ok(Err(PoleRefusal::DegenerateSurface));
        }
        let mut is_rational = false;
        let (line_count, along_count) = match dir {
            SurfParamType::U => (nu, nv),
            SurfParamType::V => (nv, nu),
            _ => return Ok(Err(PoleRefusal::UnsupportedSurface)),
        };

        let extract_line = |idx: usize| -> Result<Option<Vec<[f64; 4]>>> {
            let mut line = Vec::new();
            for j in 0..along_count {
                let (u_i, v_i) = match dir {
                    SurfParamType::U => (idx, j),
                    SurfParamType::V => (j, idx),
                    _ => return Ok(None),
                };
                let c = nurb.cpt(u_i, v_i)?;
                let w = if c.w == NOW { 1.0 } else { c.w };
                if !(w.is_finite()
                    && w > 0.0
                    && c.x.is_finite()
                    && c.y.is_finite()
                    && c.z.is_finite())
                {
                    return Ok(None);
                }
                line.push([c.x, c.y, c.z, c.w]);
            }
            Ok(Some(line))
        };

        // Ensure the surface is not uniformly collapsed or a thin sliver everywhere.
        let mut max_spread = 0.0_f64;
        for idx in 0..line_count {
            let Some(l) = extract_line(idx)? else {
                return Ok(Err(PoleRefusal::NonPositiveWeight));
            };
            for h in &l {
                if h[3] != NOW {
                    is_rational = true;
                }
            }
            let Some(pts) = line_points_euclidean(&l) else {
                return Ok(Err(PoleRefusal::NonPositiveWeight));
            };
            max_spread = max_spread.max(line_spread(&pts));
        }
        if max_spread <= approx_tol.max(ZONE_TOL_3D) {
            return Ok(Err(PoleRefusal::DegenerateSurface));
        }

        let boundary_idx = if is_max {
            line_count.saturating_sub(1)
        } else {
            0
        };
        let Some(side_line) = extract_line(boundary_idx)? else {
            return Ok(Err(PoleRefusal::NonPositiveWeight));
        };
        let Some((pole, dev)) = pick_pole_point(&side_line, &vertices, limit, is_rational) else {
            return Ok(Err(PoleRefusal::NonPositiveWeight));
        };
        if dev > limit {
            return Ok(Err(PoleRefusal::ExceedsDeviation {
                deviation: dev,
                limit,
            }));
        }

        // the first rational point makes the whole net rational (one scan of the net); the
        // rest are written in the same homogeneous form, without scanning it again
        let mut net_made_rational = false;
        for (j, &[_, _, _, raw_w]) in side_line.iter().enumerate() {
            let (u_i, v_i) = match dir {
                SurfParamType::U => (boundary_idx, j),
                SurfParamType::V => (j, boundary_idx),
                _ => return Ok(Err(PoleRefusal::UnsupportedSurface)),
            };
            if raw_w == NOW {
                candidate.set_control_point(ControlPointForm::NonRational, u_i, v_i, pole, 1.0)?;
            } else if net_made_rational {
                let homogeneous = Point3::new(pole.x * raw_w, pole.y * raw_w, pole.z * raw_w);
                candidate.set_control_point(
                    ControlPointForm::HomogeneousRational,
                    u_i,
                    v_i,
                    homogeneous,
                    raw_w,
                )?;
            } else {
                candidate.set_control_point(
                    ControlPointForm::EuclideanRational,
                    u_i,
                    v_i,
                    pole,
                    raw_w,
                )?;
                net_made_rational = true;
            }
        }
        planned.push(SplinePoleCollapse {
            face: f,
            side,
            pole,
            deviation: dev,
        });
    }

    if planned.is_empty() {
        return Ok(Ok(Vec::new()));
    }

    let old_uv_dom = b.face(f)?.uv_domain;
    let new_nat_dom = candidate.natural_uv_domain();
    let keep_uv_dom = old_uv_dom.is_contained_by(&new_nat_dom, 1e-12);
    let floor = (b.tolerance() * 1.0e-3).max(1.0e-12);
    let owner = face_owner_ref(b, f)?;
    let (old_edges, old_verts) = snapshot_face_tolerances(b, f)?;
    let saved_trims = snapshot_face_trims(b, f)?;
    let before_gaps = collect_face_gaps(k, b, f, floor)?;
    let before_local = local_check(k, b, f)?;

    let mut result: std::result::Result<(), PoleRefusal> = Ok(());
    b.with_rollback_untouched(
        |probe| {
            let new_surface = Surface::from(candidate);
            face1::set_surface(k, probe, f, owner, new_surface, true)?;
            if keep_uv_dom {
                face2::set_uv_domain(probe, f, &old_uv_dom)?;
                if !saved_trims.is_empty() {
                    restore_face_trims(probe, &saved_trims)?;
                }
            } else if !saved_trims.is_empty()
                && !rebuild_face_trims_preserving_tols(k, probe, f, &old_edges, &old_verts)?
            {
                result = Err(PoleRefusal::TrimRebuildFailed);
                return Ok(false);
            }
            if tolerances_grew(probe, &old_edges, &old_verts)? {
                result = Err(PoleRefusal::TrimRebuildFailed);
                return Ok(false);
            }
            let now_bad = match probe.face(f)?.surface.as_ref() {
                Some(s) => bad_pole_sides(k, s)?,
                None => return Ok(false),
            };
            if now_bad != 0 {
                result = Err(PoleRefusal::WorsenedValidation);
                return Ok(false);
            }
            if let Err(why) = verify_face_gaps_after(k, probe, f, floor, &before_gaps)? {
                result = Err(why);
                return Ok(false);
            }
            let after_local = local_check(k, probe, f)?;
            if !local_improved(before_local.as_ref(), after_local.as_ref()) {
                if !rebuild_face_trims_preserving_tols(k, probe, f, &old_edges, &old_verts)? {
                    result = Err(PoleRefusal::TrimRebuildFailed);
                    return Ok(false);
                }
                if let Err(why) = verify_face_gaps_after(k, probe, f, floor, &before_gaps)? {
                    result = Err(why);
                    return Ok(false);
                }
                let retried_local = local_check(k, probe, f)?;
                if !local_improved(before_local.as_ref(), retried_local.as_ref()) {
                    result = Err(PoleRefusal::WorsenedValidation);
                    return Ok(false);
                }
            }
            Ok(true)
        },
        |r| matches!(r, Ok(true)),
    )?;

    match result {
        Ok(()) => Ok(Ok(planned)),
        Err(why) => Ok(Err(why)),
    }
}

fn widen_interval(lo: f64, hi: f64, scale: f64, target_3d: f64) -> (f64, f64) {
    let span_3d = (hi - lo) * scale;
    if span_3d >= target_3d {
        return (lo, hi);
    }
    let half = 0.5 * (target_3d / scale);
    let mid = 0.5 * (lo + hi);
    (lo.min(mid - half), hi.max(mid + half))
}

fn try_widen_plane_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    face_tol: f64,
    approx_tol: f64,
) -> Result<std::result::Result<DomainWiden, PoleRefusal>> {
    let old_surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "face without surface"))?;
    let SurfaceKind::Plane(plane) = old_surface.kind() else {
        return Ok(Err(PoleRefusal::UnsupportedSurface));
    };
    let scale = plane.uv_scale();
    let (su, sv) = (scale.x.abs(), scale.y.abs());
    if !(su.is_finite() && su > 0.0 && sv.is_finite() && sv > 0.0) {
        return Ok(Err(PoleRefusal::UnsupportedSurface));
    }
    let old_dom = plane.step_uv_domain();
    let face_dom = b.face(f)?.uv_domain;
    let u_lo = old_dom.u_min().min(face_dom.u_min());
    let u_hi = old_dom.u_max().max(face_dom.u_max());
    let v_lo = old_dom.v_min().min(face_dom.v_min());
    let v_hi = old_dom.v_max().max(face_dom.v_max());

    let target_3d = (4.0 * face_tol).max(2.0 * approx_tol).max(MIN_OPEN_SPAN_3D);
    let (nu0, nu1) = widen_interval(u_lo, u_hi, su, target_3d);
    let (nv0, nv1) = widen_interval(v_lo, v_hi, sv, target_3d);
    let new_dom = Extent2d::from_bounds(nu0, nv0, nu1, nv1);

    let mut new_plane = plane.clone();
    new_plane.adjust_step_uv_domain(&new_dom)?;
    let owner = face_owner_ref(b, f)?;
    let (old_edges, old_verts) = snapshot_face_tolerances(b, f)?;
    let saved_trims = snapshot_face_trims(b, f)?;
    let before_local = local_check(k, b, f)?;

    let mut result: std::result::Result<(), PoleRefusal> = Ok(());
    b.with_rollback_untouched(
        |probe| {
            face1::set_surface(k, probe, f, owner, Surface::from(new_plane), true)?;
            face2::set_uv_domain(probe, f, &new_dom)?;
            if !saved_trims.is_empty() {
                restore_face_trims(probe, &saved_trims)?;
            }
            if tolerances_grew(probe, &old_edges, &old_verts)? {
                result = Err(PoleRefusal::TrimRebuildFailed);
                return Ok(false);
            }
            let now_bad = match probe.face(f)?.surface.as_ref() {
                Some(s) => bad_pole_sides(k, s)?,
                None => return Ok(false),
            };
            if now_bad != 0 {
                result = Err(PoleRefusal::WorsenedValidation);
                return Ok(false);
            }
            let after_local = local_check(k, probe, f)?;
            if !local_improved(before_local.as_ref(), after_local.as_ref()) {
                result = Err(PoleRefusal::WorsenedValidation);
                return Ok(false);
            }
            Ok(true)
        },
        |r| matches!(r, Ok(true)),
    )?;

    match result {
        Ok(()) => Ok(Ok(DomainWiden {
            face: f,
            old_domain: old_dom,
            new_domain: new_dom,
        })),
        Err(why) => Ok(Err(why)),
    }
}

fn try_widen_cylinder_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    face_tol: f64,
    approx_tol: f64,
) -> Result<std::result::Result<DomainWiden, PoleRefusal>> {
    let old_surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "face without surface"))?;
    let SurfaceKind::Cone(cone) = old_surface.kind() else {
        return Ok(Err(PoleRefusal::UnsupportedSurface));
    };
    if !cone.is_cylinder_class() {
        return Ok(Err(PoleRefusal::UnsupportedSurface));
    }
    let old_dom = cone.rev().step_uv_domain();
    let radius = cone.bot_radius().abs();
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(Err(PoleRefusal::UnsupportedSurface));
    }
    let target_3d = (4.0 * face_tol).max(2.0 * approx_tol).max(MIN_OPEN_SPAN_3D);
    // U is angle in degrees; V is length along the axis.
    let u_span_deg = old_dom.u_interval().length();
    let target_u_deg = (target_3d / radius).to_degrees().min(360.0);
    let (nu0, nu1) = if u_span_deg < target_u_deg {
        let mid = 0.5 * (old_dom.u_min() + old_dom.u_max());
        let lo = (mid - 0.5 * target_u_deg).max(0.0);
        let hi = (lo + target_u_deg).min(360.0);
        let lo = (hi - target_u_deg).max(0.0);
        (old_dom.u_min().min(lo), old_dom.u_max().max(hi))
    } else {
        (old_dom.u_min(), old_dom.u_max())
    };
    let (nv0, nv1) = widen_interval(old_dom.v_min(), old_dom.v_max(), 1.0, target_3d);
    let new_dom = Extent2d::from_bounds(nu0, nv0, nu1, nv1);

    let mut new_cone = cone.as_ref().clone();
    if new_cone.adjust_step_uv_domain(k, &new_dom).is_err() {
        return Ok(Err(PoleRefusal::UnsupportedSurface));
    }

    let floor = (b.tolerance() * 1.0e-3).max(1.0e-12);
    let owner = face_owner_ref(b, f)?;
    let (old_edges, old_verts) = snapshot_face_tolerances(b, f)?;
    let before_gaps = collect_face_gaps(k, b, f, floor)?;
    let before_local = local_check(k, b, f)?;

    let mut result: std::result::Result<(), PoleRefusal> = Ok(());
    b.with_rollback_untouched(
        |probe| {
            face1::set_surface(k, probe, f, owner, Surface::from(new_cone), true)?;
            if !rebuild_face_trims_preserving_tols(k, probe, f, &old_edges, &old_verts)? {
                result = Err(PoleRefusal::TrimRebuildFailed);
                return Ok(false);
            }
            let now_bad = match probe.face(f)?.surface.as_ref() {
                Some(s) => bad_pole_sides(k, s)?,
                None => return Ok(false),
            };
            if now_bad != 0 {
                result = Err(PoleRefusal::WorsenedValidation);
                return Ok(false);
            }
            if let Err(why) = verify_face_gaps_after(k, probe, f, floor, &before_gaps)? {
                result = Err(why);
                return Ok(false);
            }
            let after_local = local_check(k, probe, f)?;
            if !local_improved(before_local.as_ref(), after_local.as_ref()) {
                result = Err(PoleRefusal::WorsenedValidation);
                return Ok(false);
            }
            Ok(true)
        },
        |r| matches!(r, Ok(true)),
    )?;

    match result {
        Ok(()) => Ok(Ok(DomainWiden {
            face: f,
            old_domain: old_dom,
            new_domain: new_dom,
        })),
        Err(why) => Ok(Err(why)),
    }
}

fn other_face_of_edge(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<FaceId>> {
    let uses = &b.edge(e)?.edgeuses;
    if uses.len() != 4 {
        return Ok(None);
    }
    let mut other: Option<FaceId> = None;
    let mut on_f = 0usize;
    let mut on_other = 0usize;
    for &eu in uses {
        let Some(face) = eu1::face(b, eu)? else {
            return Ok(None);
        };
        if face == f {
            on_f += 1;
        } else {
            match other {
                None => {
                    other = Some(face);
                    on_other = 1;
                }
                Some(prev) if prev == face => on_other += 1,
                Some(_) => return Ok(None),
            }
        }
    }
    Ok((on_f == 2 && on_other == 2).then_some(other).flatten())
}

fn snapshot_faces_tolerances(
    b: &Brep,
    faces: &[FaceId],
    skip_edge: EdgeId,
) -> Result<(BTreeMap<EdgeId, f64>, BTreeMap<VertexId, f64>)> {
    let mut edges = BTreeMap::new();
    let mut verts = BTreeMap::new();
    for &f in faces {
        for e in face4::edges(b, f, None, false, None)? {
            if e != skip_edge {
                edges.insert(e, b.edge(e)?.tolerance);
            }
        }
        for v in face_vertices(b, f, false, None)? {
            verts.insert(v, b.vertex(v)?.tolerance);
        }
    }
    Ok((edges, verts))
}

fn remake_other_face_trims(
    k: &Kernel,
    b: &mut Brep,
    keep: EdgeId,
    other_face: FaceId,
) -> Result<()> {
    for eu in edge::edgeuses(b, keep, None, None)? {
        if eu1::face(b, eu)? == Some(other_face) {
            eu1::delete_uv_trim_curve(b, eu)?;
        }
    }
    for eu in edge::edgeuses(b, keep, None, None)? {
        if eu1::face(b, eu)? == Some(other_face) && eu1::uv_trim_curve(b, eu)?.0.is_none() {
            eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
        }
    }
    Ok(())
}

fn collapse_sliver_with_env(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    keep: EdgeId,
    gone: EdgeId,
    reversed: bool,
) -> Result<Option<FaceId>> {
    if reversed {
        edge::reverse_orientation(k, b, gone)?;
    }
    let Some(collapsed_other) =
        collapse_two_edge_face_pair(k, b, env, f, keep, gone, TwoEdgeLoopArea::Skip)?
    else {
        return Ok(None);
    };
    remake_other_face_trims(k, b, keep, collapsed_other)?;
    Ok(Some(collapsed_other))
}

/// Runs `edit` on `b` and `env` as [`Brep::with_rollback_untouched`] runs it on `b`, keeping
/// its changes only where `keep` accepts its result: otherwise `b`, `env`'s records and its
/// attributes are given back as they came (a stop or an error part way included).
fn with_env_rollback<T>(
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    edit: impl FnOnce(&mut Brep, &mut NotifyEnv<'_>) -> Result<T>,
    keep: impl Fn(&Result<T>) -> bool,
) -> Result<T> {
    let (saved_records, saved_attributes) = (env.records.clone(), env.attributes.clone());
    let r = b.with_rollback_untouched(|real| edit(real, env), &keep);
    if !keep(&r) {
        *env.records = saved_records;
        *env.attributes = saved_attributes;
    }
    r
}

fn try_collapse_thin_two_edge_sliver(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    max_dev: f64,
) -> Result<Option<SliverFaceCollapse>> {
    let loops = face2::loops(b, f, false, None)?;
    let [l] = loops[..] else {
        return Ok(None);
    };
    let Some(lu) = b.loop_(l)?.loopuse else {
        return Ok(None);
    };
    let uses = lu1::edgeuses(b, lu, None, None)?;
    let [use1, use2] = uses[..] else {
        return Ok(None);
    };
    let (Some(e1), Some(e2)) = (eu1::edge(b, use1)?, eu1::edge(b, use2)?) else {
        return Ok(None);
    };
    if e1 == e2 {
        return Ok(None);
    }
    let ends1 = edge::start_end_vertices(b, e1)?;
    let ends2 = edge::start_end_vertices(b, e2)?;
    if ends1.0.is_none() || ends1.1.is_none() || ends1.0 == ends1.1 {
        return Ok(None);
    }
    let reversed = if ends1 == ends2 {
        false
    } else if ends1 == (ends2.1, ends2.0) {
        true
    } else {
        return Ok(None);
    };

    let tol1 = edge::tolerance(b, e1)?;
    let tol2 = edge::tolerance(b, e2)?;
    if !(tol1.is_finite() && tol2.is_finite() && tol1 >= 0.0 && tol2 >= 0.0) {
        return Ok(None);
    }
    let pairs: [(EdgeId, EdgeId); 2] = if tol1 >= tol2 {
        [(e1, e2), (e2, e1)]
    } else {
        [(e2, e1), (e1, e2)]
    };

    let floor = (b.tolerance() * 1.0e-3).max(1.0e-12);
    for (keep, gone) in pairs {
        let keep_tol = edge::tolerance(b, keep)?;
        let gone_tol = edge::tolerance(b, gone)?;
        if gone_tol > keep_tol {
            continue;
        }
        let (Some(keep_other), Some(other_face)) = (
            other_face_of_edge(b, keep, f)?,
            other_face_of_edge(b, gone, f)?,
        ) else {
            continue;
        };
        if keep_other == other_face {
            continue;
        }
        let (Some(c_keep), Some(c_gone)) =
            (b.edge(keep)?.curve.as_ref(), b.edge(gone)?.curve.as_ref())
        else {
            continue;
        };
        let (ik, ig) = (edge::interval(b, keep)?, edge::interval(b, gone)?);
        let range_gone = if reversed {
            [ig.max(), ig.min()]
        } else {
            [ig.min(), ig.max()]
        };
        let Ok(dev) = bounds::curves(c_keep, [ik.min(), ik.max()], c_gone, range_gone) else {
            continue;
        };
        if !(dev.is_finite() && dev <= keep_tol.min(max_dev)) {
            continue;
        }
        let Some(bs_keep) = curve_as_bspline(k, c_keep)? else {
            continue;
        };
        let mut gaps_ok = true;
        for gf in [keep_other, other_face] {
            let Some(gap) =
                curve_face_gap_bound(k, b, gf, bs_keep.as_ref(), [ik.min(), ik.max()], floor)?
            else {
                gaps_ok = false;
                break;
            };
            if !(gap.is_finite() && gap <= 0.5 * keep_tol) {
                gaps_ok = false;
                break;
            }
        }
        if !gaps_ok {
            continue;
        }

        let (old_edges, old_verts) =
            snapshot_faces_tolerances(b, &[f, keep_other, other_face], gone)?;
        let before_local = local_check_faces(k, b, &[f, keep_other, other_face])?;
        let mut accepted = false;
        b.with_rollback_untouched(
            |probe| {
                let mut records = NotifyRecords::new();
                let mut attributes = AttributeStore::default();
                let naming = probe.naming();
                let key_of =
                    |entity: EntityRef| crate::topology::scheme_owner_identity(naming, entity);
                let mut scratch_env = NotifyEnv {
                    records: &mut records,
                    attributes: &mut attributes,
                    context: None,
                    key_of: &key_of,
                };
                let collapsed = match collapse_sliver_with_env(
                    k,
                    probe,
                    &mut scratch_env,
                    f,
                    keep,
                    gone,
                    reversed,
                ) {
                    Ok(c) => c,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => return Ok(false),
                };
                if collapsed != Some(other_face) {
                    return Ok(false);
                }
                if tolerances_grew(probe, &old_edges, &old_verts)? {
                    return Ok(false);
                }
                let after_local = local_check_faces(k, probe, &[keep_other, other_face])?;
                if !local_improved(before_local.as_ref(), after_local.as_ref()) {
                    return Ok(false);
                }
                accepted = true;
                Ok(false)
            },
            |_| false,
        )?;
        if accepted {
            // the replay is kept only when it completes as the probe did: a stop or an error
            // part way leaves `b`, its records and its attributes as they came
            let replayed = with_env_rollback(
                b,
                env,
                |real, env| collapse_sliver_with_env(k, real, env, f, keep, gone, reversed),
                |r| matches!(r, Ok(Some(o)) if *o == other_face),
            )?;
            if replayed != Some(other_face) {
                continue;
            }
            return Ok(Some(SliverFaceCollapse {
                face: f,
                kept_edge: keep,
                deviation: dev,
            }));
        }
    }
    Ok(None)
}

/// Repairs `SmSurface::Test #5 Bad Surf Pole Approximation` defects on `b` up to `max_dev`,
/// tightening near-singular spline boundary rows/columns to exact poles within certified surface
/// deviation, widening narrow unbounded analytic domains (`Plane`, `Cylinder`), and collapsing
/// certified coincident two-edge sliver faces when pole tightening would leave a degenerate
/// surface, without growing any tolerance.
///
/// # Errors
///
/// [`SolidError::Cancelled`] when stopped; topology/geometry evaluation errors.
pub fn heal_near_singular_surfaces(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    max_dev: f64,
) -> Result<SurfacePolesHealed> {
    if !(max_dev.is_finite() && max_dev > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "max deviation must be positive and finite",
        ));
    }
    let mut out = SurfacePolesHealed::default();
    let faces = p1::faces(b, None)?;
    for f in faces {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() {
            continue;
        }
        let (bad_sides, face_tol, approx_tol, kind_tag) = {
            let Some(surface) = b.face(f)?.surface.as_ref() else {
                continue;
            };
            let bad_sides = bad_pole_sides(k, surface)?;
            if bad_sides == SS_NONE {
                continue;
            }
            let face_tol = face2::tolerance(b, f)?;
            let approx_tol = approx_tol_for_face(k, surface, face_tol);
            let tag = match surface.kind() {
                SurfaceKind::BSpline(bs) => Some(Ok(bs.clone())),
                SurfaceKind::Plane(_) => Some(Err(true)),
                SurfaceKind::Cone(c) if c.is_cylinder_class() => Some(Err(false)),
                _ => None,
            };
            (bad_sides, face_tol, approx_tol, tag)
        };
        match kind_tag {
            Some(Ok(bs)) => {
                match try_heal_bspline_face(k, b, f, &bs, bad_sides, face_tol, approx_tol, max_dev)?
                {
                    Ok(collapsed) => out.collapsed_poles.extend(collapsed),
                    Err(
                        why @ (PoleRefusal::DegenerateSurface | PoleRefusal::WorsenedValidation),
                    ) => {
                        if let Some(sliver) =
                            try_collapse_thin_two_edge_sliver(k, b, env, f, max_dev)?
                        {
                            out.collapsed_slivers.push(sliver);
                        } else {
                            out.refused_faces.push((f, why));
                        }
                    }
                    Err(why) => out.refused_faces.push((f, why)),
                }
            }
            Some(Err(true)) => match try_widen_plane_face(k, b, f, face_tol, approx_tol)? {
                Ok(widened) => out.widened_domains.extend(std::iter::once(widened)),
                Err(why) => out.refused_faces.push((f, why)),
            },
            Some(Err(false)) => match try_widen_cylinder_face(k, b, f, face_tol, approx_tol)? {
                Ok(widened) => out.widened_domains.extend(std::iter::once(widened)),
                Err(why) => out.refused_faces.push((f, why)),
            },
            None => out.refused_faces.push((f, PoleRefusal::UnsupportedSurface)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::attribute::{Attribute, Behavior, ObjectKey};

    /// #25635 review: an edit that is not kept, a stop part way included, gives back the
    /// caller's attributes and records with the B-rep; a kept one keeps all three.
    #[test]
    fn an_edit_not_kept_gives_back_its_attributes_with_the_brep() {
        let face = ObjectKey(7);
        let mut attributes = AttributeStore::default();
        let h = attributes
            .insert(Attribute::new(9, Behavior::Copy))
            .unwrap();
        attributes.add_attribute(face, h).unwrap();
        let came = attributes.clone();
        let mut records = NotifyRecords::new();
        let mut b = Brep::default();
        let tol = b.tolerance();
        let key_of = |entity: EntityRef| b_key(entity);
        for stop in [true, false] {
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of: &key_of,
            };
            let r = with_env_rollback(
                &mut b,
                &mut env,
                |real, env| {
                    env.attributes.clear_attributes(face)?;
                    real.set_tolerance(2.0 * tol + 1.0);
                    if stop {
                        Err(SolidError::cancelled(OP))
                    } else {
                        Ok(())
                    }
                },
                Result::is_ok,
            );
            if stop {
                assert!(r.unwrap_err().is_cancelled());
                assert_eq!(attributes, came, "the face's attributes are given back");
                assert!(b.tolerance() == tol, "the B-rep is given back");
            } else {
                r.unwrap();
                assert!(
                    attributes.attributes(face).is_empty(),
                    "the kept edit stays"
                );
                assert!(b.tolerance() > tol, "the kept edit stays");
            }
        }
    }

    fn b_key(entity: EntityRef) -> crate::geom::object::ObjectRef {
        crate::topology::scheme_owner_identity(NamingScheme::Unknown, entity)
    }
}
