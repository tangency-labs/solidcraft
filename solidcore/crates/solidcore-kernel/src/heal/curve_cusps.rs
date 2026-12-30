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
//! 0. Where the trim starts or ends in a span shorter than the edge's tolerance, take the knots of
//!    such spans out: the span beside them is carried on to the end point, which stays.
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
//!
//! ## A split where the construction gives the parameter
//! [`split_sharp_edge_at`] is the exact edge split above for one edge at a parameter its
//! construction names (the end of a knee known in closed form), where the search of
//! `split_sharp_ends` would cut elsewhere or find no piece: made only where the edge or a trim
//! fails its test, and kept under the same certificate.

use std::collections::BTreeSet;

use crate::blend::fillet_section::interval::Ivl;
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
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::p3::EdgeEnds;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::crv_fit::p1::approx_knots;
use crate::nurbs::crv_fit::within::refit_within;
use crate::nurbs::knots::KnotVector;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::planar_offset::blossom;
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
    heal_2d_uv_trim_cusps(k, b, env, &[13], false, &mut out)?;
    Ok(out)
}

/// [`heal_curve_cusps`], and a UV trim that kinks at a knot (`SmBSplineCurve::Test #7`) rebuilt
/// the same way, within its edge's tolerance: for a body just made, whose trims are all fitted.
///
/// # Errors
/// Those of [`heal_curve_cusps`].
pub fn heal_fitted_curves(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
) -> Result<CurveCuspHealed> {
    let mut out = CurveCuspHealed::default();
    heal_3d_edge_cusps(k, b, env, &mut out)?;
    heal_2d_uv_trim_cusps(k, b, env, &[13, 7], false, &mut out)?;
    Ok(out)
}

/// What [`split_sharp_edge_at`] did with its edge.
#[derive(Debug, Clone, PartialEq)]
pub enum SharpEdgeSplit {
    /// The edge's 3D curve and its UV trims pass `SmBSplineCurve::Test #14` and `Test #13`:
    /// the edge is left as it is.
    NotSharp,
    /// The edge was split at the parameter, and every piece passes.
    Split(SplitCuspEdge),
    /// The edge fails a test and the split at the parameter is not certified (a piece still
    /// fails, is shorter than its tolerance, or its new vertex lies off a face): the edge is
    /// left as it is.
    NotCertified,
}

/// Splits `e` at `param` where its 3D curve (`SmBSplineCurve::Test #14`) or one of its UV
/// trims (`Test #13`) turns too sharply for the check and the caller knows where the turn
/// ends: the exact edge split of [`heal_curve_cusps`] at a parameter given by the edge's
/// construction instead of one searched for. The edge's geometry and every tolerance stay as
/// they are; the split is kept only when every resulting edge and trim passes.
///
/// # Errors
/// Cancellation and arena/geometry evaluation failures.
pub fn split_sharp_edge_at(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    param: f64,
    env: &mut NotifyEnv<'_>,
) -> Result<SharpEdgeSplit> {
    k.check_cancelled(OP)?;
    if !edge_reads_sharp(k, b, e)? {
        return Ok(SharpEdgeSplit::NotSharp);
    }
    let ivl = b.edge(e)?.interval;
    let scaled_zero = EFF_ZERO_PARAM * (1.0 + ivl.min().abs().max(ivl.max().abs()));
    if !(param > ivl.min() + scaled_zero && param < ivl.max() - scaled_zero) {
        return Ok(SharpEdgeSplit::NotCertified);
    }
    Ok(match split_3d_edge_at(k, b, e, &[param], env)? {
        Some(split) => SharpEdgeSplit::Split(split),
        None => SharpEdgeSplit::NotCertified,
    })
}

/// Splits `e` at its sharp ends where its 3D curve (`SmBSplineCurve::Test #14`) or one of its UV
/// trims (`Test #13`) turns too sharply for the check as one edge. The edge's geometry and every
/// tolerance stay as they are; the split is kept only when every resulting edge, trim and new
/// vertex passes certification inside [`split_3d_edge_at`].
///
/// # Errors
/// Cancellation and arena/geometry evaluation failures.
pub fn split_sharp_edge_ends(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    env: &mut NotifyEnv<'_>,
) -> Result<SharpEdgeSplit> {
    k.check_cancelled(OP)?;
    if !edge_reads_sharp(k, b, e)? {
        return Ok(SharpEdgeSplit::NotSharp);
    }
    let (ivl, orig_bs) = {
        let rec = b.edge(e)?;
        let Some(CurveKind::BSpline(bs)) = rec.curve.as_ref().map(Curve::kind) else {
            return Ok(SharpEdgeSplit::NotCertified);
        };
        (rec.interval, bs.clone())
    };
    let end_splits = sharp_end_split_params(k, b, e, &orig_bs, ivl)?;
    if end_splits.is_empty() {
        return Ok(SharpEdgeSplit::NotCertified);
    }
    Ok(match split_3d_edge_at(k, b, e, &end_splits, env)? {
        Some(split) => SharpEdgeSplit::Split(split),
        None => SharpEdgeSplit::NotCertified,
    })
}

/// Builds an [`EdgeEnds`] for a sub-interval `[sub_lo, sub_hi]` of an edge with original ends
/// `orig`, preserving tangent-end flags only on original endpoints (`keep_start`, `keep_end`).
fn sub_edge_ends(
    orig: &EdgeEnds,
    sub_lo: f64,
    sub_hi: f64,
    keep_start: bool,
    keep_end: bool,
) -> EdgeEnds {
    EdgeEnds {
        interval: Extent1d::from_min_max(sub_lo, sub_hi),
        faces_tangent: [
            if keep_start {
                orig.faces_tangent[0].clone()
            } else {
                Ok(false)
            },
            if keep_end {
                orig.faces_tangent[1].clone()
            } else {
                Ok(false)
            },
        ],
        bounds_plane: orig.bounds_plane,
        section: orig.section,
    }
}

/// Searches for exact cut parameter(s) isolating sharp end(s) of `e` where its 3D B-spline
/// (`Test #14`) or any of its 2D B-spline UV trims (`Test #13`) fails `Bad CurveCusp` within the
/// end vertex tolerance of an endpoint. Trims all curves to `ivl` first so out-of-interval cusps
/// are never misclassified, and halves each sharp end until both the cut piece and its remaining
/// complement pass 3D and 2D checks while keeping arc length at least `2 * edge_tol`.
fn sharp_end_split_params(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    orig_bs: &BSplineCurve,
    ivl: Extent1d,
) -> Result<Vec<f64>> {
    let (lo, hi) = (ivl.min(), ivl.max());
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0) {
        return Ok(Vec::new());
    }
    let edge_tol = edge::tolerance(b, e)?;
    let boundary_zero = EFF_ZERO_PARAM * (1.0 + lo.abs().max(hi.abs()));
    let span_zero = EFF_ZERO_PARAM * span.max(1.0);
    let ends = edge_ends(k, b, e)?;
    let (v_start, v_end) = edge::start_end_vertices(b, e)?;
    let start_tol = v_start
        .and_then(|v| b.vertex(v).ok().map(|r| r.tolerance))
        .unwrap_or(0.0)
        .max(edge_tol);
    let end_tol = v_end
        .and_then(|v| b.vertex(v).ok().map(|r| r.tolerance))
        .unwrap_or(0.0)
        .max(edge_tol);

    let base_3d = if (lo - orig_bs.natural_interval().min()).abs() > boundary_zero
        || (hi - orig_bs.natural_interval().max()).abs() > boundary_zero
    {
        let Some(t) = orig_bs.trimmed(k, lo, hi)? else {
            return Ok(Vec::new());
        };
        t
    } else {
        orig_bs.clone()
    };
    let base_ivl = base_3d.natural_interval();
    let start_pt = base_3d.evaluate_point(lo)?;
    let end_pt = base_3d.evaluate_point(hi)?;

    let mut trims: Vec<(EdgeuseId, Surface, BSplineCurve)> = Vec::new();
    for eu in edge::edgeuses(b, e, None, None)? {
        k.check_cancelled(OP)?;
        let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
        let (Some(trim), Some(holder)) = (trim_opt, holder_opt) else {
            continue;
        };
        if holder != eu {
            continue;
        }
        let CurveKind::BSpline(bs) = trim.kind() else {
            continue;
        };
        if bs.dim() != 2 {
            continue;
        }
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
            continue;
        };
        let trimmed_2d = if (lo - bs.natural_interval().min()).abs() > boundary_zero
            || (hi - bs.natural_interval().max()).abs() > boundary_zero
        {
            let Some(mut t) = bs.trimmed(k, lo, hi)? else {
                return Ok(Vec::new());
            };
            let t_ivl = t.natural_interval();
            if !are_same(t_ivl.min(), base_ivl.min()) || !are_same(t_ivl.max(), base_ivl.max()) {
                t.edit_parameterization(&base_ivl)?;
            }
            t
        } else {
            bs.clone()
        };
        trims.push((holder, surface, trimmed_2d));
    }

    let collect_cusps = |sub_lo: f64, sub_hi: f64, p_ends: &EdgeEnds| -> Result<Option<Vec<f64>>> {
        let Some(p3) = base_3d.trimmed(k, sub_lo, sub_hi)? else {
            return Ok(None);
        };
        let p3_ivl = p3.natural_interval();
        let mut bad: Vec<f64> = Vec::new();
        let (ok3, list3) =
            check_bspline(k, &p3, ObjectKey(u64::from(e.index())), None, Some(p_ends))?;
        if !ok3 {
            let ps = failing_params_for_test(&list3, 14);
            if ps.is_empty() {
                return Ok(None);
            }
            bad.extend(ps);
        }
        for (holder, surface, bs) in &trims {
            k.check_cancelled(OP)?;
            let Some(mut p2) = bs.trimmed(k, sub_lo, sub_hi)? else {
                return Ok(None);
            };
            let p2_ivl = p2.natural_interval();
            if !are_same(p2_ivl.min(), p3_ivl.min()) || !are_same(p2_ivl.max(), p3_ivl.max()) {
                p2.edit_parameterization(&p3_ivl)?;
            }
            let (ok2, list2) = check_bspline(
                k,
                &p2,
                ObjectKey(u64::from(holder.index())),
                Some(surface),
                Some(p_ends),
            )?;
            if !ok2 {
                let ps = failing_params_for_test(&list2, 13);
                if ps.is_empty() {
                    return Ok(None);
                }
                bad.extend(ps);
            }
        }
        Ok(Some(bad))
    };

    let piece_passes = |cut_lo: f64, cut_hi: f64, p_ends: &EdgeEnds| -> Result<bool> {
        let Some(p3) = base_3d.trimmed(k, cut_lo, cut_hi)? else {
            return Ok(false);
        };
        let p3_ivl = p3.natural_interval();
        if !(p3_ivl.min().is_finite() && p3_ivl.max().is_finite() && p3_ivl.min() < p3_ivl.max()) {
            return Ok(false);
        }
        let len = Curve::from(p3.clone())
            .approximate_length(k, &p3_ivl, 5, false)?
            .0;
        if !(len.is_finite() && len >= edge_tol.max(EFF_ZERO) * 2.0) {
            return Ok(false);
        }
        let (ok3, list3) =
            check_bspline(k, &p3, ObjectKey(u64::from(e.index())), None, Some(p_ends))?;
        if has_any_failure(ok3, &list3) {
            return Ok(false);
        }
        for (holder, surface, bs) in &trims {
            k.check_cancelled(OP)?;
            let Some(mut p2) = bs.trimmed(k, cut_lo, cut_hi)? else {
                return Ok(false);
            };
            let p2_ivl = p2.natural_interval();
            if !are_same(p2_ivl.min(), p3_ivl.min()) || !are_same(p2_ivl.max(), p3_ivl.max()) {
                p2.edit_parameterization(&p3_ivl)?;
            }
            let (ok2, list2) = check_bspline(
                k,
                &p2,
                ObjectKey(u64::from(holder.index())),
                Some(surface),
                Some(p_ends),
            )?;
            if has_any_failure(ok2, &list2) {
                return Ok(false);
            }
        }
        Ok(true)
    };

    // Iteratively isolate at most two sharp ends (start and/or end), re-checking the remaining
    // complement after the first cut because `Test #13/#14` reports only the first failure per
    // curve.
    let mut cur_lo = lo;
    let mut cur_hi = hi;
    let mut keep_start = true;
    let mut keep_end = true;
    let mut splits: Vec<f64> = Vec::new();
    for _ in 0..2 {
        k.check_cancelled(OP)?;
        let cur_ends = sub_edge_ends(&ends, cur_lo, cur_hi, keep_start, keep_end);
        let Some(bad_params) = collect_cusps(cur_lo, cur_hi, &cur_ends)? else {
            return Ok(Vec::new());
        };
        if bad_params.is_empty() {
            break;
        }
        let mut max_start: Option<f64> = None;
        let mut min_end: Option<f64> = None;
        for p in bad_params {
            k.check_cancelled(OP)?;
            if !(p.is_finite() && p >= cur_lo - span_zero && p <= cur_hi + span_zero) {
                return Ok(Vec::new());
            }
            let clamped = p.max(cur_lo).min(cur_hi);
            let at_start = keep_start
                && (clamped <= cur_lo + span_zero
                    || base_3d.evaluate_point(clamped)?.distance(start_pt) <= start_tol);
            let at_end = keep_end
                && (clamped >= cur_hi - span_zero
                    || base_3d.evaluate_point(clamped)?.distance(end_pt) <= end_tol);
            if at_start && !at_end {
                max_start = Some(max_start.map_or(clamped, |m| m.max(clamped)));
            } else if at_end && !at_start {
                min_end = Some(min_end.map_or(clamped, |m| m.min(clamped)));
            } else {
                return Ok(Vec::new());
            }
        }
        let (is_end, bad_p, other_bound) = match (max_start, min_end) {
            (Some(s), other) => (false, s, other),
            (None, Some(t)) => (true, t, None),
            (None, None) => return Ok(Vec::new()),
        };
        let cur_span = cur_hi - cur_lo;
        if !(cur_span.is_finite() && cur_span > 0.0) {
            return Ok(Vec::new());
        }
        let mut len = cur_span;
        let mut found: Option<f64> = None;
        for _ in 0..16 {
            k.check_cancelled(OP)?;
            len *= 0.5;
            let s = if is_end { cur_hi - len } else { cur_lo + len };
            if !(s > cur_lo + span_zero && s < cur_hi - span_zero) {
                break;
            }
            if (!is_end && s <= bad_p + span_zero) || (is_end && s >= bad_p - span_zero) {
                continue;
            }
            if let Some(other) = other_bound {
                if !is_end && s >= other - span_zero {
                    continue;
                }
            }
            let (cut_lo, cut_hi) = if is_end { (s, cur_hi) } else { (cur_lo, s) };
            let (rest_lo, rest_hi) = if is_end { (cur_lo, s) } else { (s, cur_hi) };
            let (Some(p3), Some(r3)) = (
                base_3d.trimmed(k, cut_lo, cut_hi)?,
                base_3d.trimmed(k, rest_lo, rest_hi)?,
            ) else {
                continue;
            };
            let (pi, ri) = (p3.natural_interval(), r3.natural_interval());
            let (first, second) = if is_end { (ri, pi) } else { (pi, ri) };
            if !are_same(first.min(), cur_lo)
                || !are_same(first.max(), second.min())
                || !are_same(second.max(), cur_hi)
            {
                continue;
            }
            let cut_s = first.max();
            if !(cut_s > cur_lo + span_zero && cut_s < cur_hi - span_zero) {
                continue;
            }
            let (piece_a, piece_b) = if is_end {
                (cut_s, cur_hi)
            } else {
                (cur_lo, cut_s)
            };
            let cut_ends = sub_edge_ends(
                &ends,
                piece_a,
                piece_b,
                !is_end && keep_start,
                is_end && keep_end,
            );
            if !piece_passes(piece_a, piece_b, &cut_ends)? {
                continue;
            }
            let (rest_a, rest_b) = if is_end {
                (cur_lo, cut_s)
            } else {
                (cut_s, cur_hi)
            };
            let rest_ends = sub_edge_ends(
                &ends,
                rest_a,
                rest_b,
                is_end && keep_start,
                !is_end && keep_end,
            );
            let rest_ok = if piece_passes(rest_a, rest_b, &rest_ends)? {
                true
            } else if splits.is_empty() && (is_end && keep_start || !is_end && keep_end) {
                // Allow the first cut when the remaining complement fails only at the opposite
                // original end; the second loop iteration will isolate that end.
                match collect_cusps(rest_a, rest_b, &rest_ends)? {
                    Some(rem) if !rem.is_empty() => rem.into_iter().all(|q| {
                        q.is_finite() && q >= rest_a - span_zero && q <= rest_b + span_zero && {
                            let qc = q.max(rest_a).min(rest_b);
                            let (pt, tol) = if is_end {
                                (start_pt, start_tol)
                            } else {
                                (end_pt, end_tol)
                            };
                            base_3d
                                .evaluate_point(qc)
                                .is_ok_and(|cp| cp.distance(pt) <= tol)
                        }
                    }),
                    _ => false,
                }
            } else {
                false
            };
            if rest_ok {
                found = Some(cut_s);
                break;
            }
        }
        let Some(cut_s) = found else {
            return Ok(Vec::new());
        };
        splits.push(cut_s);
        if is_end {
            cur_hi = cut_s;
            keep_end = false;
        } else {
            cur_lo = cut_s;
            keep_start = false;
        }
    }
    if splits.is_empty() {
        return Ok(Vec::new());
    }
    let final_rest_ends = sub_edge_ends(&ends, cur_lo, cur_hi, keep_start, keep_end);
    if !piece_passes(cur_lo, cur_hi, &final_rest_ends)? {
        return Ok(Vec::new());
    }
    splits.sort_by(f64::total_cmp);
    splits.dedup_by(|a, b| (*a - *b).abs() <= span_zero);
    Ok(splits)
}

/// Whether the B-spline 3D curve of `e` fails `SmBSplineCurve::Test #14` or one of its
/// B-spline UV trims fails `Test #13`.
///
/// # Errors
/// Cancellation and arena/geometry evaluation failures.
pub fn edge_reads_sharp(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    let ends = edge_ends(k, b, e)?;
    if let Some(CurveKind::BSpline(bs)) = b.edge(e)?.curve.as_ref().map(Curve::kind) {
        if bs.dim() == 3 {
            let (ok, list) =
                check_bspline(k, bs, ObjectKey(u64::from(e.index())), None, Some(&ends))?;
            if !ok && !failing_params_for_test(&list, 14).is_empty() {
                return Ok(true);
            }
        }
    }
    for eu in edge::edgeuses(b, e, None, None)? {
        let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
        let (Some(trim), Some(holder)) = (trim_opt, holder_opt) else {
            continue;
        };
        if holder != eu {
            continue;
        }
        let CurveKind::BSpline(bs) = trim.kind() else {
            continue;
        };
        if bs.dim() != 2 {
            continue;
        }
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
            continue;
        };
        let (ok, list) = check_bspline(
            k,
            bs,
            ObjectKey(u64::from(holder.index())),
            Some(&surface),
            Some(&ends),
        )?;
        if !ok && !failing_params_for_test(&list, 13).is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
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

/// Computes a tight certified bound on `|orig(t) - cand(t)|` over `ivl` via `bounds::curves`.
/// When both curves are piecewise polynomial B-splines on `[ivl.min(), ivl.max()]`, refines
/// them to their common degree and exact knot union (never merging distinct knots) plus
/// outward-rounded elevation/insertion rounding (`gamma`).
fn certified_3d_curve_shift(
    k: &Kernel,
    orig_curve: &Curve,
    cand: &BSplineCurve,
    ivl: Extent1d,
) -> Result<f64> {
    let range = [ivl.min(), ivl.max()];
    if !(range[0].is_finite() && range[1].is_finite() && range[0] <= range[1]) {
        return Err(crate::SolidError::invalid_input(
            OP,
            "invalid curve shift interval",
        ));
    }
    let orig_ivl = orig_curve.natural_interval();
    let cand_curve = Curve::from(cand.clone());
    let cand_ivl = cand_curve.natural_interval();
    let orig_sz = EFF_ZERO_PARAM * (1.0 + orig_ivl.min().abs().max(orig_ivl.max().abs()));
    let cand_sz = EFF_ZERO_PARAM * (1.0 + cand_ivl.min().abs().max(cand_ivl.max().abs()));
    if range[0] < orig_ivl.min() - orig_sz
        || range[1] > orig_ivl.max() + orig_sz
        || range[0] < cand_ivl.min() - cand_sz
        || range[1] > cand_ivl.max() + cand_sz
    {
        return Err(crate::SolidError::invalid_input(
            OP,
            "curve shift interval exceeds curve natural interval",
        ));
    }
    if let CurveKind::BSpline(orig_bs) = orig_curve.kind() {
        let trimmed = orig_bs.trimmed(k, range[0], range[1])?;
        let orig_piece = trimmed.as_ref().unwrap_or(orig_bs);
        if let (Ok(n1), Ok(n2)) = (orig_piece.nurb_ref(), cand.nurb_ref()) {
            if !n1.is_rational() && !n2.is_rational() {
                if let Some((b1, b2, round_err)) = refine_exact_union(n1, n2)? {
                    let r1 = b1.natural_interval();
                    let bound =
                        bounds::curves(&b1, [r1.min(), r1.max()], &b2, [r1.min(), r1.max()])?;
                    let sum = Ivl::from(bound) + Ivl::from(round_err);
                    return Ok(sum.hi);
                }
            }
        }
    }
    bounds::curves(orig_curve, range, &cand_curve, range)
}

fn refine_exact_union(n1: &NlCurve, n2: &NlCurve) -> Result<Option<(Curve, Curve, f64)>> {
    let k1 = n1.knots();
    let k2 = n2.knots();
    if k1.first().map(|x| x.to_bits()) != k2.first().map(|x| x.to_bits())
        || k1.last().map(|x| x.to_bits()) != k2.last().map(|x| x.to_bits())
    {
        return Ok(None);
    }
    let max_deg = n1.degree().max(n2.degree());
    let e1 = if n1.degree() < max_deg {
        n1.elevate_degree(max_deg - n1.degree())?
    } else {
        n1.clone()
    };
    let e2 = if n2.degree() < max_deg {
        n2.elevate_degree(max_deg - n2.degree())?
    } else {
        n2.clone()
    };
    let u1 = e1.knots();
    let u2 = e2.knots();
    if u1.len() < 2 * (max_deg + 1) || u2.len() < 2 * (max_deg + 1) {
        return Ok(None);
    }
    // Check identical boundary clamped multiplicities before aligning interior knots.
    let (Some(&first1), Some(&last1)) = (u1.first(), u1.last()) else {
        return Ok(None);
    };
    let lo_bits = first1.to_bits();
    let hi_bits = last1.to_bits();
    let count_ends = |u: &[f64]| {
        (
            u.iter().take_while(|k| k.to_bits() == lo_bits).count(),
            u.iter()
                .rev()
                .take_while(|k| k.to_bits() == hi_bits)
                .count(),
        )
    };
    let (l1, r1) = count_ends(u1);
    let (l2, r2) = count_ends(u2);
    if (l1, r1) != (l2, r2) {
        return Ok(None);
    }
    let Some(interior1) = u1.get(l1..u1.len().saturating_sub(r1)) else {
        return Ok(None);
    };
    let Some(interior2) = u2.get(l2..u2.len().saturating_sub(r2)) else {
        return Ok(None);
    };

    let mut ins1 = Vec::new();
    let mut ins2 = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < interior1.len() || j < interior2.len() {
        let next_bits = match (interior1.get(i), interior2.get(j)) {
            (Some(a), Some(b)) => a.min(*b),
            (Some(a), None) => *a,
            (None, Some(b)) => *b,
            (None, None) => break,
        };
        let b_bits = next_bits.to_bits();
        let mut c1 = 0usize;
        while interior1.get(i).is_some_and(|x| x.to_bits() == b_bits) {
            c1 += 1;
            i += 1;
        }
        let mut c2 = 0usize;
        while interior2.get(j).is_some_and(|x| x.to_bits() == b_bits) {
            c2 += 1;
            j += 1;
        }
        let m = c1.max(c2);
        ins1.extend(std::iter::repeat_n(next_bits, m - c1));
        ins2.extend(std::iter::repeat_n(next_bits, m - c2));
    }

    let r1 = if ins1.is_empty() {
        e1
    } else {
        e1.refine(&ins1)?
    };
    let r2 = if ins2.is_empty() {
        e2
    } else {
        e2.refine(&ins2)?
    };
    if r1.knots() != r2.knots() {
        return Ok(None);
    }
    let scale = r1
        .cpts()
        .iter()
        .chain(r2.cpts().iter())
        .map(|p| p.x.abs().max(p.y.abs()).max(p.z.abs()))
        .fold(0.0_f64, f64::max);
    let steps = 4 * max_deg + 16;
    let round_err = crate::nurbs::math::gamma(steps) * scale * 2.0;
    let b1 = Curve::from(BSplineCurve::from_nurb(r1, 3, false));
    let b2 = Curve::from(BSplineCurve::from_nurb(r2, 3, false));
    Ok(Some((b1, b2, round_err)))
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

/// Collects `(holder, trim)` pairs for all edgeuses on `e` that own a UV trim curve.
fn save_uv_trims(b: &Brep, e: EdgeId) -> Result<Vec<(EdgeuseId, Curve)>> {
    let mut saved = Vec::new();
    let mut seen = BTreeSet::new();
    for eu in edge::edgeuses(b, e, None, None)? {
        let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
        if let (Some(trim), Some(holder)) = (trim_opt, holder_opt) {
            if seen.insert(holder) {
                saved.push((holder, trim.clone()));
            }
        }
    }
    Ok(saved)
}

/// Re-installs previously saved UV trim curves without growing tolerances.
fn restore_uv_trims(b: &mut Brep, trims: Vec<(EdgeuseId, Curve)>) -> Result<()> {
    for (holder, trim) in trims {
        eu1::set_uv_trim_curve(
            b,
            holder,
            eu1::UvTrimCurveArg::New(Box::new(trim)),
            0.0,
            false,
            None,
        )?;
    }
    Ok(())
}

/// Replaces `e`'s 3D curve while preserving its existing UV trim curves.
fn replace_3d_curve_preserving_trims(
    b: &mut Brep,
    e: EdgeId,
    new_curve: Curve,
    env: &mut NotifyEnv<'_>,
) -> Result<()> {
    let saved = save_uv_trims(b, e)?;
    edge::replace_3d_curve(b, e, Some(new_curve), env)?;
    restore_uv_trims(b, saved)
}

/// Linearly maps `curve` so its sub-interval `old_ivl` maps onto `new_ivl` with exact geometry.
fn reparam_curve_to_edge_interval(
    k: &Kernel,
    curve: &Curve,
    old_ivl: Extent1d,
    new_ivl: Extent1d,
) -> Result<Option<Curve>> {
    let old_len = old_ivl.length();
    let new_len = new_ivl.length();
    if !(old_len.is_finite() && old_len > EFF_ZERO_PARAM && new_len.is_finite() && new_len > 0.0) {
        return Ok(None);
    }
    let mut copy = curve.clone_for_evaluation()?;
    if let CurveKind::BSpline(bs) = copy.kind_mut() {
        let nat = bs.natural_interval();
        let zero_min = 100.0 * old_ivl.min().scaled_zero();
        let zero_max = 100.0 * old_ivl.max().scaled_zero();
        if old_ivl.min() > nat.min() + zero_min || old_ivl.max() < nat.max() - zero_max {
            let Some(trimmed) = bs.trimmed(k, old_ivl.min(), old_ivl.max())? else {
                return Ok(None);
            };
            *bs = trimmed;
        }
        copy.edit_parameterization_exactly(k, &new_ivl)?;
        return Ok(Some(copy));
    }
    let nat = copy.natural_interval();
    let scale = new_len / old_len;
    let new_nat_min = (nat.min() - old_ivl.min()) * scale + new_ivl.min();
    let new_nat_max = (nat.max() - old_ivl.min()) * scale + new_ivl.min();
    if !(new_nat_min.is_finite() && new_nat_max.is_finite() && new_nat_min < new_nat_max) {
        return Ok(None);
    }
    copy.edit_parameterization(k, &Extent1d::from_min_max(new_nat_min, new_nat_max))?;
    Ok(Some(copy))
}

/// Reparameterizes `e` and all its UV trims linearly onto `[0.0, len.max(1.0)]` when `ivl` is
/// compressed far below physical length, clearing scale-inflated `Test #13/#14` failures without
/// altering geometry.
fn try_reparameterize_edge_cusp(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    ivl: Extent1d,
    require_3d_pass: bool,
    target_holder: Option<EdgeuseId>,
    env: &mut NotifyEnv<'_>,
) -> Result<bool> {
    let Some(orig_curve) = b.edge(e)?.curve.clone() else {
        return Ok(false);
    };
    let len = orig_curve.approximate_length(k, &ivl, 5, false)?.0;
    if !(len.is_finite() && len > EFF_ZERO) {
        return Ok(false);
    }
    let target_hi = len.max(1.0);
    if ivl.length() >= 0.5 * target_hi {
        return Ok(false);
    }
    let new_ivl = Extent1d::from_min_max(0.0, target_hi);
    let edge_tol = edge::tolerance(b, e)?;

    b.with_rollback(
        |b| {
            let Some(new_3d) = reparam_curve_to_edge_interval(k, &orig_curve, ivl, new_ivl)? else {
                return Ok(false);
            };
            let saved = save_uv_trims(b, e)?;
            let mut new_trims = Vec::new();
            let mut was_valid = Vec::new();
            let mut orig_gaps = Vec::new();
            let old_ends = edge_ends(k, b, e)?;
            let orig_eval = prepared_curve_for_eval(k, &orig_curve)?;
            for &(holder, ref trim) in &saved {
                let Some(f) = eu1::face(b, holder)? else {
                    return Ok(false);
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
                let prev_ok = match trim.kind() {
                    CurveKind::BSpline(bs) => {
                        let (ok, list) = check_bspline(
                            k,
                            bs,
                            ObjectKey(u64::from(holder.index())),
                            Some(&surface),
                            Some(&old_ends),
                        )?;
                        !has_any_failure(ok, &list)
                    }
                    _ => true,
                };
                let og = trim_same_parameter_gap_bound_within(
                    k,
                    &surface,
                    &orig_eval,
                    trim,
                    [ivl.min(), ivl.max()],
                    1e-12,
                    [edge_tol, edge_tol * 100.0],
                    None,
                )?;
                let Some(reparam_trim) = reparam_curve_to_edge_interval(k, trim, ivl, new_ivl)?
                else {
                    return Ok(false);
                };
                new_trims.push((holder, surface, reparam_trim));
                was_valid.push(prev_ok);
                orig_gaps.push(og);
            }

            edge::replace_3d_curve(b, e, Some(new_3d.clone()), env)?;
            for (holder, _, reparam_trim) in &new_trims {
                eu1::set_uv_trim_curve(
                    b,
                    *holder,
                    eu1::UvTrimCurveArg::New(Box::new(reparam_trim.clone())),
                    0.0,
                    false,
                    None,
                )?;
            }

            let new_ends = edge_ends(k, b, e)?;
            if let CurveKind::BSpline(bs) = new_3d.kind() {
                if require_3d_pass {
                    if validate_3d_replacement(k, b, e, bs, new_ivl, &new_3d, None)?.is_err() {
                        return Ok(false);
                    }
                } else {
                    let (ok, list) = check_bspline(
                        k,
                        bs,
                        ObjectKey(u64::from(e.index())),
                        None,
                        Some(&new_ends),
                    )?;
                    if has_any_failure(ok, &list) {
                        return Ok(false);
                    }
                }
            }

            let new_eval = prepared_curve_for_eval(k, &new_3d)?;
            let mut target_cleared = target_holder.is_none();
            for ((&(holder, ref surface, ref reparam_trim), &prev_ok), &og) in
                new_trims.iter().zip(was_valid.iter()).zip(orig_gaps.iter())
            {
                let allowed = match og {
                    Some(g) if g.is_finite() && g > edge_tol => g,
                    _ => edge_tol,
                };
                let gap_ok = trim_same_parameter_gap_bound_within(
                    k,
                    surface,
                    &new_eval,
                    reparam_trim,
                    [new_ivl.min(), new_ivl.max()],
                    1e-12,
                    [allowed, allowed],
                    None,
                )?
                .is_some_and(|g| g.is_finite() && g <= allowed);
                if !gap_ok {
                    return Ok(false);
                }
                let trim_ok = match reparam_trim.kind() {
                    CurveKind::BSpline(bs) => {
                        let (ok, list) = check_bspline(
                            k,
                            bs,
                            ObjectKey(u64::from(holder.index())),
                            Some(surface),
                            Some(&new_ends),
                        )?;
                        !has_any_failure(ok, &list)
                    }
                    _ => true,
                };
                if prev_ok && !trim_ok {
                    return Ok(false);
                }
                if target_holder == Some(holder) && trim_ok {
                    target_cleared = true;
                }
            }

            Ok(target_cleared)
        },
        |r| matches!(r, Ok(true)),
    )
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
                    replace_3d_curve_preserving_trims(b, e, Curve::from(trimmed), env)?;
                    out.trimmed_edges.push(e);
                    continue;
                }
            }
        }

        // Strategy 14.1b: linearly reparameterize compressed parameter domains to length scale.
        if try_reparameterize_edge_cusp(k, b, e, ivl, true, None, env)? {
            out.trimmed_edges.push(e);
            continue;
        }

        // Strategy 14.2: split at sharp ends and/or interior cusp parameter(s).
        if let Some(split) = try_split_3d_cusp_edge(k, b, e, orig_bs, ivl, &t_fails, env)? {
            out.split_edges.push(split);
            continue;
        }

        // Strategy 14.3: tolerance-bounded smooth cubic refit (excising hooks or refitting within tol).
        if let Some(gap) =
            try_refit_3d_cusp_edge(k, b, e, orig_bs, &orig_curve, ivl, &t_fails, edge_tol, env)?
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
    split_3d_edge_at(k, b, e, &split_params, env)
}

/// Splits `e` at the sorted `split_params`, keeping exact edge geometry and zero tolerance
/// growth, accepted only as [`validate_split_3d_cusp_edge`] certifies it. Rolls back `b` on
/// refusal.
fn split_3d_edge_at(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    split_params: &[f64],
    env: &mut NotifyEnv<'_>,
) -> Result<Option<SplitCuspEdge>> {
    let edge_tol = edge::tolerance(b, e)?;
    let ivl = b.edge(e)?.interval;
    let scaled_zero = EFF_ZERO_PARAM * (1.0 + ivl.min().abs().max(ivl.max().abs()));

    // Validate in a rollback boundary with an isolated `NotifyEnv` (`context: Some(tmp_ctx)`)
    // so `issue_curve_identity` can allocate temporary keys without notifying the caller's
    // context, then replay accepted split parameters live.
    let applied_splits = b.with_rollback(
        |b| {
            let mut tmp_records = env.records.clone();
            let mut tmp_attrs = env.attributes.clone();
            let mut tmp_ctx = crate::geom::context::Context::default();
            let mut tmp_env = NotifyEnv {
                records: &mut tmp_records,
                attributes: &mut tmp_attrs,
                context: Some(&mut tmp_ctx),
                key_of: env.key_of,
            };
            validate_split_3d_cusp_edge(k, b, e, edge_tol, scaled_zero, split_params, &mut tmp_env)
        },
        |_| false,
    )?;
    let Some(applied_splits) = applied_splits else {
        return Ok(None);
    };
    b.with_rollback(
        |b| replay_split_3d_cusp_edge(k, b, e, scaled_zero, &applied_splits, env),
        |res| matches!(res, Ok(Some(_))),
    )
}

fn replay_split_3d_cusp_edge(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    scaled_zero: f64,
    split_params: &[f64],
    env: &mut NotifyEnv<'_>,
) -> Result<Option<SplitCuspEdge>> {
    let mut active_edges = vec![e];
    let mut new_edges = Vec::new();
    let mut new_vertices = Vec::new();
    for &param in split_params {
        let Some(target_edge) = active_edges.iter().copied().find(|&ed| {
            b.edge(ed)
                .is_ok_and(|rec| rec.interval.contains_value(param, scaled_zero))
        }) else {
            return Ok(None);
        };
        let Some((split_e, split_v)) = split_edge_preserving_trims(k, b, target_edge, param, env)?
        else {
            return Ok(None);
        };
        active_edges.push(split_e);
        new_edges.push(split_e);
        new_vertices.push(split_v);
    }
    Ok(Some(SplitCuspEdge {
        edge: e,
        new_edges,
        new_vertices,
    }))
}

fn validate_split_3d_cusp_edge(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    edge_tol: f64,
    scaled_zero: f64,
    split_params: &[f64],
    env: &mut NotifyEnv<'_>,
) -> Result<Option<Vec<f64>>> {
    let (orig_v0, orig_v1) = edge::start_end_vertices(b, e)?;
    let orig_ends: Vec<(VertexId, f64)> = [orig_v0, orig_v1]
        .into_iter()
        .flatten()
        .map(|v| Ok((v, b.vertex(v)?.tolerance)))
        .collect::<Result<_>>()?;

    let mut active_edges = vec![e];
    let mut new_vertices = Vec::new();
    let mut applied_splits = Vec::new();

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
        applied_splits.push(param);
        active_edges.push(split_e);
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
                            extra_splits.push(s);
                        }
                    }
                }
            }
        }
    }
    for s in extra_splits {
        let Some(ed) = active_edges.iter().copied().find(|&ed| {
            b.edge(ed)
                .is_ok_and(|rec| rec.interval.contains_value(s, scaled_zero))
        }) else {
            return Ok(None);
        };
        let Some((split_e, split_v)) = split_edge_preserving_trims(k, b, ed, s, env)? else {
            return Ok(None);
        };
        applied_splits.push(s);
        active_edges.push(split_e);
        new_vertices.push(split_v);
    }

    // Reject if either existing original endpoint's tolerance grew during the split primitive.
    for &(ov, before_tol) in &orig_ends {
        if b.vertex(ov)?.tolerance > before_tol {
            return Ok(None);
        }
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

    Ok(Some(applied_splits))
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
    let mut saved_trims = Vec::new();
    let mut seen = BTreeSet::new();
    for eu in &orig_eus {
        let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, *eu)?;
        if let (Some(trim), Some(holder)) = (trim_opt, holder_opt) {
            if seen.insert(holder) {
                let lu = eu1::loopuse(b, holder)?;
                let orient = eu1::orientation(b, holder)?;
                let f = eu1::face(b, holder)?;
                saved_trims.push((holder, lu, orient, f, trim.clone()));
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
            let lu = eu1::loopuse(b, eu)?;
            let orient = eu1::orientation(b, eu)?;
            let f = eu1::face(b, eu)?;
            let saved_trim = if let Some((_, _, _, _, t)) =
                saved_trims.iter().find(|(holder, ..)| *holder == eu)
            {
                t
            } else {
                let mut matches = saved_trims
                    .iter()
                    .filter(|(_, slu, so, sf, _)| *slu == lu && *so == orient && *sf == f);
                match (matches.next(), matches.next()) {
                    (Some((_, _, _, _, t)), None) => t,
                    (Some(_), Some(_)) => return Ok(None),
                    (None, _) => {
                        if saved_trims
                            .iter()
                            .any(|(_, slu, _, sf, _)| *slu == lu && *sf == f)
                        {
                            return Ok(None);
                        }
                        continue;
                    }
                }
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

/// Validates `cand` on `e`, replaces `e`'s 3D curve while keeping/rebuilding all UV trims,
/// and rolls back `b` if any certification or trim sync fails.
/// Validates `cand` on `e` and installs it while updating UV trims within tolerance.
#[allow(clippy::too_many_arguments)]
fn try_accept_3d_candidate(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    cand: &BSplineCurve,
    ivl: Extent1d,
    orig_curve: &Curve,
    max_shift: Option<f64>,
    env: &mut NotifyEnv<'_>,
) -> Result<Option<f64>> {
    b.with_rollback(
        |b| {
            let Ok(gap) = validate_3d_replacement(k, b, e, cand, ivl, orig_curve, max_shift)?
            else {
                return Ok(None);
            };
            let cand_curve = Curve::from(cand.clone());
            replace_3d_curve_preserving_trims(b, e, cand_curve.clone(), env)?;
            if sync_trims_for_replaced_3d_curve(k, b, e, &cand_curve, ivl)? {
                Ok(Some(gap))
            } else {
                Ok(None)
            }
        },
        |r| matches!(r, Ok(Some(_))),
    )
}

/// Outward-rounded maximum Euclidean distance between two axis-aligned interval boxes.
fn box_max_dist(a: &[Ivl; 3], b: &[Ivl; 3]) -> f64 {
    let mut sum = Ivl::from(0.0);
    for (&ai, &bi) in a.iter().zip(b.iter()) {
        let d = ai - bi;
        sum = sum + d * d;
    }
    let root = sum.sqrt();
    if root.hi.is_finite() {
        root.hi
    } else {
        f64::INFINITY
    }
}

/// Outward-rounded minimum Euclidean distance between two axis-aligned interval boxes.
fn box_min_dist(a: &[Ivl; 3], b: &[Ivl; 3]) -> f64 {
    let mut sum = Ivl::from(0.0);
    for (&ai, &bi) in a.iter().zip(b.iter()) {
        let d = if ai.hi < bi.lo {
            Ivl::from(bi.lo) - Ivl::from(ai.hi)
        } else if bi.hi < ai.lo {
            Ivl::from(ai.lo) - Ivl::from(bi.hi)
        } else {
            Ivl::from(0.0)
        };
        sum = sum + d * d;
    }
    let root = sum.sqrt();
    if root.lo.is_finite() {
        root.lo.max(0.0)
    } else {
        0.0
    }
}

fn box_diag(a: &[Ivl; 3]) -> f64 {
    box_max_dist(a, a)
}

/// Certifies via adaptive outward-rounded interval subdivision that every point of `src` over
/// `[t_a, t_b]` lies within `limit` of `dst` over `[t_a, t_b]`.
fn certified_directed_hausdorff_within(
    src: &Curve,
    dst: &Curve,
    t_a: f64,
    t_b: f64,
    limit: f64,
) -> bool {
    const INIT_PIECES: usize = 16;
    const MAX_DEPTH: u32 = 18;
    const MAX_EVALS: usize = 8192;

    if !(t_a.is_finite() && t_b.is_finite() && t_a <= t_b && limit.is_finite() && limit >= 0.0) {
        return false;
    }

    let cell_at = |c: &Curve, u0: f64, u1: f64| -> Option<(f64, f64, [Ivl; 3])> {
        let boxes = bounds::curve_cover(c, u0, u1, 1).ok()?;
        let bx = *boxes.first()?;
        Some((u0, u1, bx))
    };

    let mut dst_cells = Vec::new();
    let mut stack = Vec::new();
    for i in 0..INIT_PIECES {
        let u0 = if i == 0 {
            t_a
        } else {
            t_a + (t_b - t_a) * (i as f64 / INIT_PIECES as f64)
        };
        let u1 = if i + 1 == INIT_PIECES {
            t_b
        } else {
            t_a + (t_b - t_a) * ((i + 1) as f64 / INIT_PIECES as f64)
        };
        let Some(dc) = cell_at(dst, u0, u1) else {
            return false;
        };
        dst_cells.push(dc);
    }
    for i in (0..INIT_PIECES).rev() {
        let u0 = if i == 0 {
            t_a
        } else {
            t_a + (t_b - t_a) * (i as f64 / INIT_PIECES as f64)
        };
        let u1 = if i + 1 == INIT_PIECES {
            t_b
        } else {
            t_a + (t_b - t_a) * ((i + 1) as f64 / INIT_PIECES as f64)
        };
        stack.push((u0, u1, 0u32, dst_cells.clone()));
    }

    let mut evals = INIT_PIECES * 2;
    while let Some((a0, a1, depth, mut cands)) = stack.pop() {
        let Some((_, _, box_a)) = cell_at(src, a0, a1) else {
            return false;
        };
        if cands
            .iter()
            .any(|(_, _, box_b)| box_max_dist(&box_a, box_b) <= limit)
        {
            continue;
        }
        cands.retain(|(_, _, box_b)| box_min_dist(&box_a, box_b) <= limit);
        if cands.is_empty() || depth >= MAX_DEPTH || evals >= MAX_EVALS {
            return false;
        }

        let a_diag = box_diag(&box_a);
        let max_b_diag = cands
            .iter()
            .filter(|(b0, b1, _)| {
                let m = 0.5 * (b0 + b1);
                m > *b0 && m < *b1
            })
            .map(|(_, _, bb)| box_diag(bb))
            .fold(0.0_f64, f64::max);
        let mid_a = 0.5 * (a0 + a1);
        let can_split_a = mid_a > a0 && mid_a < a1;

        if max_b_diag > a_diag || !can_split_a {
            if max_b_diag == 0.0 {
                return false;
            }
            let threshold = 0.5 * max_b_diag;
            let mut next_cands = Vec::new();
            for (b0, b1, bb) in cands {
                let mb = 0.5 * (b0 + b1);
                if mb > b0 && mb < b1 && box_diag(&bb) >= threshold {
                    if evals + 2 > MAX_EVALS {
                        return false;
                    }
                    evals += 2;
                    let (Some(l), Some(r)) = (cell_at(dst, b0, mb), cell_at(dst, mb, b1)) else {
                        return false;
                    };
                    if box_min_dist(&box_a, &l.2) <= limit {
                        next_cands.push(l);
                    }
                    if box_min_dist(&box_a, &r.2) <= limit {
                        next_cands.push(r);
                    }
                } else {
                    next_cands.push((b0, b1, bb));
                }
            }
            if next_cands.is_empty() {
                return false;
            }
            stack.push((a0, a1, depth + 1, next_cands));
        } else {
            if evals + 2 > MAX_EVALS {
                return false;
            }
            evals += 2;
            stack.push((mid_a, a1, depth + 1, cands.clone()));
            stack.push((a0, mid_a, depth + 1, cands));
        }
    }
    true
}

/// Checks that `[t_a, t_b]` on `cand` stays geometrically within `limit` of `orig_curve`
/// (independent of velocity differences caused by excising a foldback hook) via adaptive
/// interval-box Hausdorff subdivision, and that untouched outer spans match `orig_curve`
/// parametrically within `0.5 * limit`.
fn bridge_geometry_within(
    k: &Kernel,
    _orig_bs: &BSplineCurve,
    orig_curve: &Curve,
    cand: &BSplineCurve,
    ivl: Extent1d,
    [t_a, t_b]: [f64; 2],
    limit: f64,
) -> Result<bool> {
    let [t0, t1] = [ivl.min(), ivl.max()];
    let scaled_zero = EFF_ZERO_PARAM * (1.0 + t0.abs().max(t1.abs()));
    if t_a > t0 + scaled_zero {
        let Some(cand_head) = cand.trimmed(k, t0, t_a)? else {
            return Ok(false);
        };
        let s =
            certified_3d_curve_shift(k, orig_curve, &cand_head, Extent1d::from_min_max(t0, t_a))?;
        if !(s.is_finite() && s <= GAP_SHARE * limit) {
            return Ok(false);
        }
    }
    if t_b < t1 - scaled_zero {
        let Some(cand_tail) = cand.trimmed(k, t_b, t1)? else {
            return Ok(false);
        };
        let s =
            certified_3d_curve_shift(k, orig_curve, &cand_tail, Extent1d::from_min_max(t_b, t1))?;
        if !(s.is_finite() && s <= GAP_SHARE * limit) {
            return Ok(false);
        }
    }
    let cand_curve = Curve::from(cand.clone());
    Ok(
        certified_directed_hausdorff_within(orig_curve, &cand_curve, t_a, t_b, limit)
            && certified_directed_hausdorff_within(&cand_curve, orig_curve, t_a, t_b, limit),
    )
}

/// Evaluates point and 1st derivative of `bs` at `t`, returning `(point, unit_tangent)`.
fn eval_point_and_unit_tangent(
    bs: &BSplineCurve,
    t: f64,
    upper: bool,
) -> Result<Option<(Point3, Vec3)>> {
    let Some(v) = ignored(bs.evaluate(t, 1, upper, false))? else {
        return Ok(None);
    };
    let Some(&pt) = v.first() else {
        return Ok(None);
    };
    let Some(&der) = v.get(1) else {
        return Ok(None);
    };
    let Ok(unit) = der.unitize() else {
        return Ok(None);
    };
    Ok(Some((Point3::new(pt.x, pt.y, pt.z), unit)))
}

/// Builds a single clamped cubic Bézier `BSplineCurve` over `[t_a, t_b]` from `p_a` to `p_b`
/// matching given unit end tangents (or reflected smooth end tangent when one is `None`).
fn build_g1_cubic_bridge(
    [t_a, t_b]: [f64; 2],
    p_a: Point3,
    p_b: Point3,
    tan_a: Option<Vec3>,
    tan_b: Option<Vec3>,
) -> Option<BSplineCurve> {
    if !(t_a.is_finite() && t_b.is_finite() && t_b > t_a) {
        return None;
    }
    let chord = Vec3::new(p_b.x - p_a.x, p_b.y - p_a.y, p_b.z - p_a.z);
    let len = chord.length();
    if !(len.is_finite() && len > EFF_ZERO) {
        return None;
    }
    let chord_hat = chord / len;
    let reflect = |t_hat: Vec3| -> Vec3 {
        let r = 2.0 * chord_hat.dot(t_hat) * chord_hat - t_hat;
        if r.dot(chord_hat) > 0.1 {
            r.unitize().unwrap_or(chord_hat)
        } else {
            chord_hat
        }
    };
    let t_hat_a = match tan_a {
        Some(t) => t,
        None => match tan_b {
            Some(tb) => reflect(tb),
            None => chord_hat,
        },
    };
    let t_hat_b = match tan_b {
        Some(t) => t,
        None => match tan_a {
            Some(ta) => reflect(ta),
            None => chord_hat,
        },
    };
    let arm = len / 3.0;
    let b0 = CPoint::new(p_a.x, p_a.y, p_a.z, NOW);
    let b1 = CPoint::new(
        p_a.x + arm * t_hat_a.x,
        p_a.y + arm * t_hat_a.y,
        p_a.z + arm * t_hat_a.z,
        NOW,
    );
    let b2 = CPoint::new(
        p_b.x - arm * t_hat_b.x,
        p_b.y - arm * t_hat_b.y,
        p_b.z - arm * t_hat_b.z,
        NOW,
    );
    let b3 = CPoint::new(p_b.x, p_b.y, p_b.z, NOW);
    let knots = vec![t_a, t_a, t_a, t_a, t_b, t_b, t_b, t_b];
    let Ok(nurb) = NlCurve::new(vec![b0, b1, b2, b3], 3, knots) else {
        return None;
    };
    let bs = BSplineCurve::from_nurb(nurb, 3, false);
    let _ = ignored(bs.nurb_ref());
    Some(bs)
}

/// Joins `segments` over `[t0, t1]` and sets exact natural interval `ivl`.
fn join_segments_on_interval(segments: &mut [BSplineCurve], ivl: Extent1d) -> Option<BSplineCurve> {
    let Ok(mut joined) = BSplineCurve::create_by_joining(segments, None) else {
        return None;
    };
    let _ = ignored(joined.reparam_to(&ivl));
    Some(joined)
}

/// Excises local foldback hooks or interior cusps around `t_fails` by replacing the small
/// failing interval with a G1 smooth cubic Bézier bridge while keeping the clean spans exact.
#[allow(clippy::too_many_arguments)]
fn try_bridge_3d_cusp_hooks(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    source_bs: &BSplineCurve,
    orig_curve: &Curve,
    ivl: Extent1d,
    t_fails: &[f64],
    edge_tol: f64,
    env: &mut NotifyEnv<'_>,
) -> Result<Option<f64>> {
    let [t0, t1] = [ivl.min(), ivl.max()];
    let span = t1 - t0;
    if !(span.is_finite() && span > EFF_ZERO_PARAM) {
        return Ok(None);
    }
    let p0 = source_bs.evaluate_point(t0)?;
    let p1 = source_bs.evaluate_point(t1)?;
    let scaled_zero = EFF_ZERO_PARAM * (1.0 + t0.abs().max(t1.abs()));

    for &tf in t_fails {
        if !(tf.is_finite() && tf > t0 + scaled_zero && tf < t1 - scaled_zero) {
            continue;
        }
        let pf = source_bs.evaluate_point(tf)?;

        // 1. Hook near start vertex (`t_a == t0`): bridge `[t0, t_b]` and keep `[t_b, t1]` exact.
        if p0.distance(pf) <= 1.5 * edge_tol {
            for &frac_past in &[0.005, 0.01, 0.02, 0.025, 0.03, 0.04, 0.06, 0.10, 0.16] {
                let t_b = tf + frac_past * span;
                if t_b >= t1 - scaled_zero {
                    continue;
                }
                let Some((p_b, tan_b)) = eval_point_and_unit_tangent(source_bs, t_b, true)? else {
                    continue;
                };
                let chord = Vec3::new(p_b.x - p0.x, p_b.y - p0.y, p_b.z - p0.z);
                if chord.length() <= EFF_ZERO || chord.dot(tan_b) <= 0.0 {
                    continue;
                }
                let Some(bridge) = build_g1_cubic_bridge([t0, t_b], p0, p_b, None, Some(tan_b))
                else {
                    continue;
                };
                let Some(tail) = source_bs.trimmed(k, t_b, t1)? else {
                    continue;
                };
                let mut segs = [bridge, tail];
                let Some(cand) = join_segments_on_interval(&mut segs, ivl) else {
                    continue;
                };
                if !bridge_geometry_within(
                    k,
                    source_bs,
                    orig_curve,
                    &cand,
                    ivl,
                    [t0, t_b],
                    edge_tol,
                )? {
                    continue;
                }
                if let Some(gap) =
                    try_accept_3d_candidate(k, b, e, &cand, ivl, orig_curve, None, env)?
                {
                    return Ok(Some(gap));
                }
            }
        }

        // 2. Hook near end vertex (`t_b == t1`): keep `[t0, t_a]` exact and bridge `[t_a, t1]`.
        if p1.distance(pf) <= 1.5 * edge_tol {
            for &frac_before in &[0.005, 0.01, 0.02, 0.025, 0.03, 0.04, 0.06, 0.10, 0.16] {
                let t_a = tf - frac_before * span;
                if t_a <= t0 + scaled_zero {
                    continue;
                }
                let Some((p_a, tan_a)) = eval_point_and_unit_tangent(source_bs, t_a, false)? else {
                    continue;
                };
                let chord = Vec3::new(p1.x - p_a.x, p1.y - p_a.y, p1.z - p_a.z);
                if chord.length() <= EFF_ZERO || chord.dot(tan_a) <= 0.0 {
                    continue;
                }
                let Some(head) = source_bs.trimmed(k, t0, t_a)? else {
                    continue;
                };
                let Some(bridge) = build_g1_cubic_bridge([t_a, t1], p_a, p1, Some(tan_a), None)
                else {
                    continue;
                };
                let mut segs = [head, bridge];
                let Some(cand) = join_segments_on_interval(&mut segs, ivl) else {
                    continue;
                };
                if !bridge_geometry_within(
                    k,
                    source_bs,
                    orig_curve,
                    &cand,
                    ivl,
                    [t_a, t1],
                    edge_tol,
                )? {
                    continue;
                }
                if let Some(gap) =
                    try_accept_3d_candidate(k, b, e, &cand, ivl, orig_curve, None, env)?
                {
                    return Ok(Some(gap));
                }
            }
        }

        // 3. Interior cusp: excise `[t_a, t_b]` straddling `tf` and bridge smoothly.
        for &half in &[0.015, 0.03, 0.06, 0.10] {
            let t_a = tf - half * span;
            let t_b = tf + half * span;
            if t_a <= t0 + scaled_zero || t_b >= t1 - scaled_zero {
                continue;
            }
            let Some((p_a, tan_a)) = eval_point_and_unit_tangent(source_bs, t_a, false)? else {
                continue;
            };
            let Some((p_b, tan_b)) = eval_point_and_unit_tangent(source_bs, t_b, true)? else {
                continue;
            };
            let chord = Vec3::new(p_b.x - p_a.x, p_b.y - p_a.y, p_b.z - p_a.z);
            if chord.dot(tan_a) <= 0.0 || chord.dot(tan_b) <= 0.0 {
                continue;
            }
            let (Some(head), Some(bridge), Some(tail)) = (
                source_bs.trimmed(k, t0, t_a)?,
                build_g1_cubic_bridge([t_a, t_b], p_a, p_b, Some(tan_a), Some(tan_b)),
                source_bs.trimmed(k, t_b, t1)?,
            ) else {
                continue;
            };
            let mut segs = [head, bridge, tail];
            let Some(cand) = join_segments_on_interval(&mut segs, ivl) else {
                continue;
            };
            if !bridge_geometry_within(k, source_bs, orig_curve, &cand, ivl, [t_a, t_b], edge_tol)?
            {
                continue;
            }
            if let Some(gap) = try_accept_3d_candidate(k, b, e, &cand, ivl, orig_curve, None, env)?
            {
                return Ok(Some(gap));
            }
        }
    }

    Ok(None)
}

/// Attempts a tolerance-bounded smooth cubic refit of `orig_bs` on `ivl` within edge tolerance.
#[allow(clippy::too_many_arguments)]
fn try_refit_3d_cusp_edge(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    orig_bs: &BSplineCurve,
    orig_curve: &Curve,
    ivl: Extent1d,
    t_fails: &[f64],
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
                    if let Some(gap) = try_accept_3d_candidate(
                        k,
                        b,
                        e,
                        &cand,
                        ivl,
                        orig_curve,
                        Some(allowed_shift),
                        env,
                    )? {
                        return Ok(Some(gap));
                    }
                }
            }
        }
    }

    // 2. Try local G1 cubic bridge across end foldbacks / interior cusps within `edge_tol`
    //    (face gaps remain strictly certified within `0.5 * edge_tol`).
    if let Some(gap) =
        try_bridge_3d_cusp_hooks(k, b, e, &source_bs, orig_curve, ivl, t_fails, edge_tol, env)?
    {
        return Ok(Some(gap));
    }

    // 3. Fallback: smooth uniform-knot cubic least-squares fit (`approx_knots`).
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
        if let Some(gap) =
            try_accept_3d_candidate(k, b, e, &cand, ivl, orig_curve, Some(allowed_shift), env)?
        {
            return Ok(Some(gap));
        }
    }

    Ok(None)
}

/// The 2D half of [`heal_curve_cusps`] for the trims that start or end in a span shorter than
/// their edge's tolerance ([`short_ends`]), the only ones it reads the check of.
///
/// An intersection's trace can end a hair short of the vertex it was to reach. Its last step is
/// then far shorter than the others, and the rounding of its two points alone turns the UV curve
/// between them more sharply than the check allows, though both lie on the edge
/// (solidcraft#40953).
///
/// # Errors
/// Cancellation and arena/geometry evaluation failures.
pub fn heal_short_ended_trims(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
) -> Result<CurveCuspHealed> {
    let mut out = CurveCuspHealed::default();
    heal_2d_uv_trim_cusps(k, b, env, &[13], true, &mut out)?;
    Ok(out)
}

/// How many of the knots inside `trim`, from its start and from its end, lie nearer that end
/// than `tol` along the edge curve `edge` it is the trim of: the knots of its short end spans.
/// `None` where there are none, or where the trim is not one polynomial spline over all of the
/// edge.
fn short_ends(
    k: &Kernel,
    trim: &BSplineCurve,
    edge: &Curve,
    ivl: Extent1d,
    tol: f64,
) -> Result<Option<[usize; 2]>> {
    let Ok((knots, _)) = trim.knots(None) else {
        return Ok(None);
    };
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Ok(None);
    };
    let same = EFF_ZERO_PARAM * (1.0 + first.abs().max(last.abs()));
    if (first - ivl.min()).abs() > same || (last - ivl.max()).abs() > same {
        return Ok(None);
    }
    let inside = knots.get(1..knots.len() - 1).unwrap_or(&[]);
    let near = |end: f64, t: f64| -> Result<bool> {
        Ok(edge
            .evaluate_point(k, end)?
            .distance(edge.evaluate_point(k, t)?)
            < tol)
    };
    let mut short = [0usize; 2];
    for &t in inside {
        if !near(first, t)? {
            break;
        }
        short[0] += 1;
    }
    for &t in inside.iter().rev() {
        if !near(last, t)? {
            break;
        }
        short[1] += 1;
    }
    Ok((short != [0, 0] && short[0] + short[1] < inside.len()).then_some(short))
}

/// `trim` without the `short` knots next to its ends ([`short_ends`]): the span beside each run
/// of them is carried on to the end as the polynomial it is, and only its end point, which stays
/// where it was, leaves that polynomial. `None` for a rational trim or one whose end knots are not
/// clamped.
fn without_short_ends(trim: &BSplineCurve, short: [usize; 2]) -> Result<Option<BSplineCurve>> {
    let degree = trim.degree()?;
    let (points, weights) = trim.control_polygon()?;
    let (values, mults) = trim.knots(None)?;
    if !weights.is_empty() || degree == 0 {
        return Ok(None);
    }
    let mut knots = Vec::new();
    for (&t, &m) in values.iter().zip(&mults) {
        for _ in 0..m {
            knots.push(t);
        }
    }
    let mut points: Vec<Point2> = points.iter().map(|p| Point2::new(p.x, p.y)).collect();
    for drop in short {
        if drop > 0 && !carry_start_on(&mut knots, &mut points, degree, drop) {
            return Ok(None);
        }
        // the other end, as a start
        knots.reverse();
        for t in &mut knots {
            *t = -*t;
        }
        points.reverse();
    }
    let points: Vec<Vec3> = points.iter().map(|p| Vec3::new(p.x, p.y, 0.0)).collect();
    let (mut values, mut mults) = (Vec::new(), Vec::new());
    for &t in &knots {
        match (values.last(), mults.last_mut()) {
            (Some(&at), Some(m)) if at == t => *m += 1,
            _ => {
                values.push(t);
                mults.push(1);
            }
        }
    }
    BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &mults,
        knots: &values,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })
    .map(Some)
}

/// Takes the first `drop` distinct knots inside the clamped spline (`knots` with repeats,
/// `points`, `degree`) out of it: the span that ends at the next knot is carried back to the
/// start, its control points the blossoms of its polynomial there, but for the first, which stays.
/// `false`, with nothing changed, where the start is not clamped or no such span is left.
fn carry_start_on(
    knots: &mut Vec<f64>,
    points: &mut Vec<Point2>,
    degree: usize,
    drop: usize,
) -> bool {
    let made = || {
        let start = *knots.first()?;
        if knots.get(..=degree)?.iter().any(|&t| t != start) {
            return None;
        }
        // the first knot kept: the one after `drop` distinct ones
        let (mut kept, mut seen, mut at) = (degree + 1, 0, start);
        loop {
            let t = *knots.get(kept)?;
            if t != at {
                seen += 1;
                at = t;
            }
            if seen > drop {
                break;
            }
            kept += 1;
        }
        let span = kept - 1;
        let mut left = vec![start; degree + 1];
        left.extend_from_slice(knots.get(kept..)?);
        let mut moved = vec![*points.first()?];
        for j in 1..=degree {
            let args = left.get(j + 1..=j + degree)?;
            moved.push(blossom(knots, points, degree, span, args)?);
        }
        moved.extend_from_slice(points.get(span + 1..)?);
        Some((left, moved))
    };
    let Some((left, moved)) = made() else {
        return false;
    };
    *knots = left;
    *points = moved;
    true
}

/// Phase 2: rebuilds the UV trims of `b` that fail one of `tests` (numbers of
/// `SmBSplineCurve`'s); with `short_only`, only those with a short end span ([`short_ends`]).
fn heal_2d_uv_trim_cusps(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    tests: &[u64],
    short_only: bool,
    out: &mut CurveCuspHealed,
) -> Result<()> {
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
            let ivl = b.edge(e)?.interval;
            let short = match b.edge(e)?.curve.as_ref() {
                Some(c) => short_ends(k, orig_bs, c, ivl, edge::tolerance(b, e)?)?,
                None => None,
            };
            if short_only && short.is_none() {
                continue;
            }
            let ends = edge_ends(k, b, e)?;
            let (ok, list) = check_bspline(
                k,
                orig_bs,
                ObjectKey(u64::from(holder.index())),
                Some(&surface),
                Some(&ends),
            )?;
            let t_fails: Vec<f64> = tests
                .iter()
                .flat_map(|test| failing_params_for_test(&list, *test))
                .collect();
            if ok || t_fails.is_empty() {
                continue;
            }

            if try_reparameterize_edge_cusp(k, b, e, ivl, false, Some(holder), env)? {
                out.trimmed_edges.push(e);
                continue;
            }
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

            // its short end spans taken out, which moves it by no more than their rounding
            let mut mended = None;
            if let Some(cand) = match short {
                Some(short) => without_short_ends(orig_bs, short)?,
                None => None,
            } {
                mended = validate_2d_uv_trim_candidate(
                    k,
                    b,
                    holder,
                    &surface,
                    &edge_eval,
                    cand,
                    [ivl.min(), ivl.max()],
                    &UvClamp::from_surface(k, &surface)?,
                    allowed_gap,
                    &ends,
                )?;
            }
            if mended.is_none() {
                mended = rebuild_smooth_uv_trim(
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
                )?;
            }
            match mended {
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

/// Validates a candidate 2D UV trim `cand` against domain bounds, periodic jumps, `Test #13`,
/// pole dog-leg check, and `trim_same_parameter_gap_bound_within`, returning `(cand, gap)` on pass.
#[allow(clippy::too_many_arguments)]
fn validate_2d_uv_trim_candidate(
    k: &Kernel,
    b: &mut Brep,
    holder: EdgeuseId,
    surface: &Surface,
    edge_curve: &Curve,
    mut cand: BSplineCurve,
    [t0, t1]: [f64; 2],
    clamp: &UvClamp,
    allowed_gap: f64,
    ends: &EdgeEnds,
) -> Result<Option<(BSplineCurve, f64)>> {
    if !clamp.control_points_within(&cand) {
        cand = clamp.clamp_bspline_interior(&cand)?;
        if !clamp.control_points_within(&cand) {
            return Ok(None);
        }
    }
    if !cand.assert_no_periodic_jump(clamp.closed_u, clamp.closed_v, &clamp.surf_domain)? {
        return Ok(None);
    }
    let (ok, list) = check_bspline(k, &cand, ObjectKey(0), Some(surface), Some(ends))?;
    if has_any_failure(ok, &list) {
        return Ok(None);
    }
    if !trim_clears_pole_dog_leg(k, b, holder, &cand)? {
        return Ok(None);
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
        return Ok(None);
    };
    if gap.is_finite() && gap <= allowed_gap {
        Ok(Some((cand, gap)))
    } else {
        Ok(None)
    }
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
            let Some(cand) = fit_clamped_cubic(&pts_v3, &params, [t0, t1], spans, 2)? else {
                continue;
            };
            if let Some((accepted, gap)) = validate_2d_uv_trim_candidate(
                k,
                b,
                holder,
                surface,
                edge_curve,
                cand,
                [t0, t1],
                &clamp,
                allowed_gap,
                ends,
            )? {
                if gap <= edge_tol {
                    return Ok(Some((accepted, gap)));
                }
                if best.as_ref().is_none_or(|(_, g)| gap < *g) {
                    best = Some((accepted, gap));
                }
            }
        }
    }

    // Fallback: when `edge_curve` has non-uniform knot spans, fit a C2 cubic with matching
    // interior breaks and dense per-span samples along the projected trace.
    if let CurveKind::BSpline(edge_bs) = edge_curve.kind() {
        if let Ok((raw_knots, _)) = edge_bs.knots(None) {
            let scaled_zero = EFF_ZERO_PARAM * (1.0 + t0.abs().max(t1.abs()));
            let mut breaks = vec![t0];
            for &kv in &raw_knots {
                if kv > t0 + scaled_zero
                    && kv < t1 - scaled_zero
                    && breaks.last().is_none_or(|&prev| kv - prev > scaled_zero)
                {
                    breaks.push(kv);
                }
            }
            breaks.push(t1);
            if breaks.len() >= 3 && breaks.len() <= 65 {
                let mut nu_params = Vec::new();
                let mut nu_p3s = Vec::new();
                for pair in breaks.windows(2) {
                    let [a, b_t] = *pair else {
                        continue;
                    };
                    let sub_steps = 4usize;
                    let start_j = usize::from(!nu_params.is_empty());
                    for j in start_j..=sub_steps {
                        let t = if j == sub_steps {
                            b_t
                        } else {
                            a + (b_t - a) * (j as f64) / (sub_steps as f64)
                        };
                        nu_params.push(t);
                        nu_p3s.push(edge_curve.evaluate_point(k, t)?);
                    }
                }
                let nu_trace = trace_projected_uv(
                    k,
                    surface,
                    orig_uv,
                    &nu_params,
                    &nu_p3s,
                    &clamp,
                    edge_tol,
                    allowed_gap,
                )?;
                let nu_pts: Vec<Vec3> = nu_trace
                    .iter()
                    .map(|&[u, v]| Vec3::new(u, v, 0.0))
                    .collect();
                let mut nu_knots = Vec::new();
                for _ in 0..=3 {
                    nu_knots.push(t0);
                }
                for &kv in breaks.get(1..breaks.len().saturating_sub(1)).unwrap_or(&[]) {
                    nu_knots.push(kv);
                }
                for _ in 0..=3 {
                    nu_knots.push(t1);
                }
                if let Some(cand) = fit_clamped_cubic_knots(&nu_pts, &nu_params, &nu_knots, 2)? {
                    if let Some((accepted, gap)) = validate_2d_uv_trim_candidate(
                        k,
                        b,
                        holder,
                        surface,
                        edge_curve,
                        cand,
                        [t0, t1],
                        &clamp,
                        allowed_gap,
                        ends,
                    )? {
                        if gap <= edge_tol {
                            return Ok(Some((accepted, gap)));
                        }
                        if best.as_ref().is_none_or(|(_, g)| gap < *g) {
                            best = Some((accepted, gap));
                        }
                    }
                }
            }
        }
    }

    let _ = UNDEF_DOUBLE;
    Ok(best)
}

/// Fits a clamped cubic B-spline (`dim == 2` or `3`) over explicit knot slice `knots`.
fn fit_clamped_cubic_knots(
    pts: &[Vec3],
    params: &[f64],
    knots: &[f64],
    dim: u64,
) -> Result<Option<BSplineCurve>> {
    const DEGREE: usize = 3;
    let n_ctrl = knots.len().saturating_sub(DEGREE + 1);
    if n_ctrl <= DEGREE || pts.len() != params.len() || pts.len() < n_ctrl {
        return Ok(None);
    }
    let last_ctrl = n_ctrl - 1;
    let knt = KnotVector::from_slice(knots)?;
    let Ok(nurb) = approx_knots(pts, params, &knt, last_ctrl, DEGREE) else {
        return Ok(None);
    };
    let bs = BSplineCurve::from_nurb(nurb, dim, false);
    let _ = ignored(bs.nurb_ref());
    Ok(Some(bs))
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
    fit_clamped_cubic_knots(pts, params, &knots, dim)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A trim whose first step is a millionth of the edge and whose start is off by a ten-millionth
    /// turns there on a radius the check refuses. Without the knot of that step it starts at the
    /// same point, is the same polynomial past the first knot kept, and moves by no more than the
    /// start was off.
    #[test]
    fn a_trim_without_its_short_end_step_keeps_its_ends_and_its_other_spans() {
        let of = |points: &[Vec3]| {
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 2,
                degree: 3,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[4, 1, 1, 1, 4],
                knots: &[0.0, 1.0e-6, 0.4, 0.7, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap()
        };
        // the parabola (t, t^2 / 10): each control point its blossom at three knots in a row
        let knots = [0.0, 0.0, 0.0, 1.0e-6, 0.4, 0.7, 1.0, 1.0, 1.0];
        let smooth: Vec<Vec3> = knots
            .windows(3)
            .map(|w| {
                let (a, b, c) = (w[0], w[1], w[2]);
                Vec3::new((a + b + c) / 3.0, 0.1 * (a * b + b * c + c * a) / 3.0, 0.0)
            })
            .collect();
        let mut off = smooth.clone();
        off[0].y -= 1.0e-7;
        for (points, moved) in [(smooth, 1.0e-12), (off, 1.01e-7)] {
            for from_end in [false, true] {
                let mut trim = of(&points);
                if from_end {
                    let domain = trim.natural_interval();
                    trim.reverse_parameterization(&domain).unwrap();
                }
                let short = if from_end { [0, 1] } else { [1, 0] };
                let made = without_short_ends(&trim, short).unwrap().unwrap();
                let domain = trim.natural_interval();
                assert_eq!(made.knots(None).unwrap().0.len(), 4);
                for i in 0..=200 {
                    let t = domain.min() + domain.length() * f64::from(i) / 200.0;
                    let (a, b) = (
                        trim.evaluate_point(t).unwrap(),
                        made.evaluate_point(t).unwrap(),
                    );
                    let inner = if from_end { 200 - i } else { i };
                    let most = if inner == 0 || inner > 80 {
                        1.0e-12
                    } else {
                        moved
                    };
                    assert!(a.distance(b) <= most, "{t}: {a:?} {b:?}");
                }
            }
        }
    }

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

    #[test]
    fn reparam_and_g1_bridge_preserve_endpoints_and_tangents() {
        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        let c0 = NlCurve::new(
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0276, 0.0, 0.0, NOW),
                CPoint::new(0.05, 0.0224, 0.0, NOW),
                CPoint::new(0.05, 0.05, 0.0, NOW),
            ],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 8e-5, 8e-5, 8e-5, 8e-5],
        )
        .unwrap();
        let curve = Curve::from(BSplineCurve::from_nurb(c0, 3, false));
        let old_ivl = Extent1d::from_min_max(0.0, 8e-5);
        let new_ivl = Extent1d::from_min_max(0.0, 1.0);
        let reparam = reparam_curve_to_edge_interval(&k, &curve, old_ivl, new_ivl)
            .unwrap()
            .expect("reparam curve");
        assert!(
            reparam
                .evaluate_point(&k, 0.5)
                .unwrap()
                .distance(curve.evaluate_point(&k, 4e-5).unwrap())
                < 1e-12
        );

        let bridge = build_g1_cubic_bridge(
            [0.8, 1.0],
            Point3::new(0.8, 0.0, 0.0),
            Point3::new(1.0, 0.02, 0.0),
            Some(Vec3::new(1.0, 0.0, 0.0)),
            None,
        )
        .expect("bridge");
        let p_a = bridge.evaluate_point(0.8).unwrap();
        let p_b = bridge.evaluate_point(1.0).unwrap();
        assert!(p_a.distance(Point3::new(0.8, 0.0, 0.0)) < 1e-12);
        assert!(p_b.distance(Point3::new(1.0, 0.02, 0.0)) < 1e-12);
    }
}
