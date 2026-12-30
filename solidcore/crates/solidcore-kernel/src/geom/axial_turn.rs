//! How far round an axis a curve or a surface goes from a given direction (not upstream): where
//! the angle about the axis turns back, found on the exact curve or surface.
//!
//! The angle jumps from a whole turn to none where a body crosses the direction it is measured
//! from, so its greatest value over a body says nothing there. What a body has is places where the
//! angle stops rising: its corners, places along an edge and places inside a face. Two neighbouring
//! places are compared by the turn from one to the other, which knows no jump.

use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::math::PI;

/// Angles this near a whole turn are none: a place on the direction itself, off by rounding.
const ROUND: f64 = 1e-9;
/// The steps a curve is searched in.
const CURVE_STEPS: usize = 96;
/// The steps a surface is searched in, each way.
const SURFACE_STEPS: usize = 16;
/// The most times a search moves or halves its step.
const MOVES: usize = 400;

/// Angles about an axis from a direction square to it, rising by the right-hand rule.
#[derive(Clone, Copy, Debug)]
pub struct AxialTurn {
    on: Point3,
    axis: Vec3,
    from: Vec3,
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
        Some(Self { on, axis, from })
    }

    /// The angle of `p`, from none up to a whole turn (radians). `None` on the axis, where there is
    /// none, and for a point that is not finite.
    #[must_use]
    pub fn turn_to(&self, p: Point3) -> Option<f64> {
        let w = p - self.on;
        let (x, y) = (w.dot(self.from), w.dot(self.axis.cross(self.from)));
        let on_axis = !(x * x + y * y > 1e-24 * w.length_squared().max(1.0));
        if on_axis || !(x.is_finite() && y.is_finite()) {
            return None;
        }
        let a = det::atan2(y, x);
        let a = if a < 0.0 { a + 2.0 * PI } else { a };
        Some(if a > 2.0 * PI - ROUND { 0.0 } else { a })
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

    /// The greatest angle at which the curve `point` over `range` stops rising, its ends not
    /// counted. `None` when it only rises or only falls.
    pub fn along_curve(
        &self,
        range: [f64; 2],
        mut point: impl FnMut(f64) -> Option<Point3>,
    ) -> Option<f64> {
        let [start, end] = range;
        let step = (end - start) / CURVE_STEPS as f64;
        let at = |i: usize| start + step * i as f64;
        let samples: Vec<Option<Point3>> = (0..=CURVE_STEPS).map(|i| point(at(i))).collect();
        let mut best: Option<f64> = None;
        for (i, sample) in samples.iter().enumerate() {
            let Some(p) = *sample else { continue };
            let beside = [i.checked_sub(1), Some(i + 1)]
                .map(|j| j.and_then(|j| samples.get(j)).copied().flatten());
            if beside.iter().flatten().any(|q| self.between(p, *q) > 0.0) {
                continue;
            }
            let climb = |t: [f64; 1]| {
                let [t] = t;
                (t >= start.min(end) && t <= start.max(end))
                    .then(|| point(t))
                    .flatten()
            };
            let (t, top) = self.climb([at(i)], p, [step.abs()], &[[1.0], [-1.0]], climb);
            let inside = t.iter().all(|t| *t != start && *t != end);
            if inside {
                best = best.into_iter().chain(self.turn_to(top)).reduce(f64::max);
            }
        }
        best
    }

    /// The places at which the surface `point` over `domain` (`[[u0, u1], [v0, v1]]`) stops rising,
    /// each with its angle. A face holds only those inside its outline, and what it reaches on the
    /// outline is its edges' ([`AxialTurn::along_curve`]).
    pub fn over_surface(
        &self,
        domain: [[f64; 2]; 2],
        mut point: impl FnMut([f64; 2]) -> Option<Point3>,
    ) -> Vec<(f64, Point3)> {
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
        let [[u0, u1], [v0, v1]] = domain;
        let steps = [u1 - u0, v1 - v0].map(|w| w / SURFACE_STEPS as f64);
        let [du, dv] = steps;
        let uv = |i: usize, j: usize| [u0 + du * i as f64, v0 + dv * j as f64];
        let samples: Vec<Vec<Option<Point3>>> = (0..=SURFACE_STEPS)
            .map(|i| (0..=SURFACE_STEPS).map(|j| point(uv(i, j))).collect())
            .collect();
        let mut found = Vec::new();
        for (i, row) in samples.iter().enumerate() {
            for (j, sample) in row.iter().enumerate() {
                let Some(p) = *sample else { continue };
                let rows = samples.iter().take(i + 2).skip(i.saturating_sub(1));
                let mut beside =
                    rows.flat_map(|row| row.iter().take(j + 2).skip(j.saturating_sub(1)).flatten());
                if beside.any(|q| self.between(p, *q) > 0.0) {
                    continue;
                }
                let climb = |[u, v]: [f64; 2]| {
                    (u >= u0 && u <= u1 && v >= v0 && v <= v1)
                        .then(|| point([u, v]))
                        .flatten()
                };
                let (_, top) = self.climb(uv(i, j), p, steps, &WAYS, climb);
                if let Some(angle) = self.turn_to(top) {
                    found.push((angle, top));
                }
            }
        }
        found
    }

    /// From `p` at `at`, moves by `step` the way (of `ways`) that turns farthest on, halving the
    /// step where none does.
    fn climb<const N: usize>(
        &self,
        mut at: [f64; N],
        mut p: Point3,
        mut step: [f64; N],
        ways: &[[f64; N]],
        mut point: impl FnMut([f64; N]) -> Option<Point3>,
    ) -> ([f64; N], Point3) {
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
            match next {
                Some((_, to, q)) => (at, p) = (to, q),
                None => {
                    step = step.map(|s| s * 0.5);
                    halved += 1;
                }
            }
        }
        (at, p)
    }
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
        let top = about_z().along_curve([0.0, 2.0 * PI], circle).unwrap();
        assert!((top - 2.0 * PI / 3.0).abs() < 1e-9, "{top}");
        // Its quarter from the far point back towards the start only falls.
        assert_eq!(about_z().along_curve([0.0, -0.5 * PI], circle), None);
    }

    /// The same circle's centre at 350 degrees: it reaches 20 degrees, past the start. It stops
    /// rising there, and the jump at a whole turn is not a place it stops.
    #[test]
    fn a_circle_across_the_start_goes_to_where_it_turns_back() {
        let a = 350_f64.to_radians();
        let (x, y) = (10.0 * det::cos(a), 10.0 * det::sin(a));
        let circle = |t: f64| Some(Vec3::new(x + 5.0 * det::cos(t), y + 5.0 * det::sin(t), 0.0));
        let top = about_z().along_curve([0.0, 2.0 * PI], circle).unwrap();
        assert!((top - PI / 9.0).abs() < 1e-9, "{top}");
    }

    /// A ball of radius 5 with its centre 10 from the axis at 90 degrees, and 7 up it, is seen
    /// under 30 degrees as the circle is, and touches that plane at its centre's height.
    #[test]
    fn a_ball_goes_as_far_as_the_plane_that_touches_it() {
        let ball = |[u, v]: [f64; 2]| {
            let r = 5.0 * det::cos(v);
            Some(Vec3::new(
                r * det::cos(u),
                10.0 + r * det::sin(u),
                7.0 + 5.0 * det::sin(v),
            ))
        };
        let found = about_z().over_surface([[0.3, 0.3 + 2.0 * PI], [-0.5 * PI, 0.5 * PI]], ball);
        let (top, at) = found
            .into_iter()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        assert!(
            (top - 2.0 * PI / 3.0).abs() < 1e-9 && (at.z - 7.0).abs() < 1e-3,
            "{top} {at:?}"
        );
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
