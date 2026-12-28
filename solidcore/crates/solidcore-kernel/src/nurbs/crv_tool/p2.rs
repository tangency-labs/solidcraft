//! NURBS curve tools, part 2: removal of all removable knots, degree reduction,
//! compatibility of curve sets (common degree and knot vector) and removal of
//! degenerate segments of an NLib curve.
//!
//! Upstream: `source/SMLib/src/NL_CrvTool.cpp` (declarations in
//! `source/SMLib/inc/NL_CrvTool.h`).
//!
//! | Rust                                         | Upstream                        |
//! |----------------------------------------------|---------------------------------|
//! | [`Curve::remove_knots`]                      | `N_CrvRemoveKnots`              |
//! | [`Curve::reduce_degree_once`], [`DegreeReduction`] | `N_CrvReduceDegreeOnce`   |
//! | [`Curve::reduce_degree`]                     | `N_CrvReduceDegree`             |
//! | [`make_compatible_knot_tol`]                 | `N_CrvsMakeCompatibleKnotTol`   |
//! | [`make_compatible`]                          | `N_CrvsMakeCompatible`          |
//! | [`Curve::remove_degen_segs`], [`DegenSegRemoval`] | `N_CrvRemoveDegenSegs`     |
//! | [`make_compatible_adj_knots`]                | `N_CrvsMakeCompatibleAdjKnots`  |
//! | [`NOT_REMOVABLE`]                            | `NOREM` (file-private)          |
//!
//! Deviations:
//! - Upstream writes into an output curve that is either NULL (allocated), an
//!   existing curve or the input curve itself (in-place operation). The Rust methods
//!   take `&self` and return a new [`Curve`]; in-place and out-of-place upstream calls
//!   produce the same curve. The curve-set routines work in place on a `&mut [Curve]`
//!   (upstream: an array of curve pointers and its highest index `k`), so an error
//!   leaves the curves modified as far as upstream got.
//! - Out-params become return values; errors are [`SolidError::Failed`] values (a [`NurbsFailure`] reason) with the
//!   upstream `NL_*_ERR` number instead of a flag plus the global `NL_ERROR` record.
//!   The `NL_STACKS` arguments and the memory error paths have no counterpart.
//! - `N_CrvRemoveKnots` and `N_CrvReduceDegreeOnce` keep going when
//!   `N_BasisFindAllSpanMaxima` fails (they substitute bounds of `0` and `1`), but return
//!   the error flag of the last call that set it. The Rust methods then return only
//!   that error, not the curve.
//! - `N_CrvReduceDegreeOnce` leaves `mtol` unwritten for degree `p <= 1`;
//!   [`DegreeReduction::max_err`] is `0.0` then.
//! - `N_CrvsMakeCompatible*` with an empty set (`k = -1`) read `cur[0]`; the Rust
//!   functions return `InvalidInput`.
//! - Every array access is bounds checked: where upstream would read or write outside
//!   its arrays (malformed curves), the routines return [`SolidError::InvalidInput`]
//!   instead. `InvalidInput` from a callee is never taken for an upstream error flag.
//!   For every input upstream handles without undefined behaviour the results are the
//!   same, bit for bit.
//! - `N_CrvRemoveDegenSegs` ignores the error flags of its `N_BasisFindSpan*` calls
//!   (they fail only where upstream would index outside the knots); the port
//!   propagates them.
//! - A degree above [`MAX_SHORT_DEGREE`](crate::nurbs::bezier::MAX_SHORT_DEGREE)
//!   (impossible upstream, where `NL_DEGREE` is a `short`) is
//!   [`SolidError::InvalidInput`], so index arithmetic and allocations sized from the
//!   degree cannot overflow.
//! - Cancellation: `remove_knots_constrained` takes an optional cancel token (#2136, #2372), polled once per removal step; `None` or an unfired token changes nothing.

// Index arithmetic follows upstream's signed `NL_INDEX` (`isize` here); every access
// goes through `get`/`set`, which reject negative or too-large indices.

use super::p1::REMOVAL_PARAM_TOL;
use crate::error::{nurbs::NurbsFailure, Result, SolidError};
use crate::math::{max2, EFF_ZERO_PARAM};
use crate::nurbs::basis_basic::{
    compatible_knot_array, compatible_knot_vectors_exact, compatible_knot_vectors_resolved,
    compatible_knot_vectors_to_tol, find_all_span_maxima, SpanMaxima, COMPATIBLE_KNOT_TOL,
};
use crate::nurbs::bezier::{
    check_short_degree, degree_reduce_coefs, reduce_degree as bez_reduce_degree,
};
use crate::nurbs::crv_basic::{make_rat_compatible, Curve};
use crate::nurbs::geom::{dist_cpt_cpt_homo, Interval};
use crate::nurbs::index::{get, oob, set, storage, sx, ux};
use crate::nurbs::knot_removal::{RemovalCurve, Window};
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{CPoint, BIGD};
use crate::nurbs::srf_basic::{WEIGHT_MAX, WEIGHT_MIN};

/// Upstream `NOREM`: removal error bound marking a knot that cannot be removed.
pub const NOT_REMOVABLE: f64 = 1.0e+25;

/// Upstream `NL_SMAD` (`DBL_MIN`).
const SMAD: f64 = f64::MIN_POSITIVE;

/// Upstream `NL_UNITSPAN`.
const UNIT_SPAN: Interval = Interval::new(0.0, 1.0);

/// Resizes `v` to hold `hi + 1` entries (upstream `N_Realloc1d*Array`; new entries
/// are zero).
fn realloc<T: Clone + Default>(v: &mut Vec<T>, hi: isize, op: &'static str) -> Result<()> {
    let len = ux(hi, op)?.checked_add(1).ok_or_else(|| oob(op))?;
    v.resize(len, T::default());
    Ok(())
}

/// A curve over whole arrays `qw[0..=n]`, `uq[0..=m]`.
fn curve(qw: Vec<CPoint>, p: usize, uq: Vec<f64>, op: &'static str) -> Result<Curve> {
    Curve::new(qw, p, uq).map_err(|_| oob(op))
}

/// `N_BasisFindAllSpanMaxima(knt, i, p, tol, ...)`: `Ok(Ok(extrema))`, or `Ok(Err(e))`
/// when upstream's error flag would be set (the caller substitutes its defaults and
/// records `e`). Index errors where upstream would read outside its arrays propagate.
fn span_maxima(
    knt: &KnotVector<'_>,
    i: isize,
    p: usize,
    tol: f64,
    op: &'static str,
) -> Result<std::result::Result<SpanMaxima, SolidError>> {
    match find_all_span_maxima(knt, ux(i, op)?, p, tol) {
        Ok(sm) => Ok(Ok(sm)),
        Err(e) if e.is_nurbs_failure() => Ok(Err(e)),
        Err(e) => Err(e),
    }
}

/// `(minimum, maximum)` arrays (`p + 1` entries) of [`span_maxima`], or the defaults
/// `0` / `1` when it failed; records the error flag in `error`.
fn min_max_or_default(
    knt: &KnotVector<'_>,
    i: isize,
    p: usize,
    tol: f64,
    error: &mut Option<SolidError>,
    op: &'static str,
) -> Result<(Vec<f64>, Vec<f64>)> {
    Ok(match span_maxima(knt, i, p, tol, op)? {
        Ok(sm) => {
            *error = None;
            (sm.min, sm.max)
        }
        Err(e) => {
            *error = Some(e);
            (vec![0.0; p + 1], vec![1.0; p + 1])
        }
    })
}

/// Bounds of the knot removal error for an odd `p + s` (shared by
/// `N_CrvRemoveKnots` and `N_CrvReduceDegreeOnce`): `max[0..=p+1]` from the scaled
/// extrema of the two neighbouring basis functions. `abs` applies `fabs` to the end
/// values (only `N_CrvReduceDegreeOnce` does).
fn combine_bounds(
    max: &mut [f64],
    (mut minl, mut maxl): (Vec<f64>, Vec<f64>),
    (mut minr, mut maxr): (Vec<f64>, Vec<f64>),
    lam: f64,
    alf: f64,
    oml: f64,
    omb: f64,
    p: isize,
    abs: bool,
    op: &'static str,
) -> Result<()> {
    let first = lam * alf * get(&maxl, 0, op)?;
    set(max, 0, if abs { first.abs() } else { first }, op)?;
    for i in 1..=p {
        let v = get(&minl, i, op)? * (lam * alf);
        set(&mut minl, i, v, op)?;
        let v = get(&minr, i - 1, op)? * (oml * omb);
        set(&mut minr, i - 1, v, op)?;
        let v = get(&maxl, i, op)? * (lam * alf);
        set(&mut maxl, i, v, op)?;
        let v = get(&maxr, i - 1, op)? * (oml * omb);
        set(&mut maxr, i - 1, v, op)?;

        let a = (get(&maxl, i, op)? - get(&minr, i - 1, op)?).abs();
        let b = (get(&maxr, i - 1, op)? - get(&minl, i, op)?).abs();
        set(max, i, max2(a, b), op)?;
    }
    let last = oml * omb * get(&maxr, p, op)?;
    set(max, p + 1, if abs { last.abs() } else { last }, op)
}

/// Result of [`Curve::reduce_degree_once`].
#[derive(Debug, Clone, PartialEq)]
pub struct DegreeReduction {
    /// The curve of degree `p - 1` when the reduction succeeded within the tolerance
    /// (upstream `rfl = NL_YES`), else `None` (upstream frees the output curve, or
    /// restores the input of an in-place call).
    pub curve: Option<Curve>,
    /// Largest accumulated error bound over the knot spans processed (upstream
    /// `mtol`); `0.0` for degree `p <= 1`.
    pub max_err: f64,
}

/// Result of [`Curve::remove_degen_segs`].
#[derive(Debug, Clone, PartialEq)]
pub struct DegenSegRemoval {
    /// The curve without the degenerate segments.
    pub curve: Curve,
    /// Number of degenerate segments found (upstream `nr`), at least `1`.
    pub removed: usize,
}

impl Curve {
    /// Removes every removable knot, smallest error bound first, while the
    /// accumulated deviation stays within `tol` (`N_CrvRemoveKnots`, with error bounds
    /// from the extrema of the basis functions). The storage of the result
    /// is compressed when a knot was removed.
    ///
    /// Errors with the error of `N_BasisFindAllSpanMaxima` when its last failing call
    /// was the last one to set upstream's error flag (see the module deviations).
    pub fn remove_knots(&self, tol: f64) -> Result<Curve> {
        const OP: &str = "nurbs::crv_tool::p2::Curve::remove_knots";
        self.remove_knots_constrained(tol, |_, _| false, OP, None)
    }

    /// The body of `N_CrvRemoveKnots`, shared with `N_CrvRemoveKnotsDerivConstraints`
    /// (`nurbs::crv_adv::p2`), which is the same routine plus a constraint check:
    /// `blocked(r, n)` is called with the index `r` of the knot with the smallest
    /// error bound and the current highest control point index `n`; when it returns
    /// `true` the knot is marked not removable before its error is checked.
    ///
    /// The work grows with the knots, not with their square: each try and each removal
    /// reads and moves only the knots around it (`nurbs::knot_removal`, not upstream).
    pub(crate) fn remove_knots_constrained(
        &self,
        tol: f64,
        blocked: impl Fn(isize, isize) -> bool,
        op: &'static str,
        cancel: Option<&crate::kernel::CancelToken>,
    ) -> Result<Curve> {
        Ok(self
            .remove_knots_from(tol, blocked, op, cancel, |run| run)?
            .0)
    }

    /// [`Curve::remove_knots_constrained`] with the work it took
    /// ([`RemovalCurve::visited`]); `with` may change how the curve is worked on (the
    /// tests' reference).
    fn remove_knots_from(
        &self,
        tol: f64,
        blocked: impl Fn(isize, isize) -> bool,
        op: &'static str,
        cancel: Option<&crate::kernel::CancelToken>,
        with: impl FnOnce(RemovalCurve) -> RemovalCurve,
    ) -> Result<(Curve, usize)> {
        let pu = self.degree();
        check_short_degree(pu, op)?;
        let p = sx(pu, op)?;
        let n = sx(self.n(), op)?;
        let m = sx(self.m(), op)?;
        let up = self.knots();
        let rational = self.is_rational();

        // Adjust removal tolerance in case of rational curves.
        let tol = if rational {
            let mm = self.min_max_weights_and_pts();
            (tol * mm.wmin) / (1.0 + mm.pmax)
        } else {
            tol
        };

        let lto = REMOVAL_PARAM_TOL * (get(up, m, op)? - get(up, 0, op)?).abs();

        // Get local memory.
        let mut rw: Vec<CPoint> = storage(2 * p, op)?;
        let mut br: Vec<f64> = storage(m, op)?;
        let mut sr: Vec<isize> = storage(m, op)?;
        let mut max: Vec<f64> = storage(p + 1, op)?;

        // Initialize.
        br.fill(BIGD);

        // The error flag of the last call that set it.
        let mut error: Option<SolidError> = None;

        // The removal error bound of `U[r]` (multiplicity `s`) on the current curve.
        // (`Curve::with_indices` on copies of `qw`, `uq`, then `remove_knot_max_err`; the
        // same size check and the same `Pw[0..=n]`, `U[0..=m]`, without the copies)
        let max_err = |qw: &[CPoint], uq: &[f64], n: isize, m: isize, r: isize, s: isize| {
            let (n, m) = (ux(n, op)?, ux(m, op)?);
            let (Some(pw), Some(uk)) = (qw.get(..=n), uq.get(..=m)) else {
                return Err(SolidError::InvalidInput {
                    operation: "nurbs::crv_basic::Curve::with_indices",
                    reason: "storage smaller than (n, m)",
                });
            };
            Curve::remove_knot_max_err_of(pw, uk, pu, ux(r, op)?, ux(s, op)?)
        };

        // Compute knot removal errors for each distinct knot.
        let mut r = p + 1;
        while r <= n {
            let i = r;
            while r <= n && get(up, r, op)? == get(up, r + 1, op)? {
                r += 1;
            }
            set(&mut sr, r, r - i + 1, op)?;
            let b = self.remove_knot_max_err(ux(r, op)?, ux(r - i + 1, op)?)?;
            set(&mut br, r, b, op)?;
            error = None;
            r += 1;
        }

        let mut lam = 0.0;
        let mut oml = 0.0;

        // The curve while knots are removed (a copy of this one).
        let mut run = with(RemovalCurve::new(self.cpts(), up, pu, br, sr, op)?);
        let mut w = Window::default();
        let mut te: Vec<f64> = Vec::new();

        // Try to remove each knot.
        loop {
            // (not upstream, #2136 / #2372) a cancel ends the removal; none changes nothing
            if let Some(token) = cancel {
                token.check(op)?;
            }
            // Find knot with smallest error.
            let Some(slot) = run.least(op)? else {
                break;
            };
            // The knots around it, as a curve of their own.
            run.window(slot, &mut w, op)?;
            let r = w.r;
            let mut n = w.n;
            let mut m = w.m;
            let b = get(&w.bounds, r, op)?;
            let s = get(&w.multiplicity, r, op)?;
            te.clear();
            te.resize(w.knots.len(), 0.0);

            // If no more removable knot -> finished.
            if b == BIGD || b == NOT_REMOVABLE {
                break;
            }

            // Check constraints.
            if blocked(sx(run.position(slot, op)?, op)?, sx(run.n(), op)?) {
                set(&mut w.bounds, r, NOT_REMOVABLE, op)?;
                run.put_back(&w, false, op)?;
                continue;
            }

            // Check error of removal.
            let mut rmf = true;
            let k;
            let l;
            if (p + s) % 2 != 0 {
                // Compute maximums of basis functions over each span.
                k = (p + s + 1) / 2;
                l = r - k + p + 1;
                let alf = (get(&w.knots, r, op)? - get(&w.knots, r - k, op)?)
                    / (get(&w.knots, r - k + p + 1, op)? - get(&w.knots, r - k, op)?);
                let bet = (get(&w.knots, r, op)? - get(&w.knots, r - k + 1, op)?)
                    / (get(&w.knots, r - k + p + 2, op)? - get(&w.knots, r - k + 1, op)?);
                let omb = 1.0 - bet;
                lam = alf / (alf + bet);
                oml = 1.0 - lam;

                let knt = KnotVector::new(&w.knots, ux(m, op)?)?;
                let left = min_max_or_default(&knt, r - k, pu, lto, &mut error, op)?;
                let right = min_max_or_default(&knt, r - k + 1, pu, lto, &mut error, op)?;
                combine_bounds(&mut max, left, right, lam, alf, oml, omb, p, false, op)?;
            } else {
                // Compute maximum of basis function.
                k = (p + s) / 2;
                l = r - k + p;

                let knt = KnotVector::new(&w.knots, ux(m, op)?)?;
                let (_, mx) = min_max_or_default(&knt, r - k, pu, lto, &mut error, op)?;
                for i in 0..=p {
                    set(&mut max, i, get(&mx, i, op)?, op)?;
                }
            }

            // Check the error.
            for i in r - k..=l {
                if get(&w.knots, i, op)? != get(&w.knots, i + 1, op)? {
                    let t = get(&w.errors, i, op)? + get(&max, i - r + k, op)? * b;
                    set(&mut te, i, t, op)?;
                    if t > tol {
                        rmf = false;
                        break;
                    }
                }
            }

            // If error test passed -> update error vector and remove knot.
            if !rmf {
                // Knot is not removable.
                set(&mut w.bounds, r, NOT_REMOVABLE, op)?;
                run.put_back(&w, false, op)?;
                continue;
            }

            for i in r - k..=l {
                if get(&w.knots, i, op)? != get(&w.knots, i + 1, op)? {
                    set(&mut w.errors, i, get(&te, i, op)?, op)?;
                }
            }

            let fout = (2 * r - s - p) / 2;
            let first = r - p;
            let last = r - s;
            let off = first - 1;
            let mut i = first;
            let mut j = last;
            let mut ii: isize = 1;
            let mut jj = last - off;

            set(&mut rw, 0, get(&w.points, off, op)?, op)?;
            set(&mut rw, last + 1 - off, get(&w.points, last + 1, op)?, op)?;

            // Get new control points for one removal step.
            let ur = get(&w.knots, r, op)?;
            while j - i > 0 {
                let alf = (get(&w.knots, i + p + 1, op)? - get(&w.knots, i, op)?)
                    / (ur - get(&w.knots, i, op)?);
                let oma = 1.0 - alf;
                let bet = (get(&w.knots, j + p + 1, op)? - get(&w.knots, j, op)?)
                    / (get(&w.knots, j + p + 1, op)? - ur);
                let omb = 1.0 - bet;
                let c = CPoint::combine2(alf, get(&w.points, i, op)?, oma, get(&rw, ii - 1, op)?);
                set(&mut rw, ii, c, op)?;
                let c = CPoint::combine2(bet, get(&w.points, j, op)?, omb, get(&rw, jj + 1, op)?);
                set(&mut rw, jj, c, op)?;
                i += 1;
                j -= 1;
                ii += 1;
                jj -= 1;
            }

            // Check for disallowed weights.
            if rational {
                i = first;
                j = last;
                let mut wmin = BIGD;
                let mut wmax = SMAD;
                while j - i > 0 {
                    let wi = get(&rw, i - off, op)?.w;
                    let wj = get(&rw, j - off, op)?.w;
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
                if wmin < WEIGHT_MIN || wmax > WEIGHT_MAX {
                    set(&mut w.bounds, r, NOT_REMOVABLE, op)?;
                    run.put_back(&w, false, op)?;
                    continue;
                }
            }

            // Save new control points.
            if (p + s) % 2 != 0 {
                let c = CPoint::combine2(lam, get(&rw, jj + 1, op)?, oml, get(&rw, ii - 1, op)?);
                set(&mut rw, jj + 1, c, op)?;
            }

            i = first;
            j = last;
            while j - i > 0 {
                set(&mut w.points, i, get(&rw, i - off, op)?, op)?;
                set(&mut w.points, j, get(&rw, j - off, op)?, op)?;
                i += 1;
                j -= 1;
            }

            // Shift down some parameters.
            if s == 1 {
                let v = max2(get(&w.errors, r - 1, op)?, get(&w.errors, r, op)?);
                set(&mut w.errors, r - 1, v, op)?;
            }
            if s > 1 {
                let v = get(&w.multiplicity, r, op)? - 1;
                set(&mut w.multiplicity, r - 1, v, op)?;
            }
            for i in r + 1..=m {
                let v = get(&w.bounds, i, op)?;
                set(&mut w.bounds, i - 1, v, op)?;
                let v = get(&w.multiplicity, i, op)?;
                set(&mut w.multiplicity, i - 1, v, op)?;
                let v = get(&w.errors, i, op)?;
                set(&mut w.errors, i - 1, v, op)?;
            }

            // Shift down knots and control points.
            for i in r + 1..=m {
                let v = get(&w.knots, i, op)?;
                set(&mut w.knots, i - 1, v, op)?;
            }
            for i in fout + 1..=n {
                let v = get(&w.points, i, op)?;
                set(&mut w.points, i - 1, v, op)?;
            }

            n -= 1;
            m -= 1;

            // Update error bounds.
            let k = (r - p).max(p + 1);
            let l = n.min(r + p - s);
            for i in k..=l {
                if get(&w.knots, i, op)? != get(&w.knots, i + 1, op)?
                    && get(&w.bounds, i, op)? != NOT_REMOVABLE
                {
                    let e = max_err(&w.points, &w.knots, n, m, i, get(&w.multiplicity, i, op)?)?;
                    set(&mut w.bounds, i, e, op)?;
                    error = None;
                }
            }
            run.put_back(&w, true, op)?;
        }

        // Compact output curve.
        let visited = run.visited();
        if run.n() < self.n() {
            error = None;
        }
        let (points, knots) = run.finish(op)?;
        let out = Curve::new(points, pu, knots)?;

        match error {
            Some(e) => Err(e),
            None => Ok((out, visited)),
        }
    }

    /// Reduces the degree by one when the reduction error stays within `tol`
    /// (`N_CrvReduceDegreeOnce`, algorithm A5.11 of The NURBS Book): Bezier segments
    /// are extracted, reduced and the knots between them removed again, accumulating
    /// error bounds per knot span.
    ///
    /// Errors with the errors of the Bezier reduction, and with the error of
    /// `N_BasisFindAllSpanMaxima` when its failing call was the last one to set
    /// upstream's error flag (see the module deviations).
    pub fn reduce_degree_once(&self, tol: f64) -> Result<DegreeReduction> {
        const OP: &str = "nurbs::crv_tool::p2::Curve::reduce_degree_once";
        let pw = self.cpts();
        let up = self.knots();
        let pu = self.degree();
        let np = sx(self.n(), OP)?;
        let mp = sx(self.m(), OP)?;
        check_short_degree(pu, OP)?;
        let p = sx(pu, OP)?;
        let knt = self.knot_vector()?;

        if pu <= 1 {
            return Ok(DegreeReduction {
                curve: None,
                max_err: 0.0,
            });
        }

        // Adjust tolerance in case of rational curves.
        let rational = self.is_rational();
        let tol = if rational {
            let mm = self.min_max_weights_and_pts();
            (tol * mm.wmin) / (1.0 + mm.pmax)
        } else {
            tol
        };

        let lto = REMOVAL_PARAM_TOL * (get(up, mp, OP)? - get(up, 0, OP)?).abs();

        // Sizes of the reduced curve.
        let s = sx(knt.span_count(pu), OP)?;
        let nq = np - s;
        let qu = pu - 1;
        let q = p - 1;
        let mq = mp - s - 1;

        let mut qw: Vec<CPoint> = storage(nq, OP)?;
        let mut uq: Vec<f64> = storage(mq, OP)?;

        // Get local memory.
        let mut bw: Vec<CPoint> = storage(p, OP)?;
        let mut nw: Vec<CPoint> = storage(p, OP)?;
        let mut alfs: Vec<f64> = storage(p, OP)?;
        let mut omas: Vec<f64> = storage(p, OP)?;
        let mut x: Vec<f64> = storage(3 * p + 2, OP)?;
        let mut e: Vec<f64> = storage(mp, OP)?;
        let mut max: Vec<f64> = storage(p + 1, OP)?;

        // Get degree reduction coefficients.
        let coefs = degree_reduce_coefs(pu)?;

        // Initialize.
        let mut a = p;
        let mut b = p + 1;
        let mut r: isize = -1;
        let mut spn = p + 1;
        let mut cind: isize = 1;
        let mut kind = q + 1;
        let mut mlt = p + 1;
        let mut rfl = true;
        let mut mtol = 0.0;
        let mut lam = 0.0;
        let mut oml = 0.0;
        let mut error: Option<SolidError> = None;

        for i in 0..=q {
            set(&mut uq, i, get(up, a, OP)?, OP)?;
        }
        set(&mut qw, 0, get(pw, 0, OP)?, OP)?;
        for i in 0..=p {
            set(&mut bw, i, get(pw, i, OP)?, OP)?;
        }

        // Loop through the knot vector: extract the i-th Bezier segment, degree
        // reduce it, remove the knot between the i-th and the (i-1)-th segment.
        while b < mp {
            // Get multiplicity of the knot.
            let i0 = spn;
            while spn < mp && get(up, spn, OP)? == get(up, spn + 1, OP)? {
                spn += 1;
            }
            let oldmlt = mlt;
            mlt = spn - i0 + 1;

            // Insert knot to get Bezier segment.
            b = b + mlt - 1;
            let oldr = r;
            r = p - mlt;

            let lbz = if oldr > 0 { (oldr + 2) / 2 } else { 1 };

            if r > 0 {
                // Save the alphas.
                let num = get(up, b, OP)? - get(up, a, OP)?;
                let mut k = p;
                while k > mlt {
                    let al = num / (get(up, a + k, OP)? - get(up, a, OP)?);
                    set(&mut alfs, k - mlt - 1, al, OP)?;
                    set(&mut omas, k - mlt - 1, 1.0 - al, OP)?;
                    k -= 1;
                }

                // Now insert the knot.
                for j in 1..=r {
                    let save = r - j;
                    let s = mlt + j;
                    let mut k = p;
                    while k >= s {
                        let c = CPoint::combine2(
                            get(&alfs, k - s, OP)?,
                            get(&bw, k, OP)?,
                            get(&omas, k - s, OP)?,
                            get(&bw, k - 1, OP)?,
                        );
                        set(&mut bw, k, c, OP)?;
                        k -= 1;
                    }
                    set(&mut nw, save, get(&bw, p, OP)?, OP)?;
                }
            }

            // Now degree reduce the Bezier segment.
            let red = bez_reduce_degree(&bw, pu, &coefs)?;
            error = None;
            let mut dw = red.qw;
            let de = red.err;

            let ea = get(&e, a, OP)? + de;
            set(&mut e, a, ea, OP)?;
            if ea > mtol {
                mtol = ea;
            }
            if ea > tol {
                rfl = false;
                break;
            }

            // Remove the knot UP[a].
            if oldr > 0 {
                let mut first = kind;
                let den = get(up, b, OP)? - get(up, a, OP)?;
                let ua = get(up, a, OP)?;
                let ub = get(up, b, OP)?;
                let mut i: isize = first;

                for (k, last) in (0..oldr).zip(kind..) {
                    i = first;
                    let mut j = last;
                    let mut l = j - kind;

                    while j - i > k {
                        let alf = (ub - get(&uq, i - 1, OP)?) / (ua - get(&uq, i - 1, OP)?);
                        let oma = 1.0 - alf;
                        let bet = (ub - get(&uq, j - k - 1, OP)?) / den;
                        let omb = 1.0 - bet;
                        let c =
                            CPoint::combine2(alf, get(&qw, i - 1, OP)?, oma, get(&qw, i - 2, OP)?);
                        set(&mut qw, i - 1, c, OP)?;
                        let c = CPoint::combine2(bet, get(&dw, l, OP)?, omb, get(&dw, l + 1, OP)?);
                        set(&mut dw, l, c, OP)?;

                        if rational {
                            let wi = get(&qw, i - 1, OP)?.w;
                            let wl = get(&dw, l, OP)?.w;
                            if wi < WEIGHT_MIN
                                || wl < WEIGHT_MIN
                                || wi > WEIGHT_MAX
                                || wl > WEIGHT_MAX
                            {
                                rfl = false;
                                break;
                            }
                        }
                        i += 1;
                        j -= 1;
                        l -= 1;
                    }

                    if !rfl {
                        break;
                    }

                    // Load the knot vector to compute precise error.
                    let kk = a + oldr - k;
                    let ll = kk - (2 * p - k + 1) / 2;
                    let jj = k % 2;
                    let mut c: isize = -1;

                    let ull = get(up, ll, OP)?;
                    for _ in 0..=p {
                        c += 1;
                        set(&mut x, c, ull, OP)?;
                    }
                    for ii in ll + 1..=a - oldmlt {
                        c += 1;
                        set(&mut x, c, get(up, ii, OP)?, OP)?;
                    }
                    for _ in 1..=p - k {
                        c += 1;
                        set(&mut x, c, ua, OP)?;
                    }
                    for _ in kk - ll - jj..=2 * p {
                        c += 1;
                        set(&mut x, c, ub, OP)?;
                    }

                    let knx = KnotVector::new(&x, ux(c, OP)?)?;

                    // Compute the error.
                    let dwv;
                    if j - i < k {
                        let alf = (ua - get(&uq, i - 2, OP)?) / (ub - get(&uq, i - 2, OP)?);
                        let bet = (ua - get(&uq, i - 1, OP)?) / (ub - get(&uq, i - 1, OP)?);
                        let omb = 1.0 - bet;
                        lam = alf / (alf + bet);
                        oml = 1.0 - lam;

                        dwv = dist_cpt_cpt_homo(get(&qw, i - 2, OP)?, get(&dw, l + 1, OP)?);

                        let left = min_max_or_default(&knx, p, pu, lto, &mut error, OP)?;
                        let right = min_max_or_default(&knx, p + 1, pu, lto, &mut error, OP)?;
                        combine_bounds(&mut max, left, right, lam, alf, oml, omb, p, true, OP)?;
                    } else {
                        let alf = (ua - get(&uq, i - 1, OP)?) / (ub - get(&uq, i - 1, OP)?);
                        let oma = 1.0 - alf;
                        let av =
                            CPoint::combine2(alf, get(&dw, l + 1, OP)?, oma, get(&qw, i - 2, OP)?);
                        dwv = dist_cpt_cpt_homo(get(&qw, i - 1, OP)?, av);

                        let (_, mx) = min_max_or_default(&knx, p, pu, lto, &mut error, OP)?;
                        for ii in 0..=p {
                            set(&mut max, ii, get(&mx, ii, OP)?, OP)?;
                        }
                    }

                    for ii in ll..=a {
                        if get(up, ii, OP)? != get(up, ii + 1, OP)? {
                            let v = get(&e, ii, OP)? + dwv * get(&max, ii - ll, OP)?;
                            set(&mut e, ii, v, OP)?;
                            if v > mtol {
                                mtol = v;
                            }
                            if v > tol {
                                rfl = false;
                                break;
                            }
                        }
                    }

                    if !rfl {
                        break;
                    }

                    // Average control points.
                    if j - i < k {
                        let c =
                            CPoint::combine2(lam, get(&dw, l + 1, OP)?, oml, get(&qw, i - 2, OP)?);
                        set(&mut qw, i - 2, c, OP)?;
                    }
                    first -= 1;
                }

                if !rfl {
                    break;
                }
                cind = i - 1;
            }

            // Load knot vector and control points.
            if a != p {
                for _ in 0..q - oldr {
                    set(&mut uq, kind, get(up, a, OP)?, OP)?;
                    kind += 1;
                }
            }
            for i in lbz..=q {
                set(&mut qw, cind, get(&dw, i, OP)?, OP)?;
                cind += 1;
            }

            // Initialize for next pass through.
            if b < mp {
                for i in 0..r {
                    set(&mut bw, i, get(&nw, i, OP)?, OP)?;
                }
                for i in r..=p {
                    set(&mut bw, i, get(pw, b - p + i, OP)?, OP)?;
                }
                a = b;
                b += 1;
                spn += 1;
            } else {
                for i in 0..=q {
                    set(&mut uq, kind + i, get(up, b, OP)?, OP)?;
                }
            }
        }

        if let Some(e) = error {
            return Err(e);
        }
        let curve = if rfl {
            Some(curve(qw, qu, uq, OP)?)
        } else {
            None
        };
        Ok(DegreeReduction {
            curve,
            max_err: mtol,
        })
    }

    /// Reduces the degree as far as possible: repeats
    /// [`Curve::reduce_degree_once`] with the remaining tolerance until a reduction
    /// fails or the accumulated error reaches `tol` (`N_CrvReduceDegree`). Returns the
    /// last successfully reduced curve (a copy of `self` when none succeeded).
    pub fn reduce_degree(&self, tol: f64) -> Result<Curve> {
        // Reduce the degree to as low as possible.
        let mut ctol = 0.0;
        let mut rfl = true;
        let mut cur = self.clone();

        while rfl && ctol < tol {
            let red = cur.reduce_degree_once(tol - ctol)?;
            rfl = red.curve.is_some();
            if let Some(c) = red.curve {
                cur = c;
            }
            ctol += red.max_err;
        }
        Ok(cur)
    }

    /// Removes the degenerate segments, i.e. parameter intervals whose image has arc
    /// length below `tol` (`N_CrvRemoveDegenSegs`): the segments are made Bezier
    /// segments, reparameterised to short parameter lengths and cut out; the
    /// parameterisation changes, the geometry moves by at most `tol`. When the
    /// degenerate segments cover the whole curve only its removable knots are removed
    /// ([`Curve::remove_knots`]).
    ///
    /// Returns `None` (upstream `nr = 0`) for a single-segment curve, a curve without
    /// degenerate segments, or one that is a single degenerate segment.
    ///
    /// Errors with the errors of [`Curve::degen_segs`], knot insertion and knot
    /// removal.
    pub fn remove_degen_segs(&self, tol: f64) -> Result<Option<DegenSegRemoval>> {
        const OP: &str = "nurbs::crv_tool::p2::Curve::remove_degen_segs";
        check_short_degree(self.degree(), OP)?;

        // Only check curves with at least two segments.
        if self.n() <= self.degree() {
            return Ok(None);
        }

        // Find degeneracies.
        let segs = self.degen_segs(tol)?;
        self.remove_segs(segs, tol)
    }

    /// The removal step of [`Curve::remove_degen_segs`] (`N_CrvRemoveDegenSegs`) for the
    /// given segments instead of those [`Curve::degen_segs`] finds at `tol`: `segs` are
    /// parameter intervals `[u1, u2]` from knot to knot, `u1 < u2`, ascending and not
    /// overlapping (touching ones form one run), as [`Curve::degen_segs`] returns them; `tol` bounds the
    /// knot removal of a curve that consecutive segments cover whole. As there, a single
    /// segment that is the whole curve, or a curve of one span, leaves the curve (`None`).
    /// Not upstream as a routine of its own (#21524).
    ///
    /// Errors with `InvalidInput` for segments that are not such intervals, else as
    /// [`Curve::remove_degen_segs`].
    pub(crate) fn remove_segs(
        &self,
        segs: Vec<(f64, f64)>,
        tol: f64,
    ) -> Result<Option<DegenSegRemoval>> {
        const OP: &str = "nurbs::crv_tool::p2::Curve::remove_degen_segs";
        let up = self.knots();
        let mut last = f64::NEG_INFINITY;
        for &(u1, u2) in &segs {
            if !(last <= u1 && u1 < u2 && up.contains(&u1) && up.contains(&u2)) {
                return Err(SolidError::InvalidInput {
                    operation: "nurbs::crv_tool::p2::Curve::remove_segs",
                    reason: "segments must run from knot to knot, ascending and disjoint",
                });
            }
            last = u2;
        }
        let pu = self.degree();
        check_short_degree(pu, OP)?;
        let p = sx(pu, OP)?;
        let np = sx(self.n(), OP)?;
        let mp = sx(self.m(), OP)?;

        // Only check curves with at least two segments.
        if np <= p {
            return Ok(None);
        }

        let mut segs: Vec<[f64; 2]> = segs.into_iter().map(|(a, b)| [a, b]).collect();
        let ns = sx(segs.len(), OP)? - 1;
        if ns < 0 {
            return Ok(None);
        }

        let up0 = get(up, 0, OP)?;
        let upm = get(up, mp, OP)?;
        let sg = |segs: &[[f64; 2]], i: isize, k: usize| -> Result<f64> {
            get(segs, i, OP)?.get(k).copied().ok_or_else(|| oob(OP))
        };
        let sgs = |segs: &mut [[f64; 2]], i: isize, k: usize, v: f64| -> Result<()> {
            let slot = usize::try_from(i)
                .ok()
                .and_then(|i| segs.get_mut(i))
                .and_then(|s| s.get_mut(k))
                .ok_or_else(|| oob(OP))?;
            *slot = v;
            Ok(())
        };
        // Contiguous degenerate segments from `ii` on: index of the last one.
        let run_end = |segs: &[[f64; 2]], ii: isize| -> Result<isize> {
            let mut jj = ii;
            while jj < ns {
                if sg(segs, jj, 1)? != sg(segs, jj + 1, 0)? {
                    break;
                }
                jj += 1;
            }
            Ok(jj)
        };

        if ns == 0 && sg(&segs, 0, 0)? == up0 && sg(&segs, 0, 1)? == upm {
            return Ok(None);
        }

        // There are degenerate segments to be removed.
        let dlen = 0.00005 * (upm - up0);
        let removed = ux(ns + 1, OP)?;

        // Work on a copy of the curve.
        let mut cur = self.clone();

        // Make segments to be removed into Beziers and reparameterize so that their
        // parameter lengths are small.
        let mut ii: isize = 0;
        while ii <= ns {
            let jj = run_end(&segs, ii)?;

            // Special case out contiguous segments equal entire curve.
            if sg(&segs, ii, 0)? == up0 && sg(&segs, jj, 1)? == upm {
                // Just remove internal knots.
                let curve = cur.remove_knots(tol)?;
                return Ok(Some(DegenSegRemoval { curve, removed }));
            }

            // Make sure the segment ends are p-multiplicity knots.
            let a0 = sg(&segs, ii, 0)?;
            let (_, mult1) = cur.knot_vector()?.find_span_and_mult(pu, a0, Side::Left)?;
            if mult1 < pu {
                cur = cur.insert_knot(a0, pu - mult1)?;
            }
            let b1 = sg(&segs, jj, 1)?;
            let (_, mult2) = cur.knot_vector()?.find_span_and_mult(pu, b1, Side::Left)?;
            if mult2 < pu {
                cur = cur.insert_knot(b1, pu - mult2)?;
            }

            let mq = sx(cur.m(), OP)?;
            let du = sg(&segs, jj, 1)? - sg(&segs, ii, 0)?;

            if du > dlen {
                // Reparameterize.
                let uq0 = get(cur.knots(), 0, OP)?;
                if sg(&segs, ii, 0)? == uq0 {
                    // Segment at start.
                    let span2 = sx(
                        cur.knot_vector()?
                            .find_span(pu, sg(&segs, jj, 1)?, Side::Right)?,
                        OP,
                    )? + 1;
                    let uq = cur.knots_mut();

                    let u2 = get(uq, 0, OP)? + dlen;
                    let d2 = dlen / du;

                    for kk in ii..jj {
                        let u0 = get(uq, 0, OP)?;
                        let v = d2 * (sg(&segs, kk, 1)? - u0) + u0;
                        sgs(&mut segs, kk, 1, v)?;
                        let v = d2 * (sg(&segs, kk + 1, 0)? - u0) + u0;
                        sgs(&mut segs, kk + 1, 0, v)?;
                    }

                    for kk in p + 1..span2 {
                        let u0 = get(uq, 0, OP)?;
                        set(uq, kk, d2 * (get(uq, kk, OP)? - u0) + u0, OP)?;
                    }

                    let d3 = (get(uq, mq, OP)? - u2) / (get(uq, mq, OP)? - sg(&segs, jj, 1)?);

                    for kk in jj + 1..=ns {
                        let sj = sg(&segs, jj, 1)?;
                        let v = d3 * (sg(&segs, kk, 0)? - sj) + u2;
                        sgs(&mut segs, kk, 0, v)?;
                        if sg(&segs, kk, 1)? != get(uq, mq, OP)? {
                            let v = d3 * (sg(&segs, kk, 1)? - sj) + u2;
                            sgs(&mut segs, kk, 1, v)?;
                        }
                    }

                    for kk in span2 + p..mq - p {
                        let v = d3 * (get(uq, kk, OP)? - get(uq, span2, OP)?) + u2;
                        set(uq, kk, v, OP)?;
                    }

                    sgs(&mut segs, jj, 1, u2)?;

                    for kk in 0..p {
                        set(uq, span2 + kk, u2, OP)?;
                    }
                } else if sg(&segs, jj, 1)? == get(cur.knots(), mq, OP)? {
                    // Segment at end.
                    let span1 = sx(
                        cur.knot_vector()?
                            .find_span(pu, sg(&segs, ii, 0)?, Side::Left)?,
                        OP,
                    )?;
                    let uq = cur.knots_mut();

                    let u2 = get(uq, mq, OP)? - dlen;
                    let d2 = dlen / du;

                    for kk in ii..jj {
                        let us = get(uq, span1, OP)?;
                        let v = d2 * (sg(&segs, kk, 1)? - us) + u2;
                        sgs(&mut segs, kk, 1, v)?;
                        let v = d2 * (sg(&segs, kk + 1, 0)? - us) + u2;
                        sgs(&mut segs, kk + 1, 0, v)?;
                    }

                    for kk in span1 + 1..mq - p {
                        let v = d2 * (get(uq, kk, OP)? - get(uq, span1, OP)?) + u2;
                        set(uq, kk, v, OP)?;
                    }

                    let d3 = (u2 - get(uq, 0, OP)?) / (get(uq, span1, OP)? - get(uq, 0, OP)?);

                    for kk in 0..ii {
                        let u0 = get(uq, 0, OP)?;
                        let v = d3 * (sg(&segs, kk, 1)? - u0) + u0;
                        sgs(&mut segs, kk, 1, v)?;
                        if sg(&segs, kk, 0)? != u0 {
                            let v = d3 * (sg(&segs, kk, 0)? - u0) + u0;
                            sgs(&mut segs, kk, 0, v)?;
                        }
                    }

                    for kk in p + 1..=span1 - p {
                        let u0 = get(uq, 0, OP)?;
                        set(uq, kk, d3 * (get(uq, kk, OP)? - u0) + u0, OP)?;
                    }

                    sgs(&mut segs, ii, 0, u2)?;

                    for kk in 0..p {
                        set(uq, span1 - kk, u2, OP)?;
                    }
                } else {
                    // Internal segment.
                    let knt = cur.knot_vector()?;
                    let span1 = sx(knt.find_span(pu, sg(&segs, ii, 0)?, Side::Left)?, OP)?;
                    let span2 = sx(knt.find_span(pu, sg(&segs, jj, 1)?, Side::Right)?, OP)? + 1;
                    let uq = cur.knots_mut();

                    let d1 = 0.5 * (sg(&segs, ii, 0)? + sg(&segs, jj, 1)?);
                    let u1 = d1 - 0.499 * dlen;
                    let u2 = d1 + 0.499 * dlen;
                    let d2 = (u2 - u1) / du;

                    for kk in ii..jj {
                        let us = get(uq, span1, OP)?;
                        let v = d2 * (sg(&segs, kk, 1)? - us) + u1;
                        sgs(&mut segs, kk, 1, v)?;
                        let v = d2 * (sg(&segs, kk + 1, 0)? - us) + u1;
                        sgs(&mut segs, kk + 1, 0, v)?;
                    }

                    for kk in span1 + 1..span2 {
                        let v = d2 * (get(uq, kk, OP)? - get(uq, span1, OP)?) + u1;
                        set(uq, kk, v, OP)?;
                    }

                    let d3 = (u1 - get(uq, 0, OP)?) / (get(uq, span1, OP)? - get(uq, 0, OP)?);

                    for kk in 0..ii {
                        let u0 = get(uq, 0, OP)?;
                        let v = d3 * (sg(&segs, kk, 1)? - u0) + u0;
                        sgs(&mut segs, kk, 1, v)?;
                        if sg(&segs, kk, 0)? != u0 {
                            let v = d3 * (sg(&segs, kk, 0)? - u0) + u0;
                            sgs(&mut segs, kk, 0, v)?;
                        }
                    }

                    for kk in p + 1..=span1 - p {
                        let u0 = get(uq, 0, OP)?;
                        set(uq, kk, d3 * (get(uq, kk, OP)? - u0) + u0, OP)?;
                    }

                    sgs(&mut segs, ii, 0, u1)?;

                    for kk in 0..p {
                        set(uq, span1 - kk, u1, OP)?;
                    }

                    let d3 = (get(uq, mq, OP)? - u2) / (get(uq, mq, OP)? - sg(&segs, jj, 1)?);

                    for kk in jj + 1..=ns {
                        let sj = sg(&segs, jj, 1)?;
                        let v = d3 * (sg(&segs, kk, 0)? - sj) + u2;
                        sgs(&mut segs, kk, 0, v)?;
                        if sg(&segs, kk, 1)? != get(uq, mq, OP)? {
                            let v = d3 * (sg(&segs, kk, 1)? - sj) + u2;
                            sgs(&mut segs, kk, 1, v)?;
                        }
                    }

                    for kk in span2 + p..mq - p {
                        let v = d3 * (get(uq, kk, OP)? - get(uq, span2, OP)?) + u2;
                        set(uq, kk, v, OP)?;
                    }

                    sgs(&mut segs, jj, 1, u2)?;

                    for kk in 0..p {
                        set(uq, span2 + kk, u2, OP)?;
                    }
                }
            }

            ii = jj + 1;
        }

        // Now remove the degenerate segments. There are two cases: interior segments
        // vs. end segments.
        ii = 0;
        while ii <= ns {
            let jj = run_end(&segs, ii)?;

            // Get local notation.
            let mut nq = sx(cur.n(), OP)?;
            let mut mq = sx(cur.m(), OP)?;

            // Now remove the segment.
            if sg(&segs, ii, 0)? == up0 {
                // Start segment.
                let span2 = sx(
                    cur.knot_vector()?
                        .find_span(pu, sg(&segs, jj, 1)?, Side::Right)?,
                    OP,
                )?;
                let mut uq = cur.knots().to_vec();
                let mut qw = cur.cpts().to_vec();

                let mut k1 = p + 1;
                for kk in span2 + p + 1..=mq {
                    let v = get(&uq, kk, OP)?;
                    set(&mut uq, k1, v, OP)?;
                    k1 += 1;
                }
                realloc(&mut uq, k1 - 1, OP)?;

                k1 = 1;
                for kk in span2 + 1..=nq {
                    let v = get(&qw, kk, OP)?;
                    set(&mut qw, k1, v, OP)?;
                    k1 += 1;
                }
                realloc(&mut qw, k1 - 1, OP)?;
                cur = curve(qw, pu, uq, OP)?;
            } else if sg(&segs, jj, 1)? == upm {
                // End segment.
                let span1 = sx(
                    cur.knot_vector()?
                        .find_span(pu, sg(&segs, ii, 0)?, Side::Left)?,
                    OP,
                )? + 1;
                let mut uq = cur.knots().to_vec();
                let mut qw = cur.cpts().to_vec();

                let um = get(&uq, mq, OP)?;
                for k1 in span1 - p..=span1 {
                    set(&mut uq, k1, um, OP)?;
                }
                realloc(&mut uq, span1, OP)?;

                let v = get(&qw, nq, OP)?;
                set(&mut qw, nq - mq + span1, v, OP)?;
                realloc(&mut qw, nq - mq + span1, OP)?;
                cur = curve(qw, pu, uq, OP)?;
            } else {
                // Interior segment.
                let u2 = 0.5 * (sg(&segs, ii, 0)? + sg(&segs, jj, 1)?);
                let (_, mult2) = cur.knot_vector()?.find_span_and_mult(pu, u2, Side::Left)?;
                if mult2 < pu {
                    cur = cur.insert_knot(u2, pu - mult2)?;
                    nq = sx(cur.n(), OP)?;
                    mq = sx(cur.m(), OP)?;
                }

                let knt = cur.knot_vector()?;
                let span1 = sx(knt.find_span(pu, sg(&segs, ii, 0)?, Side::Left)?, OP)?;
                let span2 = sx(knt.find_span(pu, u2, Side::Left)?, OP)?;
                let span3 = sx(knt.find_span(pu, sg(&segs, jj, 1)?, Side::Left)?, OP)?;
                let mut uq = cur.knots().to_vec();
                let mut qw = cur.cpts().to_vec();

                let mut k1 = span1 - p + 1;
                for _ in 0..p {
                    set(&mut uq, k1, u2, OP)?;
                    k1 += 1;
                }
                for kk in span3 + 1..=mq {
                    let v = get(&uq, kk, OP)?;
                    set(&mut uq, k1, v, OP)?;
                    k1 += 1;
                }
                realloc(&mut uq, k1 - 1, OP)?;

                k1 = span1 - p;
                let v = get(&qw, span2 - p, OP)?;
                set(&mut qw, k1, v, OP)?;
                k1 += 1;
                for kk in span3 - p + 1..=nq {
                    let v = get(&qw, kk, OP)?;
                    set(&mut qw, k1, v, OP)?;
                    k1 += 1;
                }
                realloc(&mut qw, k1 - 1, OP)?;
                cur = curve(qw, pu, uq, OP)?;
            }

            ii = jj + 1;
        }

        Ok(Some(DegenSegRemoval {
            curve: cur,
            removed,
        }))
    }
}

/// Elevates every curve to the highest degree of the set (upstream loop shared by
/// the `N_CrvsMakeCompatible*` routines).
fn elevate_to_common_degree(curves: &mut [Curve]) -> Result<usize> {
    // Get highest degree.
    let mut ph = curves.first().map_or(0, Curve::degree);
    for c in curves.iter().skip(1) {
        let p = c.degree();
        if p > ph {
            ph = p;
        }
    }

    // Elevate the degrees.
    for c in curves.iter_mut() {
        let t = ph - c.degree();
        if t > 0 {
            *c = c.elevate_degree(t)?;
        }
    }
    Ok(ph)
}

/// Merges the knot vectors with `merge` (which may move knots in place, as upstream
/// does through the curves' own knot vectors) and refines each curve with its new
/// knots.
fn merge_and_refine(
    curves: &mut [Curve],
    merge: impl FnOnce(&mut [Vec<f64>]) -> Result<Vec<Vec<f64>>>,
    mut trace: Option<&mut [EntryKnots]>,
    mut maps: Option<&mut [Option<KnotMap>]>,
) -> Result<()> {
    // Merge knot vectors.
    let mut knots: Vec<Vec<f64>> = curves.iter().map(|c| c.knots().to_vec()).collect();
    // (the maps: the vectors before the merge moves them, index for index)
    let before = maps.is_some().then(|| knots.clone());
    let merged = merge(&mut knots);
    for (c, u) in curves.iter_mut().zip(&knots) {
        for (dst, src) in c.knots_mut().iter_mut().zip(u) {
            *dst = *src;
        }
    }
    if let Some(t) = trace.as_deref_mut() {
        EntryKnots::observe(t, curves);
    }
    if let (Some(m), Some(before)) = (maps.as_deref_mut(), &before) {
        for ((map, b), c) in m.iter_mut().zip(before).zip(curves.iter()) {
            KnotMap::follow(map, KnotMap::positional(b, c.knots()));
        }
    }
    let knx = merged?;

    // Refine curves.
    for (i, (c, x)) in curves.iter_mut().zip(&knx).enumerate() {
        if !x.is_empty() {
            *c = c.refine(x)?;
            if let Some(e) = trace.as_deref_mut().and_then(|t| t.get_mut(i)) {
                e.live = false;
            }
        }
    }
    // refinement inserts knots and moves none: each mapped knot is still the curve's
    if let Some(m) = maps {
        for (map, c) in m.iter_mut().zip(curves.iter()) {
            KnotMap::follow(map, Some(KnotMap::identity(c.knots())));
        }
    }
    Ok(())
}

/// Where each distinct knot of a curve went in [`make_compatible_knot_tol_mapped`]: the
/// pairs (knot on entry, the value it holds in the compatible knot vector), in the entry
/// order, compared bit for bit. Read off the steps' own knot vectors, never computed
/// again: the reparametrisation and the merge rewrite a curve's knot vector index for
/// index; a degree elevation keeps the distinct values (checked); a refinement only
/// inserts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KnotMap(pub(crate) Vec<(f64, f64)>);

impl KnotMap {
    /// The distinct values of `knots` (consecutive repeats once), in order.
    fn distinct(knots: &[f64]) -> Vec<f64> {
        let mut out: Vec<f64> = Vec::new();
        for &k in knots {
            if out.last().is_none_or(|l| l.to_bits() != k.to_bits()) {
                out.push(k);
            }
        }
        out
    }

    /// Each distinct value of `knots` to itself.
    pub(crate) fn identity(knots: &[f64]) -> Self {
        KnotMap(Self::distinct(knots).into_iter().map(|k| (k, k)).collect())
    }

    /// The map `before[i] -> after[i]` of a rewrite in place, when every distinct value of
    /// `before` goes to one value; `None` otherwise (the vectors' lengths differ, or one
    /// value went to two).
    pub(crate) fn positional(before: &[f64], after: &[f64]) -> Option<Self> {
        if before.len() != after.len() {
            return None;
        }
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (&b, &a) in before.iter().zip(after) {
            match out.iter().find(|(x, _)| x.to_bits() == b.to_bits()) {
                Some(&(_, y)) if y.to_bits() != a.to_bits() => return None,
                Some(_) => {}
                None => out.push((b, a)),
            }
        }
        Some(KnotMap(out))
    }

    /// The value `v` went to, bit for bit.
    #[must_use]
    pub(crate) fn get(&self, v: f64) -> Option<f64> {
        self.0
            .iter()
            .find(|(x, _)| x.to_bits() == v.to_bits())
            .map(|&(_, y)| y)
    }

    /// `map` followed by `next` (`None` when either is, or a value `map` gives is not one
    /// `next` takes).
    pub(crate) fn follow(map: &mut Option<KnotMap>, next: Option<KnotMap>) {
        *map = match (map.take(), next) {
            (Some(m), Some(n)) => {
                m.0.iter()
                    .map(|&(x, y)| n.get(y).map(|z| (x, z)))
                    .collect::<Option<Vec<_>>>()
                    .map(KnotMap)
            }
            _ => None,
        };
    }
}

/// The knot storage a curve had on entry to [`make_compatible_knot_tol_traced`], as
/// upstream's in-place writes leave it: `N_CrvReparamToInterval` and the knot merging
/// write into the curve's current knot array, while a degree elevation or a
/// refinement gives the curve a new one (the entry array then keeps its contents).
/// Callers whose curve shares its knot array with another object (upstream
/// `N_CrvFromCPolygonAndKnotVector` over a surface's knot vector) see these writes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EntryKnots {
    /// Contents of the entry storage.
    pub(crate) knots: Vec<f64>,
    /// The curve still uses its entry storage.
    pub(crate) live: bool,
}

impl EntryKnots {
    /// Copies the current knots of every curve still using its entry storage.
    fn observe(trace: &mut [EntryKnots], curves: &[Curve]) {
        for (e, c) in trace.iter_mut().zip(curves) {
            if e.live {
                e.knots = c.knots().to_vec();
            }
        }
    }
}

/// Makes a set of curves compatible in place: the same rationality and dimension,
/// the same (highest) degree and the same knot vector (`N_CrvsMakeCompatibleKnotTol`).
///
/// When the parameter ranges differ (by more than `1e-12`) all curves are first
/// reparameterised to `[0, 1]`. Knots closer than `knot_tol` count as one;
/// `knot_tol = 0` means `0.001` after rescaling, else a thousandth of the first
/// curve's range, and any tolerance up to `1e-8` merges with
/// [`compatible_knot_array`].
///
/// Errors with `InvalidInput` for an empty set, with the errors of degree
/// elevation, knot merging and refinement (the curves keep the changes made before).
pub fn make_compatible_knot_tol(curves: &mut [Curve], knot_tol: f64) -> Result<()> {
    make_compatible_knot_tol_traced(curves, knot_tol).map(|_| ())
}

/// [`make_compatible_knot_tol`], also returning what upstream's in-place writes leave
/// in each curve's entry knot storage ([`EntryKnots`]).
pub(crate) fn make_compatible_knot_tol_traced(
    curves: &mut [Curve],
    knot_tol: f64,
) -> Result<Vec<EntryKnots>> {
    make_compatible_knot_tol_mapped(curves, knot_tol, None)
}

/// [`make_compatible_knot_tol_traced`], also composing into `maps` (one per curve, when
/// given) where each knot went ([`KnotMap`]; `None` where a step breaks the pairing). The
/// curves are made exactly as without `maps`: the maps only read the steps' knot vectors.
pub(crate) fn make_compatible_knot_tol_mapped(
    curves: &mut [Curve],
    knot_tol: f64,
    maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Vec<EntryKnots>> {
    make_compatible_mapped(curves, Some(knot_tol), false, maps)
}

/// Makes the curves compatible without snapping distinct knots to each other.
pub(crate) fn make_compatible_knots_mapped(
    curves: &mut [Curve],
    maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Vec<EntryKnots>> {
    make_compatible_mapped(curves, None, false, maps)
}

/// [`make_compatible_knots_mapped`] at the kernel's knot resolution (not upstream, SolidCraft
/// #15863): the curves get the union of their distinct knots, except that knots of different
/// curves closer than `EFF_ZERO_PARAM` become the least of them
/// ([`compatible_knot_vectors_resolved`]). A B-spline surface keeps no two distinct knots that
/// close (its knot fix-up spreads them apart and keeps the control points), so a skin made on
/// these knots keeps them, and `maps` say where they are. A curve whose knot moves changes by
/// as little as a knot move under that resolution can change it; equal knots keep their bits,
/// so curves whose knots are equal or that far apart are made exactly as
/// [`make_compatible_knots_mapped`] makes them.
pub(crate) fn make_compatible_knots_resolved_mapped(
    curves: &mut [Curve],
    maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Vec<EntryKnots>> {
    make_compatible_mapped(curves, None, true, maps)
}

/// The full breaks of `c` between the ends of its domain, in order: the knots repeated as
/// often as its degree or more, where two pieces of it meet that share only a point.
fn full_breaks(c: &Curve) -> Vec<f64> {
    let (us, ue) = c.param_bounds();
    let full = c.degree().max(1);
    c.knots()
        .chunk_by(|a, b| a.to_bits() == b.to_bits())
        .filter(|run| run.len() >= full)
        .filter_map(|run| run.first().copied())
        .filter(|&k| us < k && k < ue)
        .collect()
}

/// Gives full breaks ([`full_breaks`]) of different curves that lie within a thousandth of the
/// range of each other one parameter, the least of them, and leaves every curve the curve it was
/// (not upstream, tangency-labs/solidcraft#34056). The pieces on both sides of a full break share
/// only its point, so each piece's knots may be stretched to end where the break goes, control
/// points untouched: the same points at other parameters. Knots that are not full breaks go
/// along with their piece; moving one of them against its neighbours would change the curve.
///
/// A skin needs it, because its rows blend the curves' homogeneous points. At a full break the
/// homogeneous derivative of a curve through `P` may jump by `d (P, 1)`, `d` the jump of the
/// weight's derivative, as an arc's does where two of its quadratics meet with one tangent. Where
/// every curve has the break at one parameter with the same `d`, the blend jumps by `d (S, 1)`
/// at its own point `S`, and its tangent goes straight on. Where one curve has it a hair before
/// the others, the blend jumps there by a multiple of `(P, 1)`, towards that curve: the skin has
/// two creases a hair apart, however small the hair. Curves with corners give it two edges there
/// for one.
///
/// A thousandth of the range is the distance at which [`make_compatible_knot_tol`] takes knots
/// for one by default, so breaks that close pair up as they do in a skin made with it. Breaks
/// farther apart stay where they are. They are taken from the least up, each time with the ones
/// within that distance of the least, so of three in a row the first two may pair and the third
/// stay; two breaks of one curve never become one. Simple knots that two curves had in common may
/// part when their pieces are stretched differently, which gives the skin more knots and no crease.
/// Curves whose parameter ranges differ are first
/// reparameterised to `[0, 1]`; `maps` follow each knot, as in
/// [`make_compatible_knot_tol_mapped`].
///
/// # Errors
///
/// Those of the reparameterisation and of [`compatible_knot_vectors_resolved`].
pub(crate) fn share_full_breaks(
    curves: &mut [Curve],
    mut maps: Option<&mut [Option<KnotMap>]>,
) -> Result<()> {
    let Some((us, ue)) = curves.first().map(Curve::param_bounds) else {
        return Ok(());
    };
    let mut rewrite =
        |i: usize, c: &mut Curve, edit: &mut dyn FnMut(&mut Curve) -> Result<()>| -> Result<()> {
            let before = maps.is_some().then(|| c.knots().to_vec());
            edit(c)?;
            if let (Some(m), Some(b)) = (maps.as_deref_mut().and_then(|m| m.get_mut(i)), before) {
                KnotMap::follow(m, KnotMap::positional(&b, c.knots()));
            }
            Ok(())
        };
    let differ = curves.iter().any(|c| c.param_bounds() != (us, ue));
    if differ {
        for (i, c) in curves.iter_mut().enumerate() {
            rewrite(i, c, &mut |c| c.reparam_to_interval(UNIT_SPAN))?;
        }
    }
    let (us, ue) = if differ { (0.0, 1.0) } else { (us, ue) };
    // each curve's breaks with its ends, which stay
    let from: Vec<Vec<f64>> = curves
        .iter()
        .map(|c| {
            let inner = full_breaks(c);
            std::iter::once(us)
                .chain(inner)
                .chain(std::iter::once(ue))
                .collect()
        })
        .collect();
    let mut to = from.clone();
    compatible_knot_vectors_resolved(&mut to, (ue - us) / 1000.0)?;
    for (i, (c, (from, to))) in curves.iter_mut().zip(from.iter().zip(&to)).enumerate() {
        if from == to {
            continue;
        }
        let moved: Vec<f64> = c.knots().iter().map(|&k| stretched(k, from, to)).collect();
        // two knots rounded into one would take a continuity from the curve: it keeps its own
        if KnotMap::distinct(&moved).len() != KnotMap::distinct(c.knots()).len() {
            continue;
        }
        rewrite(i, c, &mut |c| {
            for (k, m) in c.knots_mut().iter_mut().zip(&moved) {
                *k = *m;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// Where `k` goes when the breaks `from` go to `to` (both in order, as many of each) and
/// everything between two breaks is stretched with them: a break goes exactly to its own, and
/// what lies between two breaks that stay, or outside them all, stays.
fn stretched(k: f64, from: &[f64], to: &[f64]) -> f64 {
    for (f, t) in from.windows(2).zip(to.windows(2)) {
        let (&[f0, f1], &[t0, t1]) = (f, t) else {
            continue;
        };
        if k == f0 {
            return t0;
        }
        if k == f1 {
            return t1;
        }
        if f0 < k && k < f1 {
            if (f0, f1) == (t0, t1) {
                return k;
            }
            return (t0 + (k - f0) * ((t1 - t0) / (f1 - f0))).max(t0).min(t1);
        }
    }
    k
}

/// The compatibility of [`make_compatible_knot_tol_mapped`] (`knot_tol`),
/// [`make_compatible_knots_mapped`] (none) and [`make_compatible_knots_resolved_mapped`]
/// (none, `resolved`).
fn make_compatible_mapped(
    curves: &mut [Curve],
    mut knot_tol: Option<f64>,
    resolved: bool,
    mut maps: Option<&mut [Option<KnotMap>]>,
) -> Result<Vec<EntryKnots>> {
    const OP: &str = "nurbs::crv_tool::p2::make_compatible_knot_tol";
    let mut trace: Vec<EntryKnots> = curves
        .iter()
        .map(|c| EntryKnots {
            knots: c.knots().to_vec(),
            live: true,
        })
        .collect();
    if curves.is_empty() {
        return Err(oob(OP));
    }

    // Make curve definitions compatible.
    make_rat_compatible(curves);

    // If necessary, scale knot vectors to the unit interval.
    let (us, ue) = curves.first().ok_or_else(|| oob(OP))?.param_bounds();

    // Remember if any curve's parameter bounds are not equal.
    let differ = curves.iter().skip(1).any(|c| {
        let (u1, u2) = c.param_bounds();
        if knot_tol.is_none() {
            (u1, u2) != (us, ue)
        } else {
            (u1 - us).abs() > 1.0e-12 || (u2 - ue).abs() > 1.0e-12
        }
    });

    // When any curve's parameter bounds are not equal, scale all curves to the unit
    // interval.
    if differ {
        for (i, c) in curves.iter_mut().enumerate() {
            let before = maps.is_some().then(|| c.knots().to_vec());
            c.reparam_to_interval(UNIT_SPAN)?;
            if let (Some(m), Some(b)) = (maps.as_deref_mut().and_then(|m| m.get_mut(i)), before) {
                KnotMap::follow(m, KnotMap::positional(&b, c.knots()));
            }
        }
        if knot_tol == Some(0.0) {
            knot_tol = Some(0.001);
        }
        EntryKnots::observe(&mut trace, curves);
    }

    if knot_tol == Some(0.0) {
        // Set the knot tolerance to 0.001 of the curve domain.
        knot_tol = Some((ue - us) / 1000.0);
    }

    let degrees: Vec<usize> = curves.iter().map(Curve::degree).collect();
    let before: Option<Vec<Vec<f64>>> = maps
        .is_some()
        .then(|| curves.iter().map(|c| c.knots().to_vec()).collect());
    elevate_to_common_degree(curves)?;
    // a degree elevation keeps the distinct knot values (only multiplicities grow): the
    // identity, where the values are the same bit for bit
    if let (Some(m), Some(before)) = (maps.as_deref_mut(), &before) {
        for ((map, b), c) in m.iter_mut().zip(before).zip(curves.iter()) {
            let kept = KnotMap::distinct(b)
                .iter()
                .map(|v| v.to_bits())
                .eq(KnotMap::distinct(c.knots()).iter().map(|v| v.to_bits()));
            KnotMap::follow(map, kept.then(|| KnotMap::identity(c.knots())));
        }
    }
    for ((e, c), p) in trace.iter_mut().zip(curves.iter()).zip(&degrees) {
        if c.degree() != *p {
            e.live = false;
        }
    }

    match knot_tol {
        None if resolved => merge_and_refine(
            curves,
            |k| compatible_knot_vectors_resolved(k, EFF_ZERO_PARAM),
            Some(&mut trace),
            maps,
        )?,
        None => merge_and_refine(
            curves,
            compatible_knot_vectors_exact,
            Some(&mut trace),
            maps,
        )?,
        Some(tol) if tol <= COMPATIBLE_KNOT_TOL => {
            merge_and_refine(curves, compatible_knot_array, Some(&mut trace), maps)?;
        }
        Some(tol) => merge_and_refine(
            curves,
            |k| compatible_knot_vectors_to_tol(k, tol),
            Some(&mut trace),
            maps,
        )?,
    }
    Ok(trace)
}

/// Elevate degrees and insert the exact union of knots, without clustering nearby knots.
/// Polynomial curves receive unit homogeneous weights when a rational curve is present.
/// Parameter domains are mapped affinely to a common interval when necessary.
///
/// Errors are the same as [`make_compatible_knot_tol`].
pub fn make_compatible_exact(curves: &mut [Curve]) -> Result<()> {
    make_compatible_mapped(curves, None, false, None).map(|_| ())
}

/// [`make_compatible_knot_tol`] with the default knot tolerance `0`
/// (`N_CrvsMakeCompatible`).
pub fn make_compatible(curves: &mut [Curve]) -> Result<()> {
    make_compatible_knot_tol(curves, 0.0)
}

/// Makes a set of curves compatible in place like [`make_compatible_knot_tol`], with
/// `tol` both for the parameter range check and as the knot merging tolerance
/// (`N_CrvsMakeCompatibleAdjKnots`). Before merging, a curve whose last interior
/// knot lies within `tol` of the (smallest) end parameter has that knot removed
/// (with unlimited tolerance), so every last span is longer than `tol`.
///
/// Errors with `InvalidInput` for an empty set, [`NurbsFailure::Input`] when that knot
/// would have to be removed from a Bezier curve, and with the errors of degree
/// elevation, knot removal, knot merging and refinement (the curves keep the
/// changes made before).
pub fn make_compatible_adj_knots(curves: &mut [Curve], tol: f64) -> Result<()> {
    const OP: &str = "nurbs::crv_tool::p2::make_compatible_adj_knots";
    if curves.is_empty() {
        return Err(oob(OP));
    }

    // Make curve definitions compatible.
    make_rat_compatible(curves);

    // Scale knot vectors to the unit interval if necessary.
    let (ul, ur) = curves.first().ok_or_else(|| oob(OP))?.param_bounds();
    let mut dd = ur;
    let mut scale = false;
    for c in curves.iter().skip(1) {
        let (u0, um) = c.param_bounds();
        if (u0 - ul).abs() > tol || (um - ur).abs() > tol {
            scale = true;
            break;
        }
        if um < dd {
            dd = um;
        }
    }

    if scale {
        for c in curves.iter_mut() {
            c.reparam_to_interval(UNIT_SPAN)?;
        }
        dd = 1.0;
    }

    let ph = elevate_to_common_degree(curves)?;

    // Ensure that the last span in all knot vectors has length greater than tol.
    let phs = sx(ph, OP)?;
    for c in curves.iter_mut() {
        let m = sx(c.m(), OP)?;
        let v = get(c.knots(), m - phs - 1, OP)?;
        if dd - v <= tol {
            // Must remove this knot.
            if m == 2 * phs + 1 {
                return Err(SolidError::nurbs(OP, NurbsFailure::Input));
            }
            *c = c.remove_knot(v, ph, BIGD)?.curve;
        }
    }

    merge_and_refine(
        curves,
        |k| compatible_knot_vectors_to_tol(k, tol),
        None,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::knot_removal::{curve_bits, rippled};
    use crate::nurbs::math::NOW;

    fn pt(x: f64, y: f64, z: f64) -> CPoint {
        CPoint::new(x, y, z, NOW)
    }

    /// A polyline of degree 1 through `xs` (on the x axis) with knots `u`.
    fn polyline(xs: &[f64], u: Vec<f64>) -> Curve {
        Curve::new(xs.iter().map(|&x| pt(x, 0.0, 0.0)).collect(), 1, u).unwrap()
    }

    /// The maps of a set made compatible: identities on entry, as the skin starts them.
    fn mapped(curves: &mut [Curve], tol: f64) -> Vec<Option<KnotMap>> {
        let mut maps: Vec<Option<KnotMap>> = curves
            .iter()
            .map(|c| Some(KnotMap::identity(c.knots())))
            .collect();
        make_compatible_knot_tol_mapped(curves, tol, Some(&mut maps)).unwrap();
        maps
    }

    /// The reparametrisation's map: knots on [0, 2] go to [0, 1] as the curve's own knot
    /// vector says, and every mapped value is a knot of the compatible vector.
    #[test]
    fn the_map_follows_the_reparametrisation() {
        let mut cs = [
            polyline(&[0.0, 1.0, 2.0], vec![0.0, 0.0, 0.5, 1.0, 1.0]),
            polyline(&[0.0, 1.0, 2.0], vec![0.0, 0.0, 1.0, 2.0, 2.0]),
        ];
        let maps = mapped(&mut cs, 0.0);
        let b = maps[1].as_ref().unwrap();
        assert_eq!(b.get(0.0), Some(0.0));
        assert_eq!(b.get(1.0), Some(0.5));
        assert_eq!(b.get(2.0), Some(1.0));
        for (m, c) in maps.iter().zip(&cs) {
            for &(_, v) in &m.as_ref().unwrap().0 {
                assert!(c.knots().iter().any(|k| k.to_bits() == v.to_bits()), "{v}");
            }
        }
    }

    /// The merge's map: knots within the tolerance go to one value, the one the curves'
    /// compatible vector holds; a knot the merge does not touch maps to itself.
    #[test]
    fn the_map_follows_the_merge() {
        let mut cs = [
            polyline(&[0.0, 1.0, 2.0], vec![0.0, 0.0, 0.5, 1.0, 1.0]),
            polyline(&[0.0, 1.0, 3.0, 4.0], vec![0.0, 0.0, 0.5005, 0.8, 1.0, 1.0]),
        ];
        let maps = mapped(&mut cs, 0.01);
        let (a, b) = (maps[0].as_ref().unwrap(), maps[1].as_ref().unwrap());
        let merged = a.get(0.5).unwrap();
        assert_eq!(b.get(0.5005).map(f64::to_bits), Some(merged.to_bits()));
        assert_eq!(b.get(0.8), Some(0.8));
        assert_eq!(cs[0].knots(), cs[1].knots());
    }

    /// The point of `c` at `u`.
    fn point(c: &Curve, u: f64) -> [f64; 3] {
        let mut p = [crate::math::Vec3::ZERO];
        crate::nurbs::nurbs_crv::crv_derivs_into(c, u, Side::Left, &mut p).unwrap();
        p[0].to_array()
    }

    /// A cubic of two pieces that meet in a corner at `corner`, the first with a simple knot at
    /// `inner`, over `[0, 1]`.
    fn cornered(inner: f64, corner: f64) -> Curve {
        let pw = [
            [0.0, 0.0],
            [1.0, 2.0],
            [2.0, -1.0],
            [3.0, 3.0],
            [4.0, 0.0],
            [4.0, 1.0],
            [6.0, 2.0],
            [7.0, 0.0],
        ];
        let c = corner;
        let u = vec![0.0, 0.0, 0.0, 0.0, inner, c, c, c, 1.0, 1.0, 1.0, 1.0];
        Curve::new(pw.iter().map(|p| pt(p[0], p[1], 1.0)).collect(), 3, u).unwrap()
    }

    /// Full breaks of different curves within a thousandth of the range become the least of
    /// them, bit for bit, and each curve is the curve it was: its points are those it had at the
    /// parameters its knots came from, the simple knot stretched with its piece. The maps say
    /// where each knot went.
    #[test]
    fn full_breaks_close_together_become_one_and_the_curves_stay() {
        let was = [
            polyline(&[0.0, 1.0, 2.0], vec![0.0, 0.0, 0.5, 1.0, 1.0]),
            cornered(0.2, 0.5 + 9e-4),
            cornered(0.3, 0.5 + 5e-8),
        ];
        let mut cs = was.clone();
        let mut maps: Vec<Option<KnotMap>> = cs
            .iter()
            .map(|c| Some(KnotMap::identity(c.knots())))
            .collect();
        share_full_breaks(&mut cs, Some(&mut maps)).unwrap();
        assert_eq!(cs[0], was[0]);
        for (i, inner) in [(1, 0.2), (2, 0.3)] {
            let (from, to) = (was[i].knots()[5], cs[i].knots()[5]);
            assert_eq!(to.to_bits(), 0.5_f64.to_bits());
            let map = maps[i].as_ref().unwrap();
            assert_eq!(map.get(from), Some(0.5));
            assert_eq!(map.get(1.0), Some(1.0));
            let went = map.get(inner).unwrap();
            assert!((went - inner * 0.5 / from).abs() < 1e-15, "{went}");
            for k in 0..=40 {
                let u = f64::from(k) / 40.0;
                let v = if u < from {
                    u * to / from
                } else {
                    1.0 - (1.0 - u) * (1.0 - to) / (1.0 - from)
                };
                let (p, q) = (point(&was[i], u), point(&cs[i], v));
                let off = (0..3).map(|j| (p[j] - q[j]).abs()).fold(0.0, f64::max);
                assert!(off < 1e-13, "curve {i} at {u}: {off:e}");
            }
        }
    }

    /// What stays: full breaks farther apart than a thousandth, knots that are not full breaks
    /// however close, and two breaks of one curve, which never become one: another curve's break
    /// between them goes to the first.
    #[test]
    fn full_breaks_far_apart_and_simple_knots_stay() {
        let mut cs = [cornered(0.2, 0.5), cornered(0.2 + 1e-7, 0.5 + 2e-3)];
        let was = cs.clone();
        share_full_breaks(&mut cs, None).unwrap();
        assert_eq!(cs, was);

        let line = |a: f64, b: f64| polyline(&[0.0, 1.0, 2.0, 3.0], vec![0.0, 0.0, a, b, 1.0, 1.0]);
        let mut cs = [line(0.5, 0.5004), line(0.5003, 0.8)];
        share_full_breaks(&mut cs, None).unwrap();
        assert_eq!(cs[0], line(0.5, 0.5004));
        assert_eq!(cs[1], line(0.5, 0.8));
    }

    /// Curves on different ranges share their breaks on `[0, 1]`, a break beside an end does not
    /// go to the end, and curves whose breaks agree keep every bit.
    #[test]
    fn full_breaks_are_shared_on_one_range() {
        let mut cs = [
            polyline(&[0.0, 1.0, 2.0], vec![0.0, 0.0, 1.0 + 1e-7, 2.0, 2.0]),
            polyline(&[0.0, 1.0, 2.0, 3.0], vec![0.0, 0.0, 0.5, 0.9995, 1.0, 1.0]),
        ];
        share_full_breaks(&mut cs, None).unwrap();
        assert_eq!(cs[0].knots(), [0.0, 0.0, 0.5, 1.0, 1.0]);
        assert_eq!(cs[1].knots(), [0.0, 0.0, 0.5, 0.9995, 1.0, 1.0]);
        let was = cs.clone();
        share_full_breaks(&mut cs, None).unwrap();
        assert_eq!(cs, was);
    }

    /// A degree elevation keeps the distinct knots: the map is the identity through it.
    #[test]
    fn the_map_is_the_identity_through_a_degree_elevation() {
        let mut cs = [
            polyline(&[0.0, 1.0, 2.0], vec![0.0, 0.0, 0.5, 1.0, 1.0]),
            cubic(),
        ];
        let maps = mapped(&mut cs, 0.0);
        let a = maps[0].as_ref().unwrap();
        assert_eq!(a.get(0.5), Some(0.5));
        assert_eq!(cs[0].degree(), 3);
    }

    /// Cubic with one interior knot at 0.5.
    fn cubic() -> Curve {
        let pw = vec![
            pt(0.0, 0.0, 0.0),
            pt(1.0, 2.0, 0.0),
            pt(2.0, -1.0, 1.0),
            pt(3.0, 3.0, 0.5),
            pt(4.0, 0.0, 2.0),
        ];
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        Curve::new(pw, 3, u).unwrap()
    }

    fn close(a: &Curve, b: &Curve, eps: f64) -> bool {
        a.n() == b.n()
            && a.m() == b.m()
            && a.knots()
                .iter()
                .zip(b.knots())
                .all(|(x, y)| (x - y).abs() <= eps)
            && a.cpts().iter().zip(b.cpts()).all(|(x, y)| {
                (x.x - y.x).abs() <= eps && (x.y - y.y).abs() <= eps && (x.z - y.z).abs() <= eps
            })
    }

    #[test]
    fn remove_knots_undoes_refinement() {
        let c = cubic();
        let r = c.refine(&[0.2, 0.3, 0.7]).unwrap();
        let q = r.remove_knots(1e-9).unwrap();
        assert!(close(&q, &c, 1e-9));
        assert_eq!(q.storage(), (q.n() + 1, q.m() + 1));
    }

    #[test]
    fn remove_knots_keeps_needed_knot() {
        let c = cubic();
        let q = c.remove_knots(1e-12).unwrap();
        assert_eq!(q, c);
        let q = c.remove_knots(1e6).unwrap();
        assert_eq!(q.n(), 3);
    }

    /// Working on the knots around the one tried gives the same knots and control points, to
    /// the last bit, as working on the whole curve each time, also where a constraint asks
    /// for a knot's place on the curve; and four times the points is about four times the
    /// work and a logarithm's little more, not sixteen times (#37409).
    #[test]
    fn remove_knots_in_windows_is_that_on_the_whole_curve() {
        let free = |_: isize, _: isize| false;
        let ends_and_some = |r: isize, n: isize| r < 9 || n - r < 5 || r % 7 == 3;
        for count in [10, 1000] {
            for rational in [false, true] {
                let c = rippled(count, rational);
                for tol in [0.0, 1e-9, 1e-4, 1e-2, 1e9] {
                    for blocked in [free as fn(isize, isize) -> bool, ends_and_some] {
                        let run = |with: fn(RemovalCurve) -> RemovalCurve| {
                            c.remove_knots_from(tol, blocked, "t", None, with)
                                .map(|(out, _)| curve_bits(&out))
                                .map_err(|e| e.to_string())
                        };
                        assert_eq!(
                            run(|run| run),
                            run(RemovalCurve::whole),
                            "{count} points, rational {rational}, tolerance {tol}"
                        );
                    }
                }
            }
        }
        let work = |count| {
            let c = rippled(count, false);
            c.remove_knots_from(1e-9, free, "t", None, |run| run)
                .unwrap()
                .1
        };
        let (short, long) = (work(1000), work(4000));
        assert!(short > 0 && long < 8 * short, "{short} then {long}");
    }

    #[test]
    fn reduce_degree_once_of_elevated_curve() {
        let c = cubic();
        let e = c.elevate_degree(1).unwrap();
        let red = e.reduce_degree_once(1e-9).unwrap();
        let q = red.curve.unwrap();
        assert_eq!(q.degree(), 3);
        assert!(close(&q, &c, 1e-9));
        assert!(red.max_err < 1e-9);
    }

    #[test]
    fn reduce_degree_once_fails_beyond_tolerance() {
        let red = cubic().reduce_degree_once(1e-12).unwrap();
        assert!(red.curve.is_none());
        assert!(red.max_err > 1e-12);
        let line = Curve::new(
            vec![pt(0.0, 0.0, 0.0), pt(1.0, 1.0, 0.0)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let red = line.reduce_degree_once(1.0).unwrap();
        assert_eq!(
            red,
            DegreeReduction {
                curve: None,
                max_err: 0.0
            }
        );
    }

    #[test]
    fn reduce_degree_repeats() {
        let c = cubic();
        let e = c.elevate_degree(2).unwrap();
        let q = e.reduce_degree(1e-9).unwrap();
        assert_eq!(q.degree(), 3);
        assert!(close(&q, &c, 1e-8));
        assert_eq!(c.reduce_degree(0.0).unwrap(), c);
    }

    #[test]
    fn make_compatible_common_degree_and_knots() {
        let a = cubic();
        let b = Curve::new(
            vec![pt(0.0, 0.0, 0.0), pt(1.0, 1.0, 0.0), pt(2.0, 0.0, 0.0)],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let mut v = vec![a, b];
        make_compatible(&mut v).unwrap();
        assert_eq!(v[0].degree(), v[1].degree());
        assert_eq!(v[0].knots(), v[1].knots());
        assert_eq!(v[0].n(), v[1].n());
        assert!(make_compatible(&mut []).is_err());
    }

    #[test]
    fn make_compatible_rescales_different_ranges() {
        let a = cubic();
        let mut b = cubic();
        b.reparam_to_interval(Interval::new(2.0, 5.0)).unwrap();
        let mut v = vec![a, b];
        make_compatible_knot_tol(&mut v, 0.0).unwrap();
        assert_eq!(v[0].param_bounds(), (0.0, 1.0));
        assert_eq!(v[0].knots(), v[1].knots());
    }

    #[test]
    fn adj_knots_removes_short_last_span() {
        let pw = vec![
            pt(0.0, 0.0, 0.0),
            pt(1.0, 2.0, 0.0),
            pt(2.0, -1.0, 1.0),
            pt(3.0, 3.0, 0.5),
            pt(4.0, 0.0, 2.0),
        ];
        let a = Curve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 0.9999, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let mut v = vec![a, cubic()];
        make_compatible_adj_knots(&mut v, 1e-3).unwrap();
        assert_eq!(v[0].knots(), v[1].knots());
        assert!(!v[0].knots().contains(&0.9999));
    }

    #[test]
    fn remove_degen_segs_single_segment_is_noop() {
        let c = Curve::new(
            vec![pt(0.0, 0.0, 0.0), pt(1.0, 1.0, 0.0), pt(2.0, 0.0, 0.0)],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        assert_eq!(c.remove_degen_segs(1e-6).unwrap(), None);
    }

    #[test]
    fn remove_degen_segs_none_found() {
        assert_eq!(cubic().remove_degen_segs(1e-9).unwrap(), None);
    }

    /// The removal step on its own: given the segments the search finds it removes as the
    /// whole routine does, it removes only the segments it is given, and it refuses segments
    /// that are not knot-to-knot intervals in order.
    #[test]
    fn remove_segs_removes_the_given_segments_and_refuses_others() {
        // a quadratic with a point span at each end, [0, 1e-4] and [0.9999, 1]
        let c = Curve::new(
            vec![
                pt(0.0, 0.0, 0.0),
                pt(0.0, 0.0, 0.0),
                pt(0.0, 0.0, 0.0),
                pt(1.0, 1.0, 0.0),
                pt(2.0, 0.0, 0.0),
                pt(2.0, 0.0, 0.0),
                pt(2.0, 0.0, 0.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 1e-4, 0.5, 0.6, 0.9999, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let tol = 1e-6;
        let found = c.degen_segs(tol).unwrap();
        assert_eq!(found, vec![(0.0, 1e-4), (0.9999, 1.0)]);
        let whole = c.remove_degen_segs(tol).unwrap().unwrap();
        assert_eq!(c.remove_segs(found, tol).unwrap().unwrap(), whole);
        let distinct = |u: &[f64]| {
            let mut d = u.to_vec();
            d.dedup();
            d
        };
        // both point spans go: two interior knots are left
        assert_eq!(distinct(whole.curve.knots()).len(), 4);
        // only the head goes: the tail span stays, still shorter than 2e-4
        let head = c.remove_segs(vec![(0.0, 1e-4)], tol).unwrap().unwrap();
        let knots = distinct(head.curve.knots());
        assert_eq!(knots.len(), 5, "{knots:?}");
        assert!(knots[4] - knots[3] < 2e-4, "{knots:?}");
        for bad in [
            vec![(0.0, 0.0)],
            vec![(1e-4, 0.0)],
            vec![(0.0, 0.25)],
            vec![(f64::NAN, 1e-4)],
            vec![(0.0, f64::INFINITY)],
            vec![(0.9999, 1.0), (0.0, 1e-4)],
            vec![(0.0, 0.5), (1e-4, 1.0)],
        ] {
            let r = c.remove_segs(bad.clone(), tol);
            assert!(
                matches!(r, Err(SolidError::InvalidInput { .. })),
                "{bad:?}: {r:?}"
            );
        }
    }

    /// Fuzz regression: a huge degree overflowed `2 * p` in the knot removal.
    #[test]
    fn huge_degree_is_an_error() {
        let c = cubic();
        for p in [1usize << 31, i64::MAX as usize, usize::MAX] {
            let h = Curve::new(c.cpts().to_vec(), p, c.knots().to_vec()).unwrap();
            let r = h.remove_knots(1e-3);
            assert!(matches!(r, Err(SolidError::InvalidInput { .. })), "{r:?}");
            let r = h.reduce_degree_once(1e-3);
            assert!(matches!(r, Err(SolidError::InvalidInput { .. })), "{r:?}");
        }
    }
}
