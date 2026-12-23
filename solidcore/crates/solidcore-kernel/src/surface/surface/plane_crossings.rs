//! Where a B-spline curve goes through a plane, read from its control points (not upstream,
//! #36862).
//!
//! The general curve/surface solve takes one answer from each pair of tree leaves, the one
//! Newton's method reaches from the middle of the leaf. A curve that touches a plane and goes
//! through it further on in the same span (a side that runs flush with a face, rises off it by
//! 1.6e-4 and then dips through it) has two, and where the solve reached the contact, the
//! crossing was lost: the faces that meet there were never split. The height of the curve over
//! the plane is a polynomial in each span, so its crossings are known without a search; the
//! solve is then asked again beside each one it left out.

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::revolve_plane::bernstein_roots;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::crv_basic::Curve as NlCurve;

/// Points at which the height is read between two crossings.
const SAMPLES: u32 = 16;

/// A parameter where a curve goes through a plane, and how far it is to the nearest other
/// place where the curve meets the plane (or the end of the interval looked at).
#[derive(Clone, Copy, Debug)]
pub(super) struct Crossing {
    /// The curve parameter.
    pub t: f64,
    /// The parameter distance to the nearest other one, or to an end.
    pub alone: f64,
}

/// The parameters inside `interval` where `curve`, whose control points are `nurb`'s, is on the
/// plane through `origin` with unit normal `normal`, in order. `None` where they cannot be read
/// (weights that are not positive, or a height that is no number).
fn meetings(nurb: &NlCurve, interval: &Extent1d, origin: Point3, normal: Vec3) -> Option<Vec<f64>> {
    let (p, cpts, knots) = (nurb.degree(), nurb.cpts(), nurb.knots());
    let rational = nurb.is_rational();
    let mut heights = Vec::with_capacity(cpts.len());
    for q in cpts {
        let w = if rational { q.w } else { 1.0 };
        // the height times the weight: the numerator, whose zeros are the height's
        let height = normal.x * (q.x - w * origin.x)
            + normal.y * (q.y - w * origin.y)
            + normal.z * (q.z - w * origin.z);
        if !(w > 0.0 && height.is_finite()) {
            return None;
        }
        heights.push(height);
    }
    let mut at = Vec::new();
    for s in p..cpts.len() {
        let (lo, hi) = (*knots.get(s)?, *knots.get(s + 1)?);
        let (lo, hi) = (lo.max(interval.min()), hi.min(interval.max()));
        if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
            continue;
        }
        let first = s.checked_sub(p)?;
        let own = heights.get(first..=s)?;
        // the span lies in the hull of its control points: on one side of the plane, or on it
        if own.iter().all(|&h| h > 0.0) || own.iter().all(|&h| h < 0.0) {
            continue;
        }
        if own.iter().all(|&h| h == 0.0) {
            continue;
        }
        let coefficients = bernstein_over(own, knots.get(first + 1..=s + p)?, lo, hi)?;
        at.extend(
            bernstein_roots(&coefficients)
                .into_iter()
                .map(|u| lo + (hi - lo) * u),
        );
    }
    at.sort_by(f64::total_cmp);
    at.dedup();
    Some(at)
}

/// The Bernstein coefficients over `[lo, hi]` of the polynomial piece of a B-spline with the
/// `p + 1` coefficients `own` and the `2 p` knots `knots` about its span: its polar form at `lo`
/// and `hi` (de Boor's algorithm with an argument of its own at each step).
fn bernstein_over(own: &[f64], knots: &[f64], lo: f64, hi: f64) -> Option<Vec<f64>> {
    let p = own.len().checked_sub(1)?;
    (0..=p)
        .map(|j| {
            let mut d = own.to_vec();
            for r in 1..=p {
                let u = if r <= j { hi } else { lo };
                for i in (r..=p).rev() {
                    let (left, right) = (*knots.get(i - 1)?, *knots.get(p + i - r)?);
                    let a = (u - left) / (right - left);
                    let before = *d.get(i - 1)?;
                    let slot = d.get_mut(i)?;
                    *slot = (1.0 - a) * before + a * *slot;
                }
            }
            d.last().copied().filter(|c| c.is_finite())
        })
        .collect()
}

/// Where `curve`, whose control points are `nurb`'s, goes through the plane through `origin`
/// with unit normal `normal` inside `interval`, and is farther than `tolerance` from it on both
/// sides before it meets the plane again: at each of these there is a crossing, whatever else is
/// near. `known` tells which of them are already found; those are left out.
///
/// # Errors
///
/// Those of the curve's evaluation.
pub(super) fn crossings_left_out(
    k: &Kernel,
    curve: &Curve,
    nurb: &NlCurve,
    interval: &Extent1d,
    (origin, normal): (Point3, Vec3),
    tolerance: f64,
    known: impl Fn(&Crossing) -> bool,
) -> Result<Vec<Crossing>> {
    let Ok(normal) = normal.unitize() else {
        return Ok(Vec::new());
    };
    let Some(at) = meetings(nurb, interval, origin, normal) else {
        return Ok(Vec::new());
    };
    // the height farthest from the plane between `a` and `b`
    let farthest = |a: f64, b: f64| -> Result<f64> {
        let mut far = 0.0_f64;
        for i in 1..SAMPLES {
            let s = f64::from(i) / f64::from(SAMPLES);
            let h = normal.dot(curve.evaluate_point(k, a + (b - a) * s)? - origin);
            if h.abs() > far.abs() {
                far = h;
            }
        }
        Ok(far)
    };
    let mut left_out = Vec::new();
    for (i, &t) in at.iter().enumerate() {
        let before = i
            .checked_sub(1)
            .and_then(|i| at.get(i).copied())
            .unwrap_or(interval.min());
        let after = at.get(i + 1).copied().unwrap_or(interval.max());
        let crossing = Crossing {
            t,
            alone: (t - before).min(after - t),
        };
        if crossing.alone.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) || known(&crossing)
        {
            continue;
        }
        let (a, b) = (farthest(before, t)?, farthest(t, after)?);
        if a.abs() > tolerance && b.abs() > tolerance && (a > 0.0) != (b > 0.0) {
            left_out.push(crossing);
        }
    }
    Ok(left_out)
}
