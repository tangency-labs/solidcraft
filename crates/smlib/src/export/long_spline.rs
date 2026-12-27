//! Bringing a long B-spline edge down to fewer control points where that keeps its shape.
//!
//! SMLib can hand back the curve of a short intersection edge sampled so finely that it has many
//! more control points than it needs ([`MAX_POINTS`]). The reduction is solidcore's
//! ([`solidcore_ops::curve_knots::reduce_to_points`]: knots taken out one at a time, each removal
//! certified by the kernel); this module maps an edge's curves onto it and the refusals back onto
//! the export's. The budget is never exceeded: a curve whose reduction cannot reach the cap within
//! it is kept as it is, up to the record's own cap ([`b::MAX_SPLINE_CONTROLS`]), and refused with
//! that reason past it.

use super::{Res, invalid, unsupported};
use solidcore_ops::Error;
use solidcore_ops::curve_knots::reduce_to_points;
use solidcore_record::brep as b;

/// The most control points a non-rational exported edge curve keeps where it can be reduced: the
/// cap the portable record had (`brep::knots`) before it took [`b::MAX_SPLINE_CONTROLS`]. One that
/// cannot, a face's UV trim and a rational edge spline are kept up to the record's own cap.
pub(super) const MAX_POINTS: usize = 4096;

/// An edge's curves within the record's size, and the proved largest distance of either from what
/// SMLib gave.
pub(super) struct Reduced {
    pub curve: b::Curve,
    pub nurbs: Option<b::Curve>,
    pub bound: f64,
}

/// `curve` and the NURBS form of the edge (`nurbs`, the curve its parameter is on when that is not
/// `curve`) within the export's cap: a non-rational B-spline over [`MAX_POINTS`] is reduced to at
/// most [`MAX_POINTS`] control points within `budget` of what it was everywhere (without moving
/// the points of `interval`, the edge's ends). One that cannot be, and a rational spline, is kept
/// as it is up to [`b::MAX_SPLINE_CONTROLS`] and refused past it.
pub(super) fn within_cap(curve: b::Curve, nurbs: Option<b::Curve>, interval: [f64; 2], budget: f64) -> Res<Reduced> {
    let (curve, on_curve) = reduce(curve, interval, budget)?;
    let (nurbs, on_nurbs) = match nurbs {
        Some(n) => {
            let (n, bound) = reduce(n, interval, budget)?;
            (Some(n), bound)
        }
        None => (None, 0.0),
    };
    Ok(Reduced { curve, nurbs, bound: on_curve.max(on_nurbs) })
}

fn reduce(curve: b::Curve, interval: [f64; 2], budget: f64) -> Res<(b::Curve, f64)> {
    match &curve {
        b::Curve::Spline { points, .. } if points.len() > MAX_POINTS => {
            let before = points.len();
            match reduce_to_points(&curve, MAX_POINTS, budget, &interval) {
                Ok(reduced) => Ok(reduced),
                // it needs its points, and the record holds them
                Err(Error::PastTolerance { .. } | Error::Refused { .. }) if before <= b::MAX_SPLINE_CONTROLS => Ok((curve, 0.0)),
                Err(Error::PastTolerance { bound }) => Err(unsupported(format!(
                    "an edge spline of {before} control points, more than the {} the record holds, cannot be reduced to {MAX_POINTS} within {budget:e} of it: the knots taken out to reach that move it up to {bound:e}",
                    b::MAX_SPLINE_CONTROLS,
                ))),
                Err(Error::Refused { reason, .. }) => Err(unsupported(format!(
                    "an edge spline of {before} control points, more than the {} the record holds, cannot be reduced to {MAX_POINTS}: {reason}",
                    b::MAX_SPLINE_CONTROLS,
                ))),
                Err(e) => Err(invalid(format!("edge spline to reduce ({e})"))),
            }
        }
        b::Curve::RationalSpline { homogeneous, .. } if homogeneous.len() > b::MAX_SPLINE_CONTROLS => Err(unsupported(format!(
            "a rational edge spline of {} control points, more than the {} the record holds: knot removal certifies a bound for B-splines only",
            homogeneous.len(),
            b::MAX_SPLINE_CONTROLS,
        ))),
        _ => Ok((curve, 0.0)),
    }
}
