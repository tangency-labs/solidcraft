//! The closest points between a whole ellipse and a point, a segment, a whole circle, an unbounded
//! plane or another ellipse, on the ellipse itself rather than on a polyline drawn through it
//! (SolidCraft's Measure used a 97-point polyline, up to about 0.26 mm off on a 500 by 100
//! ellipse).
//!
//! The ellipse is `c + u·cos t + v·sin t`. The distance from a point of it to the other item has
//! a closed form for a point, a segment, a whole circle and an unbounded plane, and for another
//! ellipse it is this same search. The search samples `t` all the way round, then narrows every
//! sampled dip by golden-section search down to rounding, and keeps the lowest.

use cad_values::Vec3;

use crate::UnitVec3;
use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

use std::f64::consts::TAU;

/// An ellipse: its centre and its semi-major and semi-minor axis vectors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    /// The centre.
    pub center: Vec3,
    /// From the centre to the end of the major axis (any axis will do: the two need only be
    /// perpendicular).
    pub u: Vec3,
    /// From the centre to the end of the other axis.
    pub v: Vec3,
}

/// What an ellipse is measured against.
#[derive(Clone, Copy, Debug)]
pub enum Target {
    /// A point.
    Point(Vec3),
    /// The segment between two points.
    Segment(Vec3, Vec3),
    /// A whole circle.
    Circle {
        /// Its centre.
        center: Vec3,
        /// The normal of its plane.
        axis: UnitVec3,
        /// Its radius.
        radius: f64,
    },
    /// A plane that runs on for ever (a datum plane).
    Plane {
        /// A point on it.
        point: Vec3,
        /// Its normal.
        normal: UnitVec3,
    },
    /// Another whole ellipse.
    Ellipse(Ellipse),
}

/// Samples round the ellipse before narrowing. A dip narrower than a sample's step would need an
/// ellipse over 100 times longer than wide, and its depth is still within the step's chord.
const SAMPLES: usize = 360;
/// The lowest sampled dips that are narrowed.
const DIPS: usize = 8;
/// Golden-section steps: each keeps 0.618 of the bracket, so 80 take a step of 2π/180 to below
/// rounding.
const STEPS: usize = 80;

impl Ellipse {
    /// The ellipse in the plane through `center` with normal `normal`, its major axis running to
    /// `major_end` and its other semi-axis `minor_radius` long, as a sketch draws one. `None` for
    /// a major axis of no length or along the normal.
    #[must_use]
    pub fn in_plane(
        center: Vec3,
        major_end: Vec3,
        normal: UnitVec3,
        minor_radius: f64,
    ) -> Option<Ellipse> {
        let u = major_end - center;
        let v = normal.vec().cross(u).normalized()? * minor_radius;
        (u.is_finite() && v.is_finite()).then_some(Ellipse { center, u, v })
    }

    /// The point at parameter `t`: `c + u·cos t + v·sin t`.
    #[must_use]
    pub fn at(&self, t: f64) -> Vec3 {
        self.center + self.u * t.det_cos() + self.v * t.det_sin()
    }

    /// The point of the ellipse nearest `p`.
    #[must_use]
    pub fn nearest(&self, p: Vec3) -> Vec3 {
        let (t, _) = least(|t| (self.at(t) - p).len2());
        self.at(t)
    }
}

/// The parameter `t` round an ellipse (in `[0, 2π)` or just past its ends) where `f` is least,
/// and its value there.
fn least(f: impl Fn(f64) -> f64) -> (f64, f64) {
    let step = TAU / SAMPLES as f64;
    let vals: Vec<f64> = (0..SAMPLES).map(|i| f(step * i as f64)).collect();
    let at = |i: usize| vals.get(i % SAMPLES).copied().unwrap_or(f64::INFINITY);
    let mut dips: Vec<(usize, f64)> = (0..SAMPLES)
        .map(|i| (i, at(i)))
        .filter(|&(i, v)| v <= at(i + SAMPLES - 1) && v <= at(i + 1))
        .collect();
    dips.sort_by(|a, b| a.1.total_cmp(&b.1));
    let g = 0.5 * (5f64.sqrt() - 1.0);
    let mut best = (0.0, f64::INFINITY);
    for &(i, v) in dips.iter().take(DIPS) {
        let (mut lo, mut hi) = (step * (i as f64 - 1.0), step * (i as f64 + 1.0));
        let (mut x1, mut x2) = (hi - g * (hi - lo), lo + g * (hi - lo));
        let (mut f1, mut f2) = (f(x1), f(x2));
        for _ in 0..STEPS {
            if f1 <= f2 {
                hi = x2;
                (x2, f2) = (x1, f1);
                x1 = hi - g * (hi - lo);
                f1 = f(x1);
            } else {
                lo = x1;
                (x1, f1) = (x2, f2);
                x2 = lo + g * (hi - lo);
                f2 = f(x2);
            }
        }
        for (t, v) in [(x1, f1), (x2, f2), (step * i as f64, v)] {
            if v < best.1 {
                best = (t, v);
            }
        }
    }
    best
}

impl Target {
    /// The point of the target nearest `p`.
    fn nearest(&self, p: Vec3) -> Vec3 {
        match *self {
            Target::Point(q) => q,
            Target::Segment(a, b) => {
                let d = b - a;
                let len2 = d.len2();
                if len2.is_nan() || len2 <= 0.0 {
                    return a;
                }
                a + d * ((p - a).dot(d) / len2).clamp(0.0, 1.0)
            }
            Target::Circle {
                center,
                axis,
                radius,
            } => {
                let w = p - center;
                let radial = w - axis.vec() * w.dot(axis.vec());
                // A point on the axis is as near every point of the circle: any one will do.
                center + radial.normalized().unwrap_or_else(|| axis.vec().any_perp()) * radius
            }
            Target::Plane { point, normal } => p - normal.vec() * (p - point).dot(normal.vec()),
            Target::Ellipse(e) => e.nearest(p),
        }
    }
}

/// The closest points of ellipse `e` and target `x`: the distance, the point on the ellipse and
/// the point on the target. `None` for numbers that are not finite.
#[must_use]
pub fn closest(e: &Ellipse, x: &Target) -> Option<(f64, Vec3, Vec3)> {
    let (t, d) = least(|t| {
        let p = e.at(t);
        p.dist(x.nearest(p))
    });
    let p = e.at(t);
    let q = x.nearest(p);
    (d.is_finite() && p.is_finite() && q.is_finite()).then_some((p.dist(q), p, q))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(a: f64, b: f64) -> Ellipse {
        Ellipse {
            center: Vec3::new(0.0, 0.0, 0.0),
            u: Vec3::new(a, 0.0, 0.0),
            v: Vec3::new(0.0, b, 0.0),
        }
    }

    /// A line of unit normal `n` at offset `h` clear of the ellipse lies `h − √(a²nx² + b²ny²)`
    /// from it: the support function of the ellipse.
    #[test]
    fn a_line_clear_of_an_ellipse_lies_its_support_distance_away() {
        let e = flat(500.0, 100.0);
        for deg in [5.0f64, 30.0, 47.0, 80.0] {
            let (nx, ny) = (deg.to_radians().det_cos(), deg.to_radians().det_sin());
            let h = 600.0;
            let foot = Vec3::new(nx * h, ny * h, 0.0);
            let along = Vec3::new(-ny, nx, 0.0) * 2000.0;
            let (d, p, q) = closest(&e, &Target::Segment(foot - along, foot + along)).unwrap();
            let want = h - (250_000.0 * nx * nx + 10_000.0 * ny * ny).sqrt();
            assert!((d - want).abs() < 1e-9, "{deg}°: {d} want {want}");
            assert!(
                (p.x * p.x / 250_000.0 + p.y * p.y / 10_000.0 - 1.0).abs() < 1e-12,
                "{p:?} is on the ellipse"
            );
            assert!(
                (q.x * nx + q.y * ny - h).abs() < 1e-9,
                "{q:?} is on the line"
            );
        }
    }

    /// A point on the major axis beyond the end, and one on the minor axis, are as far as the
    /// nearer vertex; a point inside, at (x, 0) with x < a − b²/a, comes nearest off the axes, at
    /// distance b·√(1 − x²/(a² − b²)).
    #[test]
    fn a_point_comes_nearest_where_the_closed_form_says() {
        let e = flat(5.0, 3.0);
        let d = |p: Vec3| closest(&e, &Target::Point(p)).unwrap().0;
        assert!((d(Vec3::new(9.0, 0.0, 0.0)) - 4.0).abs() < 1e-12);
        assert!((d(Vec3::new(0.0, 7.0, 0.0)) - 4.0).abs() < 1e-12);
        let x: f64 = 1.0;
        let want = 3.0 * (1.0 - x * x / (25.0 - 9.0)).sqrt();
        assert!(
            (d(Vec3::new(x, 0.0, 0.0)) - want).abs() < 1e-12,
            "{} want {want}",
            d(Vec3::new(x, 0.0, 0.0))
        );
        // Off the plane the height adds in quadrature.
        assert!((d(Vec3::new(9.0, 0.0, 3.0)) - 5.0).abs() < 1e-12);
    }

    /// Two ellipses, one the other moved 30 along X: the gap between them is 30 − 2·10 along the
    /// major axis. A circle round the centre of radius 20 touches the ellipse at its major ends.
    #[test]
    fn an_ellipse_or_circle_against_an_ellipse() {
        let e = flat(10.0, 4.0);
        let moved = Ellipse {
            center: Vec3::new(30.0, 0.0, 0.0),
            ..e
        };
        let (d, ..) = closest(&e, &Target::Ellipse(moved)).unwrap();
        assert!((d - 10.0).abs() < 1e-9, "{d}");
        let up = UnitVec3::new(Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let (d, ..) = closest(
            &e,
            &Target::Circle {
                center: Vec3::new(0.0, 0.0, 0.0),
                axis: up,
                radius: 20.0,
            },
        )
        .unwrap();
        assert!((d - 10.0).abs() < 1e-9, "{d}");
        let (d, ..) = closest(
            &e,
            &Target::Plane {
                point: Vec3::new(0.0, 0.0, 2.0),
                normal: up,
            },
        )
        .unwrap();
        assert!((d - 2.0).abs() < 1e-12, "{d}");
    }
}
