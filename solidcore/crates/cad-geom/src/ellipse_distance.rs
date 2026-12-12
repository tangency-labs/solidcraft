//! The closest points between a whole ellipse and a point, a segment, a whole circle, an unbounded
//! plane or another ellipse, on the ellipse itself rather than on a polyline drawn through it
//! (SolidCraft's Measure used a 97-point polyline, up to about 0.26 mm off on a 500 by 100
//! ellipse).
//!
//! The ellipse is `c + u·cos t + v·sin t`.
//!
//! - **A point:** Eberly's robust distance to an ellipse, the bracketed root of the quartic in
//!   the ellipse's own axes (D. Eberly, "Distance from a Point to an Ellipse, an Ellipsoid, or a
//!   Hyperellipsoid", Geometric Tools, 2013). It is global by construction. A point off the
//!   ellipse's plane uses its projection onto it; the height adds in quadrature.
//! - **A plane:** the signed height of the ellipse over it is `h + R·cos(t − φ)`, so the least
//!   distance is `max(0, |h| − R)`, a closed form.
//! - **A segment, a circle or another ellipse:** a certified branch-and-bound over `t`. The
//!   distance from a moving point to a fixed set is 1-Lipschitz in the point, and on an interval
//!   of `t` the point moves at most `L` per radian, its greatest speed there (see
//!   [`Ellipse::speed_bound`]). So on an interval of width `w`, the distance at its middle minus
//!   `L·w/2` is a lower bound for the whole interval. The search splits the interval with the
//!   least lower bound until the best distance found is within [`TOLERANCE`] times the
//!   ellipse's size of the least lower bound, or until [`SPLIT_CAP`] splits. The point of the
//!   other set nearest a point of the ellipse is a closed form for a segment and a circle, and
//!   Eberly's for another ellipse. Where the bound closes the answer is certified (up to the
//!   rounding of each distance, a few ulps of the coordinates, far below the tolerance); where
//!   the cap stops it, [`Closest::certified`] is false and [`Closest::gap`] says how much lower
//!   the true distance could still be.

use cad_values::Vec3;

use crate::UnitVec3;
use crate::det::{self, DetMath};
use crate::vec_geom::Vec3Geom;

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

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

/// The closest points of an ellipse and a target, and whether the search proved them closest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closest {
    /// The distance between [`Closest::on_ellipse`] and [`Closest::on_target`].
    pub distance: f64,
    /// The point on the ellipse.
    pub on_ellipse: Vec3,
    /// The point on the target.
    pub on_target: Vec3,
    /// True where a closed form gave the answer or the search's lower bound closed to within
    /// [`TOLERANCE`] of it; false where the search stopped at [`SPLIT_CAP`] first.
    pub certified: bool,
    /// How much lower than [`Closest::distance`] the true closest distance could be: 0 for a
    /// closed form, at most [`TOLERANCE`] times the ellipse's size where certified, and the
    /// bound left open where not.
    pub gap: f64,
}

/// How close the branch-and-bound's best distance must come to its least lower bound, relative
/// to the ellipse's size (its greatest speed in `t`, the semi-major axis for perpendicular axes).
pub const TOLERANCE: f64 = 1e-9;
/// The most intervals the branch-and-bound splits before it gives up on closing the bound. Real
/// cases close in at most about 160 000 (a line nearly along a 500 by 100 ellipse's flat side);
/// what can't close is a distance that is the same all round, such as a round ellipse against a
/// circle about the same centre, where every interval must shrink to the tolerance.
pub const SPLIT_CAP: usize = 400_000;
/// The intervals the search starts from.
const START: usize = 64;
/// Golden-section steps that polish the best parameter once the bound has closed: each keeps
/// 0.618 of the bracket, so 100 take it far below rounding.
const POLISH_STEPS: usize = 100;
/// The most bisection steps of Eberly's root: one per bit of an `f64`'s range. The bisection
/// stops sooner, once the midpoint equals an end.
const ROOT_STEPS: usize = 1100;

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

    /// The ellipse's own axes: the semi-axis lengths `a ≥ b ≥ 0` and the unit vectors along
    /// them. The major direction is `None` for an ellipse shrunk to its centre, the minor one
    /// for an ellipse flattened to a segment. `u` and `v` need not be perpendicular: turning `t`
    /// by `½·atan2(2u·v, |u|² − |v|²)` makes them so.
    fn axes(&self) -> (f64, f64, Option<Vec3>, Option<Vec3>) {
        let (uu, vv, uv) = (self.u.len2(), self.v.len2(), self.u.dot(self.v));
        let (major, minor) = if uv == 0.0 {
            if vv > uu {
                (self.v, self.u)
            } else {
                (self.u, self.v)
            }
        } else {
            let (s, c) = (0.5 * (2.0 * uv).det_atan2(uu - vv)).det_sin_cos();
            (self.u * c + self.v * s, self.v * c - self.u * s)
        };
        (
            major.len(),
            minor.len(),
            major.normalized(),
            minor.normalized(),
        )
    }

    /// The point of the ellipse nearest `p`, by Eberly's robust method in the ellipse's own
    /// axes: global, with no sampling. A point off the ellipse's plane is measured by its
    /// projection onto it.
    #[must_use]
    pub fn nearest(&self, p: Vec3) -> Vec3 {
        let (a, b, du, dv) = self.axes();
        let w = p - self.center;
        let Some(du) = du else {
            return self.center;
        };
        let x = w.dot(du);
        let Some(dv) = dv else {
            return self.center + du * x.clamp(-a, a);
        };
        let y = w.dot(dv);
        let (qx, qy) = nearest_in_quadrant(a, b, x.abs(), y.abs());
        self.center + du * qx.copysign(x) + dv * qy.copysign(y)
    }

    /// The most the point moves per radian while `t` runs over `[lo, hi]`. Its speed squared is
    /// `|u|²sin²t + |v|²cos²t − 2u·v·sin t·cos t`, at most `|u|²S² + |v|²C² + 2|u·v|·S·C` with
    /// `S` and `C` the greatest `|sin t|` and `|cos t|` on the interval. Over a whole turn this
    /// is at most `max(|u|, |v|)` for perpendicular axes.
    fn speed_bound(&self, lo: f64, hi: f64) -> f64 {
        let (uu, vv, uv) = (self.u.len2(), self.v.len2(), self.u.dot(self.v).abs());
        let s = greatest_abs(f64::det_sin, lo, hi, FRAC_PI_2);
        let c = greatest_abs(f64::det_cos, lo, hi, 0.0);
        det::sqrt(uu * s * s + vv * c * c + 2.0 * uv * s * c)
    }
}

/// The greatest `|g(t)|` for `t` in `[lo, hi]`, where `g` is `sin` or `cos`, whose `|g|` reaches
/// 1 at `peak + kπ` and is monotonic between: 1 if the interval holds such a point, else the
/// larger end.
fn greatest_abs(g: impl Fn(f64) -> f64, lo: f64, hi: f64, peak: f64) -> f64 {
    let k = ((lo - peak) / PI).ceil();
    if peak + k * PI <= hi {
        1.0
    } else {
        g(lo).abs().max(g(hi).abs())
    }
}

/// Eberly's nearest point on the ellipse `x²/e0² + y²/e1² = 1` (`e0 ≥ e1 > 0`) to `(y0, y1)`,
/// both non-negative. The nearest point is `(r0·y0/(s + r0), y1/(s + 1))` with `r0 = (e0/e1)²`,
/// for the one root `s` of `(r0·z0/(s + r0))² + (z1/(s + 1))² = 1` in `[z1 − 1, |(r0·z0, z1)| −
/// 1]` (`z = y/e`), found by bisection; the axes are their own cases.
fn nearest_in_quadrant(e0: f64, e1: f64, y0: f64, y1: f64) -> (f64, f64) {
    if y1 > 0.0 {
        if y0 > 0.0 {
            let (z0, z1) = (y0 / e0, y1 / e1);
            let g = z0 * z0 + z1 * z1 - 1.0;
            if g == 0.0 {
                return (y0, y1);
            }
            let r0 = (e0 / e1) * (e0 / e1);
            let s = quartic_root(r0, z0, z1, g);
            (r0 * y0 / (s + r0), y1 / (s + 1.0))
        } else {
            (0.0, e1)
        }
    } else {
        let (numer, denom) = (e0 * y0, e0 * e0 - e1 * e1);
        if numer < denom {
            let x = numer / denom;
            (e0 * x, e1 * det::sqrt((1.0 - x * x).max(0.0)))
        } else {
            (e0, 0.0)
        }
    }
}

/// The bracketed root of Eberly's equation (see [`nearest_in_quadrant`]).
fn quartic_root(r0: f64, z0: f64, z1: f64, g: f64) -> f64 {
    let n0 = r0 * z0;
    let mut s0 = z1 - 1.0;
    let mut s1 = if g < 0.0 {
        0.0
    } else {
        det::hypot(n0, z1) - 1.0
    };
    let mut s = 0.0;
    for _ in 0..ROOT_STEPS {
        s = 0.5 * (s0 + s1);
        if s == s0 || s == s1 {
            break;
        }
        let (q0, q1) = (n0 / (s + r0), z1 / (s + 1.0));
        let g = q0 * q0 + q1 * q1 - 1.0;
        if g > 0.0 {
            s0 = s;
        } else if g < 0.0 {
            s1 = s;
        } else {
            break;
        }
    }
    s
}

impl Target {
    /// The point of the target nearest `p`, in closed form or by Eberly's method: always the
    /// global nearest.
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

/// The closest points of ellipse `e` and target `x`, certified where [`Closest::certified`]
/// says so. `None` for numbers that are not finite.
#[must_use]
pub fn closest(e: &Ellipse, x: &Target) -> Option<Closest> {
    closest_capped(e, x, SPLIT_CAP)
}

/// [`closest`] with the branch-and-bound stopped after `cap` splits.
fn closest_capped(e: &Ellipse, x: &Target, cap: usize) -> Option<Closest> {
    let found = match *x {
        Target::Point(p) => {
            let q = e.nearest(p);
            Closest {
                distance: q.dist(p),
                on_ellipse: q,
                on_target: p,
                certified: true,
                gap: 0.0,
            }
        }
        Target::Plane { point, normal } => to_plane(e, point, normal),
        _ => search(e, x, cap),
    };
    let finite = found.distance.is_finite()
        && found.on_ellipse.is_finite()
        && found.on_target.is_finite()
        && found.gap.is_finite();
    finite.then_some(found)
}

/// The closest points of ellipse `e` and an unbounded plane. The ellipse's signed height over
/// the plane is `h + (n·u)·cos t + (n·v)·sin t = h + R·cos(t − φ)`. It crosses the plane where
/// `|h| ≤ R`, at `cos(t − φ) = −h/R`, and otherwise comes nearest at `t = φ` or `φ + π`, at
/// `|h| − R`.
fn to_plane(e: &Ellipse, point: Vec3, normal: UnitVec3) -> Closest {
    let n = normal.vec();
    let h = (e.center - point).dot(n);
    let (nu, nv) = (e.u.dot(n), e.v.dot(n));
    let r = det::hypot(nu, nv);
    let (cos_t, sin_t) = if r == 0.0 {
        (1.0, 0.0)
    } else {
        let (cp, sp) = (nu / r, nv / r);
        if h.abs() >= r {
            // Nearest at the low point (h > 0) or the high point (h < 0): t = φ + π or φ.
            let sign = if h > 0.0 { -1.0 } else { 1.0 };
            (sign * cp, sign * sp)
        } else {
            // Crossing at t = φ + acos(−h/R): cos(t − φ) = κ, sin(t − φ) = √(1 − κ²).
            let k = -h / r;
            let sk = det::sqrt((1.0 - k * k).max(0.0));
            (cp * k - sp * sk, sp * k + cp * sk)
        }
    };
    let on_ellipse = e.center + e.u * cos_t + e.v * sin_t;
    let on_target = on_ellipse - n * (on_ellipse - point).dot(n);
    Closest {
        distance: on_ellipse.dist(on_target),
        on_ellipse,
        on_target,
        certified: true,
        gap: 0.0,
    }
}

/// An interval of `t` waiting to be split, ordered so the heap pops the least lower bound first.
#[derive(Clone, Copy, Debug)]
struct Interval {
    lower: f64,
    lo: f64,
    hi: f64,
}

impl PartialEq for Interval {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Interval {}
impl PartialOrd for Interval {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Interval {
    fn cmp(&self, other: &Self) -> Ordering {
        other.lower.total_cmp(&self.lower)
    }
}

/// The certified branch-and-bound over `t` (see the module notes).
fn search(e: &Ellipse, x: &Target, cap: usize) -> Closest {
    let f = |t: f64| {
        let p = e.at(t);
        p.dist(x.nearest(p))
    };
    let tol = TOLERANCE * e.speed_bound(0.0, TAU);
    // The best parameter, its distance and the width of the interval it was the middle of.
    let mut best = (0.0, f64::INFINITY, TAU);
    let mut open = BinaryHeap::new();
    let visit = |lo: f64, hi: f64, best: &mut (f64, f64, f64), open: &mut BinaryHeap<Interval>| {
        let mid = 0.5 * (lo + hi);
        let d = f(mid);
        if d < best.1 {
            *best = (mid, d, hi - lo);
        }
        let lower = (d - e.speed_bound(lo, hi) * 0.5 * (hi - lo)).max(0.0);
        if lower < best.1 - tol {
            open.push(Interval { lower, lo, hi });
        }
    };
    for i in 0..START {
        let (lo, hi) = (
            TAU * i as f64 / START as f64,
            TAU * (i + 1) as f64 / START as f64,
        );
        visit(lo, hi, &mut best, &mut open);
    }
    let mut splits = 0;
    let certified = loop {
        let Some(&top) = open.peek() else {
            break true;
        };
        if best.1 - top.lower <= tol {
            break true;
        }
        if splits >= cap {
            break false;
        }
        open.pop();
        let mid = 0.5 * (top.lo + top.hi);
        visit(top.lo, mid, &mut best, &mut open);
        visit(mid, top.hi, &mut best, &mut open);
        splits += 1;
    };
    // The least lower bound still open: everything closed off lies above `best − tol`.
    let floor = open.peek().map_or(best.1, |i| i.lower);
    // Polish the best parameter within the interval it came from: this only lowers the best
    // distance, so the bound still holds and the gap only shrinks.
    let (t, _) = polish(&f, best.0 - best.2, best.0 + best.2, (best.0, best.1));
    let on_ellipse = e.at(t);
    let on_target = x.nearest(on_ellipse);
    let distance = on_ellipse.dist(on_target);
    Closest {
        distance,
        on_ellipse,
        on_target,
        certified,
        gap: (distance - floor).max(0.0),
    }
}

/// Golden-section search of `f` over `[lo, hi]`, returning `start` unless it finds lower.
fn polish(f: &impl Fn(f64) -> f64, lo: f64, hi: f64, start: (f64, f64)) -> (f64, f64) {
    let g = 0.5 * (5f64.sqrt() - 1.0);
    let (mut lo, mut hi) = (lo, hi);
    let (mut x1, mut x2) = (hi - g * (hi - lo), lo + g * (hi - lo));
    let (mut f1, mut f2) = (f(x1), f(x2));
    let mut best = start;
    for _ in 0..POLISH_STEPS {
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
    for (t, d) in [(x1, f1), (x2, f2)] {
        if d < best.1 {
            best = (t, d);
        }
    }
    best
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
            let c = closest(&e, &Target::Segment(foot - along, foot + along)).unwrap();
            let (d, p, q) = (c.distance, c.on_ellipse, c.on_target);
            let want = h - (250_000.0 * nx * nx + 10_000.0 * ny * ny).sqrt();
            assert!(c.certified, "{deg}°: {c:?}");
            assert!(c.gap <= TOLERANCE * 500.0, "{deg}°: {c:?}");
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
        let d = |p: Vec3| {
            let c = closest(&e, &Target::Point(p)).unwrap();
            assert!(c.certified && c.gap == 0.0, "{c:?}");
            c.distance
        };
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

    /// On a 1000 by 1 ellipse, a point inside near the end of the major axis, at (x, 0) with
    /// x < a − b²/a = 999.999, comes nearest off the axis at b·√(1 − x²/(a² − b²)), with the
    /// nearest point at x·a²/(a² − b²) along the major axis. Eberly's root gives it to rounding.
    #[test]
    fn a_point_near_the_end_of_a_long_thin_ellipse() {
        let e = flat(1000.0, 1.0);
        for x in [999.0f64, 999.9, 999.99] {
            let c = closest(&e, &Target::Point(Vec3::new(x, 0.0, 0.0))).unwrap();
            let want = (1.0 - x * x / (1e6 - 1.0)).sqrt();
            assert!((c.distance - want).abs() < 1e-12, "{x}: {c:?} want {want}");
            let foot = x * 1e6 / (1e6 - 1.0);
            assert!(
                (c.on_ellipse.x - foot).abs() < 1e-9,
                "{x}: {c:?} want x {foot}"
            );
        }
    }

    /// The case the old search (360 samples, golden section inside the two steps either side of
    /// each sampled dip) got wrong. On a 1000 by 1 ellipse, a segment runs between a point 0.01
    /// inside the ellipse at t = 1.5° and a point 0.001 inside it at t = −0.35°. Both dips lie
    /// in the one sampled bracket round t = 0, and the golden section there followed the
    /// shallower one, reading 0.01. The segment heads into the ellipse from each end (its
    /// direction has a negative dot with the outward normal there), so its nearest approach is
    /// the deeper end's: exactly 0.001, its distance along the normal at t = −0.35°, well inside
    /// the radius of curvature there (about 0.24).
    #[test]
    fn two_dips_in_one_sample_step_both_get_looked_at() {
        let e = flat(1000.0, 1.0);
        let inside = |deg: f64, depth: f64| {
            let p = e.at(deg.to_radians());
            let n = Vec3::new(p.x / 1e6, p.y, 0.0).normalized().unwrap();
            p - n * depth
        };
        let (a, b) = (inside(1.5, 0.01), inside(-0.35, 0.001));
        let c = closest(&e, &Target::Segment(a, b)).unwrap();
        assert!(c.certified, "{c:?}");
        assert!((c.distance - 0.001).abs() < 1e-9, "{c:?}");
        assert!(
            c.on_target.dist(b) < 1e-6,
            "{c:?}: nearest at the deeper end"
        );
    }

    /// Stopped after a handful of splits the search can't close its bound: it says so, and its
    /// gap covers the distance it would have found.
    #[test]
    fn a_search_stopped_at_its_cap_says_it_is_approximate() {
        let e = flat(500.0, 100.0);
        let (nx, ny) = (80f64.to_radians().det_cos(), 80f64.to_radians().det_sin());
        let foot = Vec3::new(nx * 600.0, ny * 600.0, 0.0);
        let along = Vec3::new(-ny, nx, 0.0) * 2000.0;
        let line = Target::Segment(foot - along, foot + along);
        let want = 600.0 - (250_000.0 * nx * nx + 10_000.0 * ny * ny).sqrt();
        let c = closest_capped(&e, &line, 10).unwrap();
        assert!(!c.certified, "{c:?}");
        assert!(c.gap > TOLERANCE * 500.0, "{c:?}");
        assert!(
            c.distance >= want - 1e-9,
            "{c:?}: never below the true distance"
        );
        assert!(
            c.distance - c.gap <= want + 1e-9,
            "{c:?}: the gap reaches the true distance"
        );
        // A distance the same all round never closes within the cap: a round ellipse of radius
        // 10 against a circle of radius 20 about the same centre is 10 everywhere.
        let round = flat(10.0, 10.0);
        let up = UnitVec3::new(Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let ring = Target::Circle {
            center: Vec3::new(0.0, 0.0, 0.0),
            axis: up,
            radius: 20.0,
        };
        let c = closest(&round, &ring).unwrap();
        assert!(!c.certified, "{c:?}");
        assert!((c.distance - 10.0).abs() < 1e-12, "{c:?}");
        assert!(c.gap > 0.0 && c.gap < 1e-3, "{c:?}");
    }

    /// Two ellipses, one the other moved 30 along X: the gap between them is 30 − 2·10 along the
    /// major axis. A circle round the centre of radius 20 touches the ellipse at its major ends.
    /// A plane 2 above the ellipse's plane is 2 from it; one tilted through it crosses it.
    #[test]
    fn an_ellipse_or_circle_against_an_ellipse() {
        let e = flat(10.0, 4.0);
        let moved = Ellipse {
            center: Vec3::new(30.0, 0.0, 0.0),
            ..e
        };
        let c = closest(&e, &Target::Ellipse(moved)).unwrap();
        assert!(c.certified, "{c:?}");
        assert!((c.distance - 10.0).abs() < 1e-9, "{c:?}");
        let up = UnitVec3::new(Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let c = closest(
            &e,
            &Target::Circle {
                center: Vec3::new(0.0, 0.0, 0.0),
                axis: up,
                radius: 20.0,
            },
        )
        .unwrap();
        assert!(c.certified, "{c:?}");
        assert!((c.distance - 10.0).abs() < 1e-9, "{c:?}");
        let c = closest(
            &e,
            &Target::Plane {
                point: Vec3::new(0.0, 0.0, 2.0),
                normal: up,
            },
        )
        .unwrap();
        assert!((c.distance - 2.0).abs() < 1e-12, "{c:?}");
        // Tilted 45° about Y through (5, 0, 0): the ellipse runs from x = −10 to 10 so it
        // crosses; the crossing point lies on both.
        let tilted = UnitVec3::new(Vec3::new(1.0, 0.0, 1.0)).unwrap();
        let c = closest(
            &e,
            &Target::Plane {
                point: Vec3::new(5.0, 0.0, 0.0),
                normal: tilted,
            },
        )
        .unwrap();
        assert!(c.distance < 1e-12, "{c:?}");
        assert!((c.on_ellipse.x - 5.0).abs() < 1e-12, "{c:?}");
        // Tilted the same way through (15, 0, 0), clear of it: the ellipse's height over it is
        // (10·cos t − 15)/√2, least in size at the end (10, 0, 0), (15 − 10)/√2 away.
        let c = closest(
            &e,
            &Target::Plane {
                point: Vec3::new(15.0, 0.0, 0.0),
                normal: tilted,
            },
        )
        .unwrap();
        assert!((c.distance - 5.0 / 2f64.sqrt()).abs() < 1e-12, "{c:?}");
    }

    /// Axes given at an angle to each other describe the same ellipse; its nearest point to a
    /// point is found in its own axes all the same.
    #[test]
    fn axes_that_are_not_perpendicular_are_turned_into_its_own() {
        let e = flat(5.0, 3.0);
        let t0: f64 = 0.4;
        let skew = Ellipse {
            center: e.center,
            u: e.u * t0.det_cos() + e.v * t0.det_sin(),
            v: e.u * (t0 + 1.0).det_cos() + e.v * (t0 + 1.0).det_sin(),
        };
        let p = Vec3::new(7.0, 2.0, 0.0);
        let q = skew.nearest(p);
        let brute = (0..200_000)
            .map(|i| skew.at(TAU * f64::from(i) / 200_000.0).dist(p))
            .fold(f64::INFINITY, f64::min);
        let on = (0..200_000)
            .map(|i| skew.at(TAU * f64::from(i) / 200_000.0).dist(q))
            .fold(f64::INFINITY, f64::min);
        assert!(
            on < 1e-3,
            "{q:?} lies on the ellipse ({on} from its samples)"
        );
        assert!(q.dist(p) <= brute + 1e-12, "{} vs {brute}", q.dist(p));
        assert!(brute - q.dist(p) < 1e-6, "{} vs {brute}", q.dist(p));
    }
}
