//! Certified healing of partially coincident face edges, equal-endpoint hairpins, pinched
//! sliver ribbons, and degenerate UV trims on multi-edge faces without growing any edge or
//! vertex tolerance.
//!
//! Each edit operates inside a B-rep snapshot rollback guard (`Brep::snapshot` /
//! `Brep::restore`): if pointer validation fails, any existing or newly split entity tolerance
//! grows, or a planar loop crossing or missing-seam regression is introduced, the candidate edit
//! is rolled back cleanly.

use std::collections::{BTreeSet, HashMap, HashSet};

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
    LoopuseId, LoopuseStart, NamingScheme, VertexId, WriteStamps,
};

use super::coincident_edges;
use super::tolerance_defects::{
    affected_faces, b_spline_of, curve_of, face_incident_edges, grow_plane_domain_for_trim,
    invalid, local_check, midpoint, plane_map, positive, rebind_affected_edges,
    reset_vertex_gap_caches, within, Healed, GAP_SHARE, MAX_EDGES,
};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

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
///
/// The checks of `b` as it was (the local check, loop crossings and missing seams of
/// `watch_faces`) are made only for an edit that `op` keeps and that passes the pointer and
/// tolerance checks (not upstream, #32995): most candidates are refused by `op` itself, and the
/// local check of `b` before each one was most of the heal's time on a body with many of them.
/// For a kept edit, `b` is put back as it was to make them, and the edit put back again after.
/// What those checks write to `b` (a missing UV trim they make, an edge tolerance they raise)
/// is therefore kept only when the edit is refused: a kept edit is the body `op` left, where
/// the checks made before `op` used to leave their trims and raises under it (an `exchange`
/// result change).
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

    let point = b.undo_point()?;
    k.work_counters.add_heal_candidate_snapshot();
    // The edit, the pointer check and the tolerance gate: `Ok(false)` for a refusal.
    let tried = catch_unwind(AssertUnwindSafe(|| -> Result<bool> {
        match op(k, b) {
            Ok(true) => {}
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(false) | Err(_) => return Ok(false),
        }
        let naming = match b.naming() {
            NamingScheme::Unknown => NamingScheme::Arena,
            other => other,
        };
        let recorded = b.shared_geometry_owner_keys();
        let key_fn = |e: EntityRef| owner_identity_of(naming, recorded.get(&e).copied(), e);
        match validate_pointers(k, b, None, 0, false, &key_fn) {
            Ok(PointerCheck::Passed) => {}
            // A stop while the pointers are read is the caller's stop, not a failed check.
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => return Ok(false),
        }
        tol_snap.verify_no_growth(b)
    }));
    // `b` as it was, for the checks that compare with it: the edit is set aside, the body put
    // back to make them, then set aside again so a refusal below can still put it back.
    let edited = match &tried {
        Ok(Ok(true)) => b.snapshot().ok(),
        _ => None,
    };
    let copied = b.settle(point, false);
    k.work_counters.add_heal_undo_records(copied);
    if !tried.unwrap_or_else(|panic| resume_unwind(panic))? {
        return Ok(false);
    }
    let Some(edited) = edited else {
        return Ok(false);
    };
    k.work_counters.add_heal_candidate_check();
    let before = (|| -> Result<_> {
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
        Ok((before_edges, before_local, before_state))
    })();
    // (an error here is the one the checks before `op` returned, with `b` as it came in)
    let (before_edges, before_local, before_state) = before?;
    // The checks may have made a missing UV trim on `b` and raised an edge's tolerance. A
    // raise past the caps refuses the edit, as it did when they ran before it, and `b` stays
    // as the checks left it. A kept edit is put back below as `op` left it, without them.
    if !tol_snap.verify_no_growth(b)? {
        return Ok(false);
    }
    let backup = b.snapshot()?;
    b.restore(edited);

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
    // The checks above may have made the edit's missing UV trims, raising an edge's
    // tolerance after the gate before them.
    if !tol_snap.verify_no_growth(b)? {
        b.restore(backup);
        return Ok(false);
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
    // Observers hear of the candidate only once it is kept: a refused one is rolled back, and
    // a destruction already sent would name an edge the rollback restores.
    // An unwinding candidate is refused too: a caller that catches the panic and reuses the
    // context gets its enclosing scope back, not the candidate's held calls.
    // It opens before the records' undo log: it hands on the calls of edits that have ended, and an
    // observer that panics at one would leave the log running (#39522 review).
    // The attributes are copied before it opens: an application's value may panic as it is cloned,
    // and the scope would be left open (#39522 review).
    let saved_attributes = env.attributes.clone();
    let scope = env.context.as_deref_mut().map(Context::open_candidate);
    let records = env.records.undo_point();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        try_with_rollback(
            k,
            b,
            extra_edge_tol_cap,
            extra_vertex_tol_cap,
            watch_faces,
            |k, b| op(k, b, &mut *env),
        )
    }));
    let keep = matches!(outcome, Ok(Ok(true)));
    // the stores are settled before an observer is called: one that panics, in a scope refused here
    // too (calls of an edit that ended elsewhere may wait there), would leave them half undone
    let copied = env.records.settle_undo(records, keep);
    k.work_counters.add_heal_undo_records(copied);
    // (the store that is not kept is dropped once the scope has closed: an application's value may
    // panic in its `Drop`. Pinned by `an_attribute_that_panics_leaves_no_candidate_open`)
    let not_kept = if keep {
        saved_attributes
    } else {
        core::mem::replace(env.attributes, saved_attributes)
    };
    if let (Some(scope), Some(context)) = (scope, env.context.as_deref_mut()) {
        context.close_candidate(scope, keep);
    }
    drop(not_kept);
    match outcome {
        Ok(out) => out,
        Err(panic) => resume_unwind(panic),
    }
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
/// `None` when no bound is found, or when the curves are proved farther than `tol` apart
/// ([`bounds::proved_apart`]); a bound over `tol` says only that they were not proved within it.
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
            // Most pairs tried are the two sides of a real, thin face: one point of one side
            // farther than `tol` from the whole other side refuses them, where the bounds below
            // take thousands of cells to find how far apart they are, which no caller reads.
            if let Ok(true) = bounds::proved_apart(&sc1, [0.0, 1.0], &sc2, [0.0, 1.0], tol) {
                // The proof polls nothing itself: a stop must not read as a refused pair.
                k.check_cancelled(OP)?;
                return Ok(None);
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
                            // (a plane or a cone: no offset to bound through its net)
                            false,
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

/// The re-ends [`plan_reend_vertex_group`] refused on `b` as it is, by their arguments (not
/// upstream, #32995). It only reads `b`, so while `b` is unwritten (its
/// [`Brep::write_stamps`] unchanged) the same arguments are refused again: a pinched pair is a
/// candidate from the loop of each face its edges bound, with the same vertices and targets
/// from both. A write to `b` forgets every refusal.
///
/// Not upstream: it also holds the plans worked out ahead on the kernel's workers
/// ([`RefusedReends::plan_ahead`]), on `b` as it was at `stamps`, each taken once, and only
/// while `b` is unwritten since.
#[derive(Default)]
struct RefusedReends {
    stamps: Option<WriteStamps>,
    refused: HashSet<ReendKey>,
    ahead: HashMap<ReendKey, crate::beside::Beside<Result<Option<ReendPlan>>>>,
}

/// [`plan_reend_vertex_group`]'s arguments: `v_keep`, `v_drop`, the target's bits, the edges
/// skipped (sorted: the plan reads them as a set).
type ReendKey = (VertexId, Option<VertexId>, [u64; 3], Vec<EdgeId>);

impl RefusedReends {
    fn key(v_keep: VertexId, v_drop: Option<VertexId>, p: Point3, skip: &[EdgeId]) -> ReendKey {
        let mut skip = skip.to_vec();
        skip.sort_unstable();
        (
            v_keep,
            v_drop,
            [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()],
            skip,
        )
    }

    /// Forgets every refusal, and every plan worked out ahead, when `b` was written since they
    /// were noted.
    fn on(&mut self, b: &Brep) {
        let now = b.write_stamps();
        if self.stamps.as_ref() != Some(&now) {
            self.refused.clear();
            self.ahead.clear();
            self.stamps = Some(now);
        }
    }

    /// The plan for `key` worked out ahead on `b` as it is, if there is one (taken: a second ask
    /// is refused or planned as before).
    fn ahead(
        &mut self,
        b: &Brep,
        key: &ReendKey,
    ) -> Option<crate::beside::Beside<Result<Option<ReendPlan>>>> {
        self.on(b);
        self.ahead.remove(key)
    }

    /// Every pinched pair's re-end plans ([`plan_reend_vertex_group`] at each of its targets) on
    /// `b` as it is, worked out ahead on the kernel's workers, each with the work it counted (the
    /// round takes a plan, and its count, only where it would have worked it out itself).
    /// Nothing where the workers decline (one thread, a counted stop, the browser build without
    /// threads).
    fn plan_ahead(&mut self, k: &Kernel, b: &Brep) -> Result<()> {
        if crate::beside::declines(k) {
            return Ok(());
        }
        let mut asks: Vec<(ReendKey, VertexId, VertexId, Point3, [EdgeId; 2])> = Vec::new();
        let mut seen = HashSet::new();
        #[cfg(test)]
        crate::beside::failing::look()?;
        for f in p1::faces(b, None)? {
            k.check_cancelled(OP)?;
            for loop_id in face2::loops(b, f, false, None)? {
                let (lu0, Some(_)) = lu1::loop_loopuses(b, loop_id)? else {
                    continue;
                };
                let eus = lu1::edgeuses(b, lu0, None, None)?;
                if eus.len() < 4 {
                    continue;
                }
                for (i, &eu_a) in eus.iter().enumerate() {
                    let Some(&eu_b) = eus.get(if i + 1 < eus.len() { i + 1 } else { 0 }) else {
                        continue;
                    };
                    let Ok(Some(c)) = vertex_close(b, eu_a, eu_b) else {
                        continue;
                    };
                    for target in c.targets {
                        let key = Self::key(c.v_keep, Some(c.v_drop), target, &[c.e_a, c.e_b]);
                        if seen.insert(key.clone()) {
                            asks.push((key, c.v_keep, c.v_drop, target, [c.e_a, c.e_b]));
                        }
                    }
                }
            }
        }
        if asks.len() < 2 {
            return Ok(());
        }
        let Some(made) = crate::beside::work_out_beside(k, asks.len(), |wk, i| match asks.get(i) {
            Some((_, v_keep, v_drop, target, skip)) => {
                plan_reend_vertex_group(wk, b, *v_keep, Some(*v_drop), *target, skip)
            }
            None => Ok(None),
        }) else {
            return Ok(());
        };
        self.on(b);
        self.ahead = asks.into_iter().map(|(key, ..)| key).zip(made).collect();
        Ok(())
    }

    fn was_refused(&mut self, b: &Brep, key: &ReendKey) -> bool {
        self.on(b);
        self.refused.contains(key)
    }

    fn note_refused(&mut self, b: &Brep, key: ReendKey) {
        self.on(b);
        self.refused.insert(key);
    }
}

/// A vertex group's re-end, certified ([`plan_reend_vertex_group`]): the vertex moved and
/// merged, and each neighbour edge's new curve with its faces' gaps.
struct ReendPlan {
    v_keep: VertexId,
    v_drop: Option<VertexId>,
    new_point: Point3,
    edges: Vec<(EdgeId, Curve, FaceGaps)>,
}

/// The certification of a vertex group's re-end, which only reads `b`: `v_keep` moved to
/// `new_point`, every edge at `v_keep` or `v_drop` (but `skip_edges`) re-ended onto it and
/// `v_drop` (if `Some`) merged into `v_keep`. The plan to apply ([`apply_reend_plan`]), or
/// `None` when a re-ended curve cannot be certified within tolerance. A candidate
/// refused here needs no snapshot of `b` to roll back (not upstream, #32995).
fn plan_reend_vertex_group(
    k: &Kernel,
    b: &Brep,
    v_keep: VertexId,
    v_drop: Option<VertexId>,
    new_point: Point3,
    skip_edges: &[EdgeId],
) -> Result<Option<ReendPlan>> {
    let keep_pt = vertex::point(b, v_keep)?;
    let keep_tol = vertex::tolerance(b, v_keep)?;
    if !bounds::points(new_point, keep_pt).is_ok_and(|d| within(d, GAP_SHARE * keep_tol)) {
        return Ok(None);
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
            return Ok(None);
        }
        let at_start = is_target_v(s);
        let Some(c) = re_ended_any(k, b, n, at_start, new_point)? else {
            return Ok(None);
        };
        let range = c.natural_interval();
        let (end_t, far_t, far_v) = if at_start {
            (range.min(), range.max(), t)
        } else {
            (range.max(), range.min(), s)
        };
        let near = match bounds::point_at_curve(new_point, &c, end_t) {
            Ok(d) if within(d, GAP_SHARE * keep_tol) => d,
            _ => return Ok(None),
        };
        let Some(fv) = far_v else {
            return Ok(None);
        };
        let fv_tol = vertex::tolerance(b, fv)?;
        if !bounds::point_at_curve(vertex::point(b, fv)?, &c, far_t)
            .is_ok_and(|d| within(d, fv_tol))
        {
            return Ok(None);
        }
        let n_tol = edge::tolerance(b, n)?;
        let n_faces = edge::faces(b, n, None)?;
        let Some(gaps) =
            face_gaps_for_curve(k, b, &n_faces, &c, [range.min(), range.max()], n_tol)?
        else {
            return Ok(None);
        };
        for &(_, g) in &gaps {
            let off = crate::geom::certified::next_up(g + near);
            if !within(off, GAP_SHARE * keep_tol) {
                return Ok(None);
            }
        }
        plans.push((n, c, gaps));
    }

    Ok(Some(ReendPlan {
        v_keep,
        v_drop,
        new_point,
        edges: plans,
    }))
}

/// The edit of a vertex group's re-end: applies `plan`, made by [`plan_reend_vertex_group`] on
/// `b` as it is.
fn apply_reend_plan(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    plan: ReendPlan,
) -> Result<()> {
    let ReendPlan {
        v_keep,
        v_drop,
        new_point,
        edges: plans,
    } = plan;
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
    Ok(())
}

fn eu_vertex(b: &Brep, eu: EdgeuseId) -> Result<Option<VertexId>> {
    let Some(vu) = eu1::vertexuse(b, eu)? else {
        return Ok(None);
    };
    vertexuse::vertex(b, vu)
}

/// The pinched pair [`try_vertex_close_merge_and_fold`] tries for consecutive edge uses
/// `(eu_a, eu_b)`: their edges, the two close vertices, which is kept and which dropped, and the
/// targets tried in order (their midpoint, the kept one's point, the dropped one's).
struct VertexClose {
    e_a: EdgeId,
    e_b: EdgeId,
    va: VertexId,
    vb: VertexId,
    v_keep: VertexId,
    v_drop: VertexId,
    targets: [Point3; 3],
}

/// [`VertexClose`] of `(eu_a, eu_b)` on `b`, which it only reads; `None` where they are not a
/// pinched pair.
fn vertex_close(b: &Brep, eu_a: EdgeuseId, eu_b: EdgeuseId) -> Result<Option<VertexClose>> {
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
    Ok(Some(VertexClose {
        e_a,
        e_b,
        va,
        vb,
        v_keep,
        v_drop,
        targets: [p_mid, p_keep, p_drop],
    }))
}

/// Attempts to merge two close opposite vertices `v_a != v_b` of consecutive edges `(eu_a, eu_b)`
/// meeting at `v_shared`, then immediately folds the resulting equal-endpoint hairpin.
#[allow(clippy::too_many_arguments)]
fn try_vertex_close_merge_and_fold(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    refused: &mut RefusedReends,
) -> Result<Option<(f64, bool)>> {
    let Some(VertexClose {
        e_a,
        e_b,
        va,
        vb,
        v_keep,
        v_drop,
        targets,
    }) = vertex_close(b, eu_a, eu_b)?
    else {
        return Ok(None);
    };
    let mut watch = affected_faces(b, &[e_a, e_b], &[va, vb])?;
    if !watch.contains(&face) {
        watch.push(face);
    }

    for target_p in targets {
        // Certified first, on `b` as it is: a target refused here (most are) costs no rollback
        // snapshot or check of `b` (#32995). An error refuses it, as one inside the guard did.
        // One refused on `b` as it is, from the other face's loop, is refused again unasked.
        let key = RefusedReends::key(v_keep, Some(v_drop), target_p, &[e_a, e_b]);
        if refused.was_refused(b, &key) {
            continue;
        }
        let planned = match refused.ahead(b, &key) {
            Some(planned) => planned.take(k),
            None => plan_reend_vertex_group(k, b, v_keep, Some(v_drop), target_p, &[e_a, e_b]),
        };
        let plan = match planned {
            Ok(Some(plan)) => plan,
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) => {
                refused.note_refused(b, key);
                continue;
            }
            Err(_) => continue,
        };
        let mut bound_out = 0.0_f64;
        let ok = try_with_rollback_env(k, b, env, 0.0, 0.0, &watch, |k, b, env| {
            apply_reend_plan(k, b, env, plan)?;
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

/// Attempts an asymmetric split-hairpin fold on consecutive edges `(eu_a, eu_b)`: one edge
/// (`v_tip -> v_mid`) runs alongside part of the other (`v_tip -> v_far`), with `v_mid` near the
/// other's interior. The split, merge and fold are [`coincident_edges`]'s certified
/// construction ([`coincident_edges::certify_split_hairpin`]), which
/// [`coincident_edges::heal_coincident_hairpins`] has already tried on this face as found. This
/// pass adds what that one does not try, inside its own rollback (pointers, crossings, seams,
/// tolerance growth, held-back notifications):
/// - first moving `v_mid` onto the midpoint of its gap to the long edge (when that is within
///   [`GAP_SHARE`] of `v_mid`'s tolerance), re-ending its edges, so the gap left is half;
/// - a three-edge loop, whose fold leaves a two-edge face, collapsed in the same edit
///   ([`plan_two_edge_face_collapse`]). Returns the fold's bound and the collapse's, if any.
fn try_split_hairpin(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
) -> Result<Option<(f64, Option<f64>)>> {
    for sides in coincident_edges::split_hairpin_sides(b, face, loop_id, eu_a, eu_b)? {
        let coincident_edges::SplitHairpinSides {
            e_long,
            e_short,
            v_tip,
            v_far,
            v_mid,
            ..
        } = sides;
        let p_mid = vertex::point(b, v_mid)?;
        let ivl_long = edge::interval(b, e_long)?;
        let c_long = curve_of(b, e_long)?.clone();
        let Some(t_split) = coincident_edges::closest_interior_param(k, &c_long, &ivl_long, p_mid)?
        else {
            continue;
        };
        let p_split = c_long.evaluate_point(k, t_split)?;
        let long_tol = edge::tolerance(b, e_long)?;
        let mid_tol = vertex::tolerance(b, v_mid)?;

        let mut watch = vec![face];
        for e_watch in [e_long, e_short] {
            for f in edge::faces(b, e_watch, None)? {
                if !watch.contains(&f) {
                    watch.push(f);
                }
            }
        }
        for f in affected_faces(b, &[], &[v_mid, v_tip, v_far])? {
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
        let max_v_tol = vertex::tolerance(b, v_tip)?
            .max(mid_tol)
            .max(vertex::tolerance(b, v_far)?)
            .max(long_tol);

        // As found first (which the coincident pass tried only on loops of four or more edges),
        // then with `v_mid` moved onto the midpoint of its gap to the long edge.
        let p_snap = midpoint(p_mid, p_split);
        let snap = p_snap != p_mid && within(bounds::points(p_mid, p_snap)?, GAP_SHARE * mid_tol);
        let tried_as_found = loop_has_at_least_four_edges(b, loop_id)?;
        for snap_to in [None, Some(p_snap)] {
            if (snap_to.is_some() && !snap) || (snap_to.is_none() && tried_as_found) {
                continue;
            }
            // Certified first, on `b` as it is, as the pinched-vertex merge does: as found, the
            // split's certification only reads `b`; snapped, the re-end of `v_mid`'s edges does,
            // and the split is certified on the re-ended edges inside the guard. A candidate
            // refused here costs no rollback snapshot (#32995). An error refuses it, as one
            // inside the guard did.
            let (reend, mut split) = match snap_to {
                Some(p) => match plan_reend_vertex_group(k, b, v_mid, None, p, &[]) {
                    Ok(Some(plan)) => (Some(plan), None),
                    Err(e) if e.is_cancelled() => return Err(e),
                    Ok(None) | Err(_) => continue,
                },
                None => match coincident_edges::certify_split_hairpin(k, b, face, &sides) {
                    Ok(Some(plan)) => (None, Some(plan)),
                    Err(e) if e.is_cancelled() => return Err(e),
                    Ok(None) | Err(_) => continue,
                },
            };
            let mut bound_out = 0.0_f64;
            let mut collapsed_bound_out: Option<f64> = None;
            let ok = try_with_rollback_env(k, b, env, long_tol, max_v_tol, &watch, |k, b, env| {
                if let Some(plan) = reend {
                    apply_reend_plan(k, b, env, plan)?;
                }
                // Snapped, the split is certified on the re-ended edges.
                let plan = if let Some(plan) = split.take() {
                    Some(plan)
                } else {
                    coincident_edges::certify_split_hairpin(k, b, face, &sides)?
                };
                let Some(plan) = plan else {
                    return Ok(false);
                };
                let Ok(d) = coincident_edges::apply_split_hairpin(k, b, env, face, loop_id, plan)?
                else {
                    return Ok(false);
                };
                let live: Vec<FaceId> = watch
                    .iter()
                    .copied()
                    .filter(|&f| b.face(f).is_ok())
                    .collect();
                rebind_affected_edges(b, env, &face_incident_edges(b, &live)?)?;
                if let Some(cplan) = plan_two_edge_face_collapse(k, b, face)? {
                    collapsed_bound_out = Some(cplan.bound);
                    delete_face_preserving_edges_in_edit(k, b, env, face)?;
                    apply_three_face_stitch(k, b, env, cplan)?;
                }
                bound_out = d;
                Ok(true)
            })?;
            if ok {
                return Ok(Some((bound_out, collapsed_bound_out)));
            }
        }
    }
    Ok(None)
}

/// Whether the first loop use of `loop_id` has at least four edge uses (where
/// [`coincident_edges::heal_coincident_hairpins`] has already tried the split as found).
fn loop_has_at_least_four_edges(b: &Brep, loop_id: LoopId) -> Result<bool> {
    let (lu0, _) = lu1::loop_loopuses(b, loop_id)?;
    Ok(lu1::edgeuses(b, lu0, None, None)?.len() >= 4)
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
    let mut refused = RefusedReends::default();
    crate::beside::found_ahead(refused.plan_ahead(k, b))?;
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
                    if let Some((d, skipped)) = try_vertex_close_merge_and_fold(
                        k,
                        b,
                        env,
                        f,
                        loop_id,
                        eu_a,
                        eu_b,
                        &mut refused,
                    )? {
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

/// Whether the check may report a span of the UV trim `trim` on `surface` that reads as one
/// point (`SmBSplineCurve::Test #15`): the check's measure without its second look at the span's
/// own images, which only passes a trim. `true` where the trim cannot be measured.
///
/// # Errors
///
/// The kernel's cancelled status.
fn may_read_as_a_point(
    k: &Kernel,
    trim: &BSplineCurve,
    surface: &crate::surface::surface::Surface,
) -> Result<bool> {
    let check_tol = crate::geom::tol::ZONE_TOL_3D / 10.0;
    match trim.trim_has_internal_pole(k, Some(surface), check_tol) {
        Err(e) if !e.is_cancelled() => Ok(true),
        read => read,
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
            // (a cut is kept only where fewer trims read as a point to the check, and planning one
            // proves enclosures: 17 s for two spans the check passed, in an imported part)
            let use_local_check = b.naming() != NamingScheme::Unknown;
            if use_local_check && !may_read_as_a_point(k, bs, &surf)? {
                continue;
            }
            let e_ivl = edge::interval(b, e)?;
            k.work_counters.add_trim_pole_cut_plan();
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

#[cfg(test)]
mod tests {
    use super::{
        bounded_curve_distance_within, cut_one_trim_pole_piece, midline_curve,
        midline_curve_with_blend,
    };
    use crate::curve::curve::Curve;
    use crate::curve::line::Line;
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

    /// A short arc of radius 5 and its chord, the two sides of a thin flat face (#36322), and
    /// the arc's rise over the chord, `5 (1 - cos h)` for the half angle `h`: their largest gap.
    /// `tan(h / 2)` is 1/100, so `cos h` is 9999/10001 and `sin h` is 200/10001.
    fn arc_and_chord() -> (Curve, Curve, f64) {
        let (cos, sin) = (9999.0 / 10001.0, 200.0 / 10001.0);
        let (x, y) = (5.0 * cos, 5.0 * sin);
        // The arc's rational Bezier form: the middle control point where the end tangents
        // meet, at 5 / cos h, weighted by cos h (stored multiplied by it).
        let cpts = [(x, -y, 1.0), (5.0, 0.0, cos), (x, y, 1.0)]
            .map(|(x, y, w)| CPoint { x, y, z: 0.0, w })
            .to_vec();
        let nurb = Nurbs::new(cpts, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).expect("arc nurb");
        let arc = Curve::from(BSplineCurve::from_nurb(nurb, 3, true));
        let (start, end) = (Point3::new(x, -y, 0.0), Point3::new(x, y, 0.0));
        let chord = Curve::from(Line::create_line_segment(3, start, end, None).expect("chord"));
        (arc, chord, 10.0 / 10001.0)
    }

    /// An arc and its chord are proved farther apart than any tolerance under the arc's rise,
    /// in either order and direction, and never than one over it.
    #[test]
    fn two_curves_are_proved_apart_only_under_their_true_gap() {
        let (arc, chord, rise) = arc_and_chord();
        let iv = chord.natural_interval();
        for along in [[iv.min(), iv.max()], [iv.max(), iv.min()]] {
            for (share, apart) in [(0.01, true), (0.9, true), (1.001, false), (10.0, false)] {
                let tol = share * rise;
                let ab =
                    super::bounds::proved_apart(&arc, [0.0, 1.0], &chord, along, tol).expect("ok");
                let ba =
                    super::bounds::proved_apart(&chord, along, &arc, [0.0, 1.0], tol).expect("ok");
                assert_eq!((ab, ba), (apart, apart), "{share} of the rise, {along:?}");
            }
            let nan = super::bounds::proved_apart(&arc, [0.0, 1.0], &chord, along, f64::NAN);
            assert!(!nan.expect("ok"), "nothing is proved against a NaN");
        }
    }

    /// The two sides of a thin face whose gap is over the tolerance are refused by the proof
    /// that they lie apart, with no bound of how far (#36322: finding that bound for every such
    /// face of a body was nearly the whole repair). Within the tolerance they are still bounded.
    #[test]
    fn the_sides_of_a_thin_face_wider_than_the_tolerance_get_no_bound() {
        let k = Kernel::default();
        let (arc, chord, rise) = arc_and_chord();
        let iv = chord.natural_interval();
        let distance = |tol: f64| {
            let along = [iv.min(), iv.max()];
            bounded_curve_distance_within(&k, &arc, [0.0, 1.0], &chord, along, tol).expect("ok")
        };
        assert_eq!(distance(1e-5), None);
        let bound = distance(2.0 * rise).expect("a bound within the tolerance");
        assert!(
            (rise * (1.0 - 1e-9)..=2.0 * rise).contains(&bound),
            "{bound} against a rise of {rise}"
        );
    }

    /// A repair stopped while the two sides of a thin face are proved apart says that it was
    /// stopped, not that the face was refused.
    #[test]
    fn a_stop_while_two_sides_are_proved_apart_is_not_a_refusal() {
        let (arc, chord, _) = arc_and_chord();
        let iv = chord.natural_interval();
        let token = crate::kernel::CancelToken::new();
        let mut k = Kernel::default();
        k.set_cancel_token(token.clone());
        let distance = |k: &Kernel| {
            let along = [iv.min(), iv.max()];
            bounded_curve_distance_within(k, &arc, [0.0, 1.0], &chord, along, 1e-5)
        };
        assert_eq!(distance(&k).expect("ok"), None);
        token.cancel();
        let stopped = distance(&k);
        assert!(
            matches!(stopped, Err(crate::SolidError::Cancelled { .. })),
            "{stopped:?}"
        );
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

    /// A box's UV trim with a span of 0.5e-6 or 1.5e-6 mm in its middle: the check (at 1e-6 mm)
    /// reads the first as one point, and it is cut out; it passes the second, though the cut
    /// itself takes spans up to 2e-6 mm, so no cut is planned for it, nor for any of the box's
    /// other trims. (Planning the cuts of two such spans took most of the 17 s an imported part
    /// took to open, and both were thrown away.)
    #[test]
    fn a_trim_span_the_check_passes_is_not_planned_to_be_cut() {
        use crate::topology::edgeuse::p1 as eu1;
        for (span, cut) in [(0.5e-6, true), (1.5e-6, false)] {
            let mut k = Kernel::default();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::ZERO,
                10.0,
                10.0,
                10.0,
            )
            .unwrap();
            let eu = b
                .edgeuses()
                .ids()
                .find(|&e| matches!(eu1::uv_trim_curve(&b, e), Ok((Some(_), Some(h))) if h == e))
                .unwrap();
            let line = eu1::uv_trim_curve(&b, eu).unwrap().0.unwrap();
            let ivl = line.natural_interval();
            let at = [0.0, 0.5, 0.5 + span / 10.0, 1.0].map(|s| ivl.evaluate(s));
            let points: Vec<CPoint> = at
                .iter()
                .map(|&t| line.evaluate_point(&k, t).unwrap())
                .map(|p| CPoint::new(p.x, p.y, 0.0, 1.0))
                .collect();
            let knots = [at[0], at[0], at[1], at[2], at[3], at[3]];
            let trim = BSplineCurve::from_data(2, 3, 5, 1, &points, &knots).unwrap();
            let arg = eu1::UvTrimCurveArg::New(Box::new(Curve::from(trim)));
            eu1::set_uv_trim_curve(&mut b, eu, arg, 0.0, true, None).unwrap();
            let mut healed = super::Healed::default();
            let repaired =
                super::repair_trim_pole_spans_on_valid_edges(&mut k, &mut b, &mut healed).unwrap();
            assert_eq!(repaired, cut, "a span of {span:e}");
            assert_eq!(healed.partial_rebuilt_trims, usize::from(cut));
            assert_eq!(k.work_counters.trim_pole_cut_plans(), u64::from(cut));
            let after = eu1::uv_trim_curve(&b, eu).unwrap().0.unwrap();
            let points = super::b_spline_of(after).unwrap().number_control_points();
            assert_eq!(points.unwrap(), if cut { 3 } else { 4 });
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

    /// (solidcraft#40645 review) An observer that panics as the candidate's calls are told finds its
    /// records settled: called before that, it left their undo log running, which the next
    /// candidate then took for one around itself. So does one that panics as the candidate opens, at a
    /// call that came with the lease of an edit ended since (#39522 review).
    #[test]
    fn an_observer_that_panics_leaves_no_undo_log_running() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::context::{Context, NotifyCallback};
        use crate::geom::object::{notify, NotifyOperation, ObjectRef};
        use crate::topology::edge::NotifyEnv;
        use crate::topology::topology::NotifyRecords;
        use std::panic::{catch_unwind, AssertUnwindSafe};

        #[derive(Debug)]
        struct Panics;
        impl NotifyCallback for Panics {
            fn execute(
                &mut self,
                _: NotifyOperation,
                _: ObjectRef,
                _: Option<ObjectRef>,
                _: Option<ObjectRef>,
                _: Option<ObjectRef>,
            ) -> crate::error::Result<()> {
                panic!("the observer panics");
            }
        }
        let key_of = |_: crate::error::EntityRef| ObjectRef {
            type_code: crate::topology::edge::TYPE,
            key: ObjectKey(7),
        };
        let edge = key_of(crate::error::EntityRef::Edge(crate::EdgeId::from_index(0)));
        let destroy = |context: Option<&mut Context>| {
            notify(
                context,
                NotifyOperation::Destruction,
                edge,
                None,
                None,
                None,
            );
        };
        for at_the_opening in [false, true] {
            let mut context = Context::default();
            context.set_user_notify_callback(Some(Box::new(Panics)));
            if at_the_opening {
                let mut first = std::mem::take(&mut context);
                let edit = first.open_candidate();
                destroy(Some(&mut first));
                context.install_lease(first.take_lease());
                first.close_candidate(edit, true);
            }
            let mut records = NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: Some(&mut context),
                key_of: &key_of,
            };
            let mut k = Kernel::default();
            let (mut b, _) = pin_with_wide_top_corners(&mut k);
            let mut ran = false;
            let told = catch_unwind(AssertUnwindSafe(|| {
                let op =
                    |_: &mut Kernel, _: &mut crate::topology::Brep, env: &mut NotifyEnv<'_>| {
                        ran = true;
                        destroy(env.context.as_deref_mut());
                        Ok(true)
                    };
                super::try_with_rollback_env(&mut k, &mut b, &mut env, 0.0, 0.0, &[], op)
            }));
            assert!(told.is_err(), "the observer was not called");
            assert_eq!(ran, !at_the_opening, "where it was called");
            assert!(!records.logs_for_undo(), "at the opening: {at_the_opening}");
        }
    }

    /// A candidate that unwinds is refused like one that fails: its observer calls are dropped,
    /// the records come back, and the context delivers again once the panic is caught.
    #[test]
    fn an_unwinding_candidate_leaves_the_context_delivering() {
        use crate::geom::attribute::AttributeStore;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::context::Context;
        use crate::geom::object::{notify, NotifyOperation, ObjectRef};
        use crate::topology::edge::notification_test_support as callbacks;
        use crate::topology::edge::NotifyEnv;
        use crate::topology::topology::NotifyRecords;
        use crate::topology::Brep;
        use std::panic::{catch_unwind, AssertUnwindSafe};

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
        let edge_ref = key_of(crate::error::EntityRef::Edge(crate::EdgeId::from_index(0)));
        {
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: Some(&mut context),
                key_of: &key_of,
            };
            let caught = catch_unwind(AssertUnwindSafe(|| {
                super::try_with_rollback_env(
                    &mut k,
                    &mut b,
                    &mut env,
                    0.0,
                    0.0,
                    &[],
                    |_, _, env| {
                        notify(
                            env.context.as_deref_mut(),
                            NotifyOperation::Destruction,
                            edge_ref,
                            None,
                            None,
                            None,
                        );
                        panic!("candidate unwinds");
                    },
                )
            }));
            assert!(caught.is_err());
        }
        assert_eq!(
            events.lock().unwrap().len(),
            0,
            "an unwound candidate reached observers"
        );
        // No scope is left open: the next call goes straight to the observers.
        notify(
            Some(&mut context),
            NotifyOperation::Destruction,
            edge_ref,
            None,
            None,
            None,
        );
        assert!(
            !events.lock().unwrap().is_empty(),
            "the context still holds calls back after the unwind"
        );
    }

    /// #39522 (review): an application's attribute value that panics as the store is copied for a
    /// candidate, or as the refused candidate's store is dropped, leaves no scope open: the next call
    /// goes straight to the observers.
    #[test]
    fn an_attribute_that_panics_leaves_no_candidate_open() {
        use crate::geom::attribute::{
            ApplicationValue, Attribute, AttributeHandlers, AttributeStore, AttributeValue,
            Behavior, ObjectKey,
        };
        use crate::geom::context::Context;
        use crate::geom::object::{notify, NotifyOperation, ObjectRef};
        use crate::topology::edge::notification_test_support as callbacks;
        use crate::topology::edge::NotifyEnv;
        use crate::topology::topology::NotifyRecords;
        use crate::topology::Brep;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        use std::sync::atomic::{AtomicU8, Ordering};
        use std::sync::Arc;

        const CLONED: u8 = 1;
        const DROPPED: u8 = 2;
        /// Panics once, at what the shared number says.
        #[derive(Debug)]
        struct Fails(Arc<AtomicU8>);
        impl Fails {
            fn at(&self, what: u8) {
                let now = self
                    .0
                    .compare_exchange(what, 0, Ordering::SeqCst, Ordering::SeqCst);
                assert!(now.is_err(), "the application's value panics");
            }
        }
        impl Clone for Fails {
            fn clone(&self) -> Self {
                self.at(CLONED);
                Self(self.0.clone())
            }
        }
        impl Drop for Fails {
            fn drop(&mut self) {
                self.at(DROPPED);
            }
        }
        impl PartialEq for Fails {
            fn eq(&self, other: &Self) -> bool {
                Arc::ptr_eq(&self.0, &other.0)
            }
        }
        impl AttributeHandlers for Fails {}

        let key_of = |_: crate::error::EntityRef| ObjectRef {
            type_code: crate::topology::edge::TYPE,
            key: ObjectKey(7),
        };
        let edge_ref = key_of(crate::error::EntityRef::Edge(crate::EdgeId::from_index(0)));
        for at in [CLONED, DROPPED] {
            let mut k = Kernel::default();
            let mut b = Brep::new();
            let mut context = Context::default();
            let events = callbacks::install(&mut context);
            let mut records = NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let fails = Arc::new(AtomicU8::new(0));
            let value = AttributeValue::Application(ApplicationValue::new(Fails(fails.clone())));
            attributes
                .insert(Attribute::with_value(1, Behavior::Copy, value))
                .unwrap();
            fails.store(at, Ordering::SeqCst);
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: Some(&mut context),
                key_of: &key_of,
            };
            let caught = catch_unwind(AssertUnwindSafe(|| {
                super::try_with_rollback_env(&mut k, &mut b, &mut env, 0.0, 0.0, &[], |_, _, _| {
                    Ok(false)
                })
            }));
            assert!(caught.is_err(), "nothing panicked at {at}");
            assert_eq!(fails.load(Ordering::SeqCst), 0);
            notify(
                Some(&mut context),
                NotifyOperation::Destruction,
                edge_ref,
                None,
                None,
                None,
            );
            assert!(
                !events.lock().unwrap().is_empty(),
                "the context holds calls back after a panic at {at}"
            );
        }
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

    /// A pin 1e-3 by 1e-3 across and 10 long, whose four top corners have a tolerance of 2e-3:
    /// every two corners across a top diagonal are within tolerance of each other, so each two
    /// edges in a row round the top are a pinched-vertex candidate. Merging the corners moves
    /// the edges that meet them 5e-4 off their faces, past half their own tolerance, so the
    /// candidate's certification refuses each of its three targets. Returns the pin and its top.
    fn pin_with_wide_top_corners(
        k: &mut Kernel,
    ) -> (crate::topology::Brep, crate::topology::FaceId) {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::{brep::p1, vertex};

        let mut b = create_box(k, Point3::ZERO, 1e-3, 1e-3, 10.0).unwrap();
        for v in b.vertex_list().to_vec() {
            if vertex::point(&b, v).unwrap().z > 5.0 {
                b.vertex_mut(v).unwrap().tolerance = 2e-3;
            }
        }
        let top = p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                crate::topology::face::p4::vertices(&b, f, None, false, None)
                    .unwrap()
                    .iter()
                    .all(|&v| vertex::point(&b, v).unwrap().z > 5.0)
            })
            .unwrap();
        (b, top)
    }

    /// A pinched-vertex candidate that its certification refuses costs no copy of the body
    /// (#32995): with one copy of the whole body per target, the heal of a body with many such
    /// candidates grew with the candidates times the body's size.
    #[test]
    fn a_pinched_vertex_candidate_refused_by_its_certification_copies_no_body() {
        use crate::geom::attribute::AttributeStore;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::object::ObjectRef;
        use crate::topology::edge::NotifyEnv;
        use crate::topology::edgeuse::p1 as eu1;
        use crate::topology::face::p2 as face2;
        use crate::topology::loopuse as lu1;
        use crate::topology::topology::NotifyRecords;
        use crate::topology::{edge, vertex, vertexuse};

        let mut k = Kernel::default();
        let (mut b, top) = pin_with_wide_top_corners(&mut k);
        let edges_before = b.edge_list().len();
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let key_of = |_: crate::error::EntityRef| ObjectRef {
            type_code: edge::TYPE,
            key: ObjectKey(7),
        };
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        let loops = face2::loops(&b, top, false, None).unwrap();
        let (lu0, Some(_)) = lu1::loop_loopuses(&b, loops[0]).unwrap() else {
            panic!("the top's loop has its two uses");
        };
        let eus = lu1::edgeuses(&b, lu0, None, None).unwrap();
        assert_eq!(eus.len(), 4);
        k.work_counters.reset();
        for i in 0..eus.len() {
            let (eu_a, eu_b) = (eus[i], eus[(i + 1) % eus.len()]);
            // a candidate: the corners across the top's diagonal, within tolerance, no edge between
            let start = |eu| vertexuse::vertex(&b, eu1::vertexuse(&b, eu).unwrap().unwrap());
            let va = start(eu_a).unwrap().unwrap();
            let vb = start(eus[(i + 2) % eus.len()]).unwrap().unwrap();
            let gap = super::bounds::points(
                vertex::point(&b, va).unwrap(),
                vertex::point(&b, vb).unwrap(),
            )
            .unwrap();
            assert!(gap < 2e-3 && !super::has_edge_between(&b, va, vb).unwrap());
            let folded = super::try_vertex_close_merge_and_fold(
                &mut k,
                &mut b,
                &mut env,
                top,
                loops[0],
                eu_a,
                eu_b,
                &mut super::RefusedReends::default(),
            )
            .unwrap();
            assert!(folded.is_none(), "pair {i} was healed: {folded:?}");
        }
        assert_eq!(k.work_counters.heal_candidate_snapshots(), 0);
        assert_eq!(k.work_counters.heal_candidate_checks(), 0);
        assert_eq!(b.edge_list().len(), edges_before);
        assert!(b
            .edge_list()
            .iter()
            .all(|&e| edge::tolerance(&b, e).unwrap() < 1e-3));
    }

    /// The checks of the body as it was before a candidate edit are made only for an edit that
    /// its rollback guard keeps up to them (#32995): one refused by the edit itself costs
    /// none, one kept costs them once, and both leave the body as they should.
    #[test]
    fn a_refused_candidate_edit_checks_nothing_of_the_body_before_it() {
        let mut k = Kernel::default();
        let (mut b, top) = pin_with_wide_top_corners(&mut k);
        let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
        let moved = b.vertex_list()[0];
        let at = crate::topology::vertex::point(&b, moved).unwrap();
        k.work_counters.reset();
        let kept = super::try_with_rollback(&mut k, &mut b, 0.0, 0.0, &faces, |_, b| {
            b.vertex_mut(moved)?.point = Point3::new(at.x + 1.0, at.y, at.z);
            Ok(false)
        })
        .unwrap();
        assert!(!kept);
        assert_eq!(crate::topology::vertex::point(&b, moved).unwrap(), at);
        assert_eq!(k.work_counters.heal_candidate_snapshots(), 1);
        assert_eq!(k.work_counters.heal_candidate_checks(), 0);

        let kept =
            super::try_with_rollback(&mut k, &mut b, 0.0, 0.0, &[top], |_, _| Ok(true)).unwrap();
        assert!(kept, "an edit that changes nothing is kept");
        assert_eq!(k.work_counters.heal_candidate_checks(), 1);
    }

    /// A notifying environment over fresh records, for a candidate edit made in a test.
    fn with_env<R>(f: impl FnOnce(&mut crate::topology::edge::NotifyEnv<'_>) -> R) -> R {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::topology::topology::NotifyRecords;

        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let key_of = |_: crate::error::EntityRef| ObjectRef {
            type_code: crate::topology::edge::TYPE,
            key: ObjectKey(7),
        };
        let mut env = crate::topology::edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        f(&mut env)
    }

    /// The edge uses in order round the first loop of `face`, from its first use.
    fn loop_edgeuses(
        b: &crate::topology::Brep,
        face: crate::topology::FaceId,
    ) -> (crate::topology::LoopId, Vec<crate::topology::EdgeuseId>) {
        use crate::topology::face::p2 as face2;
        use crate::topology::loopuse as lu1;

        let loops = face2::loops(b, face, false, None).unwrap();
        let (lu0, _) = lu1::loop_loopuses(b, loops[0]).unwrap();
        (loops[0], lu1::edgeuses(b, lu0, None, None).unwrap())
    }

    /// A pinched pair refused on the body as it is is refused again unasked from the loop of
    /// the other face its edges bound, with the same vertices and targets, until the body is
    /// written (#32995): half the certifications of a heal of a ring of such pairs repeated one.
    #[test]
    fn a_refused_pinched_pair_is_not_certified_again_until_the_body_changes() {
        use crate::topology::vertex;

        let mut k = Kernel::default();
        let (mut b, top) = pin_with_wide_top_corners(&mut k);
        let (loop_id, eus) = loop_edgeuses(&b, top);
        let mut refused = super::RefusedReends::default();
        with_env(|env| {
            let folded = super::try_vertex_close_merge_and_fold(
                &mut k,
                &mut b,
                env,
                top,
                loop_id,
                eus[0],
                eus[1],
                &mut refused,
            )
            .unwrap();
            assert!(folded.is_none(), "{folded:?}");
        });
        // Its three targets, each refused by its certification, are remembered.
        assert_eq!(refused.refused.len(), 3);
        let noted: Vec<super::ReendKey> = refused.refused.iter().cloned().collect();
        for key in &noted {
            assert!(refused.was_refused(&b, key));
            // the edges skipped are a set: the other order is the same re-end
            let (v_keep, v_drop, p, skip) = key.clone();
            let mut other = skip.clone();
            other.reverse();
            let p = Point3::new(
                f64::from_bits(p[0]),
                f64::from_bits(p[1]),
                f64::from_bits(p[2]),
            );
            assert!(refused.was_refused(&b, &super::RefusedReends::key(v_keep, v_drop, p, &other)));
        }
        // Any write to the body forgets them, even one that changes nothing.
        let v = b.vertex_list()[0];
        let tol = vertex::tolerance(&b, v).unwrap();
        b.vertex_mut(v).unwrap().tolerance = tol;
        assert!(noted.iter().all(|key| !refused.was_refused(&b, key)));
        assert!(refused.refused.is_empty());
    }

    /// Where the look for re-ends to plan ahead fails, the round plans each in its turn as it
    /// does without workers; a cancellation in it still stops the heal.
    #[test]
    fn a_failed_look_for_reends_ahead_folds_as_without_workers() {
        use super::{invalid, SolidError, OP};
        let round = |serial: bool| {
            let mut k = Kernel::default();
            let (mut b, _) = pin_with_wide_top_corners(&mut k);
            k.work_counters.reset();
            if serial {
                k.cancel = Some(crate::kernel::CancelToken::after_polls(u64::MAX));
            }
            let mut healed = super::Healed::default();
            with_env(|env| super::fold_hairpins_round(&mut k, &mut b, env, &mut healed))
                .map(|any| (any, format!("{healed:?}"), format!("{:?}", k.work_counters)))
        };
        if crate::beside::declines(&Kernel::default()) {
            return;
        }
        let alone = round(true).unwrap();
        let (folded, failed) =
            crate::beside::failing::with(|| invalid("a failed look"), || round(false));
        assert_eq!(failed, 1);
        assert_eq!(folded.unwrap(), alone);
        let (stopped, failed) =
            crate::beside::failing::with(|| SolidError::cancelled(OP), || round(false));
        assert_eq!(failed, 1);
        assert!(stopped.is_err_and(|e| e.is_cancelled()));
    }

    /// A split hairpin that its certification refuses costs no copy of the body (#32995), as a
    /// refused pinched pair costs none. A triangular prism 10 long whose triangle's apex stands
    /// 1e-3 over its long side, with the apex's tolerance 2e-3: at each of the triangle's sharp
    /// corners, its long side and the short side to the apex are a split-hairpin candidate,
    /// refused by its certification. Before, each candidate took a copy of the whole body.
    #[test]
    fn a_split_hairpin_refused_by_its_certification_copies_no_body() {
        use crate::primitive::api_primitives::create_wedge;
        use crate::topology::{brep::p1, edge, vertex};

        let mut k = Kernel::default();
        let mut b = create_wedge(
            &mut k,
            Point3::ZERO,
            [10.0, 1e-3, 10.0],
            [4.0, 4.0],
            [0.0, 10.0],
        )
        .unwrap();
        for v in b.vertex_list().to_vec() {
            if vertex::point(&b, v).unwrap().y > 5e-4 {
                b.vertex_mut(v).unwrap().tolerance = 2e-3;
            }
        }
        let edges_before = b.edge_list().len();
        let triangles: Vec<_> = p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| loop_edgeuses(&b, f).1.len() == 3)
            .collect();
        assert_eq!(triangles.len(), 2);
        k.work_counters.reset();
        let mut candidates = 0;
        for f in triangles {
            let (loop_id, eus) = loop_edgeuses(&b, f);
            for i in 0..eus.len() {
                let (eu_a, eu_b) = (eus[i], eus[(i + 1) % eus.len()]);
                candidates +=
                    super::coincident_edges::split_hairpin_sides(&b, f, loop_id, eu_a, eu_b)
                        .unwrap()
                        .len();
                let split = with_env(|env| {
                    super::try_split_hairpin(&mut k, &mut b, env, f, loop_id, eu_a, eu_b).unwrap()
                });
                assert!(
                    split.is_none(),
                    "face {f:?}, pair {i} was healed: {split:?}"
                );
            }
        }
        assert!(candidates > 0);
        assert_eq!(k.work_counters.heal_candidate_snapshots(), 0);
        assert_eq!(b.edge_list().len(), edges_before);
        assert!(b
            .edge_list()
            .iter()
            .all(|&e| edge::tolerance(&b, e).unwrap() < 1e-3));
    }
}
