//! (not upstream) The feet of a straight line on a round wall it passes close beside the axis of, as
//! one curve proved to hold them ([`Beside::feet`]).
//!
//! The drop of a curve ([`Surface::drop_and_trim_curve`]) goes by steps along the curve. It measures
//! how far a step is off at the curve, and takes no step where the curve runs within 3 degrees of the
//! wall's normal. Beside the axis of a cylinder or a cone, a ball's middle or the middle of a ring's
//! tube neither holds: `d` from it, what is off by `e` at the line is off by `e R / d` on the wall,
//! and most of the line runs along the normal. So such a line is told from its place alone
//! ([`Beside::of`]) and its feet are given by the closed form of the foot on these walls.
//!
//! **The case.** The line comes nearer the axis (or middle) than a [`NEAR`]th of the wall's radius at
//! the foot, where a drop held to its tolerance is [`NEAR`] tolerances off on the wall, and nowhere as
//! near as the `through` asked for, where the feet jump to the other side. Both are decided on
//! enclosures of the distance over stretches of the line. Of a straight line the feet never stand
//! still: their way is zero only where the line is the wall's normal, and that goes through the axis.
//!
//! **The curve.** Cubics from foot to foot, each with the feet's direction at its ends, run by their
//! length. With `H` such a cubic over `s` in `[0, 1]`, `F` the closed form of the foot, `L` the line and
//! `t(s)` the cubic with the ends and the speeds of the line's parameter, the gap
//! `D(s) = F(L(t(s))) - H(s)` over a stretch `I` lies in `D(m) + D'(I) (I - m)`, `m` its middle, in
//! outward rounded intervals. A cubic is taken where every stretch of it is so proved within the
//! tolerance, and made again as two where it is not. `t` runs on from end to end, so every foot is
//! within the tolerance of its point of the curve, and every point of the curve of its foot.
//!
//! **The curve as made.** [`through`] keeps one curve of these cubics: its knots are the sum of their
//! lengths, each inner control value is worked out from a knot span, and a joint is left out, being
//! then the mean of its two neighbours weighted by the spans beside it. So each control value of a
//! span of it is off the proved cubic's by the rounding of a few sums, no more than [`made_off`], and
//! the span by no more than that, a mean of them. The proof is held to the tolerance less that.

use crate::blend::fillet_section::form::{
    hermite_knots_held, hermite_points_sided, without_double,
};
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::interval_vector::{dot, norm, square};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::{gamma, CPoint};
use crate::surface::surface::{Surface, SurfaceKind};

type I3 = [Ivl; 3];

/// How many times nearer the axis than the wall's radius a line is beside it.
const NEAR: f64 = 10.0;
/// The most stretches of the line its distance is looked at over.
const MOST_LOOKS: usize = 8192;
/// The most stretches one cubic is proved over.
const MOST_STRETCHES: usize = 512;
/// The most cubics looked at.
const MOST_CUBICS: usize = 16384;

/// The name errors carry.
const OP: &str = "line_beside_axis";

/// A round wall, by its definition.
enum Wall {
    /// A cone or a cylinder: its radius at the origin and how much it grows along the axis.
    Cone { radius: f64, slope: f64 },
    /// A ball: its radius.
    Ball { radius: f64 },
    /// A ring: the radius of its tube's middle and the tube's.
    Ring { middle: f64, tube: f64 },
}

/// A straight line that passes close beside the axis of a round wall.
pub struct Beside {
    wall: Wall,
    origin: Point3,
    axis: Vec3,
    /// The line's start and the way to its end.
    start: Point3,
    way: Vec3,
}

/// A point of the line and what the wall's closed form makes of it, enclosed.
struct Under {
    foot: I3,
    /// The foot's derivative along the line.
    moves: I3,
    /// How far the point is from the axis, or the nearest of the axis and the tube's middle.
    off: Ivl,
    /// That, over the radius there.
    share: Ivl,
}

/// A foot the curve goes through: the line's parameter there, the foot, the direction of the feet's
/// way and how fast they run over the line's parameter.
#[derive(Clone, Copy)]
struct Station {
    t: f64,
    at: Point3,
    way: Vec3,
    speed: f64,
}

fn lift(v: Vec3) -> I3 {
    [v.x, v.y, v.z].map(Ivl::from)
}

fn plus(a: I3, b: I3) -> I3 {
    let ([a, b, c], [x, y, z]) = (a, b);
    [a + x, b + y, c + z]
}

fn minus(a: I3, b: I3) -> I3 {
    let ([a, b, c], [x, y, z]) = (a, b);
    [a - x, b - y, c - z]
}

fn times(a: I3, s: Ivl) -> I3 {
    a.map(|x| x * s)
}

fn middle(a: I3) -> Point3 {
    let [x, y, z] = a.map(|x| 0.5 * (x.lo + x.hi));
    Point3::new(x, y, z)
}

/// The length of `v`, the unit direction it has and how the two change where `v` moves by `moves`;
/// `None` where `v` is not proved longer than nothing.
fn polar(v: I3, moves: I3) -> Option<(Ivl, I3, Ivl, I3)> {
    let long = norm(v);
    if !(long.is_finite() && long.lo > 0.0) {
        return None;
    }
    let unit = v.map(|x| x / long);
    let grows = dot(unit, moves);
    let turns = minus(moves, times(unit, grows)).map(|x| x / long);
    Some((long, unit, grows, turns))
}

/// The cubic with the control values `c` over `s` in `[0, 1]`, and its derivative.
fn cubic(c: [Ivl; 4], s: Ivl) -> (Ivl, Ivl) {
    let [a, b, c, d] = c;
    let (r, three) = (Ivl::from(1.0) - s, Ivl::from(3.0));
    (
        r * r * r * a + three * r * r * s * b + three * r * s * s * c + s * s * s * d,
        three * (r * r * (b - a) + Ivl::from(2.0) * r * s * (c - b) + s * s * (d - c)),
    )
}

impl Beside {
    /// `curve` and `surface` as such a line and wall: a straight line that comes nearer the axis of a
    /// cylinder or a cone, a ball's middle or a ring's axis or its tube's middle than a [`NEAR`]th of
    /// the radius there, and is proved nowhere as near as `through`. `None` for any other.
    ///
    /// # Errors
    ///
    /// Those of the line's evaluation and the kernel's cancellation.
    pub fn of(k: &Kernel, surface: &Surface, curve: &Curve, through: f64) -> Result<Option<Self>> {
        if !matches!(curve.kind(), CurveKind::Line(_)) {
            return Ok(None);
        }
        let (wall, placed) = match surface.kind() {
            SurfaceKind::Cone(cone) => (
                Wall::Cone {
                    radius: cone.base_radius(),
                    slope: cone.tan_semi_angle(),
                },
                cone.rev().position(),
            ),
            SurfaceKind::Sphere(ball) => (
                Wall::Ball {
                    radius: ball.radius(),
                },
                ball.base().position(),
            ),
            SurfaceKind::Torus(ring) => (
                Wall::Ring {
                    middle: ring.major_radius(),
                    tube: ring.minor_radius(),
                },
                ring.base().position(),
            ),
            _ => return Ok(None),
        };
        let over = curve.natural_interval();
        let start = curve.evaluate_point(k, over.min())?;
        let beside = Self {
            wall,
            origin: placed.origin(),
            axis: placed.z_axis(),
            start,
            way: curve.evaluate_point(k, over.max())? - start,
        };
        Ok(beside.near(k, through)?.then_some(beside))
    }

    /// Whether the line comes near enough the axis and is proved to stay off it ([`Self::of`]).
    fn near(&self, k: &Kernel, through: f64) -> Result<bool> {
        let mut near = false;
        let mut left = vec![(0.0, 1.0)];
        for _ in 0..MOST_LOOKS {
            let Some((a, b)) = left.pop() else {
                return Ok(near);
            };
            k.check_cancelled(OP)?;
            let m = 0.5 * (a + b);
            let all = self.under(Ivl::new(a, b));
            if all
                .as_ref()
                .is_some_and(|u| u.off.lo > through && u.share.lo >= 1.0 / NEAR)
            {
                continue;
            }
            // (on the axis, or past a cone's tip)
            let Some(one) = self.under(Ivl::from(m)) else {
                return Ok(false);
            };
            if one.off.lo <= through {
                return Ok(false);
            }
            near |= one.share.hi < 1.0 / NEAR;
            if near && all.is_some_and(|u| u.off.lo > through) {
                continue;
            }
            if !(a < m && m < b) {
                return Ok(false);
            }
            left.extend([(a, m), (m, b)]);
        }
        Ok(false)
    }

    /// The foot under the points of the line over `t`; `None` where the closed form has none: on the
    /// axis or the tube's middle, or past a cone's tip.
    fn under(&self, t: Ivl) -> Option<Under> {
        let (axis, moves, origin) = (lift(self.axis), lift(self.way), lift(self.origin));
        let from = plus(minus(lift(self.start), origin), times(moves, t));
        if let Wall::Ball { radius } = self.wall {
            let radius = Ivl::from(radius);
            let (off, out, _, turns) = polar(from, moves)?;
            return Some(Under {
                foot: plus(origin, times(out, radius)),
                moves: times(turns, radius),
                off,
                share: off / radius,
            });
        }
        let (up, rises) = (dot(from, axis), dot(moves, axis));
        let (off, out, grows, turns) = polar(
            minus(from, times(axis, up)),
            minus(moves, times(axis, rises)),
        )?;
        match self.wall {
            Wall::Cone { radius, slope } => {
                let (radius, slope) = (Ivl::from(radius), Ivl::from(slope));
                let long = Ivl::from(1.0) + square(slope);
                let height = ((off - radius) * slope + up) / long;
                let climbs = (grows * slope + rises) / long;
                let wide = radius + height * slope;
                (wide.lo > 0.0).then(|| Under {
                    foot: plus(origin, plus(times(out, wide), times(axis, height))),
                    moves: plus(
                        plus(times(turns, wide), times(out, climbs * slope)),
                        times(axis, climbs),
                    ),
                    off,
                    share: off / wide,
                })
            }
            Wall::Ring { middle, tube } => {
                let (wide, tube) = (Ivl::from(middle), Ivl::from(tube));
                let (centre, runs) = (times(out, wide), times(turns, wide));
                let (away, square_out, _, tips) = polar(minus(from, centre), minus(moves, runs))?;
                // (the foot is as far from the axis as the tube's middle less the tube, at least)
                let (one, other) = (off / (wide + tube), away / tube);
                let least = |a: Ivl, b: Ivl| Ivl::new(a.lo.min(b.lo), a.hi.min(b.hi));
                Some(Under {
                    foot: plus(origin, plus(centre, times(square_out, tube))),
                    moves: plus(runs, times(tips, tube)),
                    off: least(off, away),
                    share: least(one, other),
                })
            }
            Wall::Ball { .. } => None,
        }
    }

    /// The foot under the line at `t`.
    fn station(&self, t: f64) -> Option<Station> {
        let under = self.under(Ivl::from(t))?;
        let moves = middle(under.moves);
        Some(Station {
            t,
            at: middle(under.foot),
            way: moves.unitize().ok()?,
            speed: moves.length(),
        })
    }

    /// The feet of the line from end to end as one curve, every foot proved within `tolerance` of its
    /// point of the curve (module docs). `None` where the proof is not made within a fixed number of
    /// cubics, as at a tolerance below the rounding of the feet.
    ///
    /// # Errors
    ///
    /// The kernel's cancellation; those of making the curve.
    pub fn feet(&self, k: &Kernel, tolerance: f64) -> Result<Option<Curve>> {
        let (Some(first), Some(last)) = (self.station(0.0), self.station(1.0)) else {
            return Ok(None);
        };
        let (mut at, mut points, mut ways) = (vec![0.0], vec![first.at], vec![first.way]);
        let mut along = 0.0;
        let mut left = vec![(first, last)];
        for _ in 0..MOST_CUBICS {
            let Some((one, other)) = left.pop() else {
                return through(&at, &points, &ways).map(Some);
            };
            let t = 0.5 * (one.t + other.t);
            let Some(halfway) = self.station(t).filter(|_| one.t < t && t < other.t) else {
                return Ok(None);
            };
            let (near, far) = (
                (halfway.at - one.at).length(),
                (other.at - halfway.at).length(),
            );
            let straight = (other.at - one.at).length();
            // (the arc through the three, to the fourth order)
            let length = near + far + (near + far - straight) / 3.0;
            let within = Ivl::from(tolerance) - Ivl::from(made_off(&one, &other, along + length));
            if self.proved(k, &one, &other, length, within.lo)? {
                along += length;
                at.push(along);
                points.push(other.at);
                ways.push(other.way);
            } else {
                left.extend([(halfway, other), (one, halfway)]);
            }
        }
        Ok(None)
    }

    /// Whether the cubic between two feet, `length` long with their ways at its ends, is proved within
    /// `tolerance` of the feet between them (module docs).
    fn proved(
        &self,
        k: &Kernel,
        one: &Station,
        other: &Station,
        length: f64,
        tolerance: f64,
    ) -> Result<bool> {
        let part = length / 3.0;
        let (a, d) = (one.at, other.at);
        let held = [a, a + one.way * part, d - other.way * part, d].map(lift);
        // (from the first foot on: a sum of whole parameters would be enclosed as wide as they are)
        let on = other.t - one.t;
        let t = [0.0, part / one.speed, on - part / other.speed, on].map(Ivl::from);
        let gap = |s: Ivl| -> Option<(I3, I3)> {
            let (at, runs) = cubic(t, s);
            let under = self.under(Ivl::from(one.t) + at)?;
            let [p, q, r, e] = held;
            let of = |i: fn(I3) -> Ivl| cubic([i(p), i(q), i(r), i(e)], s);
            let (x, y, z) = (of(|[x, _, _]| x), of(|[_, y, _]| y), of(|[_, _, z]| z));
            Some((
                minus(under.foot, [x.0, y.0, z.0]),
                minus(times(under.moves, runs), [x.1, y.1, z.1]),
            ))
        };
        let mut left = vec![(0.0, 1.0)];
        for _ in 0..MOST_STRETCHES {
            let Some((a, b)) = left.pop() else {
                return Ok(true);
            };
            k.check_cancelled(OP)?;
            let m = 0.5 * (a + b);
            // (off there, or not proved even there: no shorter stretch will do)
            let Some((here, _)) = gap(Ivl::from(m)).filter(|(d, _)| norm(*d).hi <= tolerance)
            else {
                return Ok(false);
            };
            let all = Ivl::new(a, b);
            let within = gap(all).is_some_and(|(_, slope)| {
                norm(plus(here, times(slope, all - Ivl::from(m)))).hi <= tolerance
            });
            if !within {
                left.extend([(a, m), (m, b)]);
            }
        }
        Ok(false)
    }
}

/// How far a span of the curve [`through`] makes is off the cubic between the two feet it was proved
/// as, at the most, where the curve is `along` long up to its end (module docs): by the rounding of
/// the knots and of the control values, each of a few sums of numbers no larger than these.
fn made_off(one: &Station, other: &Station, along: f64) -> f64 {
    let size = |p: Point3| p.x.abs() + p.y.abs() + p.z.abs();
    gamma(32) * (size(one.at) + size(other.at) + along)
}

/// The cubics from point to point, `ways` their unit directions there and `at` how far along each
/// point is, as one curve.
fn through(at: &[f64], points: &[Point3], ways: &[Vec3]) -> Result<Curve> {
    let smooth = vec![true; points.len()];
    let rows = hermite_points_sided(at, points, ways, ways);
    let rows: Vec<CPoint> = without_double(&rows, 1, &smooth)
        .into_iter()
        .map(CPoint::from_point)
        .collect();
    let (knots, held) = hermite_knots_held(at, &smooth);
    let knots: Vec<f64> = knots
        .iter()
        .zip(held)
        .flat_map(|(&knot, held)| std::iter::repeat_n(knot, held))
        .collect();
    let (n, m) = (rows.len().saturating_sub(1), knots.len().saturating_sub(1));
    Ok(Curve::from(BSplineCurve::from_data(
        3, n, m, 3, &rows, &knots,
    )?))
}
