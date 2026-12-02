//! Certified healing of B-spline curve cusps and small-radius bends (`SmBSplineCurve::Test #13`
//! for 2D UV trims and `SmBSplineCurve::Test #14` for 3D edge curves) without raising any edge,
//! vertex, or face tolerance or loosening validation checks.
//!
//! ## 3D edge curves (`SmBSplineCurve::Test #14`)
//! In order from least invasive to tolerance-bounded refit:
//! 1. **Exact interval trim**: when the curve's natural domain extends past `edge.interval` and the
//!    failure lies outside the edge interval, trim the curve to `edge.interval` (identical
//!    geometry on the edge).
//! 2. **Exact edge split**: when `BSplineCurve::split_sharp_ends` splits end turns or when `Test
//!    #14` fails at an interior kink/bend, split the edge at those interior parameters (keeping
//!    `edge.tolerance` and preserving/splitting UV trims), provided every resulting edge passes
//!    `SmEdge::Test #7` (`length >= edge_tol`), every new vertex lies within half its tolerance
//!    of its incident faces (`point_face_gap_bound`), and every resulting edge passes `Test #14`.
//! 3. **Certified tolerance-bounded refit**: refit the curve with a smooth clamped cubic B-spline
//!    within `0.5 * edge.tolerance` (`refit_within` or smooth least-squares fit), accepted only
//!    when `assert_valid_on_edge` passes, both endpoints stay within half their vertices'
//!    tolerances, every incident face gap is certified within `0.5 * edge.tolerance`, and all
//!    UV trims remain (or rebuild) within `edge.tolerance`.
//!
//! ## 2D UV trim curves (`SmBSplineCurve::Test #13`)
//! When a 2D UV trim fails `Test #13` (for example due to a spurious drop spike, micro-oscillation,
//! or rational parameterization that `radius_clears_on_surface` cannot clear):
//! 1. Keep the exact UV endpoints `uv(t0)` and `uv(t1)` so loop closure and seam branches stay
//!    intact.
//! 2. Trace clean interior UV stations along `edge.interval` via damped Gauss-Newton closest-point
//!    projection onto the face's surface from both the existing trim and smooth continuation,
//!    filtering out local outlier spikes.
//! 3. Fit a smooth C2 clamped cubic B-spline (`approx_knots`) until:
//!    - control points lie inside the surface's finite non-periodic domain,
//!    - `assert_no_periodic_jump` passes,
//!    - `BSplineCurve::assert_valid_on_edge` passes with zero failures, and
//!    - `trim_same_parameter_gap_bound_within` certifies `max |C(t) - S(W(t))| <= allowed_gap`
//!      (never exceeding `edge.tolerance`, or the original certified gap if already larger).
//! 4. Install the replacement trim with `max_dist_to_surface = 0.0` so no tolerance grows.

use std::collections::BTreeSet;

use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result};
use crate::geom::assert_array::{AssertArray, ObjectKey};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::{are_same, ScaledZero};
use crate::geom::vector2d::Point2;
use crate::heal::stitch::bounds;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_PARAM, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::p3::EdgeEnds;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::crv_fit::p1::approx_knots;
use crate::nurbs::crv_fit::within::refit_within;
use crate::nurbs::crv_tool::p2::make_compatible;
use crate::nurbs::knots::KnotVector;
use crate::nurbs::math::NOW;
use crate::query::curve_surface_gap::{
    curve_face_gap_bound, point_face_gap_bound, trim_same_parameter_gap_bound_within,
};
use crate::surface::surface::Surface;
use crate::topology::brep::p1;
use crate::topology::brep::p9::{
    issue_curve_identity, make_vertex_split_edge_with_curve_identity, CurveIdentity,
};
use crate::topology::brep::validation::edge_ends;
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::face::p2 as face2;
use crate::topology::{
    loopuse as lu1, vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, VertexId,
};

const OP: &str = "heal::curve_cusps";

/// Share of edge tolerance allowed for 3D curve-to-face gap after refit (`SmBrep::Test #4`
/// checks against edge tolerance; SMLib's `SetUVTrimCurve` checks half).
const GAP_SHARE: f64 = 0.5;

/// An edge split to isolate a `SmBSplineCurve::Test #14` cusp or sharp end.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitCuspEdge {
    /// Original edge that was split.
    pub edge: EdgeId,
    /// Newly created edges (in addition to `edge`).
    pub new_edges: Vec<EdgeId>,
    /// Newly created vertices at the split parameters.
    pub new_vertices: Vec<VertexId>,
}

/// An edge whose 3D curve was refitted within tolerance to remove a `Test #14` cusp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RefitCuspEdge {
    /// Repaired edge.
    pub edge: EdgeId,
    /// Certified upper bound on edge-to-face gap after refit, mm.
    pub certified_gap: f64,
}

/// A 2D UV trim rebuilt to remove a `SmBSplineCurve::Test #13` cusp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HealedTrim {
    /// Edge owning the edge use.
    pub edge: EdgeId,
    /// Face owning the edge use.
    pub face: FaceId,
    /// Certified upper bound on `|C(t) - S(W(t))|` across the edge interval, mm.
    pub certified_gap: f64,
}

/// Why a failing edge curve or UV trim could not be healed safely.
#[derive(Debug, Clone, PartialEq)]
pub enum CuspRefusal {
    /// Required geometry (curve, surface, or vertices) was missing or invalid.
    MissingGeometry,
    /// Edge interval or natural domain could not be split or trimmed cleanly.
    InvalidInterval,
    /// Resulting split edge would be shorter than its tolerance (`SmEdge::Test #7`).
    SplitTooShort,
    /// Split or refit could not be certified within edge/vertex tolerances.
    NotCertifiedWithinTolerance,
    /// Candidate replacement curve or trim still failed validation checks.
    StillFailsCheck,
}

/// Summary of certified curve-cusp healing on a `Brep`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CurveCuspHealed {
    /// 3D edge curves trimmed to `edge.interval` without changing edge geometry.
    pub trimmed_edges: Vec<EdgeId>,
    /// Edges split at interior cusps or sharp ends.
    pub split_edges: Vec<SplitCuspEdge>,
    /// Edges whose 3D curves were smoothly refitted within tolerance.
    pub refit_edges: Vec<RefitCuspEdge>,
    /// 2D UV trim curves smoothly rebuilt and certified within tolerance.
    pub healed_trims: Vec<HealedTrim>,
    /// 3D edges failing `Test #14` that could not be healed safely.
    pub refused_edges: Vec<(EdgeId, CuspRefusal)>,
    /// 2D UV trims failing `Test #13` that could not be healed safely.
    pub refused_trims: Vec<(EdgeId, FaceId, CuspRefusal)>,
}

impl CurveCuspHealed {
    /// Whether any repair was applied.
    #[must_use]
    pub fn any_changed(&self) -> bool {
        !self.trimmed_edges.is_empty()
            || !self.split_edges.is_empty()
            || !self.refit_edges.is_empty()
            || !self.healed_trims.is_empty()
    }
}

/// Heals `SmBSplineCurve::Test #14` (3D edge curves) and `SmBSplineCurve::Test #13` (2D UV trim
/// curves) in `b` without raising any edge, vertex, or face tolerance.
///
/// # Errors
/// Cancellation and arena/geometry evaluation failures.
pub fn heal_curve_cusps(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
) -> Result<CurveCuspHealed> {
    let mut out = CurveCuspHealed::default();
    heal_3d_edge_cusps(k, b, env, &mut out)?;
    heal_2d_uv_trim_cusps(k, b, &mut out)?;
    Ok(out)
}

/// Evaluates `BSplineCurve::assert_valid_on_edge` and returns `(passed, reports)`.
fn check_bspline(
    k: &Kernel,
    bs: &BSplineCurve,
    key: ObjectKey,
    trim_surface: Option<&Surface>,
    ends: Option<&EdgeEnds>,
) -> Result<(bool, AssertArray)> {
    let mut copy = bs.clone();
    if copy.nurb.is_none() {
        let _ = ignored(copy.make_nurb())?;
    }
    let mut list = AssertArray::new();
    let ok = copy.assert_valid_on_edge(k, Some(&mut list), false, key, trim_surface, ends)?;
    Ok((ok, list))
}

/// Returns failing report parameters for `test_index` (`SmBSplineCurve::Test #13` or `#14`).
fn failing_params_for_test(list: &AssertArray, test_index: u64) -> Vec<f64> {
    list.reports()
        .iter()
        .filter(|r| !r.ok && !r.is_warning() && r.test_index == test_index)
        .map(|r| r.owner_param.x)
        .collect()
}

/// Whether `list` has any non-warning failure at all.
fn has_any_failure(ok: bool, list: &AssertArray) -> bool {
    !ok || list.reports().iter().any(|r| !r.ok && !r.is_warning())
}

/// Ensures `curve` has its NURB materialized for evaluation/certification when applicable.
fn prepared_curve_for_eval(k: &Kernel, curve: &Curve) -> Result<Curve> {
    let mut c = curve.clone_for_evaluation()?;
    match c.kind_mut() {
        CurveKind::BSpline(bs) if bs.nurb.is_none() => {
            let _ = ignored(bs.make_nurb())?;
        }
        CurveKind::Ellipse(el) if el.base().nurb.is_none() => {
            let _ = ignored(el.make_nurb(k))?;
        }
        _ => {}
    }
    Ok(c)
}

/// Maximum certified gap between `curve` on `ivl` and all incident faces of `e`.
fn max_certified_face_gap(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    curve: &BSplineCurve,
    ivl: [f64; 2],
    tol_limit: f64,
) -> Result<Option<f64>> {
    let faces = edge::faces(b, e, None)?;
    let floor = (tol_limit / 100.0).max(1e-12);
    let mut worst = 0.0_f64;
    for f in faces {
        let Some(gap) = curve_face_gap_bound(k, b, f, curve, ivl, floor)? else {
            return Ok(None);
        };
        if !gap.is_finite() {
            return Ok(None);
        }
        worst = worst.max(gap);
    }
    Ok(Some(worst))
}

/// Computes a tight certified bound on `|orig(t) - cand(t)|` over `ivl` by refining both NURB
/// curves to a common degree and knot vector before calling `bounds::curves`.
fn certified_3d_curve_shift(
    k: &Kernel,
    orig_curve: &Curve,
    cand: &BSplineCurve,
    ivl: Extent1d,
) -> Result<f64> {
    let range = [ivl.min(), ivl.max()];
    let cand_curve = Curve::from(cand.clone());
    if let CurveKind::BSpline(orig_bs) = orig_curve.kind() {
        let trimmed = orig_bs.trimmed(k, range[0], range[1])?;
        let orig_piece = trimmed.as_ref().unwrap_or(orig_bs);
        if let (Ok(n1), Ok(n2)) = (orig_piece.nurb_ref(), cand.nurb_ref()) {
            let mut pair = [n1.clone(), n2.clone()];
            if make_compatible(&mut pair).is_ok() {
                let [c1, c2] = pair;
                let b1 = Curve::from(BSplineCurve::from_nurb(c1, 3, false));
                let b2 = Curve::from(BSplineCurve::from_nurb(c2, 3, false));
                let r1 = b1.natural_interval();
                let r2 = b2.natural_interval();
                if r1 == r2 {
                    return bounds::curves(&b1, [r1.min(), r1.max()], &b2, [r2.min(), r2.max()]);
                }
            }
        }
    }
    bounds::curves(orig_curve, range, &cand_curve, range)
}

/// Checks whether a candidate 3D B-spline curve `cand` on `e` meets both vertex tolerances,
/// incident face tolerances, and minimum edge length.
fn validate_3d_replacement(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    cand: &BSplineCurve,
    ivl: Extent1d,
    orig_curve: &Curve,
    max_curve_shift: Option<f64>,
) -> Result<std::result::Result<f64, CuspRefusal>> {
    let edge_tol = edge::tolerance(b, e)?;
    let ends = edge_ends(k, b, e)?;
    let (ok, list) = check_bspline(k, cand, ObjectKey(u64::from(e.index())), None, Some(&ends))?;
    if has_any_failure(ok, &list) {
        return Ok(Err(CuspRefusal::StillFailsCheck));
    }
    let cand_curve = Curve::from(cand.clone());
    let cand_nat = cand_curve.natural_interval();
    let zero_min = 100.0 * ivl.min().scaled_zero();
    let zero_max = 100.0 * ivl.max().scaled_zero();
    if cand_nat.min() > ivl.min() + zero_min || cand_nat.max() < ivl.max() - zero_max {
        return Ok(Err(CuspRefusal::InvalidInterval));
    }
    let len = cand_curve.approximate_length(k, &ivl, 5, false)?.0;
    if !(len.is_finite() && len >= edge_tol - EFF_ZERO) {
        return Ok(Err(CuspRefusal::SplitTooShort));
    }

    // Check vertex endpoint distances against original and half vertex tolerance.
    let (v_start, v_end) = edge::start_end_vertices(b, e)?;
    let (Some(vs), Some(ve)) = (v_start, v_end) else {
        return Ok(Err(CuspRefusal::MissingGeometry));
    };
    for (vid, param) in [(vs, ivl.min()), (ve, ivl.max())] {
        let vrec = b.vertex(vid)?;
        let new_dist = bounds::point_at_curve(vrec.point, &cand_curve, param)?;
        let orig_dist = bounds::point_at_curve(vrec.point, orig_curve, param)?;
        let limit = if orig_dist.is_finite() && orig_dist > 0.5 * vrec.tolerance {
            orig_dist
        } else {
            0.5 * vrec.tolerance
        };
        if !(new_dist.is_finite() && new_dist <= limit) {
            return Ok(Err(CuspRefusal::NotCertifiedWithinTolerance));
        }
    }

    if let Some(allowed_shift) = max_curve_shift {
        let shift = certified_3d_curve_shift(k, orig_curve, cand, ivl)?;
        if !(shift.is_finite() && shift <= allowed_shift) {
            return Ok(Err(CuspRefusal::NotCertifiedWithinTolerance));
        }
    }

    let Some(face_gap) = max_certified_face_gap(k, b, e, cand, [ivl.min(), ivl.max()], edge_tol)?
    else {
        return Ok(Err(CuspRefusal::NotCertifiedWithinTolerance));
    };
    if face_gap > GAP_SHARE * edge_tol {
        // Allow only if the original curve already had a certified gap >= face_gap and <= edge_tol.
        let orig_gap = match orig_curve.kind() {
            CurveKind::BSpline(bs) => {
                max_certified_face_gap(k, b, e, bs, [ivl.min(), ivl.max()], edge_tol)?
            }
            _ => None,
        };
        let allowed = match orig_gap {
            Some(g) if g.is_finite() && g > GAP_SHARE * edge_tol && g <= edge_tol => g,
            _ => return Ok(Err(CuspRefusal::NotCertifiedWithinTolerance)),
        };
        if face_gap > allowed {
            return Ok(Err(CuspRefusal::NotCertifiedWithinTolerance));
        }
    }

    Ok(Ok(face_gap))
}

/// Checks whether existing UV trims on `e` remain certified within `edge.tolerance` of `cand_curve`,
/// rebuilding any failing/drifted trim smoothly via `rebuild_smooth_uv_trim`.
fn sync_trims_for_replaced_3d_curve(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    cand_curve: &Curve,
    ivl: Extent1d,
) -> Result<bool> {
    let edge_tol = edge::tolerance(b, e)?;
    let ends = edge_ends(k, b, e)?;
    let cand_eval = prepared_curve_for_eval(k, cand_curve)?;
    let eus = edge::edgeuses(b, e, None, None)?;
    let mut seen_holders = BTreeSet::new();
    for eu in eus {
        let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
        let Some(holder) = holder_opt else {
            continue;
        };
        if !seen_holders.insert(holder) {
            continue;
        }
        let Some(trim) = trim_opt.cloned() else {
            continue;
        };
        let Some(f) = eu1::face(b, holder)? else {
            continue;
        };
        let Some(surface) = b
            .face(f)?
            .surface
            .as_ref()
            .map(Surface::clone_for_evaluation)
            .transpose()?
        else {
            return Ok(false);
        };
        let gap_ok = trim_same_parameter_gap_bound_within(
            k,
            &surface,
            &cand_eval,
            &trim,
            [ivl.min(), ivl.max()],
            1e-12,
            [edge_tol, edge_tol],
            None,
        )?
        .is_some_and(|g| g.is_finite() && g <= edge_tol);
        let trim_valid = match trim.kind() {
            CurveKind::BSpline(bs) => {
                let (ok, list) = check_bspline(
                    k,
                    bs,
                    ObjectKey(u64::from(holder.index())),
                    Some(&surface),
                    Some(&ends),
                )?;
                !has_any_failure(ok, &list)
            }
            _ => true,
        };
        if gap_ok && trim_valid {
            continue;
        }
        let CurveKind::BSpline(orig_uv) = trim.kind() else {
            return Ok(false);
        };
        let Some((rebuilt, _)) = rebuild_smooth_uv_trim(
            k,
            b,
            holder,
            &surface,
            &cand_eval,
            orig_uv,
            ivl,
            edge_tol,
            edge_tol,
            &[],
            &ends,
        )?
        else {
            return Ok(false);
        };
        eu1::set_uv_trim_curve(
            b,
            holder,
            eu1::UvTrimCurveArg::New(Box::new(Curve::from(rebuilt))),
            0.0,
            true,
            None,
        )?;
    }
    Ok(true)
}

/// Phase 1: repairs 3D edge curves failing `SmBSplineCurve::Test #14`.
fn heal_3d_edge_cusps(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    out: &mut CurveCuspHealed,
) -> Result<()> {
    let edges = p1::edges(b, None)?;
    for e in edges {
        k.check_cancelled(OP)?;
        if b.edge(e).is_err() {
            continue;
        }
        let Some(orig_curve) = b.edge(e)?.curve.clone() else {
            continue;
        };
        let CurveKind::BSpline(orig_bs) = orig_curve.kind() else {
            continue;
        };
        if orig_bs.dim() != 3 {
            continue;
        }
        let ends = edge_ends(k, b, e)?;
        let (ok, list) = check_bspline(
            k,
            orig_bs,
            ObjectKey(u64::from(e.index())),
            None,
            Some(&ends),
        )?;
        let t_fails = failing_params_for_test(&list, 14);
        if ok || t_fails.is_empty() {
            continue;
        }

        let ivl = b.edge(e)?.interval;
        let edge_tol = edge::tolerance(b, e)?;
        let nat = orig_bs.natural_interval();

        // Strategy 14.1: trim excess curve outside `edge.interval` if exact on the edge.
        let zero_min = 100.0 * ivl.min().scaled_zero();
        let zero_max = 100.0 * ivl.max().scaled_zero();
        if ivl.min() > nat.min() + zero_min || ivl.max() < nat.max() - zero_max {
            if let Some(trimmed) = orig_bs.trimmed(k, ivl.min(), ivl.max())? {
                let t_nat = trimmed.natural_interval();
                if (t_nat.min() - ivl.min()).abs() <= zero_min
                    && (t_nat.max() - ivl.max()).abs() <= zero_max
                    && validate_3d_replacement(k, b, e, &trimmed, ivl, &orig_curve, None)?.is_ok()
                {
                    edge::replace_3d_curve(b, e, Some(Curve::from(trimmed)), env)?;
                    out.trimmed_edges.push(e);
                    continue;
                }
            }
        }

        // Strategy 14.2: split at sharp ends and/or interior cusp parameter(s).
        if let Some(split) = try_split_3d_cusp_edge(k, b, e, orig_bs, ivl, &t_fails, env)? {
            out.split_edges.push(split);
            continue;
        }

        // Strategy 14.3: tolerance-bounded smooth cubic refit (within 0.5 * edge_tol).
        if let Some(gap) =
            try_refit_3d_cusp_edge(k, b, e, orig_bs, &orig_curve, ivl, edge_tol, env)?
        {
            out.refit_edges.push(RefitCuspEdge {
                edge: e,
                certified_gap: gap,
            });
            continue;
        }

        out.refused_edges
            .push((e, CuspRefusal::NotCertifiedWithinTolerance));
    }
    Ok(())
}

/// Attempts to split `e` at interior `Test #14` parameters and/or `split_sharp_ends`,
/// keeping exact edge geometry and zero tolerance growth. Rolls back `b` on refusal.
fn try_split_3d_cusp_edge(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    orig_bs: &BSplineCurve,
    ivl: Extent1d,
    t_fails: &[f64],
    env: &mut NotifyEnv<'_>,
) -> Result<Option<SplitCuspEdge>> {
    let edge_tol = edge::tolerance(b, e)?;
    let (lo, hi) = (ivl.min(), ivl.max());
    let scaled_zero = EFF_ZERO_PARAM * (1.0 + lo.abs().max(hi.abs()));
    let mut split_params: Vec<f64> = Vec::new();

    let knots = orig_bs.knots(None).map(|(u, _)| u).unwrap_or_default();
    for &tf in t_fails {
        if tf.is_finite() && tf > lo + scaled_zero && tf < hi - scaled_zero {
            let mut p = tf;
            for &kv in &knots {
                if kv > lo + scaled_zero
                    && kv < hi - scaled_zero
                    && (kv - tf).abs() <= 1e-7 * (hi - lo)
                {
                    p = kv;
                    break;
                }
            }
            if !split_params.iter().any(|&x| (x - p).abs() <= scaled_zero) {
                split_params.push(p);
            }
        }
    }

    if split_params.is_empty() {
        let target = if (lo - orig_bs.natural_interval().min()).abs() > scaled_zero
            || (hi - orig_bs.natural_interval().max()).abs() > scaled_zero
        {
            orig_bs.trimmed(k, lo, hi)?
        } else {
            Some(orig_bs.clone())
        };
        if let Some(t_bs) = target {
            if let Some(pieces) = t_bs.split_sharp_ends(k)? {
                for piece in pieces.iter().take(pieces.len().saturating_sub(1)) {
                    let end = piece.natural_interval().max();
                    if end > lo + scaled_zero && end < hi - scaled_zero {
                        split_params.push(end);
                    }
                }
            }
        }
    }

    if split_params.is_empty() {
        return Ok(None);
    }
    split_params.sort_by(f64::total_cmp);

    b.with_rollback(
        |b| try_split_3d_cusp_edge_inner(k, b, e, edge_tol, scaled_zero, &split_params, env),
        |res| matches!(res, Ok(Some(_))),
    )
}

fn try_split_3d_cusp_edge_inner(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    edge_tol: f64,
    scaled_zero: f64,
    split_params: &[f64],
    env: &mut NotifyEnv<'_>,
) -> Result<Option<SplitCuspEdge>> {
    let mut active_edges = vec![e];
    let mut new_edges = Vec::new();
    let mut new_vertices = Vec::new();

    for &param in split_params {
        let Some(&target_edge) = active_edges.iter().find(|&&ed| {
            b.edge(ed)
                .is_ok_and(|rec| rec.interval.contains_value(param, scaled_zero))
        }) else {
            continue;
        };
        let Some((split_e, split_v)) = split_edge_preserving_trims(k, b, target_edge, param, env)?
        else {
            return Ok(None);
        };
        active_edges.push(split_e);
        new_edges.push(split_e);
        new_vertices.push(split_v);
    }

    // After splitting an interior cusp, an end on either half might still fail Test #14
    // against that half's speed: try `split_sharp_ends` on each active piece.
    let mut extra_splits = Vec::new();
    for &ed in &active_edges {
        let ed_rec = b.edge(ed)?;
        let ed_ivl = ed_rec.interval;
        if let Some(CurveKind::BSpline(bs)) = ed_rec.curve.as_ref().map(Curve::kind) {
            let ends = edge_ends(k, b, ed)?;
            let (ok, list) =
                check_bspline(k, bs, ObjectKey(u64::from(ed.index())), None, Some(&ends))?;
            if has_any_failure(ok, &list) {
                if let Some(pieces) = bs.split_sharp_ends(k)? {
                    for piece in pieces.iter().take(pieces.len().saturating_sub(1)) {
                        let s = piece.natural_interval().max();
                        let sz = EFF_ZERO_PARAM * (1.0 + s.abs());
                        if s > ed_ivl.min() + sz && s < ed_ivl.max() - sz {
                            extra_splits.push((ed, s));
                        }
                    }
                }
            }
        }
    }
    for (ed, s) in extra_splits {
        let Some((split_e, split_v)) = split_edge_preserving_trims(k, b, ed, s, env)? else {
            return Ok(None);
        };
        active_edges.push(split_e);
        new_edges.push(split_e);
        new_vertices.push(split_v);
    }

    // Certify all resulting edges and vertices.
    for &ed in &active_edges {
        let ed_rec = b.edge(ed)?;
        let ed_ivl = ed_rec.interval;
        let ed_tol = ed_rec.tolerance;
        if ed_tol > edge_tol {
            return Ok(None);
        }
        let Some(c) = ed_rec.curve.as_ref() else {
            return Ok(None);
        };
        let len = c.approximate_length(k, &ed_ivl, 5, false)?.0;
        if !(len.is_finite() && len >= ed_tol - EFF_ZERO) {
            return Ok(None);
        }
        let ends = edge_ends(k, b, ed)?;
        if let CurveKind::BSpline(bs) = c.kind() {
            let (ok, list) =
                check_bspline(k, bs, ObjectKey(u64::from(ed.index())), None, Some(&ends))?;
            if has_any_failure(ok, &list) {
                return Ok(None);
            }
        }
        for eu in edge::edgeuses(b, ed, None, None)? {
            let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
            let Some(holder) = holder_opt else {
                continue;
            };
            if holder != eu {
                continue;
            }
            let Some(trim) = trim_opt else {
                return Ok(None);
            };
            let Some(f) = eu1::face(b, holder)? else {
                continue;
            };
            let Some(surface) = b
                .face(f)?
                .surface
                .as_ref()
                .map(Surface::clone_for_evaluation)
                .transpose()?
            else {
                return Ok(None);
            };
            if let CurveKind::BSpline(bs) = trim.kind() {
                let (ok, list) = check_bspline(
                    k,
                    bs,
                    ObjectKey(u64::from(holder.index())),
                    Some(&surface),
                    Some(&ends),
                )?;
                if has_any_failure(ok, &list) {
                    return Ok(None);
                }
            }
        }
    }

    for &nv in &new_vertices {
        let vrec = b.vertex(nv)?;
        if vrec.tolerance > edge_tol {
            return Ok(None);
        }
        let pt = vrec.point;
        let v_tol = vrec.tolerance;
        for vu in vertex::vertexuses(b, nv)? {
            let Some(g) = vertexuse::vertex_face_gap(k, b, vu, true)? else {
                continue;
            };
            if g.face_uv == Point2::UNDEF || !g.face_uv.x.is_finite() || !g.face_uv.y.is_finite() {
                return Ok(None);
            }
            let Some(eu) = vertexuse::edgeuse(b, vu)? else {
                return Ok(None);
            };
            let Some(f) = eu1::face(b, eu)? else {
                continue;
            };
            let Some(gap) = point_face_gap_bound(k, b, f, pt, g.face_uv)? else {
                return Ok(None);
            };
            if !(gap.is_finite() && gap <= 0.5 * v_tol) {
                return Ok(None);
            }
        }
    }

    Ok(Some(SplitCuspEdge {
        edge: e,
        new_edges,
        new_vertices,
    }))
}

/// Splits `e` at `param`, preserving/splitting UV trims even when the trim lies between
/// `edge_tol / 100` and `edge_tol` of the split point.
fn split_edge_preserving_trims(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    param: f64,
    env: &mut NotifyEnv<'_>,
) -> Result<Option<(EdgeId, VertexId)>> {
    let orig_ivl = b.edge(e)?.interval;
    let orig_eus = edge::edgeuses(b, e, None, None)?;
    let mut saved_trims: Vec<(FaceId, Curve)> = Vec::new();
    let mut seen = BTreeSet::new();
    for eu in &orig_eus {
        let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, *eu)?;
        if let (Some(trim), Some(holder)) = (trim_opt, holder_opt) {
            if seen.insert(holder) {
                if let Some(f) = eu1::face(b, holder)? {
                    saved_trims.push((f, trim.clone()));
                }
            }
        }
    }

    let out = make_vertex_split_edge_with_curve_identity(
        k,
        b,
        e,
        param,
        env,
        CurveIdentity::Actual(&issue_curve_identity),
    )?;
    if !out.split {
        return Ok(None);
    }
    let (Some([e1, e2]), Some(nv)) = (out.edges, out.vertex) else {
        return Ok(None);
    };
    let new_edge = if e1 == e { e2 } else { e1 };

    for ed in [e1, e2] {
        let ed_ivl = b.edge(ed)?.interval;
        if !(ed_ivl.min() >= orig_ivl.min() - EFF_ZERO_PARAM
            && ed_ivl.max() <= orig_ivl.max() + EFF_ZERO_PARAM
            && ed_ivl.min() < ed_ivl.max())
        {
            return Ok(None);
        }
        for eu in edge::edgeuses(b, ed, None, None)? {
            if eu1::uv_trim_curve(b, eu)?.0.is_some() {
                continue;
            }
            let Some(f) = eu1::face(b, eu)? else {
                continue;
            };
            let Some((_, saved_trim)) = saved_trims.iter().find(|(sf, _)| *sf == f) else {
                continue;
            };
            let mut copy = saved_trim.copy(k)?;
            let mut sub_ivl = ed_ivl;
            copy.trim(
                k,
                &mut sub_ivl,
                crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
            )?;
            if !are_same(sub_ivl.min(), ed_ivl.min()) || !are_same(sub_ivl.max(), ed_ivl.max()) {
                copy.edit_parameterization(k, &ed_ivl)?;
            }
            eu1::set_uv_trim_curve(
                b,
                eu,
                eu1::UvTrimCurveArg::New(Box::new(copy)),
                0.0,
                false,
                None,
            )?;
        }
    }

    Ok(Some((new_edge, nv)))
}

/// Attempts a tolerance-bounded smooth cubic refit of `orig_bs` on `ivl` within `0.5 * edge_tol`.
fn try_refit_3d_cusp_edge(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    orig_bs: &BSplineCurve,
    orig_curve: &Curve,
    ivl: Extent1d,
    edge_tol: f64,
    env: &mut NotifyEnv<'_>,
) -> Result<Option<f64>> {
    let Some(source_bs) = orig_bs.trimmed(k, ivl.min(), ivl.max())? else {
        return Ok(None);
    };
    let source_nurb = match source_bs.nurb_ref() {
        Ok(n) => n.clone(),
        Err(_) => return Ok(None),
    };
    let allowed_shift = GAP_SHARE * edge_tol;

    // 1. Try `refit_within` at tolerance budgets within `allowed_shift`.
    if !source_bs.is_rational()? {
        for &target in &[0.25 * edge_tol, 0.4 * edge_tol, 0.1 * edge_tol] {
            if !(target.is_finite() && target > 0.0) {
                continue;
            }
            if let Ok(fit) = refit_within(&source_nurb, 3, target, None, None, 128) {
                if fit.bound.is_finite() && fit.bound <= allowed_shift {
                    let cand = BSplineCurve::from_nurb(fit.curve, 3, false);
                    let res = b.with_rollback(
                        |b| {
                            let Ok(Ok(gap)) = validate_3d_replacement(
                                k,
                                b,
                                e,
                                &cand,
                                ivl,
                                orig_curve,
                                Some(allowed_shift),
                            ) else {
                                return Ok(None);
                            };
                            let cand_curve = Curve::from(cand.clone());
                            if sync_trims_for_replaced_3d_curve(k, b, e, &cand_curve, ivl)? {
                                edge::replace_3d_curve(b, e, Some(cand_curve), env)?;
                                Ok(Some(gap))
                            } else {
                                Ok(None)
                            }
                        },
                        |r| matches!(r, Ok(Some(_))),
                    )?;
                    if res.is_some() {
                        return Ok(res);
                    }
                }
            }
        }
    }

    // 2. Fallback: smooth uniform-knot cubic least-squares fit (`approx_knots`).
    let [t0, t1] = [ivl.min(), ivl.max()];
    let mut samples = Vec::new();
    let mut params = Vec::new();
    let sample_count = 64usize;
    for i in 0..=sample_count {
        let t = if i == sample_count {
            t1
        } else {
            t0 + (t1 - t0) * (i as f64) / (sample_count as f64)
        };
        let Ok(p) = orig_curve.evaluate_point(k, t) else {
            return Ok(None);
        };
        samples.push(Vec3::new(p.x, p.y, p.z));
        params.push(t);
    }

    for &spans in &[8usize, 16, 32] {
        let Some(cand) = fit_clamped_cubic(&samples, &params, [t0, t1], spans, 3)? else {
            continue;
        };
        let res = b.with_rollback(
            |b| {
                let Ok(Ok(gap)) =
                    validate_3d_replacement(k, b, e, &cand, ivl, orig_curve, Some(allowed_shift))
                else {
                    return Ok(None);
                };
                let cand_curve = Curve::from(cand.clone());
                if sync_trims_for_replaced_3d_curve(k, b, e, &cand_curve, ivl)? {
                    edge::replace_3d_curve(b, e, Some(cand_curve), env)?;
                    Ok(Some(gap))
                } else {
                    Ok(None)
                }
            },
            |r| matches!(r, Ok(Some(_))),
        )?;
        if res.is_some() {
            return Ok(res);
        }
    }

    Ok(None)
}

/// Phase 2: repairs 2D UV trim curves failing `SmBSplineCurve::Test #13`.
fn heal_2d_uv_trim_cusps(k: &mut Kernel, b: &mut Brep, out: &mut CurveCuspHealed) -> Result<()> {
    let faces = p1::faces(b, None)?;
    let mut visited_holders = BTreeSet::new();
    for f in faces {
        k.check_cancelled(OP)?;
        let Some(surface) = b
            .face(f)?
            .surface
            .as_ref()
            .map(Surface::clone_for_evaluation)
            .transpose()?
        else {
            continue;
        };
        let loops = face2::loops(b, f, false, None)?;
        let mut eus = Vec::new();
        for l in loops {
            eus.extend(lu1::loop_edgeuses(b, l)?);
        }
        for eu in eus {
            k.check_cancelled(OP)?;
            let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
            let Some(holder) = holder_opt else {
                continue;
            };
            if !visited_holders.insert(holder) {
                continue;
            }
            let Some(orig_trim) = trim_opt.cloned() else {
                continue;
            };
            let CurveKind::BSpline(orig_bs) = orig_trim.kind() else {
                continue;
            };
            if orig_bs.dim() != 2 {
                continue;
            }
            let Some(e) = eu1::edge(b, holder)? else {
                continue;
            };
            let ends = edge_ends(k, b, e)?;
            let (ok, list) = check_bspline(
                k,
                orig_bs,
                ObjectKey(u64::from(holder.index())),
                Some(&surface),
                Some(&ends),
            )?;
            let t_fails = failing_params_for_test(&list, 13);
            if ok || t_fails.is_empty() {
                continue;
            }

            let ivl = b.edge(e)?.interval;
            let edge_tol = edge::tolerance(b, e)?;
            let Some(edge_curve) = b.edge(e)?.curve.as_ref() else {
                out.refused_trims.push((e, f, CuspRefusal::MissingGeometry));
                continue;
            };
            let edge_eval = prepared_curve_for_eval(k, edge_curve)?;

            let orig_gap = trim_same_parameter_gap_bound_within(
                k,
                &surface,
                &edge_eval,
                &orig_trim,
                [ivl.min(), ivl.max()],
                1e-12,
                [edge_tol, edge_tol * 100.0],
                None,
            )?;
            let allowed_gap = match orig_gap {
                Some(g) if g.is_finite() && g > edge_tol => g,
                _ => edge_tol,
            };

            match rebuild_smooth_uv_trim(
                k,
                b,
                holder,
                &surface,
                &edge_eval,
                orig_bs,
                ivl,
                edge_tol,
                allowed_gap,
                &t_fails,
                &ends,
            )? {
                Some((rebuilt, gap)) => {
                    eu1::set_uv_trim_curve(
                        b,
                        holder,
                        eu1::UvTrimCurveArg::New(Box::new(Curve::from(rebuilt))),
                        0.0,
                        true,
                        None,
                    )?;
                    out.healed_trims.push(HealedTrim {
                        edge: e,
                        face: f,
                        certified_gap: gap,
                    });
                }
                None => {
                    out.refused_trims
                        .push((e, f, CuspRefusal::NotCertifiedWithinTolerance));
                }
            }
        }
    }
    Ok(())
}

/// UV domain constraints for clamping closest-point projections.
#[derive(Clone, Copy)]
struct UvClamp {
    u_bounds: Option<[f64; 2]>,
    v_bounds: Option<[f64; 2]>,
    surf_domain: Extent2d,
    closed_u: bool,
    closed_v: bool,
}

impl UvClamp {
    fn from_surface(k: &Kernel, surface: &Surface) -> Result<Self> {
        let surf_domain = surface.natural_uv_domain_with_nurb(k)?;
        let closed_u = surface
            .is_closed(k, &surf_domain, SurfParamType::U, None, false)?
            .0;
        let closed_v = surface
            .is_closed(k, &surf_domain, SurfParamType::V, None, false)?
            .0;
        let finite_bounds = |lo: f64, hi: f64, closed: bool| {
            if !closed && lo.is_finite() && hi.is_finite() && hi > lo && (hi - lo) < 1e8 {
                Some([lo, hi])
            } else {
                None
            }
        };
        Ok(Self {
            u_bounds: finite_bounds(surf_domain.u_min(), surf_domain.u_max(), closed_u),
            v_bounds: finite_bounds(surf_domain.v_min(), surf_domain.v_max(), closed_v),
            surf_domain,
            closed_u,
            closed_v,
        })
    }

    fn clamp(&self, uv: [f64; 2]) -> [f64; 2] {
        let u = match self.u_bounds {
            Some([lo, hi]) => uv[0].max(lo).min(hi),
            None => uv[0],
        };
        let v = match self.v_bounds {
            Some([lo, hi]) => uv[1].max(lo).min(hi),
            None => uv[1],
        };
        [u, v]
    }

    fn control_points_within(&self, bs: &BSplineCurve) -> bool {
        let Ok((pts, _)) = bs.control_polygon() else {
            return false;
        };
        let eps = 1e-12;
        pts.iter().all(|p| {
            let u_ok = self
                .u_bounds
                .is_none_or(|[lo, hi]| p.x >= lo - eps && p.x <= hi + eps);
            let v_ok = self
                .v_bounds
                .is_none_or(|[lo, hi]| p.y >= lo - eps && p.y <= hi + eps);
            u_ok && v_ok && p.x.is_finite() && p.y.is_finite()
        })
    }

    fn clamp_bspline_interior(&self, bs: &BSplineCurve) -> Result<BSplineCurve> {
        let mut nurb = bs.nurb_ref()?.clone();
        let len = nurb.cpts().len();
        if len > 2 {
            if let Some(interior) = nurb.cpts_mut().get_mut(1..len - 1) {
                for cpt in interior {
                    if cpt.w == NOW {
                        let [cu, cv] = self.clamp([cpt.x, cpt.y]);
                        cpt.x = cu;
                        cpt.y = cv;
                    } else if cpt.w.is_finite() && cpt.w.abs() > 1e-15 {
                        let [cu, cv] = self.clamp([cpt.x / cpt.w, cpt.y / cpt.w]);
                        cpt.x = cu * cpt.w;
                        cpt.y = cv * cpt.w;
                    }
                }
            }
        }
        Ok(BSplineCurve::from_nurb(nurb, bs.dim(), false))
    }
}

/// Evaluates `|S(uv) - target|`, returning `f64::INFINITY` if evaluation fails.
fn surface_residual(k: &Kernel, surface: &Surface, uv: [f64; 2], target: Point3) -> f64 {
    match surface.evaluate_point(k, Point2::new(uv[0], uv[1])) {
        Ok(p) => p.distance(target),
        Err(_) => f64::INFINITY,
    }
}

/// Damped Gauss-Newton (Levenberg-Marquardt) closest-point projection of `target` onto `surface`
/// starting from `seed`, clamped to `clamp`.
fn project_near_uv(
    k: &Kernel,
    surface: &Surface,
    target: Point3,
    seed: [f64; 2],
    clamp: &UvClamp,
) -> ([f64; 2], f64) {
    let mut uv = clamp.clamp(seed);
    let mut best_dist = surface_residual(k, surface, uv, target);
    let max_step_u = clamp
        .u_bounds
        .map_or(1.0, |[lo, hi]| 0.1 * (hi - lo))
        .max(1e-6);
    let max_step_v = clamp
        .v_bounds
        .map_or(1.0, |[lo, hi]| 0.1 * (hi - lo))
        .max(1e-6);

    for _ in 0..10 {
        let Ok((p, su, sv)) =
            surface.evaluate_1st_derivatives(k, Point2::new(uv[0], uv[1]), true, true)
        else {
            break;
        };
        let r = p - target;
        let a00 = su.dot(su);
        let a01 = su.dot(sv);
        let a11 = sv.dot(sv);
        let scale = a00.max(a11);
        let lambda = 1e-8 * (scale + 1.0);
        let m00 = a00 + lambda;
        let m11 = a11 + lambda;
        let det = m00 * m11 - a01 * a01;
        if !(det.is_finite() && det > 1e-30) {
            break;
        }
        let b0 = -su.dot(r);
        let b1 = -sv.dot(r);
        let mut du = (b0 * m11 - b1 * a01) / det;
        let mut dv = (m00 * b1 - a01 * b0) / det;
        if !(du.is_finite() && dv.is_finite()) {
            break;
        }
        du = du.max(-max_step_u).min(max_step_u);
        dv = dv.max(-max_step_v).min(max_step_v);
        if du.abs() < 1e-13 && dv.abs() < 1e-13 {
            break;
        }
        let mut improved = false;
        let mut alpha = 1.0_f64;
        for _ in 0..4 {
            let cand = clamp.clamp([uv[0] + alpha * du, uv[1] + alpha * dv]);
            let d = surface_residual(k, surface, cand, target);
            if d < best_dist {
                uv = cand;
                best_dist = d;
                improved = true;
                break;
            }
            alpha *= 0.5;
        }
        if !improved {
            break;
        }
    }
    (uv, best_dist)
}

/// Temporarily installs `cand` on `holder` inside a rollback block and confirms it does not
/// trigger `SmEdgeuse::HasDogLegNearPole`.
fn trim_clears_pole_dog_leg(
    k: &Kernel,
    b: &mut Brep,
    holder: EdgeuseId,
    cand: &BSplineCurve,
) -> Result<bool> {
    let mut ok = false;
    let _ = b.with_rollback(
        |b| {
            eu1::set_uv_trim_curve(
                b,
                holder,
                eu1::UvTrimCurveArg::New(Box::new(Curve::from(cand.clone()))),
                0.0,
                true,
                None,
            )?;
            ok = !eu2::has_dog_leg_near_pole(k, b, holder)?.has_dog_leg;
            Ok(false)
        },
        |r| matches!(r, Ok(true)),
    )?;
    Ok(ok)
}

/// Suppresses local chord spikes in `uvs` by projecting neighbor midpoints onto `surface`.
fn suppress_uv_outliers(
    k: &Kernel,
    surface: &Surface,
    p3s: &[Point3],
    uvs: &mut [[f64; 2]],
    clamp: &UvClamp,
    allowed_gap: f64,
) {
    let last = uvs.len().saturating_sub(1);
    for _ in 0..2 {
        for i in 1..last {
            let (Some(&prev), Some(&curr), Some(&next), Some(&p3)) =
                (uvs.get(i - 1), uvs.get(i), uvs.get(i + 1), p3s.get(i))
            else {
                continue;
            };
            let mid = [0.5 * (prev[0] + next[0]), 0.5 * (prev[1] + next[1])];
            let chord_dx = next[0] - prev[0];
            let chord_dy = next[1] - prev[1];
            let chord = (chord_dx * chord_dx + chord_dy * chord_dy).sqrt();
            let dev_dx = curr[0] - mid[0];
            let dev_dy = curr[1] - mid[1];
            let dev = (dev_dx * dev_dx + dev_dy * dev_dy).sqrt();
            if dev > 0.5 * chord + 1e-6 {
                let (cand, d_cand) = project_near_uv(k, surface, p3, mid, clamp);
                let d_curr = surface_residual(k, surface, curr, p3);
                let cand_dx = cand[0] - mid[0];
                let cand_dy = cand[1] - mid[1];
                let dev_cand = (cand_dx * cand_dx + cand_dy * cand_dy).sqrt();
                if d_cand <= (0.5 * allowed_gap).max(d_curr + 1e-9) && dev_cand < 0.5 * dev {
                    if let Some(slot) = uvs.get_mut(i) {
                        *slot = cand;
                    }
                }
            }
        }
    }
}

/// Builds a spike-excised trace from `orig_uv`, keeping smooth pole/seam trajectories intact
/// while interpolating across failing parameter neighborhoods and projecting local outliers.
fn trace_orig_uv_excised(
    k: &Kernel,
    surface: &Surface,
    orig_uv: &BSplineCurve,
    params: &[f64],
    p3s: &[Point3],
    t_fails: &[f64],
    clamp: &UvClamp,
    allowed_gap: f64,
) -> Result<Vec<[f64; 2]>> {
    let sample_count = params.len().saturating_sub(1);
    let mut uvs = Vec::new();
    let mut flagged = vec![false; params.len()];
    let dt = params
        .last()
        .zip(params.first())
        .map_or(0.0, |(hi, lo)| (hi - lo) / (sample_count.max(1) as f64));
    let excise_radius = 2.5 * dt;

    for (i, &t) in params.iter().enumerate() {
        k.check_cancelled(OP)?;
        let pt = orig_uv.evaluate_point(t)?;
        uvs.push([pt.x, pt.y]);
        if i > 0 && i < sample_count && t_fails.iter().any(|&tf| (t - tf).abs() <= excise_radius) {
            if let Some(slot) = flagged.get_mut(i) {
                *slot = true;
            }
        }
    }

    let mut i = 1usize;
    while i < sample_count {
        if !flagged.get(i).copied().unwrap_or(false) {
            i += 1;
            continue;
        }
        let start = i - 1;
        let mut end = i + 1;
        while end < sample_count && flagged.get(end).copied().unwrap_or(false) {
            end += 1;
        }
        if let (Some(&uv_a), Some(&uv_b), Some(&t_a), Some(&t_b)) = (
            uvs.get(start),
            uvs.get(end),
            params.get(start),
            params.get(end),
        ) {
            let span = (t_b - t_a).max(EFF_ZERO_PARAM);
            for j in (start + 1)..end {
                let (Some(&t_j), Some(&p3_j)) = (params.get(j), p3s.get(j)) else {
                    continue;
                };
                let alpha = ((t_j - t_a) / span).clamp(0.0, 1.0);
                let interp = [
                    uv_a[0] + alpha * (uv_b[0] - uv_a[0]),
                    uv_a[1] + alpha * (uv_b[1] - uv_a[1]),
                ];
                let (proj, d_proj) = project_near_uv(k, surface, p3_j, interp, clamp);
                let chosen = if d_proj <= allowed_gap { proj } else { interp };
                if let Some(slot) = uvs.get_mut(j) {
                    *slot = chosen;
                }
            }
        }
        i = end + 1;
    }

    suppress_uv_outliers(k, surface, p3s, &mut uvs, clamp, allowed_gap);
    Ok(uvs)
}

/// Builds a closest-point projected UV trace along `edge_curve` starting from `orig_uv` / linear
/// continuation, preferring the original parameterization near degenerate poles when within tol.
#[allow(clippy::too_many_arguments)]
fn trace_projected_uv(
    k: &Kernel,
    surface: &Surface,
    orig_uv: &BSplineCurve,
    params: &[f64],
    p3s: &[Point3],
    clamp: &UvClamp,
    edge_tol: f64,
    allowed_gap: f64,
) -> Result<Vec<[f64; 2]>> {
    let last = params.len().saturating_sub(1);
    let mut uvs: Vec<[f64; 2]> = Vec::new();
    let uv0_pt = orig_uv.evaluate_point(*params.first().unwrap_or(&0.0))?;
    let uv0 = [uv0_pt.x, uv0_pt.y];
    uvs.push(uv0);

    for i in 1..last {
        k.check_cancelled(OP)?;
        let (Some(&t), Some(&p3)) = (params.get(i), p3s.get(i)) else {
            continue;
        };
        let old_pt = orig_uv.evaluate_point(t)?;
        let seed_old = [old_pt.x, old_pt.y];
        let seed_cont = if i >= 2 {
            if let (Some(a), Some(b)) = (uvs.get(i - 2), uvs.get(i - 1)) {
                [2.0 * b[0] - a[0], 2.0 * b[1] - a[1]]
            } else {
                uv0
            }
        } else {
            uv0
        };
        let (c1, d1) = project_near_uv(k, surface, p3, seed_old, clamp);
        let (c2, d2) = project_near_uv(k, surface, p3, seed_cont, clamp);
        let chosen = if d1 <= 0.5 * edge_tol && d1 <= 1.5 * d2 {
            c1
        } else if d2 <= d1 + 1e-6 * edge_tol.max(1e-6) {
            c2
        } else {
            c1
        };
        uvs.push(chosen);
    }

    let uv1_pt = orig_uv.evaluate_point(*params.last().unwrap_or(&0.0))?;
    uvs.push([uv1_pt.x, uv1_pt.y]);
    suppress_uv_outliers(k, surface, p3s, &mut uvs, clamp, allowed_gap);
    Ok(uvs)
}

/// Rebuilds a smooth clamped cubic 2D UV trim on `ivl` approximating `edge_curve` on `surface`,
/// keeping exact endpoints `orig_uv(t0)` and `orig_uv(t1)` and certifying `|C(t) - S(W(t))| <= allowed_gap`.
#[allow(clippy::too_many_arguments)]
fn rebuild_smooth_uv_trim(
    k: &Kernel,
    b: &mut Brep,
    holder: EdgeuseId,
    surface: &Surface,
    edge_curve: &Curve,
    orig_uv: &BSplineCurve,
    ivl: Extent1d,
    edge_tol: f64,
    allowed_gap: f64,
    t_fails: &[f64],
    ends: &EdgeEnds,
) -> Result<Option<(BSplineCurve, f64)>> {
    let [t0, t1] = [ivl.min(), ivl.max()];
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return Ok(None);
    }
    let clamp = UvClamp::from_surface(k, surface)?;
    let sample_count = 64usize;
    let mut params = Vec::new();
    let mut p3s = Vec::new();
    for i in 0..=sample_count {
        k.check_cancelled(OP)?;
        let t = if i == sample_count {
            t1
        } else {
            t0 + (t1 - t0) * (i as f64) / (sample_count as f64)
        };
        params.push(t);
        p3s.push(edge_curve.evaluate_point(k, t)?);
    }

    let trace_excised = trace_orig_uv_excised(
        k,
        surface,
        orig_uv,
        &params,
        &p3s,
        t_fails,
        &clamp,
        allowed_gap,
    )?;
    let trace_proj = trace_projected_uv(
        k,
        surface,
        orig_uv,
        &params,
        &p3s,
        &clamp,
        edge_tol,
        allowed_gap,
    )?;

    let mut best: Option<(BSplineCurve, f64)> = None;
    for trace in [&trace_excised, &trace_proj] {
        let pts_v3: Vec<Vec3> = trace.iter().map(|&[u, v]| Vec3::new(u, v, 0.0)).collect();
        for &spans in &[8usize, 12, 24, 48] {
            k.check_cancelled(OP)?;
            let Some(mut cand) = fit_clamped_cubic(&pts_v3, &params, [t0, t1], spans, 2)? else {
                continue;
            };
            if !clamp.control_points_within(&cand) {
                cand = clamp.clamp_bspline_interior(&cand)?;
                if !clamp.control_points_within(&cand) {
                    continue;
                }
            }
            if !cand.assert_no_periodic_jump(clamp.closed_u, clamp.closed_v, &clamp.surf_domain)? {
                continue;
            }
            let (ok, list) = check_bspline(k, &cand, ObjectKey(0), Some(surface), Some(ends))?;
            if has_any_failure(ok, &list) {
                continue;
            }
            if !trim_clears_pole_dog_leg(k, b, holder, &cand)? {
                continue;
            }
            let cand_curve = Curve::from(cand.clone());
            let Some(gap) = trim_same_parameter_gap_bound_within(
                k,
                surface,
                edge_curve,
                &cand_curve,
                [t0, t1],
                1e-12,
                [allowed_gap, allowed_gap],
                None,
            )?
            else {
                continue;
            };
            if gap.is_finite() && gap <= allowed_gap {
                if gap <= edge_tol {
                    return Ok(Some((cand, gap)));
                }
                if best.as_ref().is_none_or(|(_, g)| gap < *g) {
                    best = Some((cand, gap));
                }
            }
        }
    }

    let _ = UNDEF_DOUBLE;
    Ok(best)
}

/// Builds a clamped cubic B-spline (`dim == 2` or `3`) with `spans` uniform spans over `[t0, t1]`
/// fitting `pts` at `params` via `approx_knots`, keeping exact start and end points.
fn fit_clamped_cubic(
    pts: &[Vec3],
    params: &[f64],
    [t0, t1]: [f64; 2],
    spans: usize,
    dim: u64,
) -> Result<Option<BSplineCurve>> {
    const DEGREE: usize = 3;
    if spans == 0 || pts.len() != params.len() || pts.len() < spans + DEGREE {
        return Ok(None);
    }
    let n_ctrl = spans + DEGREE;
    let last_ctrl = n_ctrl - 1;
    let mut knots = Vec::new();
    for _ in 0..=DEGREE {
        knots.push(t0);
    }
    for j in 1..spans {
        knots.push(t0 + (t1 - t0) * (j as f64) / (spans as f64));
    }
    for _ in 0..=DEGREE {
        knots.push(t1);
    }
    let knt = KnotVector::from_slice(&knots)?;
    let Ok(nurb) = approx_knots(pts, params, &knt, last_ctrl, DEGREE) else {
        return Ok(None);
    };
    let bs = BSplineCurve::from_nurb(nurb, dim, false);
    let _ = ignored(bs.nurb_ref());
    Ok(Some(bs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_bspline_interior_keeps_endpoints_and_bounds_non_rational_cpts() {
        let params: Vec<f64> = (0..=20).map(|i| f64::from(i) / 20.0).collect();
        let pts: Vec<Vec3> = params
            .iter()
            .map(|&t| {
                // Interior dip below u=0.0 that invites cubic overshoot near t=0.5.
                let dt = t - 0.5;
                let u = (dt * dt * 0.4 - 0.01).max(0.0);
                Vec3::new(u, t, 0.0)
            })
            .collect();
        let cand = fit_clamped_cubic(&pts, &params, [0.0, 1.0], 6, 2)
            .unwrap()
            .expect("clamped cubic fit");
        let clamp = UvClamp {
            u_bounds: Some([0.0, 1.0]),
            v_bounds: Some([0.0, 1.0]),
            surf_domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            closed_u: false,
            closed_v: false,
        };
        let clamped = clamp.clamp_bspline_interior(&cand).unwrap();
        assert!(clamp.control_points_within(&clamped));
        let p0 = clamped.evaluate_point(0.0).unwrap();
        let p1 = clamped.evaluate_point(1.0).unwrap();
        assert!((p0.y - 0.0).abs() < 1e-12);
        assert!((p1.y - 1.0).abs() < 1e-12);
    }
}
