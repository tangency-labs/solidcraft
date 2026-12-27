//! The B-rep's own checks, its validate-only tolerance pass and the walk over its
//! topology.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `SmTopologyTraverser.cpp`, `SmRegion.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `brep` | `SmBrep::AssertValid` |
//! | `tolerances` | `SmBrep::ValidateAndUpdateTolerances(TRUE, ...)` as `AssertValid` runs it |
//! | `validate_and_update`, [`ToleranceGaps`] | `SmBrep::ValidateAndUpdateTolerances` |
//! | `collect_regions` | `SmTopologyTraverser::CollectRegions` |
//! | `adjacent_regions` | `SmRegion::GetAdjacentRegions` |
//! | `sub_topology` | `SmBrep::AssertSubTopology` with the `SmBrep` branch of `SmTopologyTraverser::GetSubTopology` |
//!
//! Deviations: the validate-only tolerance pass does not compute the bounding box (used
//! only when fixing); `AssertValid` drops its maxima (upstream only prints them in a
//! warning, which is omitted). `pOptMaxEdgeFaceGap` (always 0 upstream, see the pass)
//! and the unused outputs are not returned. Not upstream (WR-679): the update grows a
//! vertex past half its tolerance, not the whole. Edge-use marks are a local set.
//! `CollectRegions`' linear stack and result searches use companion sets (same order).
//! `AssertValid` does not run `ContainsCoincidentTopology`, which is not ported: upstream
//! folds in a result that is always true and leaves its report (test 15) commented out, so
//! the search's own answer never counted (it did edit the body: its queries created the
//! faces' missing UV trim curves and moved the ends of existing ones, which the later tests
//! then saw). It cannot be a validity test: the bodies solidcore builds keep
//! coincident topology on purpose (a pinch where a hole is tangent to a face, solids
//! touching along an edge, a sweep's glued lamina edges). A face's own coincident vertices
//! and edges are its tests 32, 33 and 34.

use std::collections::{BTreeMap, BTreeSet};

use super::super::PointerCheck;
use super::{base, brep_object, class, edge, face, loops, seams, shell, vertex, Cx, Rep, Test};
use crate::curve::curve::CurveKind;
use crate::error::{EntityRef, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol;
use crate::kernel::Kernel;
use crate::math::{Point3, EFF_ZERO, UNDEF_DOUBLE};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::NOW;
use crate::query::brep::BrepQuery;
use crate::surface::plane::Plane;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::{p1, p2, p9};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge as tedge, vertex as tvertex, vertexuse as tvu};
use crate::topology::{Brep, EdgeId, EdgeuseId, RegionId, VertexId, VertexuseId};

const C: i64 = class::BREP;

/// `SmBrep::AssertValid`; without `pointers` its `ValidatePointers` is taken as succeeding
/// with no report (see `check_brep_with_keys`).
pub(super) fn brep(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    walk: bool,
    pointers: bool,
) -> Result<bool> {
    let this = brep_object();

    // Init rtn value, and invoke higher-level checks.
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::sag_object(b, cx)?;
    }

    // Old style checks: ValidatePointers() and ValidateAndUpdateTolerances().
    let (pointer_check, exclusion_failed) = if pointers {
        super::validate_pointers_excluding(
            k,
            b,
            cx.rep.array.as_deref_mut(),
            0,
            walk,
            cx.keys,
            false,
            cx.given,
        )?
    } else {
        (PointerCheck::Passed, false)
    };
    if !pointer_check.is_passed() {
        return Ok(false);
    }
    // Test #82 refused a vertex whose ball reaches other topology: reported above, and the
    // body is not valid (the walk below still runs, so its reports are not cut short).
    rtn &= !exclusion_failed;

    // old style ValidateAndUpdateTolerances check (no updating is done)
    let tolerances_ok = tolerances(k, b, cx)?;

    // new style - remember failures and keep checking
    rtn &= tolerances_ok;

    // Walk the Topology graph checks.
    let regions = p1::regions(b, None)?;
    let shells = p1::shells(k, b, None)?;
    let faces = p1::faces(b, None)?;
    let edges = p1::edges(b, None)?;
    let vertices = p1::vertices(b, None)?;
    let num_regions = regions.len();
    let num_faces = faces.len();
    let num_edges = edges.len();
    let num_vertices = vertices.len();

    // SmBrep and the objects it attaches to need to share common contexts (intrinsic);
    // the infinite region, the face, edge and vertex list heads and the deleted
    // surfaces list
    if b.infinite_region().is_some() {
        rtn &= cx.rep.this_bool(b, C, this, 0, true)?;
    }
    rtn &= cx.rep.this_bool(b, C, this, 1, true)?;
    rtn &= cx.rep.this_bool(b, C, this, 2, true)?;
    rtn &= cx.rep.this_bool(b, C, this, 5, true)?;
    rtn &= cx.rep.this_bool(b, C, this, 6, true)?;

    // Regions must be separated by closed shells, which must be Faceuse shells.
    // So if there's more than one region, we must have faces.
    if num_regions > 1 {
        let ok = !cx.rep.need(0) || num_faces >= 1;
        rtn &= cx.rep.this_bool(b, C, this, 7, ok)?;
    }

    // Check that the infinite region is actually the correct one.
    let query = BrepQuery::of_brep(b);
    let found = crate::error::ignored(p9::find_infinite_region(k, b, &query, None, None))?;
    rtn &= found.is_some();
    let found = found.flatten();
    let ok = !cx.rep.need(0) || found == b.infinite_region();
    rtn &= cx.rep.this_bool(b, C, this, 8, ok)?;

    // The infinite region must be first in the region list.
    let ok = !cx.rep.need(0) || b.infinite_region() == regions.first().copied();
    rtn &= cx.rep.this_bool(b, C, this, 9, ok)?;

    // for Non-empty Breps
    if num_faces > 0 || num_edges > 0 || num_vertices > 0 {
        // Check Region/Shell containment for every region.
        for (ii, &region) in regions.iter().enumerate() {
            let region_shells = b.region(region)?.shells.clone();
            let num_region_shells = region_shells.len();

            // Every region (except the infinite region) should have at least one shell
            let ok = !cx.rep.need(0) || num_region_shells >= 1 || num_regions <= 1;
            rtn &= cx.rep.this_bool(b, C, this, 16, ok)?;
            if num_region_shells < 1 && num_regions > 1 {
                continue;
            }

            // The infinite region has no outer shell. All other regions have one outer
            // shell, and it is first in the list.
            let outer = if ii == 0 {
                None
            } else {
                region_shells.first().copied()
            };

            // All regions other than the infinite region must be surrounded by Faces,
            // so its outer shell must be a closed Faceuse shell.
            if let Some(outer) = outer {
                let ok = !cx.rep.need(0) || b.shell(outer)?.is_faceuse_shell();
                rtn &= cx.rep.this_bool(b, C, this, 10, ok)?;
                let ok = !cx.rep.need(0) || b.shell(outer)?.is_closed(b, outer)?;
                rtn &= cx.rep.this_bool(b, C, this, 11, ok)?;
            }

            // for every inner shell - the infinite region has any number of inner shells
            let first_inner = usize::from(ii != 0);
            for &inner in region_shells.iter().skip(first_inner) {
                // ray casting makes sure that nonInfiniteRegion inner shells are
                // contained by outer shells
                let ok = !cx.rep.need(0)
                    || match outer {
                        None => true,
                        Some(outer) => seams::is_inner_shell_of(k, b, inner, outer)?,
                    };
                rtn &= cx.rep.this_bool(b, C, this, 12, ok)?;
            }
        }
    }

    // If more than one region, then the infinite region must contain at least one
    // shell that's a closed Faceuse shell.
    if num_regions > 1 {
        let mut has_closed_shell = false;
        if let Some(&infinite) = regions.first() {
            for &s in &b.region(infinite)?.shells {
                if !b.shell(s)?.is_faceuse_shell() {
                    continue;
                }
                // Check shell closure.
                if b.shell(s)?.is_closed(b, s)? {
                    has_closed_shell = true;
                    break;
                }
            }
        }
        let ok = !cx.rep.need(0) || has_closed_shell;
        rtn &= cx.rep.this_bool(b, C, this, 17, ok)?;
    }

    // All Regions must be connected to each other, across Faceuses: this Brep's list
    // of Regions against a list collected by a TopologyTraverser crawl (which does not
    // put the given region in the list).
    let mut connected = collect_regions(k, b, b.infinite_region())?;
    connected.push(b.infinite_region());

    // The number of regions found by a topology traversal should be the Brep Region
    // Count
    let ok = !cx.rep.need(0) || connected.len() == num_regions;
    rtn &= cx.rep.this_bool(b, C, this, 18, ok)?;

    // Regions found by topology traversal should be the same as the Brep's region list
    // (FindCommonElements: the connected regions that are brep regions)
    let region_set: BTreeSet<Option<RegionId>> = regions.iter().map(|&r| Some(r)).collect();
    let common = connected.iter().filter(|r| region_set.contains(r)).count();
    let ok = !cx.rep.need(0) || common == num_regions;
    rtn &= cx.rep.this_bool(b, C, this, 19, ok)?;

    // Shell context checks (intrinsic).
    for _ in &shells {
        rtn &= cx.rep.this_bool(b, C, this, 13, true)?;
    }

    // Face context checks (intrinsic).
    for _ in &faces {
        rtn &= cx.rep.this_bool(b, C, this, 14, true)?;
    }

    // warn when Shell Count == Face Count in a multi-face NonManifold model; a warning,
    // so the return value is unchanged
    let mut faceuse_shell_count = 0;
    for &s in &shells {
        if b.shell(s)?.is_faceuse_shell() {
            faceuse_shell_count += 1;
        }
    }
    let ok = !cx.rep.need(0)
        || p2::is_manifold_solid(b)?
        || faces.len() != faceuse_shell_count
        || faces.len() <= 1;
    cx.rep.this_bool(b, C, this, 21, ok)?;

    // when asked - AssertValid for a topology graph traversal
    if walk {
        rtn &= sub_topology(k, b, cx)?;
    }

    // all done
    Ok(rtn)
}

/// `SmBrep::ValidateAndUpdateTolerances(TRUE, ...)` as `AssertValid` runs it: reports
/// (list 2 of `SmBrep`, about each edge use) the vertex/edge and vertex/face gaps at
/// both ends of every face's upward-faceuse edge use that exceed half the vertex
/// tolerance (tests 0-3) and its edge/face gap over the edge tolerance (test 4); an
/// edge use and its mate are checked once. Returns false for an end without vertex
/// (upstream's `SM_ERR`), true otherwise.
fn tolerances(k: &mut Kernel, b: &mut Brep, cx: &mut Cx<'_>) -> Result<bool> {
    let net_gaps = k.memoize_curve_caches.then_some(&mut cx.net_gaps);
    k.with_held_trim_raise(|k| {
        validate_and_update_body(k, b, &mut cx.rep, true, None, None, net_gaps)
    })
    .map(|(ok, _)| ok)
}

/// (not upstream) [`tolerances`] for the uses of `edges` and of no other edge: the same tests,
/// run and reported as the whole pass runs and reports them (each use pair of an edge once, on
/// the faces that use it in the B-rep's face order): its vertex/edge and vertex/face gaps at
/// both ends over half the vertex tolerance (tests 0-3) and its edge/face gap over the edge
/// tolerance (test 4). Validating only: no tolerance grows and no UV trim built on the way
/// raises one. Returns false for an end without vertex, as [`tolerances`].
pub(super) fn edge_tolerances(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    edges: &[EdgeId],
) -> Result<bool> {
    let only: BTreeSet<EdgeId> = edges.iter().copied().collect();
    let net_gaps = k.memoize_curve_caches.then_some(&mut cx.net_gaps);
    k.with_held_trim_raise(|k| {
        validate_and_update_body(k, b, &mut cx.rep, true, None, Some(&only), net_gaps)
    })
    .map(|(ok, _)| ok)
}

/// The outputs of `SmBrep::ValidateAndUpdateTolerances` (see
/// [`validate_and_update_tolerances`](super::validate_and_update_tolerances)).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ToleranceGaps {
    /// `rbTolerancesViolatedOrUpdated`: a gap over its object's tolerance was seen (and,
    /// when updating, possibly fixed).
    pub violated_or_updated: bool,
    /// `rdMaxVertexEdgeGap`: the largest vertex/edge gap (0 without one).
    pub max_vertex_edge_gap: f64,
    /// `rdMaxVertexFaceGap`: the largest vertex/face gap (0 without one).
    pub max_vertex_face_gap: f64,
    /// `pOptMaxVertexEdgeObj`: the vertex use of the largest vertex/edge gap.
    pub max_vertex_edge_use: Option<VertexuseId>,
    /// `pOptMaxVertexFaceObj`: the vertex use of the largest vertex/face gap.
    pub max_vertex_face_use: Option<VertexuseId>,
}

/// `SmBrep::ValidateAndUpdateTolerances(bValidateOnly, ...)` reporting into `rep`: whether
/// it succeeded (false for an end without vertex, upstream's `SM_ERR`) and the outputs. Unless `validate_only`, a vertex with a bad
/// vertex/edge or vertex/face gap (over half its tolerance, WR-679; upstream: over the
/// whole of it) grows to twice its larger gap, and an edge with an edge/face gap over its
/// tolerance grows to twice the gap when the gap is under the B-rep's box diagonal / 800,
/// before the gaps are reported.
pub(super) fn validate_and_update(
    k: &mut Kernel,
    b: &mut Brep,
    rep: &mut Rep<'_>,
    validate_only: bool,
) -> Result<(bool, ToleranceGaps)> {
    // Don't change the brep if we are just validating. Not upstream (#21105): upstream sets
    // `m_bValidateOnly` on the B-rep for the pass and restores it after, so that a UV trim
    // built during the pass raises no tolerance; here the pass's argument holds the raise on
    // the kernel for the pass instead, and the B-rep it checks is not written.
    if validate_only {
        k.with_held_trim_raise(|k| validate_and_update_body(k, b, rep, true, None, None, None))
    } else {
        validate_and_update_body(k, b, rep, false, None, None, None)
    }
}

/// [`validate_and_update`] growing tolerances (not validating only), the edge use pairs it found
/// with no gap over its tolerance on a body before skipped (not upstream): a pair whose digest
/// ([`crate::geom::check_memo::update_pair_digest`], taken as the update comes to it) names one
/// the update found clean would be found clean again, since its tests read only what the digest
/// names, so the update grows and reports nothing there. What the pair's update writes on other
/// uses is kept as it writes it: its vertex/edge gaps are still measured (a measured one goes to
/// every use of the vertex on the edge), and a pair whose uncached vertex/face gap would clear
/// another use's cached one is not skipped ([`skips_alike`]). `salt` is the update's
/// ([`crate::geom::check_memo::update_salt`]).
pub(super) fn validate_and_update_remembering(
    k: &mut Kernel,
    b: &mut Brep,
    rep: &mut Rep<'_>,
    salt: crate::geom::content::ContentId,
) -> Result<(bool, ToleranceGaps)> {
    validate_and_update_body(k, b, rep, false, Some(salt), None, None)
}

use super::super::pointers::{edge_tube_reaches, vertex_ball_reaches, GROWTH_PAST_RATIO};

/// Evaluates the clamped distance from `p` to `plane` within `face_dom` (and `eval_dom`,
/// when out-of-bounds evaluation is off), returning `(dist, max_dim)` or `None` when
/// degenerate or outside `eval_dom`.
fn plane_point_gap_in_domain(
    plane: &Plane,
    face_dom: Extent2d,
    eval_dom: Option<Extent2d>,
    p: Point3,
) -> Option<(f64, f64)> {
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return None;
    }
    let uv_raw = plane.project_point_to_uv_domain(p);
    if !(uv_raw.x.is_finite() && uv_raw.y.is_finite()) {
        return None;
    }
    let uv_c = face_dom.clamp_point(uv_raw);
    if !(uv_c.x.is_finite()
        && uv_c.y.is_finite()
        && face_dom.contains_point(uv_c, 0.0)
        && eval_dom.is_none_or(|ad| ad.contains_point(uv_c, 0.0)))
    {
        return None;
    }
    let p_srf = plane.evaluate_point_fast(uv_c);
    if !(p_srf.x.is_finite() && p_srf.y.is_finite() && p_srf.z.is_finite()) {
        return None;
    }
    let d = p.distance(p_srf);
    let scale = plane.uv_scale();
    let origin_dim = plane.position().origin().max_dimension();
    let uv_step_dim = (uv_c.x * scale.x).abs().max((uv_c.y * scale.y).abs());
    let max_dim = p
        .max_dimension()
        .max(p_srf.max_dimension())
        .max(origin_dim)
        .max(uv_step_dim);
    if !(d.is_finite() && max_dim.is_finite()) {
        return None;
    }
    Some((d, max_dim))
}

/// Checks that `plane` has finite, non-degenerate UV scales before projecting into its
/// analytic UV coordinates.
fn plane_has_valid_scale(plane: &Plane) -> bool {
    let scale = plane.uv_scale();
    scale.x.is_finite()
        && scale.y.is_finite()
        && scale.x.abs() > EFF_ZERO
        && scale.y.abs() > EFF_ZERO
}

/// Attempts to certify a single-point vertex-face gap `<= limit` on a planar face (via
/// exact clamped projection) or a procedural surface (via its certified B-spline net)
/// without mutating `b` or invoking a general surface drop-point solve.
pub(super) fn try_certify_vertex_face_gap(
    k: &Kernel,
    b: &Brep,
    f: crate::topology::FaceId,
    v: VertexId,
    vu: VertexuseId,
    eu_hint: Option<EdgeuseId>,
    limit: f64,
    net_gaps: &mut super::NetGapCache,
) -> Result<Option<f64>> {
    if !(limit.is_finite() && limit >= 0.0) {
        return Ok(None);
    }
    if b.vertexuse(vu)?.vertex_face_gap.is_init() {
        return Ok(None);
    }
    // Never certify read-only when any sibling vertexuse of `v` on face `f` already carries
    // a cached `vertex_face_gap`: in the reference path, computing an uncached sibling
    // overwrites every sibling on `(v, f)`, so falling back preserves exact parity.
    for &sib in &b.vertex(v)?.vertexuses {
        if sib != vu
            && tvu::faceuse(b, sib)?.and_then(|fu| b.faceuse(fu).ok().and_then(|r| r.face))
                == Some(f)
            && b.vertexuse(sib)?.vertex_face_gap.is_init()
        {
            return Ok(None);
        }
    }
    if let Some(&upper) = net_gaps.certified_vertex_face.get(&vu) {
        if upper <= limit {
            return Ok(Some(upper));
        }
    }
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    if let SurfaceKind::Plane(plane) = surface.kind() {
        if !plane_has_valid_scale(plane) {
            return Ok(None);
        }
        let face_dom = b.face(f)?.uv_domain;
        let eval_dom = plane.evaluation_domain();
        let v_pt = b.vertex(v)?.point;
        let Some((d, max_dim)) = plane_point_gap_in_domain(plane, face_dom, eval_dom, v_pt) else {
            return Ok(None);
        };
        let margin = 16.0 * f64::EPSILON * (1.0 + max_dim);
        let upper = d + margin;
        if !(upper.is_finite() && upper <= limit) {
            return Ok(None);
        }
        net_gaps
            .certified_vertex_face
            .entry(vu)
            .and_modify(|u| *u = u.min(upper))
            .or_insert(upper);
        return Ok(Some(upper));
    }
    let Some(bound) = crate::heal::gap::certified_net_bound(k, surface) else {
        return Ok(None);
    };
    if bound > limit {
        return Ok(None);
    }
    let v_pt = b.vertex(v)?.point;
    let mut witnesses = Vec::new();
    let vu_uv = b.vertexuse(vu)?.uv_point;
    if vu_uv.x.is_finite() && vu_uv.y.is_finite() {
        witnesses.push(vu_uv);
    }
    let eu_opt = match eu_hint {
        Some(eu) => Some(eu),
        None => tvu::edgeuse(b, vu)?,
    };
    if let Some(eu) = eu_opt {
        if let (Some(e), Some(trim)) = (eu1::edge(b, eu)?, b.edgeuse(eu)?.uv_trim_curve.as_ref()) {
            let ivl = b.edge(e)?.interval;
            for t in [ivl.min(), ivl.max()] {
                if trim.natural_interval().contains_value(t, EFF_ZERO) {
                    if let Some(p) = crate::error::ignored(trim.evaluate_point(k, t))? {
                        witnesses.push(crate::geom::vector2d::Point2::new(p.x, p.y));
                    }
                }
            }
        }
    }
    let Some(upper) =
        crate::heal::gap::certified_pt_srf_upper_bound(k, surface, v_pt, &witnesses, bound, limit)?
    else {
        return Ok(None);
    };
    net_gaps
        .certified_vertex_face
        .entry(vu)
        .and_modify(|u| *u = u.min(upper))
        .or_insert(upper);
    Ok(Some(upper))
}

/// Read-only certification of an uncached vertex-edge gap `<= limit`, matching
/// `VertexEdgeGap::with` (`v_pt.distance(curve.evaluate_point(k, edge_t))`) without
/// mutating `b.vertexuse_mut(vu)`. Cached under `(v, e)` so subsequent sibling uses on
/// the same vertex/edge observe the same fresh value that `calc_vertex_edge_gap` writes.
fn try_certify_vertex_edge_gap(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    vu: VertexuseId,
    eu: EdgeuseId,
    limit: f64,
    net_gaps: &mut super::NetGapCache,
) -> Result<Option<f64>> {
    if !(limit.is_finite() && limit >= 0.0) {
        return Ok(None);
    }
    if !tvu::has_vertex_edge_gap(b, vu)? {
        return Ok(None);
    }
    let r = b.edgeuse(eu)?;
    let Some(e) = r.edge else {
        return Ok(None);
    };
    if let Some(&cached) = net_gaps.certified_vertex_edge.get(&(v, e)) {
        return Ok((cached <= limit).then_some(cached));
    }
    if b.vertexuse(vu)?.vertex_edge_gap.is_init() {
        return Ok(None);
    }
    for &sib in &b.vertex(v)?.vertexuses {
        if sib != vu
            && tvu::edgeuse(b, sib)?.and_then(|s_eu| b.edgeuse(s_eu).ok().and_then(|r| r.edge))
                == Some(e)
            && b.vertexuse(sib)?.vertex_edge_gap.is_init()
        {
            return Ok(None);
        }
    }
    let edge = b.edge(e)?;
    let ivl = edge.interval;
    let edge_t = if r.orientation == OrientType::Same {
        ivl.min()
    } else {
        ivl.max()
    };
    if edge_t == UNDEF_DOUBLE || !edge_t.is_finite() {
        return Ok(None);
    }
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(None);
    };
    let Some(edge_pt) = crate::error::ignored(curve.evaluate_point(k, edge_t))? else {
        return Ok(None);
    };
    let d = b.vertex(v)?.point.distance(edge_pt);
    if !(d.is_finite() && d <= limit) {
        return Ok(None);
    }
    net_gaps.certified_vertex_edge.insert((v, e), d);
    Ok(Some(d))
}

/// Certifies an upper bound `<= limit` for an edge-face gap on a planar face via affine
/// endpoint convexity (`Line`) or positive-weight B-spline control-polygon convexity
/// (`BSpline`/`Ellipse`/`Parabola`/`Hyperbola`), returning `None` to fall back to the
/// general gap sampler.
fn try_certify_plane_edge_face_gap(
    plane: &Plane,
    surf_dom: Extent2d,
    curve: &crate::curve::curve::Curve,
    interval: crate::geom::extent1d::Extent1d,
    limit: f64,
) -> Option<f64> {
    const SQRT3_UPPER: f64 = 1.732_050_807_568_877_4;

    if !(limit.is_finite() && limit >= 0.0 && plane_has_valid_scale(plane)) {
        return None;
    }
    let (t0, t1) = (interval.min(), interval.max());
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return None;
    }
    let eval_dom = plane.evaluation_domain();
    match curve.kind() {
        CurveKind::Line(line) => {
            if !(line.base().is_out_of_bounds_enabled()
                || (line.natural_interval().contains_value(t0, 0.0)
                    && line.natural_interval().contains_value(t1, 0.0)))
            {
                return None;
            }
            let (d0, m0) =
                plane_point_gap_in_domain(plane, surf_dom, eval_dom, line.evaluate_point(t0))?;
            let (d1, m1) =
                plane_point_gap_in_domain(plane, surf_dom, eval_dom, line.evaluate_point(t1))?;
            let line_err = line.point_error(t0)?.max(line.point_error(t1)?)
                * SQRT3_UPPER
                * (1.0 + 32.0 * f64::EPSILON);
            let upper = d0.max(d1) + line_err + 32.0 * f64::EPSILON * (1.0 + m0.max(m1));
            (upper.is_finite() && upper <= limit).then_some(upper)
        }
        CurveKind::BSpline(_)
        | CurveKind::Ellipse(_)
        | CurveKind::Parabola(_)
        | CurveKind::Hyperbola(_) => {
            let bs = match curve.kind() {
                CurveKind::BSpline(c) => c,
                CurveKind::Ellipse(c) => c.base(),
                CurveKind::Parabola(c) => c.base(),
                CurveKind::Hyperbola(c) => c.base(),
                _ => return None,
            };
            let nurb = bs.nurb.as_ref()?;
            let cpts = nurb.cpts();
            let knots = nurb.knots();
            let p = nurb.degree();
            let expected_knots = cpts.len().checked_add(p)?.checked_add(1)?;
            if cpts.is_empty() || cpts.len() <= p || knots.len() != expected_knots {
                return None;
            }
            if !knots
                .windows(2)
                .all(|w| matches!(w, [a, b] if a.is_finite() && b.is_finite() && a <= b))
            {
                return None;
            }
            let &k_lo = knots.get(p)?;
            let &k_hi = knots.get(cpts.len())?;
            if !(k_lo < k_hi && k_lo <= t0 && t1 <= k_hi) {
                return None;
            }
            let mut d_max = 0.0f64;
            let mut max_dim = 0.0f64;
            for cp in cpts {
                if !(cp.w == NOW || (cp.w.is_finite() && cp.w > 0.0)) {
                    return None;
                }
                let (d, m) = plane_point_gap_in_domain(plane, surf_dom, eval_dom, cp.to_euclid())?;
                d_max = d_max.max(d);
                max_dim = max_dim.max(m);
            }
            let upper = d_max + 64.0 * f64::EPSILON * (1.0 + max_dim);
            (upper.is_finite() && upper <= limit).then_some(upper)
        }
        _ => None,
    }
}

/// Net-accelerated sampled upper bound for an edge-face gap check against `limit`: bounds
/// planar faces via exact affine/convex-hull plane projection or bounds each of the 20
/// sample parameters of `GapFunction::crv_srf` via a procedural face's certified B-spline
/// net `N` (`|C(u_i) - N(uv_i)| + bound <= limit`) without evaluating exact `S`.
///
/// For procedural faces this is a sampled measurement matching `max_edge_face_gap`'s sample
/// set, NOT a full-span edge-to-face certificate (`docs/validity-and-tolerances.md` §10).
pub(super) fn try_bound_sampled_edge_face_gap_on_net(
    k: &Kernel,
    b: &Brep,
    f: crate::topology::FaceId,
    e: EdgeId,
    eu: EdgeuseId,
    mate: Option<EdgeuseId>,
    limit: f64,
    net_gaps: &mut super::NetGapCache,
) -> Result<Option<f64>> {
    if !(limit.is_finite() && limit >= 0.0) {
        return Ok(None);
    }
    if let Some(&upper) = net_gaps.sampled_edge_face.get(&eu) {
        if upper <= limit {
            return Ok(Some(upper));
        }
    }
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    if let SurfaceKind::Plane(plane) = surface.kind() {
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(None);
        };
        let Some(upper) = try_certify_plane_edge_face_gap(
            plane,
            plane.natural_uv_domain_without_keeping(),
            curve,
            edge.interval,
            limit,
        ) else {
            return Ok(None);
        };
        net_gaps
            .sampled_edge_face
            .entry(eu)
            .and_modify(|u| *u = u.min(upper))
            .or_insert(upper);
        if let Some(m) = mate {
            net_gaps
                .sampled_edge_face
                .entry(m)
                .and_modify(|u| *u = u.min(upper))
                .or_insert(upper);
        }
        return Ok(Some(upper));
    }
    let Some(bound) = crate::heal::gap::certified_net_bound(k, surface) else {
        return Ok(None);
    };
    if bound > limit {
        return Ok(None);
    }
    let Some(upper) = sampled_gap_from_trim(k, b, surface, e, eu, mate, bound, limit)? else {
        return Ok(None);
    };
    net_gaps
        .sampled_edge_face
        .entry(eu)
        .and_modify(|u| *u = u.min(upper))
        .or_insert(upper);
    if let Some(m) = mate {
        net_gaps
            .sampled_edge_face
            .entry(m)
            .and_modify(|u| *u = u.min(upper))
            .or_insert(upper);
    }
    Ok(Some(upper))
}

/// The sampled edge/face gap of `eu` (the samples of [`eu1::max_edge_face_gap`]) bounded by
/// `limit` from the surface's points on the use's trim, or its mate's
/// ([`crate::heal::gap::GapFunction::sampled_crv_srf_upper_bound_on_net`]); `None` where a
/// sample is not.
#[allow(clippy::too_many_arguments)]
fn sampled_gap_from_trim(
    k: &Kernel,
    b: &Brep,
    surface: &crate::surface::surface::Surface,
    e: EdgeId,
    eu: EdgeuseId,
    mate: Option<EdgeuseId>,
    bound: f64,
    limit: f64,
) -> Result<Option<f64>> {
    let edge = b.edge(e)?;
    let interval = edge.interval;
    if interval.min() == interval.max() {
        return Ok(None);
    }
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(None);
    };
    let uv_trim = match b.edgeuse(eu)?.uv_trim_curve.as_ref() {
        Some(t) => Some(t),
        None => match mate {
            Some(m) => b.edgeuse(m)?.uv_trim_curve.as_ref(),
            None => None,
        },
    };
    let xsect_tol = tol::context_xsect_tol_3d(k, None, tol::SmallTopoType::NormalSize);
    let mut gf = crate::heal::gap::GapFunction::crv_srf(xsect_tol, curve, &interval, surface, 20);
    gf.sampled_crv_srf_upper_bound_on_net(k, uv_trim, bound, limit)
}

/// Not upstream (tangency-labs/solidcraft#39697): the sampled edge/face gap of `eu` on a B-spline
/// face, bounded by `limit` from the face's points on the edge's own trim. For a gap over its
/// tolerance: the drop it is measured with takes a foot within `EFF_ZERO (1 + |P|)` of the
/// point `P` as reached, 1e-6 mm at 1 km from the origin, so there it reports that much of a gap
/// on an edge that lies on the face. Every point of the face is at least as far from `P` as the
/// nearest one, so a gap bounded this way is within `limit` whatever the drop found. `None` where
/// a sample is not bounded (the edge is off the face, or its trim is), and for another surface.
pub(super) fn edge_face_gap_from_trim(
    k: &Kernel,
    b: &Brep,
    f: crate::topology::FaceId,
    e: EdgeId,
    eu: EdgeuseId,
    mate: Option<EdgeuseId>,
    limit: f64,
) -> Result<Option<f64>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    // (a net that stands for an exact definition is not the face)
    if !matches!(surface.kind(), SurfaceKind::BSpline(_)) || surface.procedural_sweep().is_some() {
        return Ok(None);
    }
    sampled_gap_from_trim(k, b, surface, e, eu, mate, 0.0, limit)
}

/// Whether a face of `b` lies on a screw sweep or its normal offset. Its many turns make its gap
/// samples worth taking beside each other. Only that hangs on it: which region is the infinite
/// one is searched as for every body, since a shorter search can pass a body the usual one
/// refuses ("Bad Infinite Region": a coil cut out of the rod it touches from inside).
fn has_screw_wall(b: &Brep) -> bool {
    use crate::surface::procedural_sweep::Motion;
    b.face_list().iter().any(|&face| {
        b.face(face)
            .ok()
            .and_then(|face| face.surface.as_ref())
            .is_some_and(|s| {
                s.kept_sweep()
                    .is_some_and(|sweep| matches!(sweep.motion(), Motion::Screw(_)))
                    || s.procedural_sweep()
                        .is_some_and(|def| def.sweep.normal_offset_source().is_some())
            })
    })
}

/// The edge uses whose largest edge/face gap samples the walk of [`validate_and_update_body`]
/// over `faces` may take: those it would measure, as far as the B-rep says before the walk
/// writes anything, for [`eu1::prewarm_max_edge_face_gap`] to take beside each other first.
/// Speculative: an `Err` (a lookup the B-rep fails) decides nothing, the walk meets the same
/// entity in its order, after any earlier finding, or never.
fn prewarm_candidates(
    k: &Kernel,
    b: &Brep,
    faces: &[crate::topology::FaceId],
    only: Option<&BTreeSet<EdgeId>>,
    memo: Option<crate::geom::content::ContentId>,
    net_gaps: bool,
) -> Result<Vec<EdgeuseId>> {
    let mut to_warm: Vec<EdgeuseId> = Vec::new();
    let mut scan_marked: BTreeSet<EdgeuseId> = BTreeSet::new();
    for &f in faces {
        if crate::geom::check_memo::face_tolerances_clean(k, f) {
            continue;
        }
        let Some(fu) = crate::topology::face::p2::upward_faceuse(b, f)? else {
            continue;
        };
        let surface_net_bound = if net_gaps {
            b.face(f)
                .ok()
                .and_then(|rec| rec.surface.as_ref())
                .and_then(|s| crate::heal::gap::certified_net_bound(k, s))
        } else {
            None
        };
        for eu in eu1::faceuse_edgeuses(b, fu, false, None)? {
            if scan_marked.contains(&eu) {
                continue;
            }
            if let Some(only) = only {
                if !eu1::edge(b, eu)?.is_some_and(|e| only.contains(&e)) {
                    continue;
                }
            }
            scan_marked.insert(eu);
            if let Some(m) = eu1::mate(b, eu)? {
                scan_marked.insert(m);
                // (a lookup that counts nothing: the walk counts the pairs it skips)
                if let Some(salt) = memo {
                    if crate::geom::check_memo::update_pair_digest(b, f, eu, m, salt)
                        .is_some_and(|d| crate::geom::check_memo::is_update_clean(k, d))
                    {
                        continue;
                    }
                }
            }
            if b.edgeuse(eu)?.max_edge_face_gap.is_init() || !eu1::has_edge_face_gap(b, eu)? {
                continue;
            }
            if let Some(bound) = surface_net_bound {
                if let Some(e) = eu1::edge(b, eu)? {
                    if bound <= tedge::tolerance(b, e)? {
                        continue;
                    }
                }
            }
            to_warm.push(eu);
        }
    }
    Ok(to_warm)
}

/// [`prewarm_candidates`], with a lookup the scan fails on left to the walk of
/// [`validate_and_update_body`], which meets it in order, after whatever it finds first, or
/// never: then nothing is warmed. Only a cancel or an unported step stops here.
fn prewarm_list(
    k: &Kernel,
    b: &Brep,
    faces: &[crate::topology::FaceId],
    only: Option<&BTreeSet<EdgeId>>,
    memo: Option<crate::geom::content::ContentId>,
    net_gaps: bool,
) -> Result<Vec<EdgeuseId>> {
    match prewarm_candidates(k, b, faces, only, memo, net_gaps) {
        Ok(list) => Ok(list),
        Err(err) if err.is_unported_or_cancelled() => Err(err),
        Err(_) => Ok(Vec::new()),
    }
}

/// The least power of two above `x`, a finite positive number (0 and the infinities stay).
fn power_of_two_above(x: f64) -> f64 {
    // (the exponent's bits alone: the greatest power of two at most `x`)
    2.0 * f64::from_bits(x.to_bits() & 0x7FF0_0000_0000_0000)
}

#[allow(clippy::too_many_arguments)]
fn validate_and_update_body(
    k: &mut Kernel,
    b: &mut Brep,
    rep: &mut Rep<'_>,
    validate_only: bool,
    memo: Option<crate::geom::content::ContentId>,
    only: Option<&BTreeSet<EdgeId>>,
    mut net_gaps: Option<&mut super::NetGapCache>,
) -> Result<(bool, ToleranceGaps)> {
    // init outputs
    let mut out = ToleranceGaps::default();

    // get all faces (not upstream: with `only`, the faces that use one of its edges)
    let mut faces = p1::faces(b, None)?;
    if let Some(only) = only {
        let mut using = BTreeSet::new();
        for &e in only {
            using.extend(tedge::faces(b, e, None)?);
        }
        faces.retain(|f| using.contains(f));
    }

    // get bounding box and its size (used only when fixing)
    // Not upstream (#36333): with it, the rounding a raised vertex's tolerance has room for.
    // The check reads a gap again, off another copy of the body: a record of it read back, a
    // move of it, a trim the vertex's foot is solved from remade. The distance is the same but
    // for rounding, `rounding_of_copies` of the body's largest coordinate; a tolerance that
    // covered the gap as it was read here was refused by the last digit, 1000 from the origin:
    // 6.9937530472e-6 for a gap of 6.9937530301e-6 here, 6.9937530547e-6 read back. Rounded up
    // to a power of two, so that a part that grows a little keeps its pairs' digests, which
    // name the room as the pairs' tests read it.
    let (size, room) = if validate_only {
        (0.0, 0.0)
    } else {
        let bbox = crate::query::brep::calculate_bounding_box(
            k,
            &*b,
            crate::query::brep::BoundingBoxOptions::default(),
        )?;
        (
            bbox.size().length(),
            tol::rounding_of_copies(power_of_two_above(bbox.max_dimension())),
        )
    };
    let memo = memo.map(|salt| crate::geom::check_memo::update_salt_with_room(salt, room));

    // Not upstream (WR-679): a gap is bad past half the vertex tolerance, as the report
    // below checks them; upstream takes the whole tolerance, so it reports gaps between
    // the two as bad and never fixes them.
    // Fixing, it is bad too where it has no room for its rounding under that half: the
    // imprint sizes a contact's vertex (`certified_vertex_gaps`) with room for the rounding
    // where the operands lie then, moved to the origin, not where the result ends.
    let bad_vertex_gap = |gap: Option<f64>, tol: f64| gap.is_some_and(|g| g + room > tol / 2.0);

    // the marked edge uses (an unlocked mark): flat arena mask + overflow set
    let mut marked = MarkedEdgeuses::new(b);
    // the stitch scope's proofs, once per vertex and per edge
    let mut ball_reaches: BTreeMap<VertexId, bool> = BTreeMap::new();
    let mut tube_reaches: BTreeMap<EdgeId, bool> = BTreeMap::new();
    let need = rep.need(0);

    // Read-only parallel prewarm of `fit_gap_memo` directly on `&Brep` (no body clone, no
    // duplicated validation pass): the serial loop below consumes the exact same memoized
    // samples in native order.
    // A Boolean's tolerance update has a pair memo, but a newly cut screw
    // wall has no hits. Its curve/surface samples are independent of any
    // vertex or edge tolerance the serial update may change. Leave the
    // update, cache-hit decisions and all report ordering on this thread.
    // (the samples go to the fit-gap memo only while the kernel memoizes: off, none is kept
    // and the walk would take each again)
    if faces.len() >= 8
        && k.memoize_curve_caches
        && !crate::beside::declines(k)
        && (memo.is_none() || has_screw_wall(b))
    {
        let to_warm = prewarm_list(k, b, &faces, only, memo, net_gaps.is_some())?;
        if to_warm.len() >= 4 {
            let b_ref: &Brep = b;
            if let Some(made) = crate::beside::work_beside(k, to_warm.len(), |wk, idx| {
                let Some(&eu) = to_warm.get(idx) else {
                    return Ok(());
                };
                eu1::prewarm_max_edge_face_gap(wk, b_ref, eu)
            }) {
                // (a sample only fills the memo: a worker's failure, a cancel included, decides
                // nothing; the walk measures each use again in its order, fails where it
                // fails, and polls the token at each use)
                for (_, counted) in made {
                    k.work_counters.add_counted(&counted);
                }
            }
        }
    }

    // for every face
    for f in faces {
        let Some(fu) = crate::topology::face::p2::upward_faceuse(b, f)? else {
            return Err(super::super::invalid("face without faceuse"));
        };
        // get all this face's edgeuses
        let edgeuses = eu1::faceuse_edgeuses(b, fu, false, None)?;

        // for every face->edgeuse
        for eu in edgeuses {
            // (not upstream) cooperative cancellation once per edgeuse (solidcore#3247)
            k.check_cancelled(
                "topology::brep::validation::assert_valid::validate_and_update_body",
            )?;
            let mate = eu1::mate(b, eu)?;

            // skip marked edgeuses (not upstream: and those of an edge `only` leaves out)
            if marked.contains(eu) {
                continue;
            }
            if let Some(only) = only {
                if !eu1::edge(b, eu)?.is_some_and(|e| only.contains(&e)) {
                    continue;
                }
            }

            // mark these edgeuses
            marked.insert(eu);
            let Some(mate) = mate else {
                return Err(super::super::invalid("edge use without mate"));
            };
            marked.insert(mate);

            let start_vu = super::super::required(eu1::vertexuse(b, eu)?)?;
            let Some(start_v) = tvu::vertex(b, start_vu)? else {
                return Ok((false, out));
            };
            let end_vu = super::super::required(eu1::vertexuse(b, mate)?)?;
            let Some(end_v) = tvu::vertex(b, end_vu)? else {
                return Ok((false, out));
            };
            // not upstream: a use of a face whose neighbourhood (its edges, vertices and their
            // tolerances) passed this pass on a body before has no gap over its tolerance
            // ([`crate::geom::check_memo`]); only a check reads the memo
            if crate::geom::check_memo::face_tolerances_clean(k, f) {
                continue;
            }
            // not upstream: an edge use pair the update found clean on a body before
            // ([`validate_and_update_remembering`])
            let digest = match memo {
                Some(salt) => crate::geom::check_memo::update_pair_digest(b, f, eu, mate, salt),
                None => None,
            };
            if digest.is_some_and(|d| crate::geom::check_memo::update_clean(k, d))
                && skips_alike(b, f, start_vu, start_v, &marked)?
                && skips_alike(b, f, end_vu, end_v, &marked)?
            {
                // the only gaps the pair's update keeps on other uses than its own: a
                // vertex/edge gap measured goes to every use of the vertex on the edge
                tvu::vertex_edge_gap(k, b, start_vu, false)?;
                tvu::vertex_edge_gap(k, b, end_vu, false)?;
                continue;
            }
            let mut grew_or_violated = false;

            // get all edgeuse start/end vertex gaps: upstream keeps pointers into the
            // vertex uses' caches and reads their lengths below, so a later refresh that
            // resets a sibling's cache (`CalcVertexFaceGap` / `CalcVertexEdgeGap` clear
            // every use of the vertex on the same face / edge, e.g. both ends of a
            // closed edge) shows in an earlier gap
            // On a closed edge (`start_v == end_v`), `end_vu`'s calculation below clears
            // `start_vu`'s cached vertex/face gap on the same face. When `end_vu` is already
            // cached and `start_vu` is already reset, computing `start_vu` only to wipe
            // `end_vu` and immediately recompute `end_vu` produces the exact same state.
            let closed_edge = start_v == end_v && start_vu != end_vu;
            let closed_end_face_cached = closed_edge
                && tvu::has_vertex_face_gap(b, start_vu)?
                && tvu::has_vertex_face_gap(b, end_vu)?
                && !b.vertexuse(start_vu)?.vertex_face_gap.is_init()
                && b.vertexuse(start_vu)?.vertex_face_gap.gap_3d == -UNDEF_DOUBLE
                && b.vertexuse(end_vu)?.vertex_face_gap.is_init();
            // Resolve start_vu before deciding whether to certify end_vu: on a closed edge,
            // when start_vu falls back to the reference lookup it publishes its computed gap
            // onto sibling uses (including end_vu), so resolving start_vu first ensures end_vu
            // sees that published gap instead of shadowing it with a separate certificate.
            let mut cert_start_edge: Option<f64> = None;
            let mut cert_start_face: Option<f64> = None;
            if let Some(gaps) = net_gaps.as_deref_mut() {
                let start_lim = b.vertex(start_v)?.tolerance / 2.0;
                cert_start_edge =
                    try_certify_vertex_edge_gap(k, b, start_v, start_vu, eu, start_lim, gaps)?;
                if !closed_end_face_cached
                    && tvu::has_vertex_face_gap(b, start_vu)?
                    && !b.vertexuse(start_vu)?.vertex_face_gap.is_init()
                {
                    cert_start_face = try_certify_vertex_face_gap(
                        k,
                        b,
                        f,
                        start_v,
                        start_vu,
                        Some(eu),
                        start_lim,
                        gaps,
                    )?;
                }
            }
            let start_edge_gap = if cert_start_edge.is_some() {
                true
            } else {
                tvu::vertex_edge_gap(k, b, start_vu, false)?.is_some()
            };
            let start_face_gap = if cert_start_face.is_some() || closed_end_face_cached {
                true
            } else {
                tvu::vertex_face_gap(k, b, start_vu, false)?.is_some()
            };

            let mut cert_end_edge: Option<f64> = None;
            let mut cert_end_face: Option<f64> = None;
            if let Some(gaps) = net_gaps.as_deref_mut() {
                let end_lim = b.vertex(end_v)?.tolerance / 2.0;
                if !(closed_edge && cert_start_edge.is_none()) {
                    cert_end_edge =
                        try_certify_vertex_edge_gap(k, b, end_v, end_vu, mate, end_lim, gaps)?;
                }
                if !(closed_edge && cert_start_face.is_none())
                    && tvu::has_vertex_face_gap(b, end_vu)?
                    && !b.vertexuse(end_vu)?.vertex_face_gap.is_init()
                {
                    cert_end_face = try_certify_vertex_face_gap(
                        k,
                        b,
                        f,
                        end_v,
                        end_vu,
                        Some(mate),
                        end_lim,
                        gaps,
                    )?;
                }
            }
            let end_edge_gap = if cert_end_edge.is_some() {
                true
            } else {
                tvu::vertex_edge_gap(k, b, end_vu, false)?.is_some()
            };
            let end_face_gap = if cert_end_face.is_some() {
                true
            } else {
                tvu::vertex_face_gap(k, b, end_vu, false)?.is_some()
            };
            let (start, end) = (b.vertexuse(start_vu)?, b.vertexuse(end_vu)?);
            let start_edge =
                cert_start_edge.or_else(|| start_edge_gap.then_some(start.vertex_edge_gap.gap_3d));
            let start_face =
                cert_start_face.or_else(|| start_face_gap.then_some(start.vertex_face_gap.gap_3d));
            let end_edge =
                cert_end_edge.or_else(|| end_edge_gap.then_some(end.vertex_edge_gap.gap_3d));
            let end_face =
                cert_end_face.or_else(|| end_face_gap.then_some(end.vertex_face_gap.gap_3d));

            // when there are bad edgeuse start, then end, vertex gaps: remember we've
            // seen a bad gap and, when asked, fix them by increasing the vertex tolerance
            for (v, edge_gap, face_gap) in [
                (start_v, start_edge, start_face),
                (end_v, end_edge, end_face),
            ] {
                let tol = b.vertex(v)?.tolerance;
                if bad_vertex_gap(edge_gap, tol) || bad_vertex_gap(face_gap, tol) {
                    out.violated_or_updated = true;
                    grew_or_violated = true;
                    if !validate_only {
                        let gap =
                            2.0 * (edge_gap.unwrap_or(0.0).max(face_gap.unwrap_or(0.0)) + room);
                        // A tolerance grows to absorb a rounding or intersection gap, not a
                        // misplaced vertex: growth may pass the large/small size ratio of the
                        // body (Test #82) only up to `GROWTH_PAST_RATIO` times it, and the
                        // pointer check then keeps the vertex only if its ball reaches no
                        // topology it does not bound (validity rule 7). A gap needing more is
                        // left over its vertex for the check to report.
                        let grown = tol::zone_tol3d(k, gap);
                        if grown < GROWTH_PAST_RATIO * tol::LARGE_SMALL_SIZE_RATIO * b.tolerance() {
                            tvertex::set_tolerance(b, v, grown, true, true)?;
                        }
                    }
                }
            }

            // arrive here after bad edgeuse vertex gaps had a chance to be fixed:
            // report unfixed bad edgeuse start and end vertex/edge and vertex/face gaps
            let edge_of_eu = super::super::required(eu1::edge(b, eu)?)?;
            let face_tol = crate::topology::face::p2::tolerance(b, f)?;
            let start_tol = b.vertex(start_v)?.tolerance;
            let end_tol = b.vertex(end_v)?.tolerance;
            let gaps = [
                (0, start_edge, start_tol),
                (1, start_face, start_tol),
                (2, end_edge, end_tol),
                (3, end_face, end_tol),
            ];
            for (index, gap, tol) in gaps {
                let mut ok = !need || gap.is_none_or(|g| g <= tol / 2.0);
                if !ok && rep.stitched {
                    // the zone it spans: the incident edge's (tests 0, 2) or face's (1, 3)
                    let (v, incident) = match index {
                        0 => (start_v, tedge::tolerance(b, edge_of_eu)?),
                        1 => (start_v, face_tol),
                        2 => (end_v, tedge::tolerance(b, edge_of_eu)?),
                        _ => (end_v, face_tol),
                    };
                    ok = match gap {
                        Some(g) if g <= tol + incident => {
                            let reaches = if let Some(&known) = ball_reaches.get(&v) {
                                known
                            } else {
                                let found = vertex_ball_reaches(k, b, v)?;
                                ball_reaches.insert(v, found);
                                found
                            };
                            !reaches
                        }
                        _ => false,
                    };
                }
                rep.add(b, ok, tolerance_test(index, eu, tol / 2.0), || {
                    gap.unwrap_or(UNDEF_DOUBLE)
                })?;
            }

            // save max Vertex gaps: start then end edge/vertex gap, start then end
            // vertex/face gap
            for (gap, vu) in [(start_edge, start_vu), (end_edge, end_vu)] {
                if let Some(g) = gap.filter(|&g| g > out.max_vertex_edge_gap) {
                    out.max_vertex_edge_gap = g;
                    out.max_vertex_edge_use = Some(vu);
                }
            }
            for (gap, vu) in [(start_face, start_vu), (end_face, end_vu)] {
                if let Some(g) = gap.filter(|&g| g > out.max_vertex_face_gap) {
                    out.max_vertex_face_gap = g;
                    out.max_vertex_face_use = Some(vu);
                }
            }

            // get edgeuse Edge/Surface Max gaps
            let e = super::super::required(eu1::edge(b, eu)?)?;
            let eu_tol_initial = tedge::tolerance(b, e)?;
            let sampled_net_max_gap = if let Some(gaps) = net_gaps.as_deref_mut() {
                if !b.edgeuse(eu)?.max_edge_face_gap.is_init() && eu1::has_edge_face_gap(b, eu)? {
                    try_bound_sampled_edge_face_gap_on_net(
                        k,
                        b,
                        f,
                        e,
                        eu,
                        Some(mate),
                        eu_tol_initial,
                        gaps,
                    )?
                } else {
                    None
                }
            } else {
                None
            };
            let mut max_gap = match sampled_net_max_gap {
                Some(upper) => upper,
                None => eu1::max_edge_face_gap(k, b, eu, false)?.map_or(0.0, |g| g.gap_3d),
            };
            // not upstream (#39697): far from the origin the drop stops short of a foot by more
            // than the tolerance, so a check refuses a gap only where the edge's trim has it too
            if validate_only && max_gap > eu_tol_initial {
                if let Some(upper) =
                    edge_face_gap_from_trim(k, b, f, e, eu, Some(mate), eu_tol_initial)?
                {
                    max_gap = upper;
                }
            }

            // when edge/surface gaps are bad: remember the violation and, when asked,
            // fix it by increasing the edge tolerance when the gap is small (less than
            // ModelSize/800)
            if max_gap > eu_tol_initial {
                out.violated_or_updated = true;
                grew_or_violated = true;
                // (its vertices grow with it, so under the vertices' bound as well)
                let grown = tol::zone_tol3d(k, 2.0 * max_gap);
                if !validate_only
                    && max_gap < size / 800.0
                    && grown < tol::LARGE_SMALL_SIZE_RATIO * b.tolerance()
                {
                    tedge::set_tolerance(b, e, grown, true, true)?;
                }
            }

            // report unfixed bad edgeuse edge gaps
            let eu_tol = tedge::tolerance(b, e)?;
            let mut ok = !need || max_gap <= eu_tol;
            if !ok && rep.stitched && max_gap <= eu_tol + face_tol {
                let reaches = if let Some(&known) = tube_reaches.get(&e) {
                    known
                } else {
                    let found = edge_tube_reaches(k, b, e)?;
                    tube_reaches.insert(e, found);
                    found
                };
                ok = !reaches;
            }
            rep.add(b, ok, tolerance_test(4, eu, eu_tol), || max_gap)?;

            // save max edge/face gap: upstream compares the gap with itself
            // (`pMaxEdgeFaceGap->GetLength() > dMaxEdgeFaceGap`), so its
            // `pOptMaxEdgeFaceGap` stays 0 and is not kept

            if let (Some(d), false) = (digest, grew_or_violated) {
                crate::geom::check_memo::keep_update_clean(k, d);
            }
        }
    }

    // all done
    Ok((true, out))
}

/// Whether skipping vertex use `vu`'s vertex/face gap leaves the rest of the update as measuring
/// it would. A cached gap is read as it is, with nothing written. An uncached one is measured
/// after clearing the cached gaps of the vertex's other uses on face `f`; that clearing only
/// matters for a use whose own pair the update has still to come to (not in `marked`), which
/// would then measure its gap instead of reading the one it cached.
/// Flat arena-indexed `EdgeuseId` mark set with overflow `BTreeSet` for any out-of-range ids.
struct MarkedEdgeuses {
    bits: Vec<bool>,
    overflow: BTreeSet<EdgeuseId>,
}

impl MarkedEdgeuses {
    fn new(b: &Brep) -> Self {
        let eu_slots = b
            .edgeuses()
            .ids()
            .next_back()
            .map_or(0, |id| id.index() as usize + 1);
        Self {
            bits: vec![false; eu_slots],
            overflow: BTreeSet::new(),
        }
    }

    fn contains(&self, eu: EdgeuseId) -> bool {
        self.bits
            .get(eu.index() as usize)
            .copied()
            .unwrap_or_else(|| self.overflow.contains(&eu))
    }

    fn insert(&mut self, eu: EdgeuseId) {
        if let Some(slot) = self.bits.get_mut(eu.index() as usize) {
            *slot = true;
        } else {
            self.overflow.insert(eu);
        }
    }
}

fn skips_alike(
    b: &Brep,
    f: crate::topology::FaceId,
    vu: VertexuseId,
    v: VertexId,
    marked: &MarkedEdgeuses,
) -> Result<bool> {
    if b.vertexuse(vu)?.vertex_face_gap.is_init() {
        return Ok(true);
    }
    for other in crate::topology::vertex::vertexuses_of_face(b, v, Some(f), None)? {
        if other == vu || !b.vertexuse(other)?.vertex_face_gap.is_init() {
            continue;
        }
        let pending = match tvu::edgeuse(b, other)? {
            Some(eu) => !marked.contains(eu),
            None => true,
        };
        if pending {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A `SM_ASSERT_OBJ_VALUE_REPORT(this, SM_LIST_2, index, ...)` of the tolerance pass.
fn tolerance_test(index: u64, eu: EdgeuseId, tol: f64) -> Test<'static> {
    Test {
        class: C,
        list: 2,
        index,
        reporter: brep_object(),
        owner: EntityRef::Edgeuse(eu).into(),
        owner_type: class::EDGEUSE,
        tol,
        message: None,
    }
}

/// `SmRegion::GetAdjacentRegions`: the regions across the mated shells of `region`'s
/// face-use shells, each once, in first-seen order.
fn adjacent_regions(k: &mut Kernel, b: &Brep, region: RegionId) -> Result<Vec<Option<RegionId>>> {
    let mut out: Vec<Option<RegionId>> = Vec::new();
    for &s in &b.region(region)?.shells {
        if !b.shell(s)?.is_faceuse_shell() {
            continue;
        }
        // increments an unused Mark value
        for mate in b.shell(s)?.mated_shells(k, b)? {
            let region_mate = b.shell(mate)?.region;
            if region_mate != Some(region) && !out.contains(&region_mate) {
                out.push(region_mate);
            }
        }
    }
    Ok(out)
}

/// `SmTopologyTraverser::CollectRegions(pStartRegion, rAllRegions)`: the regions
/// connected to `start` (without it), in native order.
fn collect_regions(
    k: &mut Kernel,
    b: &Brep,
    start: Option<RegionId>,
) -> Result<Vec<Option<RegionId>>> {
    let mut all: Vec<Option<RegionId>> = Vec::new();
    let mut in_all: BTreeSet<Option<RegionId>> = BTreeSet::new();
    let Some(start_region) = start else {
        return Err(super::super::invalid("CollectRegions: no start region"));
    };

    // Init stack to adjacent Regions of pStartRegion.
    let mut stack = adjacent_regions(k, b, start_region)?;

    // Retrieves and removes Last.
    while let Some(this) = stack.pop() {
        if this == start {
            continue;
        }
        let Some(this) = this else {
            return Err(super::super::invalid(
                "CollectRegions: shell without region",
            ));
        };
        let shells = b.region(this)?.shells.clone();
        for s in shells {
            let region_mate = b.shell(s)?.region;
            if region_mate.is_none() || region_mate == start {
                continue;
            }
            // Already processed.
            if in_all.contains(&region_mate) {
                continue;
            }
            all.push(region_mate);
            in_all.insert(region_mate);
            let Some(region_mate) = region_mate else {
                continue;
            };
            for mate in adjacent_regions(k, b, region_mate)? {
                if mate != start && !stack.contains(&mate) {
                    stack.push(mate);
                }
            }
        }
    }
    Ok(all)
}

/// `SmBrep::AssertSubTopology(*this)`: `AssertValid(SM_NO_WALK)` of every region,
/// shell, face, face loop, edge and vertex of the B-rep, in that order.
fn sub_topology(k: &mut Kernel, b: &mut Brep, cx: &mut Cx<'_>) -> Result<bool> {
    // (not upstream) cooperative cancellation once per entity: a check of a large body's
    // geometry runs for seconds, the edges' curve analyses most of it (solidcore#3247)
    const OP: &str = "topology::brep::validation::assert_valid::sub_topology";
    let regions = p1::regions(b, None)?;
    let shells = p1::shells(k, b, None)?;
    let faces = p1::faces(b, None)?;
    let mut face_loops = Vec::new();
    for &f in &faces {
        face_loops.extend(crate::topology::face::p2::loops(b, f, false, None)?);
    }
    let edges = p1::edges(b, None)?;
    let vertices = p1::vertices(b, None)?;

    let shell_index = shell::ShellIndex::new(b)?;
    let mut rtn = true;
    for r in regions {
        rtn &= shell::region(b, cx, r)?;
    }
    for s in shells {
        k.check_cancelled(OP)?;
        rtn &= shell::shell(k, b, cx, &shell_index, s)?;
    }
    let mut pre_faces = face::precompute_faces_readonly(k, b, &faces, cx)?;
    for f in faces {
        k.check_cancelled(OP)?;
        rtn &= face::face(k, b, cx, f, pre_faces.remove(&f))?;
    }
    for l in face_loops {
        k.check_cancelled(OP)?;
        rtn &= loops::loop_(k, b, cx, l)?;
    }
    let mut pre_edges =
        edge::precompute_edges_readonly(k, b, &edges, cx.rep.level, cx.rep.array.is_some())?;
    for e in edges {
        k.check_cancelled(OP)?;
        rtn &= edge::edge(k, b, cx, e, pre_edges.remove(&e))?;
    }
    for v in vertices {
        k.check_cancelled(OP)?;
        rtn &= vertex::vertex(k, b, cx, v)?;
    }
    Ok(rtn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    /// Three disjoint 10 mm boxes merged into one B-rep (18 faces, 36 edges, 24 vertices):
    /// enough of each for every prewarm of the check to share its work out.
    fn three_boxes(k: &mut Kernel) -> Brep {
        use crate::topology::brep::p3::merge_brep;
        let mut b = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        for x in [20.0, 40.0] {
            let other = create_box(k, Point3::new(x, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
            let mut state = p2::ArenaNotifyState::default();
            let mut env = state.env(None);
            merge_brep(
                k,
                &mut env,
                &mut b,
                &other,
                &crate::topology::loopuse::notify_ref,
                None,
                None,
                false,
            )
            .unwrap();
        }
        b
    }

    /// The first edge use of the first face's upward face use, as the tolerance pass meets it.
    fn first_walked_edgeuse(b: &Brep) -> EdgeuseId {
        let f = p1::faces(b, None).unwrap()[0];
        let fu = crate::topology::face::p2::upward_faceuse(b, f)
            .unwrap()
            .unwrap();
        eu1::faceuse_edgeuses(b, fu, false, None).unwrap()[0]
    }

    /// The tolerance pass stops at the first edge use whose start has no vertex, as a walk on
    /// one thread does, even where a later face holds an edge use without edge that the
    /// prewarm's scan meets first (F11): the scan's lookup decides nothing.
    #[test]
    fn a_later_broken_edge_use_does_not_replace_the_first_missing_vertex() {
        let mut k = Kernel::default();
        let mut b = three_boxes(&mut k);
        let first = first_walked_edgeuse(&b);
        let vu = b.edgeuse(first).unwrap().vertexuse.unwrap();
        b.vertexuse_mut(vu).unwrap().vertex = None;
        let last_face = *p1::faces(&b, None).unwrap().last().unwrap();
        let fu = crate::topology::face::p2::upward_faceuse(&b, last_face)
            .unwrap()
            .unwrap();
        let late = eu1::faceuse_edgeuses(&b, fu, false, None).unwrap()[1];
        b.edgeuse_mut(late).unwrap().edge = None;
        let err = super::super::validate_and_update_tolerances(&mut k, &mut b, true, None, 0)
            .unwrap_err();
        assert!(
            format!("{err:?}").contains("VertexuseWithoutVertex"),
            "{err:?}"
        );
    }

    /// The prewarm's scan of that body, called as the check calls it whatever the threads the
    /// machine has: the lookup it fails on lists nothing to warm and is left to the walk (F11).
    #[test]
    fn the_prewarm_scan_leaves_a_failed_lookup_to_the_walk() {
        let mut k = Kernel::default();
        let mut b = three_boxes(&mut k);
        let last_face = *p1::faces(&b, None).unwrap().last().unwrap();
        let fu = crate::topology::face::p2::upward_faceuse(&b, last_face)
            .unwrap()
            .unwrap();
        let late = eu1::faceuse_edgeuses(&b, fu, false, None).unwrap()[1];
        b.edgeuse_mut(late).unwrap().edge = None;
        let faces = p1::faces(&b, None).unwrap();
        assert!(
            prewarm_candidates(&k, &b, &faces, None, None, false).is_err(),
            "the scan meets the edge use without edge"
        );
        assert_eq!(
            prewarm_list(&k, &b, &faces, None, None, false).unwrap(),
            Vec::new()
        );
    }

    /// An edge use's gap sample warmed with the kernel's memo off would not be kept, so the
    /// walk would take it again: the prewarm takes none. With the memo on it takes the one the
    /// walk then reads (F10).
    #[test]
    fn the_prewarm_takes_no_gap_sample_the_memo_would_not_keep() {
        for memoize in [false, true] {
            let mut k = Kernel {
                memoize_curve_caches: memoize,
                ..Kernel::default()
            };
            let b = three_boxes(&mut k);
            let eu = first_walked_edgeuse(&b);
            assert!(!b.edgeuse(eu).unwrap().max_edge_face_gap.is_init());
            k.work_counters.reset();
            eu1::prewarm_max_edge_face_gap(&k, &b, eu).unwrap();
            assert_eq!(
                k.work_counters.edge_face_gap_samples(),
                u64::from(memoize),
                "memo {memoize}"
            );
        }
    }
}
