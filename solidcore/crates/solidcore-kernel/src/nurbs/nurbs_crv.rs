//! SMLib's local copies of NLib curve routines: unique knots and multiplicities, knot
//! spreading, Bezier extraction, split and trim, basis functions and their
//! derivatives, point and derivative evaluation, knot removal, basis function maxima
//! and the degenerate-curve test.
//!
//! Upstream: `source/SMLib/src/SmNurbsCrv.cpp`, `source/SMLib/inc/SmNurbsCrv.h`.
//!
//! | Rust                               | Upstream                                    |
//! |------------------------------------|---------------------------------------------|
//! | [`extract_frame`]                  | `sm_ExtractFrame`                           |
//! | [`get_knots`]                      | `sm_GetKnots`                               |
//! | [`copy_nurb_curve`]                | `sm_CopyNurbCurve`, `sm_AllocateAndCopyNurbCurve` |
//! | [`allocate_nurb_curve`]            | `sm_AllocateNurbCurve`, `sm_InitNurbCurveMemory` |
//! | `Drop` of [`Curve`]                | `sm_FreeNurbCurve`, `SmStackHandler::~SmStackHandler` |
//! | (none: Rust owns memory)           | `SmStackHandler::SmStackHandler`, `sm_ComputeNurbCurveSize` (both overloads) |
//! | [`fixup_knot_vector`]              | `sm_FixupKnotVector`                        |
//! | [`create_bez_segments`]            | `sm_CreateBezSegments`                      |
//! | [`crv_split`]                      | `sm_CrvSplit`                               |
//! | [`crv_trim`]                       | `sm_CrvTrim`                                |
//! | [`crv_get_epolygon`]               | `sm_CrvGetEPolygon`                         |
//! | [`basis_derivs`], [`BasisDerivs`]  | `sm_BasisDerivs`                            |
//! | [`crv_rational_basis_derivs`]      | `sm_CrvRationalBasisDerivs`                 |
//! | [`crv_derivs`], [`crv_derivs_into`] | `sm_CrvDerivs`                            |
//! | [`basis_eval`]                     | `sm_BasisEval`                              |
//! | [`crv_eval`]                       | `sm_CrvEval`                                |
//! | `to_euclid` (crate)                | `TO_EUCLID` (`SmNurbsCrv.h`)                |
//! | [`crv_remove_knots`]               | `sm_CrvRemoveKnots`                         |
//! | [`basis_find_all_span_maxima`]     | `sm_BasisFindAllSpanMaxima`                 |
//! | [`basis_i_eval`]                   | `sm_BasisIEval`                             |
//! | [`crv_remove_knot_max_err`]        | `sm_CrvRemoveKnotMaxErr`                    |
//! | [`basis_i_derivs`]                 | `sm_BasisIDerivs`                           |
//! | [`basis_find_global_max`]          | `sm_BasisFindGlobalMax`                     |
//! | [`is_ncrv_degenerate`]             | `sm_IsNCrvDegenerate`                       |
//! | [`MAX_DEGREE`], [`MAX_DERIV`]      | `GW_MAX_DEGREE`, `GW_MAX_DERIV`             |
//! | [`crv_hull_points`]                | none (not upstream)                         |
//! | [`crv_point_by_insertion`]         | none (not upstream)                         |
//! | [`drop_empty_basis`]               | none (not upstream)                         |
//!
//! Deviations:
//! - [`crv_split`] and [`crv_trim`] insert knots with [`CPoint::affine2`]: a coordinate
//!   the two combined control points share is kept exactly (upstream's rounded
//!   `alf*x + (1 - alf)*x` can land an ulp off it), so a piece of a curve along an
//!   iso-line stays on that iso-line (WR-361: a UV trim on a seam split at an edge's
//!   new vertex ended an ulp past its face's domain).
//! - [`crv_point_by_insertion`] is not upstream: the point at a parameter by de Boor's
//!   triangle on the curve's own control points, which a trimmed iso curve's right end
//!   takes so that it meets its neighbouring side exactly (#17896, `BSplineSurface::
//!   create_iso_parametric_curve`).
//! - [`crv_hull_points`] and its helpers are not upstream: the control points whose
//!   convex hull holds the curve over an interval.
//! - [`drop_empty_basis`] is not upstream: a curve without the control points whose basis
//!   function has no support, as the B-rep record writes a curve (WR-23969: knots
//!   [`fixup_knot_vector`] makes one can leave a knot more than `degree + 1` times).
//! - Out-params become return values. Routines that fill caller-allocated curves
//!   (`sm_CreateBezSegments`, `sm_CrvSplit`, `sm_CrvTrim` with `pExisting*`) allocate
//!   their outputs with exactly the sizes upstream checks for, so the size-mismatch
//!   `return 1` paths do not exist. `sm_CreateBezSegments` allocates one segment per
//!   non-zero span (`N_BasisGetSpanCount`), as its only caller does.
//! - The memory-layout helpers (`sm_ComputeNurbCurveSize`, `sm_InitNurbCurveMemory`,
//!   `sm_FreeNurbCurve`, `SmStackHandler`) have no counterpart: [`Curve`] owns its
//!   storage. [`allocate_nurb_curve`] returns a zero-filled curve (upstream
//!   `smos_Calloc`); [`copy_nurb_curve`] returns a compact copy.
//! - Errors: where upstream returns its error flag after `N_ErrSet` or
//!   `smos_ErrorMessage(NL_*_ERR, ..)` the port returns [`SolidError::Failed`] with that
//!   number. Where it returns the flag without a number (near-zero basis
//!   denominators, an empty trim interval) the port returns
//!   [`SolidError::Degenerate`]; for `sm_BasisFindGlobalMax`'s exhausted Newton
//!   restarts, [`SolidError::NotConverged`]. `sm_CrvTrim` returns the flag value
//!   `NL_INP_ERR` (14) for `ur <= ul`: [`NurbsFailure::Input`]. `sm_BasisEval` returns
//!   its flag at the domain ends after filling `N` (so `sm_CrvEval` fails there):
//!   [`SolidError::Unsupported`].
//! - `sm_CrvEval` reads `Pw[spn - p + i]` unchecked. At a NaN parameter on a curve
//!   with fewer than `p + 1` control points (an edge whose limits were never set)
//!   `N_BasisFindSpan` returns a span below `p` and upstream reads before `Pw`
//!   (UB-288): [`crv_eval`] returns a [`BSplineFailure`] with status `SM_ERR` there, and past
//!   the end of `Pw`, instead of reading.
//! - Arrays sized by a caller count (the rows of [`basis_derivs`],
//!   [`crv_rational_basis_derivs`] and [`basis_i_derivs`] for `der`, the storage of
//!   [`allocate_nurb_curve`]) are allocated fallibly: `InvalidInput` when they do not
//!   fit in memory or take more than [`crate::limits::MAX_ALLOC_BYTES`] (upstream: the
//!   caller's arrays, or `smos_Calloc` returning `NULL`).
//! - `sm_CrvDerivs` accepts `der == GW_MAX_DERIV` but its row arrays hold only
//!   `GW_MAX_DERIV` rows (UB-33: the last row is written past them). The port holds
//!   `MAX_DERIV + 1` rows (as the fork, smlib#79 2391302) and so evaluates `der ==
//!   MAX_DERIV`; [`crv_derivs`] rejects `der > MAX_DERIV` with
//!   [`NurbsFailure::DerivativeOrder`] (upstream's own check returns the plain flag).
//! - Every array access is bounds checked. Where upstream would index outside its
//!   arrays (degrees of `GW_MAX_DEGREE` or more, malformed curves, indices the
//!   routines do not check) the port returns [`SolidError::InvalidInput`]; for every
//!   input upstream handles inside its arrays the results are the same, bit for bit.
//!   The scratch arrays of [`crv_derivs`] and the rational basis derivatives are
//!   `SMALL_DEGREE` (8) wide for degrees below 8 and `GW_MAX_DEGREE` otherwise, and
//!   `sm_BasisDerivs`' `a` keeps only the two rows (`s1`, `s2`) it uses (same values
//!   and errors; this only avoids zeroing large stack arrays).
//! - `sm_CrvRemoveKnots` writes into an output curve that may be the input; the port
//!   works in place ([`crv_remove_knots`]; clone first for a separate output). Its
//!   return flag can be left over from a failed (and recovered) basis-maximum search;
//!   the port returns that flag as `Ok(bool)`. When an internal step fails the curve
//!   is left unchanged (upstream leaves it partly edited).
//! - `sm_BasisFindGlobalMax` loops forever when its bracketing step no longer
//!   advances; the port returns `InvalidInput` instead (as
//!   [`crate::nurbs::basis_basic::find_global_max`]).
//! - `sm_IsNCrvDegenerate` takes the tolerance with default `SM_EFF_ZERO`
//!   ([`crate::math::EFF_ZERO`]); its `SM_ASSERT` on the box has no counterpart.
//! - `sm_GetKnots` always returns the multiplicities (upstream: when asked).

// Branches keep upstream's `if( x NEQ NL_NOZ ) ... else ...` order for traceability.
#![allow(clippy::if_not_else)]

use crate::error::nurbs::BSplineFailure;
use crate::error::{nurbs::NurbsFailure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::{next_down, next_up};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{in_tol, scaled_zero, scaled_zero2};
use crate::limits;
use crate::math::{max2, Vec3, EFF_ZERO, EFF_ZERO_SQ};
use crate::nurbs::basis_basic::SpanMaxima;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::geom::dist_cpt_cpt_homo;
use crate::nurbs::knots::{Basis, KnotVector, Side, MAX_DEGREE as KNOT_MAX_DEGREE};
use crate::nurbs::math::{gamma, pascal_entry, pascal_triangle, CPoint, BIGD, NOW, NOZ};

/// `GW_MAX_DEGREE`: size of the fixed scratch arrays; degrees must stay below it.
pub const MAX_DEGREE: usize = 32;
/// `GW_MAX_DERIV`: number of derivative rows of the fixed scratch arrays.
pub const MAX_DERIV: usize = 5;
/// Scratch width used by the hot evaluators for degrees below it (performance only:
/// every index those routines touch is at most the degree, so a width of
/// `SMALL_DEGREE` gives the same values and errors as [`MAX_DEGREE`] while zeroing
/// far less stack per call).
const SMALL_DEGREE: usize = 8;

/// `WMIN`: smallest weight knot removal may create.
const WMIN: f64 = 1.0e-03;
/// `WMAX`: largest weight knot removal may create.
const WMAX: f64 = 100.0;
/// `cto`: relative tolerance of the basis-maximum searches of knot removal.
const CTO: f64 = 1.0e-05;
/// `NL_SMAD` (`DBL_MIN`).
const SMAD: f64 = f64::MIN_POSITIVE;
/// `itl`: Newton iteration / restart limit of [`basis_find_global_max`].
const ITL: usize = 20;
/// `nok`: bracketing steps per degree of [`basis_find_global_max`].
const NOK: usize = 10;

const OP_BEZ: &str = "nurbs::nurbs_crv::create_bez_segments";
const OP_SPLIT: &str = "nurbs::nurbs_crv::crv_split";
const OP_TRIM: &str = "nurbs::nurbs_crv::crv_trim";
const OP_POINT_INS: &str = "nurbs::nurbs_crv::crv_point_by_insertion";
const OP_BDERIVS: &str = "nurbs::nurbs_crv::basis_derivs";
const OP_RBDERIVS: &str = "nurbs::nurbs_crv::crv_rational_basis_derivs";
const OP_CDERIVS: &str = "nurbs::nurbs_crv::crv_derivs";
const OP_BEVAL: &str = "nurbs::nurbs_crv::basis_eval";
const OP_CEVAL: &str = "nurbs::nurbs_crv::crv_eval";
const OP_REMOVE: &str = "nurbs::nurbs_crv::crv_remove_knots";
const OP_MAXIMA: &str = "nurbs::nurbs_crv::basis_find_all_span_maxima";
const OP_IEVAL: &str = "nurbs::nurbs_crv::basis_i_eval";
const OP_MAXERR: &str = "nurbs::nurbs_crv::crv_remove_knot_max_err";
const OP_IDERIVS: &str = "nurbs::nurbs_crv::basis_i_derivs";
const OP_GMAX: &str = "nurbs::nurbs_crv::basis_find_global_max";
const OP_ALLOC: &str = "nurbs::nurbs_crv::allocate_nurb_curve";

fn degenerate(operation: &'static str) -> SolidError {
    SolidError::Degenerate {
        operation,
        entity: None,
    }
}

/// The error flag `sm_BasisEval` returns at the ends of the domain.
fn at_domain_end(operation: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation,
        reason: "parameter at a domain end (upstream fills N but returns its error flag)",
    }
}

fn oob(operation: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation,
        reason: "index out of range (malformed curve, degree or arguments)",
    }
}

/// `usize` -> signed index.
fn sx(u: usize, op: &'static str) -> Result<isize> {
    isize::try_from(u).map_err(|_| oob(op))
}

/// Signed index -> `usize` (count or size).
fn ux(i: isize, op: &'static str) -> Result<usize> {
    usize::try_from(i).map_err(|_| oob(op))
}

/// `a[i]`.
#[inline]
fn get<T: Copy>(a: &[T], i: isize, op: &'static str) -> Result<T> {
    usize::try_from(i)
        .ok()
        .and_then(|i| a.get(i))
        .copied()
        .ok_or_else(|| oob(op))
}

/// `a[i] = v`.
#[inline]
fn set<T>(a: &mut [T], i: isize, v: T, op: &'static str) -> Result<()> {
    let slot = usize::try_from(i)
        .ok()
        .and_then(|i| a.get_mut(i))
        .ok_or_else(|| oob(op))?;
    *slot = v;
    Ok(())
}

/// `a[i][j]`.
#[inline]
fn get2<const N: usize>(a: &[[f64; N]], i: isize, j: isize, op: &'static str) -> Result<f64> {
    let row = usize::try_from(i)
        .ok()
        .and_then(|i| a.get(i))
        .ok_or_else(|| oob(op))?;
    get(row, j, op)
}

/// `a[i][j] = v`.
#[inline]
fn set2<const N: usize>(
    a: &mut [[f64; N]],
    i: isize,
    j: isize,
    v: f64,
    op: &'static str,
) -> Result<()> {
    let row = usize::try_from(i)
        .ok()
        .and_then(|i| a.get_mut(i))
        .ok_or_else(|| oob(op))?;
    set(row, j, v, op)
}

/// Rejects degrees at or above [`MAX_DEGREE`] (upstream's scratch arrays).
fn check_degree(p: usize, op: &'static str) -> Result<()> {
    if p >= MAX_DEGREE {
        return Err(SolidError::InvalidInput {
            operation: op,
            reason: "degree at or above the largest degree a curve evaluation holds",
        });
    }
    Ok(())
}

// ---- frames, knots and allocation ---------------------------------------------------

/// The origin, X axis and Y axis of a reference frame (`sm_ExtractFrame`).
#[must_use]
pub fn extract_frame(frame: &Axis2Placement) -> (Vec3, Vec3, Vec3) {
    (frame.origin(), frame.x_axis(), frame.y_axis())
}

/// The distinct knots of `knt` and their multiplicities, in order (`sm_GetKnots`).
///
/// With `ivl`, only knots `ivl` contains (`ContainsValue` with tolerance 0) are
/// listed; the interval ends appear only when they are knots. A knot within the
/// scaled zero (`SM_IS_ZERO`) of the previous listed knot counts as a repeat.
#[must_use]
pub fn get_knots(knt: &KnotVector<'_>, ivl: Option<&Extent1d>) -> (Vec<f64>, Vec<usize>) {
    let u = knt.knots();
    let mut knots: Vec<f64> = Vec::new();
    let mut mults: Vec<usize> = Vec::new();
    let contains = |v: f64| ivl.is_none_or(|e| e.contains_value(v, 0.0));

    // Copy unique knots and compute multiplicities.
    let Some((&u0, rest)) = u.split_first() else {
        return (knots, mults);
    };
    if contains(u0) {
        knots.push(u0);
        mults.push(1);
    }

    // For every input knot but the first.
    for &uj in rest {
        if contains(uj) {
            match (knots.last(), mults.last_mut()) {
                (Some(&last), Some(mult)) if in_tol(last - uj, scaled_zero()) => *mult += 1,
                _ => {
                    knots.push(uj);
                    mults.push(1);
                }
            }
        }
    }
    (knots, mults)
}

/// `len` copies of `value`, allocated fallibly: `InvalidInput` instead of an
/// allocation abort when a caller-given count (derivative order, array size) makes
/// the array too large for memory or larger than [`limits::MAX_ALLOC_BYTES`].
fn filled<T: Clone>(len: usize, value: T, op: &'static str) -> Result<Vec<T>> {
    limits::try_filled(len, value).ok_or(SolidError::InvalidInput {
        operation: op,
        reason: "array too large for memory",
    })
}

/// A zero-filled curve with highest control point index `n`, degree `p` and highest
/// knot index `m` (`sm_AllocateNurbCurve`, memory from `smos_Calloc`).
///
/// Errors with `InvalidInput` when `n` or `m` is `usize::MAX` (no storage size).
pub fn allocate_nurb_curve(n: usize, p: usize, m: usize) -> Result<Curve> {
    let too_big = || SolidError::InvalidInput {
        operation: OP_ALLOC,
        reason: "index too large",
    };
    // smos_Calloc failing makes upstream return NULL (NERN): allocate fallibly
    let pw = filled(
        n.checked_add(1).ok_or_else(too_big)?,
        CPoint::default(),
        OP_ALLOC,
    )?;
    let u = filled(m.checked_add(1).ok_or_else(too_big)?, 0.0, OP_ALLOC)?;
    Curve::new(pw, p, u)
}

/// A compact copy of the control points and knots in use (`sm_CopyNurbCurve`,
/// `sm_AllocateAndCopyNurbCurve`).
#[must_use]
pub fn copy_nurb_curve(from: &Curve) -> Curve {
    let mut c = from.clone();
    c.compress();
    c
}

/// Makes knots closer than the scaled zero of the end knots equal and spreads
/// distinct knots closer than `tol2d` to `1.01 * tol2d` apart, about their midpoint
/// (the end knots stay put) (`sm_FixupKnotVector`; upstream default
/// `tol2d = SM_EFF_ZERO_PARAM`). Where the spread would put a knot at or past the next one
/// (not upstream: several breaks, or one near an end, closer than the spread is wide), no
/// knot is spread: the distinct knots keep their own values, so the knots never decrease.
pub fn fixup_knot_vector(knots: &mut [f64], tol2d: f64) {
    fixup_knot_vector_impl(knots, tol2d, false);
}

/// Drops the control points whose basis function has no support, and says whether it
/// dropped any (not upstream). Knots [`fixup_knot_vector`] makes one can empty a span: a
/// last span shorter than the scaled zero (a trim cut a hair past a knot) leaves
/// `u_j = ... = u_(j+p+1)` for each control point `P_j` that bore only on it, and
/// `N_(j,p)` is zero wherever `u_j = u_(j+p+1)` (local support, *The NURBS Book* P2.1).
/// Each such `P_j` goes with `u_j`, one knot of the run: the windows of `p + 2` knots the
/// other basis functions are built on are the same sequences as before, so the curve is
/// the same at every parameter of its domain off the run's knot (and its one-sided value
/// there), and no knot repeats more than `degree + 1` times. Its control polygon loses
/// the dropped points (a hull of it can shrink). A curve of no domain
/// (`u_p = u_(n+1)`), or with knots that do not fit its points, keeps them all; one with
/// a domain keeps the `p + 1` points of a span at least, so [`Curve::new`] (which refuses
/// only empty arrays) takes what is kept.
pub fn drop_empty_basis(c: &mut Curve) -> bool {
    let p = c.degree();
    let (u, pw) = (c.knots(), c.cpts());
    // `m = n + p + 1`, checked: a degree near `usize::MAX` fits no knots
    if pw.len().checked_add(p).and_then(|k| k.checked_add(1)) != Some(u.len()) {
        return false;
    }
    // below `pw.len()`, `j + p + 1` is below `u.len()`; every knot of the window equal
    let empty = |j: usize| {
        u.get(j..=j + p + 1)
            .is_some_and(|w| w.iter().all(|t| Some(t) == w.first()))
    };
    let domain = matches!((u.get(p), u.get(pw.len())), (Some(a), Some(b)) if a < b);
    if !(domain && (0..pw.len()).any(empty)) {
        return false;
    }
    let kept: Vec<CPoint> = (0..pw.len())
        .filter(|&j| !empty(j))
        .filter_map(|j| pw.get(j).copied())
        .collect();
    let knots: Vec<f64> = (0..u.len())
        .filter(|&j| j >= pw.len() || !empty(j))
        .filter_map(|j| u.get(j).copied())
        .collect();
    match Curve::new(kept, p, knots) {
        Ok(made) => {
            *c = made;
            true
        }
        Err(_) => false,
    }
}

/// The same fix-up, returning whether its actual writes preserved the copy.
pub(crate) fn fixup_knot_vector_observed(knots: &mut [f64], tol2d: f64) -> bool {
    fixup_knot_vector_impl(knots, tol2d, true)
}

/// Whether [`fixup_knot_vector`] would leave `knots` bit for bit as they are (not
/// upstream: a copy of a curve whose knots were already fixed up skips the work and
/// its two allocations). Each consecutive pair is read as the fix-up reads it: a pair
/// closer than `scaled_zero` is one knot, and the fix-up writes the first value over
/// the second, a no-op only when the bits are equal; any other pair holds the last
/// knots of two distinct runs (every run is constant when no write happens), which the
/// fix-up spreads when they are closer than `tol2d`. When neither applies to any pair,
/// the first pass writes no new value, the second moves no knot and the dump writes
/// every run's own value back. A `NaN` difference takes the same branches as in the
/// fix-up.
fn knots_already_fixed(knots: &[f64], tol2d: f64, scaled_zero: f64) -> bool {
    knots.windows(2).all(|w| {
        let &[a, b] = w else {
            return false;
        };
        let delta = b - a;
        if delta < scaled_zero {
            a.to_bits() == b.to_bits()
        } else {
            // (`delta < tol2d` is false, as for a NaN on either side)
            !matches!(delta.partial_cmp(&tol2d), Some(core::cmp::Ordering::Less))
        }
    })
}

/// The first two consecutive knots of `knots` that [`fixup_knot_vector`] at `tol2d` would
/// change (merge into one knot, or spread apart), or `None` when it leaves every knot bit for
/// bit as it is (not upstream). The rule is [`knots_already_fixed`]'s, pair by pair, so a caller
/// that must keep knots exactly (a surface made from a given net) refuses what the fix-up
/// would move instead of building on other knots. A pair the fix-up leaves because it cannot
/// spread the vector in order is still reported.
#[must_use]
pub fn knots_fixup_would_move(knots: &[f64], tol2d: f64) -> Option<[f64; 2]> {
    let (Some(&u0), Some(&u1)) = (knots.first(), knots.last()) else {
        return None;
    };
    let zero = scaled_zero2(&u0, &u1);
    knots.windows(2).find_map(|w| {
        let &[a, b] = w else {
            return None;
        };
        (!knots_already_fixed(&[a, b], tol2d.abs(), zero)).then_some([a, b])
    })
}

/// Check proposed stations against one unchanged rail. Follow the rail's
/// knot repair once, recording how far each neighbour reaches. A station
/// clear of both neighbours throughout cannot change any repair. Where a
/// neighbour can reach it, leave that span whole. An already fixed rail
/// needs just the original neighbours and no allocation.
///
/// Poll before each whole-vector pass. A cancelled check caches nothing.
///
/// # Errors
/// A non-finite station or tolerance, a polling error, or a repair too unsettled to
/// decide whether inserting this station would affect the rail.
pub fn knot_insertion_check(
    knots: &[f64],
    tol2d: f64,
) -> impl FnMut(f64, &mut dyn FnMut() -> Result<()>) -> Result<Option<[f64; 2]>> + '_ {
    let tol2d = tol2d.abs();
    let zero = knots
        .first()
        .zip(knots.last())
        .map(|(a, b)| scaled_zero2(a, b));
    let fixed = zero.is_some_and(|z| knots_already_fixed(knots, tol2d, z));
    let mut repaired = None;
    move |t, poll| {
        if !t.is_finite() || !tol2d.is_finite() {
            return Err(SolidError::InvalidInput {
                operation: "knot_insertion_check",
                reason: "non-finite station or tolerance",
            });
        }
        let at = knots.partition_point(|&u| u <= t);
        let (Some(zero), Some(&a), Some(&b)) = (
            zero,
            at.checked_sub(1).and_then(|i| knots.get(i)),
            knots.get(at),
        ) else {
            return Ok(None);
        };
        if a.to_bits() == t.to_bits() {
            return Ok(None);
        }
        let cause = |lo, hi| {
            [[lo, t], [t, hi]]
                .into_iter()
                .find(|pair| !knots_already_fixed(pair, tol2d, zero))
        };
        let direct = cause(a, b);
        if direct.is_some() || fixed {
            return Ok(direct);
        }
        if repaired.is_none() {
            let mut work = knots.to_vec();
            let mut bounds: Vec<_> = knots.iter().map(|&u| (u, u)).collect();
            for _ in 0..knots.len() {
                poll()?;
                if fixup_knot_vector_observed(&mut work, tol2d) {
                    break;
                }
                for ((lo, hi), &u) in bounds.iter_mut().zip(&work) {
                    *lo = lo.min(u);
                    *hi = hi.max(u);
                }
            }
            repaired = Some((bounds, knots_fixup_would_move(&work, tol2d).is_some()));
        }
        let Some((bounds, unsettled)) = &repaired else {
            return Ok(Some([a, b]));
        };
        let (Some(&(_, lo)), Some(&(hi, _))) = (bounds.get(at - 1), bounds.get(at)) else {
            return Ok(Some([a, b]));
        };
        if lo >= t {
            return Ok(Some([lo, t]));
        }
        if hi <= t {
            return Ok(Some([t, hi]));
        }
        let actual = cause(lo, hi);
        if *unsettled && actual.is_none() {
            // A spread pushes the right knot at most one increment past
            // the left one (and symmetrically on the other side). Thus
            // even a chain spanning every knot on a side cannot reach a
            // proposal beyond that many increments plus its own gap.
            // Include the merge distance and rounding at every step.
            let step = tol2d * 1.01 + zero;
            let reach = |n: usize| (n as f64 + 1.) * step;
            if !(t - lo > reach(at) && hi - t > reach(knots.len() - at)) {
                return Err(SolidError::NotConverged {
                    operation: "knot_insertion_check",
                    iterations: u32::try_from(knots.len()).unwrap_or(u32::MAX),
                });
            }
        }
        Ok(actual)
    }
}

/// [`fixup_knot_vector`] on the knots of `c` (and, with `collect_source`, whether its
/// writes preserved them, as [`fixup_knot_vector_observed`]). Not upstream: knots the
/// fix-up would leave bit for bit as they are are read in place, so a copy that shares its
/// knot storage with its source ([`copy_nurb_curve`]) keeps sharing it instead of copying
/// the knots only to write nothing new.
pub(crate) fn fixup_curve_knots(c: &mut Curve, tol2d: f64, collect_source: bool) -> bool {
    let knots = c.knots();
    let (Some(&u0), Some(&u1)) = (knots.first(), knots.last()) else {
        return true;
    };
    if knots_already_fixed(knots, tol2d.abs(), scaled_zero2(&u0, &u1)) {
        return true;
    }
    fixup_knot_vector_full(c.knots_mut(), tol2d, collect_source)
}

fn fixup_knot_vector_impl(knots: &mut [f64], tol2d: f64, collect_source: bool) -> bool {
    let (Some(&u0), Some(&u1)) = (knots.first(), knots.last()) else {
        return true;
    };
    if knots_already_fixed(knots, tol2d.abs(), scaled_zero2(&u0, &u1)) {
        return true;
    }
    fixup_knot_vector_full(knots, tol2d, collect_source)
}

/// The fix-up itself, run on every knot vector ([`fixup_knot_vector_impl`] skips it
/// where it would write nothing new).
fn fixup_knot_vector_full(knots: &mut [f64], tol2d: f64, collect_source: bool) -> bool {
    let mut unchanged = true;
    let tol2d = tol2d.abs();
    let n_kts = knots.len();
    let (Some(&u0), Some(&u1)) = (knots.first(), knots.last()) else {
        return unchanged;
    };
    let scaled_zero = scaled_zero2(&u0, &u1);

    // Spread knots out by a little more than the given tolerance.
    let increment = tol2d * 1.01;

    // Collect unique knots, making knots closer than the scaled zero equal.
    let mut kts: Vec<f64> = Vec::new();
    let mut mults: Vec<usize> = Vec::new();
    let mut mult = 1;
    for i in 0..n_kts.saturating_sub(1) {
        let (Some(&a), Some(&b)) = (knots.get(i), knots.get(i + 1)) else {
            break;
        };
        let delta = b - a; // no fabs(): non-decreasing
        if delta < scaled_zero {
            // Same (multiple) knot.
            mult += 1;
            if let Some(slot) = knots.get_mut(i + 1) {
                if collect_source {
                    unchanged &= slot.to_bits() == a.to_bits();
                }
                *slot = a;
            }
        } else {
            mults.push(mult);
            kts.push(a);
            mult = 1;
        }
    }
    mults.push(mult);
    kts.push(knots.last().copied().unwrap_or(u1));

    // Run the algorithm on the distinct knots.
    let given = kts.clone();
    let num_distinct = kts.len();
    for i in 0..num_distinct.saturating_sub(1) {
        let (Some(&a), Some(&b)) = (kts.get(i), kts.get(i + 1)) else {
            break;
        };
        let delta = b - a;
        if delta < tol2d {
            // Not meant to be the same, but too close: spread away from the midpoint,
            // keeping the start and end knots.
            if i < 1 {
                if let Some(slot) = kts.get_mut(i + 1) {
                    *slot = a + increment;
                }
            } else if i >= num_distinct - 2 {
                if let Some(slot) = kts.get_mut(i) {
                    *slot = b - increment;
                }
            } else {
                let mid = (a + b) / 2.0;
                if let Some(slot) = kts.get_mut(i) {
                    *slot = mid - increment / 2.0;
                }
                if let Some(slot) = kts.get_mut(i + 1) {
                    *slot = mid + increment / 2.0;
                }
            }
        }
    }

    // A spread wider than the room between the breaks moves a knot past its neighbour, or past
    // the end: such knots stay as they were given.
    if kts.windows(2).any(|w| w.first() >= w.get(1)) {
        kts = given;
    }

    // Dump back into the knot vector.
    let mut slots = knots.iter_mut();
    for (&k, &mult) in kts.iter().zip(&mults) {
        for _ in 0..mult {
            if let Some(slot) = slots.next() {
                if collect_source {
                    unchanged &= slot.to_bits() == k.to_bits();
                }
                *slot = k;
            }
        }
    }
    unchanged
}

// ---- Bezier segments, split and trim ------------------------------------------------

/// Control point `j` of curve `c` in `segs`.
fn seg_get(segs: &[Curve], c: usize, j: isize, op: &'static str) -> Result<CPoint> {
    get(segs.get(c).ok_or_else(|| oob(op))?.cpts(), j, op)
}

/// Sets control point `j` of curve `c` in `segs`.
fn seg_set(segs: &mut [Curve], c: usize, j: isize, v: CPoint, op: &'static str) -> Result<()> {
    set(segs.get_mut(c).ok_or_else(|| oob(op))?.cpts_mut(), j, v, op)
}

/// The Bezier segments of a curve, one per non-zero knot span (`sm_CreateBezSegments`):
/// each segment has `p + 1` control points and the knots `U[a]` and `U[b]` of its span,
/// each `p + 1` times.
///
/// Errors with `InvalidInput` for a curve without a non-zero span (upstream reads
/// segment 0 of an empty array) and where upstream would index out of bounds.
pub fn create_bez_segments(cur: &Curve) -> Result<Vec<Curve>> {
    const OP: &str = OP_BEZ;
    let pu = cur.degree();
    check_degree(pu, OP)?;
    let p = sx(pu, OP)?;
    let m = sx(cur.m(), OP)?;
    let pw = cur.cpts();
    let up = cur.knots();
    let knt = cur.knot_vector()?;

    // Get number of non-zero segments.
    let nsp = knt.span_count(pu);
    if nsp == 0 {
        return Err(oob(OP));
    }
    let mut segs: Vec<Curve> = (0..nsp)
        .map(|_| allocate_nurb_curve(pu, pu, 2 * pu + 1))
        .collect::<Result<_>>()?;
    let nsp = sx(nsp, OP)?;

    let mut alfs = [0.0_f64; MAX_DEGREE];
    let mut omas = [0.0_f64; MAX_DEGREE];

    // Initialize.
    let mut is = p;
    let mut ie = p + 1;
    let mut iq: isize = -1;

    // Skip over first knot over-multiplicity (bad data).
    while ie < m && get(up, ie - 1, OP)? == get(up, ie, OP)? {
        is += 1;
        ie += 1;
    }

    // If we had bad starting knots move the control point start on.
    for i in 0..=p {
        seg_set(&mut segs, 0, i, get(pw, i + is - p, OP)?, OP)?;
    }

    // Loop through the knot vector and extract each segment.
    let mut nqw: Option<usize> = None;
    while ie < m {
        iq += 1;

        // Safety check: segments [0, nsp).
        if iq >= nsp {
            return Ok(segs);
        }
        let q = ux(iq, OP)?;
        if iq < nsp - 1 {
            nqw = Some(q + 1);
        }

        // Get knot multiplicity.
        let i0 = ie;
        while ie < m && get(up, ie, OP)? == get(up, ie + 1, OP)? {
            ie += 1;
        }
        let mlt = ie - i0 + 1;
        let mut r = p - mlt;

        // If multiplicity < degree then insert the knot.
        if mlt < p {
            let num = get(up, ie, OP)? - get(up, is, OP)?;
            let mut i = p;
            while i > mlt {
                let a = num / (get(up, is + i, OP)? - get(up, is, OP)?);
                set(&mut alfs, i - mlt - 1, a, OP)?;
                set(&mut omas, i - mlt - 1, 1.0 - a, OP)?;
                i -= 1;
            }
            for i in 1..=r {
                let s = mlt + i;
                let save = r - i;
                let mut j = p;
                while j >= s {
                    let v = CPoint::combine2(
                        get(&alfs, j - s, OP)?,
                        seg_get(&segs, q, j, OP)?,
                        get(&omas, j - s, OP)?,
                        seg_get(&segs, q, j - 1, OP)?,
                    );
                    seg_set(&mut segs, q, j, v, OP)?;
                    j -= 1;
                }
                if ie < m {
                    let v = seg_get(&segs, q, p, OP)?;
                    seg_set(&mut segs, nqw.ok_or_else(|| oob(OP))?, save, v, OP)?;
                }
            }
        }

        // Get knot vector.
        let (ua, ub) = (get(up, is, OP)?, get(up, ie, OP)?);
        let uq = segs.get_mut(q).ok_or_else(|| oob(OP))?.knots_mut();
        for i in 0..=p {
            set(uq, i, ua, OP)?;
            set(uq, i + p + 1, ub, OP)?;
        }

        // Segment completed: prepare for next piece.
        if ie < m {
            if r < 0 {
                r = 0;
            }
            let nq = nqw.ok_or_else(|| oob(OP))?;
            for i in r..=p {
                seg_set(&mut segs, nq, i, get(pw, ie - p + i, OP)?, OP)?;
            }
        }
        is = ie;
        ie += 1;
    }
    Ok(segs)
}

/// Splits a curve at `u` into the pieces over `[U[0], u]` and `[u, U[m]]`
/// (`sm_CrvSplit`).
///
/// Errors with [`NurbsFailure::Parameter`] when `u <= U[0]` or `u >= U[m]`.
pub fn crv_split(cur: &Curve, u: f64) -> Result<(Curve, Curve)> {
    const OP: &str = OP_SPLIT;
    let pu = cur.degree();
    check_degree(pu, OP)?;
    let p = sx(pu, OP)?;
    let n = sx(cur.n(), OP)?;
    let m = sx(cur.m(), OP)?;
    let pw = cur.cpts();
    let uk = cur.knots();
    let knt = cur.knot_vector()?;

    // Check parameter.
    if knt.is_end_param(u) {
        return Err(SolidError::nurbs(OP, NurbsFailure::Parameter));
    }

    // Get span and knot multiplicity.
    let (spn, mlt) = knt.find_span_and_mult(pu, u, Side::Left)?;
    let spn = sx(spn, OP)?;
    let mlt = sx(mlt, OP)?;

    // Allocate the curves.
    let mut cur_l = allocate_nurb_curve(ux(spn - mlt, OP)?, pu, ux(spn - mlt + p + 1, OP)?)?;
    let mut cur_r = allocate_nurb_curve(ux(n + p - spn, OP)?, pu, ux(n - spn + 2 * p + 1, OP)?)?;
    let mut sw = [CPoint::default(); MAX_DEGREE];

    {
        let lw = cur_l.cpts_mut();
        for i in 0..=p - mlt {
            set(&mut sw, i, get(pw, spn - p + i, OP)?, OP)?;
        }

        // Save unaltered control points.
        for i in 0..=spn - p {
            set(lw, i, get(pw, i, OP)?, OP)?;
        }
        let rw = cur_r.cpts_mut();
        for i in spn - mlt..=n {
            set(rw, i + p - spn, get(pw, i, OP)?, OP)?;
        }

        // Now split the curve.
        for i in 1..=p - mlt {
            let k = spn - p + i;
            for j in 0..=p - i - mlt {
                let alf =
                    (u - get(uk, k + j, OP)?) / (get(uk, spn + j + 1, OP)? - get(uk, k + j, OP)?);
                let v = CPoint::affine2(alf, get(&sw, j + 1, OP)?, get(&sw, j, OP)?);
                set(&mut sw, j, v, OP)?;
            }
            set(lw, k, get(&sw, 0, OP)?, OP)?;
            set(rw, p - i - mlt, get(&sw, p - i - mlt, OP)?, OP)?;
        }
    }

    // Load knot vectors.
    let ul = cur_l.knots_mut();
    let k = spn - mlt;
    for i in 0..=k {
        set(ul, i, get(uk, i, OP)?, OP)?;
    }
    for i in 0..=p {
        set(ul, k + i + 1, u, OP)?;
    }
    let ur = cur_r.knots_mut();
    let k = spn + 1;
    for i in 0..=p {
        set(ur, i, u, OP)?;
    }
    for i in k..=m {
        set(ur, i - k + p + 1, get(uk, i, OP)?, OP)?;
    }
    Ok((cur_l, cur_r))
}

/// The piece of a curve over `[ul, ur]` (`sm_CrvTrim`): the control points of the
/// spans covering the interval, with `ul` and `ur` inserted `p` times.
///
/// Errors with [`NurbsFailure::Input`] when `ur <= ul` (upstream returns the flag
/// `NL_INP_ERR`), with [`SolidError::Degenerate`] when the interval covers no
/// control point, and with the errors of
/// [`KnotVector::find_span_and_mult`](crate::nurbs::knots::KnotVector::find_span_and_mult).
pub fn crv_trim(cur: &Curve, ul: f64, ur: f64) -> Result<Curve> {
    const OP: &str = OP_TRIM;
    let pu = cur.degree();
    let p = sx(pu, OP)?;
    let m = sx(cur.m(), OP)?;
    let pw = cur.cpts();
    let up = cur.knots();
    let knt = cur.knot_vector()?;

    // Check parameters.
    if ur <= ul {
        return Err(SolidError::nurbs(OP, NurbsFailure::Input));
    }

    // Find knot spans and set new indexes (exact checks, no tolerances).
    let (spl, mll) = knt.find_span_and_mult(pu, ul, Side::Left)?;
    let (spr, mlr) = knt.find_span_and_mult(pu, ur, Side::Left)?;
    let (spl, mll) = (sx(spl, OP)?, sx(mll, OP)?);
    let (mut spr, mut mlr) = (sx(spr, OP)?, sx(mlr, OP)?);

    let is = spl - p;
    if ur == get(up, m - p, OP)? {
        spr = m;
        mlr = p + 1;
    }
    let ie = spr - mlr;

    let n = ie - is;
    let mq = spr - spl - mlr + 2 * p + 1;

    // Degenerate trim interval: no control points.
    if n < 0 {
        return Err(degenerate(OP));
    }

    let mut cur_q = allocate_nurb_curve(ux(n, OP)?, pu, ux(mq, OP)?)?;
    let qw = cur_q.cpts_mut();

    // Copy control point values that cover the span interval.
    for i in is..=ie {
        set(qw, i - is, get(pw, i, OP)?, OP)?;
    }

    // Insert the left knot.
    let ll = spl - p;
    for i in 1..=p - mll {
        for j in 0..=p - i - mll {
            let left = get(up, ll + i + j, OP)?;
            let alf = (ul - left) / (get(up, spl + j + 1, OP)? - left);
            let v = CPoint::affine2(alf, get(qw, j + 1, OP)?, get(qw, j, OP)?);
            set(qw, j, v, OP)?;
        }
    }

    // Insert the right knot.
    let lr = spr - p;
    let lk = n - p + mlr;
    for i in 1..=p - mlr {
        let mut j = p - i - mlr;
        while j >= 0 {
            let k = lk + i + j;
            let mut left = get(up, lr + i + j, OP)?;
            if left < ul {
                left = ul;
            }
            let alf = (ur - left) / (get(up, spr + j + 1, OP)? - left);
            let v = CPoint::affine2(alf, get(qw, k, OP)?, get(qw, k - 1, OP)?);
            set(qw, k, v, OP)?;
            j -= 1;
        }
    }

    // Load the knot vector.
    let uq = cur_q.knots_mut();
    let mut j: isize = -1;
    for _ in 0..=p {
        j += 1;
        set(uq, j, ul, OP)?;
    }
    for i in spl + 1..=spr - mlr {
        j += 1;
        set(uq, j, get(up, i, OP)?, OP)?;
    }
    for _ in 0..=p {
        j += 1;
        set(uq, j, ur, OP)?;
    }
    Ok(cur_q)
}

/// The control point a curve gets at `u` when `u` is inserted up to the degree (not
/// upstream): de Boor's triangle on the curve's own control points, in the arithmetic of
/// [`crv_split`] and of the left knot of [`crv_trim`] (and of `N_SrfExtractIsoCrv`, which
/// runs it on each row of a net). The domain ends give the end control points and a knot
/// of multiplicity at least the degree the control point already there.
///
/// [`crv_trim`]'s right end is not this point where its two insertions share control
/// points: it combines points the left insertion already rounded, which lands it an ulp
/// or two from here.
///
/// # Errors
///
/// [`NurbsFailure::Parameter`] for `u` outside the domain; those of
/// [`KnotVector::find_span_and_mult`](crate::nurbs::knots::KnotVector::find_span_and_mult).
pub fn crv_point_by_insertion(cur: &Curve, u: f64) -> Result<CPoint> {
    const OP: &str = OP_POINT_INS;
    let pu = cur.degree();
    let p = sx(pu, OP)?;
    let n = sx(cur.n(), OP)?;
    let m = sx(cur.m(), OP)?;
    let pw = cur.cpts();
    let uk = cur.knots();
    if u < get(uk, p, OP)? || u > get(uk, m - p, OP)? {
        return Err(SolidError::nurbs(OP, NurbsFailure::Parameter));
    }
    if u == get(uk, p, OP)? {
        return get(pw, 0, OP);
    }
    if u == get(uk, m - p, OP)? {
        return get(pw, n, OP);
    }
    let (spn, mlt) = cur.knot_vector()?.find_span_and_mult(pu, u, Side::Left)?;
    let (spn, mlt) = (sx(spn, OP)?, sx(mlt, OP)?);
    if mlt >= p {
        return get(pw, spn - mlt, OP);
    }
    let base = spn - p;
    let mut rw = Vec::new();
    for i in 0..=p - mlt {
        rw.push(get(pw, base + i, OP)?);
    }
    for i in 1..=p - mlt {
        for j in 0..=p - i - mlt {
            let left = get(uk, base + i + j, OP)?;
            let alf = (u - left) / (get(uk, spn + j + 1, OP)? - left);
            let v = CPoint::affine2(alf, get(&rw, j + 1, OP)?, get(&rw, j, OP)?);
            set(&mut rw, j, v, OP)?;
        }
    }
    get(&rw, 0, OP)
}

/// The Euclidean images of control points `k..=l` (`sm_CrvGetEPolygon`).
///
/// Errors with [`NurbsFailure::Index`] when `k > l` or `l > n`.
pub fn crv_get_epolygon(cur: &Curve, k: usize, l: usize) -> Result<Vec<Vec3>> {
    cur.epolygon(k, l)
}

// ---- basis functions and evaluation -------------------------------------------------

/// Non-vanishing basis functions and derivatives at a parameter, as returned by
/// [`basis_derivs`] and [`crv_rational_basis_derivs`].
#[derive(Debug, Clone, PartialEq)]
pub struct BasisDerivs {
    /// Knot span index: `values[k][j]` belongs to control point `span - p + j`.
    pub span: usize,
    /// `values[k][j]`: `k`-th derivative of basis function `span - p + j`,
    /// `k = 0..=der`, `j = 0..=p`.
    pub values: Vec<Vec<f64>>,
}

/// Fills the `der + 1` rows of `nd` (at least `p + 1` columns each) with the
/// non-vanishing basis functions and derivatives at `u` and returns the span
/// (`sm_BasisDerivs`).
///
/// `N` is the scratch width (`GW_MAX_DEGREE` upstream): [`MAX_DEGREE`], or
/// [`SMALL_DEGREE`] for degrees below it. Only rows `s1`, `s2` (0 and 1) of
/// upstream's `a[GW_MAX_DEGREE][GW_MAX_DEGREE]` are ever used, so `a` has two rows.
#[allow(clippy::range_plus_one)] // exclusive ranges: `RangeInclusive` is measurably slower here
fn basis_derivs_into<const N: usize>(
    knt: &KnotVector<'_>,
    pu: usize,
    u: f64,
    side: Side,
    der: usize,
    nd: &mut [[f64; N]],
) -> Result<usize> {
    const OP: &str = OP_BDERIVS;
    check_degree(pu, OP)?;
    if pu >= N {
        return Err(oob(OP));
    }
    let knot_tol = EFF_ZERO_SQ;
    let p = sx(pu, OP)?;
    let der = sx(der, OP)?;
    let uk = knt.knots();

    let mut left = [0.0_f64; N];
    let mut right = [0.0_f64; N];
    let mut ndu = [[0.0_f64; N]; N];
    let mut a = [[0.0_f64; N]; 2];

    // Find the knot span u is in.
    let i = sx(knt.find_span(pu, u, side)?, OP)?;
    let spn = ux(i, OP)?;

    // Get maximum derivative index and set zero derivatives.
    let mder = p.min(der);
    for k in p + 1..der + 1 {
        for j in 0..p + 1 {
            set2(nd, k, j, 0.0, OP)?;
        }
    }

    // Compute the basis functions.
    set2(&mut ndu, 0, 0, 1.0, OP)?;
    for j in 1..p + 1 {
        set(&mut left, j, u - get(uk, i + 1 - j, OP)?, OP)?;
        set(&mut right, j, get(uk, i + j, OP)? - u, OP)?;
        let mut saved = 0.0;
        for r in 0..j {
            let rr = get(&right, r + 1, OP)?;
            let ll = get(&left, j - r, OP)?;
            let den = rr + ll;
            set2(&mut ndu, j, r, den, OP)?;

            // The denominator is the sum of the two numerators, so only an exactly
            // (near) zero delta can fail.
            if den.abs() <= knot_tol {
                return Err(degenerate(OP));
            }
            let prev = get2(&ndu, r, j - 1, OP)?;
            set2(&mut ndu, r, j, saved + prev * (rr / den), OP)?;
            saved = prev * (ll / den);
        }
        set2(&mut ndu, j, j, saved, OP)?;
    }

    // Load the basis functions.
    for j in 0..p + 1 {
        set2(nd, 0, j, get2(&ndu, j, p, OP)?, OP)?;
    }

    // Compute derivatives.
    for r in 0..p + 1 {
        let mut s1: isize = 0;
        let mut s2: isize = 1;
        set2(&mut a, 0, 0, 1.0, OP)?;
        for k in 1..mder + 1 {
            let mut d = 0.0;
            let rk = r - k;
            let pk = p - k;
            if r >= k {
                let den = get2(&ndu, pk + 1, rk, OP)?;
                if den.abs() <= knot_tol {
                    return Err(degenerate(OP));
                }
                let v = get2(&a, s1, 0, OP)? / den;
                set2(&mut a, s2, 0, v, OP)?;
                d = v * get2(&ndu, rk, pk, OP)?;
            }
            let j1 = if rk >= -1 { 1 } else { -rk };
            let j2 = if r - 1 <= pk { k - 1 } else { p - r };
            for j in j1..j2 + 1 {
                let den = get2(&ndu, pk + 1, rk + j, OP)?;
                if den.abs() <= knot_tol {
                    return Err(degenerate(OP));
                }
                let v = (get2(&a, s1, j, OP)? - get2(&a, s1, j - 1, OP)?) / den;
                set2(&mut a, s2, j, v, OP)?;
                d += v * get2(&ndu, rk + j, pk, OP)?;
            }
            if r <= pk {
                let den = get2(&ndu, pk + 1, r, OP)?;
                if den.abs() <= knot_tol {
                    return Err(degenerate(OP));
                }
                let v = -get2(&a, s1, k - 1, OP)? / den;
                set2(&mut a, s2, k, v, OP)?;
                d += v * get2(&ndu, r, pk, OP)?;
            }
            set2(nd, k, r, d, OP)?;
            core::mem::swap(&mut s1, &mut s2);
        }
    }

    // Multiply through by the correct factors.
    let mut r = p;
    for k in 1..mder + 1 {
        for j in 0..p + 1 {
            let v = get2(nd, k, j, OP)? * r as f64;
            set2(nd, k, j, v, OP)?;
        }
        r *= p - k;
    }
    Ok(spn)
}

/// Rows `0..=der` of `nd`, `p + 1` values each.
fn rows(nd: &[[f64; MAX_DEGREE]], der: usize, p: usize, op: &'static str) -> Result<Vec<Vec<f64>>> {
    nd.get(..=der)
        .ok_or_else(|| oob(op))?
        .iter()
        .map(|row| row.get(..=p).map(<[f64]>::to_vec).ok_or_else(|| oob(op)))
        .collect()
}

/// All non-vanishing basis functions of degree `p` and their derivatives up to `der`
/// at `u` (`sm_BasisDerivs`, algorithm A2.3). Derivatives above the degree are zero.
///
/// Errors with [`SolidError::Degenerate`] when a knot difference is within
/// `SM_EFF_ZERO_SQ` of zero, and with `InvalidInput` for `p >= MAX_DEGREE` or where
/// upstream would index out of bounds.
pub fn basis_derivs(
    knt: &KnotVector<'_>,
    p: usize,
    u: f64,
    side: Side,
    der: usize,
) -> Result<BasisDerivs> {
    let mut nd = filled(der.saturating_add(1), [0.0_f64; MAX_DEGREE], OP_BDERIVS)?;
    let span = basis_derivs_into(knt, p, u, side, der, &mut nd)?;
    Ok(BasisDerivs {
        span,
        values: rows(&nd, der, p, OP_BDERIVS)?,
    })
}

/// Rational basis derivatives into `rd` (rows `0..=der`, already sized); `N` as in
/// [`basis_derivs_into`].
fn rational_basis_derivs_into<const N: usize>(
    cur: &Curve,
    u: f64,
    side: Side,
    der: usize,
    rd: &mut [[f64; N]],
) -> Result<usize> {
    const OP: &str = OP_RBDERIVS;
    let pw = cur.cpts();
    let pu = cur.degree();
    let p = sx(pu, OP)?;
    let knt = cur.knot_vector()?;
    // `der + 1` rows: on the stack for the usual `der <= MAX_DERIV`.
    let mut nd_stack = [[0.0_f64; N]; MAX_DERIV + 1];
    let mut nd_heap: Vec<[f64; N]>;
    let nd: &mut [[f64; N]] = if let Some(rows) = nd_stack.get_mut(..=der) {
        rows
    } else {
        nd_heap = filled(der.saturating_add(1), [0.0_f64; N], OP)?;
        &mut nd_heap
    };
    let mut d = [0.0_f64; MAX_DEGREE];

    // Get derivatives of all basis functions.
    let nsp = sx(basis_derivs_into(&knt, pu, u, side, der, nd)?, OP)?;
    let der_u = der;
    let der = sx(der, OP)?;

    // Get derivatives of the denominator.
    for k in 0..=der {
        set(&mut d, k, 0.0, OP)?;
        for j in nsp - p..=nsp {
            let w = get(pw, j, OP)?.w;
            let v = get(&d, k, OP)? + w * get2(nd, k, j - nsp + p, OP)?;
            set(&mut d, k, v, OP)?;
        }
    }

    // Compute derivatives of rational basis function. Rows up to `KNOT_MAX_DEGREE`
    // come from the constant table (no allocation); larger `der` builds them as before.
    let tri = if der_u > KNOT_MAX_DEGREE {
        Some(pascal_triangle(der_u)?)
    } else {
        None
    };
    let tri_at = |k: isize, j: isize| -> Result<f64> {
        let (k, j) = (ux(k, OP)?, ux(j, OP)?);
        match &tri {
            Some(t) => t
                .get(k)
                .and_then(|row| row.get(j))
                .map(|&b| b as f64)
                .ok_or_else(|| oob(OP)),
            None => pascal_entry(k, j).ok_or_else(|| oob(OP)),
        }
    };
    for i in 0..=p {
        let w = get(pw, nsp - p + i, OP)?.w;
        for k in 0..=der {
            let mut v = w * get2(nd, k, i, OP)?;
            for j in 1..=k {
                let t = tri_at(k, j)?;
                v -= t * get(&d, j, OP)? * get2(rd, k - j, i, OP)?;
            }
            set2(rd, k, i, v / get(&d, 0, OP)?, OP)?;
        }
    }
    ux(nsp, OP)
}

/// The non-vanishing rational basis functions `R[k][j]` of a curve and their
/// derivatives up to `der` at `u` (`sm_CrvRationalBasisDerivs`).
///
/// Errors with the errors of [`basis_derivs`].
pub fn crv_rational_basis_derivs(
    cur: &Curve,
    u: f64,
    side: Side,
    der: usize,
) -> Result<BasisDerivs> {
    let mut rd = filled(der.saturating_add(1), [0.0_f64; MAX_DEGREE], OP_RBDERIVS)?;
    let span = rational_basis_derivs_into(cur, u, side, der, &mut rd)?;
    Ok(BasisDerivs {
        span,
        values: rows(&rd, der, cur.degree(), OP_RBDERIVS)?,
    })
}

/// The point and derivatives `C^(k)(u)`, `k = 0..=der`, of a curve
/// (`sm_CrvDerivs`): the (rational) basis derivatives times the Euclidean control
/// points.
///
/// Errors with [`NurbsFailure::DerivativeOrder`] when `der > MAX_DERIV`, with the errors of
/// [`basis_derivs`] and with [`NurbsFailure::Index`] when the span's control points are
/// missing.
pub fn crv_derivs(cur: &Curve, u: f64, side: Side, der: usize) -> Result<Vec<Vec3>> {
    if der > MAX_DERIV {
        return Err(SolidError::nurbs(
            OP_CDERIVS,
            NurbsFailure::DerivativeOrder {
                given: der,
                max: MAX_DERIV,
            },
        ));
    }
    let mut cd = vec![Vec3::ZERO; der + 1];
    crv_derivs_into(cur, u, side, &mut cd)?;
    Ok(cd)
}

/// [`crv_derivs`] into the caller's slice: `out[k] = C^(k)(u)` for `k < out.len()`
/// (`der = out.len() - 1`), without a heap allocation.
///
/// Errors as [`crv_derivs`]; an empty `out` is [`NurbsFailure::NoDerivativeRows`].
pub fn crv_derivs_into(cur: &Curve, u: f64, side: Side, out: &mut [Vec3]) -> Result<()> {
    const OP: &str = OP_CDERIVS;
    let der = match out.len().checked_sub(1) {
        Some(der) if der <= MAX_DERIV => der,
        Some(der) => {
            return Err(SolidError::nurbs(
                OP,
                NurbsFailure::DerivativeOrder {
                    given: der,
                    max: MAX_DERIV,
                },
            ))
        }
        None => return Err(SolidError::nurbs(OP, NurbsFailure::NoDerivativeRows)),
    };
    if cur.degree() < SMALL_DEGREE {
        crv_derivs_n::<SMALL_DEGREE>(cur, u, side, der, out)
    } else {
        crv_derivs_n::<MAX_DEGREE>(cur, u, side, der, out)
    }
}

/// [`crv_derivs_into`] with scratch width `N` (see [`basis_derivs_into`]);
/// `der <= MAX_DERIV`, `out.len() == der + 1`.
fn crv_derivs_n<const N: usize>(
    cur: &Curve,
    u: f64,
    side: Side,
    der: usize,
    out: &mut [Vec3],
) -> Result<()> {
    const OP: &str = OP_CDERIVS;
    let pu = cur.degree();
    let mut bd = [[0.0_f64; N]; MAX_DERIV + 1];
    let rows_bd = bd.get_mut(..=der).ok_or_else(|| oob(OP))?;

    // Compute basis function derivatives.
    let spn = if cur.is_rational() {
        rational_basis_derivs_into(cur, u, side, der, rows_bd)?
    } else {
        basis_derivs_into(&cur.knot_vector()?, pu, u, side, der, rows_bd)?
    };

    let k0 = spn
        .checked_sub(pu)
        .ok_or_else(|| SolidError::nurbs(OP, NurbsFailure::Index))?;
    // `crv_get_epolygon` into a stack array (`pu < N`, so `pu + 1` points fit).
    let mut pts = [Vec3::ZERO; N];
    let mut npts = 0;
    for (slot, q) in pts.iter_mut().zip(cur.epolygon_iter(k0, spn)?) {
        *slot = q;
        npts += 1;
    }
    let pts = pts.get(..npts).ok_or_else(|| oob(OP))?;

    // C^(k) = Sum_i(BasisVal[k][i] * P[i]).
    for (row, slot) in bd.get(..=der).ok_or_else(|| oob(OP))?.iter().zip(out) {
        let mut c = Vec3::new(0.0, 0.0, 0.0);
        for (i, q) in pts.iter().enumerate().take(pu + 1) {
            let b = row.get(i).copied().ok_or_else(|| oob(OP))?;
            c.x += b * q.x;
            c.y += b * q.y;
            c.z += b * q.z;
        }
        *slot = c;
    }
    Ok(())
}

/// All non-vanishing basis functions of degree `p` at `u` (`sm_BasisEval`):
/// `values[j]` belongs to control point `span - p + j`.
///
/// Errors with [`SolidError::Unsupported`] at `u == U[p]` and `u == U[m-p]`
/// (upstream fills `N` with `[1, 0, .., 0]` / `[0, .., 0, 1]` there but returns its
/// error flag) and with [`SolidError::Degenerate`] when a knot difference is below
/// `SM_EFF_ZERO_SQ`.
pub fn basis_eval(knt: &KnotVector<'_>, p: usize, u: f64, side: Side) -> Result<Basis> {
    check_degree(p, OP_BEVAL)?;
    let mut n = vec![0.0_f64; p + 1];
    let span = basis_eval_into(knt, p, u, side, &mut n)?;
    Ok(Basis { span, values: n })
}

/// [`basis_eval`] into the caller's buffer `n` (at least `p + 1` long; the evaluation
/// hot paths pass a stack array of [`MAX_DEGREE`]): fills `n[..=p]` and returns the
/// knot span. The same operations in the same order, so the values are bit-identical.
///
/// # Errors
///
/// Those of [`basis_eval`]; an index error when `n` is shorter than `p + 1`.
#[allow(clippy::range_plus_one)] // exclusive ranges: `RangeInclusive` is measurably slower here
pub fn basis_eval_into(
    knt: &KnotVector<'_>,
    p: usize,
    u: f64,
    side: Side,
    n: &mut [f64],
) -> Result<usize> {
    const OP: &str = OP_BEVAL;
    check_degree(p, OP)?;
    let knot_tol = EFF_ZERO_SQ;
    let uk = knt.knots();
    let pi = sx(p, OP)?;
    let m = sx(knt.last_index(), OP)?;

    // Special cases for end values: upstream fills N there but returns its error flag
    // (initialised to NL_YES for early exits).
    if u == get(uk, pi, OP)? || u == get(uk, m - pi, OP)? {
        return Err(at_domain_end(OP));
    }

    // Find the knot span u is in.
    let span = knt.find_span(p, u, side)?;
    let i = sx(span, OP)?;

    // Compute the non-vanishing B-splines.
    let mut left = [0.0_f64; MAX_DEGREE];
    let mut right = [0.0_f64; MAX_DEGREE];
    set(n, 0, 1.0, OP)?;
    for k in 1..pi + 1 {
        set(&mut left, k, u - get(uk, i + 1 - k, OP)?, OP)?;
        set(&mut right, k, get(uk, i + k, OP)? - u, OP)?;
        let mut saved = 0.0;
        for l in 0..k {
            let rr = get(&right, l + 1, OP)?;
            let ll = get(&left, k - l, OP)?;
            let delta = rr + ll;
            if delta < knot_tol {
                return Err(degenerate(OP));
            }
            let temp = get(n, l, OP)?;
            set(n, l, saved + temp * (rr / delta), OP)?;
            saved = temp * (ll / delta);
        }
        set(n, k, saved, OP)?;
    }
    Ok(span)
}

/// `TO_EUCLID`: homogeneous to Euclidean by dividing by `w` (no reciprocal, unlike
/// [`CPoint::to_euclid`]); a missing `z` becomes `0`.
#[must_use]
pub(crate) fn to_euclid(cw: CPoint) -> Vec3 {
    if cw.w != NOW {
        let z = if cw.z != NOZ { cw.z / cw.w } else { 0.0 };
        Vec3::new(cw.x / cw.w, cw.y / cw.w, z)
    } else {
        let z = if cw.z != NOZ { cw.z } else { 0.0 };
        Vec3::new(cw.x, cw.y, z)
    }
}

/// The point at `u` of a curve (`sm_CrvEval`): `Sum_i(N[i] * Pw[i])` mapped to
/// Euclidean space (a missing `z` becomes `0`).
///
/// Errors with the errors of [`basis_eval`] (so at the domain ends, as upstream,
/// whose caller evaluates the end control points itself there).
pub fn crv_eval(cur: &Curve, u: f64, side: Side) -> Result<Vec3> {
    const OP: &str = OP_CEVAL;
    let pw = cur.cpts();
    let p = cur.degree();
    let knt = cur.knot_vector()?;

    // Non-zero basis values of the span containing u (into a stack array: `p` is
    // below MAX_DEGREE, which basis_eval_into checks first).
    let mut values = [0.0_f64; MAX_DEGREE];
    let span = basis_eval_into(&knt, p, u, side, &mut values)?;
    let values = values.get(..=p).ok_or_else(|| oob(OP))?;

    // Compute the point on the curve.
    let mut cw = CPoint::new(0.0, 0.0, 0.0, 0.0);
    // Upstream reads Pw[spn - p + i] unchecked; a span below p (a NaN u on a curve
    // with fewer than p + 1 control points) reads before Pw (UB-288): SM_ERR instead.
    let short = || {
        SolidError::b_spline(
            OP,
            BSplineFailure::ControlPointsShort {
                span,
                degree: p,
                count: pw.len(),
            },
        )
    };
    let spn_p = span.checked_sub(p).ok_or_else(short)?;
    for (i, &alpha) in values.iter().enumerate().take(p + 1) {
        let aw = pw.get(spn_p + i).copied().ok_or_else(short)?;
        // MAC_A_updcpt: skip zero weights, add without multiplying for one.
        if alpha == 1.0 {
            cw.x += aw.x;
            cw.y += aw.y;
            if aw.z != NOZ {
                cw.z += aw.z;
            } else {
                cw.z = NOZ;
            }
            if aw.w != NOW {
                cw.w += aw.w;
            } else {
                cw.w = NOW;
            }
        } else if alpha != 0.0 {
            cw.x += alpha * aw.x;
            cw.y += alpha * aw.y;
            if aw.z != NOZ {
                cw.z += alpha * aw.z;
            } else {
                cw.z = NOZ;
            }
            if aw.w != NOW {
                cw.w += alpha * aw.w;
            } else {
                cw.w = NOW;
            }
        }
    }

    Ok(to_euclid(cw))
}

// ---- knot removal -------------------------------------------------------------------

/// [`crv_remove_knot_max_err`] on raw arrays (control points `pw`, knots `u`).
fn remove_knot_max_err(pw: &[CPoint], p: isize, u: &[f64], r: isize, s: isize) -> Result<f64> {
    const OP: &str = OP_MAXERR;
    let mut rw = [CPoint::default(); MAX_DEGREE * 2];

    // Compute removal error.
    let mut i = r - p;
    let mut j = r - s;
    let mut ii: isize = 1;
    let mut jj = p - s + 1;

    set(&mut rw, 0, get(pw, r - p - 1, OP)?, OP)?;
    set(&mut rw, p - s + 2, get(pw, r - s + 1, OP)?, OP)?;

    // Get new control points for one removal step.
    while j - i > 0 {
        let ui = get(u, i, OP)?;
        let ur = get(u, r, OP)?;
        let alf = (get(u, i + p + 1, OP)? - ui) / (ur - ui);
        let oma = 1.0 - alf;
        let uj1 = get(u, j + p + 1, OP)?;
        let bet = (uj1 - get(u, j, OP)?) / (uj1 - ur);
        let omb = 1.0 - bet;
        let v = CPoint::combine2(alf, get(pw, i, OP)?, oma, get(&rw, ii - 1, OP)?);
        set(&mut rw, ii, v, OP)?;
        let v = CPoint::combine2(bet, get(pw, j, OP)?, omb, get(&rw, jj + 1, OP)?);
        set(&mut rw, jj, v, OP)?;
        i += 1;
        j -= 1;
        ii += 1;
        jj -= 1;
    }

    // Compute error bound.
    if j - i < 0 {
        Ok(dist_cpt_cpt_homo(
            get(&rw, ii - 1, OP)?,
            get(&rw, jj + 1, OP)?,
        ))
    } else {
        let ui = get(u, i, OP)?;
        let alf = (get(u, r, OP)? - ui) / (get(u, i + p + 1, OP)? - ui);
        let oma = 1.0 - alf;
        let a = CPoint::combine2(alf, get(&rw, jj + 1, OP)?, oma, get(&rw, ii - 1, OP)?);
        Ok(dist_cpt_cpt_homo(get(pw, i, OP)?, a))
    }
}

/// The error bound of removing knot `U[r]` (multiplicity `s`, `U[r] != U[r+1]`,
/// interior) once (`sm_CrvRemoveKnotMaxErr`). Upstream does not check `r` and `s`.
///
/// Errors with `InvalidInput` where upstream would index out of bounds.
pub fn crv_remove_knot_max_err(cur: &Curve, r: usize, s: usize) -> Result<f64> {
    const OP: &str = OP_MAXERR;
    let p = cur.degree();
    check_degree(p, OP)?;
    remove_knot_max_err(cur.cpts(), sx(p, OP)?, cur.knots(), sx(r, OP)?, sx(s, OP)?)
}

/// Removes, in place, every interior knot of a curve whose removal keeps the curve
/// within `tol` (`sm_CrvRemoveKnots`, curve in = curve out). For rational curves the
/// tolerance is scaled by `wmin / (1 + pmax)`. The storage is compacted when a knot
/// was removed.
///
/// Returns upstream's error flag, which is set (`true`) only when no knot was removed
/// and the last basis-maximum search failed (upstream then uses fallback bounds).
///
/// Errors with `InvalidInput` (leaving the curve unchanged) where upstream would
/// index out of bounds.
pub fn crv_remove_knots(cur: &mut Curve, tol: f64) -> Result<bool> {
    const OP: &str = OP_REMOVE;
    let pu = cur.degree();
    check_degree(pu, OP)?;
    let p = sx(pu, OP)?;
    let mut n = sx(cur.n(), OP)?;
    let mut m = sx(cur.m(), OP)?;
    let ns = n;
    let mut tol = tol;
    let mut rat = false;

    // Adjust removal tolerance in case of rational curves.
    if cur.is_rational() {
        let mm = cur.min_max_weights_and_pts();
        tol = (tol * mm.wmin) / (1.0 + mm.pmax);
        rat = true;
    }

    let lto = {
        let uk = cur.knots();
        CTO * (get(uk, m, OP)? - get(uk, 0, OP)?).abs()
    };

    // Working copies (the output curve).
    let pw0 = cur.cpts().to_vec();
    let mut qw = pw0.clone();
    let mut uq = cur.knots().to_vec();

    // Local memory.
    let mlen = ux(m + 1, OP)?;
    let mut rw = vec![CPoint::default(); 2 * pu + 1];
    let mut br = vec![BIGD; mlen];
    let mut sr = vec![0_isize; mlen];
    let mut er = vec![0.0_f64; mlen];
    let mut te = vec![0.0_f64; mlen];
    let mut minl = vec![0.0_f64; pu + 1];
    let mut maxl = vec![0.0_f64; pu + 1];
    let mut minr = vec![0.0_f64; pu + 1];
    let mut maxr = vec![0.0_f64; pu + 1];
    let mut max = vec![0.0_f64; pu + 2];
    let mut error = false;

    // Compute knot removal errors for each distinct knot.
    let mut r = p + 1;
    while r <= n {
        let i = r;
        while r <= n && get(&uq, r, OP)? == get(&uq, r + 1, OP)? {
            r += 1;
        }
        set(&mut sr, r, r - i + 1, OP)?;
        if get(&sr, r, OP)? > p {
            return Ok(error);
        }
        let b = remove_knot_max_err(&pw0, p, cur.knots(), r, get(&sr, r, OP)?)?;
        set(&mut br, r, b, OP)?;
        error = false;
        r += 1;
    }

    // Try to remove each knot.
    loop {
        // Find knot with smallest error.
        let mut b = get(&br, p + 1, OP)?;
        let mut s = get(&sr, p + 1, OP)?;
        r = p + 1;
        for i in p + 2..m - p {
            if get(&br, i, OP)? < b {
                b = get(&br, i, OP)?;
                s = get(&sr, i, OP)?;
                r = i;
            }
        }

        // If no more removable knot -> finished.
        if b == BIGD {
            break;
        }

        // Check error of removal.
        let mut rmf = true;
        let k;
        let mut lam = 0.0;
        let mut oml = 0.0;
        if (p + s) % 2 != 0 {
            // Compute maximums of basis functions over each span.
            k = (p + s + 1) / 2;
            let alf = (get(&uq, r, OP)? - get(&uq, r - k, OP)?)
                / (get(&uq, r - k + p + 1, OP)? - get(&uq, r - k, OP)?);
            let bet = (get(&uq, r, OP)? - get(&uq, r - k + 1, OP)?)
                / (get(&uq, r - k + p + 2, OP)? - get(&uq, r - k + 1, OP)?);
            let omb = 1.0 - bet;
            lam = alf / (alf + bet);
            oml = 1.0 - lam;

            let knt = KnotVector::new(&uq, ux(m, OP)?)?;
            // (The flag of this search is overwritten by the next one.)
            if let Some(sm) =
                span_maxima_result(basis_find_all_span_maxima(&knt, ux(r - k, OP)?, pu, lto))?
            {
                copy_into(&mut minl, &sm.min, OP)?;
                copy_into(&mut maxl, &sm.max, OP)?;
            } else {
                minl.fill(0.0);
                maxl.fill(1.0);
            }
            if let Some(sm) = span_maxima_result(basis_find_all_span_maxima(
                &knt,
                ux(r - k + 1, OP)?,
                pu,
                lto,
            ))? {
                copy_into(&mut minr, &sm.min, OP)?;
                copy_into(&mut maxr, &sm.max, OP)?;
                error = false;
            } else {
                error = true;
                minr.fill(0.0);
                maxr.fill(1.0);
            }

            set(&mut max, 0, lam * alf * get(&maxl, 0, OP)?, OP)?;
            for i in 1..=p {
                let v = get(&minl, i, OP)? * (lam * alf);
                set(&mut minl, i, v, OP)?;
                let v = get(&minr, i - 1, OP)? * (oml * omb);
                set(&mut minr, i - 1, v, OP)?;
                let v = get(&maxl, i, OP)? * (lam * alf);
                set(&mut maxl, i, v, OP)?;
                let v = get(&maxr, i - 1, OP)? * (oml * omb);
                set(&mut maxr, i - 1, v, OP)?;

                let d1 = (get(&maxl, i, OP)? - get(&minr, i - 1, OP)?).abs();
                let d2 = (get(&maxr, i - 1, OP)? - get(&minl, i, OP)?).abs();
                set(&mut max, i, if d1 > d2 { d1 } else { d2 }, OP)?;
            }
            set(&mut max, p + 1, oml * omb * get(&maxr, p, OP)?, OP)?;

            // Check the error.
            for i in r - k..=r - k + p + 1 {
                if get(&uq, i, OP)? != get(&uq, i + 1, OP)? {
                    let t = get(&er, i, OP)? + get(&max, i - r + k, OP)? * b;
                    set(&mut te, i, t, OP)?;
                    if t > tol {
                        rmf = false;
                        break;
                    }
                }
            }
        } else {
            // Compute maximum of basis function.
            k = (p + s) / 2;
            let knt = KnotVector::new(&uq, ux(m, OP)?)?;
            if let Some(sm) =
                span_maxima_result(basis_find_all_span_maxima(&knt, ux(r - k, OP)?, pu, lto))?
            {
                copy_into(&mut minl, &sm.min, OP)?;
                copy_into(&mut max, &sm.max, OP)?;
                error = false;
            } else {
                error = true;
                for i in 0..=p {
                    set(&mut max, i, 1.0, OP)?;
                }
            }

            // Check the error.
            for i in r - k..=r - k + p {
                if get(&uq, i, OP)? != get(&uq, i + 1, OP)? {
                    let t = get(&er, i, OP)? + get(&max, i - r + k, OP)? * b;
                    set(&mut te, i, t, OP)?;
                    if t > tol {
                        rmf = false;
                        break;
                    }
                }
            }
        }

        if !rmf {
            // Knot is not removable.
            set(&mut br, r, BIGD, OP)?;
            continue;
        }

        // Error test passed -> update error vector.
        let l = if (p + s) % 2 != 0 {
            r - k + p + 1
        } else {
            r - k + p
        };
        for i in r - k..=l {
            if get(&uq, i, OP)? != get(&uq, i + 1, OP)? {
                set(&mut er, i, get(&te, i, OP)?, OP)?;
            }
        }

        // Remove the knot one time.
        let fout = (2 * r - s - p) / 2;
        let first = r - p;
        let last = r - s;
        let off = first - 1;
        let mut i = first;
        let mut j = last;
        let mut ii: isize = 1;
        let mut jj = last - off;

        set(&mut rw, 0, get(&qw, off, OP)?, OP)?;
        set(&mut rw, last + 1 - off, get(&qw, last + 1, OP)?, OP)?;

        // Get new control points for one removal step.
        while j - i > 0 {
            let ui = get(&uq, i, OP)?;
            let ur = get(&uq, r, OP)?;
            let alf = (get(&uq, i + p + 1, OP)? - ui) / (ur - ui);
            let oma = 1.0 - alf;
            let uj1 = get(&uq, j + p + 1, OP)?;
            let bet = (uj1 - get(&uq, j, OP)?) / (uj1 - ur);
            let omb = 1.0 - bet;
            let v = CPoint::combine2(alf, get(&qw, i, OP)?, oma, get(&rw, ii - 1, OP)?);
            set(&mut rw, ii, v, OP)?;
            let v = CPoint::combine2(bet, get(&qw, j, OP)?, omb, get(&rw, jj + 1, OP)?);
            set(&mut rw, jj, v, OP)?;
            i += 1;
            j -= 1;
            ii += 1;
            jj -= 1;
        }

        // Check for disallowed weights.
        if rat {
            let mut i = first;
            let mut j = last;
            let mut wmin = BIGD;
            let mut wmax = SMAD;
            while j - i > 0 {
                let wi = get(&rw, i - off, OP)?.w;
                let wj = get(&rw, j - off, OP)?.w;
                if wi < wmin {
                    wmin = wi;
                }
                if wj < wmin {
                    wmin = wj;
                }
                if wi > wmax {
                    wmax = wi;
                }
                if wj > wmax {
                    wmax = wj;
                }
                i += 1;
                j -= 1;
            }
            if wmin < WMIN || wmax > WMAX {
                set(&mut br, r, BIGD, OP)?;
                continue;
            }
        }

        // Save new control points.
        if (p + s) % 2 != 0 {
            let v = CPoint::combine2(lam, get(&rw, jj + 1, OP)?, oml, get(&rw, ii - 1, OP)?);
            set(&mut rw, ii - 1, v, OP)?;
        }
        let mut i = first;
        let mut j = last;
        while j - i > 0 {
            set(&mut qw, i, get(&rw, i - off, OP)?, OP)?;
            set(&mut qw, j, get(&rw, j - off, OP)?, OP)?;
            i += 1;
            j -= 1;
        }

        // Shift down some parameters.
        if s == 1 {
            let (a, c) = (get(&er, r - 1, OP)?, get(&er, r, OP)?);
            set(&mut er, r - 1, if a > c { a } else { c }, OP)?;
        }
        if s > 1 {
            let v = get(&sr, r, OP)? - 1;
            set(&mut sr, r - 1, v, OP)?;
        }
        for i in r + 1..=m {
            let v = get(&br, i, OP)?;
            set(&mut br, i - 1, v, OP)?;
            let v = get(&sr, i, OP)?;
            set(&mut sr, i - 1, v, OP)?;
            let v = get(&er, i, OP)?;
            set(&mut er, i - 1, v, OP)?;
        }

        // Shift down knots and control points.
        for i in r + 1..=m {
            let v = get(&uq, i, OP)?;
            set(&mut uq, i - 1, v, OP)?;
        }
        m -= 1;
        for i in fout + 1..=n {
            let v = get(&qw, i, OP)?;
            set(&mut qw, i - 1, v, OP)?;
        }
        n -= 1;

        // If no more internal knots -> finished.
        if n == p {
            break;
        }

        // Update error bounds.
        let k = if r - p > p + 1 { r - p } else { p + 1 };
        let l = if n < r + p - s { n } else { r + p - s };
        for i in k..=l {
            if get(&uq, i, OP)? != get(&uq, i + 1, OP)? {
                let b = remove_knot_max_err(&qw, p, &uq, i, get(&sr, i, OP)?)?;
                set(&mut br, i, b, OP)?;
                error = false;
            }
        }
    }

    // Compact output curve.
    if n < ns {
        qw.truncate(ux(n + 1, OP)?);
        uq.truncate(ux(m + 1, OP)?);
        *cur = Curve::new(qw, pu, uq)?;
        error = false;
    }
    Ok(error)
}

/// `Ok(Some(..))` on success, `Ok(None)` for an upstream error flag (recovered by the
/// caller with fallback bounds), `Err` for a port-only bounds error.
fn span_maxima_result(r: Result<SpanMaxima>) -> Result<Option<SpanMaxima>> {
    match r {
        Ok(sm) => Ok(Some(sm)),
        Err(
            e @ (SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }
            | SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => Err(e),
        Err(_) => Ok(None),
    }
}

/// Copies `src` over the start of `dst`.
fn copy_into(dst: &mut [f64], src: &[f64], op: &'static str) -> Result<()> {
    dst.get_mut(..src.len())
        .ok_or_else(|| oob(op))?
        .copy_from_slice(src);
    Ok(())
}

// ---- basis function maxima ----------------------------------------------------------

/// Index check of the basis-maximum routines: `0 <= i <= m - p - 1`.
fn check_basis_index(m: usize, i: usize, p: usize, op: &'static str) -> Result<()> {
    if m.checked_sub(p + 1).is_none_or(|top| i > top) {
        return Err(SolidError::nurbs(op, NurbsFailure::Index));
    }
    Ok(())
}

/// The minimum and maximum of basis function `N[i, p]` over each of its `p + 1` knot
/// spans and the parameter of its global maximum (`sm_BasisFindAllSpanMaxima`).
///
/// Errors with [`NurbsFailure::Index`] when `i > m - p - 1`, with
/// [`NurbsFailure::NotConverged`] when the global maximum lies in no span of the support,
/// and with the errors of [`basis_find_global_max`] and [`basis_i_eval`].
pub fn basis_find_all_span_maxima(
    knt: &KnotVector<'_>,
    i: usize,
    p: usize,
    tol: f64,
) -> Result<SpanMaxima> {
    const OP: &str = OP_MAXIMA;
    let uk = knt.knots();
    check_basis_index(knt.last_index(), i, p, OP)?;
    let ii = sx(i, OP)?;
    let pi = sx(p, OP)?;
    let mut min = vec![0.0_f64; p + 1];
    let mut max = vec![0.0_f64; p + 1];

    // Consider linear as special case.
    if p == 1 {
        min = vec![0.0, 0.0];
        max = vec![1.0, 1.0];
        let u = get(uk, ii + 1, OP)?;
        return Ok(SpanMaxima { min, max, u });
    }

    // Check if a p-fold inner multiple knot exists.
    let mut s = 1;
    for k in ii + 1..ii + pi {
        if get(uk, k, OP)? == get(uk, k + 1, OP)? {
            s += 1;
        }
    }
    if s == pi {
        max.fill(1.0);
        for k in 1..pi {
            set(&mut min, k, 1.0, OP)?;
        }
        let v0 = if get(uk, ii, OP)? == get(uk, ii + 1, OP)? {
            1.0
        } else {
            0.0
        };
        set(&mut min, 0, v0, OP)?;
        let vp = if get(uk, ii + pi, OP)? == get(uk, ii + pi + 1, OP)? {
            1.0
        } else {
            0.0
        };
        set(&mut min, pi, vp, OP)?;
        let u = get(uk, ii + 1, OP)?;
        return Ok(SpanMaxima { min, max, u });
    }

    // Get global maximum.
    let (nm, u) = basis_find_global_max(knt, i, p, tol)?;

    // Get span index of global maximum.
    let mut spn: isize = -1;
    for k in ii..=ii + pi {
        if u >= get(uk, k, OP)? && u < get(uk, k + 1, OP)? {
            spn = k;
            break;
        }
    }
    if spn == -1 {
        return Err(SolidError::nurbs(OP, NurbsFailure::NotConverged));
    }

    let n_at = |x: f64| basis_i_eval(knt, i, p, x, Side::Left);

    // Compute local extrema.
    for k in 0..spn - ii {
        set(&mut min, k, n_at(get(uk, ii + k, OP)?)?, OP)?;
        set(&mut max, k, n_at(get(uk, ii + k + 1, OP)?)?, OP)?;
    }
    set(&mut max, spn - ii, nm, OP)?;
    let nl = n_at(get(uk, spn, OP)?)?;
    let nr = n_at(get(uk, spn + 1, OP)?)?;
    set(&mut min, spn - ii, if nl < nr { nl } else { nr }, OP)?;
    for k in spn - ii + 1..=pi {
        set(&mut min, k, n_at(get(uk, ii + k + 1, OP)?)?, OP)?;
        set(&mut max, k, n_at(get(uk, ii + k, OP)?)?, OP)?;
    }
    Ok(SpanMaxima { min, max, u })
}

/// Basis function `N[i, p]` at `u` (`sm_BasisIEval`; clamped knot vectors).
///
/// Errors with [`NurbsFailure::Index`] when `i > m - p - 1`.
pub fn basis_i_eval(knt: &KnotVector<'_>, i: usize, p: usize, u: f64, side: Side) -> Result<f64> {
    const OP: &str = OP_IEVAL;
    check_degree(p, OP)?;
    let uk = knt.knots();
    let m = sx(knt.last_index(), OP)?;
    let pi = sx(p, OP)?;
    let n = m - pi - 1;
    let ii = sx(i, OP)?;

    // Check index.
    if ii > n {
        return Err(SolidError::nurbs(OP, NurbsFailure::Index));
    }

    // Special cases for end values, on clamped ends only (see
    // [`crate::nurbs::knots::KnotVector::basis_eval_into`]).
    if u == get(uk, pi, OP)? && get(uk, 0, OP)? == u {
        return Ok(if ii == 0 { 1.0 } else { 0.0 });
    }
    if u == get(uk, m - pi, OP)? && get(uk, m, OP)? == u {
        return Ok(if ii == n { 1.0 } else { 0.0 });
    }

    let mut na = [0.0_f64; MAX_DEGREE];

    // Compute degree zero B-splines.
    match side {
        Side::Left => {
            if u < get(uk, ii, OP)? || u >= get(uk, ii + pi + 1, OP)? {
                return Ok(0.0);
            }
            for j in 0..=pi {
                let v = if u >= get(uk, ii + j, OP)? && u < get(uk, ii + j + 1, OP)? {
                    1.0
                } else {
                    0.0
                };
                set(&mut na, j, v, OP)?;
            }
        }
        Side::Right => {
            if u <= get(uk, ii, OP)? || u > get(uk, ii + pi + 1, OP)? {
                return Ok(0.0);
            }
            for j in 0..=pi {
                let v = if u > get(uk, ii + j, OP)? && u <= get(uk, ii + j + 1, OP)? {
                    1.0
                } else {
                    0.0
                };
                set(&mut na, j, v, OP)?;
            }
        }
    }

    // Compute the i-th B-spline using a triangular array.
    let ui = get(uk, ii, OP)?;
    for k in 1..=pi {
        let mut saved = if get(&na, 0, OP)? == 0.0 {
            0.0
        } else {
            ((u - ui) * get(&na, 0, OP)?) / (get(uk, ii + k, OP)? - ui)
        };
        for j in 0..=pi - k {
            let ur = get(uk, ii + j + k + 1, OP)?;
            let ul = get(uk, ii + j + 1, OP)?;
            if get(&na, j + 1, OP)? == 0.0 {
                set(&mut na, j, saved, OP)?;
                saved = 0.0;
            } else {
                let temp = get(&na, j + 1, OP)? / (ur - ul);
                set(&mut na, j, saved + (ur - u) * temp, OP)?;
                saved = (u - ul) * temp;
            }
        }
    }
    get(&na, 0, OP)
}

/// Basis function `N[i, p]` and its derivatives up to `der` at `u`
/// (`sm_BasisIDerivs`; clamped knot vectors). [`Side::Left`] gives right
/// derivatives at knots, [`Side::Right`] left derivatives.
///
/// Errors with [`NurbsFailure::Index`] when `i > m - p - 1`.
pub fn basis_i_derivs(
    knt: &KnotVector<'_>,
    i: usize,
    p: usize,
    u: f64,
    side: Side,
    der: usize,
) -> Result<Vec<f64>> {
    const OP: &str = OP_IDERIVS;
    const NT: usize = MAX_DEGREE + 1;
    check_degree(p, OP)?;
    let uk = knt.knots();
    let m = sx(knt.last_index(), OP)?;
    let pi = sx(p, OP)?;
    let n = m - pi - 1;
    let ii = sx(i, OP)?;
    let deri = sx(der, OP)?;
    let mut nd_out = filled(der.saturating_add(1), 0.0_f64, OP)?;

    // Check index.
    if ii > n {
        return Err(SolidError::nurbs(OP, NurbsFailure::Index));
    }

    let mut nt = [[0.0_f64; NT]; NT];
    let mut nd = [0.0_f64; NT];

    // Compute the degree zero B-splines.
    let inside_left = |u: f64, j: isize| -> Result<bool> {
        Ok(u >= get(uk, ii + j, OP)? && u < get(uk, ii + j + 1, OP)?)
    };
    let inside_right = |u: f64, j: isize| -> Result<bool> {
        Ok(u > get(uk, ii + j, OP)? && u <= get(uk, ii + j + 1, OP)?)
    };
    match side {
        Side::Left => {
            if u == get(uk, m - pi, OP)? && ii >= n - pi {
                for j in 0..=pi {
                    let v = if inside_right(u, j)? { 1.0 } else { 0.0 };
                    set2(&mut nt, j, 0, v, OP)?;
                }
            } else {
                if u < get(uk, ii, OP)? || u >= get(uk, ii + pi + 1, OP)? {
                    return Ok(nd_out);
                }
                for j in 0..=pi {
                    let v = if inside_left(u, j)? { 1.0 } else { 0.0 };
                    set2(&mut nt, j, 0, v, OP)?;
                }
            }
        }
        Side::Right => {
            if u == get(uk, pi, OP)? && ii <= pi {
                for j in 0..=pi {
                    let v = if inside_left(u, j)? { 1.0 } else { 0.0 };
                    set2(&mut nt, j, 0, v, OP)?;
                }
            } else {
                if u <= get(uk, ii, OP)? || u > get(uk, ii + pi + 1, OP)? {
                    return Ok(nd_out);
                }
                for j in 0..=pi {
                    let v = if inside_right(u, j)? { 1.0 } else { 0.0 };
                    set2(&mut nt, j, 0, v, OP)?;
                }
            }
        }
    }

    // Compute the full triangular array.
    let ui = get(uk, ii, OP)?;
    for k in 1..=pi {
        let mut saved = if get2(&nt, 0, k - 1, OP)? == 0.0 {
            0.0
        } else {
            ((u - ui) * get2(&nt, 0, k - 1, OP)?) / (get(uk, ii + k, OP)? - ui)
        };
        for j in 0..=pi - k {
            let ur = get(uk, ii + j + k + 1, OP)?;
            let ul = get(uk, ii + j + 1, OP)?;
            if get2(&nt, j + 1, k - 1, OP)? == 0.0 {
                set2(&mut nt, j, k, saved, OP)?;
                saved = 0.0;
            } else {
                let temp = get2(&nt, j + 1, k - 1, OP)? / (ur - ul);
                set2(&mut nt, j, k, saved + (ur - u) * temp, OP)?;
                saved = (u - ul) * temp;
            }
        }
    }

    // Compute derivatives.
    set(&mut nd_out, 0, get2(&nt, 0, pi, OP)?, OP)?;
    let mder = pi.min(deri);
    for k in pi + 1..=deri {
        set(&mut nd_out, k, 0.0, OP)?;
    }
    for k in 1..=mder {
        // Load the appropriate column into the derivative array.
        for j in 0..=k {
            set(&mut nd, j, get2(&nt, j, pi - k, OP)?, OP)?;
        }

        // Compute the triangular table of width k.
        for l in 1..=k {
            let mut saved = if get(&nd, 0, OP)? == 0.0 {
                0.0
            } else {
                get(&nd, 0, OP)? / (get(uk, ii + pi - k + l, OP)? - ui)
            };
            let f = (pi - k + l) as f64;
            for j in 0..=k - l {
                let ur = get(uk, pi - k + l + ii + j + 1, OP)?;
                let ul = get(uk, ii + j + 1, OP)?;
                if get(&nd, j + 1, OP)? == 0.0 {
                    set(&mut nd, j, f * saved, OP)?;
                    saved = 0.0;
                } else {
                    let temp = get(&nd, j + 1, OP)? / (ur - ul);
                    set(&mut nd, j, f * (saved - temp), OP)?;
                    saved = temp;
                }
            }
        }
        set(&mut nd_out, k, get(&nd, 0, OP)?, OP)?;
    }
    Ok(nd_out)
}

/// The global maximum of basis function `N[i, p]`: returns `(max, u)`
/// (`sm_BasisFindGlobalMax`). The maximum is bracketed by `10p` steps over the
/// support, then refined by Newton iteration (converged when `|N'| < tol` and
/// `N > tol`) with up to 20 re-brackets. Degree 1 and functions with a `p`-fold inner
/// knot peak at `U[i+1]` with value 1.
///
/// Errors with [`NurbsFailure::Index`] when `i > m - p - 1`, with [`NurbsFailure::Numerical`]
/// when `N'' == 0` in a Newton step, with [`SolidError::NotConverged`] after 20
/// re-brackets, and with `InvalidInput` where upstream would loop forever.
pub fn basis_find_global_max(
    knt: &KnotVector<'_>,
    i: usize,
    p: usize,
    tol: f64,
) -> Result<(f64, f64)> {
    const OP: &str = OP_GMAX;
    let uk = knt.knots();
    check_basis_index(knt.last_index(), i, p, OP)?;
    let ii = sx(i, OP)?;
    let pi = sx(p, OP)?;

    // Consider linear as special case.
    if p == 1 {
        return Ok((1.0, get(uk, ii + 1, OP)?));
    }

    // Check if a p-fold inner multiple knot exists.
    let mut s = 1;
    for k in ii + 1..ii + pi {
        if get(uk, k, OP)? == get(uk, k + 1, OP)? {
            s += 1;
        }
    }
    if s == pi {
        return Ok((1.0, get(uk, ii + 1, OP)?));
    }

    let mut nd = [0.0_f64; 3];
    let derivs = |u: f64, der: usize, nd: &mut [f64; 3]| -> Result<()> {
        let d = basis_i_derivs(knt, i, p, u, Side::Left, der)?;
        for (slot, v) in nd.iter_mut().zip(d) {
            *slot = v;
        }
        Ok(())
    };

    // Get guess parameter.
    let ui = get(uk, ii, OP)?;
    let ue = get(uk, ii + pi + 1, OP)?;
    let nos = p * NOK;
    let mut du = (ue - ui) / nos as f64;
    let mut ur = ui;
    let mut ul = ui;
    while ur < ue {
        ul = ur;
        ur += du;
        if ur > ue {
            ur = ue;
        }
        derivs(ur, 1, &mut nd)?;
        if nd[1] < 0.0 {
            break;
        }
        if ur == ul {
            // The step no longer advances: upstream repeats this iteration forever.
            return Err(SolidError::InvalidInput {
                operation: OP,
                reason: "bracketing step does not advance (upstream loops forever)",
            });
        }
    }

    // Perform Newton iterations till convergence reached.
    let mut conv = false;
    let mut u0 = 0.0;
    let mut it = 0;
    while it < ITL {
        u0 = 0.5 * (ul + ur);

        // Do Newton with guess parameter.
        let mut k = 0;
        while k < ITL {
            derivs(u0, 2, &mut nd)?;
            if nd[1].abs() < tol && nd[0] > tol {
                conv = true;
                break;
            }
            if nd[2] == 0.0 {
                return Err(SolidError::nurbs(OP, NurbsFailure::Numerical));
            }
            u0 -= nd[1] / nd[2];
            if u0 <= ui || u0 >= ue {
                break;
            }
            k += 1;
        }
        if conv {
            break;
        }

        // No convergence -> refine [ul,ur] and get a better guess.
        du = (ur - ul) / NOK as f64;
        ur = ul;
        for _ in 1..=NOK {
            ul = ur;
            ur += du;
            derivs(ur, 1, &mut nd)?;
            if nd[1] < 0.0 {
                break;
            }
        }
        it += 1;
    }

    // If no convergence, quit.
    if it >= ITL {
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: ITL as u32,
        });
    }

    // Convergence reached -> get maximum.
    Ok((nd[0], u0))
}

// ---- degeneracy ---------------------------------------------------------------------

/// `true` when the box of the curve's control polygon is point sized within
/// `max(tol3d, SM_EFF_ZERO * (1 + max |coord|))` (`sm_IsNCrvDegenerate`; upstream
/// default `tol3d = SM_EFF_ZERO`).
pub fn is_ncrv_degenerate(cur: &Curve, tol3d: f64) -> Result<bool> {
    let b = cur.bbox()?;
    let bx = Extent3d::from_bounds(b.xl, b.yb, b.zn, b.xr, b.yt, b.zf);

    // Select a tolerance scaled to the box.
    let scaled_zero = EFF_ZERO * (1.0 + bx.max_dimension());
    let tol = max2(tol3d, scaled_zero);

    // Test the box for point size.
    Ok(bx.is_point_sized(tol))
}

/// The Euclidean point of a control point whose convex-hull property is certain:
/// `None` for a 2D point, a non-finite coordinate, or a rational point whose weight is
/// not finite and positive (a non-positive weight breaks the hull property, and the
/// division would not be a convex combination).
#[must_use]
pub(crate) fn hull_point(cw: CPoint) -> Option<Vec3> {
    if cw.z == NOZ {
        return None;
    }
    let p = if cw.w == NOW {
        Vec3::new(cw.x, cw.y, cw.z)
    } else if cw.w.is_finite() && cw.w > 0.0 {
        Vec3::new(cw.x / cw.w, cw.y / cw.w, cw.z / cw.w)
    } else {
        return None;
    };
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
}

/// The indices `i` of the non-empty knot spans `U[i] < U[i+1]` (`i` in `p..=n`) of a
/// degree `p` curve (or one direction of a surface) with last control index `n`; `None`
/// unless the knots are `n + p + 2` finite, non-decreasing values.
#[must_use]
pub(crate) fn nonempty_spans(knots: &[f64], p: usize, n: usize) -> Option<Vec<usize>> {
    if knots.len() != n.checked_add(p)?.checked_add(2)?
        || knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|w| matches!(w, [a, b] if a > b))
    {
        return None;
    }
    Some(
        (p..=n)
            .filter(|&i| matches!((knots.get(i), knots.get(i + 1)), (Some(a), Some(b)) if a < b))
            .collect(),
    )
}

/// The box of a set of points (`None` when empty).
#[must_use]
pub(crate) fn points_box(points: impl IntoIterator<Item = Vec3>) -> Option<Extent3d> {
    let mut points = points.into_iter();
    let mut bx = Extent3d::from_point(points.next()?);
    for p in points {
        bx.add_point(p);
    }
    Some(bx)
}

/// The Euclidean control points `i-p..=i` of the non-empty knot spans of `cur` that meet
/// `ivl`, each once and each with the error bound of its coordinates (`0` for a
/// polynomial point, `γ_1` of its largest coordinate for a rational point, the division
/// by its weight): the curve over `ivl` lies in their convex hull. The piece of the curve
/// on span `[U[i], U[i+1]]` is a convex combination of control points `i-p..=i`
/// (non-negative weights summing to one, also for a rational curve whose weights are all
/// positive, whose Euclidean points are then the convex-combination vertices).
///
/// `None`, meaning no certified hull, when a weight is not positive and finite, the curve
/// is 2D, a knot is not finite or the knots are not sized for the net, or `ivl` is not a
/// finite interval inside the natural domain `[U[p], U[n+1]]`.
///
/// Not upstream.
#[must_use]
pub(crate) fn crv_hull_points(cur: &Curve, ivl: &Extent1d) -> Option<Vec<(Vec3, f64)>> {
    let (p, n) = (cur.degree(), cur.n());
    let knots = cur.knots();
    let spans = nonempty_spans(knots, p, n)?;
    let (lo, hi) = (ivl.min(), ivl.max());
    if !(lo.is_finite() && hi.is_finite() && lo <= hi)
        || lo < *knots.get(p)?
        || hi > *knots.get(n.checked_add(1)?)?
    {
        return None;
    }
    let mut range: Option<(usize, usize)> = None;
    for i in spans {
        if *knots.get(i)? <= hi && *knots.get(i + 1)? >= lo {
            let first = i.checked_sub(p)?;
            range = Some(range.map_or((first, i), |(a, b)| (a.min(first), b.max(i))));
        }
    }
    let (first, last) = range?;
    cur.cpts()
        .get(first..=last)?
        .iter()
        .map(|&c| {
            let q = hull_point(c)?;
            let e = if c.w == NOW {
                0.0
            } else {
                gamma(1) * q.x.abs().max(q.y.abs()).max(q.z.abs())
            };
            Some((q, e))
        })
        .collect()
}

/// The Euclidean control points of the piece of `cur` over `ivl` alone, each with the
/// error bound of its coordinates ([`CrvPieces::hull_points`], for one piece): `None`,
/// meaning no certified piece, when [`CrvPieces::new`] or that refuses.
///
/// Not upstream.
#[must_use]
pub fn crv_piece_hull_points(cur: &Curve, ivl: &Extent1d) -> Option<Vec<(Vec3, f64)>> {
    CrvPieces::new(cur)?.hull_points(ivl)
}

/// A curve whose pieces are enclosed one after another ([`CrvPieces::hull_points`]): what
/// every piece needs of the whole curve, its checks and its rounding bound, is found once,
/// so a piece costs a search of the knots and the points near it, not a pass over the curve
/// (#27212: a proof that bounds a thousand pieces of a traced curve of thousands of points).
///
/// Not upstream.
#[derive(Clone, Copy)]
pub(crate) struct CrvPieces<'c> {
    cur: &'c Curve,
    /// The natural domain.
    first: f64,
    last: f64,
    /// The error bound of every piece's points: [`piece_slack`] of all of `cur`'s control
    /// points for the two splits (`p` convex-combination steps each), which also covers the
    /// division by the weight.
    slack: f64,
}

impl<'c> CrvPieces<'c> {
    /// `None`, meaning no certified piece, when `cur` is not clamped, under the conditions of
    /// [`crv_hull_points`], or when a knot-span subtraction is not finite.
    pub(crate) fn new(cur: &'c Curve) -> Option<Self> {
        let (p, n) = (cur.degree(), cur.n());
        let knots = cur.knots();
        nonempty_spans(knots, p, n)?;
        let (first, last) = (*knots.get(p)?, *knots.get(n.checked_add(1)?)?);
        if !(last - first).is_finite() || !is_clamped(knots, p) {
            return None;
        }
        let slack = piece_slack(cur.cpts().iter().copied(), p.checked_mul(2)?)?;
        Some(Self {
            cur,
            first,
            last,
            slack,
        })
    }

    /// The Euclidean control points of the piece over `ivl` alone, each with the error bound
    /// of its coordinates: the curve split at `ivl`'s ends (`crv_split`, skipped at an end of
    /// the natural domain), so the first and last points are the piece's end points and the
    /// piece lies in the convex hull of all of them. `None` when `ivl` is not inside the
    /// natural domain or a split fails.
    ///
    /// Only the control points about `ivl` are split ([`Self::about`]): a split reads the
    /// knots and points within the degree of its parameter and copies the others, so the
    /// piece is the whole curve's to the last bit.
    pub(crate) fn hull_points(&self, ivl: &Extent1d) -> Option<Vec<(Vec3, f64)>> {
        let (lo, hi) = (ivl.min(), ivl.max());
        let inside =
            lo.is_finite() && hi.is_finite() && self.first <= lo && lo <= hi && hi <= self.last;
        if !inside {
            return None;
        }
        let mut piece = self.about(lo, hi)?;
        if lo > self.first {
            piece = crv_split(&piece, lo).ok()?.1;
        }
        if hi < self.last {
            piece = crv_split(&piece, hi).ok()?.0;
        }
        if !is_clamped(piece.knots(), piece.degree()) {
            return None;
        }
        piece
            .cpts()
            .iter()
            .map(|&c| Some((hull_point(c)?, self.slack)))
            .collect()
    }

    /// The curve's control points `a..=b` with their knots `a..=b + p + 1`, which hold all
    /// that splits at `lo` and `hi` (inside the natural domain, `lo <= hi`) read.
    ///
    /// With `U[j]` the first knot not below `lo`, the split there reads the control points
    /// from `j - 1 - p` on (those of the span before `lo` and, with `lo` a knot, of the spans
    /// up to it). With `U[e]` the first knot above `hi`, the split there reads them up to
    /// `e - 1`. The part's own domain, `U[a + p] = U[j - 1] < lo` to `U[b + 1] = U[e] > hi`,
    /// holds both parameters inside it, so each split finds the same span and multiplicity
    /// as on the whole curve. At an end of the natural domain the part runs to that end of
    /// the curve, where nothing is split.
    fn about(&self, lo: f64, hi: f64) -> Option<Curve> {
        let (p, n) = (self.cur.degree(), self.cur.n());
        let knots = self.cur.knots();
        let a = if lo > self.first {
            let j = knots.partition_point(|&u| u < lo);
            j.checked_sub(p.checked_add(1)?)?
        } else {
            0
        };
        let b = if hi < self.last {
            knots.partition_point(|&u| u <= hi).checked_sub(1)?
        } else {
            n
        };
        let points = self.cur.cpts().get(a..=b)?.to_vec();
        let knots = knots.get(a..=b.checked_add(p)?.checked_add(1)?)?.to_vec();
        Curve::new(points, p, knots).ok()
    }
}

/// Rounding allowance for pieces made by `levels` convex-combination steps from
/// homogeneous control points. Includes gradual underflow, with every bound rounded
/// outward. A caller must exclude overflow in the split coefficient's knot arithmetic.
///
/// For each homogeneous component, a step's coefficient (two subtractions and a
/// quotient), its complement and the two products and sum contribute at most
/// `16u` times its largest input magnitude. With `N = 16 levels + 2`, their inherited
/// error is bounded by `gamma(N) H + N eta (1 + gamma(N))`, where `H` is the largest
/// component magnitude and `eta = 2^-1074` bounds each absolute underflow rounding.
/// The extra two operations cover the initial Euclidean coordinate bound.
///
/// Let `dx` and `dw` bound the spatial and weight errors, `M` the largest exact
/// Euclidean control coordinate, and `wmin` the smallest positive weight. The
/// computed weight is at least `wmin - dw`, so the Euclidean error before the last
/// division's rounding is at most `(dx + M dw) / (wmin - dw)`. Add that division's
/// `gamma(1) (M + error) + eta`. `None` when the denominator cannot be proved
/// positive, the operation count is too large, or any bound is not finite.
#[must_use]
pub(crate) fn piece_slack(cpts: impl IntoIterator<Item = CPoint>, levels: usize) -> Option<f64> {
    let (mut scale, mut homogeneous, mut wmin, mut wmax) =
        (0.0_f64, 0.0_f64, f64::INFINITY, 0.0_f64);
    for c in cpts {
        let p = hull_point(c)?;
        scale = scale.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
        homogeneous = homogeneous.max(c.x.abs()).max(c.y.abs()).max(c.z.abs());
        let w = if c.w == NOW { 1.0 } else { c.w };
        wmin = wmin.min(w);
        wmax = wmax.max(w);
    }
    let scale = next_up(scale);
    let steps = levels.checked_mul(16)?.checked_add(2)?;
    let relative = next_up(gamma(steps));
    // This also bounds steps below 2^52: its conversion to f64, multiplication by
    // u, and subtraction from one are exact; next_up encloses gamma's division.
    if !(relative > 0.0 && relative < 1.0 && wmin.is_finite()) {
        return None;
    }
    let eta = f64::from_bits(1);
    let absolute = next_up(next_up(steps as f64 * eta) * next_up(1.0 + relative));
    let dx = next_up(next_up(relative * homogeneous) + absolute);
    let dw = next_up(next_up(relative * wmax) + absolute);
    let denominator = next_down(wmin - dw);
    if !denominator.is_finite() || denominator <= 0.0 {
        return None;
    }
    let error = next_up(next_up(dx + next_up(scale * dw)) / denominator);
    let division = next_up(next_up(next_up(gamma(1)) * next_up(scale + error)) + eta);
    let slack = next_up(error + division);
    slack.is_finite().then_some(slack)
}

/// The Euclidean point of a control point for the evaluation bounds below (a missing `z`
/// is `0`, as [`crv_eval`] maps it) and its weight (`1` when non-rational); `None` for a
/// coordinate not finite or a weight not finite and positive.
fn speed_point(cw: CPoint) -> Option<(Vec3, f64)> {
    let z = if cw.z == NOZ { 0.0 } else { cw.z };
    let (p, w) = if cw.w == NOW {
        (Vec3::new(cw.x, cw.y, z), 1.0)
    } else if cw.w.is_finite() && cw.w > 0.0 {
        (Vec3::new(cw.x / cw.w, cw.y / cw.w, z / cw.w), cw.w)
    } else {
        return None;
    };
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some((p, w))
}

/// Whether `cur` is a continuous clamped curve whose point evaluation is the curve: degree
/// at least 1, knots finite and non-decreasing, both ends clamped (the evaluation returns
/// the end control points there) and no interior knot repeated more than `p` times.
fn is_continuous_clamped(cur: &Curve) -> bool {
    let (p, n) = (cur.degree(), cur.n());
    let knots = cur.knots();
    if p == 0 || nonempty_spans(knots, p, n).is_none() || !is_clamped(knots, p) {
        return false;
    }
    let (Some(&first), Some(&last)) = (knots.get(p), n.checked_add(1).and_then(|i| knots.get(i)))
    else {
        return false;
    };
    // a knot equal to the one `p` places on, strictly inside the domain: multiplicity > p
    !knots.iter().enumerate().any(|(i, &a)| {
        i.checked_add(p)
            .and_then(|j| knots.get(j))
            .is_some_and(|&b| a == b && first < a && a < last)
    })
}

/// Not upstream: an upper bound on the speed `|c'(t)|` of the curve for every `t` in
/// `ivl` clamped to the natural domain (where [`crv_eval`]'s callers clamp evaluation,
/// the curve is constant past it), from the control points of the knot spans that meet
/// it. No sampling:
///
/// * polynomial: on span `[U[s], U[s+1]]`, `c' = sum N[j+1, p-1] Q[j]` over `j` in
///   `s-p..s`, `Q[j] = p (P[j+1] - P[j]) / (U[j+p+1] - U[j+1])` (a zero denominator
///   belongs to a zero basis function), and the basis sums to one, so the largest
///   `|Q[j]|` bounds the speed;
/// * rational (weights positive): `c' = sum N'[i] w[i] (P[i] - c) / W` over the span's
///   points, `W >= w_min` (a convex combination of their weights), `|P[i] - c| <= D` (the
///   points' diameter: `c` is in their hull), and `sum |N'[i]| <= 2 p / h` with `h` the
///   shortest non-empty span met (each `N[j, p-1]` that is not zero there has a support
///   holding that span), so `|c'| <= 2 p (w_max / w_min) D / h`.
///
/// Rounding: a difference, a distance (`γ_4`), a product and a quotient give each `|Q|`
/// to within `γ_8` of itself; the diameter's points are each off by `γ_1` of their
/// largest coordinate `M` (the division by the weight), covered by adding `4 γ_2 M`; the
/// result is widened by `1 + γ_8` for the final products.
///
/// `None`, meaning no certified bound, unless `cur` is continuous and clamped (see
/// `is_continuous_clamped`), every point of the spans met is finite with a positive
/// weight, and `ivl` is finite. Parts of `ivl` past the knots, where the clamped curve
/// is evaluated at its end, are bounded by the end's span.
#[must_use]
pub(crate) fn crv_speed_bound(cur: &Curve, ivl: &Extent1d) -> Option<f64> {
    if !is_continuous_clamped(cur) {
        return None;
    }
    let (p, n) = (cur.degree(), cur.n());
    let knots = cur.knots();
    let (first, last) = (*knots.get(p)?, *knots.get(n.checked_add(1)?)?);
    // past the knots a clamped curve is evaluated at its end (constant, speed 0), so
    // each end of `ivl` is clamped into the domain: an interval wholly past one end
    // becomes that end, whose spans' bound covers it
    if !(ivl.min().is_finite() && ivl.max().is_finite()) {
        return None;
    }
    let (lo, hi) = (
        ivl.min().max(first).min(last),
        ivl.max().min(last).max(first),
    );
    if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
        return None;
    }
    let mut range: Option<(usize, usize)> = None;
    let mut shortest = f64::INFINITY;
    for i in nonempty_spans(knots, p, n)? {
        let (a, b) = (*knots.get(i)?, *knots.get(i + 1)?);
        if a <= hi && b >= lo {
            let first_point = i.checked_sub(p)?;
            range = Some(range.map_or((first_point, i), |(f, l)| (f.min(first_point), l.max(i))));
            shortest = shortest.min(b - a);
        }
    }
    let (i0, i1) = range?;
    let points: Vec<(Vec3, f64)> = cur
        .cpts()
        .get(i0..=i1)?
        .iter()
        .map(|&c| speed_point(c))
        .collect::<Option<_>>()?;
    let pf = p as f64;
    let rational = cur.cpts().get(i0..=i1)?.iter().any(|c| c.w != NOW);
    let bound = if rational {
        let (mut w_min, mut w_max, mut size, mut diameter) =
            (f64::INFINITY, 0.0_f64, 0.0_f64, 0.0_f64);
        for (a, wa) in &points {
            w_min = w_min.min(*wa);
            w_max = w_max.max(*wa);
            size = size.max(a.x.abs()).max(a.y.abs()).max(a.z.abs());
            for (b, _) in &points {
                diameter = diameter.max(a.distance(*b));
            }
        }
        2.0 * pf * (w_max / w_min) * (diameter + 4.0 * gamma(2) * size) / shortest
    } else {
        let mut largest = 0.0_f64;
        for (j, pair) in points.windows(2).enumerate() {
            let (Some((a, _)), Some((b, _))) = (pair.first(), pair.last()) else {
                return None;
            };
            let gap = *knots.get(i0 + j + p + 1)? - *knots.get(i0 + j + 1)?;
            if gap > 0.0 {
                largest = largest.max(pf * b.distance(*a) / gap);
            }
        }
        largest
    };
    let bound = bound * (1.0 + gamma(8));
    (bound.is_finite() && bound >= 0.0).then_some(bound)
}

/// Not upstream: an upper bound on the acceleration `|c''(t)|` of the curve for every `t`
/// in `ivl` where `c''` exists, for a curve that is C1 over `ivl`, from the control points
/// of the knot spans that meet it. No sampling. The bound serves second-order distance
/// bounds ([`curves_stay_within`](crate::curve::curve::p8::curves_stay_within)), which
/// need `c'` continuous over `ivl` and `c''` bounded on each span.
///
/// * C1: `ivl` lies inside the knot domain (past it a clamped curve is held at its end,
///   a kink) and no knot strictly inside `ivl` is repeated `p` times or more (a knot of
///   multiplicity `m` leaves the homogeneous curve `C^(p-m)`; the rational curve is a
///   quotient by a positive weight function, so it is C1 wherever the homogeneous one is).
/// * Homogeneous derivatives: with `H = sum N[i,p] h[i]` (here `h[i] = (w[i] (P[i] - c),
///   w[i])` for a fixed point `c`, or the points themselves when polynomial), on span
///   `[U[s], U[s+1]]` `H' = sum N[j+1,p-1] Q1[j]` over `j` in `s-p..s`,
///   `Q1[j] = p (h[j+1] - h[j]) / (U[j+p+1] - U[j+1])`, and `H'' = sum N[j+2,p-2] Q2[j]` over `j` in
///   `s-p..s-1`, `Q2[j] = (p-1) (Q1[j+1] - Q1[j]) / (U[j+p+1] - U[j+2])` (the
///   denominators all cover the span, so are positive). The bases are non-negative and sum
///   to one, so the largest `|Q1|` and `|Q2|` (`P1`, `P2` for the point part, `W1`, `W2`
///   for the weight) bound `|P'|`, `|P''|`, `|w'|`, `|w''|` there.
/// * Polynomial: `c'' = H''`, so `P2` is the bound.
/// * Rational (weights positive): from `P = w (c - c0)` with `P` the point part of `H`
///   and `c0` the fixed point, `P' = w' (c - c0) + w c'` and `P'' = w'' (c - c0) + 2 w' c' + w c''`,
///   so `c' = (P' - w' (c - c0)) / w` and `c'' = (P'' - 2 w' c' - w'' (c - c0)) / w`.
///   With `w >= w_min` (a convex combination of the span's weights) and `|c - c0| <= R`,
///   `R` the largest distance from `c0` to the span's points (`c` is in their hull),
///   `|c'| <= S = (P1 + W1 R) / w_min` and `|c''| <= (P2 + 2 W1 S + W2 R) / w_min`. `c0`
///   is the points' mean, so `R` is about half their spread rather than their distance
///   from the origin.
///
/// Rounding, per coordinate as absolute bounds that are carried along: a homogeneous
/// coordinate `x - c0 w` is within `γ_2 (|x| + |c0| w)` of exact (none for a polynomial,
/// `c0 = 0`); a computed `Q = k (b - a) / g` from inputs off by `e` is within
/// `2 (γ_4 |Q| + 2 k e / g)` of exact (the factor 2 covers the `(1 + γ) / (1 - γ)` of solving for the
/// exact value); a norm of a 3-vector with coordinate errors `e` is within
/// `|v|_computed (1 + γ_4) + 2 e` (`√3 < 2`); a point `x / w - c0` is within `γ_2 (|x / w| + |c0|)`
/// per coordinate. The result is widened by `1 + γ_8` for the final products and
/// quotients.
///
/// `None`, meaning no certified bound, unless `cur` is continuous and clamped (see
/// `is_continuous_clamped`), C1 over `ivl` as above, every point of the spans met is
/// finite with a positive weight, and the numbers stay finite.
#[must_use]
pub(crate) fn crv_accel_bound(cur: &Curve, ivl: &Extent1d) -> Option<f64> {
    if !is_continuous_clamped(cur) {
        return None;
    }
    let (p, n) = (cur.degree(), cur.n());
    let knots = cur.knots();
    let (first, last) = (*knots.get(p)?, *knots.get(n.checked_add(1)?)?);
    let (lo, hi) = (ivl.min(), ivl.max());
    // NaN fails every comparison, so refuses
    if !(first <= lo && lo <= hi && hi <= last) {
        return None;
    }
    // knots are non-decreasing (checked by `is_continuous_clamped`): a knot repeated `p`
    // times or more has an equal knot `p - 1` places on
    if p == 1 {
        if knots.iter().any(|&a| lo < a && a < hi) {
            return None;
        }
    } else if knots.iter().enumerate().any(|(i, &a)| {
        lo < a
            && a < hi
            && i.checked_add(p - 1)
                .and_then(|j| knots.get(j))
                .is_some_and(|&b| b == a)
    }) {
        return None;
    }
    // the spans whose inside meets `ivl`'s (`c''` on a span only touching an end of `ivl`
    // never acts inside it); a single parameter takes the spans holding it
    let mut range: Option<(usize, usize)> = None;
    for i in nonempty_spans(knots, p, n)? {
        let (a, b) = (*knots.get(i)?, *knots.get(i + 1)?);
        let meets = if lo < hi {
            a < hi && b > lo
        } else {
            a <= hi && b >= lo
        };
        if meets {
            let first_point = i.checked_sub(p)?;
            range = Some(range.map_or((first_point, i), |(f, l)| (f.min(first_point), l.max(i))));
        }
    }
    let (i0, i1) = range?;
    let raw = cur.cpts().get(i0..=i1)?;
    let points: Vec<(Vec3, f64)> = raw.iter().map(|&c| speed_point(c)).collect::<Option<_>>()?;
    let rational = raw.iter().any(|c| c.w != NOW);
    let count = points.len() as f64;
    let c0 = if rational {
        points
            .iter()
            .fold(Vec3::new(0.0, 0.0, 0.0), |s, (q, _)| s + *q)
            * (1.0 / count)
    } else {
        Vec3::new(0.0, 0.0, 0.0)
    };
    let size3 = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs());
    // homogeneous points [x - c0 w, y - c0 w, z - c0 w, w] and their coordinate error
    let mut e0 = 0.0_f64;
    let mut homo: Vec<[f64; 4]> = Vec::new();
    for (&c, &(_, w)) in raw.iter().zip(&points) {
        let z = if c.z == NOZ { 0.0 } else { c.z };
        let h = if rational {
            e0 = e0.max(
                gamma(2)
                    * (c.x.abs() + c0.x.abs() * w)
                        .max(c.y.abs() + c0.y.abs() * w)
                        .max(z.abs() + c0.z.abs() * w),
            );
            [c.x - c0.x * w, c.y - c0.y * w, z - c0.z * w, w]
        } else {
            [c.x, c.y, z, 1.0]
        };
        homo.push(h);
    }
    // the smallest nonzero quotient kept: its square is a normal f64, so neither the
    // division nor the length below loses value to underflow (the consumer multiplies
    // the bound by squared parameter steps, which would scale up a value lost there)
    let tiny = 1.0e-150_f64;
    // one derivative level: `k (b[j+1] - b[j]) / (U[j+p+1] - U[j+shift])` for `j` from
    // `i0`, with the largest coordinate error of the outputs
    let level = |b: &[[f64; 4]], e: f64, k: f64, shift: usize| -> Option<(Vec<[f64; 4]>, f64)> {
        let mut out = Vec::new();
        let mut err = 0.0_f64;
        for (j, pair) in b.windows(2).enumerate() {
            let (Some(x), Some(y)) = (pair.first(), pair.last()) else {
                return None;
            };
            let jj = i0.checked_add(j)?;
            let g = *knots.get(jj.checked_add(p)?.checked_add(1)?)?
                - *knots.get(jj.checked_add(shift)?)?;
            // NaN refuses too
            if g.is_nan() || g <= 0.0 {
                return None;
            }
            let q = [
                k * (y[0] - x[0]) / g,
                k * (y[1] - x[1]) / g,
                k * (y[2] - x[2]) / g,
                k * (y[3] - x[3]) / g,
            ];
            // a quotient that lost its value to underflow, or is not finite, refuses
            // (f64::max below would also drop a NaN)
            let lost = |num: f64, quot: f64| num != 0.0 && quot.abs() < tiny;
            let num = [y[0] - x[0], y[1] - x[1], y[2] - x[2], y[3] - x[3]];
            if q.iter().any(|v| !v.is_finite())
                || num.iter().zip(&q).any(|(&n, &v)| lost(n, v))
                || lost(e, k * e / g)
            {
                return None;
            }
            let mag = q.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            err = err.max(2.0 * (gamma(4) * mag + 2.0 * k * e / g));
            out.push(q);
        }
        Some((out, err))
    };
    let pf = p as f64;
    let (q1, e1) = level(&homo, e0, pf, 1)?;
    // `level` refused every nonzero coordinate below `tiny`, so the squares in the
    // length stay normal and keep their relative rounding
    let norms = |q: &[[f64; 4]], e: f64| -> (f64, f64) {
        q.iter().fold((0.0_f64, 0.0_f64), |(pm, wm), v| {
            let [x, y, z, w] = *v;
            let pn = Vec3::new(x, y, z).length() * (1.0 + gamma(4)) + 2.0 * e;
            (pm.max(pn), wm.max(w.abs() + e))
        })
    };
    let (p1, w1) = norms(&q1, e1);
    let (p2, w2) = if p >= 2 {
        let (q2, e2) = level(&q1, e1, pf - 1.0, 2)?;
        norms(&q2, e2)
    } else {
        // degree 1: `H` is affine on each span, and `ivl` holds no knot (multiplicity
        // >= 1 = p), so `H'' = 0` there
        (0.0, 0.0)
    };
    let bound = if rational {
        let (mut w_min, mut reach) = (f64::INFINITY, 0.0_f64);
        for (q, w) in &points {
            w_min = w_min.min(*w);
            let d = *q - c0;
            reach =
                reach.max(d.length() * (1.0 + gamma(4)) + 2.0 * gamma(2) * (size3(*q) + size3(c0)));
        }
        let speed = (p1 + w1 * reach) / w_min;
        (p2 + 2.0 * w1 * speed + w2 * reach) / w_min
    } else {
        p2
    };
    let bound = bound * (1.0 + gamma(8));
    (bound.is_finite() && bound >= 0.0).then_some(bound)
}

/// Not upstream: a bound on the error of each coordinate of the point the evaluation
/// returns at any parameter ([`crv_eval`] inside the domain, an end control point at an
/// end): `16 levels eps M (w_max / w_min)` with `2p + 2` levels, `M`
/// the largest coordinate of all control points (a missing `z` is `0`).
///
/// Derivation: the basis recursion runs `p` levels; each value is `saved + N (r / d)`
/// with `r`, `d = r + l` and the quotient, product and sum each rounded once, all terms
/// non-negative, so a level adds at most `6 eps` relative; the weighted sum of the
/// `p + 1` homogeneous points adds `γ_{p+2}` of `w_max M`, and the division by the
/// computed weight (at least `w_min` up to the same relative error) at most doubles the
/// relative error and multiplies it by `w_max / w_min`. In all at most `2 (7p + 3) eps M
/// w_max / w_min`, within `16 (2p + 2) eps M w_max / w_min`.
///
/// `None` as [`crv_speed_bound`] for a curve that is not continuous and clamped or has
/// a point not finite or a weight not positive.
#[must_use]
pub(crate) fn crv_point_error(cur: &Curve) -> Option<f64> {
    if !is_continuous_clamped(cur) {
        return None;
    }
    let (mut size, mut w_min, mut w_max) = (0.0_f64, f64::INFINITY, 0.0_f64);
    for &c in cur.cpts() {
        let (q, w) = speed_point(c)?;
        size = size.max(q.x.abs()).max(q.y.abs()).max(q.z.abs());
        w_min = w_min.min(w);
        w_max = w_max.max(w);
    }
    let levels = cur.degree().checked_mul(2)?.checked_add(2)?;
    let slack = 16.0 * levels as f64 * f64::EPSILON * size * (w_max / w_min);
    slack.is_finite().then_some(slack)
}

/// Whether the knot vector is clamped (its first and last `p + 1` knots equal), which
/// Bezier extraction assumes.
pub fn is_clamped(knots: &[f64], p: usize) -> bool {
    let k = p.saturating_add(1);
    let ends_equal =
        |s: Option<&[f64]>| s.is_some_and(|s| s.windows(2).all(|w| matches!(w, [a, b] if a == b)));
    ends_equal(knots.get(..k))
        && ends_equal(knots.len().checked_sub(k).and_then(|i| knots.get(i..)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knot_insertion_fixup_would_move(knots: &[f64], t: f64, tol: f64) -> Option<[f64; 2]> {
        knot_insertion_check(knots, tol)(t, &mut || Ok(())).unwrap()
    }

    #[test]
    fn knot_insertion_refuses_nonfinite_proposals() {
        let knots = [0., 0., 0.5, 1., 1.];
        let tol = crate::math::EFF_ZERO_PARAM;
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for (t, tolerance) in [(bad, tol), (0.5 + 1e-9, bad)] {
                assert!(matches!(
                    knot_insertion_check(&knots, tolerance)(t, &mut || Ok(())),
                    Err(SolidError::InvalidInput { .. })
                ));
            }
        }
        assert_eq!(knot_insertion_fixup_would_move(&knots, 0.5, tol), None);
    }

    #[test]
    fn one_short_span_is_repaired_once_for_all_proposals() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let knots = [0., 0., tol / 2., 0.25, 0.5, 0.75, 1., 1.];
        let mut check = knot_insertion_check(&knots, tol);
        let mut passes = 0;
        for t in [0.125, 0.375, 0.625, 0.875] {
            assert_eq!(
                check(t, &mut || {
                    passes += 1;
                    Ok(())
                })
                .unwrap(),
                None
            );
        }
        assert_eq!(passes, 2);
    }

    #[test]
    fn knot_insertion_reuses_both_sides_of_a_spread_pair() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let knots = [0., 0., 0.5 - 1e-9, 0.5, 1., 1.];
        let mut check = knot_insertion_check(&knots, tol);
        let mut passes = 0;
        for t in [0.25, 0.5 + 1.3e-8, 0.5 - 1.4e-8, 0.75] {
            let pair = check(t, &mut || {
                passes += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(pair.is_some(), t != 0.25 && t != 0.75);
            assert!(pair.is_none_or(|p| p.contains(&t)));
        }
        assert_eq!(passes, 2);
    }

    #[test]
    fn knot_insertion_clear_of_an_unsettled_cluster() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let mut knots = vec![0.];
        knots.extend((0..=7).map(|i| f64::from(i) * 0.99 * tol));
        knots.extend([1., 1.]);
        for near in [10. * tol, 1. - 10. * tol] {
            let mut passes = 0;
            let mut check = knot_insertion_check(&knots, tol);
            assert_eq!(
                check(0.5, &mut || {
                    passes += 1;
                    Ok(())
                })
                .unwrap(),
                None
            );
            assert_eq!(passes, knots.len());
            assert!(matches!(
                check(near, &mut || panic!("repair already cached")),
                Err(SolidError::NotConverged { .. })
            ));
            drop(check);
            knots.reverse();
            for u in &mut knots {
                *u = 1. - *u;
            }
        }
    }

    #[test]
    fn clustered_knot_repair_can_stop_inside_a_single_station() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let mut knots: Vec<_> = (0..512).map(|i| f64::from(i) * 0.99 * tol).collect();
        knots.push(1.);
        let mut check = knot_insertion_check(&knots, tol);
        let mut passes = 0;
        let error = check(0.5, &mut || {
            passes += 1;
            if passes == 2 {
                return Err(SolidError::invalid_input("probe", "stop"));
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error, SolidError::invalid_input("probe", "stop"));
        assert_eq!(passes, 2);
    }

    /// #27212: the hull points of a piece, read from the control points about it alone, are
    /// those of the whole curve split at the piece's ends, to the last bit: at degrees 1 to 5,
    /// rational and not, with knots repeated up to the degree and once past it, for pieces
    /// between, at and across knots, at either end of the domain and over all of it. Pieces of
    /// no length and pieces past the domain are refused by both.
    #[test]
    fn a_pieces_hull_is_the_whole_curves_split_at_its_ends() {
        // the whole curve split at the piece's ends, wherever they lie
        fn whole(cur: &Curve, lo: f64, hi: f64) -> Option<Vec<Vec3>> {
            let (first, last) = cur.param_bounds();
            if lo < first || hi > last {
                return None;
            }
            let mut piece = cur.clone();
            if lo > first {
                piece = crv_split(&piece, lo).ok()?.1;
            }
            if hi < last {
                piece = crv_split(&piece, hi).ok()?.0;
            }
            if !is_clamped(piece.knots(), piece.degree()) {
                return None;
            }
            piece.cpts().iter().map(|&c| hull_point(c)).collect()
        }
        let (mut certain, mut refused) = (0, 0);
        for p in 1..=5_usize {
            for rational in [false, true] {
                let mut knots = vec![0.0; p + 1];
                for i in 1..=12_u32 {
                    // multiplicities 1 to p + 1 in turn, uneven spans
                    let m = 1 + (i as usize) % (p + 1);
                    let u = f64::from(i) + 0.1 * f64::from(i * i % 7);
                    knots.extend(std::iter::repeat_n(u, m));
                }
                knots.extend(vec![14.0; p + 1]);
                let points = (0..knots.len() - p - 1)
                    .map(|i| {
                        let i = i as f64;
                        let w = if rational { 1.0 + 0.3 * (i % 3.0) } else { NOW };
                        CPoint::new(i * 1.7, (i * i) % 11.0 - 5.3, 0.3 * (i % 5.0), w)
                    })
                    .collect();
                let cur = Curve::new(points, p, knots.clone()).unwrap();
                let mut at = vec![-0.5, 14.5, 0.05, 13.99];
                at.extend(knots.iter().copied());
                at.extend(knots.windows(2).map(|w| 0.7 * w[0] + 0.3 * w[1]));
                at.sort_by(f64::total_cmp);
                at.dedup();
                let pieces = CrvPieces::new(&cur).unwrap();
                for (i, &lo) in at.iter().enumerate() {
                    for &hi in &at[i..] {
                        let want = whole(&cur, lo, hi);
                        let got = pieces.hull_points(&Extent1d::from_min_max(lo, hi));
                        let got = got.map(|g| g.into_iter().map(|(q, _)| q).collect::<Vec<_>>());
                        assert_eq!(got, want, "degree {p}, [{lo}, {hi}]");
                        if want.is_some() {
                            certain += 1;
                        } else {
                            refused += 1;
                        }
                    }
                }
            }
        }
        assert!(certain > 2000 && refused > 200, "{certain}, {refused}");
    }

    /// #27212: a piece of a curve of many control points is read from those about it: a cubic
    /// of 20000 points gives a piece inside one span its 4 points from a part of the curve of
    /// at most 3 p + 2 points, wherever it lies.
    #[test]
    fn a_piece_reads_only_the_points_about_it() {
        let (p, n) = (3_usize, 20_000_u32);
        let mut knots = vec![0.0; p];
        knots.extend((0..=n - 3).map(f64::from));
        knots.extend(vec![f64::from(n - 3); p]);
        let points = (0..n)
            .map(|i| CPoint::new(f64::from(i), f64::from(i % 2), 0.0, NOW))
            .collect();
        let cur = Curve::new(points, p, knots).unwrap();
        let pieces = CrvPieces::new(&cur).unwrap();
        for lo in [0.25, 7.5, 9_999.5, f64::from(n - 4) + 0.25] {
            let part = pieces.about(lo, lo + 0.25).unwrap();
            assert!(part.cpts().len() <= 3 * p + 2, "{}", part.cpts().len());
            let hull = pieces
                .hull_points(&Extent1d::from_min_max(lo, lo + 0.25))
                .unwrap();
            assert_eq!(hull.len(), p + 1);
        }
    }

    /// Knots the constructors' fix-up would move are named, the first pair first: knots closer
    /// than the scaled zero that differ in their bits (merged), distinct knots closer than the
    /// parameter tolerance (spread); knots it keeps, a repeated knot and knots exactly the
    /// tolerance apart, are not.
    #[test]
    fn knots_the_fix_up_would_move_are_named() {
        let tol = crate::math::EFF_ZERO_PARAM;
        assert_eq!(
            knots_fixup_would_move(&[0.0, 0.0, 0.5, 0.5, 1.0, 1.0], tol),
            None
        );
        assert_eq!(
            knots_fixup_would_move(&[0.0, 0.0, 0.5, 0.5 + 2e-8, 1.0, 1.0], tol),
            None
        );
        assert_eq!(
            knots_fixup_would_move(&[0.0, 0.0, 0.5, 0.5 + 1e-9, 1.0, 1.0], tol),
            Some([0.5, 0.5 + 1e-9])
        );
        assert_eq!(
            knots_fixup_would_move(&[0.0, 0.0, 0.5, 0.5 + 1e-14, 1.0, 1.0], tol),
            Some([0.5, 0.5 + 1e-14])
        );
        assert_eq!(
            knots_fixup_would_move(&[-0.0, 0.0, 1.0, 1.0], tol),
            Some([-0.0, 0.0])
        );
        assert_eq!(knots_fixup_would_move(&[], tol), None);
        let bits = |k: &[f64]| k.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        for knots in [
            vec![0.0, 0.0, 0.5, 0.5 + 2e-8, 1.0, 1.0],
            vec![0.0, 0.0, 0.3, 0.3, 0.3, 1.0, 1.0],
        ] {
            let mut fixed = knots.clone();
            fixup_knot_vector(&mut fixed, tol);
            assert_eq!(bits(&fixed), bits(&knots), "{knots:?}");
        }
        let close = vec![0.0, 0.0, 0.5, 0.5 + 1e-9, 1.0, 1.0];
        let mut moved = close.clone();
        fixup_knot_vector(&mut moved, tol);
        assert_ne!(moved, close, "the fix-up spreads knots 1e-9 apart");
    }

    /// An inserted knot is read by the pairs it makes in the pair it splits, whatever
    /// the fix-up does elsewhere. Knots holding 0 and 1e-8, a pair the fix-up spreads: the
    /// knot 2^-27 from 1 - 2^-26 is named (as on knots without that pair), 1 - 2^-26
    /// itself, 2^-26 from both neighbours, is not, nor one inside the spread pair (the
    /// caller's). On knots the fix-up keeps, the pair is the one named on the knots with
    /// the knot inserted.
    #[test]
    fn knot_insertion_reads_only_the_pair_it_splits() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let [near, mid, station] = [25, 26, 27].map(|e| 1.0 - 1.0 / f64::from(1u32 << e));
        let held = [0.0, 0.0, 1e-8, near, mid, 1.0, 1.0];
        assert_eq!(knots_fixup_would_move(&held, tol), Some([0.0, 1e-8]));
        let named = Some([mid, station]);
        assert_eq!(knot_insertion_fixup_would_move(&held, station, tol), named);
        let clean = [0.0, 0.0, 0.5, near, mid, 1.0, 1.0];
        assert_eq!(knot_insertion_fixup_would_move(&clean, station, tol), named);
        let before = [0.0, 0.0, 1e-8, near, 1.0, 1.0];
        assert_eq!(knot_insertion_fixup_would_move(&before, mid, tol), None);
        assert_eq!(
            knot_insertion_fixup_would_move(&held, 5e-9, tol),
            Some([0., 5e-9])
        );
        let kept = [0.0, 0.0, 0.5, 1.0, 1.0];
        for t in [0.25, 0.5, 0.5 + 1e-9, 0.5 - 1e-14, 1.0 - 1e-9] {
            let mut with = kept.to_vec();
            with.push(t);
            with.sort_by(f64::total_cmp);
            let whole = knots_fixup_would_move(&with, tol);
            assert_eq!(knot_insertion_fixup_would_move(&kept, t, tol), whole, "{t}");
        }
        assert_eq!(knot_insertion_fixup_would_move(&kept, -0.5, tol), None);
        assert_eq!(knot_insertion_fixup_would_move(&[], 0.5, tol), None);
    }

    /// A short pair ending at the lower neighbour of 1 - 2^-26, inserted into
    /// [1 - 2^-25, 1]: both of its pairs are 2^-26 long, past `EFF_ZERO_PARAM`. Pair 1e-9
    /// long: the fix-up spreads it, pushing 1 - 2^-25 to within 0.94e-8 of the knot, which
    /// it then spreads too: named. Control: pair 1e-8 long, also spread, pushes it by 1e-9
    /// only and leaves the knot where it is.
    #[test]
    fn knot_insertion_reads_a_neighbour_the_fix_up_pushes() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let [near, station] = [25, 26].map(|e| 1.0 - 1.0 / f64::from(1u32 << e));
        assert!(station - near >= tol && 1.0 - station >= tol);
        for (short, moved) in [(1e-9, true), (1e-8, false)] {
            let held = [0.0, 0.0, near - short, near, 1.0, 1.0];
            assert_eq!(
                knots_fixup_would_move(&held, tol),
                Some([near - short, near])
            );
            let mut with = vec![0.0, 0.0, near - short, near, station, 1.0, 1.0];
            fixup_knot_vector(&mut with, tol);
            assert_eq!(with[4].to_bits() != station.to_bits(), moved, "{short}");
            let pushed = f64::midpoint(near - short, near) + tol * 1.01 / 2.;
            let named = moved.then_some([pushed, station]);
            if moved {
                assert!(station - pushed < tol);
            }
            assert_eq!(knot_insertion_fixup_would_move(&held, station, tol), named);
        }
    }

    /// The upper pair spreads down on construction. Only the copy then
    /// moves the proposed knot. A wider pair leaves the same station alone.
    #[test]
    fn knot_insertion_reads_the_upper_pair_through_a_copy() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let (lo, hi) = (0.5, 0.500_000_03);
        let mid = f64::midpoint(lo, hi);
        for (next, moved) in [(0.500_000_031, true), (0.500_000_05, false)] {
            let knots = [0., 0., lo, hi, next, 1., 1.];
            let mut with = [0., 0., lo, mid, hi, next, 1., 1.];
            fixup_knot_vector(&mut with, tol);
            assert_eq!(with[3].to_bits(), mid.to_bits());
            fixup_knot_vector(&mut with, tol);
            assert_eq!(with[3] < mid, moved);
            assert_eq!(
                knot_insertion_fixup_would_move(&knots, mid, tol),
                moved.then_some([mid, f64::midpoint(hi, next) - tol * 1.01 / 2.])
            );
        }
    }

    /// Knots holding 0.5 - 1e-9 and 0.5, a pair the fix-up spreads, moving 0.5. Either
    /// knot inserted again makes no new pair: neither is named (0.5 was, as [0.5, 0.5]).
    /// Control: 0.5 + 1.3e-8 clears 0.5, but not where the spread leaves it: named.
    #[test]
    fn knot_insertion_of_a_held_knot_makes_no_pair() {
        let tol = crate::math::EFF_ZERO_PARAM;
        let held = [0.0, 0.0, 0.5 - 1e-9, 0.5, 1.0, 1.0];
        assert_eq!(knots_fixup_would_move(&held, tol), Some([0.5 - 1e-9, 0.5]));
        for t in [0.5 - 1e-9, 0.5] {
            assert_eq!(knot_insertion_fixup_would_move(&held, t, tol), None, "{t}");
        }
        let pushed = 0.5 + 1.3e-8;
        assert_eq!(
            knot_insertion_fixup_would_move(&held, pushed, tol),
            Some([f64::midpoint(0.5 - 1e-9, 0.5) + tol * 1.01 / 2., pushed])
        );
    }

    fn line(p: usize) -> Curve {
        // Degree p Bezier along x from 0 to p.
        let pw = (0..=p)
            .map(|i| CPoint::new(i as f64, 0.0, 0.0, NOW))
            .collect();
        let mut u = vec![0.0; p + 1];
        u.extend(vec![1.0; p + 1]);
        Curve::new(pw, p, u).unwrap()
    }

    fn cubic() -> Curve {
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 2.0, 0.0, NOW),
            CPoint::new(2.0, -1.0, 1.0, NOW),
            CPoint::new(3.0, 0.5, 0.0, NOW),
            CPoint::new(4.0, 1.0, 2.0, NOW),
            CPoint::new(5.0, 0.0, 0.0, NOW),
        ];
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.6, 1.0, 1.0, 1.0, 1.0];
        Curve::new(pw, 3, u).unwrap()
    }

    /// The acceleration bound refuses a curve whose divided differences underflow, or
    /// are not finite, instead of returning a bound that lost them. The parabola
    /// `(0,0,0), (1,1,0), (2,0,0)` on `[0, L]` has `|c''| = 4 / L^2`. With `L = 1e200`
    /// that underflows to 0, and the curve-end move then certified a stretch 0.5 from its
    /// chord at tolerance 0.01. A coordinate range of 2e308 overflows the difference.
    #[test]
    fn accel_bound_refuses_underflow_and_overflow() {
        let parabola = |l: f64, x: [f64; 3]| {
            let pw = vec![
                CPoint::new(x[0], 0.0, 0.0, NOW),
                CPoint::new(x[1], 1.0, 0.0, NOW),
                CPoint::new(x[2], 0.0, 0.0, NOW),
            ];
            Curve::new(pw, 2, vec![0.0, 0.0, 0.0, l, l, l]).unwrap()
        };
        let whole = |l: f64| Extent1d::from_min_max(0.0, l);
        let a = crv_accel_bound(&parabola(1.0, [0.0, 1.0, 2.0]), &whole(1.0)).unwrap();
        assert!((4.0..4.0 * (1.0 + 1e-12)).contains(&a), "{a}");
        let a = crv_accel_bound(&parabola(1e60, [0.0, 1.0, 2.0]), &whole(1e60)).unwrap();
        assert!(a >= 4e-120, "{a}");
        assert_eq!(
            crv_accel_bound(&parabola(1e200, [0.0, 1.0, 2.0]), &whole(1e200)),
            None
        );
        let wide = parabola(1.0, [-1e308, 1e300, 1e308]);
        assert_eq!(crv_accel_bound(&wide, &whole(1.0)), None);
    }

    #[test]
    fn knots_and_multiplicities() {
        let c = cubic();
        let (k, mlt) = get_knots(&c.knot_vector().unwrap(), None);
        assert_eq!(k, vec![0.0, 0.3, 0.6, 1.0]);
        assert_eq!(mlt, vec![4, 1, 1, 4]);
        let ivl = Extent1d::from_min_max(0.2, 0.7);
        let (k, mlt) = get_knots(&c.knot_vector().unwrap(), Some(&ivl));
        assert_eq!(k, vec![0.3, 0.6]);
        assert_eq!(mlt, vec![1, 1]);
    }

    #[test]
    fn fixup_skip_matches_the_full_pass() {
        // knot vectors near every branch of the fix-up: equal knots (and -0.0 against
        // 0.0), pairs under the scaled zero, pairs under and over the spread tolerance,
        // NaN, reversed knots, one knot; then each vector the full pass made, which the
        // skip must leave exactly as a second full pass leaves it
        let tol = 1e-6;
        let mut cases: Vec<Vec<f64>> = vec![
            vec![],
            vec![0.5],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![-0.0, 0.0, 0.5, 1.0, 1.0],
            vec![0.0, 0.0, 0.5, 0.5 + 1e-13, 0.5 + 1e-9, 1.0, 1.0],
            vec![0.0, 0.0, 0.5, 0.5 + 0.9e-6, 1.0, 1.0],
            vec![0.0, 0.0, 0.5, 0.5 + 1.01e-6, 1.0, 1.0],
            vec![0.0, 0.0, 1e-7, 1.0, 1.0],
            vec![0.0, 0.0, 1.0 - 1e-7, 1.0, 1.0],
            vec![0.0, f64::NAN, 1.0],
            vec![1.0, 0.5, 0.0],
            vec![1e12, 1e12, 1e12 + 1e-4, 2e12],
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..2000 {
            let mut k = vec![0.0; 4];
            let n = 4 + (seed % 8) as usize;
            let mut u = 0.0;
            for _ in 0..n {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                // steps of 0, ~1e-17, ~1e-7, ~1e-6 and ~0.1
                let step = [0.0, 1e-17, 1e-7, 1.005e-6, 0.1][(seed % 5) as usize];
                u += step * (1.0 + (seed >> 40) as f64 / (1u64 << 24) as f64);
                k.push(u);
            }
            k.extend([u; 3]);
            cases.push(k);
        }
        let fixed: Vec<Vec<f64>> = cases
            .iter()
            .map(|k| {
                let mut f = k.clone();
                fixup_knot_vector_full(&mut f, tol, false);
                f
            })
            .collect();
        cases.extend(fixed);
        let bits = |k: &[f64]| k.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let mut skipped = 0;
        for k in &cases {
            let (mut full, mut fast) = (k.clone(), k.clone());
            let full_same = fixup_knot_vector_full(&mut full, tol, true);
            let fast_same = fixup_knot_vector_impl(&mut fast, tol, true);
            assert_eq!(bits(&full), bits(&fast), "{k:?}");
            assert_eq!(full_same, fast_same, "{k:?}");
            if let (Some(a), Some(b)) = (k.first(), k.last()) {
                if knots_already_fixed(k, tol, scaled_zero2(a, b)) {
                    skipped += 1;
                    assert_eq!(bits(&full), bits(k), "skipped but changed: {k:?}");
                }
            }
        }
        assert!(skipped > 500, "{skipped}");
    }

    #[test]
    fn a_curve_fixed_up_in_place_matches_the_slice_fix_up_and_keeps_shared_knots() {
        // degree 2 curves over knot vectors with interior pairs under the scaled zero,
        // under the spread tolerance and over it: the curve fix-up gives the slice
        // fix-up's knots and answer bit for bit, and a copy whose knots it leaves alone
        // keeps the source's knot storage (the slice fix-up copies it first)
        let p = 2;
        let interiors: [&[f64]; 5] = [
            &[],
            &[0.5],
            &[0.25, 0.5, 0.75],
            &[0.5, 0.5 + 1e-13],
            &[0.3, 0.5, 0.5 + 1e-9, 0.7],
        ];
        let bits = |k: &[f64]| k.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let (mut kept_count, mut copied_count) = (0, 0);
        for interior in interiors {
            let mut u = vec![0.0; p + 1];
            u.extend_from_slice(interior);
            u.extend(vec![1.0; p + 1]);
            let pw = (0..u.len() - p - 1)
                .map(|i| CPoint::new(i as f64, (i % 2) as f64, 0.0, NOW))
                .collect();
            let src = Curve::new(pw, p, u).unwrap();
            for tol in [EFF_ZERO, 1e-6] {
                for collect_source in [false, true] {
                    let mut old = copy_nurb_curve(&src);
                    let old_same = fixup_knot_vector_impl(old.knots_mut(), tol, collect_source);
                    let mut new = copy_nurb_curve(&src);
                    let new_same = fixup_curve_knots(&mut new, tol, collect_source);
                    assert_eq!(bits(old.knots()), bits(new.knots()), "{interior:?} {tol}");
                    assert_eq!(old_same, new_same, "{interior:?} {tol}");
                    assert_eq!(old.cpts(), new.cpts(), "{interior:?} {tol}");
                    let kept = core::ptr::eq(src.knots().as_ptr(), new.knots().as_ptr());
                    if kept {
                        kept_count += 1;
                    } else {
                        assert_ne!(bits(src.knots()), bits(new.knots()), "{interior:?} {tol}");
                        copied_count += 1;
                    }
                }
            }
        }
        assert!(
            kept_count >= 10 && copied_count >= 4,
            "{kept_count} {copied_count}"
        );
    }

    /// Breaks closer together than the spread is wide: spreading them a pair at a time moves
    /// a knot past the next one or past the end, so they stay as they are.
    #[test]
    fn fixup_never_makes_knots_step_back() {
        // Degree 2: two double breaks 1.67e-9 apart, the second 1.67e-9 before the end.
        let (a, b) = (0.999_999_996_664_107_5, 0.999_999_998_332_053_8);
        let quadratic = vec![0.0, 0.0, 0.0, a, a, b, b, 1.0, 1.0, 1.0];
        // Degree 3: five triple breaks 2.2e-9 apart at each end.
        let mut cubic = vec![0.0; 4];
        for i in 1..=5 {
            cubic.extend([f64::from(i) * 2.2e-9; 3]);
        }
        for i in (1..=5).rev() {
            cubic.extend([1.0 - f64::from(i) * 2.2e-9; 3]);
        }
        cubic.extend([1.0; 4]);
        for knots in [quadratic, cubic] {
            let mut fixed = knots.clone();
            fixup_knot_vector(&mut fixed, 1.2e-8);
            assert_eq!(fixed, knots);
        }
    }

    #[test]
    fn fixup_spreads_close_knots() {
        let mut k = vec![0.0, 0.0, 0.5, 0.5 + 1e-13, 0.5 + 1e-9, 1.0, 1.0];
        fixup_knot_vector(&mut k, 1e-6);
        assert_eq!(k[2], k[3]);
        assert!(k[4] - k[3] > 1e-6);
        assert_eq!(k[0], 0.0);
        assert_eq!(k[6], 1.0);
    }

    /// A trim whose last span is shorter than the scaled zero of its end knots (a hole's
    /// trim on a plane of NIST `nist_ftc_09_asme1_rd.stp` #5384, solidcore#3387): the
    /// knot fix-up makes the span's end knots one with the knot 2 before it, which then
    /// repeats five times at degree 2. The two control points that bore only on the span
    /// go with two of those knots, so 2 repeats degree + 1 times, and the curve is the
    /// fixed-up one, bit for bit, on every span the fixed-up one has.
    #[test]
    fn a_span_the_fixup_empties_loses_its_control_points() {
        let e = 1.282_418_615_744_518_3e-12;
        let d = 2.000_000_000_001_278_5;
        let pw: Vec<CPoint> = [
            [
                71.959_728_485_207_44,
                5.653_398_447_428_232,
                0.999_999_999_999_248_8,
            ],
            [
                49.891_024_484_297_68,
                3.005_368_878_934_202,
                0.707_106_781_186_923_2,
            ],
            [69.153_398_447_429_95, 5.653_398_447_435_025, 1.0],
            [
                47.906_649_484_272_99,
                4.989_743_878_930_806,
                std::f64::consts::FRAC_1_SQRT_2,
            ],
            [69.153_398_447_429_95, 8.459_728_485_269_135, 1.0],
            [
                69.153_398_447_405_32,
                8.459_728_485_267_236,
                0.999_999_999_999_625_5,
            ],
            [
                69.153_398_447_380_7,
                8.459_728_485_265_337,
                0.999_999_999_999_251,
            ],
        ]
        .iter()
        .map(|&[x, y, w]| CPoint::new(x, y, NOZ, w))
        .collect();
        let source = Curve::new(pw.clone(), 2, vec![e, e, e, 1.0, 1.0, 2.0, 2.0, d, d, d]).unwrap();
        let mut knots_only = source.knots().to_vec();
        fixup_knot_vector(&mut knots_only, EFF_ZERO);
        assert_eq!(knots_only, [e, e, e, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0]);
        let fixed_up = Curve::new(pw.clone(), 2, knots_only).unwrap();
        let mut c = fixed_up.clone();
        assert!(drop_empty_basis(&mut c));
        assert_eq!(c.knots(), [e, e, e, 1.0, 1.0, 2.0, 2.0, 2.0]);
        assert_eq!(c.cpts(), &pw[..5]);
        for t in [0.25, 0.5, 1.0, 1.5, 1.999] {
            assert_eq!(
                crv_eval(&c, t, Side::Left).unwrap(),
                crv_eval(&fixed_up, t, Side::Left).unwrap(),
                "t = {t}"
            );
        }
        // nothing to drop: a curve whose knots repeat at most degree + 1 times stays
        let mut kept = c.clone();
        assert!(!drop_empty_basis(&mut kept));
        assert_eq!(kept.knots(), c.knots());
    }

    /// Runs longer than degree + 1 at the start and inside: at degree 2, knot 0 four times
    /// leaves `N_0` no support (`u_0 = u_3`) and knot 2 four times `N_5` (`u_5 = u_8`).
    /// `P_0` and `P_5` go with one knot of each run; the curve is the same on both sides of
    /// each run's knot.
    #[test]
    fn runs_at_the_start_and_inside_lose_their_dead_points() {
        let pw: Vec<CPoint> = (0..9)
            .map(|i| {
                let x = f64::from(i);
                CPoint::new(x, x * x - 3.0 * x, 1.0 - 0.1 * x, NOW)
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0];
        let source = Curve::new(pw.clone(), 2, knots).unwrap();
        let mut c = source.clone();
        assert!(drop_empty_basis(&mut c));
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0]
        );
        let want: Vec<CPoint> = [1, 2, 3, 4, 6, 7, 8].iter().map(|&i| pw[i]).collect();
        assert_eq!(c.cpts(), &want[..]);
        for t in [0.25, 0.5, 1.0, 1.5, 1.999, 2.0, 2.5, 2.999] {
            for side in [Side::Left, Side::Right] {
                assert_eq!(
                    crv_eval(&c, t, side).unwrap(),
                    crv_eval(&source, t, side).unwrap(),
                    "t = {t}"
                );
            }
        }
    }

    /// Regression (UB-33, smlib#79 2391302, solidcore#2273): `der == MAX_DERIV` is
    /// accepted by upstream and fits `MAX_DERIV + 1` rows. The Bezier curve with
    /// control points `(0,0,0,0,0,1)` is `x(t) = t^5`, so `C^(k)(0.5) = 5!/(5-k)! t^(5-k)`.
    #[test]
    fn derivs_up_to_max_deriv_fit_their_rows() {
        // Homogeneous points `(w X, w)`: a constant weight 2 is rational, the same curve.
        let mk = |w: f64| {
            let pw: Vec<CPoint> = (0..6)
                .map(|i| CPoint::new(if i == 5 { w.max(1.0) } else { 0.0 }, 0.0, 0.0, w))
                .collect();
            let knots = vec![0.0; 6].into_iter().chain(vec![1.0; 6]).collect();
            Curve::new(pw, 5, knots).unwrap()
        };
        let want = [0.03125, 0.3125, 2.5, 15.0, 60.0, 120.0];
        for w in [NOW, 2.0] {
            let c = mk(w);
            let d = crv_derivs(&c, 0.5, Side::Left, MAX_DERIV).unwrap();
            assert_eq!(d.len(), MAX_DERIV + 1);
            for (k, w) in want.iter().enumerate() {
                assert!((d[k].x - w).abs() <= 1e-12 * w, "k = {k}: {}", d[k].x);
            }
            assert!(crv_derivs(&c, 0.5, Side::Left, MAX_DERIV + 1).is_err());
        }
    }

    #[test]
    fn eval_at_nan_below_p_plus_one_control_points_is_sm_err() {
        // An edge whose limits were never set: degree 3, 2 control points, every
        // knot 1e20. At u = NaN the span search stops at span 2 < p, where upstream
        // reads Pw[-1].
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
        ];
        let c = Curve::new(pw, 3, vec![1e20; 6]).unwrap();
        let knt = c.knot_vector().unwrap();
        assert_eq!(basis_eval(&knt, 3, f64::NAN, Side::Left).unwrap().span, 2);
        for side in [Side::Left, Side::Right] {
            match crv_eval(&c, f64::NAN, side) {
                Err(e) => {
                    assert_eq!(e.operation(), OP_CEVAL);
                    assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
                    assert_eq!(e.entity(), None);
                    assert!(!e.is_nurbs_failure());
                    assert_eq!(
                        e.nurbs_failure(),
                        Some(&NurbsFailure::BSpline(BSplineFailure::ControlPointsShort {
                            span: 2,
                            degree: 3,
                            count: 2,
                        }))
                    );
                    assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn eval_matches_derivs() {
        let c = cubic();
        assert!(crv_eval(&c, 0.0, Side::Left).is_err());
        assert!(crv_eval(&c, 1.0, Side::Right).is_err());
        for &u in &[0.1, 0.3, 0.45, 0.6, 0.9] {
            let p = crv_eval(&c, u, Side::Left).unwrap();
            let d = crv_derivs(&c, u, Side::Left, 2).unwrap();
            assert!((p - d[0]).length() < 1e-12, "u = {u}");
        }
        assert!(crv_derivs(&c, 0.5, Side::Left, MAX_DERIV + 1).is_err());
    }

    #[test]
    fn bezier_segments_reproduce_curve() {
        let c = cubic();
        let segs = create_bez_segments(&c).unwrap();
        assert_eq!(segs.len(), 3);
        for s in &segs {
            let (a, b) = s.param_bounds();
            let um = 0.5 * (a + b);
            let ps = crv_eval(s, um, Side::Left).unwrap();
            let pc = crv_eval(&c, um, Side::Left).unwrap();
            assert!((ps - pc).length() < 1e-12);
        }
    }

    #[test]
    fn split_and_trim_reproduce_curve() {
        let c = cubic();
        let (l, r) = crv_split(&c, 0.45).unwrap();
        let t = crv_trim(&c, 0.2, 0.8).unwrap();
        for &(cv, u) in &[(&l, 0.1), (&r, 0.7), (&t, 0.5)] {
            let a = crv_eval(cv, u, Side::Left).unwrap();
            let b = crv_eval(&c, u, Side::Left).unwrap();
            assert!((a - b).length() < 1e-12);
        }
        assert!(matches!(
            crv_split(&c, 0.0),
            Err(ref e) if matches!(e.nurbs_failure(), Some(NurbsFailure::Parameter))
        ));
        assert!(matches!(
            crv_trim(&c, 0.5, 0.5),
            Err(ref e) if matches!(e.nurbs_failure(), Some(NurbsFailure::Input))
        ));
    }

    /// WR-361: a piece of a curve along an iso-line stays on it. `issue_2479`'s seam trim
    /// (u = 6 pi, v 0 to 22) cut at v = 1 got u an ulp past 6 pi from the rounded
    /// `alf*u + (1 - alf)*u`.
    #[test]
    fn split_and_trim_keep_a_shared_coordinate() {
        let u = 18.849_555_921_538_76;
        let pw = vec![
            CPoint::new(u, 0.0, NOZ, NOW),
            CPoint::new(u, 22.0, NOZ, NOW),
        ];
        let c = Curve::new(pw, 1, vec![0.0, 0.0, 22.0, 22.0]).unwrap();
        let t = crv_trim(&c, 1.0, 21.0).unwrap();
        let (l, r) = crv_split(&c, 1.0).unwrap();
        for p in t.cpts().iter().chain(l.cpts()).chain(r.cpts()) {
            assert_eq!(p.x, u);
        }
        assert_eq!(t.cpts()[0].y, 1.0);
        // a combination without a finite weight (a zero-length span) stays NaN, shared
        // coordinates included: the shared-coordinate rule never hides a failed insertion
        let a = CPoint::new(u, 0.0, NOZ, NOW);
        let nan = CPoint::affine2(f64::NAN, a, a);
        assert!(nan.x.is_nan() && nan.y.is_nan(), "{nan:?}");
    }

    /// #17896: [`crv_point_by_insertion`] is the end of [`crv_split`]'s left piece and the
    /// start of its right piece (one triangle); at the domain end the last control point,
    /// at a knot of multiplicity the degree the control point already there; outside the
    /// domain an error.
    #[test]
    fn point_by_insertion_is_the_split_point() {
        let c = cubic();
        for u in [0.05, 0.3, 0.31, 0.45, 0.6, 0.99] {
            let (l, r) = crv_split(&c, u).unwrap();
            let at = crv_point_by_insertion(&c, u).unwrap();
            assert_eq!(at, *l.cpts().last().unwrap(), "u = {u}");
            assert_eq!(at, r.cpts()[0], "u = {u}");
        }
        assert_eq!(crv_point_by_insertion(&c, 1.0).unwrap(), c.cpts()[5]);
        assert_eq!(crv_point_by_insertion(&c, 0.0).unwrap(), c.cpts()[0]);
        let u = vec![0.0, 0.0, 0.0, 0.25, 0.5, 0.5, 1.0, 1.0, 1.0];
        let full = Curve::new(c.cpts().to_vec(), 2, u).unwrap();
        let (l, _) = crv_split(&full, 0.5).unwrap();
        let at = crv_point_by_insertion(&full, 0.5).unwrap();
        assert_eq!(at, *l.cpts().last().unwrap());
        assert!(c.cpts().contains(&at), "{at:?}");
        assert!(crv_point_by_insertion(&c, 1.5).is_err());
        assert!(crv_point_by_insertion(&c, -0.5).is_err());
    }

    #[test]
    fn remove_inserted_knot() {
        // A Bezier line with an extra knot: the knot is removable.
        let mut c = line(2);
        let (l, r) = crv_split(&c, 0.5).unwrap();
        let mut pw = l.cpts().to_vec();
        pw.extend_from_slice(&r.cpts()[1..]);
        let u = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        c = Curve::new(pw, 2, u).unwrap();
        let flag = crv_remove_knots(&mut c, 1e-6).unwrap();
        assert!(!flag);
        assert_eq!(c.m(), 5);
        assert_eq!(c.n(), 2);
    }

    /// The heap-allocating `basis_eval` / `crv_eval` as they were before
    /// `basis_eval_into` (the reference for the bit-identity test).
    fn old_basis_eval(knt: &KnotVector<'_>, p: usize, u: f64, side: Side) -> Result<Basis> {
        const OP: &str = OP_BEVAL;
        check_degree(p, OP)?;
        let knot_tol = EFF_ZERO_SQ;
        let uk = knt.knots();
        let pi = sx(p, OP)?;
        let m = sx(knt.last_index(), OP)?;
        let mut n = vec![0.0_f64; p + 1];
        if u == get(uk, pi, OP)? || u == get(uk, m - pi, OP)? {
            return Err(at_domain_end(OP));
        }
        let span = knt.find_span(p, u, side)?;
        let i = sx(span, OP)?;
        let mut left = [0.0_f64; MAX_DEGREE];
        let mut right = [0.0_f64; MAX_DEGREE];
        set(&mut n, 0, 1.0, OP)?;
        for k in 1..=pi {
            set(&mut left, k, u - get(uk, i + 1 - k, OP)?, OP)?;
            set(&mut right, k, get(uk, i + k, OP)? - u, OP)?;
            let mut saved = 0.0;
            for l in 0..k {
                let rr = get(&right, l + 1, OP)?;
                let ll = get(&left, k - l, OP)?;
                let delta = rr + ll;
                if delta < knot_tol {
                    return Err(degenerate(OP));
                }
                let temp = get(&n, l, OP)?;
                set(&mut n, l, saved + temp * (rr / delta), OP)?;
                saved = temp * (ll / delta);
            }
            set(&mut n, k, saved, OP)?;
        }
        Ok(Basis { span, values: n })
    }

    fn old_crv_eval(cur: &Curve, u: f64, side: Side) -> Result<Vec3> {
        let pw = cur.cpts();
        let p = cur.degree();
        let knt = cur.knot_vector()?;
        let basis = old_basis_eval(&knt, p, u, side)?;
        let mut cw = CPoint::new(0.0, 0.0, 0.0, 0.0);
        let spn_p = basis.span - p;
        for (i, &alpha) in basis.values.iter().enumerate().take(p + 1) {
            let aw = pw[spn_p + i];
            if alpha == 1.0 {
                cw.x += aw.x;
                cw.y += aw.y;
                if aw.z != NOZ {
                    cw.z += aw.z;
                } else {
                    cw.z = NOZ;
                }
                if aw.w != NOW {
                    cw.w += aw.w;
                } else {
                    cw.w = NOW;
                }
            } else if alpha != 0.0 {
                cw.x += alpha * aw.x;
                cw.y += alpha * aw.y;
                if aw.z != NOZ {
                    cw.z += alpha * aw.z;
                } else {
                    cw.z = NOZ;
                }
                if aw.w != NOW {
                    cw.w += alpha * aw.w;
                } else {
                    cw.w = NOW;
                }
            }
        }
        Ok(to_euclid(cw))
    }

    #[test]
    fn stack_basis_eval_is_bit_identical_to_the_heap_path() {
        // a fixed-seed LCG: deterministic control points, weights and knots
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut rnd = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut compared = 0;
        for p in 1..=7usize {
            for rational in [false, true] {
                let n_cpts = p + 1 + 4;
                let pw: Vec<CPoint> = (0..n_cpts)
                    .map(|_| {
                        let w = if rational { 0.25 + 2.0 * rnd() } else { NOW };
                        let (x, y, z) = (rnd() * 10.0 - 5.0, rnd() * 10.0 - 5.0, rnd() * 3.0);
                        if rational {
                            CPoint::new(x * w, y * w, z * w, w)
                        } else {
                            CPoint::new(x, y, z, w)
                        }
                    })
                    .collect();
                // clamped knots with non-uniform interior knots (a double knot from
                // degree 2 on)
                let mut u = vec![0.0; p + 1];
                let mut t = 0.0;
                for k in 0..n_cpts - p - 1 {
                    if k != 2 || p < 2 {
                        t += 0.1 + rnd();
                    }
                    u.push(t);
                }
                let end = t + 0.1 + rnd();
                u.extend(vec![end; p + 1]);
                let c = Curve::new(pw, p, u.clone()).unwrap();
                let knt = c.knot_vector().unwrap();
                let mut params: Vec<f64> = (1..64).map(|j| end * f64::from(j) / 64.0).collect();
                params.extend(u.iter().copied()); // knots themselves, domain ends included
                for &x in &params {
                    for side in [Side::Left, Side::Right] {
                        let old = old_basis_eval(&knt, p, x, side);
                        let new = basis_eval(&knt, p, x, side);
                        match (&old, &new) {
                            (Ok(a), Ok(b)) => {
                                assert_eq!(a.span, b.span);
                                let ab: Vec<u64> = a.values.iter().map(|v| v.to_bits()).collect();
                                let bb: Vec<u64> = b.values.iter().map(|v| v.to_bits()).collect();
                                assert_eq!(ab, bb, "p {p} u {x}");
                            }
                            (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
                            _ => panic!("p {p} u {x}: {old:?} vs {new:?}"),
                        }
                        let old = old_crv_eval(&c, x, side);
                        let new = crv_eval(&c, x, side);
                        match (&old, &new) {
                            (Ok(a), Ok(b)) => {
                                assert_eq!(
                                    [a.x.to_bits(), a.y.to_bits(), a.z.to_bits()],
                                    [b.x.to_bits(), b.y.to_bits(), b.z.to_bits()],
                                    "p {p} rational {rational} u {x}"
                                );
                                compared += 1;
                            }
                            (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
                            _ => panic!("p {p} u {x}: {old:?} vs {new:?}"),
                        }
                    }
                }
            }
        }
        assert!(compared > 1000, "{compared}");
    }

    #[test]
    fn basis_partition_of_unity() {
        let c = cubic();
        let knt = c.knot_vector().unwrap();
        for &u in &[0.05, 0.3, 0.55, 0.99] {
            let b = basis_eval(&knt, 3, u, Side::Left).unwrap();
            let s: f64 = b.values.iter().sum();
            assert!((s - 1.0).abs() < 1e-14);
            let d = basis_derivs(&knt, 3, u, Side::Left, 2).unwrap();
            assert_eq!(d.span, b.span);
            let mut t = 0.0;
            for i in 0..6 {
                t += basis_i_eval(&knt, i, 3, u, Side::Left).unwrap();
            }
            assert!((t - 1.0).abs() < 1e-14);
        }
        let (mx, u) = basis_find_global_max(&knt, 2, 3, 1e-10).unwrap();
        assert!(mx > 0.0 && mx <= 1.0 && u > 0.0 && u < 1.0);
        let sm = basis_find_all_span_maxima(&knt, 2, 3, 1e-10).unwrap();
        assert_eq!(sm.max.len(), 4);
        assert!(basis_i_eval(&knt, 6, 3, 0.5, Side::Left).is_err());
    }

    #[test]
    fn degenerate_curves() {
        let c = cubic();
        assert!(!is_ncrv_degenerate(&c, EFF_ZERO).unwrap());
        let pw = vec![CPoint::new(1.0, 1.0, 1.0, NOW); 2];
        let d = Curve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        assert!(is_ncrv_degenerate(&d, EFF_ZERO).unwrap());
    }

    #[test]
    fn absurd_derivative_orders_are_errors() {
        // fuzz regressions (nurbs.nurbs_crv fuzz00220, fuzz00094, fuzz00112): the
        // derivative rows were allocated with an aborting `vec!`
        let c = line(3);
        let knt = c.knot_vector().unwrap();
        // (sizes beyond the 47-bit address space, so no test machine can grant them)
        for der in [1usize << 44, 1 << 62, usize::MAX] {
            assert!(basis_derivs(&knt, 3, 0.5, Side::Left, der).is_err());
            assert!(crv_rational_basis_derivs(&c, 0.5, Side::Left, der).is_err());
            assert!(basis_i_derivs(&knt, 1, 3, 0.5, Side::Left, der).is_err());
        }
        assert!(allocate_nurb_curve(1 << 47, 3, 3).is_err());
        assert!(allocate_nurb_curve(3, 3, 1 << 48).is_err());
        assert!(allocate_nurb_curve(3, 3, 7).is_ok());
    }
}
