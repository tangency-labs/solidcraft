//! How far round an axis a curve or a surface goes from a given direction (not upstream): where
//! the angle about the axis turns back, found on the exact curve or surface.
//!
//! The angle jumps from a whole turn to none where a body crosses the direction it is measured
//! from. A curve or a surface that crosses it goes all the way up to it on its far side, so it goes
//! a whole turn. Any other goes as far as the greatest angle at an end of it or at a place where
//! the angle stops rising: along an edge or inside a face. Two neighbouring places are compared by
//! the turn from one to the other, which knows no jump.

use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::math::PI;

/// A whole turn.
pub const WHOLE: f64 = 2.0 * PI;
/// Angles this near a whole turn are none: a place on the direction itself, off by rounding.
const ROUND: f64 = 1e-9;
/// A curve or a surface that goes to within this of a whole turn goes a whole turn. Measured there and
/// not at the direction itself, on which a body often starts, its cap's edges on it but for rounding.
const SHORT: f64 = 1e-3;
/// The steps a spline is searched in over each span between two knots, where they are not too many.
const SPAN_STEPS: usize = 4;
/// The most times a search moves or halves its step.
const MOVES: usize = 400;

/// Angles about an axis from a direction square to it, rising by the right-hand rule.
#[derive(Clone, Copy, Debug)]
pub struct AxialTurn {
    on: Point3,
    axis: Vec3,
    from: Vec3,
    /// The direction [`SHORT`] of a whole turn.
    last: Vec3,
}

impl AxialTurn {
    /// About the line through `on` along `axis` (any length), from the side `towards` lies on. `None`
    /// for a number that is not finite, an axis of no length or a point `towards` on the axis.
    #[must_use]
    pub fn new(on: Point3, axis: Vec3, towards: Point3) -> Option<Self> {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if !(finite(on) && finite(axis) && finite(towards)) {
            return None;
        }
        let axis = axis.unitize().ok()?;
        let flat = towards - on;
        let from = (flat - axis * flat.dot(axis)).unitize().ok()?;
        let last = from * det::cos(SHORT) - axis.cross(from) * det::sin(SHORT);
        Some(Self {
            on,
            axis,
            from,
            last,
        })
    }

    /// The angle of `p`, from none up to a whole turn (radians). `None` on the axis, where there is
    /// none, and for a point that is not finite.
    #[must_use]
    pub fn turn_to(&self, p: Point3) -> Option<f64> {
        self.turn_from(self.from, p)
    }

    /// The angle of `p` from the unit direction `from` square to the axis.
    fn turn_from(&self, from: Vec3, p: Point3) -> Option<f64> {
        let w = p - self.on;
        let (x, y) = (w.dot(from), w.dot(self.axis.cross(from)));
        let on_axis = x * x + y * y <= 1e-24 * w.length_squared().max(1.0);
        if on_axis || !(x.is_finite() && y.is_finite()) {
            return None;
        }
        let a = det::atan2(y, x);
        let a = if a < 0.0 { a + WHOLE } else { a };
        Some(if a > WHOLE - ROUND { 0.0 } else { a })
    }

    /// The turn from `p` to `q`, less than half a turn either way; none when either is on the axis.
    fn between(&self, p: Point3, q: Point3) -> f64 {
        let flat = |r: Point3| {
            let w = r - self.on;
            w - self.axis * w.dot(self.axis)
        };
        let (p, q) = (flat(p), flat(q));
        det::atan2(self.axis.dot(p.cross(q)), p.dot(q))
    }

    /// Whether the way from `p` to `q` crosses the direction [`SHORT`] of a whole turn: the angle
    /// from it jumps by more than half a turn, against the way. Two places at one angle but for
    /// rounding, as along a ruling, can turn one way and have angles that say the other.
    fn crosses(&self, p: Point3, q: Point3) -> bool {
        let (Some(a), Some(b)) = (self.turn_from(self.last, p), self.turn_from(self.last, q))
        else {
            return false;
        };
        let on = self.between(p, q);
        (on > 0.0 && a - b > PI) || (on < 0.0 && b - a > PI)
    }

    /// How far the curve `point` goes between its ends, searched from its places at the parameters
    /// `stations` ([`stations`]): [`WHOLE`] when it goes to within [`SHORT`] of a whole turn or a
    /// place can't be read, else the greatest angle at which it stops rising, its ends not
    /// counted. `None` when it only rises or only falls.
    pub fn along_curve(
        &self,
        stations: &[f64],
        mut point: impl FnMut(f64) -> Option<Point3>,
    ) -> Option<f64> {
        let (Some(&start), Some(&end)) = (stations.first(), stations.last()) else {
            return None;
        };
        let read: Option<Vec<Point3>> = stations.iter().map(|t| point(*t)).collect();
        let Some(read) = read else {
            return Some(WHOLE);
        };
        if read
            .iter()
            .zip(read.iter().skip(1))
            .any(|(p, q)| self.crosses(*p, *q))
        {
            return Some(WHOLE);
        }
        let mut best: Option<f64> = None;
        for (i, (p, t)) in read.iter().zip(stations).enumerate() {
            let beside = read.iter().take(i + 2).skip(i.saturating_sub(1));
            if beside.into_iter().any(|q| self.between(*p, *q) > 0.0) {
                continue;
            }
            let climb = |[t]: [f64; 1]| (t >= start && t <= end).then(|| point(t)).flatten();
            let step = [step_at(stations, i)];
            let ([at], top, over) = self.climb([*t], *p, step, &[[1.0], [-1.0]], climb);
            if over.is_some() {
                return Some(WHOLE);
            }
            if at != start && at != end {
                best = best.into_iter().chain(self.turn_to(top)).reduce(f64::max);
            }
        }
        best
    }

    /// How far the surface `point` goes, searched from its places at the parameters `us` by `vs`
    /// ([`stations`]). `None` when a place can't be read. A face holds only the places inside its
    /// outline, and what it reaches on the outline is its edges' ([`AxialTurn::along_curve`]).
    pub fn over_surface(
        &self,
        [us, vs]: [&[f64]; 2],
        mut point: impl FnMut([f64; 2]) -> Option<Point3>,
    ) -> Option<SurfaceTurns> {
        const WAYS: [[f64; 2]; 8] = [
            [1.0, 0.0],
            [-1.0, 0.0],
            [0.0, 1.0],
            [0.0, -1.0],
            [1.0, 1.0],
            [1.0, -1.0],
            [-1.0, 1.0],
            [-1.0, -1.0],
        ];
        let read: Option<Vec<Vec<Point3>>> = us
            .iter()
            .map(|u| vs.iter().map(|v| point([*u, *v])).collect())
            .collect();
        let read = read?;
        let mut turns = SurfaceTurns::default();
        let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) =
            (us.first(), us.last(), vs.first(), vs.last())
        else {
            return Some(turns);
        };
        for (i, (row, u)) in read.iter().zip(us).enumerate() {
            for (j, (p, v)) in row.iter().zip(vs).enumerate() {
                let along = row
                    .get(j + 1)
                    .zip(vs.get(j + 1))
                    .map(|(q, v)| (q, [*u, *v]));
                let next = read
                    .get(i + 1)
                    .and_then(|row| row.get(j))
                    .zip(us.get(i + 1));
                let across = next.map(|(q, u)| (q, [*u, *v]));
                for (q, to) in along.into_iter().chain(across) {
                    if self.crosses(*p, *q) {
                        turns
                            .crossings
                            .push(self.crossing([*u, *v], *p, to, &mut point));
                    }
                }
                let mut beside = read
                    .iter()
                    .take(i + 2)
                    .skip(i.saturating_sub(1))
                    .flat_map(|row| row.iter().take(j + 2).skip(j.saturating_sub(1)));
                if beside.any(|q| self.between(*p, *q) > 0.0) {
                    continue;
                }
                let climb = |[u, v]: [f64; 2]| {
                    (u >= u0 && u <= u1 && v >= v0 && v <= v1)
                        .then(|| point([u, v]))
                        .flatten()
                };
                let step = [step_at(us, i), step_at(vs, j)];
                let (_, top, over) = self.climb([*u, *v], *p, step, &WAYS, climb);
                if let Some((at, p, to)) = over {
                    turns.crossings.push(self.crossing(at, p, to, &mut point));
                }
                if let Some(angle) = self.turn_to(top) {
                    turns.tops.push((angle, top));
                }
            }
        }
        Some(turns)
    }

    /// The place between `a`, where the surface is at `p`, and `b` at which it crosses the direction
    /// [`SHORT`] of a whole turn.
    fn crossing(
        &self,
        mut a: [f64; 2],
        mut p: Point3,
        mut b: [f64; 2],
        mut point: impl FnMut([f64; 2]) -> Option<Point3>,
    ) -> Point3 {
        for _ in 0..50 {
            let ([au, av], [bu, bv]) = (a, b);
            let middle = [0.5 * (au + bu), 0.5 * (av + bv)];
            let Some(m) = point(middle) else { break };
            if self.crosses(p, m) {
                b = middle;
            } else {
                (a, p) = (middle, m);
            }
        }
        p
    }

    /// From `p` at `at`, moves by `step` the way (of `ways`) that turns farthest on, halving the
    /// step where none does. The last of it is the move that crosses the direction [`SHORT`] of a
    /// whole turn, if one does: a top just past it can lie between places that are not.
    #[allow(clippy::type_complexity)]
    fn climb<const N: usize>(
        &self,
        mut at: [f64; N],
        mut p: Point3,
        mut step: [f64; N],
        ways: &[[f64; N]],
        mut point: impl FnMut([f64; N]) -> Option<Point3>,
    ) -> ([f64; N], Point3, Option<([f64; N], Point3, [f64; N])>) {
        let mut over = None;
        let mut halved = 0;
        for _ in 0..MOVES {
            if halved > 30 {
                break;
            }
            let mut next: Option<(f64, [f64; N], Point3)> = None;
            for way in ways {
                let mut to = at;
                for ((t, s), w) in to.iter_mut().zip(&step).zip(way) {
                    *t += s * w;
                }
                let Some(q) = point(to) else { continue };
                let on = self.between(p, q);
                if on > next.map_or(1e-15, |(best, ..)| best) {
                    next = Some((on, to, q));
                }
            }
            if let Some((_, to, q)) = next {
                if over.is_none() && self.crosses(p, q) {
                    over = Some((at, p, to));
                }
                (at, p) = (to, q);
            } else {
                step = step.map(|s| s * 0.5);
                halved += 1;
            }
        }
        (at, p, over)
    }
}

/// Where a surface goes round an axis ([`AxialTurn::over_surface`]).
#[derive(Clone, Debug, Default)]
pub struct SurfaceTurns {
    /// The places at which it stops rising, each with its angle.
    pub tops: Vec<(f64, Point3)>,
    /// Places at which it crosses the direction 0.001 short of a whole turn: a face that holds
    /// one goes a whole turn.
    pub crossings: Vec<Point3>,
}

/// The parameters over `range` to search a curve, or a surface one way, from: evenly over each span
/// between two of `knots` (none for a curve that is no spline), 4 steps or more a span and `least`
/// in all, its ends included. A spline of so many spans that these would be more than `most` gets
/// `most` steps, spread evenly over its spans.
#[must_use]
pub fn stations([start, end]: [f64; 2], knots: &[f64], least: usize, most: usize) -> Vec<f64> {
    let (start, end) = (start.min(end), start.max(end));
    let mut breaks = vec![start];
    for &knot in knots {
        if knot < end && breaks.last().is_some_and(|last| knot > *last) {
            breaks.push(knot);
        }
    }
    breaks.push(end);
    let spans = breaks.len() - 1;
    // `least` shared among the spans, rounded up; there is always one.
    let shared = least.saturating_add(spans - 1).checked_div(spans);
    let each = shared.unwrap_or(least).max(SPAN_STEPS);
    let all: Vec<f64> = breaks
        .iter()
        .zip(breaks.iter().skip(1))
        .flat_map(|(a, b)| (0..each).map(move |k| a + (b - a) * (k as f64 / each as f64)))
        .collect();
    let mut kept = if all.len() <= most {
        all
    } else {
        let stride = all.len() as f64 / most as f64;
        (0..most)
            .filter_map(|k| all.get((k as f64 * stride) as usize).copied())
            .collect()
    };
    kept.push(end);
    kept
}

/// The wider of the steps either side of station `i`.
fn step_at(stations: &[f64], i: usize) -> f64 {
    let near = stations.iter().take(i + 2).skip(i.saturating_sub(1));
    near.clone()
        .zip(near.skip(1))
        .map(|(a, b)| b - a)
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about_z() -> AxialTurn {
        AxialTurn::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(3.0, 0.0, 9.0),
        )
        .unwrap()
    }

    /// A circle of radius 5 whose centre is 10 from the axis at 90 degrees is seen under
    /// asin(5/10) = 30 degrees either side of its centre: it goes up to 120 degrees.
    #[test]
    fn a_circle_goes_as_far_as_the_line_that_touches_it() {
        let circle = |t: f64| Some(Vec3::new(5.0 * det::cos(t), 10.0 + 5.0 * det::sin(t), 1.0));
        let top = about_z()
            .along_curve(&stations([0.0, 2.0 * PI], &[], 96, 4096), circle)
            .unwrap();
        assert!((top - 2.0 * PI / 3.0).abs() < 1e-9, "{top}");
        // Its quarter from the far point back towards the start only falls.
        assert_eq!(
            about_z().along_curve(&stations([-0.5 * PI, 0.0], &[], 96, 4096), circle),
            None
        );
        // A place that can't be read might be anywhere.
        assert_eq!(about_z().along_curve(&[0.0, 1.0], |_| None), Some(WHOLE));
    }

    /// The same circle with its centre at 350 degrees goes from 320 to 380: up to the start on its
    /// far side, so a whole turn. At 329 it stops at 359, and at 31 it goes from 1 to 61.
    #[test]
    fn a_circle_across_the_start_goes_a_whole_turn() {
        let at = |degrees: f64| {
            let a = degrees.to_radians();
            let (x, y) = (10.0 * det::cos(a), 10.0 * det::sin(a));
            let circle =
                |t: f64| Some(Vec3::new(x + 5.0 * det::cos(t), y + 5.0 * det::sin(t), 0.0));
            about_z()
                .along_curve(&stations([0.0, 2.0 * PI], &[], 96, 4096), circle)
                .unwrap()
        };
        assert_eq!(at(350.0), WHOLE);
        // To 360.05, past the start only between two of the places searched from.
        assert_eq!(at(330.05), WHOLE);
        assert!(
            (at(329.0) - 359_f64.to_radians()).abs() < 1e-9,
            "{}",
            at(329.0)
        );
        assert!(
            (at(31.0) - 61_f64.to_radians()).abs() < 1e-9,
            "{}",
            at(31.0)
        );
    }

    /// A ball of radius 5 with its centre 10 from the axis at 90 degrees, and 7 up it, is seen
    /// under 30 degrees as the circle is, and touches that plane at its centre's height. At 350
    /// degrees it crosses the start, found 0.001 short of it.
    #[test]
    fn a_ball_goes_as_far_as_the_plane_that_touches_it() {
        let us = stations([0.3, 0.3 + 2.0 * PI], &[], 16, 256);
        let vs = stations([-0.5 * PI, 0.5 * PI], &[], 16, 256);
        let turns = |degrees: f64| {
            let a = degrees.to_radians();
            let (x, y) = (10.0 * det::cos(a), 10.0 * det::sin(a));
            let ball = |[u, v]: [f64; 2]| {
                let r = 5.0 * det::cos(v);
                Some(Vec3::new(
                    x + r * det::cos(u),
                    y + r * det::sin(u),
                    7.0 + 5.0 * det::sin(v),
                ))
            };
            about_z().over_surface([&us, &vs], ball).unwrap()
        };
        let found = turns(90.0);
        assert!(found.crossings.is_empty());
        let (top, at) = found
            .tops
            .into_iter()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        assert!(
            (top - 2.0 * PI / 3.0).abs() < 1e-9 && (at.z - 7.0).abs() < 1e-3,
            "{top} {at:?}"
        );
        // At 330.05 it goes to 360.05, past the start only between the places searched from.
        for degrees in [350.0, 330.05] {
            let across = turns(degrees).crossings;
            let short = |p: &Point3| p.x > 4.0 && (p.y / p.x + 1e-3).abs() < 1e-6;
            assert!(
                !across.is_empty() && across.iter().all(short),
                "{degrees}: {across:?}"
            );
        }
    }

    /// Four steps a span or more, the least in all, and no more than the most.
    #[test]
    fn a_spline_is_searched_from_every_span() {
        let near = |a: &[f64], b: &[f64]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-12)
        };
        assert!(near(
            &stations([1.0, 0.0], &[], 2, 9),
            &[0.0, 0.25, 0.5, 0.75, 1.0]
        ));
        let knots = [0.0, 0.0, 1.0, 1.0, 5.0, 9.0];
        assert!(near(
            &stations([0.0, 5.0], &knots, 2, 9),
            &[0.0, 0.25, 0.5, 0.75, 1.0, 2.0, 3.0, 4.0, 5.0]
        ));
        assert_eq!(stations([0.0, 5.0], &knots, 20, 90).len(), 21);
        assert!(near(
            &stations([0.0, 5.0], &knots, 2, 4),
            &[0.0, 0.5, 1.0, 3.0, 5.0]
        ));
    }

    /// Places along a ruling of a leaning cylinder have one angle but for rounding: none of them
    /// crosses the start. The cylinder, of radius 10 along an axis that leans by the 3-4-5 triangle,
    /// has its centre 30 off that axis at 90 degrees, so it reaches 90 degrees + asin(10/30).
    #[test]
    fn a_ruling_of_a_leaning_cylinder_is_no_crossing() {
        let (x, axis) = (Vec3::new(0.8, 0.0, -0.6), Vec3::new(0.6, 0.0, 0.8));
        let y = axis.cross(x);
        let turn = AxialTurn::new(Vec3::new(0.0, 0.0, 0.0), axis, x).unwrap();
        for from in 0..40 {
            let from = f64::from(from) * 0.1;
            let us = stations([from, from + 2.0 * PI], &[], 16, 256);
            let vs = stations([-10.0, 10.0], &[], 16, 256);
            let side = |[u, v]: [f64; 2]| {
                Some(x * (10.0 * det::cos(u)) + y * (30.0 + 10.0 * det::sin(u)) + axis * v)
            };
            let found = turn.over_surface([&us, &vs], side).unwrap();
            assert!(found.crossings.is_empty(), "{from}: {:?}", found.crossings);
            let top = found
                .tops
                .into_iter()
                .map(|(angle, _)| angle)
                .fold(0.0, f64::max);
            assert!(
                (top - 0.5 * PI - 0.339_836_909_454_121_9).abs() < 1e-9,
                "{from}: {top}"
            );
        }
    }

    /// No angle on the axis, none a hair before the start, and no direction from a point on the axis.
    #[test]
    fn a_place_on_the_axis_has_no_angle() {
        let turn = about_z();
        assert_eq!(turn.turn_to(Vec3::new(0.0, 0.0, 4.0)), None);
        assert_eq!(turn.turn_to(Vec3::new(2.0, -1e-13, 4.0)), Some(0.0));
        assert_eq!(turn.turn_to(Vec3::new(f64::NAN, 1.0, 0.0)), None);
        assert!((turn.turn_to(Vec3::new(0.0, -2.0, 0.0)).unwrap() - 1.5 * PI).abs() < 1e-12);
        let axis = Vec3::new(0.0, 0.0, 1.0);
        assert!(AxialTurn::new(axis, axis, axis * 5.0).is_none());
    }
}
