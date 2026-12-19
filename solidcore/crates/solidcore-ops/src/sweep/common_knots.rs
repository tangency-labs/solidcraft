//! A sheet loft's rows on common knots (tangency-labs/solidcraft#34057): each column of the
//! sections (curve `k` of every section) on one knot vector with no more knots than the
//! kernel's approximation tolerance needs ([`common_knots_within`]), so the skin's own exact
//! union of the sections' knots finds nothing left to add. Ops gathers the columns, converts and
//! falls back; the maths and the bound are the kernel's. Whatever is built on the rows so put
//! ([`with_common_knots`]) is built again on the rows as given when it fails for any reason but
//! a stop, so nothing that built before is refused.
//!
//! The bound is the kernel's approximation tolerance ([`context_approx_tol_3d`]), half its zone
//! tolerance: every row lies within it of the face, since the skin interpolates the rows'
//! corresponding control points, so the face passes through each row it is given. Two faces made
//! from one section (two lofts that share it, or a loft and an extrusion of it) then have edges
//! within the zone tolerance of each other, which every kernel comparison takes as one.

use solidcore::geom::tol::{context_approx_tol_3d, SmallTopoType};
use solidcore::kernel::Kernel;
use solidcore::nurbs::crv_basic::Curve as NurbCurve;
use solidcore::nurbs::crv_common_knots::common_knots_within;
use solidcore::nurbs::math::{CPoint, NOW};

use super::{Curve, Out, CURVE_MAX_DEGREE, CURVE_MAX_POINTS, MAX_CURVES};
use crate::Error;

/// `attempt` on the curves of `rows` (section by section, flattened) with each column put on
/// common knots ([`on_common_knots`]); where that changed a column and the attempt fails for
/// any reason but a stop (cancellation, fuel), `attempt` again on `rows` as given: the loft as it
/// was built before. Without a column changed, the one attempt on `rows` as given.
///
/// # Errors
/// The attempt's, and the kernel's stops.
pub(super) fn with_common_knots<T>(
    k: &mut Kernel,
    rows: &[Vec<Curve>],
    mut attempt: impl FnMut(&mut Kernel, &[Curve]) -> solidcore::Result<Out<T>>,
) -> solidcore::Result<Out<T>> {
    let flat = |rows: &[Vec<Curve>]| -> Vec<Curve> { rows.iter().flatten().cloned().collect() };
    let mut common = rows.to_vec();
    if on_common_knots(k, &mut common)? {
        match attempt(k, &flat(&common)) {
            Ok(Ok(made)) => return Ok(Ok(made)),
            Ok(Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => return Ok(Err(e)),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // (any other failure: the rows as given, below)
            Ok(Err(_)) | Err(_) => {}
        }
    }
    attempt(k, &flat(rows))
}

/// `rows` (the sections' curves, section by section, lines already NURBS lines) with each column
/// of non-rational B-splines put on common knots where the kernel finds knots every curve of
/// the column lets go of within the approximation tolerance. A column with an arc or a rational
/// curve, a column where nothing goes or nothing is proved, and a column the kernel fails on
/// keep their curves as given: the exact union the skin makes of them, as before, and so does a
/// column whose result has more points than a curve may (its union did). Cancellation and the
/// other stops are passed on. Whether a column changed.
///
/// # Errors
/// The kernel's stops ([`solidcore::SolidError::is_unported_or_cancelled`]).
fn on_common_knots(k: &Kernel, rows: &mut [Vec<Curve>]) -> solidcore::Result<bool> {
    // (a list the parse refuses is left to it)
    if rows.iter().map(Vec::len).fold(0usize, usize::saturating_add) > MAX_CURVES {
        return Ok(false);
    }
    let mut changed = false;
    let tol = context_approx_tol_3d(k, None, SmallTopoType::NormalSize);
    let columns = rows.first().map_or(0, Vec::len);
    for col in 0..columns {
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
            Ok(Some(_) | None) => continue,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => continue,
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

/// The kernel's curve of a [`Curve::Nurbs`] whose weights are all 1 (non-rational), of a degree
/// and a size the parse takes; `None` for another curve.
fn nurb_of(c: &Curve) -> Option<NurbCurve> {
    let Curve::Nurbs {
        degree,
        points,
        knots,
    } = c
    else {
        return None;
    };
    if !(1..=CURVE_MAX_DEGREE).contains(degree)
        || points.len() > CURVE_MAX_POINTS
        || points.iter().any(|p| p[3] != 1.0)
    {
        return None;
    }
    let pw = points
        .iter()
        .map(|&[x, y, z, _]| CPoint::new(x, y, z, NOW))
        .collect();
    NurbCurve::new(pw, *degree, knots.clone()).ok()
}
