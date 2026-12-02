//! The copies of a joint's knot a joined B-spline curve loses exactly, and the bound on how
//! far the curve moves (the offset construction and the curve projection both join pieces).

use crate::blend::fillet_section::interval::Ivl;
use crate::error::Result;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;

/// Not upstream: the joined curve `curve` without the copies of its joint knot at `at`
/// (at most `most` of them) whose removal moves the curve by no more than its own scaled zero,
/// `SM_EFF_ZERO (1 + extent)`, where the extent is the largest spread of the curve's
/// control points along a coordinate axis ([`joint_knot_tolerance`]).
///
/// Where the two pieces were cut from one curve (`intersect::surface_intersector::
/// singular_splits` splits a crossing curve at the tangent node it passes through, WR-77),
/// joining them gives that curve back with the joint knot raised to full multiplicity.
/// The copies the join added are removable exactly; rounding is all the removal sees. Where
/// the cut fell on a knot the curve already had, the copies it had stay: removing one of
/// them would move the curve, so the removal stops there and keeps the ones before
/// ([`BSplineCurve::remove_knot_certified`] keeps a partial removal). Left in, the joint
/// knot can sit a rounding-sized distance inside where an edge's trim ends at the node's
/// offset vertex. The trim then drops that tiny span without reparametrising
/// (`remove_degen_segs`), which leaves a break in parametric speed at the next knot, and
/// the UV trims dropped from that curve fit less closely there (on the thickened
/// `HoodCorner` sheet of `tests/issue_1502_thicken_rim_halves.rs`, a drop span fits to
/// 1.7e-5 with the knot and to 7e-8 without it).
///
/// The test is the curve's shape at the joint, not where the pieces came from or where
/// they lie: the tolerance scales with the curve's size, not its distance from the origin,
/// so a translated joint is decided the same way (or, far out, where the coordinates'
/// rounding passes that tolerance, keeps its knot). Pieces traced apart that meet at a
/// true break (a corner, a turn of the tangent) keep their knot. Pieces traced apart whose
/// join happens to be smooth to rounding lose it as cut pieces do: two collinear line
/// pieces through a saddle's node (#17210) join into one line. Either way the bound below
/// covers the move.
///
/// A 3D curve and its UV curves are not decided here one by one: they keep one knot
/// vector (`docs/ssi.md` section 8, invariant 5), so [`remove_exact_joint_knot_together`]
/// removes from each only the copies all three lose.
///
/// Returns the copies removed and the bound on how far the curve moved: the copies removed times the
/// tolerance, rounded up. [`BSplineCurve::remove_knot_certified`] keeps a removal only
/// when a certified bound (the knot reinserted in interval arithmetic, control points
/// compared) is within that; `0` when no copy is removed. Rational curves are left
/// alone (no copy removed): a control-point bound in homogeneous space does not bound
/// the Euclidean move without a bound on the weights, and the traced intersection
/// curves joined here are non-rational fits.
///
/// # Errors
///
/// Those of the knot and control-point queries and of the removal.
pub(crate) fn remove_joint_copies(
    curve: &mut BSplineCurve,
    at: f64,
    most: usize,
) -> Result<(usize, f64)> {
    let (knots, multiplicities) = curve.knots(None)?;
    let Some(times) = knots
        .iter()
        .zip(&multiplicities)
        .find_map(|(&u, &m)| (u == at).then_some(m.min(most)))
    else {
        return Ok((0, 0.0));
    };
    let tol = joint_knot_tolerance(curve)?;
    if times == 0 || !tol.is_finite() {
        return Ok((0, 0.0));
    }
    let removed = curve.remove_knot_certified(at, times, tol)?;
    if removed == 0 {
        return Ok((0, 0.0));
    }
    Ok((removed, (Ivl::from(removed as f64) * Ivl::from(tol)).hi))
}

/// Not upstream: the tolerance of [`remove_joint_copies`] for `curve`,
/// `SM_EFF_ZERO (1 + extent)` rounded up, where the extent is the largest spread
/// `max - min` of the curve's control points along one coordinate axis (a 2D curve's
/// `z` is `0`): the curve's size, which a translation leaves alone.
///
/// # Errors
///
/// Those of the control-point queries.
pub(crate) fn joint_knot_tolerance(curve: &BSplineCurve) -> Result<f64> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for i in 0..curve.number_control_points()? {
        let (p, _) = curve.control_point(ControlPointForm::EuclideanRational, i)?;
        for ((lo, hi), x) in low.iter_mut().zip(high.iter_mut()).zip([p.x, p.y, p.z]) {
            *lo = lo.min(x);
            *hi = hi.max(x);
        }
    }
    let extent = low.iter().zip(&high).fold(0.0_f64, |m, (&lo, &hi)| {
        m.max((Ivl::from(hi) - Ivl::from(lo)).hi)
    });
    Ok((Ivl::from(EFF_ZERO) * (Ivl::from(1.0) + Ivl::from(extent))).hi)
}
