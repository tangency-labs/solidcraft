//! A sheet loft's rows on common knots (tangency-labs/solidcraft#34057): each column of the
//! sections (curve `k` of every section) on one knot vector with no more knots than the
//! kernel's approximation tolerance needs ([`common_knots_within`]), so the skin's own exact
//! union of the sections' knots finds nothing left to add. Ops gathers the columns, converts and
//! falls back; the maths and the bound are the kernel's. Whatever is built on the rows so put
//! ([`with_common_knots`]) is built again on the rows as given when it fails for any reason but
//! the job's own stop ([`job_stopped`]), so nothing that built before is refused: the rows as
//! given are main's, and what is built on them is main's result.
//!
//! A design saved before this keeps the exact union ([`on_united_knots`], its loft marked by the
//! application): what was made on its net (an Edit Face's field) still finds it.
//!
//! The bound is the kernel's approximation tolerance ([`context_approx_tol_3d`]), half its zone
//! tolerance: every row lies within it of the face, since the skin interpolates the rows'
//! corresponding control points, so the face passes through each row it is given. Two faces made
//! from one section (two lofts that share it, or a loft and an extrusion of it) then have edges
//! within the zone tolerance of each other, which every kernel comparison takes as one.

use std::cell::Cell;

use solidcore::geom::tol::{context_approx_tol_3d, SmallTopoType};
use solidcore::kernel::{CancelToken, Kernel};
use solidcore::nurbs::crv_basic::Curve as NurbCurve;
use solidcore::nurbs::crv_common_knots::common_knots_within;
use solidcore::nurbs::math::{CPoint, NOW};
use solidcore::SolidError;

use super::{flat_len, nurbs, Curve, Out, CURVE_MAX_POINTS, FLAT_MAX_LEN, MAX_CURVES};
use crate::Error;

const OP: &str = "solidcore_ops::sweep::common_knots";

thread_local! {
    /// Whether the sheet lofts made on this thread keep the exact union ([`on_united_knots`]).
    static UNITED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` with the sheet lofts it makes on this thread (`loft_sheet`, `loft_sheet_leaving`,
/// `loft_sheet_with_ends` and their `loft_sheet_end_frames`) skinned on the exact union of their
/// sections' knots, as before tangency-labs/solidcraft#34057, for a loft a design saved before
/// then: what was made on its net (an Edit Face's field, which needs the net it was made on to
/// move a side) still finds it. The setting before is put back after it, also on a panic.
pub fn on_united_knots<R>(f: impl FnOnce() -> R) -> R {
    /// The setting before, put back on drop.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0;
            UNITED.with(|c| c.set(previous));
        }
    }
    let _restore = Restore(UNITED.with(|c| c.replace(true)));
    f()
}

/// Whether this thread is inside [`on_united_knots`]: the loft being made is one a design saved
/// before tangency-labs/solidcraft#34057, for a caller that keeps more of it as it was.
#[must_use]
pub fn knots_united() -> bool {
    UNITED.with(Cell::get)
}

/// `attempt` on the curves of `rows` (section by section, flattened) with each column put on
/// common knots ([`on_common_knots`]); where that changed a column and the attempt fails for
/// any reason but the job's own stop ([`job_stopped`]), `attempt` again on `rows` as given: the
/// loft as it was built before, with main's answer, a refusal included. Without a column
/// changed, or inside [`on_united_knots`], the one attempt on `rows` as given.
///
/// # Errors
/// The attempt's on the rows as given, and the job's stops.
pub(super) fn with_common_knots<T>(
    k: &mut Kernel,
    rows: &[Vec<Curve>],
    mut attempt: impl FnMut(&mut Kernel, &[Curve]) -> solidcore::Result<Out<T>>,
) -> solidcore::Result<Out<T>> {
    let flat = |rows: &[Vec<Curve>]| -> Vec<Curve> { rows.iter().flatten().cloned().collect() };
    let mut common = rows.to_vec();
    if !knots_united() && on_common_knots(k, &mut common)? {
        match attempt(k, &flat(&common)) {
            Ok(Ok(made)) => return Ok(Ok(made)),
            Ok(Err(e))
                if job_stopped(
                    k,
                    matches!(e, Error::Cancelled),
                    matches!(e, Error::OutOfFuel { .. }),
                ) =>
            {
                return Ok(Err(e))
            }
            Err(e)
                if job_stopped(
                    k,
                    matches!(e, SolidError::Cancelled { .. }),
                    e.is_out_of_fuel(),
                ) =>
            {
                return Err(e)
            }
            // (any other failure, unported work, trims unavailable, a certificate or a work
            // limit given up included: the rows as given, below)
            Ok(Err(_)) | Err(_) => {}
        }
    }
    attempt(k, &flat(rows))
}

/// Whether an error, `cancelled` or `out_of_fuel`, is the job's own stop, which no retry may
/// answer: a cancellation, or fuel run out when the fuel spent is the call's own budget, the
/// tank on the kernel's token ([`Kernel::cancel`]: the session's for this call, joined with the
/// application's), shared by the reduction and both attempts. Fuel a routine gives itself (an
/// optional proof's allowance) running out leaves that tank with fuel, so the rows as given
/// are tried.
fn job_stopped(k: &Kernel, cancelled: bool, out_of_fuel: bool) -> bool {
    cancelled
        || (out_of_fuel
            && k.cancel
                .as_ref()
                .and_then(CancelToken::out_of_fuel)
                .is_some())
}

/// Whether the parse ([`super::parse`]) takes as many curves as `rows` hold, and their reals:
/// at most `curves` curves and `reals` reals in all ([`MAX_CURVES`], [`FLAT_MAX_LEN`]).
fn within_parse_budget(rows: &[Vec<Curve>], curves: usize, reals: usize) -> bool {
    let all = || rows.iter().flatten();
    all().count() <= curves && all().map(flat_len).fold(0usize, usize::saturating_add) <= reals
}

/// `rows` (the sections' curves, section by section, lines already NURBS lines) with each column
/// of non-rational B-splines put on common knots where the kernel finds knots every curve of
/// the column lets go of within the approximation tolerance. A column with an arc or a rational
/// curve, a column where nothing goes or nothing is proved, and a column the kernel fails on
/// keep their curves as given: the exact union the skin makes of them, as before, and so does a
/// column whose result has more points than a curve may (its union did). The reduction takes no
/// kernel, so every error of it is the column's own (unported work, a certificate or a work
/// limit given up included), and the column keeps its curves. Rows the parse would refuse for
/// their size, and a curve it would refuse, are left to it. The job's own stop (cancellation
/// or its fuel, polled before each column on the kernel's token) is passed on. Whether a
/// column changed.
///
/// # Errors
/// The job's stops ([`Kernel::check_cancelled`]).
fn on_common_knots(k: &Kernel, rows: &mut [Vec<Curve>]) -> solidcore::Result<bool> {
    // (a list the parse refuses is left to it, before any work on it)
    if !within_parse_budget(rows, MAX_CURVES, FLAT_MAX_LEN) {
        return Ok(false);
    }
    let mut changed = false;
    let tol = context_approx_tol_3d(k, None, SmallTopoType::NormalSize);
    let columns = rows.first().map_or(0, Vec::len);
    for col in 0..columns {
        k.check_cancelled(OP)?;
        let Some(given) = rows
            .iter()
            .map(|r| r.get(col).and_then(nurb_of))
            .collect::<Option<Vec<NurbCurve>>>()
        else {
            continue;
        };
        let made = match common_knots_within(&given, tol) {
            Ok(Some(made))
                if made
                    .curves
                    .iter()
                    .all(|c| c.cpts().len() <= CURVE_MAX_POINTS) =>
            {
                made
            }
            // (any error of the column's reduction: the column as given)
            Ok(Some(_) | None) | Err(_) => continue,
        };
        for (row, c) in rows.iter_mut().zip(&made.curves) {
            if let Some(slot) = row.get_mut(col) {
                *slot = Curve::Nurbs {
                    degree: c.degree(),
                    points: c.cpts().iter().map(|p| [p.x, p.y, p.z, 1.0]).collect(),
                    knots: c.knots().to_vec(),
                };
            }
        }
        changed = true;
    }
    Ok(changed)
}

/// The kernel's curve of a [`Curve::Nurbs`] the parse takes ([`nurbs`]: its degree, size,
/// numbers and knots) whose weights are all 1 (non-rational); `None` for another curve.
fn nurb_of(c: &Curve) -> Option<NurbCurve> {
    let Curve::Nurbs {
        degree,
        points,
        knots,
    } = c
    else {
        return None;
    };
    if points.iter().any(|p| p[3] != 1.0) || nurbs(*degree, points, knots).is_err() {
        return None;
    }
    let pw = points
        .iter()
        .map(|&[x, y, z, _]| CPoint::new(x, y, z, NOW))
        .collect();
    NurbCurve::new(pw, *degree, knots.clone()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One cubic over `[0, 1]` (the Bézier of `bezier`) with each of `cuts` inserted once: the
    /// same polynomial, one point more for each cut.
    fn cut_cubic(bezier: [[f64; 3]; 4], cuts: &[f64]) -> Curve {
        let pw = bezier
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        let mut c = NurbCurve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        for &t in cuts {
            c = c.insert_knot(t, 1).unwrap();
        }
        Curve::Nurbs {
            degree: 3,
            points: c.cpts().iter().map(|p| [p.x, p.y, p.z, 1.0]).collect(),
            knots: c.knots().to_vec(),
        }
    }

    /// Two sections whose one column the kernel reduces: each one cubic, cut apart (the ops
    /// test `a_loft_sheet_between_sections_cut_apart_is_skinned_on_the_knots_they_need`).
    fn cut_apart() -> Vec<Vec<Curve>> {
        vec![
            vec![cut_cubic(
                [
                    [0.0, 0.0, 0.0],
                    [1.0, 2.0, 0.0],
                    [2.0, -2.0, 0.0],
                    [3.0, 0.0, 0.0],
                ],
                &[0.25, 0.5, 0.75],
            )],
            vec![cut_cubic(
                [
                    [0.0, 0.0, 5.0],
                    [1.0, -1.0, 5.0],
                    [2.0, 3.0, 5.0],
                    [3.0, 1.0, 5.0],
                ],
                &[0.3, 0.6],
            )],
        ]
    }

    fn unported() -> SolidError {
        SolidError::Unported {
            upstream: "test",
            unit: "test",
        }
    }

    /// Only the job's own stop is passed on (bherbruck's review of #35144, rev-93): a
    /// cancellation, typed or the kernel's, and fuel out when the tank spent is the kernel's
    /// token's (one with 1 unit: the poll before the one column spends it, the attempt's poll
    /// finds it empty), each after one attempt. Every other failure of the attempt on the
    /// common-knot rows is tried again once on the rows as given, whose answer is the answer:
    /// a typed refusal, and the kernel's errors that its status-ignoring fallbacks may not
    /// swallow (unported work, a curve drop's work limit given up) but that here only lead back
    /// to main's rows, and fuel out with the kernel's token holding none (an allowance of the
    /// routine's own).
    #[test]
    fn only_the_jobs_own_stop_is_passed_on_and_any_other_failure_tried_again() {
        let rows = cut_apart();
        let drop_limit = SolidError::NotConverged {
            operation: solidcore::error::OP_DROP_SHORT_SPANS,
            iterations: 0,
        };
        let own_fuel = SolidError::OutOfFuel {
            operation: "t",
            spent: 2,
            limit: 1,
        };
        assert!(unported().is_unported_or_cancelled() && drop_limit.is_unported_or_cancelled());
        for e in [unported(), drop_limit, own_fuel] {
            let mut k = Kernel::default();
            let mut given = Vec::new();
            let r = with_common_knots(&mut k, &rows, |_, all| -> solidcore::Result<Out<usize>> {
                given.push(all.to_vec());
                if given.len() == 1 {
                    return Err(e.clone());
                }
                Ok(Ok(given.len()))
            });
            assert!(matches!(r, Ok(Ok(2))), "{e:?}: {r:?}");
            // the common-knot rows first, then the rows as given
            assert_ne!(given[0], given[1], "{e:?}");
            assert_eq!(given[1], rows.concat(), "{e:?}");
        }
        let mut k = Kernel::default();
        let mut given = Vec::new();
        let r = with_common_knots(&mut k, &rows, |_, all| -> solidcore::Result<Out<()>> {
            given.push(all.to_vec());
            Ok(Err(Error::Argument))
        });
        assert!(matches!(r, Ok(Err(Error::Argument))));
        assert_eq!((given.len(), &given[1]), (2, &rows.concat()));

        let mut calls = 0;
        let r = with_common_knots(&mut k, &rows, |_, _| -> solidcore::Result<Out<()>> {
            calls += 1;
            Err(SolidError::cancelled("t"))
        });
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{r:?}");
        let r = with_common_knots(&mut k, &rows, |_, _| -> solidcore::Result<Out<()>> {
            calls += 1;
            Ok(Err(Error::Cancelled))
        });
        assert!(matches!(r, Ok(Err(Error::Cancelled))), "{r:?}");
        assert_eq!(calls, 2, "one attempt each");

        k.cancel = Some(CancelToken::with_fuel(1));
        let r = with_common_knots(&mut k, &rows, |k, _| -> solidcore::Result<Out<()>> {
            calls += 1;
            k.check_cancelled("t")?;
            Ok(Ok(()))
        });
        assert!(matches!(r, Err(SolidError::OutOfFuel { .. })), "{r:?}");
        assert_eq!(calls, 3, "one attempt");
    }

    /// Inside [`on_united_knots`] (a loft a design saved before #34057) the one attempt is on the
    /// rows as given, the exact union main skins; after it, and after a panic in it, the
    /// common-knot rows come first again.
    #[test]
    fn a_loft_on_united_knots_is_skinned_on_its_rows_as_given() {
        let rows = cut_apart();
        let mut k = Kernel::default();
        let mut given = Vec::new();
        let mut attempt = |_: &mut Kernel, all: &[Curve]| -> solidcore::Result<Out<()>> {
            given.push(all.to_vec());
            Ok(Ok(()))
        };
        let r = on_united_knots(|| with_common_knots(&mut k, &rows, &mut attempt));
        assert!(matches!(r, Ok(Ok(()))));
        assert_eq!(given, vec![rows.concat()]);
        let panicked =
            std::panic::catch_unwind(|| on_united_knots::<()>(|| panic!("in the scope")));
        assert!(panicked.is_err());
        given.clear();
        let r = with_common_knots(&mut k, &rows, |_, all| -> solidcore::Result<Out<()>> {
            given.push(all.to_vec());
            Ok(Ok(()))
        });
        assert!(matches!(r, Ok(Ok(()))));
        assert_eq!(given.len(), 1);
        assert_ne!(given[0], rows.concat(), "the common-knot rows");
    }

    /// A cancelled kernel stops before the first column (`CodeRabbit` on #35144): no column is
    /// changed, and the cancellation is the answer.
    #[test]
    fn a_cancelled_kernel_reduces_no_column() {
        let mut k = Kernel::default();
        let token = CancelToken::new();
        token.cancel();
        k.cancel = Some(token);
        let mut rows = cut_apart();
        let r = on_common_knots(&k, &mut rows);
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{r:?}");
        assert_eq!(rows, cut_apart());
    }

    /// Rows past the parse's budget are left to it before any work (`CodeRabbit` on #35144): the
    /// budget counts curves and the parse's reals ([`flat_len`]: 6 for a line, 12 for an arc,
    /// five a point and one a knot for a NURBS curve). The cut-apart rows hold 2 curves and
    /// 7 × 5 + 11 + 6 × 5 + 10 = 86 reals.
    #[test]
    fn rows_past_the_parse_budget_are_left_to_it() {
        let rows = cut_apart();
        assert!(within_parse_budget(&rows, 2, 86));
        assert!(!within_parse_budget(&rows, 1, 86));
        assert!(!within_parse_budget(&rows, 2, 85));
        let line = Curve::Line {
            start: [0.0; 3],
            end: [1.0, 0.0, 0.0],
        };
        assert_eq!(flat_len(&line), 6);
    }

    /// A curve the parse refuses is no column's (`CodeRabbit` on #35144): a cubic of seven points
    /// on `0³, 0.125, 0.5, 1, 1.5, 2⁴` (three zeros) is not clamped, so it is left to the parse,
    /// which refuses it, and the reparameterisation never makes it a clamped curve.
    #[test]
    fn a_curve_the_parse_refuses_is_left_to_it() {
        let points = match &cut_apart()[0][0] {
            Curve::Nurbs { points, .. } => points.clone(),
            _ => Vec::new(),
        };
        let bad = Curve::Nurbs {
            degree: 3,
            points,
            knots: vec![0.0, 0.0, 0.0, 0.125, 0.5, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0],
        };
        assert!(nurb_of(&bad).is_none());
        assert!(nurb_of(&cut_apart()[0][0]).is_some());
        let k = Kernel::default();
        let mut rows = cut_apart();
        rows[0][0] = bad;
        let before = rows.clone();
        assert!(!on_common_knots(&k, &mut rows).unwrap());
        assert_eq!(rows, before);
    }
}
