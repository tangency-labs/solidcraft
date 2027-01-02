//! Directions read against a line in space: the part of one square to the line, how far one leans
//! along it, the turn about it from one to another, and which of a direction's two ways looks the
//! way another does. Lines and `line` arguments are unit vectors.

use std::f64::consts::TAU;

use cad_values::{Vec2, Vec3};

use crate::circle_points::arc_round;
use crate::det::DetMath;
use crate::profile::Seg2Geom;
use crate::vec_geom::Vec3Geom;

/// The way from the line `about` (a point and its direction) to the segment `ends`, where that runs along it within `off`.
#[must_use]
pub fn beside_line([a, b]: [Vec3; 2], about: (Vec3, Vec3), off: f64) -> Option<Vec3> {
    let way = off_line(a, about.0, about.1);
    ((off_line(b, about.0, about.1) - way).len() <= off).then_some(way)
}

/// How far a round wall about `line` reaches behind and ahead of the direction `from`, which looks at it (radians, ahead
/// counter-clockwise): the wall spans `span` between its two straight edges, which lie the ways `sides` from the line.
/// `None` where they are no such two edges.
#[must_use]
pub fn reach_round(line: Vec3, from: Vec3, sides: &[Vec3], span: f64) -> Option<[f64; 2]> {
    let turn = |side: &Vec3| Some(Swing::between(line, from, *side)?.angle.rem_euclid(TAU));
    let mut at = sides.iter().map(turn).collect::<Option<Vec<f64>>>()?;
    at.sort_by(f64::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let [a, b] = at[..] else { return None };
    let off = |way: &[f64; 2]| (way[0] + way[1] - span).abs();
    [[TAU - b, a], [TAU - a, b]]
        .into_iter()
        .min_by(|p, q| off(p).total_cmp(&off(q)))
        .filter(|way| off(way) < 1e-3)
}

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

/// How far off the line `about` (a point and its unit direction) what lies in a plane along it reaches at most and at least: the
/// plane, `off` the line, goes through `on` with the unit normal `up`, and `reach` tells how far what lies in it reaches along a unit
/// direction, measured from the origin. The least is taken for a thing with no opening in it, so it is never more than it should be.
#[must_use]
pub fn radii_in_plane(
    about: (Vec3, Vec3),
    (on, up): (Vec3, Vec3),
    reach: impl Fn(Vec3) -> f64,
) -> [f64; 2] {
    let (at, way) = about;
    let (off, aside) = ((on - at).dot(up), up.cross(way));
    let [far, back] = [aside, aside * -1.0].map(|way| reach(way) - at.dot(way));
    let (most, least) = (far.max(back), (-far).max(-back).max(0.0));
    [most, least].map(|by| (off * off + by * by).sqrt())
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
    let depth = (a - corner).dot(out);
    // (over a corner nearer an end than that, the arc through it where that one bulges further: how far
    // its centre lies below the line, twice over)
    let bulge = |foot: f64, deep: f64| deep - foot * (long - foot) / deep;
    let own = (corner - a).dot(along);
    let mut arc = (foot, reach.max(depth));
    if depth > 0.0 && own > 0.0 && own < long && bulge(own, depth) > bulge(arc.0, arc.1) {
        arc = (own, depth);
    }
    let (foot, deep) = arc;
    let arc = arc_round(
        Vec2::ZERO,
        Vec2::new(long, 0.0),
        Vec2::new(foot, -1.0),
        deep,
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

    /// A square from 3 to 7 aside of the Z axis, in the plane y = 4: from 5 to the root of 65 off it. One across the plane's middle comes as
    /// near as the plane, and the line moved with it reads the same.
    #[test]
    fn what_lies_in_a_plane_along_a_line_is_as_far_off_as_its_ends() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        for (lo, hi, want) in [
            (3.0, 7.0, [65.0_f64.sqrt(), 5.0]),
            (-7.0, -3.0, [65.0_f64.sqrt(), 5.0]),
            (-1.0, 2.0, [20.0_f64.sqrt(), 4.0]),
        ] {
            for at in [Vec3::ZERO, Vec3::new(10.0, -20.0, 5.0)] {
                let corners = [lo, hi].map(|x| at + Vec3::new(x, 4.0, 1.0));
                let reach = |way: Vec3| {
                    corners
                        .iter()
                        .map(|c| c.dot(way))
                        .fold(f64::NEG_INFINITY, f64::max)
                };
                let got = radii_in_plane((at, z), (corners[0], Vec3::new(0.0, 1.0, 0.0)), reach);
                assert!(
                    got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9),
                    "{lo} to {hi}: {got:?}"
                );
            }
        }
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-12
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
        // legs 3 and 10 square to each other: the corner is 9 / 109 of the way along, nearer an end than a
        // tenth. An arc no deeper than the throat still passes no higher than it: at least the half circle
        let (a, b) = (Vec3::new(0.0, 3.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
        let half = 109.0_f64.sqrt() / 2.0;
        let arc = arc_under(a, b, Vec3::ZERO, Vec3::new(3.0, 10.0, 0.0), 2.0, 64).unwrap();
        for p in arc {
            assert!(p.dist((a + b) * 0.5) > half - 1e-9, "{p:?}");
        }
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

    /// Half a tube over y > 0 seen from 0.5 rad: 0.5 behind and pi - 0.5 ahead. Three quarters of one, open between -pi/2
    /// and 0: seen from pi, pi behind and pi/2 ahead; about the other way of the axis the other way round.
    #[test]
    fn a_piece_of_a_wall_reaches_both_ways() {
        use std::f64::consts::PI;
        let z = Vec3::new(0.0, 0.0, 1.0);
        let on = |turn: f64| Vec3::new(3.0 * turn.det_cos(), 3.0 * turn.det_sin(), 7.0);
        for (line, from, sides, span, want) in [
            (z, 0.5, [0.0, PI], PI, [0.5, PI - 0.5]),
            (z, PI, [-PI / 2.0, 0.0], 1.5 * PI, [PI, PI / 2.0]),
            (-z, PI, [-PI / 2.0, 0.0], 1.5 * PI, [PI / 2.0, PI]),
        ] {
            let [behind, ahead] = reach_round(line, on(from), &sides.map(on), span).unwrap();
            assert!(
                (behind - want[0]).abs() + (ahead - want[1]).abs() < 1e-9,
                "{behind} {ahead}, not {want:?}"
            );
        }
        assert!(reach_round(z, on(0.5), &[on(0.0), on(1.0), on(2.0)], 2.0).is_none());
        let up = Vec3::new(3.0, 0.0, 9.0);
        assert!(
            beside_line([on(0.0), up], (Vec3::ZERO, z), 1e-9).is_some()
                && beside_line([on(0.2), up], (Vec3::ZERO, z), 1e-3).is_none()
        );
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
