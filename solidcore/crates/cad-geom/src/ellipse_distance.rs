//! The closest points between an ellipse, whole or over a range of its parameter, and a point, a
//! segment, a circle or circular arc, an unbounded plane or another whole ellipse, on the ellipse
//! itself rather than on a polyline drawn through it (SolidCraft's Measure used a 97-point
//! polyline, up to about 0.26 mm off on a 500 by 100 ellipse). solidcore-ops' curve queries call
//! it for ellipse records, so every caller gets the one method.
//!
//! The ellipse is `c + u·cos t + v·sin t`, over `t` in `[lo, hi]` (at most one turn).
//!
//! - **A point:** Eberly's robust distance to an ellipse, the bracketed root of the quartic in
//!   the ellipse's own axes (D. Eberly, "Distance from a Point to an Ellipse, an Ellipsoid, or a
//!   Hyperellipsoid", Geometric Tools, 2013). It is global by construction. A point off the
//!   ellipse's plane uses its projection onto it; the height adds in quadrature. Over a range
//!   that leaves out Eberly's foot, the branch-and-bound below.
//! - **A plane:** the signed height of the ellipse over it is `h + R·cos(t − φ)`, so the least
//!   distance is `max(0, |h| − R)`, a closed form. Over a range that leaves out where it is
//!   reached, the branch-and-bound below.
//! - **A segment, a circle or arc, or another ellipse:** a certified branch-and-bound over `t`. The
//!   distance from a moving point to a fixed set is 1-Lipschitz in the point, and on an interval
//!   of `t` the point moves at most `L` per radian, its greatest speed there (see
//!   [`Ellipse::speed_bound`]). So on an interval of width `w`, the distance at its middle minus
//!   `L·w/2` is a lower bound for the whole interval. The search splits the interval with the
//!   least lower bound until the best distance found is within [`TOLERANCE`] times the
//!   ellipse's size of the least lower bound, or until [`SPLIT_CAP`] splits. The point of the
//!   other set nearest a point of the ellipse is a closed form for a segment, a circle and an arc,
//!   and Eberly's for another ellipse. The caller's `cancelled` is asked every [`CANCEL_POLL`]
//!   splits, so a live measurement stays cancellable. Where the bound closes the answer is certified (up to the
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
    /// A circular arc: from `center + radius·start`, `angle` radians round `axis` by the right
    /// hand.
    Arc {
        /// Its centre.
        center: Vec3,
        /// The normal of its plane.
        axis: UnitVec3,
        /// The unit direction from the centre to its start, perpendicular to `axis`.
        start: Vec3,
        /// Its radius.
        radius: f64,
        /// How far round it runs, in radians, in `(0, 2π]`.
        angle: f64,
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
    /// The ellipse's parameter `t` at [`Closest::on_ellipse`], within the range asked.
    pub parameter: f64,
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
/// The intervals a whole turn's search starts from (a range, its share, at least one).
const START: usize = 64;
/// Splits between two asks of the caller's `cancelled`.
pub const CANCEL_POLL: usize = 1024;

/// The search was stopped by its caller's `cancelled`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;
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

    /// The ellipse `origin + a·cos t·x_axis + b·sin t·y_axis`, as an ellipse record has it (the
    /// same parameter).
    #[must_use]
    pub fn from_frame(origin: Vec3, x_axis: Vec3, y_axis: Vec3, a: f64, b: f64) -> Ellipse {
        Ellipse {
            center: origin,
            u: x_axis * a,
            v: y_axis * b,
        }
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

    /// The parameter `t` of a point `q` on the ellipse: `cos t` and `sin t` solve
    /// `u·cos t + v·sin t = q − c` in the least-squares sense. `None` for an ellipse with no area
    /// (its axes parallel, or one of no length), where `t` is not fixed by the point.
    fn param_of(&self, q: Vec3) -> Option<f64> {
        let w = q - self.center;
        let (uu, vv, uv) = (self.u.len2(), self.v.len2(), self.u.dot(self.v));
        let det = uu * vv - uv * uv;
        if det.is_nan() || det <= 1e-24 * uu * vv {
            return None;
        }
        let (wu, wv) = (w.dot(self.u), w.dot(self.v));
        let (c, s) = ((vv * wu - uv * wv) / det, (uu * wv - uv * wu) / det);
        let t = s.det_atan2(c);
        t.is_finite().then_some(t)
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
/// both non-negative. The nearest point is `(r0·y0/(w + r0 − 1), y1/w)` with `r0 = (e0/e1)²`, for
/// the one root `w` of `(r0·z0/(w + r0 − 1))² + (z1/w)² = 1` in `[z1, |(r0·z0, z1)|]` (`z = y/e`),
/// found by bisection; the axes are their own cases. The root is `s + 1` of Eberly's `s`: close to
/// the longer axis it is about as small as `y1`, and `s` itself has no digits left for that.
fn nearest_in_quadrant(e0: f64, e1: f64, y0: f64, y1: f64) -> (f64, f64) {
    if y1 > 0.0 {
        if y0 > 0.0 {
            let (z0, z1) = (y0 / e0, y1 / e1);
            let g = z0 * z0 + z1 * z1 - 1.0;
            if g == 0.0 {
                return (y0, y1);
            }
            let r0 = (e0 / e1) * (e0 / e1);
            let w = quartic_root(r0, z0, z1, g);
            (r0 * y0 / (w + (r0 - 1.0)), y1 / w)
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
    let mut w0 = z1;
    let mut w1 = if g < 0.0 { 1.0 } else { det::hypot(n0, z1) };
    let mut w = w1;
    for _ in 0..ROOT_STEPS {
        w = 0.5 * (w0 + w1);
        if w == w0 || w == w1 {
            break;
        }
        let (q0, q1) = (n0 / (w + (r0 - 1.0)), z1 / w);
        let g = q0 * q0 + q1 * q1 - 1.0;
        if g > 0.0 {
            w0 = w;
        } else if g < 0.0 {
            w1 = w;
        } else {
            break;
        }
    }
    w
}

impl Target {
    /// The arc from `center + radius·start` running `angle` radians round `axis`, `start` taken
    /// across `axis` (its part along it dropped) and to length 1. `None` for a `start` along
    /// `axis`, a radius not finite or below 0, or an angle outside `(0, 2π]`.
    #[must_use]
    pub fn arc(
        center: Vec3,
        axis: UnitVec3,
        start: Vec3,
        radius: f64,
        angle: f64,
    ) -> Option<Target> {
        let n = axis.vec();
        let start = (start - n * start.dot(n)).normalized()?;
        let ok = center.is_finite()
            && radius.is_finite()
            && radius >= 0.0
            && angle > 0.0
            && angle <= TAU;
        ok.then_some(Target::Arc {
            center,
            axis,
            start,
            radius,
            angle,
        })
    }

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
            Target::Arc {
                center,
                axis,
                start,
                radius,
                angle,
            } => {
                // The distance to the point of the circle at angle θ grows with how far θ is round
                // from the point's own angle φ (`h² + ρ² + r² − 2ρr·cos(θ − φ)`), so the arc's
                // nearest point is the circle's where φ is on the arc, and else the end nearer
                // round. A point on the axis is as near every point: the start will do.
                let n = axis.vec();
                let y = n.cross(start);
                let w = p - center;
                let radial = w - n * w.dot(n);
                let at = |a: f64| center + (start * a.det_cos() + y * a.det_sin()) * radius;
                if radial.normalized().is_none() {
                    return at(0.0);
                }
                let mut phi = radial.dot(y).det_atan2(radial.dot(start));
                if phi < 0.0 {
                    phi += TAU;
                }
                if phi <= angle {
                    at(phi)
                } else if phi - angle <= TAU - phi {
                    at(angle)
                } else {
                    at(0.0)
                }
            }
            Target::Plane { point, normal } => p - normal.vec() * (p - point).dot(normal.vec()),
            Target::Ellipse(e) => e.nearest(p),
        }
    }
}

/// The closest points of the whole ellipse `e` and target `x`, certified where
/// [`Closest::certified`] says so. `None` for numbers that are not finite.
#[must_use]
pub fn closest(e: &Ellipse, x: &Target) -> Option<Closest> {
    closest_over(e, [0.0, TAU], x, &|| false).unwrap_or(None)
}

/// The closest points of ellipse `e` over `range` of its parameter (`lo ≤ hi`, at most one turn
/// counted) and target `x`, certified where [`Closest::certified`] says so. `cancelled` is asked
/// every [`CANCEL_POLL`] splits of the search. `None` for a range or numbers that are not
/// finite.
///
/// # Errors
/// [`Cancelled`] once `cancelled` says so.
pub fn closest_over(
    e: &Ellipse,
    range: [f64; 2],
    x: &Target,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Closest>, Cancelled> {
    capped(e, range, x, SPLIT_CAP, cancelled)
}

/// `t` as a parameter in `[lo, hi]` (by whole turns), if it is one: within rounding of an end
/// counts.
fn within(t: f64, lo: f64, hi: f64) -> Option<f64> {
    let t = lo + (t - lo).rem_euclid(TAU);
    let slack = 1e-12 * (1.0 + lo.abs().max(hi.abs()));
    if t <= hi + slack {
        Some(t.min(hi))
    } else if t >= lo + TAU - slack {
        Some(lo)
    } else {
        None
    }
}

/// [`closest_over`] with the branch-and-bound stopped after `cap` splits.
fn capped(
    e: &Ellipse,
    range: [f64; 2],
    x: &Target,
    cap: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Closest>, Cancelled> {
    let [lo, hi] = range;
    if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
        return Ok(None);
    }
    let hi = hi.min(lo + TAU);
    // A closed form where the range holds where it comes nearest; else the search.
    let quick = match *x {
        Target::Point(p) => {
            let q = e.nearest(p);
            e.param_of(q)
                .and_then(|t| within(t, lo, hi))
                .map(|t| Closest {
                    distance: q.dist(p),
                    on_ellipse: q,
                    on_target: p,
                    parameter: t,
                    certified: true,
                    gap: 0.0,
                })
        }
        Target::Plane { point, normal } => {
            let c = to_plane(e, point, normal, lo);
            within(c.parameter, lo, hi).map(|t| Closest { parameter: t, ..c })
        }
        _ => None,
    };
    let found = match quick {
        Some(c) => c,
        None => search(e, lo, hi, x, cap, cancelled)?,
    };
    let finite = found.distance.is_finite()
        && found.on_ellipse.is_finite()
        && found.on_target.is_finite()
        && found.parameter.is_finite()
        && found.gap.is_finite();
    Ok(finite.then_some(found))
}

/// The closest points of ellipse `e` and an unbounded plane. The ellipse's signed height over
/// the plane is `h + (n·u)·cos t + (n·v)·sin t = h + R·cos(t − φ)`. It crosses the plane where
/// `|h| ≤ R`, at `cos(t − φ) = −h/R`, and otherwise comes nearest at `t = φ` or `φ + π`, at
/// `|h| − R`. An ellipse parallel to the plane (`R = 0`) is as near everywhere: at `t = lo`.
fn to_plane(e: &Ellipse, point: Vec3, normal: UnitVec3, lo: f64) -> Closest {
    let n = normal.vec();
    let h = (e.center - point).dot(n);
    let (nu, nv) = (e.u.dot(n), e.v.dot(n));
    let r = det::hypot(nu, nv);
    let (cos_t, sin_t) = if r == 0.0 {
        (lo.det_cos(), lo.det_sin())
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
        parameter: sin_t.det_atan2(cos_t),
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

/// The certified branch-and-bound over `t` in `[lo, hi]` (see the module notes).
fn search(
    e: &Ellipse,
    lo: f64,
    hi: f64,
    x: &Target,
    cap: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Closest, Cancelled> {
    if cancelled() {
        return Err(Cancelled);
    }
    let f = |t: f64| {
        let p = e.at(t);
        p.dist(x.nearest(p))
    };
    let tol = TOLERANCE * e.speed_bound(0.0, TAU);
    let start = ((START as f64 * (hi - lo) / TAU).ceil() as usize).clamp(1, START);
    let step = (hi - lo) / start as f64;
    // The best parameter, its distance and the width of the interval it was the middle of. The
    // range's ends are looked at too, where an end is nearest.
    let mut best = (lo, f(lo), step);
    let at_hi = f(hi);
    if at_hi < best.1 {
        best = (hi, at_hi, step);
    }
    let mut open = BinaryHeap::new();
    let visit = |a: f64, b: f64, best: &mut (f64, f64, f64), open: &mut BinaryHeap<Interval>| {
        let mid = 0.5 * (a + b);
        let d = f(mid);
        if d < best.1 {
            *best = (mid, d, b - a);
        }
        let lower = (d - e.speed_bound(a, b) * 0.5 * (b - a)).max(0.0);
        if lower < best.1 - tol {
            open.push(Interval {
                lower,
                lo: a,
                hi: b,
            });
        }
    };
    for i in 0..start {
        let a = lo + step * i as f64;
        let b = if i + 1 == start {
            hi
        } else {
            lo + step * (i + 1) as f64
        };
        visit(a, b, &mut best, &mut open);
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
        if splits % CANCEL_POLL == CANCEL_POLL - 1 && cancelled() {
            return Err(Cancelled);
        }
        open.pop();
        let mid = 0.5 * (top.lo + top.hi);
        visit(top.lo, mid, &mut best, &mut open);
        visit(mid, top.hi, &mut best, &mut open);
        splits += 1;
    };
    // The least lower bound still open: everything closed off lies above `best − tol`.
    let floor = open.peek().map_or(best.1, |i| i.lower);
    // Polish the best parameter within the interval it came from (kept in the range): this only
    // lowers the best distance, so the bound still holds and the gap only shrinks.
    let (t, _) = polish(
        &f,
        (best.0 - best.2).max(lo),
        (best.0 + best.2).min(hi),
        (best.0, best.1),
    );
    let on_ellipse = e.at(t);
    let on_target = x.nearest(on_ellipse);
    let distance = on_ellipse.dist(on_target);
    Ok(Closest {
        distance,
        on_ellipse,
        on_target,
        parameter: t,
        certified,
        gap: (distance - floor).max(0.0),
    })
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

    /// A point beside the major axis, inside, by however little, comes nearest beside where the
    /// point on the axis does: at (x a²/(a² − b²), b √(1 − x² a²/(a² − b²)²)), and as far, b √(1 −
    /// x²/(a² − b²)), but for the step beside the axis, as no distance changes by more than the
    /// way. The foot stays on the ellipse.
    #[test]
    fn a_point_a_rounding_beside_the_longer_axis() {
        let e = flat(30.0, 10.0);
        for x in [0.0f64, 1e-15, 5.0, 20.0, 26.0] {
            let want = 10.0 * (1.0 - x * x / 800.0).sqrt();
            let foot = x * 900.0 / 800.0;
            for y in [
                1e-4f64, 1e-7, 1e-9, 1e-12, 1e-14, 1e-15, 1e-16, 1e-20, 1e-300,
            ] {
                let c = closest(&e, &Target::Point(Vec3::new(x, -y, 0.0))).unwrap();
                assert!((c.distance - want).abs() <= y + 1e-12, "{x} {y}: {c:?}");
                let q = c.on_ellipse;
                assert!((q.x - foot).abs() < 10.0 * y + 1e-12, "{x} {y}: {c:?}");
                let on = q.x * q.x / 900.0 + q.y * q.y / 100.0;
                assert!((on - 1.0).abs() < 1e-14 && q.y < 0.0, "{x} {y}: {c:?}");
            }
        }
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
        let c = capped(&e, [0.0, TAU], &line, 10, &|| false)
            .unwrap()
            .unwrap();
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

    /// Over a quarter turn that leaves out Eberly's foot the nearest point is found on the range:
    /// a 5 by 3 ellipse over t in [π/2, π] against (9, 0). The whole ellipse comes nearest at
    /// (5, 0), t = 0, outside it; on the range the squared distance (5·cos t − 9)² + 9·sin² t
    /// grows from t = π/2 (its derivative there is 2·9·5 = 90 > 0, and it has no other critical
    /// point in the range), so the nearest is the end (0, 3), √90 away.
    #[test]
    fn a_range_that_leaves_out_the_foot_is_searched() {
        let e = flat(5.0, 3.0);
        let c = closest_over(
            &e,
            [FRAC_PI_2, PI],
            &Target::Point(Vec3::new(9.0, 0.0, 0.0)),
            &|| false,
        )
        .unwrap()
        .unwrap();
        assert!(c.certified, "{c:?}");
        assert!((c.distance - 90f64.sqrt()).abs() < 1e-9, "{c:?}");
        assert!((c.parameter - FRAC_PI_2).abs() < 1e-6, "{c:?}");
        // A range that holds the foot gives Eberly's answer as the whole ellipse does.
        let c = closest_over(
            &e,
            [-0.5, 0.5],
            &Target::Point(Vec3::new(9.0, 0.0, 0.0)),
            &|| false,
        )
        .unwrap()
        .unwrap();
        assert!(
            (c.distance - 4.0).abs() < 1e-12 && c.parameter.abs() < 1e-12,
            "{c:?}"
        );
    }

    /// An arc is measured as an arc. The ellipse (semi-axes 10 and 4, centred at (5, 0)) comes
    /// nearest a whole circle of radius 20 about the origin at (20, 0); the arc leaves out
    /// 0.05 rad either side of it, so its nearest point is an end, at (20·cos 0.05, ±20·sin 0.05),
    /// and the distance is that end's to the ellipse, by Eberly's method.
    #[test]
    fn an_arc_with_its_nearest_piece_left_out_is_measured_to_its_end() {
        let e = Ellipse {
            center: Vec3::new(5.0, 0.0, 0.0),
            ..flat(10.0, 4.0)
        };
        let up = UnitVec3::new(Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let half: f64 = 0.05;
        let arc = Target::Arc {
            center: Vec3::new(0.0, 0.0, 0.0),
            axis: up,
            start: Vec3::new(half.det_cos(), half.det_sin(), 0.0),
            radius: 20.0,
            angle: TAU - 2.0 * half,
        };
        let c = closest(&e, &arc).unwrap();
        let end = Vec3::new(20.0 * half.det_cos(), 20.0 * half.det_sin(), 0.0);
        let want = e.nearest(end).dist(end);
        assert!(c.certified, "{c:?}");
        assert!((c.distance - want).abs() < 1e-9, "{c:?} want {want}");
        assert!(c.distance > 5.0 + 1e-3, "{c:?}: not the whole circle's 5");
        assert!(
            c.on_target.dist(end) < 1e-6 || c.on_target.dist(Vec3::new(end.x, -end.y, 0.0)) < 1e-6,
            "{c:?}"
        );
        // The whole circle, as an arc of a full turn, is 5 away.
        let whole = Target::Arc {
            center: Vec3::new(0.0, 0.0, 0.0),
            axis: up,
            start: Vec3::new(1.0, 0.0, 0.0),
            radius: 20.0,
            angle: TAU,
        };
        assert!((closest(&e, &whole).unwrap().distance - 5.0).abs() < 1e-9);
    }

    /// The search asks its caller whether to stop: told to at once, it stops before it starts;
    /// told to after the first ask, it stops at the next.
    #[test]
    fn a_cancelled_search_stops() {
        let e = flat(10.0, 10.0);
        let up = UnitVec3::new(Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let ring = Target::Circle {
            center: Vec3::new(0.0, 0.0, 0.0),
            axis: up,
            radius: 20.0,
        };
        assert_eq!(
            closest_over(&e, [0.0, TAU], &ring, &|| true),
            Err(Cancelled)
        );
        let asks = std::cell::Cell::new(0);
        let later = || {
            asks.set(asks.get() + 1);
            asks.get() > 1
        };
        assert_eq!(closest_over(&e, [0.0, TAU], &ring, &later), Err(Cancelled));
        assert_eq!(asks.get(), 2, "stopped at the first ask inside the loop");
        // A closed form never asks.
        assert!(
            closest_over(
                &e,
                [0.0, TAU],
                &Target::Point(Vec3::new(30.0, 0.0, 0.0)),
                &|| true
            )
            .is_ok()
        );
    }
}
