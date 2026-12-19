//! A sheet loft's rows on common knots (tangency-labs/solidcraft#34057): each column of the
//! sections (curve `k` of every section) on one knot vector with no more knots than the
//! kernel's approximation tolerance needs ([`common_knots_within`]), so the skin's own exact
//! union of the sections' knots finds nothing left to add. Ops gathers the columns, converts and
//! falls back; the maths and the bound are the kernel's.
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

use super::{Curve, CURVE_MAX_DEGREE, CURVE_MAX_POINTS, MAX_CURVES};

/// `rows` (the sections' curves, section by section, lines already NURBS lines) with each column
/// of non-rational B-splines put on common knots where the kernel finds knots every curve of
/// the column lets go of within the approximation tolerance. A column with an arc or a rational
/// curve, a column where nothing goes or nothing is proved, and a column the kernel fails on
/// keep their curves as given: the exact union the skin makes of them, as before. Cancellation
/// and the other stops are passed on.
///
/// # Errors
/// The kernel's stops ([`solidcore::SolidError::is_unported_or_cancelled`]).
pub(super) fn on_common_knots(k: &Kernel, rows: &mut [Vec<Curve>]) -> solidcore::Result<()> {
    // (a list the parse refuses is left to it)
    if rows.iter().map(Vec::len).fold(0usize, usize::saturating_add) > MAX_CURVES {
        return Ok(());
    }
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
            Ok(Some(made)) => made,
            Ok(None) => continue,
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
    }
    Ok(())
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
