//! Certified healing of partially coincident face edges, equal-endpoint hairpins, pinched
//! sliver ribbons, and degenerate UV trims on multi-edge faces without growing any edge or
//! vertex tolerance.
//!
//! Each edit operates inside a B-rep snapshot rollback guard (`Brep::snapshot` /
//! `Brep::restore`): if pointer validation fails, any existing or newly split entity tolerance
//! grows, or a planar loop crossing or missing-seam regression is introduced, the candidate edit
//! is rolled back cleanly.

use std::collections::BTreeSet;

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::line::Line;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::context::Context;
use crate::geom::extent1d::Extent1d;
use crate::geom::object::NotifyOperation;
use crate::geom::vector2d::Point2;
use crate::heal::stitch::bounds;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::crv_basic::Curve as Nurbs;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::query::curve_surface_gap::{
    curve_face_gap_bound_within, curve_surface_gap_bound_within,
};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1;
use crate::topology::brep::p3::delete_face_preserving_edges_in_edit;
use crate::topology::brep::p9::{self, CurveIdentity};
use crate::topology::brep::validation::{validate_pointers, PointerCheck};
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::assert_tests::loop_crosses_itself;
use crate::topology::face::p2 as face2;
use crate::topology::face::p3 as face3;
use crate::topology::loopuse as lu1;
use crate::topology::{
    owner_identity_of, vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, LoopEdge, LoopId,
    LoopuseId, LoopuseStart, NamingScheme, VertexId,
};

use super::tolerance_defects::{
    affected_faces, b_spline_of, curve_of, face_incident_edges, grow_plane_domain_for_trim,
    invalid, local_check, midpoint, plane_map, positive, rebind_affected_edges,
    reset_vertex_gap_caches, within, Healed, GAP_SHARE, MAX_EDGES,
};

const OP: &str = "heal::partial_coincidence";

/// Degenerate-trim threshold on a normalized/sampled 2D trim box.
const TRIM_DEGEN_LEN: f64 = 1e-10;

/// Golden-ratio conjugate for 1D closest-point refinement on curve intervals.
const GOLDEN_INV: f64 = 0.381_966_011_250_105_1;

type FaceGaps = Vec<(FaceId, f64)>;

fn null_deref(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

#[inline]
fn clamp_range(x: f64, lo: f64, hi: f64) -> f64 {
    x.max(lo).min(hi)
}

#[inline]
fn strictly_lt(a: f64, b: f64) -> bool {
    matches!(a.partial_cmp(&b), Some(std::cmp::Ordering::Less))
}

fn ignore_soft<T>(r: Result<T>) -> Result<()> {
    match r {
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }
            | SolidError::NotFound { .. }),
        ) => Err(e),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Runs certified partial-coincidence, hairpin-folding, pinched-vertex-merge, and degenerate-trim
/// repair passes across `b` up to the bounded round count, recording edits in `healed`.
pub(super) fn heal_partial_coincidence_and_loops(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let mut any = false;
    let rounds = p1::faces(b, None)?.len().saturating_add(1).min(MAX_EDGES);
    for _ in 0..rounds {
        k.check_cancelled(OP)?;
        let trims_rebuilt = rebuild_degenerate_trims_on_valid_edges(k, b, healed)?;
        let poles_repaired = repair_trim_pole_spans_on_valid_edges(k, b, healed)?;
        let collapsed_two = collapse_certified_two_edge_faces_round(k, b, env, healed)?;
        let folded = fold_hairpins_round(k, b, env, healed)?;
        if !trims_rebuilt && !poles_repaired && !collapsed_two && !folded {
            break;
        }
        any = true;
    }
    Ok(any)
}

/// Snapshot of existing entity tolerances prior to a candidate edit, used to forbid any growth.
struct TolSnapshot {
    edges: Vec<(EdgeId, f64)>,
    vertices: Vec<(VertexId, f64)>,
    extra_max_edge_tol: f64,
    extra_max_vertex_tol: f64,
}

impl TolSnapshot {
    fn capture(b: &Brep) -> Result<Self> {
        let mut edges = Vec::new();
        for &e in b.edge_list() {
            edges.push((e, b.edge(e)?.tolerance));
        }
        let mut vertices = Vec::new();
        for &v in b.vertex_list() {
            vertices.push((v, b.vertex(v)?.tolerance));
        }
        Ok(Self {
            edges,
            vertices,
            extra_max_edge_tol: 0.0,
            extra_max_vertex_tol: 0.0,
        })
    }

    fn verify_no_growth(&self, b: &Brep) -> Result<bool> {
        let seen_edges: BTreeSet<EdgeId> = self.edges.iter().map(|&(e, _)| e).collect();
        for &(e, before) in &self.edges {
            if let Ok(rec) = b.edge(e) {
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return Ok(false);
                }
            }
        }
        for &e in b.edge_list() {
            if !seen_edges.contains(&e) {
                let t = b.edge(e)?.tolerance;
                if t > self.extra_max_edge_tol || t.is_nan() {
                    return Ok(false);
                }
            }
        }
        let seen_verts: BTreeSet<VertexId> = self.vertices.iter().map(|&(v, _)| v).collect();
        for &(v, before) in &self.vertices {
            if let Ok(rec) = b.vertex(v) {
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return Ok(false);
                }
            }
        }
        for &v in b.vertex_list() {
            if !seen_verts.contains(&v) {
                let t = b.vertex(v)?.tolerance;
                if t > self.extra_max_vertex_tol || t.is_nan() {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// Returns whether any vertexuse on `f` exhibits a sector containing an unmarked surface seam.
fn face_has_missing_seam(k: &Kernel, b: &mut Brep, f: FaceId) -> bool {
    let Ok(loops) = face2::loops(b, f, false, None) else {
        return false;
    };
    let mut pts = vertexuse::UvPoints::default();
    for l in loops {
        let Ok((lu0, lu1_opt)) = lu1::loop_loopuses(b, l) else {
            continue;
        };
        for lu in [Some(lu0), lu1_opt].into_iter().flatten() {
            let Ok(eus) = lu1::edgeuses(b, lu, None, None) else {
                continue;
            };
            for eu in eus {
                if let Ok(Some(vu)) = eu1::vertexuse(b, eu) {
                    if let Ok(ms) =
                        vertexuse::is_sector_missing_seam_with(k, b, vu, false, &mut pts)
                    {
                        if ms.missing {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

/// Runs `op` inside a standing snapshot of `b`, verifying `validate_pointers`, zero tolerance
/// growth, local check non-regression, and no newly introduced loop crossing or missing-seam
/// sector on `watch_faces`. Rolls `b` back cleanly when `op` returns `Ok(false)` or a check fails.
fn try_with_rollback<F>(
    k: &mut Kernel,
    b: &mut Brep,
    extra_edge_tol_cap: f64,
    extra_vertex_tol_cap: f64,
    watch_faces: &[FaceId],
    op: F,
) -> Result<bool>
where
    F: FnOnce(&mut Kernel, &mut Brep) -> Result<bool>,
{
    let mut tol_snap = TolSnapshot::capture(b)?;
    tol_snap.extra_max_edge_tol = extra_edge_tol_cap;
    tol_snap.extra_max_vertex_tol = extra_vertex_tol_cap;

    let before_edges = face_incident_edges(b, watch_faces)?;
    let before_local = local_check(k, b, watch_faces, &before_edges)?;

    let mut before_state = Vec::new();
    for &f in watch_faces {
        if b.face(f).is_ok() {
            let crosses = loop_crosses_itself(k, b, f).unwrap_or(true);
            let missing_seam = face_has_missing_seam(k, b, f);
            before_state.push((f, crosses, missing_seam));
        }
    }

    let backup = b.snapshot()?;
    let applied = match op(k, b) {
        Ok(true) => true,
        Err(e) if e.is_cancelled() => {
            b.restore(backup);
            return Err(e);
        }
        Ok(false) | Err(_) => {
            b.restore(backup);
            return Ok(false);
        }
    };

    if !applied {
        b.restore(backup);
        return Ok(false);
    }

    let naming = match b.naming() {
        NamingScheme::Unknown => NamingScheme::Arena,
        other => other,
    };
    let recorded = b.geometry_owner_keys().clone();
    let key_fn = |e: EntityRef| owner_identity_of(naming, recorded.get(&e).copied(), e);
    match validate_pointers(k, b, None, 0, false, &key_fn) {
        Ok(PointerCheck::Passed) => {}
        // A stop while the pointers are read is the caller's stop, not a failed check.
        Err(e) if e.is_cancelled() => {
            b.restore(backup);
            return Err(e);
        }
        Ok(_) | Err(_) => {
            b.restore(backup);
            return Ok(false);
        }
    }
    if !tol_snap.verify_no_growth(b)? {
        b.restore(backup);
        return Ok(false);
    }

    for (f, before_crosses, before_seam) in before_state {
        if b.face(f).is_ok() {
            if !before_crosses && matches!(loop_crosses_itself(k, b, f), Ok(true)) {
                b.restore(backup);
                return Ok(false);
            }
            if !before_seam && face_has_missing_seam(k, b, f) {
                b.restore(backup);
                return Ok(false);
            }
        }
    }

    if let Some(before_local) = before_local.as_ref() {
        let live_after_edges: Vec<EdgeId> = before_edges
            .into_iter()
            .filter(|&e| b.edge(e).is_ok())
            .collect();
        let regressed = match local_check(k, b, watch_faces, &live_after_edges) {
            Ok(Some(after_local)) => after_local.regressed_from(before_local),
            Ok(None) => false,
            Err(e) if e.is_cancelled() => {
                b.restore(backup);
                return Err(e);
            }
            Err(_) => true,
        };
        if regressed {
            b.restore(backup);
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`try_with_rollback`] for an `op` that notifies through `env`: `env`'s records and
/// attributes are kept only when the candidate commits, and restored when it is rejected or
/// fails (an edge destroyed and then restored with `b` would otherwise come back without its
/// attributes).
fn try_with_rollback_env<F>(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    extra_edge_tol_cap: f64,
    extra_vertex_tol_cap: f64,
    watch_faces: &[FaceId],
    op: F,
) -> Result<bool>
where
    F: FnOnce(&mut Kernel, &mut Brep, &mut NotifyEnv<'_>) -> Result<bool>,
{
    let saved_records = env.records.clone();
    let saved_attributes = env.attributes.clone();
    // Observers hear of the candidate only once it is kept: a refused one is rolled back, and
    // a destruction already sent would name an edge the rollback restores.
    let scope = env.context.as_deref_mut().map(Context::open_candidate);
    let out = try_with_rollback(
        k,
        b,
        extra_edge_tol_cap,
        extra_vertex_tol_cap,
        watch_faces,
        |k, b| op(k, b, &mut *env),
    );
    let keep = matches!(out, Ok(true));
    if let (Some(scope), Some(context)) = (scope, env.context.as_deref_mut()) {
        context.close_candidate(scope, keep);
    }
    if !keep {
        *env.records = saved_records;
        *env.attributes = saved_attributes;
    }
    out
}

/// Converts a curve's parameter interval `[a, b]`, in the parameters the curve evaluates in
/// (an edge's interval), to a B-spline curve and matching B-spline parameter pair `[na, nb]`
/// (preserving endpoint order `a -> na`, `b -> nb`). A line evaluates in the parameters of its
/// NURB form, so its interval is already one of that form and is taken as it is.
fn curve_step_to_bspline_and_range(
    k: &Kernel,
    c: &Curve,
    step_range: [f64; 2],
) -> Result<Option<(Curve, [f64; 2])>> {
    match c.kind() {
        CurveKind::BSpline(_) => Ok(Some((c.clone(), step_range))),
        CurveKind::Line(l) => {
            let bs_cow = l.base_with_nurb()?;
            let bs = Curve::from(bs_cow.into_owned());
            let nat = bs.natural_interval();
            // (`Line::evaluate_point` and an edge's stored interval are NURB parameters: a
            // second STEP-to-NURB conversion would move or mirror a full-length interval.)
            let [mut t0, mut t1] = step_range;
            let slack = 1e-11 * (1.0 + (nat.max() - nat.min()).abs());
            if t0 < nat.min() - slack
                || t0 > nat.max() + slack
                || t1 < nat.min() - slack
                || t1 > nat.max() + slack
            {
                return Ok(None);
            }
            t0 = clamp_range(t0, nat.min(), nat.max());
            t1 = clamp_range(t1, nat.min(), nat.max());
            Ok(Some((bs, [t0, t1])))
        }
        CurveKind::Ellipse(ell) => {
            let mut ell_copy = ell.clone();
            if ell_copy.base().gw_nurb().is_none() {
                ell_copy.make_nurb(k)?;
            }
            let bs = Curve::from(ell_copy.base().clone_exact());
            let nat = bs.natural_interval();
            let slack = 1e-11 * (1.0 + (nat.max() - nat.min()).abs());
            let [t0, t1] = step_range;
            if t0 < nat.min() - slack
                || t0 > nat.max() + slack
                || t1 < nat.min() - slack
                || t1 > nat.max() + slack
            {
                return Ok(None);
            }
            Ok(Some((
                bs,
                [
                    clamp_range(t0, nat.min(), nat.max()),
                    clamp_range(t1, nat.min(), nat.max()),
                ],
            )))
        }
        _ => Ok(None),
    }
}

/// Evaluates an exact sub-interval of edge `e`'s curve as an owned `Curve` over `[min, max]`.
fn subinterval_curve_trimmed(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    sub_step_ivl: [f64; 2],
) -> Result<Option<Curve>> {
    let lo = sub_step_ivl[0].min(sub_step_ivl[1]);
    let hi = sub_step_ivl[0].max(sub_step_ivl[1]);
    if !strictly_lt(lo, hi) {
        return Ok(None);
    }
    let c = curve_of(b, e)?;
    if let CurveKind::Line(_) = c.kind() {
        let p0 = c.evaluate_point(k, lo)?;
        let p1 = c.evaluate_point(k, hi)?;
        return Ok(Line::create_line_segment(3, p0, p1, None)
            .ok()
            .map(Curve::from));
    }
    let Some((mut bs, nr)) = curve_step_to_bspline_and_range(k, c, [lo, hi])? else {
        return Ok(None);
    };
    let n_lo = nr[0].min(nr[1]);
    let n_hi = nr[0].max(nr[1]);
    if !strictly_lt(n_lo, n_hi) {
        return Ok(None);
    }
    let mut ivl = Extent1d::from_min_max(n_lo, n_hi);
    if bs.trim(k, &mut ivl, TrimMode::Notify).is_err() {
        return Ok(None);
    }
    Ok(Some(bs))
}

/// Trims `c` onto the closed sub-interval `[r[0], r[1]]` as a B-spline (or line segment) while
/// preserving its parameterization direction `[tr[0], tr[1]]` corresponding to `r[0] -> r[1]`.
fn trimmed_for_distance(k: &Kernel, c: &Curve, r: [f64; 2]) -> Result<Option<(Curve, [f64; 2])>> {
    let rev = r[0] > r[1];
    let lo = r[0].min(r[1]);
    let hi = r[0].max(r[1]);
    if !strictly_lt(lo, hi) {
        return Ok(None);
    }
    if let CurveKind::Line(_) = c.kind() {
        let p0 = c.evaluate_point(k, r[0])?;
        let p1 = c.evaluate_point(k, r[1])?;
        let Ok(line) = Line::create_line_segment(3, p0, p1, None) else {
            return Ok(None);
        };
        let d = (p1 - p0).length();
        if !d.is_finite() || d == 0.0 {
            return Ok(None);
        }
        return Ok(Some((Curve::from(line), [0.0, d])));
    }
    let Some((mut bs, nr)) = curve_step_to_bspline_and_range(k, c, [lo, hi])? else {
        return Ok(None);
    };
    let n_lo = nr[0].min(nr[1]);
    let n_hi = nr[0].max(nr[1]);
    if !strictly_lt(n_lo, n_hi) {
        return Ok(None);
    }
    let mut ivl = Extent1d::from_min_max(n_lo, n_hi);
    if bs.trim(k, &mut ivl, TrimMode::Notify).is_err() {
        return Ok(None);
    }
    let nat = bs.natural_interval();
    let out_r = if rev {
        [nat.max(), nat.min()]
    } else {
        [nat.min(), nat.max()]
    };
    Ok(Some((bs, out_r)))
}

/// Shifts a curve by `-origin` and maps its active parameter interval onto `[0.0, 1.0]` so
/// `bounds::curves` avoids both rational de Boor cancellation on curves far from the origin and
/// knot-span mapping dependency blowup on tiny sub-intervals with large parameter offsets.
fn normalized_shifted_curve(
    k: &Kernel,
    c: &Curve,
    r: [f64; 2],
    origin: Point3,
) -> Result<Option<(Curve, f64)>> {
    if let CurveKind::Line(_) = c.kind() {
        let p0 = c.evaluate_point(k, r[0])? - origin;
        let p1 = c.evaluate_point(k, r[1])? - origin;
        let p0_pt = Point3::new(p0.x, p0.y, p0.z);
        let p1_pt = Point3::new(p1.x, p1.y, p1.z);
        let cpts = vec![
            CPoint {
                x: p0_pt.x,
                y: p0_pt.y,
                z: p0_pt.z,
                w: NOW,
            },
            CPoint {
                x: p1_pt.x,
                y: p1_pt.y,
                z: p1_pt.z,
                w: NOW,
            },
        ];
        let nurb = Nurbs::new(cpts, 1, vec![0.0, 0.0, 1.0, 1.0])?;
        let shift_err = 8.0
            * f64::EPSILON
            * (origin.x.abs()
                + origin.y.abs()
                + origin.z.abs()
                + p0_pt.x.abs()
                + p0_pt.y.abs()
                + p0_pt.z.abs()
                + p1_pt.x.abs()
                + p1_pt.y.abs()
                + p1_pt.z.abs());
        return Ok(Some((
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false)),
            shift_err,
        )));
    }
    let Some((tc, tr)) = trimmed_for_distance(k, c, r)? else {
        return Ok(None);
    };
    let rev = tr[0] > tr[1];
    let Some(bs) = b_spline_of(&tc) else {
        return Ok(None);
    };
    let mut oriented = Curve::from(bs.clone());
    if rev {
        let nat = oriented.natural_interval();
        if oriented.reverse_parameterization(k, &nat).is_err() {
            return Ok(None);
        }
    }
    let Some(bs_o) = b_spline_of(&oriented) else {
        return Ok(None);
    };
    let nurb = bs_o.nurb_ref()?;
    let knots = nurb.knots();
    let (Some(&u0), Some(&u1)) = (knots.first(), knots.last()) else {
        return Ok(None);
    };
    let span = u1 - u0;
    if !positive(span) {
        return Ok(None);
    }
    let norm_knots: Vec<f64> = knots
        .iter()
        .map(|&u| clamp_range((u - u0) / span, 0.0, 1.0))
        .collect();
    let mut min_w = f64::INFINITY;
    let mut max_coord = origin.x.abs() + origin.y.abs() + origin.z.abs();
    let mut shifted_cpts = Vec::new();
    for q in nurb.cpts() {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) {
            return Ok(None);
        }
        min_w = min_w.min(w);
        max_coord = max_coord.max((q.x / w).abs() + (q.y / w).abs() + (q.z / w).abs());
        shifted_cpts.push(CPoint {
            x: q.x - w * origin.x,
            y: q.y - w * origin.y,
            z: q.z - w * origin.z,
            w: q.w,
        });
    }
    let built = Nurbs::new(shifted_cpts, nurb.degree(), norm_knots)?;
    let shift_err = 8.0 * f64::EPSILON * max_coord / min_w;
    Ok(Some((
        Curve::from(BSplineCurve::from_nurb(built, 3, false)),
        shift_err,
    )))
}

/// Finds a local closest parameter in `[lo, hi]` on `curve` to `target` using coarse uniform
/// scanning followed by golden-section refinement.
fn closest_param_in_range(
    k: &Kernel,
    curve: &Curve,
    lo: f64,
    hi: f64,
    target: Point3,
) -> Result<Option<f64>> {
    if !(lo.is_finite() && hi.is_finite() && hi > lo) {
        return Ok(None);
    }
    let samples = 32_usize;
    let span = hi - lo;
    let mut best_i = 0_usize;
    let mut best_d2 = f64::INFINITY;
    for i in 0..=samples {
        let t = lo + (i as f64 / samples as f64) * span;
        let pt = curve.evaluate_point(k, t)?;
        let diff = pt - target;
        let d2 = diff.dot(diff);
        if d2 < best_d2 {
            best_d2 = d2;
            best_i = i;
        }
    }
    let mut a = if best_i == 0 {
        lo
    } else {
        lo + ((best_i - 1) as f64 / samples as f64) * span
    };
    let mut b = if best_i == samples {
        hi
    } else {
        lo + ((best_i + 1) as f64 / samples as f64) * span
    };
    if !strictly_lt(a, b) {
        return Ok(Some(a));
    }
    let d2_at = |t: f64| -> Result<f64> {
        let diff = curve.evaluate_point(k, t)? - target;
        Ok(diff.dot(diff))
    };
    let mut x1 = a + GOLDEN_INV * (b - a);
    let mut x2 = b - GOLDEN_INV * (b - a);
    let (mut f1, mut f2) = (d2_at(x1)?, d2_at(x2)?);
    for _ in 0..28 {
        if f1 < f2 {
            b = x2;
            x2 = x1;
            f2 = f1;
            x1 = a + GOLDEN_INV * (b - a);
            f1 = d2_at(x1)?;
        } else {
            a = x1;
            x1 = x2;
            f1 = f2;
            x2 = b - GOLDEN_INV * (b - a);
            f2 = d2_at(x2)?;
        }
    }
    let mut best_t = 0.5 * (a + b);
    let mut min_d2 = d2_at(best_t)?;
    for cand in [lo, hi] {
        let dc = d2_at(cand)?;
        if dc < min_d2 {
            min_d2 = dc;
            best_t = cand;
        }
    }
    Ok(Some(clamp_range(best_t, lo, hi)))
}

/// Represents the straight segment between `line_curve`'s endpoints in `target_basis`'s exact
/// B-spline knot vector and degree using Marsden's identity when `line_curve` is a degree-1,
/// two-point spline over `[0, 1]` and `target_basis` is a clamped, uniform-weight B-spline over
/// `[0, 1]`. Enables `bounds::curves` to compute exact control-point differences without
/// parameterization-interval box widening.
fn line_in_spline_basis(line_curve: &Curve, target_basis: &Curve) -> Result<Option<(Curve, f64)>> {
    let (Some(bs_line), Some(bs_target)) = (b_spline_of(line_curve), b_spline_of(target_basis))
    else {
        return Ok(None);
    };
    let nl = bs_line.nurb_ref()?;
    let nt = bs_target.nurb_ref()?;
    if nl.degree() != 1 || nl.cpts().len() != 2 || nt.degree() <= 1 {
        return Ok(None);
    }
    let (Some(cp0), Some(cp1)) = (nl.cpts().first(), nl.cpts().get(1)) else {
        return Ok(None);
    };
    if cp0.w != NOW || cp1.w != NOW {
        return Ok(None);
    }
    let p = nt.degree();
    let n = nt.cpts().len();
    let knots = nt.knots();
    if knots.len() != n.saturating_add(p).saturating_add(1) {
        return Ok(None);
    }
    let clamped_start = knots.get(..=p).is_some_and(|s| s.iter().all(|&u| u == 0.0));
    let clamped_end = knots.get(n..).is_some_and(|s| s.iter().all(|&u| u == 1.0));
    if !clamped_start || !clamped_end {
        return Ok(None);
    }
    let Some(w0) = nt.cpts().first().map(|q| q.w) else {
        return Ok(None);
    };
    if w0 != NOW && !positive(w0) {
        return Ok(None);
    }
    if !nt.cpts().iter().all(|q| q.w == w0) {
        return Ok(None);
    }
    let p0 = Point3::new(cp0.x, cp0.y, cp0.z);
    let p1 = Point3::new(cp1.x, cp1.y, cp1.z);
    let d = p1 - p0;
    let w_scale = if w0 == NOW { 1.0 } else { w0 };
    let mut cpts = Vec::new();
    let mut max_abs = p0.x.abs() + p0.y.abs() + p0.z.abs() + p1.x.abs() + p1.y.abs() + p1.z.abs();
    for i in 0..n {
        let Some(span_knots) = knots.get(i + 1..i + 1 + p) else {
            return Ok(None);
        };
        let g = clamp_range(span_knots.iter().sum::<f64>() / p as f64, 0.0, 1.0);
        let q = p0 + d * g;
        max_abs = max_abs.max(q.x.abs() + q.y.abs() + q.z.abs());
        cpts.push(CPoint {
            x: w_scale * q.x,
            y: w_scale * q.y,
            z: w_scale * q.z,
            w: w0,
        });
    }
    let built = Nurbs::new(cpts, p, knots.to_vec())?;
    let err = 16.0 * (p as f64) * f64::EPSILON * max_abs;
    Ok(Some((
        Curve::from(BSplineCurve::from_nurb(built, 3, false)),
        err,
    )))
}

/// Computes an outward-rounded upper bound on the bidirectional curve distance between `(c1, r1)`
/// and `(c2, r2)`, falling back to a certified monotone piecewise correspondence when the two
/// curves differ only in parameterization speed and a uniform correspondence exceeds `tol`.
fn bounded_curve_distance_within(
    k: &Kernel,
    c1: &Curve,
    r1: [f64; 2],
    c2: &Curve,
    r2: [f64; 2],
    tol: f64,
) -> Result<Option<f64>> {
    if let Ok(origin) = c1.evaluate_point(k, r1[0]) {
        let origin_pt = Point3::new(origin.x, origin.y, origin.z);
        if let (Some((mut sc1, mut err1)), Some((mut sc2, mut err2))) = (
            normalized_shifted_curve(k, c1, r1, origin_pt)?,
            normalized_shifted_curve(k, c2, r2, origin_pt)?,
        ) {
            if let Some((elev, e_err)) = line_in_spline_basis(&sc1, &sc2)? {
                sc1 = elev;
                err1 += e_err;
            } else if let Some((elev, e_err)) = line_in_spline_basis(&sc2, &sc1)? {
                sc2 = elev;
                err2 += e_err;
            }
            if let Ok(d) = bounds::curves(&sc1, [0.0, 1.0], &sc2, [0.0, 1.0]) {
                if d.is_finite() {
                    let direct = crate::geom::certified::next_up(d + err1 + err2);
                    if within(direct, tol) {
                        return Ok(Some(direct));
                    }
                    if let Some(reparam) =
                        certified_piecewise_curve_distance(k, &sc1, &sc2, err1 + err2, tol)?
                    {
                        return Ok(Some(reparam.min(direct)));
                    }
                    return Ok(Some(direct));
                }
            }
        }
    }
    if let Ok(d) = bounds::curves(c1, r1, c2, r2) {
        if d.is_finite() {
            return Ok(Some(d));
        }
    }
    let Some((bc1, br1)) = curve_step_to_bspline_and_range(k, c1, r1)? else {
        return Ok(None);
    };
    let Some((bc2, br2)) = curve_step_to_bspline_and_range(k, c2, r2)? else {
        return Ok(None);
    };
    Ok(match bounds::curves(&bc1, br1, &bc2, br2) {
        Ok(d) if d.is_finite() => Some(d),
        _ => None,
    })
}

/// Bounds the distance between normalized `[0, 1]` curves `sc1` and `sc2` via an adaptive
/// strictly monotone piecewise pairing `(u_i, v_i)` covering `[0, 1]` on both curves, so every
/// sub-piece `[u_i, u_{i+1}] x [v_i, v_{i+1}]` is interval-certified via `bounds::curves`.
fn certified_piecewise_curve_distance(
    k: &Kernel,
    sc1: &Curve,
    sc2: &Curve,
    shift_err: f64,
    tol: f64,
) -> Result<Option<f64>> {
    const INIT_N: usize = 32;
    const MAX_DEPTH: u32 = 4;
    const MAX_PIECES: usize = 2048;

    let mut us = Vec::new();
    let mut vs = Vec::new();
    us.push(0.0);
    vs.push(0.0);
    let mut v_prev = 0.0_f64;
    for i in 1..INIT_N {
        k.check_cancelled(OP)?;
        let u = i as f64 / INIT_N as f64;
        let pt = sc1.evaluate_point(k, u)?;
        let rem = (INIT_N - i) as f64;
        let v_lo = v_prev + 1e-6;
        let v_hi = 1.0 - rem * 1e-6;
        if !strictly_lt(v_lo, v_hi) {
            return Ok(None);
        }
        let v_raw = closest_param_in_range(k, sc2, v_lo, v_hi, pt)?.unwrap_or(0.5 * (v_lo + v_hi));
        let v = clamp_range(v_raw, v_lo, v_hi);
        us.push(u);
        vs.push(v);
        v_prev = v;
    }
    us.push(1.0);
    vs.push(1.0);

    let mut stack: Vec<(f64, f64, f64, f64, u32)> = Vec::new();
    for i in (0..INIT_N).rev() {
        if let (Some(&ua), Some(&ub), Some(&va), Some(&vb)) =
            (us.get(i), us.get(i + 1), vs.get(i), vs.get(i + 1))
        {
            stack.push((ua, ub, va, vb, 0));
        }
    }

    let mut worst = 0.0_f64;
    let mut pieces = 0_usize;
    while let Some((ua, ub, va, vb, depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        pieces += 1;
        if pieces > MAX_PIECES {
            return Ok(None);
        }
        let Ok(d) = bounds::curves(sc1, [ua, ub], sc2, [va, vb]) else {
            return Ok(None);
        };
        if !d.is_finite() {
            return Ok(None);
        }
        let mut bound = crate::geom::certified::next_up(d + shift_err);
        if within(bound, tol) {
            worst = worst.max(bound);
            continue;
        }
        if depth >= 2 {
            if let Ok(local_orig) = sc1.evaluate_point(k, ua) {
                let lo_pt = Point3::new(local_orig.x, local_orig.y, local_orig.z);
                if let (Some((sub1, e1)), Some((sub2, e2))) = (
                    normalized_shifted_curve(k, sc1, [ua, ub], lo_pt)?,
                    normalized_shifted_curve(k, sc2, [va, vb], lo_pt)?,
                ) {
                    if let Ok(d_sub) = bounds::curves(&sub1, [0.0, 1.0], &sub2, [0.0, 1.0]) {
                        if d_sub.is_finite() {
                            let local_bound =
                                crate::geom::certified::next_up(d_sub + shift_err + e1 + e2);
                            bound = bound.min(local_bound);
                            if within(bound, tol) {
                                worst = worst.max(bound);
                                continue;
                            }
                        }
                    }
                }
            }
        }
        if depth >= MAX_DEPTH || (ub - ua) <= 1e-9 || (vb - va) <= 1e-9 {
            return Ok(Some(bound));
        }
        let um = 0.5 * (ua + ub);
        let eps_v = 1e-6 * (vb - va);
        let v_lo = va + eps_v;
        let v_hi = vb - eps_v;
        if !(um > ua && um < ub && v_lo < v_hi) {
            return Ok(Some(bound));
        }
        let pt_m = sc1.evaluate_point(k, um)?;
        let vm = clamp_range(
            closest_param_in_range(k, sc2, v_lo, v_hi, pt_m)?.unwrap_or(0.5 * (va + vb)),
            v_lo,
            v_hi,
        );
        stack.push((um, ub, vm, vb, depth + 1));
        stack.push((ua, um, va, vm, depth + 1));
    }
    Ok(Some(worst))
}

/// Computes certified curve-to-face gap bounds for `c` over `step_range` against every face in
/// `faces`, requiring every gap to be at most `GAP_SHARE * tol`.
fn face_gaps_for_curve(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    c: &Curve,
    step_range: [f64; 2],
    tol: f64,
) -> Result<Option<Vec<(FaceId, f64)>>> {
    let Some((bc, br)) = curve_step_to_bspline_and_range(k, c, step_range)? else {
        return Ok(None);
    };
    let Some(bs) = b_spline_of(&bc) else {
        return Ok(None);
    };
    let range = [br[0].min(br[1]), br[0].max(br[1])];
    let mut gaps = Vec::new();
    let mut seen = BTreeSet::new();
    for &f in faces {
        if !seen.insert(f) {
            continue;
        }
        let limit = GAP_SHARE * tol;
        let gap_opt = if let Some(g) =
            curve_face_gap_bound_within(k, b, f, bs, range, tol / 100.0, [limit, limit])?
        {
            Some(g)
        } else {
            // On unbounded analytic faces (planes, cylinders), a moved endpoint within tolerance
            // may drop slightly past the cached `uv_domain` even though it remains within `limit`
            // of the underlying surface.
            let rec = b.face(f)?;
            match rec
                .surface
                .as_ref()
                .map(crate::surface::surface::Surface::kind)
            {
                Some(SurfaceKind::Plane(_) | SurfaceKind::Cone(_)) => {
                    let mut dom = rec.uv_domain;
                    dom.expand_absolute(tol.max(1e-3));
                    if let Some(surf) = rec.surface.as_ref() {
                        curve_surface_gap_bound_within(
                            k,
                            surf,
                            &dom,
                            bs,
                            range,
                            tol / 100.0,
                            [limit, limit],
                        )?
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };
        let Some(g) = gap_opt else {
            return Ok(None);
        };
        if !within(g, limit) {
            return Ok(None);
        }
        gaps.push((f, g));
    }
    Ok(Some(gaps))
}

/// Computes a certified re-ended curve for edge `n` at `at_start` (`true`) or end (`false`) onto
/// `p`, supporting `Line`, `BSpline`, and `Ellipse`/`Circle`.
fn re_ended_any(
    k: &Kernel,
    b: &Brep,
    n: EdgeId,
    at_start: bool,
    p: Point3,
) -> Result<Option<Curve>> {
    let c = curve_of(b, n)?;
    let ivl = edge::interval(b, n)?;
    if let CurveKind::Line(_) = c.kind() {
        let (start, end) = if at_start {
            (p, c.evaluate_point(k, ivl.max())?)
        } else {
            (c.evaluate_point(k, ivl.min())?, p)
        };
        return Ok(Line::create_line_segment(3, start, end, None)
            .ok()
            .map(Curve::from));
    }
    let mut t = if let Some(t) = edge::create_trimmed_nurbs_curve(k, b, n)? {
        t
    } else {
        let Some(trimmed) = subinterval_curve_trimmed(k, b, n, [ivl.min(), ivl.max()])? else {
            return Ok(None);
        };
        trimmed
    };
    let CurveKind::BSpline(s) = t.kind_mut() else {
        return Ok(None);
    };
    let count = s.control_points()?.len();
    let Some(last) = count.checked_sub(1) else {
        return Ok(None);
    };
    let index = if at_start { 0 } else { last };
    let (_, w) = s.control_point(ControlPointForm::EuclideanRational, index)?;
    if !positive(w) {
        return Ok(None);
    }
    s.set_control_point(ControlPointForm::EuclideanRational, index, p, w)?;
    Ok(Some(t))
}

/// Builds a midpoint blend curve running from `p_start` to `p_end` between `c1` (oriented over
/// `r1 = [r1_start, r1_end]`) and `c2` (oriented over `r2 = [r2_start, r2_end]`).
#[cfg(test)]
fn midline_curve(
    k: &Kernel,
    c1: &Curve,
    r1: [f64; 2],
    c2: &Curve,
    r2: [f64; 2],
    p_start: Point3,
    p_end: Point3,
) -> Result<Option<Curve>> {
    midline_curve_with_blend(k, c1, r1, c2, r2, p_start, p_end, 0.5)
}

/// Builds a blend curve running from `p_start` to `p_end` shifting the template control polygon by
/// `blend * (other - template)`. For degree >= 2 clamped Bézier spans whose interior basis value is
/// `< 1`, `blend > 0.5` compensates for control-point shrinkage near the midpoint.
fn midline_curve_with_blend(
    k: &Kernel,
    c1: &Curve,
    r1: [f64; 2],
    c2: &Curve,
    r2: [f64; 2],
    p_start: Point3,
    p_end: Point3,
    blend: f64,
) -> Result<Option<Curve>> {
    if matches!(c1.kind(), CurveKind::Line(_)) && matches!(c2.kind(), CurveKind::Line(_)) {
        return Ok(Line::create_line_segment(3, p_start, p_end, None)
            .ok()
            .map(Curve::from));
    }
    let Some((mut bs1, nr1)) = curve_step_to_bspline_and_range(k, c1, r1)? else {
        return Ok(None);
    };
    let Some((mut bs2, nr2)) = curve_step_to_bspline_and_range(k, c2, r2)? else {
        return Ok(None);
    };
    let mut t1_ivl = Extent1d::from_min_max(nr1[0].min(nr1[1]), nr1[0].max(nr1[1]));
    let mut t2_ivl = Extent1d::from_min_max(nr2[0].min(nr2[1]), nr2[0].max(nr2[1]));
    if bs1.trim(k, &mut t1_ivl, TrimMode::Notify).is_err()
        || bs2.trim(k, &mut t2_ivl, TrimMode::Notify).is_err()
    {
        return Ok(None);
    }
    let bs1_nat = bs1.natural_interval();
    if nr1[0] > nr1[1] && bs1.reverse_parameterization(k, &bs1_nat).is_err() {
        return Ok(None);
    }
    let bs2_nat = bs2.natural_interval();
    if nr2[0] > nr2[1] && bs2.reverse_parameterization(k, &bs2_nat).is_err() {
        return Ok(None);
    }
    let prefer_second =
        matches!(c1.kind(), CurveKind::Line(_)) && !matches!(c2.kind(), CurveKind::Line(_));
    let (template, other) = if prefer_second {
        (&bs2, &bs1)
    } else {
        (&bs1, &bs2)
    };
    let Some(t_bs) = b_spline_of(template) else {
        return Ok(None);
    };
    let nurb = t_bs.nurb_ref()?;
    let deg = nurb.degree();
    let knots = nurb.knots();
    let cpts = nurb.cpts();
    if deg == 0 || cpts.len() < 2 {
        return Ok(None);
    }
    let u_min = knots.first().copied().unwrap_or(0.0);
    let u_max = knots.last().copied().unwrap_or(1.0);
    let u_span = u_max - u_min;
    if !positive(u_span) {
        return Ok(None);
    }
    let o_nat = other.natural_interval();
    let o_span = o_nat.max() - o_nat.min();
    if !positive(o_span) {
        return Ok(None);
    }

    let last_idx = cpts.len() - 1;
    let mut o_lo = o_nat.min();
    let mut out_cpts = Vec::new();
    for (i, q) in cpts.iter().enumerate() {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) {
            return Ok(None);
        }
        let p = if i == 0 {
            p_start
        } else if i == last_idx {
            p_end
        } else {
            let mut greville = 0.0;
            for j in 1..=deg {
                let Some(&uk) = knots.get(i + j) else {
                    return Ok(None);
                };
                greville += uk;
            }
            let tg = clamp_range(greville / deg as f64, u_min, u_max);
            let tp = template.evaluate_point(k, tg)?;
            let ot = closest_param_in_range(k, other, o_lo, o_nat.max(), tp)?
                .unwrap_or_else(|| 0.5 * (o_lo + o_nat.max()));
            o_lo = clamp_range(ot, o_lo, o_nat.max());
            let op = other.evaluate_point(k, ot)?;
            let delta = (op - tp) * blend;
            Point3::new(q.x / w + delta.x, q.y / w + delta.y, q.z / w + delta.z)
        };
        if q.w == NOW {
            out_cpts.push(CPoint {
                x: p.x,
                y: p.y,
                z: p.z,
                w: NOW,
            });
        } else {
            out_cpts.push(CPoint {
                x: p.x * w,
                y: p.y * w,
                z: p.z * w,
                w,
            });
        }
    }
    let built = Nurbs::new(out_cpts, deg, knots.to_vec())?;
    Ok(Some(Curve::from(BSplineCurve::from_nurb(built, 3, false))))
}

/// Planar trim curve matching `c` mapped onto `f`'s affine plane map, also expanding `f`'s plane
/// `uv_domain` if needed to enclose the mapped control points.
fn planar_trim_with_domain(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    c: &Curve,
    step_interval: Extent1d,
) -> Result<Option<Curve>> {
    let rec = b.face(f)?;
    let Some(surface) = rec.surface.as_ref() else {
        return Ok(None);
    };
    let Some(map) = plane_map(k, surface, &rec.uv_domain)? else {
        return Ok(None);
    };
    let bs_cow;
    let Some((converted, nr)) =
        curve_step_to_bspline_and_range(k, c, [step_interval.min(), step_interval.max()])?
    else {
        return Ok(None);
    };
    let c_nat = converted.natural_interval();
    let needs_trim = (nr[0].min(nr[1]) - c_nat.min()).abs() > 1e-12
        || (c_nat.max() - nr[0].max(nr[1])).abs() > 1e-12;
    let bs_curve = if !needs_trim && b_spline_of(&converted).is_some() {
        bs_cow = converted;
        &bs_cow
    } else {
        let mut trimmed = converted;
        let mut ivl = Extent1d::from_min_max(nr[0].min(nr[1]), nr[0].max(nr[1]));
        if trimmed.trim(k, &mut ivl, TrimMode::Notify).is_err() {
            return Ok(None);
        }
        bs_cow = trimmed;
        &bs_cow
    };
    let Some(trim) =
        super::tolerance_defects::planar_trim_over(k, bs_curve, bs_curve.natural_interval(), &map)?
    else {
        return Ok(None);
    };
    grow_plane_domain_for_trim(b, f, &trim)?;
    Ok(Some(trim))
}

/// Rebuilds all UV trims of edge `e` using exact planar projection (growing plane UV domains when
/// needed) and `get_or_create_uv_trim_curve` on curved faces.
fn remake_trims_certified(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    gaps: &[(FaceId, f64)],
) -> Result<()> {
    for eu in edge::edgeuses(b, e, None, None)? {
        eu1::delete_uv_trim_curve(b, eu)?;
    }
    let e_ivl = edge::interval(b, e)?;
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::uv_trim_curve(b, eu)?.0.is_some() {
            continue;
        }
        let Some(f) = eu1::face(b, eu)? else {
            continue;
        };
        let curve = curve_of(b, e)?.clone();
        if let Some(trim) = planar_trim_with_domain(k, b, f, &curve, e_ivl)? {
            let gap = gaps
                .iter()
                .find(|(g, _)| *g == f)
                .map(|(_, d)| *d)
                .ok_or_else(|| invalid("a trim on a face whose gap was not certified"))?;
            eu1::set_uv_trim_curve(
                b,
                eu,
                eu1::UvTrimCurveArg::New(Box::new(trim)),
                gap,
                true,
                None,
            )?;
        } else {
            eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
        }
    }
    Ok(())
}

/// Checks whether a 2D trim curve on `eu` is degenerate (zero span, non-finite, missing UV box, or
/// smaller than `TRIM_DEGEN_LEN` while the edge's 3D curve spans much more than its tolerance).
fn is_trim_degenerate(k: &Kernel, b: &Brep, e: EdgeId, eu: EdgeuseId) -> Result<bool> {
    let (Some(trim), _) = eu1::uv_trim_curve(b, eu)? else {
        return Ok(false);
    };
    let ivl = trim.natural_interval();
    let (t0, t1) = (ivl.min(), ivl.max());
    if !t0.is_finite() || !t1.is_finite() || !strictly_lt(t0, t1) {
        return Ok(true);
    }
    let p0 = trim.evaluate_point(k, t0)?;
    let pm = trim.evaluate_point(k, 0.5 * (t0 + t1))?;
    let p1 = trim.evaluate_point(k, t1)?;
    let uv_len = (pm - p0).length() + (p1 - pm).length();
    if !uv_len.is_finite() || uv_len < TRIM_DEGEN_LEN {
        let e_ivl = edge::interval(b, e)?;
        let c = curve_of(b, e)?;
        let len_3d = c.approximate_length(k, &e_ivl, 4, false)?.0;
        if len_3d > b.edge(e)?.tolerance {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Rebuilds degenerate planar/curved UV trims on otherwise valid edges when certified without
/// tolerance growth.
fn rebuild_degenerate_trims_on_valid_edges(
    k: &mut Kernel,
    b: &mut Brep,
    healed: &mut Healed,
) -> Result<bool> {
    let mut rebuilt_any = false;
    let edges = p1::edges(b, None)?;
    for e in edges {
        k.check_cancelled(OP)?;
        if b.edge(e).is_err() {
            continue;
        }
        let mut has_degen = false;
        let mut faces = Vec::new();
        for eu in edge::edgeuses(b, e, None, None)? {
            if is_trim_degenerate(k, b, e, eu)? {
                has_degen = true;
            }
            if let Some(f) = eu1::face(b, eu)? {
                faces.push(f);
            }
        }
        if !has_degen || faces.is_empty() {
            continue;
        }
        let tol = edge::tolerance(b, e)?;
        let e_ivl = edge::interval(b, e)?;
        let c = curve_of(b, e)?.clone();
        let Some(gaps) = face_gaps_for_curve(k, b, &faces, &c, [e_ivl.min(), e_ivl.max()], tol)?
        else {
            continue;
        };
        let done = try_with_rollback(k, b, 0.0, 0.0, &faces, |k, b| {
            remake_trims_certified(k, b, e, &gaps)?;
            for eu in edge::edgeuses(b, e, None, None)? {
                if is_trim_degenerate(k, b, e, eu)? {
                    return Ok(false);
                }
            }
            Ok(true)
        })?;
        if done {
            healed.partial_rebuilt_trims += 1;
            rebuilt_any = true;
        }
    }
    Ok(rebuilt_any)
}

/// Returns the two uses of `e` that are not on face `f` when `e` has four uses (two on `f`, two
/// on one distinct face `other`).
fn other_face_edge_uses(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<[EdgeuseId; 2]>> {
    let list = &b.edge(e)?.edgeuses;
    if list.len() != 4 {
        return Ok(None);
    }
    let mut rest = Vec::new();
    for &eu in list {
        if eu1::face(b, eu)? != Some(f) {
            rest.push(eu);
        }
    }
    let [first, second] = rest[..] else {
        return Ok(None);
    };
    let other = eu1::face(b, first)?;
    if other.is_none() || other != eu1::face(b, second)? || other == Some(f) {
        return Ok(None);
    }
    Ok(Some([first, second]))
}

/// Unlinks a set of edgeuses from their loopuse rings, vertexuse lists, and edge radial lists,
/// updating `loop.edges` for `loop_id` (`lu0`) and removing edgeuse/vertexuse records.
fn unlink_edgeuses_from_loop(
    b: &mut Brep,
    loop_id: LoopId,
    lu0: LoopuseId,
    unlink_eus: &[EdgeuseId],
) -> Result<()> {
    for &eu in unlink_eus {
        b.edgeuse_mut(eu)?.uv_trim_curve = None;
        let eu_cw = eu1::cw_edgeuse(b, eu)?.ok_or_else(|| null_deref("edge use without CW"))?;
        let eu_ccw = eu1::ccw_edgeuse(b, eu)?.ok_or_else(|| null_deref("edge use without CCW"))?;
        let lu = eu1::loopuse(b, eu)?.ok_or_else(|| null_deref("edge use without loop use"))?;
        if b.loopuse(lu)?.start == LoopuseStart::Edgeuse(Some(eu)) {
            b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(eu_cw));
        }
        b.edgeuse_mut(eu_cw)?.ccw = Some(eu_ccw);
        b.edgeuse_mut(eu_ccw)?.cw = Some(eu_cw);

        let vu = eu1::vertexuse(b, eu)?.ok_or_else(|| null_deref("edge use without vertex use"))?;
        let v = vertexuse::vertex(b, vu)?.ok_or_else(|| null_deref("vertex use without vertex"))?;
        let e = eu1::edge(b, eu)?.ok_or_else(|| null_deref("edge use without edge"))?;
        b.edge_mut(e)?.edgeuses.retain(|&x| x != eu);
        b.vertex_mut(v)?.vertexuses.retain(|&x| x != vu);
        b.remove_edgeuse_record(eu)?;
        b.remove_vertexuse_record(vu)?;
    }

    let mut remaining = Vec::new();
    for eu in lu1::edgeuses(b, lu0, None, None)? {
        let rec = b.edgeuse(eu)?;
        remaining.push(LoopEdge {
            edge: rec
                .edge
                .ok_or_else(|| null_deref("loop edgeuse without edge"))?,
            forward: rec.orientation == OrientType::Same,
        });
    }
    b.loop_mut(loop_id)?.edges = remaining;
    Ok(())
}

/// Destroys vertex `v` if no vertexuses or edges reference it any more.
fn destroy_orphan_vertex(b: &mut Brep, env: &mut NotifyEnv<'_>, v: VertexId) -> Result<()> {
    if !b.vertex(v)?.vertexuses.is_empty() || !vertex::edges(b, v, None)?.is_empty() {
        return Ok(());
    }
    let vref = (env.key_of)(EntityRef::Vertex(v));
    let key_of = env.key_of;
    ignore_soft(vertex::notify(
        b,
        v,
        &mut *env.records,
        &mut *env.attributes,
        env.context.as_deref_mut(),
        NotifyOperation::Destruction,
        vref,
        [Some(vref), None, None],
        &|vu| key_of(EntityRef::Vertexuse(vu)),
    ))?;
    b.remove_from_vertex_list(v);
    b.remove_vertex_record(v)?;
    Ok(())
}

/// Moves all vertexuses and edge references from `del_vertex` onto `survivor`, then destroys
/// `del_vertex`. Requires `survivor != del_vertex` and no edge referencing both after merge unless
/// immediately folded.
fn merge_vertex_into(
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    survivor: VertexId,
    del_vertex: VertexId,
) -> Result<()> {
    if survivor == del_vertex {
        return Ok(());
    }
    for vu in vertex::vertexuses(b, del_vertex)? {
        b.vertex_mut(del_vertex)?.vertexuses.retain(|&x| x != vu);
        b.vertex_mut(survivor)?.vertexuses.push(vu);
        let v_rec = b.vertexuse_mut(vu)?;
        v_rec.vertex = Some(survivor);
        v_rec.vertex_face_gap.reset();
        v_rec.vertex_edge_gap.reset();
    }
    for e in vertex::edges(b, survivor, None)? {
        let verts = &mut b.edge_mut(e)?.vertices;
        for slot in verts.iter_mut() {
            if *slot == del_vertex {
                *slot = survivor;
            }
        }
    }
    destroy_orphan_vertex(b, env, del_vertex)?;
    Ok(())
}

/// Collects the four edgeuses (two on `lu0`, two on `lu1`) belonging to consecutive pair `(eu_a,
/// eu_b)` on `face`'s `loop_id`, plus the loopuse pair `(lu0, lu1)`.
fn collect_pair_edgeuses(
    b: &Brep,
    face: FaceId,
    loop_id: LoopId,
    e_a: EdgeId,
    e_b: EdgeId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
) -> Result<Option<(LoopuseId, LoopuseId, [EdgeuseId; 4])>> {
    let (lu0, Some(lu1)) = lu1::loop_loopuses(b, loop_id)? else {
        return Ok(None);
    };
    if eu1::loopuse(b, eu_a)? != Some(lu0) || eu1::loopuse(b, eu_b)? != Some(lu0) {
        return Ok(None);
    }
    let Some(m_a) = eu1::mate(b, eu_a)? else {
        return Ok(None);
    };
    let Some(m_b) = eu1::mate(b, eu_b)? else {
        return Ok(None);
    };
    if m_a == eu_a || m_b == eu_b {
        return Ok(None);
    }
    if eu1::loopuse(b, m_a)? != Some(lu1) || eu1::loopuse(b, m_b)? != Some(lu1) {
        return Ok(None);
    }
    let eus0 = lu1::edgeuses(b, lu0, None, None)?;
    let eus1 = lu1::edgeuses(b, lu1, None, None)?;
    if eus0.len() < 4 || eus1.len() < 4 {
        return Ok(None);
    }
    // Both mates must also be consecutive in lu1 (`m_b` followed CCW by `m_a`).
    if eu1::ccw_edgeuse(b, m_b)? != Some(m_a) && eu1::ccw_edgeuse(b, m_a)? != Some(m_b) {
        return Ok(None);
    }
    for eu in [eu_a, eu_b, m_a, m_b] {
        if eu1::face(b, eu)? != Some(face) {
            return Ok(None);
        }
        let e = eu1::edge(b, eu)?;
        if e != Some(e_a) && e != Some(e_b) {
            return Ok(None);
        }
    }
    Ok(Some((lu0, lu1, [eu_a, eu_b, m_a, m_b])))
}

/// Folds an equal-endpoint consecutive pair `(eu_a, eu_b)` where both `e_a` and `e_b` bound the
/// exact same two faces (`face` and `other_face`): removes both edges from both faces' loops,
/// destroys `e_a` and `e_b`, and cleans up any orphaned tip vertex.
fn fold_mutual_slit_pair(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
) -> Result<Option<f64>> {
    let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(None);
    };
    if e_a == e_b {
        return Ok(None);
    }
    let (Some(sa), Some(ea)) = edge::start_end_vertices(b, e_a)? else {
        return Ok(None);
    };
    let (Some(sb), Some(eb)) = edge::start_end_vertices(b, e_b)? else {
        return Ok(None);
    };
    if sa == ea || !((sa == sb && ea == eb) || (sa == eb && ea == sb)) {
        return Ok(None);
    }

    let (Some(rest_a), Some(rest_b)) = (
        other_face_edge_uses(b, e_a, face)?,
        other_face_edge_uses(b, e_b, face)?,
    ) else {
        return Ok(None);
    };
    let Some(other_face) = eu1::face(b, rest_a[0])? else {
        return Ok(None);
    };
    if eu1::face(b, rest_b[0])? != Some(other_face) || other_face == face {
        return Ok(None);
    }

    let Some(luo_a) = eu1::loopuse(b, rest_a[0])? else {
        return Ok(None);
    };
    let Some(other_loop_id) = lu1::loop_(b, luo_a)? else {
        return Ok(None);
    };
    let (olo0, Some(olo1)) = lu1::loop_loopuses(b, other_loop_id)? else {
        return Ok(None);
    };
    let (other_eu_a, other_eu_b) = if eu1::loopuse(b, rest_a[0])? == Some(olo0) {
        (
            rest_a[0],
            if eu1::loopuse(b, rest_b[0])? == Some(olo0) {
                rest_b[0]
            } else {
                rest_b[1]
            },
        )
    } else {
        (
            rest_a[1],
            if eu1::loopuse(b, rest_b[0])? == Some(olo0) {
                rest_b[0]
            } else {
                rest_b[1]
            },
        )
    };
    // Verify the two edgeuses on the opposite face are also consecutive in `olo0`.
    let (o_first, o_second) = if eu1::ccw_edgeuse(b, other_eu_a)? == Some(other_eu_b) {
        (other_eu_a, other_eu_b)
    } else if eu1::ccw_edgeuse(b, other_eu_b)? == Some(other_eu_a) {
        (other_eu_b, other_eu_a)
    } else {
        return Ok(None);
    };

    // Orient curves between the same endpoint correspondence before bounding their gap.
    let ivl_a = edge::interval(b, e_a)?;
    let ivl_b = edge::interval(b, e_b)?;
    let r_a = [ivl_a.min(), ivl_a.max()];
    let r_b = if sa == sb {
        [ivl_b.min(), ivl_b.max()]
    } else {
        [ivl_b.max(), ivl_b.min()]
    };
    let tol = edge::tolerance(b, e_a)?.max(edge::tolerance(b, e_b)?);
    let Some(dist) =
        bounded_curve_distance_within(k, curve_of(b, e_a)?, r_a, curve_of(b, e_b)?, r_b, tol)?
    else {
        return Ok(None);
    };
    if !within(dist, tol) {
        return Ok(None);
    }

    let Some((lu0, _lu1, face_eus)) =
        collect_pair_edgeuses(b, face, loop_id, e_a, e_b, eu_a, eu_b)?
    else {
        return Ok(None);
    };
    let Some((_, _, other_eus)) =
        collect_pair_edgeuses(b, other_face, other_loop_id, e_a, e_b, o_first, o_second)?
    else {
        return Ok(None);
    };
    let _ = olo1;

    ignore_soft(face3::notify(
        b,
        face,
        env,
        None,
        NotifyOperation::PreEdit,
        [Some((env.key_of)(EntityRef::Face(face))), None, None],
    ))?;
    ignore_soft(face3::notify(
        b,
        other_face,
        env,
        None,
        NotifyOperation::PreEdit,
        [Some((env.key_of)(EntityRef::Face(other_face))), None, None],
    ))?;

    unlink_edgeuses_from_loop(b, loop_id, lu0, &face_eus)?;
    unlink_edgeuses_from_loop(b, other_loop_id, olo0, &other_eus)?;

    b.edge_mut(e_a)?.edgeuses.clear();
    b.edge_mut(e_b)?.edgeuses.clear();
    edge::destroy(k, b, e_a, env)?;
    edge::destroy(k, b, e_b, env)?;
    destroy_orphan_vertex(b, env, sa)?;
    destroy_orphan_vertex(b, env, ea)?;

    Ok(Some(dist))
}

/// Certified plan to stitch `other_keep` and `other_drop` together across `face` by absorbing
/// edge `gone` into `keep`.
struct ThreeFaceStitchPlan {
    keep: EdgeId,
    gone: EdgeId,
    other_keep: FaceId,
    other_drop: FaceId,
    rest_keep: [EdgeuseId; 2],
    drop_pair: [EdgeuseId; 2],
    primary: OrientType,
    keep_tol: f64,
    new_curve: Curve,
    need_replace_curve: bool,
    new_gaps: Vec<(FaceId, f64)>,
    bound: f64,
}

/// Plans and certifies stitching `(e_a, e_b)` across `face` onto one edge, verifying radial/shell
/// manifold consistency, bidirectional curve coincidence within `keep_tol`, and face gaps within
/// `GAP_SHARE * keep_tol`.
fn plan_three_face_stitch(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    e_a: EdgeId,
    e_b: EdgeId,
    allow_midline: bool,
    pair_tol_limit: Option<f64>,
) -> Result<Option<ThreeFaceStitchPlan>> {
    if e_a == e_b {
        return Ok(None);
    }
    let (Some(sa), Some(ea)) = edge::start_end_vertices(b, e_a)? else {
        return Ok(None);
    };
    let (Some(sb), Some(eb)) = edge::start_end_vertices(b, e_b)? else {
        return Ok(None);
    };
    if sa == ea || !((sa == sb && ea == eb) || (sa == eb && ea == sb)) {
        return Ok(None);
    }

    let tol_a = edge::tolerance(b, e_a)?;
    let tol_b = edge::tolerance(b, e_b)?;
    let mut candidates = Vec::new();
    if tol_a >= tol_b {
        candidates.push((e_a, e_b));
    }
    if tol_b >= tol_a {
        candidates.push((e_b, e_a));
    }

    let ivl_a = edge::interval(b, e_a)?;
    let ivl_b = edge::interval(b, e_b)?;

    for (keep, gone) in candidates {
        let (Some(rest_keep), Some(rest_drop)) = (
            other_face_edge_uses(b, keep, face)?,
            other_face_edge_uses(b, gone, face)?,
        ) else {
            continue;
        };
        let Some(other_keep) = eu1::face(b, rest_keep[0])? else {
            continue;
        };
        let Some(other_drop) = eu1::face(b, rest_drop[0])? else {
            continue;
        };
        if other_keep == other_drop || other_keep == face || other_drop == face {
            continue;
        }

        let primary = eu1::orientation(b, rest_keep[0])?;
        let drop_pair = if eu1::orientation(b, rest_drop[0])? == primary {
            rest_drop
        } else {
            [rest_drop[1], rest_drop[0]]
        };
        let (s_k, e_k) = edge::start_end_vertices(b, keep)?;
        let (s_g, e_g) = edge::start_end_vertices(b, gone)?;
        let same_dir = (s_k, e_k) == (s_g, e_g);
        let (Some(r_keep), Some(r_drop)) =
            (eu1::radial(b, rest_keep[0])?, eu1::radial(b, drop_pair[0])?)
        else {
            continue;
        };
        let target_drop = if same_dir { drop_pair[1] } else { drop_pair[0] };
        let mate_drop = if same_dir { drop_pair[0] } else { drop_pair[1] };
        let radial_ok = eu1::face(b, r_keep)? == Some(face)
            && eu1::face(b, r_drop)? == Some(face)
            && if same_dir {
                eu1::faceuse(b, r_keep)? != eu1::faceuse(b, r_drop)?
            } else {
                eu1::faceuse(b, r_keep)? == eu1::faceuse(b, r_drop)?
            }
            && eu1::shell(b, rest_keep[0])? == eu1::shell(b, target_drop)?
            && eu1::shell(b, rest_keep[1])? == eu1::shell(b, mate_drop)?;
        if eu1::orientation(b, drop_pair[0])? != primary
            || eu1::orientation(b, rest_keep[1])? == primary
            || eu1::orientation(b, drop_pair[1])? == primary
            || !radial_ok
        {
            continue;
        }

        let keep_tol = edge::tolerance(b, keep)?;
        let pair_limit = pair_tol_limit.unwrap_or(keep_tol).max(keep_tol);
        let ivl_k = if keep == e_a { ivl_a } else { ivl_b };
        let ivl_g = if gone == e_a { ivl_a } else { ivl_b };
        let rk = [ivl_k.min(), ivl_k.max()];
        let rg = if s_k == s_g {
            [ivl_g.min(), ivl_g.max()]
        } else {
            [ivl_g.max(), ivl_g.min()]
        };

        let c_keep = curve_of(b, keep)?.clone();
        let c_gone = curve_of(b, gone)?.clone();
        let Some(pair_dist) =
            bounded_curve_distance_within(k, &c_keep, rk, &c_gone, rg, pair_limit)?
        else {
            continue;
        };
        if !within(pair_dist, pair_limit) {
            continue;
        }

        let mut replacement: Option<(Curve, FaceGaps, f64)> = None;
        let mut need_replace_curve = false;
        let ends_ok = if let (Some(sk), Some(ek)) = (s_k, e_k) {
            let ps = vertex::point(b, sk)?;
            let pe = vertex::point(b, ek)?;
            let ts = vertex::tolerance(b, sk)?;
            let te = vertex::tolerance(b, ek)?;
            bounds::point_at_curve(ps, &c_keep, rk[0]).is_ok_and(|d| within(d, ts))
                && bounds::point_at_curve(pe, &c_keep, rk[1]).is_ok_and(|d| within(d, te))
        } else {
            false
        };
        if ends_ok {
            if let Some(gaps) =
                face_gaps_for_curve(k, b, &[other_keep, other_drop], &c_keep, rk, keep_tol)?
            {
                replacement = Some((c_keep.clone(), gaps, pair_dist));
            }
        }
        if replacement.is_none() && (allow_midline || !ends_ok) {
            if let (Some(sk), Some(ek)) = (s_k, e_k) {
                if s_g.is_some() && e_g.is_some() {
                    let p_s = vertex::point(b, sk)?;
                    let p_e = vertex::point(b, ek)?;
                    let mut candidate_curves: Vec<Curve> = Vec::new();
                    if !ends_ok {
                        let start_moved = !bounds::point_at_curve(p_s, &c_keep, rk[0])
                            .is_ok_and(|d| within(d, vertex::tolerance(b, sk).unwrap_or(0.0)));
                        let end_moved = !bounds::point_at_curve(p_e, &c_keep, rk[1])
                            .is_ok_and(|d| within(d, vertex::tolerance(b, ek).unwrap_or(0.0)));
                        if start_moved && !end_moved {
                            if let Some(rc) = re_ended_any(k, b, keep, true, p_s)? {
                                candidate_curves.push(rc);
                            }
                        } else if end_moved && !start_moved {
                            if let Some(rc) = re_ended_any(k, b, keep, false, p_e)? {
                                candidate_curves.push(rc);
                            }
                        }
                    }
                    if allow_midline {
                        let blends: &[f64] = if matches!(c_keep.kind(), CurveKind::Line(_))
                            && matches!(c_gone.kind(), CurveKind::Line(_))
                        {
                            &[0.5, 0.75, 0.25, 1.0]
                        } else {
                            &[0.5, 1.0, 0.85, 0.25]
                        };
                        for &blend in blends {
                            if let Some(mid_c) = midline_curve_with_blend(
                                k, &c_keep, rk, &c_gone, rg, p_s, p_e, blend,
                            )? {
                                candidate_curves.push(mid_c);
                            }
                        }
                    }
                    for cand in candidate_curves {
                        let c_nat = cand.natural_interval();
                        let rc = [c_nat.min(), c_nat.max()];
                        let d1 =
                            bounded_curve_distance_within(k, &cand, rc, &c_keep, rk, pair_limit)?;
                        let d2 =
                            bounded_curve_distance_within(k, &cand, rc, &c_gone, rg, pair_limit)?;
                        if let (Some(d1), Some(d2)) = (d1, d2) {
                            if within(d1.max(d2), pair_limit) {
                                if let Some(gaps) = face_gaps_for_curve(
                                    k,
                                    b,
                                    &[other_keep, other_drop],
                                    &cand,
                                    rc,
                                    keep_tol,
                                )? {
                                    replacement = Some((cand, gaps, pair_dist.max(d1).max(d2)));
                                    need_replace_curve = true;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        let Some((new_curve, new_gaps, bound)) = replacement else {
            continue;
        };
        return Ok(Some(ThreeFaceStitchPlan {
            keep,
            gone,
            other_keep,
            other_drop,
            rest_keep,
            drop_pair,
            primary,
            keep_tol,
            new_curve,
            need_replace_curve,
            new_gaps,
            bound,
        }));
    }

    Ok(None)
}

/// Completes stitching `other_keep` and `other_drop` onto `plan.keep` after `face`'s uses of
/// `keep` and `gone` have already been removed.
fn apply_three_face_stitch(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    plan: ThreeFaceStitchPlan,
) -> Result<()> {
    let same_dir =
        edge::start_end_vertices(b, plan.keep)? == edge::start_end_vertices(b, plan.gone)?;
    if !same_dir {
        edge::reverse_orientation(k, b, plan.gone)?;
    }

    let rest_drop_now = b.edge(plan.gone)?.edgeuses.clone();
    let [r0, r1] = rest_drop_now[..] else {
        return Err(null_deref("unexpected edgeuse count on merged edge"));
    };
    let drop_aligned = if eu1::orientation(b, r0)? == plan.primary {
        [r0, r1]
    } else {
        [r1, r0]
    };

    for eu in drop_aligned {
        b.edgeuse_mut(eu)?.edge = Some(plan.keep);
    }
    {
        let kept = b.edge_mut(plan.keep)?;
        kept.edgeuses = plan.rest_keep.into_iter().chain(drop_aligned).collect();
        kept.tolerance = plan.keep_tol;
    }
    b.edge_mut(plan.gone)?.edgeuses.clear();
    for l in face2::loops(b, plan.other_drop, false, None)? {
        for used in &mut b.loop_mut(l)?.edges {
            if used.edge == plan.gone {
                used.edge = plan.keep;
            }
        }
    }
    edge::destroy(k, b, plan.gone, env)?;

    if plan.need_replace_curve {
        let nat = plan.new_curve.natural_interval();
        edge::replace_3d_curve(b, plan.keep, Some(plan.new_curve), env)?;
        rebind_affected_edges(b, env, &[plan.keep])?;
        b.edge_mut(plan.keep)?.interval = nat;
    }
    remake_trims_certified(k, b, plan.keep, &plan.new_gaps)?;
    Ok(())
}

/// Folds an equal-endpoint consecutive pair `(eu_a, eu_b)` where `e_a` and `e_b` bound two
/// distinct adjacent faces (`other_a` and `other_b`): stitches both adjacent faces onto `keep`,
/// optionally updating `keep` to a certified `midline` curve, and destroys `drop`.
#[allow(clippy::too_many_arguments)]
fn fold_three_face_equal_pair(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    allow_midline: bool,
) -> Result<Option<f64>> {
    let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(None);
    };
    let Some((lu0, _lu1, unlink_eus)) =
        collect_pair_edgeuses(b, face, loop_id, e_a, e_b, eu_a, eu_b)?
    else {
        return Ok(None);
    };
    let Some(plan) = plan_three_face_stitch(k, b, face, e_a, e_b, allow_midline, None)? else {
        return Ok(None);
    };
    let bound = plan.bound;

    ignore_soft(face3::notify(
        b,
        face,
        env,
        None,
        NotifyOperation::PreEdit,
        [Some((env.key_of)(EntityRef::Face(face))), None, None],
    ))?;

    unlink_edgeuses_from_loop(b, loop_id, lu0, &unlink_eus)?;
    let _ = plan.drop_pair;
    apply_three_face_stitch(k, b, env, plan)?;
    Ok(Some(bound))
}

/// Plans collapsing `f` into its two adjacent faces when `f` is a single-loop two-edge sliver
/// whose two distinct edges are certified coincident without tolerance growth.
fn plan_two_edge_face_collapse(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
) -> Result<Option<ThreeFaceStitchPlan>> {
    if b.face(f).is_err() {
        return Ok(None);
    }
    let loops = face2::loops(b, f, false, None)?;
    let [loop_id] = loops[..] else {
        return Ok(None);
    };
    let (lu0, Some(_lu1)) = lu1::loop_loopuses(b, loop_id)? else {
        return Ok(None);
    };
    let eus = lu1::edgeuses(b, lu0, None, None)?;
    let [eu_a, eu_b] = eus[..] else {
        return Ok(None);
    };
    let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(None);
    };
    let coincident = crate::topology::face::assert_tests::has_coincident_edges(k, b, f, true)
        .is_ok_and(|c| c.found);
    let pair_tol_limit = if coincident {
        let ta = edge::tolerance(b, e_a)?;
        let tb = edge::tolerance(b, e_b)?;
        let (sa, ea) = edge::start_end_vertices(b, e_a)?;
        let v_tol = [sa, ea]
            .into_iter()
            .flatten()
            .filter_map(|v| vertex::tolerance(b, v).ok())
            .fold(0.0_f64, f64::max);
        Some(
            ta.max(tb)
                .max(v_tol)
                .max(crate::geom::tol::xsect_tol_3d_from_zones(k, ta, tb)),
        )
    } else {
        None
    };
    plan_three_face_stitch(k, b, f, e_a, e_b, true, pair_tol_limit)
}

/// Collapses any single-loop 2-edge sliver face whose two distinct edges are certified coincident
/// without tolerance growth, including curved/line pairs that two-edge rigid curve bounds miss.
fn collapse_certified_two_edge_faces_round(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let mut any = false;
    for f in p1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let Some(plan) = plan_two_edge_face_collapse(k, b, f)? else {
            continue;
        };
        let bound = plan.bound;
        let watch = [plan.other_keep, plan.other_drop];
        let mut plan_slot = Some(plan);
        let ok = try_with_rollback_env(k, b, env, 0.0, 0.0, &watch, |k, b, env| {
            let Some(plan) = plan_slot.take() else {
                return Ok(false);
            };
            delete_face_preserving_edges_in_edit(k, b, env, f)?;
            apply_three_face_stitch(k, b, env, plan)?;
            Ok(true)
        })?;
        if ok {
            healed.collapsed.push((f, bound));
            healed.largest_partial_bound = healed.largest_partial_bound.max(bound);
            any = true;
        }
    }
    Ok(any)
}

/// Folds any certified equal-endpoint hairpin (`oa == ob` mutual slit or `oa != ob` 3-face fold).
fn try_fold_equal_pair(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    allow_midline: bool,
) -> Result<Option<f64>> {
    if let Some(d) = fold_mutual_slit_pair(k, b, env, face, loop_id, eu_a, eu_b)? {
        return Ok(Some(d));
    }
    fold_three_face_equal_pair(k, b, env, face, loop_id, eu_a, eu_b, allow_midline)
}

/// Finds the parameter `t_split` strictly interior to `long`'s interval minimizing squared
/// distance to `p_target`, returning `None` if no strictly interior minimum exists.
fn closest_interior_param(
    k: &Kernel,
    c_long: &Curve,
    ivl: Extent1d,
    p_target: Point3,
) -> Result<Option<(f64, Point3)>> {
    let (a, b) = (ivl.min(), ivl.max());
    let span = b - a;
    if !positive(span) {
        return Ok(None);
    }
    let eps = 1e-6 * span;
    if let CurveKind::Line(_) = c_long.kind() {
        let pa = c_long.evaluate_point(k, a)?;
        let pb = c_long.evaluate_point(k, b)?;
        let d = pb - pa;
        let len_sq = d.dot(d);
        if !positive(len_sq) {
            return Ok(None);
        }
        let u = (p_target - pa).dot(d) / len_sq;
        if u <= 1e-6 || u >= 1.0 - 1e-6 {
            return Ok(None);
        }
        let t = a + u * span;
        let pt = c_long.evaluate_point(k, t)?;
        return Ok(Some((t, pt)));
    }

    let samples = 64_usize;
    let mut best_i = 0_usize;
    let mut best_d2 = f64::INFINITY;
    for i in 0..=samples {
        let t = a + (i as f64 / samples as f64) * span;
        let pt = c_long.evaluate_point(k, t)?;
        let diff = pt - p_target;
        let d2 = diff.dot(diff);
        if d2 < best_d2 {
            best_d2 = d2;
            best_i = i;
        }
    }
    if best_i == 0 || best_i == samples {
        // Still allow golden-section inside [a + eps, b - eps] ONLY if interior beats endpoint.
        let (mut lo, mut hi) = if best_i == 0 {
            (a + eps, a + span / samples as f64)
        } else {
            (b - span / samples as f64, b - eps)
        };
        if !strictly_lt(lo, hi) {
            return Ok(None);
        }
        let mut x1 = lo + GOLDEN_INV * (hi - lo);
        let mut x2 = hi - GOLDEN_INV * (hi - lo);
        let d2 = |t: f64| -> Result<f64> {
            let diff = c_long.evaluate_point(k, t)? - p_target;
            Ok(diff.dot(diff))
        };
        let (mut f1, mut f2) = (d2(x1)?, d2(x2)?);
        for _ in 0..32 {
            if f1 < f2 {
                hi = x2;
                x2 = x1;
                f2 = f1;
                x1 = lo + GOLDEN_INV * (hi - lo);
                f1 = d2(x1)?;
            } else {
                lo = x1;
                x1 = x2;
                f1 = f2;
                x2 = hi - GOLDEN_INV * (hi - lo);
                f2 = d2(x2)?;
            }
        }
        let t = 0.5 * (lo + hi);
        let pt = c_long.evaluate_point(k, t)?;
        let f_min = (pt - p_target).dot(pt - p_target);
        if f_min >= best_d2 {
            return Ok(None);
        }
        return Ok(Some((t, pt)));
    }

    let mut lo = (a + ((best_i - 1) as f64 / samples as f64) * span).max(a + eps);
    let mut hi = (a + ((best_i + 1) as f64 / samples as f64) * span).min(b - eps);
    if !strictly_lt(lo, hi) {
        return Ok(None);
    }
    let mut x1 = lo + GOLDEN_INV * (hi - lo);
    let mut x2 = hi - GOLDEN_INV * (hi - lo);
    let d2 = |t: f64| -> Result<f64> {
        let diff = c_long.evaluate_point(k, t)? - p_target;
        Ok(diff.dot(diff))
    };
    let (mut f1, mut f2) = (d2(x1)?, d2(x2)?);
    for _ in 0..36 {
        if f1 < f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = lo + GOLDEN_INV * (hi - lo);
            f1 = d2(x1)?;
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = hi - GOLDEN_INV * (hi - lo);
            f2 = d2(x2)?;
        }
    }
    let t = 0.5 * (lo + hi);
    if t <= a + eps || t >= b - eps {
        return Ok(None);
    }
    let pt = c_long.evaluate_point(k, t)?;
    Ok(Some((t, pt)))
}

/// Checks if any edge in `b` directly connects distinct vertices `va` and `vb`.
fn has_edge_between(b: &Brep, va: VertexId, vb: VertexId) -> Result<bool> {
    for e in vertex::edges(b, va, None)? {
        if let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? {
            if (s == va && t == vb) || (s == vb && t == va) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Moves `survivor` vertex to `new_point`, re-ends every incident neighbour edge in `neighbours`
/// onto `new_point` (except `skip_edges`), merges `drop_vertex` (if `Some`) onto `survivor`, and
/// updates curves & trims after verifying all re-ended curves are certified within tolerance.
fn certify_and_reend_vertex_group(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    v_keep: VertexId,
    v_drop: Option<VertexId>,
    new_point: Point3,
    skip_edges: &[EdgeId],
) -> Result<bool> {
    let keep_pt = vertex::point(b, v_keep)?;
    let keep_tol = vertex::tolerance(b, v_keep)?;
    if !bounds::points(new_point, keep_pt).is_ok_and(|d| within(d, GAP_SHARE * keep_tol)) {
        return Ok(false);
    }
    let keep_unmoved = new_point == keep_pt;
    let mut edges_to_update: Vec<EdgeId> = Vec::new();
    let mut seen: BTreeSet<EdgeId> = BTreeSet::new();
    let check_verts: &[Option<VertexId>] = if keep_unmoved {
        &[v_drop]
    } else {
        &[Some(v_keep), v_drop]
    };
    for v in check_verts.iter().flatten().copied() {
        for n in vertex::edges(b, v, None)? {
            if skip_edges.contains(&n) || !seen.insert(n) {
                continue;
            }
            edges_to_update.push(n);
        }
    }

    let is_target_v =
        |x: Option<VertexId>| x == Some(v_keep) || v_drop.is_some_and(|vd| x == Some(vd));
    let mut plans: Vec<(EdgeId, Curve, FaceGaps)> = Vec::new();
    for &n in &edges_to_update {
        let (s, t) = edge::start_end_vertices(b, n)?;
        if s == t || (is_target_v(s) && is_target_v(t)) {
            return Ok(false);
        }
        let at_start = is_target_v(s);
        let Some(c) = re_ended_any(k, b, n, at_start, new_point)? else {
            return Ok(false);
        };
        let range = c.natural_interval();
        let (end_t, far_t, far_v) = if at_start {
            (range.min(), range.max(), t)
        } else {
            (range.max(), range.min(), s)
        };
        let near = match bounds::point_at_curve(new_point, &c, end_t) {
            Ok(d) if within(d, GAP_SHARE * keep_tol) => d,
            _ => return Ok(false),
        };
        let Some(fv) = far_v else {
            return Ok(false);
        };
        let fv_tol = vertex::tolerance(b, fv)?;
        if !bounds::point_at_curve(vertex::point(b, fv)?, &c, far_t)
            .is_ok_and(|d| within(d, fv_tol))
        {
            return Ok(false);
        }
        let n_tol = edge::tolerance(b, n)?;
        let n_faces = edge::faces(b, n, None)?;
        let Some(gaps) =
            face_gaps_for_curve(k, b, &n_faces, &c, [range.min(), range.max()], n_tol)?
        else {
            return Ok(false);
        };
        for &(_, g) in &gaps {
            let off = crate::geom::certified::next_up(g + near);
            if !within(off, GAP_SHARE * keep_tol) {
                return Ok(false);
            }
        }
        plans.push((n, c, gaps));
    }

    b.vertex_mut(v_keep)?.point = new_point;
    if let Some(vd) = v_drop {
        merge_vertex_into(b, env, v_keep, vd)?;
    }
    reset_vertex_gap_caches(b, v_keep)?;
    for (n, c, gaps) in plans {
        let nat = c.natural_interval();
        edge::replace_3d_curve(b, n, Some(c), env)?;
        rebind_affected_edges(b, env, &[n])?;
        b.edge_mut(n)?.interval = nat;
        remake_trims_certified(k, b, n, &gaps)?;
    }
    Ok(true)
}

fn eu_vertex(b: &Brep, eu: EdgeuseId) -> Result<Option<VertexId>> {
    let Some(vu) = eu1::vertexuse(b, eu)? else {
        return Ok(None);
    };
    vertexuse::vertex(b, vu)
}

/// Attempts to merge two close opposite vertices `v_a != v_b` of consecutive edges `(eu_a, eu_b)`
/// meeting at `v_shared`, then immediately folds the resulting equal-endpoint hairpin.
fn try_vertex_close_merge_and_fold(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
) -> Result<Option<(f64, bool)>> {
    let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(None);
    };
    if e_a == e_b {
        return Ok(None);
    }
    let (Some(v_shared), Some(v_a)) = (
        eu_vertex(b, eu_a)?,
        edge::other_vertex(b, e_a, eu_vertex(b, eu_a)?)?,
    ) else {
        return Ok(None);
    };
    // eu_a runs from eu_a's start vertex to eu_b's start vertex (`v_shared_mid`).
    let Some(v_mid_shared) = eu_vertex(b, eu_b)? else {
        return Ok(None);
    };
    let Some(eu_next) = eu1::ccw_edgeuse(b, eu_b)? else {
        return Ok(None);
    };
    let Some(v_b) = eu_vertex(b, eu_next)? else {
        return Ok(None);
    };
    let _ = (v_shared, v_a);
    let va = v_shared;
    let vb = v_b;
    if va == vb || va == v_mid_shared || vb == v_mid_shared {
        return Ok(None);
    }
    if has_edge_between(b, va, vb)? {
        return Ok(None);
    }

    let pa = vertex::point(b, va)?;
    let pb = vertex::point(b, vb)?;
    let ta = vertex::tolerance(b, va)?;
    let tb = vertex::tolerance(b, vb)?;
    let dist_ab = bounds::points(pa, pb)?;
    if !within(dist_ab, ta.max(tb)) {
        return Ok(None);
    }

    let (v_keep, v_drop) = if tb > ta { (vb, va) } else { (va, vb) };
    let p_mid = midpoint(pa, pb);
    let p_keep = vertex::point(b, v_keep)?;
    let p_drop = vertex::point(b, v_drop)?;
    let mut watch = affected_faces(b, &[e_a, e_b], &[va, vb])?;
    if !watch.contains(&face) {
        watch.push(face);
    }

    for target_p in [p_mid, p_keep, p_drop] {
        let mut bound_out = 0.0_f64;
        let ok = try_with_rollback_env(k, b, env, 0.0, 0.0, &watch, |k, b, env| {
            if !certify_and_reend_vertex_group(
                k,
                b,
                env,
                v_keep,
                Some(v_drop),
                target_p,
                &[e_a, e_b],
            )? {
                return Ok(false);
            }
            let Some(folded_bound) =
                try_fold_equal_pair(k, b, env, face, loop_id, eu_a, eu_b, true)?
            else {
                return Ok(false);
            };
            bound_out = folded_bound;
            Ok(true)
        })?;
        if ok {
            return Ok(Some((bound_out, true)));
        }
    }
    Ok(None)
}

/// Attempts an asymmetric split-hairpin fold on consecutive edges `(eu_a, eu_b)` where one edge
/// is shorter (`v_shared <-> v_mid`) and the other edge (`v_shared <-> v_far`) runs alongside it,
/// optionally snapping `v_mid` to the midpoint with `c_long(t_split)` when keeping `v_mid` fixed
/// exceeds half the edge tolerance.
fn try_split_hairpin(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
) -> Result<Option<(f64, Option<f64>)>> {
    let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(None);
    };
    if e_a == e_b {
        return Ok(None);
    }
    let Some(v_shared) = eu_vertex(b, eu_b)? else {
        return Ok(None);
    };
    let Some(v_other_a) = eu_vertex(b, eu_a)? else {
        return Ok(None);
    };
    let Some(eu_next) = eu1::ccw_edgeuse(b, eu_b)? else {
        return Ok(None);
    };
    let Some(v_other_b) = eu_vertex(b, eu_next)? else {
        return Ok(None);
    };
    if v_other_a == v_other_b || v_other_a == v_shared || v_other_b == v_shared {
        return Ok(None);
    }

    let pairs = [
        (eu_a, e_a, v_other_a, eu_b, e_b, v_other_b),
        (eu_b, e_b, v_other_b, eu_a, e_a, v_other_a),
    ];

    for (eu_short, e_short, v_mid, eu_long, e_long, v_far) in pairs {
        let o_short = other_face_edge_uses(b, e_short, face)?;
        let o_long = other_face_edge_uses(b, e_long, face)?;
        if o_short.is_none() || o_long.is_none() {
            continue;
        }
        let p_mid = vertex::point(b, v_mid)?;
        let ivl_long = edge::interval(b, e_long)?;
        let c_long = curve_of(b, e_long)?.clone();
        let Some((t_split, p_split)) = closest_interior_param(k, &c_long, ivl_long, p_mid)? else {
            continue;
        };
        let long_tol = edge::tolerance(b, e_long)?;
        let short_tol = edge::tolerance(b, e_short)?;
        let mid_tol = vertex::tolerance(b, v_mid)?;
        let sep = bounds::points(p_mid, p_split)?;
        if !within(sep, long_tol.max(short_tol).max(mid_tol)) {
            continue;
        }

        let mut watch = vec![face];
        for e_watch in [e_long, e_short] {
            for f in edge::faces(b, e_watch, None)? {
                if !watch.contains(&f) {
                    watch.push(f);
                }
            }
        }
        for f in affected_faces(b, &[], &[v_mid, v_shared, v_far])? {
            if !watch.contains(&f) {
                watch.push(f);
            }
        }
        let (lu0_watch, _) = lu1::loop_loopuses(b, loop_id)?;
        let eus_watch = lu1::edgeuses(b, lu0_watch, None, None)?;
        if eus_watch.len() <= 3 {
            for eu in eus_watch {
                if let Some(ed) = eu1::edge(b, eu)? {
                    for f in edge::faces(b, ed, None)? {
                        if !watch.contains(&f) {
                            watch.push(f);
                        }
                    }
                }
            }
        }
        let max_v_tol = vertex::tolerance(b, v_shared)?
            .max(mid_tol)
            .max(vertex::tolerance(b, v_far)?)
            .max(long_tol);

        // Try fixing `v_mid` at `p_mid` first, then snapping `v_mid` to `midpoint(p_mid, p_split)`.
        let p_mid_snap = midpoint(p_mid, p_split);
        let snap_targets = [None, Some(p_mid_snap)];

        for snap_opt in snap_targets {
            if let Some(p_snap) = snap_opt {
                if !within(bounds::points(p_mid, p_snap)?, GAP_SHARE * mid_tol) {
                    continue;
                }
            }
            let mut bound_out = 0.0_f64;
            let mut collapsed_bound_out: Option<f64> = None;
            let ok = try_with_rollback_env(k, b, env, long_tol, max_v_tol, &watch, |k, b, env| {
                let mut split_res = p9::make_vertex_split_edge_with_curve_identity(
                    k,
                    b,
                    e_long,
                    t_split,
                    env,
                    CurveIdentity::Actual(&p9::issue_curve_identity),
                )?;
                if !split_res.split {
                    return Ok(false);
                }
                let Some([e1, e2]) = split_res.edges.take() else {
                    return Ok(false);
                };
                rebind_affected_edges(b, env, &[e1, e2])?;
                let Some(v_split) = split_res.vertex else {
                    return Ok(false);
                };
                if v_split == v_mid || v_split == v_shared || v_split == v_far {
                    return Ok(false);
                }
                if b.edge(e1)?.tolerance > long_tol || b.edge(e2)?.tolerance > long_tol {
                    return Ok(false);
                }
                let is_near = |e: EdgeId| -> Result<bool> {
                    let (s, t) = edge::start_end_vertices(b, e)?;
                    Ok((s == Some(v_shared) && t == Some(v_split))
                        || (s == Some(v_split) && t == Some(v_shared)))
                };
                let e_near = if is_near(e1)? {
                    e1
                } else if is_near(e2)? {
                    e2
                } else {
                    return Ok(false);
                };

                let target_p = snap_opt.unwrap_or(p_mid);
                if !certify_and_reend_vertex_group(
                    k,
                    b,
                    env,
                    v_mid,
                    Some(v_split),
                    target_p,
                    &[e_short, e_near],
                )? {
                    return Ok(false);
                }

                let Some(lu_short) = eu1::loopuse(b, eu_short)? else {
                    return Ok(false);
                };
                let eu_near = lu1::edgeuses(b, lu_short, None, None)?
                    .into_iter()
                    .find(|&eu| eu1::edge(b, eu).ok().flatten() == Some(e_near));
                let Some(eu_near) = eu_near else {
                    return Ok(false);
                };
                let (eu1, eu2) = if eu1::ccw_edgeuse(b, eu_short)? == Some(eu_near) {
                    (eu_short, eu_near)
                } else if eu1::ccw_edgeuse(b, eu_near)? == Some(eu_short) {
                    (eu_near, eu_short)
                } else {
                    return Ok(false);
                };
                let Some(d) = try_fold_equal_pair(k, b, env, face, loop_id, eu1, eu2, true)? else {
                    return Ok(false);
                };
                if let Some(cplan) = plan_two_edge_face_collapse(k, b, face)? {
                    collapsed_bound_out = Some(cplan.bound);
                    delete_face_preserving_edges_in_edit(k, b, env, face)?;
                    apply_three_face_stitch(k, b, env, cplan)?;
                }
                bound_out = d;
                let _ = eu_long;
                Ok(true)
            })?;
            if ok {
                return Ok(Some((bound_out, collapsed_bound_out)));
            }
        }
    }

    Ok(None)
}

/// Fast endpoint-sharing check for two edges before paying for a full B-rep rollback snapshot.
fn edges_share_both_vertices(b: &Brep, eu_a: EdgeuseId, eu_b: EdgeuseId) -> Result<bool> {
    let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(false);
    };
    if e_a == e_b {
        return Ok(false);
    }
    let (Some(sa), Some(ea)) = edge::start_end_vertices(b, e_a)? else {
        return Ok(false);
    };
    let (Some(sb), Some(eb)) = edge::start_end_vertices(b, e_b)? else {
        return Ok(false);
    };
    Ok(sa != ea && ((sa == sb && ea == eb) || (sa == eb && ea == sb)))
}

/// Scans all multi-edge faces (`edgeuses.len() >= 4`) once and applies the first certified fold on
/// each touched face per round, returning whether any edit was performed.
fn fold_hairpins_round(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let mut any = false;
    let faces = p1::faces(b, None)?;
    for f in faces {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() {
            continue;
        }
        let loops = face2::loops(b, f, false, None)?;
        let mut edited_face = false;
        for loop_id in loops {
            if edited_face {
                break;
            }
            let (lu0, Some(_lu1)) = lu1::loop_loopuses(b, loop_id)? else {
                continue;
            };
            let eus = lu1::edgeuses(b, lu0, None, None)?;
            if eus.len() < 3 {
                continue;
            }
            for i in 0..eus.len() {
                let Some(&eu_a) = eus.get(i) else {
                    continue;
                };
                let next_i = if i + 1 < eus.len() { i + 1 } else { 0 };
                let Some(&eu_b) = eus.get(next_i) else {
                    continue;
                };
                if b.edgeuse(eu_a).is_err() || b.edgeuse(eu_b).is_err() {
                    continue;
                }
                if eus.len() >= 4 {
                    // 1. Equal-endpoint hairpin fold (`oa == ob` mutual slit OR `oa != ob` 3-face fold).
                    if edges_share_both_vertices(b, eu_a, eu_b)? {
                        let mut eq_edges = Vec::new();
                        let mut eq_verts = Vec::new();
                        for eu in [eu_a, eu_b] {
                            if let Some(ed) = eu1::edge(b, eu)? {
                                eq_edges.push(ed);
                                let (sa, ea) = edge::start_end_vertices(b, ed)?;
                                if let Some(v) = sa {
                                    eq_verts.push(v);
                                }
                                if let Some(v) = ea {
                                    eq_verts.push(v);
                                }
                            }
                        }
                        let mut watch = affected_faces(b, &eq_edges, &eq_verts)?;
                        if !watch.contains(&f) {
                            watch.push(f);
                        }
                        let mut bound_out = 0.0_f64;
                        let equal_ok =
                            try_with_rollback_env(k, b, env, 0.0, 0.0, &watch, |k, b, env| {
                                if let Some(d) =
                                    try_fold_equal_pair(k, b, env, f, loop_id, eu_a, eu_b, true)?
                                {
                                    bound_out = d;
                                    Ok(true)
                                } else {
                                    Ok(false)
                                }
                            })?;
                        if equal_ok {
                            healed.partial_folded_hairpins += 1;
                            healed.largest_partial_bound =
                                healed.largest_partial_bound.max(bound_out);
                            any = true;
                            edited_face = true;
                            break;
                        }
                    }

                    // 2. Pinched vertex-close merge + fold.
                    if let Some((d, skipped)) =
                        try_vertex_close_merge_and_fold(k, b, env, f, loop_id, eu_a, eu_b)?
                    {
                        healed.partial_folded_hairpins += 1;
                        if skipped {
                            healed.collapsed_sliver_vertices += 1;
                        }
                        healed.largest_partial_bound = healed.largest_partial_bound.max(d);
                        any = true;
                        edited_face = true;
                        break;
                    }
                }

                // 3. Asymmetric partial-coincidence split + fold (works on >= 3 edges because splitting increases edge count by 1 before folding 2).
                if let Some((d, collapsed_bound)) =
                    try_split_hairpin(k, b, env, f, loop_id, eu_a, eu_b)?
                {
                    healed.partial_folded_hairpins += 1;
                    healed.collapsed_sliver_vertices += 1;
                    healed.largest_partial_bound = healed.largest_partial_bound.max(d);
                    if let Some(cbound) = collapsed_bound {
                        healed.collapsed.push((f, cbound));
                        healed.largest_partial_bound = healed.largest_partial_bound.max(cbound);
                    }
                    any = true;
                    edited_face = true;
                    break;
                }
            }
        }
    }
    Ok(any)
}

/// Computes `(multiplicity, last_index)` for each knot in `u`.
fn knot_multiplicities(u: &[f64]) -> Vec<(usize, usize)> {
    let mut sorted: Vec<(f64, usize)> = u.iter().copied().zip(0..).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<(usize, usize)> = (0..u.len()).map(|i| (0, i)).collect();
    let mut start = 0;
    while let Some(&(v, _)) = sorted.get(start) {
        let len = sorted
            .get(start..)
            .map_or(0, |rest| rest.iter().take_while(|(x, _)| *x == v).count());
        let group = sorted.get(start..start + len).unwrap_or(&[]);
        let first = group.iter().map(|&(_, i)| i).min().unwrap_or(0);
        for &(_, i) in group {
            if let Some(slot) = out.get_mut(i) {
                *slot = (len, first + len.saturating_sub(1));
            }
        }
        start += len.max(1);
    }
    out
}

/// A certified bound of how far the image on `surface` of the UV trim `trim` over `range` lies
/// from `p`: the whole composed curve is enclosed, not its control points (a span from one side
/// of a seam to the other can have coincident end images and still wrap round the surface).
/// `None` where the surface or the trim cannot be enclosed.
fn trim_image_distance_to_point(
    k: &Kernel,
    surface: &crate::surface::surface::Surface,
    trim: &Curve,
    range: [f64; 2],
    p: Point3,
) -> Result<Option<f64>> {
    let Some(image) = trim_image(k, surface, trim)? else {
        return Ok(None);
    };
    match bounds::curve_to_point(&image, &Extent1d::from_min_max(range[0], range[1]), p) {
        Ok(d) if d.is_finite() => Ok(Some(d)),
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(None),
    }
}

/// The curve on `surface` whose parameter curve is the UV trim `trim`, or `None` where it
/// cannot be made.
fn trim_image(
    k: &Kernel,
    surface: &crate::surface::surface::Surface,
    trim: &Curve,
) -> Result<Option<Curve>> {
    match crate::curve::crv_on_surf::CrvOnSurf::new(k, trim.clone(), surface.clone(), None, 0) {
        Ok(c) => Ok(Some(Curve::from(c))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The most span enclosures one [`cut_one_trim_pole_piece`] call proves.
const MAX_POLE_SPAN_PROOFS: usize = 32;

/// Cuts one degenerate Bézier pole span (first, last, or interior) whose image on `surface`
/// is certified within `pole_tol` of the retained join point, returning the updated 2D trim
/// curve and its certified 3D move bound. An interior cut also moves the start of the span
/// after it onto the join: that span's homogeneous points are rescaled so its weights are
/// kept, and its move is certified too.
fn cut_one_trim_pole_piece(
    k: &Kernel,
    surface: &crate::surface::surface::Surface,
    bs: &BSplineCurve,
    pole_tol: f64,
) -> Result<Option<(Curve, f64)>> {
    let Ok(nurb) = bs.nurb_ref() else {
        return Ok(None);
    };
    let (p, u, pw) = (nurb.degree(), nurb.knots(), nurb.cpts());
    if p == 0 || pw.len() <= p + 1 || u.len() != pw.len() + p + 1 {
        return Ok(None);
    }
    let mut pts3 = Vec::new();
    let mut max_coord = 0.0_f64;
    for q in pw {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) {
            return Ok(None);
        }
        let Ok(p3) = surface.evaluate_point(k, Point2::new(q.x / w, q.y / w)) else {
            return Ok(None);
        };
        max_coord = max_coord.max(p3.x.abs() + p3.y.abs() + p3.z.abs());
        pts3.push(p3);
    }
    // The first copy of the terminal (clamped) knot run.
    let end = u.len().saturating_sub(p + 1);
    let table = knot_multiplicities(u);
    let mult_at = |idx: usize| table.get(idx).copied().unwrap_or((0, idx));
    let rational = nurb.is_rational();
    let original = Curve::from(bs.clone());
    // Each enclosure reads one span (or, for an interior cut whose join moves, the trim
    // once): a fixed number of them bounds the work of a trim with many collapsed spans.
    let mut proofs_left = MAX_POLE_SPAN_PROOFS;
    let mut i = p;
    while i < end {
        k.check_cancelled(OP)?;
        let (mult_a, last_a) = mult_at(i);
        let Some(next) = last_a.checked_add(1) else {
            break;
        };
        if next > end {
            break;
        }
        let (mult_b, last_b) = mult_at(next);
        let Some(first) = last_a.checked_sub(p) else {
            break;
        };
        let is_first = i == p && mult_a > p && mult_b == p && last_b < end;
        // The span ends where the terminal run starts.
        let is_last = next == end && i > p && mult_a == p && mult_b > p;
        let is_interior = i > p && last_b < end && mult_a == p && mult_b == p;
        if is_first || is_last || is_interior {
            let anchor_idx = if is_first { last_a } else { first };
            let Some(&anchor_pt) = pts3.get(anchor_idx) else {
                break;
            };
            // A cheap filter only: the images of the span's control points.
            let mut max_d = 0.0_f64;
            for j in first..=last_a {
                let Some(&pt) = pts3.get(j) else {
                    max_d = f64::INFINITY;
                    break;
                };
                max_d = max_d.max(bounds::points(anchor_pt, pt)?);
            }
            let (Some(&a_val), Some(&b_val)) = (u.get(last_a), u.get(next)) else {
                break;
            };
            // The certificate: the whole span's image against the retained join point. Both
            // knots bounding the span have at least `p` copies, so its own control points and
            // a clamped Bézier knot vector are the span exactly.
            let span_d = if max_d <= pole_tol {
                if proofs_left == 0 {
                    return Ok(None);
                }
                proofs_left -= 1;
                let Some(span_pts) = pw.get(first..=last_a) else {
                    break;
                };
                let span_knots: Vec<f64> = std::iter::repeat_n(a_val, p + 1)
                    .chain(std::iter::repeat_n(b_val, p + 1))
                    .collect();
                match Nurbs::new(span_pts.to_vec(), p, span_knots) {
                    Ok(span) => trim_image_distance_to_point(
                        k,
                        surface,
                        &Curve::from(BSplineCurve::from_nurb(span, 2, rational)),
                        [a_val, b_val],
                        anchor_pt,
                    )?,
                    Err(_) => None,
                }
            } else {
                None
            };
            if let Some(span_d) = span_d.filter(|&d| d <= pole_tol) {
                let u_orig_min = u.first().copied().unwrap_or(0.0);
                let u_orig_max = u.last().copied().unwrap_or(1.0);
                let mut retained_move = 0.0_f64;
                let (cpts, mut knots): (Vec<CPoint>, Vec<f64>) = if is_first {
                    let Some(c_slice) = pw.get(last_a..) else {
                        break;
                    };
                    let Some(k_slice) = u.get(next..) else {
                        break;
                    };
                    (
                        c_slice.to_vec(),
                        std::iter::once(b_val)
                            .chain(k_slice.iter().copied())
                            .collect(),
                    )
                } else if is_last {
                    let Some(c_slice) = pw.get(..=first) else {
                        break;
                    };
                    let Some(k_slice) = u.get(..=last_a) else {
                        break;
                    };
                    (
                        c_slice.to_vec(),
                        k_slice
                            .iter()
                            .copied()
                            .chain(std::iter::once(a_val))
                            .collect(),
                    )
                } else {
                    // The join keeps the removed span's first point, which also ends the span
                    // before; the span after loses its own first point (the removed span's
                    // last). Scaling every homogeneous point after the cut by the ratio of the
                    // two weights leaves each later span's shape as it was and gives the span
                    // after the join's weight, so only the join's position moves it.
                    let (Some(&q_join), Some(&q_dropped)) = (pw.get(first), pw.get(last_a)) else {
                        break;
                    };
                    let scale = if rational {
                        let ratio = q_join.w / q_dropped.w;
                        if !positive(ratio) || !ratio.is_finite() {
                            break;
                        }
                        ratio
                    } else {
                        1.0
                    };
                    let len = b_val - a_val;
                    let c_vec: Vec<CPoint> = pw
                        .iter()
                        .enumerate()
                        .filter(|&(j, _)| j <= first || j > last_a)
                        .map(|(j, q)| {
                            if j > last_a && rational {
                                CPoint {
                                    x: q.x * scale,
                                    y: q.y * scale,
                                    // (a 2D trim's `NOZ` marks its storage, not a coordinate)
                                    z: if q.z == NOZ { NOZ } else { q.z * scale },
                                    w: q.w * scale,
                                }
                            } else {
                                *q
                            }
                        })
                        .collect();
                    let k_vec: Vec<f64> = u
                        .iter()
                        .enumerate()
                        .filter(|&(j, _)| j < next || j > last_b)
                        .map(|(j, &t)| if j > last_b { t - len } else { t })
                        .collect();
                    // The span after the join, before and after the cut, under the knot shift.
                    let Some(&c_val) = last_b.checked_add(1).and_then(|j| u.get(j)) else {
                        break;
                    };
                    // Where the join is where the span after started, the rescaled span is that
                    // span exactly (up to the scaling's rounding, counted below with the other
                    // rational rounding); otherwise its move is certified.
                    let join_w = if rational { q_join.w } else { 1.0 };
                    let dropped_w = if rational { q_dropped.w } else { 1.0 };
                    let same_join = q_join.x / join_w == q_dropped.x / dropped_w
                        && q_join.y / join_w == q_dropped.y / dropped_w;
                    if same_join {
                        (c_vec, k_vec)
                    } else {
                        if proofs_left == 0 {
                            return Ok(None);
                        }
                        proofs_left -= 1;
                        let unmapped = Nurbs::new(c_vec.clone(), p, k_vec.clone())?;
                        let cut_curve = Curve::from(BSplineCurve::from_nurb(unmapped, 2, rational));
                        let (Some(before), Some(after)) = (
                            trim_image(k, surface, &original)?,
                            trim_image(k, surface, &cut_curve)?,
                        ) else {
                            i = next;
                            continue;
                        };
                        match bounds::curves(&before, [b_val, c_val], &after, [a_val, c_val - len])
                        {
                            Ok(d) if d.is_finite() && d <= pole_tol => retained_move = d,
                            Err(e) if e.is_cancelled() => return Err(e),
                            _ => {
                                i = next;
                                continue;
                            }
                        }
                        (c_vec, k_vec)
                    }
                };
                // Remap knots back onto `[u_orig_min, u_orig_max]` so `UVTrimCurve->Ivl == Edge->Ivl`
                // (`SmEdgeuse::Test #25`) holds identically after dropping a degenerate span.
                let k_lo = knots.first().copied().unwrap_or(u_orig_min);
                let k_hi = knots.last().copied().unwrap_or(u_orig_max);
                let k_span = k_hi - k_lo;
                let orig_span = u_orig_max - u_orig_min;
                if positive(k_span)
                    && positive(orig_span)
                    && ((k_lo - u_orig_min).abs() > 0.0 || (k_hi - u_orig_max).abs() > 0.0)
                {
                    let k_len = knots.len();
                    for (idx, kv) in knots.iter_mut().enumerate() {
                        if idx <= p {
                            *kv = u_orig_min;
                        } else if idx + p + 1 >= k_len {
                            *kv = u_orig_max;
                        } else {
                            *kv = u_orig_min + (*kv - k_lo) / k_span * orig_span;
                        }
                    }
                }
                let cut = Nurbs::new(cpts, p, knots)?;
                let curve = Curve::from(BSplineCurve::from_nurb(cut, 2, rational));
                let bound = crate::geom::certified::next_up(
                    span_d.max(retained_move)
                        + if rational {
                            4.0 * f64::EPSILON * max_coord
                        } else {
                            0.0
                        },
                );
                return Ok(Some((curve, bound)));
            }
        }
        i = next;
    }
    Ok(None)
}

/// The budgets of [`plan_trim_pole_cuts`].
#[derive(Clone, Copy)]
struct PoleCutLimits {
    /// How far a cut span's image may lie from its join.
    pole_tol: f64,
    /// How far the cuts together may move the trim's image.
    max_move: f64,
    /// How far the final trim's image may lie from the edge's curve at the same parameter.
    edge_gap: f64,
}

/// Cuts degenerate pole spans out of the UV trim `bs` on `surface` (at most eight), returning
/// the final trim when the cuts' certified moves stay within `limits.max_move` and the final
/// trim's image is certified within `limits.edge_gap` of `edge_curve` at the same parameters
/// over the edge's `interval` (a cut shifts the parameters after it, and the trim must keep
/// its pairing with the edge, not only its image). `None` where nothing is cut or a bound is
/// not proved.
fn plan_trim_pole_cuts(
    k: &Kernel,
    surface: &crate::surface::surface::Surface,
    bs: &BSplineCurve,
    edge_curve: &Curve,
    interval: [f64; 2],
    limits: PoleCutLimits,
) -> Result<Option<Curve>> {
    let mut cur_bs = bs.clone();
    let mut cur_curve: Option<Curve> = None;
    let mut total_move = 0.0_f64;
    for _ in 0..8 {
        let Some((next_c, step_move)) =
            cut_one_trim_pole_piece(k, surface, &cur_bs, limits.pole_tol)?
        else {
            break;
        };
        total_move = crate::geom::certified::next_up(total_move + step_move);
        if !within(total_move, limits.max_move) {
            return Ok(None);
        }
        let Some(next_bs) = b_spline_of(&next_c) else {
            return Ok(None);
        };
        cur_bs = next_bs.clone();
        cur_curve = Some(next_c);
    }
    let Some(cur_curve) = cur_curve else {
        return Ok(None);
    };
    let gap = crate::blend::blend_corner::proved_trim::proved_trim_gap(
        k,
        surface,
        &cur_curve,
        edge_curve,
        Extent1d::from_min_max(interval[0], interval[1]),
        limits.edge_gap,
    );
    match gap {
        Ok(Some(d)) if d.is_finite() && within(d, limits.edge_gap) => Ok(Some(cur_curve)),
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(None),
    }
}

/// Repairs 2D UV trims that fail `SmBSplineCurve::Test #15` (degenerate Bézier pole spans
/// produced by trimming just before/after an internal knot) without growing tolerances.
fn repair_trim_pole_spans_on_valid_edges(
    k: &mut Kernel,
    b: &mut Brep,
    healed: &mut Healed,
) -> Result<bool> {
    use crate::topology::brep::validation::{check_brep_local, CheckLevel, FailureClass};

    let pole_tol = 2.0 * (crate::geom::tol::ZONE_TOL_3D / 10.0);
    let mut repaired_any = false;
    for e in p1::edges(b, None)? {
        k.check_cancelled(OP)?;
        if b.edge(e).is_err() {
            continue;
        }
        let e_tol = edge::tolerance(b, e)?;
        let (vs, ve) = edge::start_end_vertices(b, e)?;
        let mut max_move_cap = GAP_SHARE * e_tol;
        for v in [vs, ve].into_iter().flatten() {
            max_move_cap = max_move_cap.min(vertex::tolerance(b, v)?);
        }
        for eu in edge::edgeuses(b, e, None, None)? {
            if b.edgeuse(eu).is_err() {
                continue;
            }
            let Some(f) = eu1::face(b, eu)? else {
                continue;
            };
            let (Some(trim), _) = eu1::uv_trim_curve(b, eu)? else {
                continue;
            };
            let Some(bs) = b_spline_of(trim) else {
                continue;
            };
            let Some(surf) = b.face(f)?.surface.clone() else {
                continue;
            };
            let Some(edge_curve) = b.edge(e)?.curve.clone() else {
                continue;
            };
            let e_ivl = edge::interval(b, e)?;
            let Some(cur_curve) = plan_trim_pole_cuts(
                k,
                &surf,
                bs,
                &edge_curve,
                [e_ivl.min(), e_ivl.max()],
                PoleCutLimits {
                    pole_tol,
                    max_move: max_move_cap,
                    edge_gap: GAP_SHARE * e_tol,
                },
            )?
            else {
                continue;
            };
            let use_local_check = b.naming() != NamingScheme::Unknown;
            let before_local = if use_local_check {
                let rep = check_brep_local(k, b, CheckLevel::Level2, &[f], &[e])?;
                let before_15 = rep.failures().filter(|r| r.test_index == 15).count();
                if before_15 == 0 {
                    continue;
                }
                Some((rep, before_15))
            } else {
                None
            };
            let mut replaced_trim = Some(cur_curve);
            let done = try_with_rollback(k, b, 0.0, 0.0, &[f], |k, b| {
                let Some(new_trim) = replaced_trim.take() else {
                    return Ok(false);
                };
                eu1::set_uv_trim_curve(
                    b,
                    eu,
                    eu1::UvTrimCurveArg::New(Box::new(new_trim)),
                    0.0,
                    true,
                    None,
                )?;
                if let Some((ref before_rep, before_15)) = before_local {
                    let after_local = check_brep_local(k, b, CheckLevel::Level2, &[f], &[e])?;
                    let after_15 = after_local
                        .failures()
                        .filter(|r| r.test_index == 15)
                        .count();
                    let regressed =
                        after_local
                            .failures_beyond(before_rep)
                            .into_iter()
                            .any(|(cls, _)| {
                                !matches!(cls, FailureClass::Report { test_index: 15, .. })
                            });
                    Ok(after_15 < before_15 && !regressed)
                } else {
                    Ok(true)
                }
            })?;
            if done {
                healed.partial_rebuilt_trims += 1;
                repaired_any = true;
            }
        }
    }
    Ok(repaired_any)
}

type FailureCounts = (
    usize,
    std::collections::BTreeMap<(i64, u64, u64, i64), usize>,
);

fn assert_failure_counts(arr: &crate::geom::assert_array::AssertArray) -> FailureCounts {
    let mut total = 0usize;
    let mut counts = std::collections::BTreeMap::new();
    for r in arr.reports() {
        if !r.ok && !r.is_warning() {
            total += 1;
            let key = (r.reporting_type, r.list_index, r.test_index, r.owner_type);
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    (total, counts)
}

type ExactCheckResult = (
    usize,
    std::collections::BTreeMap<(i64, u64), usize>,
    BTreeSet<FaceId>,
);

fn check_brep_exact(k: &mut Kernel, b: &mut Brep) -> Result<Option<ExactCheckResult>> {
    use crate::geom::attribute::ObjectKey;
    use crate::topology::brep::validation::{check_brep_scoped, CheckLevel, ValidityScope};

    let saved_key = b.key();
    if crate::geom::context::is_reserved_key(saved_key) {
        b.set_key(ObjectKey(0));
    }
    let copy_res = crate::topology::brep::p3::brep_copy_mapped(k, b);
    b.set_key(saved_key);
    let (mut copy, map) = copy_res?;
    let mut copy_face_to_orig = std::collections::BTreeMap::new();
    for &orig_f in b.face_list() {
        if let Ok(Some(EntityRef::Face(copy_f))) = map.get_at(Some(EntityRef::Face(orig_f))) {
            copy_face_to_orig.insert(copy_f, orig_f);
        }
    }
    copy.set_editing_enabled(false);
    let chk = check_brep_scoped(k, &mut copy, CheckLevel::Level2, ValidityScope::Body)?;
    if !chk.pointers.is_passed() || chk.assert_valid.is_none() {
        return Ok(None);
    }
    if chk
        .pointer_reports
        .reports()
        .iter()
        .any(|r| !r.ok && !r.is_warning())
    {
        return Ok(None);
    }
    let mut total = 0usize;
    let mut classes = std::collections::BTreeMap::new();
    let mut seam36_faces = BTreeSet::new();
    for r in chk.reports.reports() {
        if !r.ok && !r.is_warning() {
            total += 1;
            *classes.entry((r.reporting_type, r.test_index)).or_insert(0) += 1;
            if r.reporting_type == 16002 && r.test_index == 36 {
                if let Some(key) = r.owner {
                    if let Some(EntityRef::Face(copy_f)) =
                        crate::topology::loopuse::entity_of_notify_key(ObjectKey(key.0))
                    {
                        if let Some(&orig_f) = copy_face_to_orig.get(&copy_f) {
                            seam36_faces.insert(orig_f);
                        }
                    }
                }
            }
        }
    }
    Ok(Some((total, classes, seam36_faces)))
}

fn edges_with_curve_cusps(
    k: &Kernel,
    b: &Brep,
    edges: &[(EdgeId, f64)],
) -> Result<BTreeSet<EdgeId>> {
    use crate::geom::assert_array::{AssertArray, ObjectKey};

    let mut out = BTreeSet::new();
    for &(e, _) in edges {
        let mut has_cusp = false;
        if let Some(CurveKind::BSpline(bs)) = b.edge(e)?.curve.as_ref().map(Curve::kind) {
            let mut copy = bs.clone();
            if copy.nurb.is_none() {
                ignore_soft(copy.make_nurb())?;
            }
            let mut list = AssertArray::new();
            let _ =
                copy.assert_valid_on_edge(k, Some(&mut list), false, ObjectKey(0), None, None)?;
            if list
                .reports()
                .iter()
                .any(|r| !r.ok && !r.is_warning() && r.test_index == 14)
            {
                has_cusp = true;
            }
        }
        if !has_cusp {
            for eu in edge::edgeuses(b, e, None, None)? {
                let Some(f) = eu1::face(b, eu)? else {
                    continue;
                };
                let Some(surf) = b.face(f)?.surface.as_ref() else {
                    continue;
                };
                if let Some(CurveKind::BSpline(bs)) =
                    b.edgeuse(eu)?.uv_trim_curve.as_ref().map(Curve::kind)
                {
                    let mut copy = bs.clone();
                    if copy.nurb.is_none() {
                        ignore_soft(copy.make_nurb())?;
                    }
                    let mut list = AssertArray::new();
                    let _ = copy.assert_valid_on_edge(
                        k,
                        Some(&mut list),
                        false,
                        ObjectKey(0),
                        Some(surf),
                        None,
                    )?;
                    if list
                        .reports()
                        .iter()
                        .any(|r| !r.ok && !r.is_warning() && r.test_index == 13)
                    {
                        has_cusp = true;
                        break;
                    }
                }
            }
        }
        if has_cusp {
            out.insert(e);
        }
    }
    Ok(out)
}

/// Tightens oversized uniform/imported tolerances using certified gap bounds (`validate_and_update_tolerances`)
/// when `SmFace::Test #33`/`#34` (coincident / partially coincident edges) or `SmLoop::Test #2`
/// (bad loop orientation) still fails solely because tolerances exceed real geometric feature
/// spacing. Never grows any tolerance.
pub(super) fn tighten_oversized_tolerances_for_partial_and_loop(
    k: &mut Kernel,
    b: &mut Brep,
    initial_snap: Option<crate::topology::Snapshot>,
) -> Result<Option<(usize, usize)>> {
    use crate::geom::assert_array::AssertArray;
    use crate::topology::brep::validation::{assert_test_face34, validate_and_update_tolerances};

    const MIN_TIGHTEN_FLOOR: f64 = 1e-4;
    const WIDE_TOL_GATE: f64 = 1.5e-4;

    let mut failing_33_faces = Vec::new();
    let mut failing_34_faces = Vec::new();
    let mut failing_2_loops = Vec::new();
    let mut has_wide_tol = b.tolerance() > WIDE_TOL_GATE;
    for f in p1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let f_wide = face2::tolerance(b, f)? > WIDE_TOL_GATE;
        if f_wide {
            has_wide_tol = true;
        }
        if !crate::topology::face::assert_tests::assert_test_face33(k, b, f)? {
            failing_33_faces.push(f);
        }
        if !assert_test_face34(k, b, f)? {
            failing_34_faces.push(f);
        }
        for l in face2::loops(b, f, false, None)? {
            let Some(lu0) = b.loop_(l)?.loopuse else {
                continue;
            };
            if !crate::topology::loopuse::is_loopuse_side_in_surface(k, b, lu0, None, None)?
                .in_surface
            {
                failing_2_loops.push(l);
            }
        }
    }
    if (failing_33_faces.is_empty() && failing_34_faces.is_empty() && failing_2_loops.is_empty())
        || !has_wide_tol
    {
        return Ok(None);
    }

    let before_brep_tol = b.tolerance();
    if !before_brep_tol.is_finite() || before_brep_tol <= WIDE_TOL_GATE {
        return Ok(None);
    }
    let before_faces: Vec<(FaceId, f64)> = p1::faces(b, None)?
        .into_iter()
        .map(|f| Ok((f, face2::tolerance(b, f)?)))
        .collect::<Result<_>>()?;
    let before_edges: Vec<(EdgeId, f64)> = p1::edges(b, None)?
        .into_iter()
        .map(|e| Ok((e, edge::tolerance(b, e)?)))
        .collect::<Result<_>>()?;
    let before_verts: Vec<(VertexId, f64)> = p1::vertices(b, None)?
        .into_iter()
        .map(|v| Ok((v, vertex::tolerance(b, v)?)))
        .collect::<Result<_>>()?;

    let old_face_tol: std::collections::BTreeMap<FaceId, f64> =
        before_faces.iter().copied().collect();
    let old_edge_tol: std::collections::BTreeMap<EdgeId, f64> =
        before_edges.iter().copied().collect();
    let old_vert_tol: std::collections::BTreeMap<VertexId, f64> =
        before_verts.iter().copied().collect();

    let mut target_edges = BTreeSet::new();
    for &f in failing_33_faces.iter().chain(&failing_34_faces) {
        if let Ok(es) = crate::topology::topology_traverser::face_edges(b, f) {
            target_edges.extend(es);
        }
    }
    for &l in &failing_2_loops {
        let f = b.loop_(l)?.face;
        if let Ok(es) = crate::topology::topology_traverser::face_edges(b, f) {
            target_edges.extend(es);
        }
    }

    let naming = match b.naming() {
        NamingScheme::Unknown => NamingScheme::Arena,
        other => other,
    };
    let recorded = b.geometry_owner_keys().clone();
    let key_fn = |e: EntityRef| owner_identity_of(naming, recorded.get(&e).copied(), e);

    let mut before_ptr_arr = AssertArray::new();
    let before_ptr = validate_pointers(k, b, Some(&mut before_ptr_arr), 0, false, &key_fn)?;
    if before_ptr != PointerCheck::Passed {
        return Ok(None);
    }
    let (_, before_ptr_classes) = assert_failure_counts(&before_ptr_arr);
    let Some((before_fail_count, before_classes, before_seam36)) = check_brep_exact(k, b)? else {
        return Ok(None);
    };
    let cusp_protected_edges: BTreeSet<EdgeId> =
        if before_classes.get(&(14033, 13)).copied().unwrap_or(0) > 0
            || before_classes.get(&(14033, 14)).copied().unwrap_or(0) > 0
        {
            edges_with_curve_cusps(k, b, &before_edges)?
                .into_iter()
                .filter(|e| !target_edges.contains(e))
                .collect()
        } else {
            BTreeSet::new()
        };
    let init_baseline = if let Some(init_snap) = initial_snap {
        let post_edit_snap = b.snapshot()?;
        b.restore(init_snap);
        let res = check_brep_exact(k, b);
        b.restore(post_edit_snap);
        res?
    } else {
        None
    };
    let tol_snap = TolSnapshot::capture(b)?;
    let mut backup = b.snapshot()?;
    let mut best = None;
    let mut floors: Vec<f64> = [0.5, 0.25, 0.1, 0.05]
        .into_iter()
        .map(|scale| (before_brep_tol * scale).max(MIN_TIGHTEN_FLOOR))
        .chain(std::iter::once(MIN_TIGHTEN_FLOOR))
        .filter(|&fl| fl < before_brep_tol * 0.99)
        .collect();
    floors.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
    // Each edge's proved width (`None`: not proved below its old width), read once: the
    // geometry does not move here.
    let mut edge_need: std::collections::BTreeMap<EdgeId, Option<f64>> =
        std::collections::BTreeMap::new();
    for floor in floors {
        let attempt: Result<Option<usize>> = (|| {
            b.set_tolerance(floor);
            for &(f, old) in &before_faces {
                face3::set_tolerance(b, f, floor.min(old), false, false)?;
            }
            for &(e, old) in &before_edges {
                edge::set_tolerance(b, e, floor.min(old), false, false)?;
            }
            for &(v, old) in &before_verts {
                vertex::set_tolerance(b, v, floor.min(old), false, false)?;
            }
            for &(v, _) in &before_verts {
                for vu in vertex::vertexuses(b, v)? {
                    let rec = b.vertexuse_mut(vu)?;
                    rec.vertex_face_gap.reset();
                    rec.vertex_edge_gap.reset();
                }
            }
            for &(e, _) in &before_edges {
                for eu in edge::edgeuses(b, e, None, None)? {
                    b.edgeuse_mut(eu)?.max_edge_face_gap.reset();
                }
            }

            validate_and_update_tolerances(k, b, false, None, 2)?;

            let mut size = 0.0_f64;
            if let Ok(bbox) = crate::query::brep::calculate_bounding_box(
                k,
                &*b,
                crate::query::brep::BoundingBoxOptions::default(),
            ) {
                size = bbox.size().length();
            }
            let skip_thresh = if size > 0.0 { size / 800.0 } else { f64::MAX };
            for &(e, _) in &before_edges {
                let mut max_ef = 0.0_f64;
                for eu in edge::edgeuses(b, e, None, None)? {
                    if let Some(g) = eu1::max_edge_face_gap(k, b, eu, false)? {
                        max_ef = max_ef.max(g.gap_3d);
                    }
                }
                if max_ef > edge::tolerance(b, e)? && max_ef >= skip_thresh {
                    let grown = crate::geom::tol::zone_tol3d(k, 2.0 * max_ef);
                    edge::set_tolerance(b, e, grown.max(floor), true, true)?;
                }
            }

            for &(e, old) in &before_edges {
                let cur = edge::tolerance(b, e)?;
                if cur > old {
                    edge::set_tolerance(b, e, old, false, false)?;
                }
            }
            for &(v, old) in &before_verts {
                let cur = vertex::tolerance(b, v)?;
                let mut target = if cur > old {
                    old
                } else if cur > floor {
                    (cur * 1.05).min(old)
                } else {
                    cur
                };
                for e in vertex::edges(b, v, None)? {
                    if let Ok(et) = edge::tolerance(b, e) {
                        target = target.max(et);
                    }
                }
                let target = target.min(old);
                if target != cur {
                    vertex::set_tolerance(b, v, target, false, false)?;
                }
            }
            for &e in &cusp_protected_edges {
                if let Some(&old_e) = old_edge_tol.get(&e) {
                    edge::set_tolerance(b, e, old_e, false, false)?;
                    let (vs, ve) = edge::start_end_vertices(b, e)?;
                    for v in [vs, ve].into_iter().flatten() {
                        if let Some(&old_v) = old_vert_tol.get(&v) {
                            let need = old_e.min(old_v);
                            if vertex::tolerance(b, v)? < need {
                                vertex::set_tolerance(b, v, need, false, false)?;
                            }
                        }
                    }
                }
            }

            // The validator above reads sampled gaps: a lowered width stands only where a
            // certificate proves it (`bad_gaps`' enclosures); any other goes back to what it was.
            for &(e, old) in &before_edges {
                let cur = edge::tolerance(b, e)?;
                if cur >= old {
                    continue;
                }
                let need = if let Some(&n) = edge_need.get(&e) {
                    n
                } else {
                    let n = super::bad_gaps::certified_edge_width(k, b, e, old)?;
                    edge_need.insert(e, n);
                    n
                };
                let target = need.map_or(old, |n| n.max(cur).min(old));
                if target != cur {
                    edge::set_tolerance(b, e, target, false, false)?;
                }
            }
            for &(v, old) in &before_verts {
                let cur = vertex::tolerance(b, v)?;
                let mut width = cur;
                for e in vertex::edges(b, v, None)? {
                    width = width.max(edge::tolerance(b, e)?);
                }
                let target =
                    if width >= old || !super::bad_gaps::certified_vertex_width(k, b, v, width)? {
                        old
                    } else {
                        width
                    };
                if target != cur {
                    vertex::set_tolerance(b, v, target, false, false)?;
                }
            }

            let mut max_ent = floor;
            let mut min_ent = f64::INFINITY;
            for &(e, _) in &before_edges {
                let t = edge::tolerance(b, e)?;
                max_ent = max_ent.max(t);
                min_ent = min_ent.min(t);
            }
            for &(v, _) in &before_verts {
                let t = vertex::tolerance(b, v)?;
                max_ent = max_ent.max(t);
                min_ent = min_ent.min(t);
            }
            let mut face_tols = Vec::new();
            for &(f, old) in &before_faces {
                let mut min_inc = f64::INFINITY;
                for e in crate::topology::topology_traverser::face_edges(b, f)? {
                    if let Ok(t) = edge::tolerance(b, e) {
                        min_inc = min_inc.min(t);
                    }
                }
                let ft = if min_inc.is_finite() {
                    min_inc.max(floor).min(old)
                } else {
                    floor.min(old)
                };
                max_ent = max_ent.max(ft);
                min_ent = min_ent.min(ft);
                face_tols.push((f, old, ft));
            }
            for (f, _, ft) in face_tols {
                face3::set_tolerance(b, f, ft, false, false)?;
            }

            let brep_tol = min_ent.max(max_ent / 950.0).min(before_brep_tol);
            b.set_tolerance(brep_tol);
            let ratio_floor = brep_tol * 1.005;
            for &(f, old) in &before_faces {
                let cur = face2::tolerance(b, f)?;
                if cur < ratio_floor {
                    face3::set_tolerance(b, f, ratio_floor.min(old), false, false)?;
                }
            }
            for &(e, old) in &before_edges {
                if edge::tolerance(b, e)? < ratio_floor {
                    edge::set_tolerance(b, e, ratio_floor.min(old), false, false)?;
                }
            }
            for &(v, old) in &before_verts {
                if vertex::tolerance(b, v)? < ratio_floor {
                    vertex::set_tolerance(b, v, ratio_floor.min(old), false, false)?;
                }
            }

            // Explicit endpoint-to-vertex and ratio guards matching pointer validation.
            for &(e, _) in &before_edges {
                let et = edge::tolerance(b, e)?;
                if et >= brep_tol * 1000.0 || et <= brep_tol * 0.99 {
                    return Ok(None);
                }
                let c = curve_of(b, e)?;
                let ivl = edge::interval(b, e)?;
                let (vs, ve) = edge::start_end_vertices(b, e)?;
                if let Some(v) = vs {
                    let d = c
                        .evaluate_point(k, ivl.min())?
                        .distance(vertex::point(b, v)?);
                    if d > vertex::tolerance(b, v)? + et {
                        return Ok(None);
                    }
                }
                if let Some(v) = ve {
                    let d = c
                        .evaluate_point(k, ivl.max())?
                        .distance(vertex::point(b, v)?);
                    if d > vertex::tolerance(b, v)? + et {
                        return Ok(None);
                    }
                }
            }

            let mut after_ptr_arr = AssertArray::new();
            let after_ptr = validate_pointers(k, b, Some(&mut after_ptr_arr), 0, false, &key_fn)?;
            if after_ptr != PointerCheck::Passed {
                return Ok(None);
            }
            let (_, after_ptr_classes) = assert_failure_counts(&after_ptr_arr);
            if after_ptr_classes
                .iter()
                .any(|(cls, &n)| n > before_ptr_classes.get(cls).copied().unwrap_or(0))
            {
                return Ok(None);
            }
            if !tol_snap.verify_no_growth(b)? {
                return Ok(None);
            }
            // Fast target check: only pay for full `assert_valid_scoped` when at least one target
            // `#33`, `#34`, or `#2` defect was actually resolved by this scale.
            let mut fixed_any = false;
            for &f in &failing_33_faces {
                if crate::topology::face::assert_tests::assert_test_face33(k, b, f)? {
                    fixed_any = true;
                    break;
                }
            }
            if !fixed_any {
                for &f in &failing_34_faces {
                    if assert_test_face34(k, b, f)? {
                        fixed_any = true;
                        break;
                    }
                }
            }
            if !fixed_any {
                for &l in &failing_2_loops {
                    if let Some(lu0) = b.loop_(l)?.loopuse {
                        if crate::topology::loopuse::is_loopuse_side_in_surface(
                            k, b, lu0, None, None,
                        )?
                        .in_surface
                        {
                            fixed_any = true;
                            break;
                        }
                    }
                }
            }
            if !fixed_any {
                return Ok(None);
            }
            let Some((mut after_fail_count, mut after_classes, after_seam36)) =
                check_brep_exact(k, b)?
            else {
                return Ok(None);
            };
            let new_seam36: Vec<FaceId> = after_seam36
                .into_iter()
                .filter(|f| !before_seam36.contains(f))
                .collect();
            if !new_seam36.is_empty() {
                for &f in &new_seam36 {
                    if let Some(&old_f) = old_face_tol.get(&f) {
                        face3::set_tolerance(b, f, old_f, false, false)?;
                    }
                    let f_edges = crate::topology::topology_traverser::face_edges(b, f)?;
                    let any_non_target = f_edges.iter().any(|e| !target_edges.contains(e));
                    for e in f_edges {
                        if any_non_target && target_edges.contains(&e) {
                            continue;
                        }
                        if let Some(&old_e) = old_edge_tol.get(&e) {
                            edge::set_tolerance(b, e, old_e, false, false)?;
                            let (vs, ve) = edge::start_end_vertices(b, e)?;
                            for v in [vs, ve].into_iter().flatten() {
                                if let Some(&old_v) = old_vert_tol.get(&v) {
                                    vertex::set_tolerance(b, v, old_v, false, false)?;
                                }
                            }
                        }
                    }
                }
                let mut max_ent2 = floor;
                let mut min_ent2 = f64::INFINITY;
                for &(f, _) in &before_faces {
                    let t = face2::tolerance(b, f)?;
                    max_ent2 = max_ent2.max(t);
                    min_ent2 = min_ent2.min(t);
                }
                for &(e, _) in &before_edges {
                    let t = edge::tolerance(b, e)?;
                    max_ent2 = max_ent2.max(t);
                    min_ent2 = min_ent2.min(t);
                }
                for &(v, _) in &before_verts {
                    let t = vertex::tolerance(b, v)?;
                    max_ent2 = max_ent2.max(t);
                    min_ent2 = min_ent2.min(t);
                }
                let brep_tol2 = min_ent2.max(max_ent2 / 950.0).min(before_brep_tol);
                b.set_tolerance(brep_tol2);
                let ratio_floor2 = brep_tol2 * 1.005;
                for &(f, old) in &before_faces {
                    if face2::tolerance(b, f)? < ratio_floor2 {
                        face3::set_tolerance(b, f, ratio_floor2.min(old), false, false)?;
                    }
                }
                for &(e, old) in &before_edges {
                    if edge::tolerance(b, e)? < ratio_floor2 {
                        edge::set_tolerance(b, e, ratio_floor2.min(old), false, false)?;
                    }
                }
                for &(v, old) in &before_verts {
                    if vertex::tolerance(b, v)? < ratio_floor2 {
                        vertex::set_tolerance(b, v, ratio_floor2.min(old), false, false)?;
                    }
                }
                if !tol_snap.verify_no_growth(b)? {
                    return Ok(None);
                }
                let Some((rf, rc, _)) = check_brep_exact(k, b)? else {
                    return Ok(None);
                };
                after_fail_count = rf;
                after_classes = rc;
            }
            let before_regressed_vs_init = init_baseline.as_ref().is_some_and(|(_, ic, _)| {
                before_classes
                    .iter()
                    .any(|(cls, &n)| n > ic.get(cls).copied().unwrap_or(0))
            });
            let target_limit = if before_regressed_vs_init {
                init_baseline
                    .as_ref()
                    .map_or(before_fail_count, |(c, _, _)| *c)
            } else {
                before_fail_count
            };
            let regressed_vs_init = init_baseline.as_ref().is_some_and(|(_, ic, _)| {
                after_classes
                    .iter()
                    .any(|(cls, &n)| n > ic.get(cls).copied().unwrap_or(0))
            });
            let regressed_vs_before = !before_regressed_vs_init
                && after_classes
                    .iter()
                    .any(|(cls, &n)| n > before_classes.get(cls).copied().unwrap_or(0));
            let accepted =
                !regressed_vs_init && !regressed_vs_before && after_fail_count < target_limit;
            Ok(accepted.then_some(after_fail_count))
        })();
        match attempt {
            Ok(Some(0)) => return Ok(Some(count_tightened(b, &before_edges, &before_verts))),
            Ok(Some(n)) => {
                if best.as_ref().is_none_or(|(bn, _)| n < *bn) {
                    best = Some((n, b.snapshot()?));
                }
                b.restore(backup);
                backup = b.snapshot()?;
            }
            Err(e) if e.is_unported_or_cancelled() => {
                b.restore(backup);
                return Err(e);
            }
            Ok(None) | Err(_) => {
                b.restore(backup);
                backup = b.snapshot()?;
            }
        }
    }
    if let Some((_, win_snap)) = best {
        b.restore(win_snap);
        Ok(Some(count_tightened(b, &before_edges, &before_verts)))
    } else {
        Ok(None)
    }
}

fn count_tightened(
    b: &Brep,
    before_edges: &[(EdgeId, f64)],
    before_verts: &[(VertexId, f64)],
) -> (usize, usize) {
    let te = before_edges
        .iter()
        .filter(|&&(e, old)| edge::tolerance(b, e).is_ok_and(|t| t < old))
        .count();
    let tv = before_verts
        .iter()
        .filter(|&&(v, old)| vertex::tolerance(b, v).is_ok_and(|t| t < old))
        .count();
    (te, tv)
}

#[cfg(test)]
mod tests {
    use super::{
        bounded_curve_distance_within, closest_interior_param, cut_one_trim_pole_piece,
        midline_curve, midline_curve_with_blend,
    };
    use crate::curve::curve::Curve;
    use crate::curve::line::Line;
    use crate::geom::extent1d::Extent1d;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as Nurbs;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::plane::Plane;
    use crate::surface::surface::Surface;

    fn cubic_through(pts: [[f64; 3]; 4]) -> Curve {
        let cpts: Vec<CPoint> = pts
            .iter()
            .map(|&[x, y, z]| CPoint { x, y, z, w: NOW })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let nurb = Nurbs::new(cpts, 3, knots).expect("cubic nurb");
        Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
    }

    #[test]
    fn bounded_curve_distance_handles_different_parameterizations_and_refuses_far_curves() {
        let k = Kernel::default();
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                None,
            )
            .expect("line"),
        );
        let livl = line.natural_interval();
        // Same straight segment on `y = 1e-4` with non-uniform reversed x-speed so uniform
        // parameter pairing fails and `certified_piecewise_curve_distance` must align them.
        let bowed = cubic_through([
            [10.0, 1.0e-4, 0.0],
            [8.0, 1.0e-4, 0.0],
            [2.0, 1.0e-4, 0.0],
            [0.0, 1.0e-4, 0.0],
        ]);
        let d = bounded_curve_distance_within(
            &k,
            &line,
            [livl.min(), livl.max()],
            &bowed,
            [1.0, 0.0],
            2e-3,
        )
        .expect("ok")
        .expect("within tol");
        // Naive uniform pairing gives ~0.94 mm due to [0, 2, 8, 10] speed mismatch; piecewise
        // alignment proves the curves stay within the 2e-3 tolerance.
        assert!((5e-5..=2e-3).contains(&d), "unexpected bound {d}");

        let far = cubic_through([
            [10.0, 0.0, 0.0],
            [6.6, 5.0e-3, 0.0],
            [3.3, 5.0e-3, 0.0],
            [0.0, 0.0, 0.0],
        ]);
        let too_far = bounded_curve_distance_within(
            &k,
            &line,
            [livl.min(), livl.max()],
            &far,
            [1.0, 0.0],
            2e-3,
        )
        .expect("ok");
        assert!(
            too_far.is_none_or(|b| b > 2e-3),
            "expected refusal, got {too_far:?}"
        );
    }

    #[test]
    fn closest_interior_param_finds_interior_projection_and_rejects_endpoints() {
        let k = Kernel::default();
        let c = cubic_through([
            [0.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [7.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
        ]);
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let (t, p) = closest_interior_param(&k, &c, ivl, Point3::new(4.0, 1e-4, 0.0))
            .expect("ok")
            .expect("interior hit");
        assert!(t > 0.3 && t < 0.5, "t={t}");
        assert!((p.x - 4.0).abs() < 1e-3, "p={p:?}");

        let end = closest_interior_param(&k, &c, ivl, Point3::new(0.0, 1e-4, 0.0)).expect("ok");
        assert!(end.is_none(), "expected endpoint None, got {end:?}");
    }

    #[test]
    fn midline_curve_pins_endpoints_and_halves_separation() {
        let k = Kernel::default();
        let t1 = 10.0 / 3.0;
        let t2 = 20.0 / 3.0;
        let a = cubic_through([
            [0.0, 0.0, 0.0],
            [t1, 2.0e-4, 0.0],
            [t2, 2.0e-4, 0.0],
            [10.0, 0.0, 0.0],
        ]);
        let b = cubic_through([
            [10.0, 0.0, 0.0],
            [t2, 0.0, 0.0],
            [t1, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ]);
        let p0 = Point3::new(0.0, 0.0, 0.0);
        let p1 = Point3::new(10.0, 0.0, 0.0);
        let mid = midline_curve(&k, &a, [0.0, 1.0], &b, [1.0, 0.0], p0, p1)
            .expect("ok")
            .expect("midline");
        let iv = mid.natural_interval();
        assert!(mid.evaluate_point(&k, iv.min()).expect("s").distance(p0) < 1e-12);
        assert!(mid.evaluate_point(&k, iv.max()).expect("e").distance(p1) < 1e-12);
        let da =
            bounded_curve_distance_within(&k, &mid, [iv.min(), iv.max()], &a, [0.0, 1.0], 2e-4)
                .expect("ok");
        let db =
            bounded_curve_distance_within(&k, &mid, [iv.min(), iv.max()], &b, [1.0, 0.0], 2e-4)
                .expect("ok");
        assert!(da.is_some_and(|d| d <= 1.5e-4), "da={da:?}");
        assert!(db.is_some_and(|d| d <= 1.5e-4), "db={db:?}");
        let mid_pt = mid
            .evaluate_point(&k, 0.5 * (iv.min() + iv.max()))
            .expect("mid");
        let a_pt = a.evaluate_point(&k, 0.5).expect("a_mid");
        assert!(
            mid_pt.distance(a_pt) <= 8.0e-5,
            "mid_pt={mid_pt:?} a_pt={a_pt:?}"
        );
    }

    #[test]
    fn cut_one_trim_pole_piece_removes_degenerate_end_spans_preserving_domain() {
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ));
        // Quadratic 2D NURBS on [3.99999995, 5.0] with a tiny leading span before multiplicity-2
        // knot `4.0` whose control points collapse within 5e-8 mm.
        let cpts = vec![
            CPoint {
                x: 0.5 - 5.0e-8,
                y: 0.0,
                z: 0.0,
                w: 0.99999995,
            },
            CPoint {
                x: 0.5 - 2.5e-8,
                y: 0.0,
                z: 0.0,
                w: 0.99999998,
            },
            CPoint {
                x: 0.5,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            CPoint {
                x: 1.0,
                y: 0.5,
                z: 0.0,
                w: 1.0,
            },
            CPoint {
                x: 1.5,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
        ];
        let u0 = 3.99999995;
        let knots = vec![u0, u0, u0, 4.0, 4.0, 5.0, 5.0, 5.0];
        let bs = BSplineCurve::from_nurb(Nurbs::new(cpts, 2, knots).expect("nurb"), 2, true);
        assert!(bs.has_internal_pole(&k, 1e-6).expect("pole check"));

        let (cut_curve, bound) = cut_one_trim_pole_piece(&k, &plane, &bs, 2e-6)
            .expect("ok")
            .expect("cut leading pole span");
        assert!(bound <= 1e-6, "bound={bound}");
        let cut_bs = super::b_spline_of(&cut_curve).expect("bspline");
        assert!(!cut_bs.has_internal_pole(&k, 1e-6).expect("no pole"));
        let cut_nurb = cut_bs.nurb_ref().expect("nurb");
        assert_eq!(cut_nurb.knots().first().copied(), Some(u0));
        assert_eq!(cut_nurb.knots().last().copied(), Some(5.0));
    }

    fn cpt(x: f64, y: f64, w: f64) -> CPoint {
        CPoint {
            x: x * w,
            y: y * w,
            z: 0.0,
            w,
        }
    }

    fn xy_plane() -> Surface {
        Surface::from(Plane::from_normal(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ))
    }

    /// The mirror of the leading-span case: a tiny trailing span, whose terminal knot run
    /// starts at the first copy of the clamped end, is cut too.
    #[test]
    fn cut_one_trim_pole_piece_removes_degenerate_trailing_span() {
        let k = Kernel::default();
        let cpts = vec![
            cpt(1.5, 0.0, 1.0),
            cpt(1.0, 0.5, 1.0),
            cpt(0.5, 0.0, 1.0),
            cpt(0.5 - 2.5e-8, 0.0, 0.99999998),
            cpt(0.5 - 5.0e-8, 0.0, 0.99999995),
        ];
        let u1 = 4.00000005;
        let knots = vec![3.0, 3.0, 3.0, 4.0, 4.0, u1, u1, u1];
        let bs = BSplineCurve::from_nurb(Nurbs::new(cpts, 2, knots).expect("nurb"), 2, true);
        assert!(bs.has_internal_pole(&k, 1e-6).expect("pole check"));

        let (cut_curve, bound) = cut_one_trim_pole_piece(&k, &xy_plane(), &bs, 2e-6)
            .expect("ok")
            .expect("cut trailing pole span");
        assert!(bound <= 1e-6, "bound={bound}");
        let cut_bs = super::b_spline_of(&cut_curve).expect("bspline");
        assert!(!cut_bs.has_internal_pole(&k, 1e-6).expect("no pole"));
        let cut_nurb = cut_bs.nurb_ref().expect("nurb");
        assert_eq!(cut_nurb.knots().first().copied(), Some(3.0));
        assert_eq!(cut_nurb.knots().last().copied(), Some(u1));
    }

    /// Cutting an interior rational span keeps the span after it as it was: the join takes the
    /// removed span's first point (weight 1) where the span after started with weight 100.
    #[test]
    fn cut_one_trim_pole_piece_keeps_the_retained_rational_span() {
        let k = Kernel::default();
        let eps = 1e-3;
        let cpts = vec![
            cpt(-1.0, 0.0, 1.0),
            cpt(-1.0, 1.0, 1.0),
            cpt(0.0, 0.0, 1.0),
            cpt(0.0, 0.0, 1.0),
            cpt(0.0, 0.0, 100.0),
            cpt(0.0, 1.0, 1.0),
            cpt(1.0, 0.0, 1.0),
        ];
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0 + eps, 1.0 + eps, 2.0, 2.0, 2.0];
        let bs = BSplineCurve::from_nurb(Nurbs::new(cpts, 2, knots).expect("nurb"), 2, true);
        let before = Curve::from(bs.clone());

        let (cut_curve, bound) = cut_one_trim_pole_piece(&k, &xy_plane(), &bs, 2e-6)
            .expect("ok")
            .expect("cut interior pole span");
        assert!(bound <= 1e-6, "bound={bound}");
        // The span after the cut, `[1 + eps, 2]`, sits at `[1, 2 - eps]` before the knots are
        // stretched back onto `[0, 2]`.
        let map = |t: f64| (t - eps) / (2.0 - eps) * 2.0;
        for i in 0..=10 {
            let t = 1.0 + eps + (1.0 - eps) * f64::from(i) / 10.0;
            let old = before.evaluate_point(&k, t).expect("old");
            let new = cut_curve.evaluate_point(&k, map(t)).expect("new");
            assert!(old.distance(new) <= 1e-9, "t={t}: {old:?} -> {new:?}");
        }
    }

    /// The rational interior cut on a planar trim stored as 2D (`z = NOZ`, as planar trims
    /// are): the rescaled points keep the `NOZ` marker, so the trim's storage stays uniform.
    #[test]
    fn cut_one_trim_pole_piece_keeps_2d_storage_when_rescaling() {
        use crate::nurbs::math::NOZ;
        let k = Kernel::default();
        let eps = 1e-3;
        let uv = |x: f64, y: f64, w: f64| CPoint {
            x: x * w,
            y: y * w,
            z: NOZ,
            w,
        };
        let cpts = vec![
            uv(-1.0, 0.0, 1.0),
            uv(-1.0, 1.0, 1.0),
            uv(0.0, 0.0, 1.0),
            uv(0.0, 0.0, 1.0),
            uv(0.0, 0.0, 100.0),
            uv(0.0, 1.0, 1.0),
            uv(1.0, 0.0, 1.0),
        ];
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0 + eps, 1.0 + eps, 2.0, 2.0, 2.0];
        let bs = BSplineCurve::from_nurb(Nurbs::new(cpts, 2, knots).expect("nurb"), 2, true);
        let before = Curve::from(bs.clone());
        let (cut_curve, _) = cut_one_trim_pole_piece(&k, &xy_plane(), &bs, 2e-6)
            .expect("ok")
            .expect("cut interior pole span");
        let cut_bs = super::b_spline_of(&cut_curve).expect("bspline");
        let cut_nurb = cut_bs.nurb_ref().expect("nurb");
        assert!(
            cut_nurb.cpts().iter().all(|q| q.z == NOZ),
            "mixed storage: {:?}",
            cut_nurb.cpts()
        );
        let map = |t: f64| (t - eps) / (2.0 - eps) * 2.0;
        for i in 0..=10 {
            let t = 1.0 + eps + (1.0 - eps) * f64::from(i) / 10.0;
            let old = before.evaluate_point(&k, t).expect("old");
            let new = cut_curve.evaluate_point(&k, map(t)).expect("new");
            assert!(old.distance(new) <= 1e-9, "t={t}: {old:?} -> {new:?}");
        }
    }

    /// A cut keeps the trim's image but shifts the parameters after it. A trim that holds
    /// still for the first tenth of its edge's parameter, then runs to `x = 1`, paired with an
    /// edge of the same parameterization: cutting the still span would put `x = 0.1` where the
    /// edge is at `x = 0`, so it is refused. A span of `1e-9` shifts the pairing by no more
    /// than that, so that cut is installed.
    #[test]
    fn plan_trim_pole_cuts_keeps_the_trim_paired_with_its_edge() {
        use crate::nurbs::math::NOZ;
        let k = Kernel::default();
        // (u, v) -> (u, v, 0), so a trim and its edge share coordinates
        let plane = Surface::from(
            Plane::create_canonical(&crate::geom::axis2_placement::Axis2Placement::IDENTITY)
                .expect("plane"),
        );
        let limits = super::PoleCutLimits {
            pole_tol: 2e-6,
            max_move: 1e-5,
            edge_gap: 1e-5,
        };
        for (still, expect_cut) in [(0.1, false), (1e-9, true)] {
            let knots = vec![0.0, 0.0, still, 1.0, 1.0];
            let trim = BSplineCurve::from_nurb(
                Nurbs::new(
                    [(0.0, 0.0), (0.0, 0.0), (1.0, 0.0)]
                        .iter()
                        .map(|&(x, y)| CPoint {
                            x,
                            y,
                            z: NOZ,
                            w: NOW,
                        })
                        .collect(),
                    1,
                    knots.clone(),
                )
                .expect("trim"),
                2,
                false,
            );
            let edge = Curve::from(BSplineCurve::from_nurb(
                Nurbs::new(
                    [0.0, 0.0, 1.0]
                        .iter()
                        .map(|&x| CPoint {
                            x,
                            y: 0.0,
                            z: 0.0,
                            w: NOW,
                        })
                        .collect(),
                    1,
                    knots,
                )
                .expect("edge"),
                3,
                false,
            ));
            let planned = super::plan_trim_pole_cuts(&k, &plane, &trim, &edge, [0.0, 1.0], limits)
                .expect("ok");
            assert_eq!(planned.is_some(), expect_cut, "still span {still}");
        }
    }

    /// A refused candidate's observer calls are dropped, a kept one's are delivered, and the
    /// notification records come back as they were.
    #[test]
    fn a_refused_candidate_notifies_no_observer() {
        use crate::geom::attribute::AttributeStore;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::context::Context;
        use crate::geom::object::{notify, NotifyOperation, ObjectRef};
        use crate::topology::edge::notification_test_support as callbacks;
        use crate::topology::edge::NotifyEnv;
        use crate::topology::topology::NotifyRecords;
        use crate::topology::Brep;

        let mut k = Kernel::default();
        let mut b = Brep::new();
        let mut context = Context::default();
        let events = callbacks::install(&mut context);
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let key_of = |_: crate::error::EntityRef| ObjectRef {
            type_code: crate::topology::edge::TYPE,
            key: ObjectKey(7),
        };
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(&mut context),
            key_of: &key_of,
        };
        let edge_ref = key_of(crate::error::EntityRef::Edge(crate::EdgeId::from_index(0)));
        let refused =
            super::try_with_rollback_env(&mut k, &mut b, &mut env, 0.0, 0.0, &[], |_, _, env| {
                notify(
                    env.context.as_deref_mut(),
                    NotifyOperation::Destruction,
                    edge_ref,
                    None,
                    None,
                    None,
                );
                Ok(false)
            })
            .expect("ok");
        assert!(!refused);
        assert_eq!(
            events.lock().unwrap().len(),
            0,
            "a refused candidate reached observers"
        );
        // A kept candidate's calls are delivered when its scope closes.
        let scope = context.open_candidate();
        notify(
            Some(&mut context),
            NotifyOperation::Destruction,
            edge_ref,
            None,
            None,
            None,
        );
        assert_eq!(
            events.lock().unwrap().len(),
            0,
            "delivered before the candidate was kept"
        );
        context.close_candidate(scope, true);
        assert!(
            !events.lock().unwrap().is_empty(),
            "a kept candidate's calls were dropped"
        );
    }

    /// A degree-1 span from one side of a closed surface's seam to the other has coincident
    /// control-point images but wraps round the surface: it is not cut.
    #[test]
    fn cut_one_trim_pole_piece_refuses_a_span_that_wraps_round_the_surface() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        // Closed in u: the columns at u = 0 and u = 1 are the same points.
        let net = [(0.0, 0.0), (1.0, 2.0), (0.0, 0.0)]
            .iter()
            .map(|&(x, y)| {
                (0..2)
                    .map(|j| CPoint::new(x, y, f64::from(j), 1.0))
                    .collect()
            })
            .collect();
        let nurb = NurbSurface::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .expect("surface");
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let cpts = [(0.5, 0.0), (0.0, 0.5), (1.0, 0.5), (0.5, 1.0)]
            .iter()
            .map(|&(x, y)| CPoint {
                x,
                y,
                z: 0.0,
                w: NOW,
            })
            .collect();
        let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
        let bs = BSplineCurve::from_nurb(Nurbs::new(cpts, 1, knots).expect("nurb"), 2, false);
        let cut = cut_one_trim_pole_piece(&k, &surface, &bs, 2e-6).expect("ok");
        assert!(cut.is_none(), "a wrapping span was cut: {cut:?}");
    }

    #[test]
    fn midline_curve_with_blend_reaches_geometric_midpoint_on_quadratic_arc() {
        let k = Kernel::default();
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                None,
            )
            .expect("line"),
        );
        let arc_nurb = Nurbs::new(
            vec![
                CPoint {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: NOW,
                },
                CPoint {
                    x: 5.0,
                    y: 6.0e-3,
                    z: 0.0,
                    w: NOW,
                },
                CPoint {
                    x: 10.0,
                    y: 0.0,
                    z: 0.0,
                    w: NOW,
                },
            ],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .expect("arc");
        let arc = Curve::from(BSplineCurve::from_nurb(arc_nurb, 3, false));
        let livl = line.natural_interval();
        let mid = midline_curve_with_blend(
            &k,
            &line,
            [livl.min(), livl.max()],
            &arc,
            [0.0, 1.0],
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            1.0,
        )
        .expect("ok")
        .expect("mid");
        let m_ivl = mid.natural_interval();
        let m_mid = mid
            .evaluate_point(&k, 0.5 * (m_ivl.min() + m_ivl.max()))
            .expect("eval");
        assert!((m_mid.y - 1.5e-3).abs() < 1e-6, "m_mid={m_mid:?}");
    }
}
