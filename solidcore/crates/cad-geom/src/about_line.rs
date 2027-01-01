//! Directions read against a line in space: the part of one square to the line, how far one leans
//! along it, the turn about it from one to another, and which of a direction's two ways looks the
//! way another does. Lines and `line` arguments are unit vectors.

use cad_values::{Plane, Vec2, Vec3};

use crate::circle_points::arc_round;
use crate::det::DetMath;
use crate::profile::Seg2Geom;
use crate::vec_geom::Vec3Geom;

/// The way from the line through `origin` along `axis` to `p`, square to the line.
#[must_use]
pub fn off_line(p: Vec3, origin: Vec3, axis: Vec3) -> Vec3 {
    let v = p - origin;
    v - axis * v.dot(axis)
}

/// Whether two lines, each a point and a unit direction, are one: their directions within `lean`
/// (the sine of the angle between them, either way round) and the one's point within `off` of the
/// other.
#[must_use]
pub fn same_line(a: (Vec3, Vec3), b: (Vec3, Vec3), lean: f64, off: f64) -> bool {
    a.1.cross(b.1).len() < lean && off_line(a.0, b.0, b.1).len() < off
}

/// `line`, a point and a unit direction, told as `given` is, a point and a direction of any
/// length: its place nearest that point, and its direction the way that one runs. `None` where
/// they are not one line ([`same_line`]) or the direction has no length.
#[must_use]
pub fn told_as(
    line: (Vec3, Vec3),
    given: (Vec3, Vec3),
    lean: f64,
    off: f64,
) -> Option<(Vec3, Vec3)> {
    let (on, way) = (given.0, given.1.normalized()?);
    same_line(line, (on, way), lean, off)
        .then(|| (on - off_line(on, line.0, line.1), turned_to(line.1, way)))
}

/// The half plane from the line through `origin` along `axis` out through `at`: x along the line,
/// y away from it. `None` where `at` lies on the line.
#[must_use]
pub fn half_plane(at: Vec3, origin: Vec3, axis: Vec3) -> Option<Plane> {
    let y = off_line(at, origin, axis).normalized()?;
    Some(Plane { origin, x: axis, y })
}

/// Beside `at`, a place on a bar (a point and the direction of its axis, its radius) that lies on the plane through `on` with the
/// unit normal `up`: the place on the plane under the axis, and the one `past` beyond the bar's side, on the side of it that `on`
/// lies on. `None` where `on` lies right under the axis.
#[must_use]
pub fn beside_bar(
    at: Vec3,
    bar: (Vec3, Vec3, f64),
    (on, up): (Vec3, Vec3),
    past: f64,
) -> Option<[Vec3; 2]> {
    let (origin, axis, radius) = bar;
    let centre = at - off_line(at, origin, axis);
    let under = centre - up * (centre - on).dot(up);
    let out = off_line(on, under, axis).normalized()?;
    Some([under, under + out * (radius + past)])
}

/// The place `along` from `origin` on the line that runs along `axis`.
#[must_use]
pub fn place(origin: Vec3, axis: Vec3, along: f64) -> Vec3 {
    origin + axis * along
}

/// Where something `length` long along `axis` starts that has its middle at `middle`.
#[must_use]
pub fn start_of(middle: Vec3, axis: Vec3, length: f64) -> Vec3 {
    place(middle, axis, -length / 2.0)
}

/// The round slab about the line through `origin` along `axis`, between the two places `span`
/// along it, that holds everything there within `reach` of the line with room to spare: where it
/// starts, its radius and its length.
#[must_use]
pub fn slab(origin: Vec3, axis: Vec3, span: [f64; 2], reach: f64) -> (Vec3, f64, f64) {
    let [from, to] = span;
    (place(origin, axis, from), 1.5 * reach + 1.0, to - from)
}

/// How far `v` reaches along `line`.
#[must_use]
pub fn lean(v: Vec3, line: Vec3) -> f64 {
    v.dot(line)
}

/// How steeply `v` runs along `line`: the cosine of the angle between them. `None` for no length.
#[must_use]
pub fn slope(v: Vec3, line: Vec3) -> Option<f64> {
    Some(v.normalized()?.dot(line))
}

/// The sine of the angle between the unit vectors `v` and `line`.
#[must_use]
pub fn square_share(v: Vec3, line: Vec3) -> f64 {
    (1.0 - v.dot(line) * v.dot(line)).max(0.0).sqrt()
}

/// The unit vector of `v` less `share` of its part along `line` (1: square to the line).
#[must_use]
pub fn less_along(v: Vec3, line: Vec3, share: f64) -> Option<Vec3> {
    (v - line * (v.dot(line) * share)).normalized()
}

/// `v`, or its opposite where `v` points against `way`.
#[must_use]
pub fn turned_to(v: Vec3, way: Vec3) -> Vec3 {
    if v.dot(way) < 0.0 { -v } else { v }
}

/// Where `p`, a place on something round about the line through the two points `was`, lies once that line is `now`, a point
/// and its unit direction, and the first point that one: as far out from it, along it and round it, the line turned the
/// short way (either of its ways is one line, so by 90 degrees at most). `None` where the two points are one.
#[must_use]
pub fn carried_round(p: Vec3, was: [Vec3; 2], now: (Vec3, Vec3)) -> Option<Vec3> {
    let axis = (was[1] - was[0]).normalized()?;
    let (v, line) = (p - was[0], turned_to(now.1, axis));
    // (Rodrigues: `across` is the turn's axis times its sine, `flat` its cosine, never below 0)
    let (across, flat) = (axis.cross(line), axis.dot(line));
    Some(now.0 + v * flat + across.cross(v) + across * (across.dot(v) / (1.0 + flat)))
}

/// Of `places`, where the two ends of what `p` was on would put it now, the first; as far along `line` as `p` where that is
/// between them: what it is on was made longer or shorter there, not moved.
#[must_use]
pub fn between_along(p: Vec3, places: [Vec3; 2], line: Vec3) -> Vec3 {
    let [first, last] = places.map(|q| (q - p).dot(line));
    if first.min(last) <= 1e-9 && first.max(last) >= -1e-9 {
        places[0] - line * first
    } else {
        places[0]
    }
}

/// The unit normal of the plane of `a` and `b`, of its two ways the one `way` looks.
#[must_use]
pub fn normal_towards(a: Vec3, b: Vec3, way: Vec3) -> Option<Vec3> {
    Some(turned_to(a.cross(b).normalized()?, way))
}

/// The point `by` from `from` towards `to`.
#[must_use]
pub fn stepped(from: Vec3, to: Vec3, by: f64) -> Option<Vec3> {
    Some(from + (to - from).normalized()? * by)
}

/// The unit way along the straight edge between `ends` from the one within `near` of `at`.
#[must_use]
pub fn leaving(ends: [Vec3; 2], at: Vec3, near: f64) -> Option<Vec3> {
    let [p, q] = ends;
    if (p - at).len() <= near {
        (q - p).normalized()
    } else if (q - at).len() <= near {
        (p - q).normalized()
    } else {
        None
    }
}

/// How the line from `a` to `b` passes `from`: the unit way from `from` to the point of it
/// nearest, square to it, and how far that is.
#[must_use]
pub fn passing(a: Vec3, b: Vec3, from: Vec3) -> Option<(Vec3, f64)> {
    let c = (b - a).normalized()?;
    let v = (a + b) * 0.5 - from;
    let rise = v - c * v.dot(c);
    Some((rise.normalized()?, rise.len()))
}

/// Points along the arc from `a` to `b` that bulges against `out` (what of it is square to the line
/// between the two): `steps` even pieces of it. Square to that line from `corner` it lies `reach` from
/// it, or as far as the corner itself where that is farther. `None` for two ends in one place, an
/// `out` along their line, and a `reach` that is no length.
#[must_use]
pub fn arc_under(
    a: Vec3,
    b: Vec3,
    corner: Vec3,
    out: Vec3,
    reach: f64,
    steps: usize,
) -> Option<Vec<Vec3>> {
    let along = (b - a).normalized()?;
    let (long, out) = ((b - a).len(), less_along(out, along, 1.0)?);
    // (a corner that stands beside the line, past an end of it, is taken at that end's tenth)
    let foot = (corner - a).dot(along).clamp(0.1 * long, 0.9 * long);
    let arc = arc_round(
        Vec2::ZERO,
        Vec2::new(long, 0.0),
        Vec2::new(foot, -1.0),
        reach.max((a - corner).dot(out)),
    )?;
    let at = |k: usize| {
        let p = arc.point_at(k as f64 / steps as f64);
        a + along * p.x + out * p.y
    };
    let inner = (1..steps).map(at);
    Some(std::iter::once(a).chain(inner).chain([b]).collect())
}

/// A turn about a line, from one direction square to it to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swing {
    from: Vec3,
    side: Vec3,
    /// How far it turns (radians, positive counter-clockwise about the line, at most half a turn).
    pub angle: f64,
}

impl Swing {
    /// The turn about `line` that carries `a` to `b`, each taken square to the line. `None` where
    /// one of them runs along it.
    #[must_use]
    pub fn between(line: Vec3, a: Vec3, b: Vec3) -> Option<Swing> {
        let (from, to) = (less_along(a, line, 1.0)?, less_along(b, line, 1.0)?);
        let side = line.cross(from);
        Some(Swing {
            from,
            side,
            angle: to.dot(side).det_atan2(to.dot(from)),
        })
    }

    /// The unit direction `angle` round from the first.
    #[must_use]
    pub fn at(&self, angle: f64) -> Vec3 {
        self.from * angle.det_cos() + self.side * angle.det_sin()
    }

    /// The unit direction the turn runs in at `angle`: [`Swing::at`] a quarter turn on.
    #[must_use]
    pub fn ahead(&self, angle: f64) -> Vec3 {
        self.side * angle.det_cos() - self.from * angle.det_sin()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-12
    }

    /// On the line through (1, 2, 3) along Y: 4 along it is (1, 6, 3); 5 long about that it starts
    /// at 3.5; the slab from 4 to 6 along it starts there, is 2 long and holds a reach of 10.
    #[test]
    fn places_along_a_line_and_the_slab_about_it() {
        let origin = Vec3::new(1.0, 2.0, 3.0);
        let at = place(origin, Vec3::Y, 4.0);
        assert!(near(at, Vec3::new(1.0, 6.0, 3.0)));
        assert!(near(start_of(at, Vec3::Y, 5.0), Vec3::new(1.0, 3.5, 3.0)));
        let (start, radius, length) = slab(origin, Vec3::Y, [4.0, 6.0], 10.0);
        assert!(near(start, at) && radius > 10.0 && length == 2.0);
    }

    #[test]
    fn a_swing_carries_one_direction_to_the_other() {
        let line = Vec3::new(0.0, 0.0, 1.0);
        let (a, b) = (Vec3::new(2.0, 0.0, 5.0), Vec3::new(0.0, 3.0, -1.0));
        for (a, b, quarter) in [(a, b, 1.0), (b, a, -1.0)] {
            let turn = Swing::between(line, a, b).unwrap();
            assert!((turn.angle - quarter * std::f64::consts::FRAC_PI_2).abs() < 1e-12);
            assert!(near(turn.at(0.0), less_along(a, line, 1.0).unwrap()));
            assert!(near(turn.at(turn.angle), less_along(b, line, 1.0).unwrap()));
            assert!(near(turn.ahead(0.7), line.cross(turn.at(0.7))));
        }
        assert!(Swing::between(line, line, b).is_none(), "along the line");
    }

    /// The line along Z through (3, 4, 0), told by a point 1e-6 beside it at Z = 5 and twice a
    /// direction down: its own place there, running down. Leaning 1e-3 or 0.1 off it is another line.
    #[test]
    fn a_line_is_told_as_the_one_given_and_carries_a_half_plane() {
        let (on, up) = (Vec3::new(3.0, 4.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let told = |at: Vec3, way: Vec3| told_as((on, up), (at, way), 1e-6, 1e-4);
        let (at, way) = told(Vec3::new(3.0, 4.0 + 1e-6, 5.0), up * -2.0).unwrap();
        assert!(near(at, Vec3::new(3.0, 4.0, 5.0)) && near(way, -up));
        assert!(told(on, Vec3::new(1e-3, 0.0, 1.0)).is_none());
        assert!(told(Vec3::new(3.1, 4.0, 0.0), up).is_none());
        assert!(told(on, Vec3::new(0.0, 0.0, 0.0)).is_none());

        let half = half_plane(Vec3::new(3.0, 9.0, 7.0), on, up).unwrap();
        assert!(
            near(half.origin, on) && near(half.x, up) && near(half.y, Vec3::new(0.0, 1.0, 0.0))
        );
        assert!(
            half_plane(Vec3::new(3.0, 4.0, 7.0), on, up).is_none(),
            "on the line"
        );
    }

    /// Toes 4 out from a square corner and the arc 4 from the line between them: its farthest point is
    /// (1 + 3) / √2 past that line's middle (2, 2), as `circle_points` has it. Asked no deeper than the
    /// corner, which stands 2√2 off the line, it runs through the corner.
    #[test]
    fn an_arc_under_a_corner_is_no_shallower_than_it() {
        let (p, q) = (Vec3::new(0.0, 4.0, 7.0), Vec3::new(4.0, 0.0, 7.0));
        let out = Vec3::new(3.0, 1.0, 0.0);
        let deepest = 2.0 - 8.0_f64.sqrt();
        for (reach, middle) in [(4.0, deepest), (1.0, 0.0)] {
            let arc = arc_under(p, q, Vec3::new(0.0, 0.0, 7.0), out, reach, 2).unwrap();
            assert_eq!((arc.len(), arc[0], arc[2]), (3, p, q));
            assert!(near(arc[1], Vec3::new(middle, middle, 7.0)), "{arc:?}");
        }
        assert!(arc_under(p, p, Vec3::ZERO, out, 4.0, 2).is_none());
    }

    #[test]
    fn a_place_on_a_post_goes_with_it() {
        let v = Vec3::new;
        let (up, p) = (v(0.0, 0.0, 1.0), v(30.0, 0.0, 5.0));
        let to = |at: Vec3, line: Vec3| carried_round(p, [Vec3::ZERO, up], (at, line)).unwrap();
        assert!(near(to(v(500.0, 0.0, 0.0), up), v(530.0, 0.0, 5.0)));
        // its line read the other way
        assert!(near(to(v(500.0, 0.0, 0.0), -up), v(530.0, 0.0, 5.0)));
        // tipped from z to x, about y: x goes to -z
        assert!(near(to(Vec3::ZERO, v(1.0, 0.0, 0.0)), v(5.0, 0.0, -30.0)));
        // 300 along a pipe of 1000 along x: 200 longer at its start it stays; drawn 400 on it goes along
        let q = v(300.0, 0.0, 30.0);
        let x = v(1.0, 0.0, 0.0);
        let along = |a: f64, b: f64| between_along(q, [v(a, 0.0, 30.0), v(b, 0.0, 30.0)], x);
        assert!(near(along(100.0, 300.0), q));
        assert!(near(along(700.0, 700.0), v(700.0, 0.0, 30.0)));
    }

    /// A bar of radius 10 along x on the plane z 2, its axis at y 5, z 12; asked 7 along it, from the plane at y 1 and at y 9.
    #[test]
    fn the_places_beside_a_bar_that_lies_on_a_plane() {
        let v = Vec3::new;
        let bar = (v(0.0, 5.0, 12.0), v(1.0, 0.0, 0.0), 10.0);
        let of = |y: f64| {
            let plane = (v(-3.0, y, 2.0), v(0.0, 0.0, 1.0));
            beside_bar(v(7.0, 15.0, 12.0), bar, plane, 0.5)
        };
        let [under, past] = of(9.0).unwrap();
        assert!(near(under, v(7.0, 5.0, 2.0)) && near(past, v(7.0, 15.5, 2.0)));
        assert!(near(of(1.0).unwrap()[1], v(7.0, -5.5, 2.0)));
        assert!(of(5.0).is_none());
    }

    #[test]
    fn directions_are_read_against_a_line() {
        let (o, z) = (Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        assert!(near(
            off_line(Vec3::new(4.0, 1.0, 9.0), o, z),
            Vec3::new(3.0, 0.0, 0.0)
        ));
        assert!(same_line((o + z * 5.0, -z), (o, z), 1e-9, 1e-9));
        assert!(!same_line((Vec3::ZERO, z), (o, z), 1e-9, 1e-3), "beside it");
        assert!((square_share(Vec3::new(0.6, 0.0, 0.8), z) - 0.6).abs() < 1e-12);
        assert!((slope(Vec3::new(3.0, 0.0, -4.0), z).unwrap() + 0.8).abs() < 1e-12);
        let (p, q) = (Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0));
        let (way, far) = passing(p, q, Vec3::ZERO).unwrap();
        assert!((far - 8.0_f64.sqrt()).abs() < 1e-12 && way.x > 0.0 && way.y > 0.0);
        assert!(near(
            leaving([p, q], q, 1e-9).unwrap(),
            (p - q).normalized().unwrap()
        ));
        assert!(leaving([p, q], Vec3::ZERO, 1e-9).is_none());
        assert!(near(normal_towards(p, q, -z).unwrap(), -z));
        assert!(near(
            stepped(p, Vec3::ZERO, 1.0).unwrap(),
            Vec3::new(3.0, 0.0, 0.0)
        ));
    }
}
