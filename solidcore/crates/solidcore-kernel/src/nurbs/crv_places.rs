//! Every place where a NURBS curve passes a point, not only the nearest: a curve that comes back
//! to a point it has been at passes it more than once. Found by halving the curve's Bezier pieces
//! and dropping each part whose control points' box lies farther from the point than asked (the
//! curve is inside that box), so no place is missed.

use super::bezier;
use super::crv_basic::Curve;
use super::knots::Side;
use super::math::CPoint;
use crate::error::{Result, SolidError};
use crate::math::Vec3;

const OP: &str = "nurbs::crv_places::Curve::places_near";

/// A part of the curve is a place once it is this fraction of the curve's parameters.
const PLACE: f64 = 1e-12;

/// The most parts looked at: a bound on the work of a curve that lies along the point's
/// neighbourhood.
const MAX_PARTS: usize = 1 << 16;

/// Newton's stops for the place itself: a point met, and a foot's cosine.
const MET: f64 = 1e-12;
const SQUARE: f64 = 1e-12;

impl Curve {
    /// The parameters, increasing, at which the curve passes within `reach` of `p`: one for each
    /// separate stretch of the curve inside that distance, where the stretch is nearest `p`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a value not finite, `reach` not positive, a weight not positive, or a
    /// curve that runs so long beside `p` that its stretches cannot be told apart in
    /// a bounded number of steps; the errors of [`Curve::decompose_bez`].
    pub fn places_near(&self, p: Vec3, reach: f64) -> Result<Vec<f64>> {
        let finite = p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
        if !finite || !reach.is_finite() || reach <= 0.0 {
            return Err(SolidError::invalid_input(
                OP,
                "a point and a positive distance",
            ));
        }
        let knots = self.knots();
        let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
            return Err(SolidError::invalid_input(OP, "a curve without knots"));
        };
        let least = PLACE * (last - first);
        let degree = self.degree();
        // Parts still to look at, the earliest on top, so places come in order.
        let mut parts: Vec<(Vec<CPoint>, f64, f64)> = Vec::new();
        for piece in self.decompose_bez()?.into_iter().rev() {
            let (Some(&a), Some(&b)) = (piece.knots().first(), piece.knots().last()) else {
                continue;
            };
            // A plain curve's points carry no weight: all ones, so its boxes are read as a
            // rational one's are.
            let mut net = piece.cpts().to_vec();
            if !self.is_rational() {
                for c in &mut net {
                    c.w = 1.0;
                }
            }
            if net.iter().any(|c| c.w.is_nan() || c.w <= 0.0) {
                return Err(SolidError::invalid_input(
                    OP,
                    "a weight that is not positive",
                ));
            }
            parts.push((net, a, b));
        }
        let mut stretches: Vec<(f64, f64)> = Vec::new();
        let mut looked = 0usize;
        while let Some((net, a, b)) = parts.pop() {
            looked += 1;
            if looked > MAX_PARTS {
                return Err(SolidError::invalid_input(
                    OP,
                    "a curve that runs beside the point",
                ));
            }
            let (gap, size) = box_gap(&net, p);
            if gap > reach {
                continue;
            }
            if size <= 0.5 * reach || b - a <= least {
                match stretches.last_mut() {
                    Some(s) if a <= s.1 => s.1 = b,
                    _ => stretches.push((a, b)),
                }
                continue;
            }
            let mid = 0.5 * (a + b);
            let (left, right) = bezier::split(&net, degree, 0.5)?;
            parts.push((right, mid, b));
            parts.push((left, a, mid));
        }
        // A stretch's box may reach the point where the curve does not: only its foot tells.
        let mut places = Vec::with_capacity(stretches.len());
        for (a, b) in stretches {
            let mid = 0.5 * (a + b);
            let found = self.closest_pt_search(p, mid, MET, SQUARE, 32)?;
            let (mut at, mut point) = (mid, self.eval(mid, Side::Left)?);
            for end in [a, b] {
                let q = self.eval(end, Side::Left)?;
                if (q - p).length() < (point - p).length() {
                    (at, point) = (end, q);
                }
            }
            if let Some((u, q)) = found.best {
                let slack = b - a;
                if u >= a - slack
                    && u <= b + slack
                    && u >= first
                    && u <= last
                    && (q - p).length() < (point - p).length()
                {
                    (at, point) = (u, q);
                }
            }
            if (point - p).length() <= reach {
                places.push(at);
            }
        }
        Ok(places)
    }
}

/// The distance from `p` to the box of the points of `net` (its curve lies inside it), and the
/// box's diagonal.
fn box_gap(net: &[CPoint], p: Vec3) -> (f64, f64) {
    let at = p.to_array();
    let mut gap = 0.0;
    let mut size = 0.0;
    for (axis, &x) in at.iter().enumerate() {
        let (lo, hi) = net
            .iter()
            .filter_map(|c| c.to_array().get(axis).map(|v| v / c.w))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            });
        let out = (lo - x).max(x - hi).max(0.0);
        gap += out * out;
        size += (hi - lo) * (hi - lo);
    }
    (gap.sqrt(), size.sqrt())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn curve(points: &[[f64; 3]], degree: usize, inner: &[f64]) -> Curve {
        let net = points
            .iter()
            .map(|p| CPoint::from_point(Vec3::new(p[0], p[1], p[2])))
            .collect();
        let mut knots = vec![0.0; degree + 1];
        knots.extend_from_slice(inner);
        knots.extend(vec![1.0; degree + 1]);
        Curve::new(net, degree, knots).unwrap()
    }

    /// The cubic (0,0) (4,3) (-3,3) (1,0) is its own mirror image in x = 1/2 and crosses itself
    /// there, at two parameters as far to either side of 1/2. Its ends are met once.
    #[test]
    fn a_point_the_curve_crosses_twice_is_two_places() {
        let c = curve(
            &[
                [0.0, 0.0, 0.0],
                [4.0, 3.0, 0.0],
                [-3.0, 3.0, 0.0],
                [1.0, 0.0, 0.0],
            ],
            3,
            &[],
        );
        // x(t) = 12 t (1-t)^2 - 9 t^2 (1-t) + t^3; with t = 1/2 + h, x - 1/2 = 22 h^3 - 4.5 h.
        let h = (4.5f64 / 22.0).sqrt();
        let y = 9.0 * (0.25 - h * h);
        let places = c.places_near(Vec3::new(0.5, y, 0.0), 1e-7).unwrap();
        let [a, b] = places[..] else {
            panic!("{places:?}")
        };
        assert!((a - (0.5 - h)).abs() < 1e-9 && (b - (0.5 + h)).abs() < 1e-9);
        assert_eq!(c.places_near(Vec3::ZERO, 1e-7).unwrap(), [0.0]);
        assert_eq!(
            c.places_near(Vec3::new(1.0, 0.0, 0.0), 1e-7).unwrap(),
            [1.0]
        );
        assert!(c
            .places_near(Vec3::new(0.5, y + 1e-3, 0.0), 1e-7)
            .unwrap()
            .is_empty());
    }

    /// Out along x to 10 and back 2e-4 beside: the point at 4 on the way out is one place, a
    /// point between the two ways two when the distance reaches both.
    #[test]
    fn places_closer_together_than_they_are_long_are_told_apart() {
        let c = curve(
            &[[0.0, 0.0, 0.0], [10.0, 1e-4, 0.0], [0.0, 2e-4, 0.0]],
            1,
            &[0.5],
        );
        let out = c.places_near(Vec3::new(4.0, 4e-5, 0.0), 1e-6).unwrap();
        assert!(matches!(out[..], [t] if (t - 0.2).abs() < 1e-9), "{out:?}");
        let both = c.places_near(Vec3::new(4.0, 1e-4, 0.0), 1e-3).unwrap();
        assert!(
            matches!(both[..], [a, b] if (a - 0.2).abs() < 1e-4 && (b - 0.8).abs() < 1e-4),
            "{both:?}"
        );
    }

    /// A quarter circle of radius 1 as a rational quadratic: its middle is met at 1/2, the
    /// middle of its control triangle's hypotenuse is not on it.
    #[test]
    fn a_rational_curve_is_met_where_it_runs() {
        let w = 0.5f64.sqrt();
        let net = vec![
            CPoint::new(1.0, 0.0, 0.0, 1.0),
            CPoint::new(w, w, 0.0, w),
            CPoint::new(0.0, 1.0, 0.0, 1.0),
        ];
        let c = Curve::new(net, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let on = c.places_near(Vec3::new(w, w, 0.0), 1e-7).unwrap();
        assert!(matches!(on[..], [t] if (t - 0.5).abs() < 1e-9), "{on:?}");
        assert!(c
            .places_near(Vec3::new(0.5, 0.5, 0.0), 1e-3)
            .unwrap()
            .is_empty());
    }

    /// Input that has no answer is refused, never a panic.
    #[test]
    fn hostile_places_are_refused() {
        let c = curve(&[[0.0; 3], [1.0, 0.0, 0.0]], 1, &[]);
        assert!(c.places_near(Vec3::new(f64::NAN, 0.0, 0.0), 1e-6).is_err());
        assert!(c.places_near(Vec3::ZERO, 0.0).is_err());
        assert!(c.places_near(Vec3::ZERO, f64::INFINITY).is_err());
    }
}
