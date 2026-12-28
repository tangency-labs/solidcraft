//! The corner of a folded sheet where its wall is rolled round it: the flat base, the bend out of
//! it and the wall all turned about one axis square to the base, so that the bend is a piece of a
//! ring and the wall of a cylinder, or of a cone where the walls lean. Points and directions are
//! `[x, y, z]`, lengths and angles plain numbers.

use crate::det::DetMath;
use crate::vector::{add, cross, dot, scaled, sub, unit};

/// How such a corner turns: its section, in any half plane from the axis, is the base from the axis
/// out to `major`, a bend about the point there, and a straight wall.
#[derive(Clone, Copy, Debug)]
pub struct RoundCorner {
    /// The axis' point level with the middles of the bend's arcs.
    pub center: [f64; 3],
    /// The axis' unit way, from the base to where the wall ends.
    pub up: [f64; 3],
    /// How far from the axis the middles of the bend's arcs lie.
    pub major: f64,
    /// How far the sheet turns from the base to the wall, in radians, over 0 and under π.
    pub turn: f64,
}

impl RoundCorner {
    /// The point `radius` from the middle of the bend's arcs, `angle` round from the base, and `on`
    /// farther along the sheet there, in the half plane towards the unit `out`, square to the axis.
    #[must_use]
    pub fn at(&self, out: [f64; 3], radius: f64, angle: f64, on: f64) -> [f64; 3] {
        let (sin, cos) = (angle.det_sin(), angle.det_cos());
        let away = self.major + radius * sin + on * cos;
        let high = on * sin - radius * cos;
        add(self.center, add(scaled(out, away), scaled(self.up, high)))
    }

    /// The unit way out of the wall's outside, in the half plane towards `out`.
    #[must_use]
    pub fn normal(&self, out: [f64; 3]) -> [f64; 3] {
        let (sin, cos) = (self.turn.det_sin(), self.turn.det_cos());
        add(scaled(out, sin), scaled(self.up, -cos))
    }

    /// How high `p` lies over the middles of the bend's arcs.
    #[must_use]
    pub fn level(&self, p: [f64; 3]) -> f64 {
        dot(sub(p, self.center), self.up)
    }

    /// The unit way from the axis to `p`, square to it. `None` on the axis.
    #[must_use]
    pub fn out_of(&self, p: [f64; 3]) -> Option<[f64; 3]> {
        unit(self.away(p))
    }

    /// How far `p` lies from the axis.
    #[must_use]
    pub fn distance(&self, p: [f64; 3]) -> f64 {
        let away = self.away(p);
        dot(away, away).sqrt()
    }

    fn away(&self, p: [f64; 3]) -> [f64; 3] {
        let v = sub(p, self.center);
        sub(v, scaled(self.up, dot(v, self.up)))
    }

    /// How far along the wall `p` lies past the bend, read in the half plane towards `out`: below 0
    /// beside the bend and the base.
    #[must_use]
    pub fn along_wall(&self, p: [f64; 3], out: [f64; 3]) -> f64 {
        let away = dot(sub(p, self.center), out) - self.major;
        away * self.turn.det_cos() + self.level(p) * self.turn.det_sin()
    }

    /// How far to turn about the axis, counter-clockwise seen against `up`, from the unit way `from` to
    /// `to`, both square to it: 0 up to a whole turn.
    #[must_use]
    pub fn sweep(&self, from: [f64; 3], to: [f64; 3]) -> f64 {
        dot(cross(from, to), self.up)
            .det_atan2(dot(from, to))
            .rem_euclid(std::f64::consts::TAU)
    }

    /// The narrowest turn that takes in all `points`, `margin` more (radians) at both its ends: the way
    /// out it starts at, and how far it goes. `None` where they lie all round the axis, a half turn or
    /// more, or on it.
    #[must_use]
    pub fn span(&self, points: &[[f64; 3]], margin: f64) -> Option<([f64; 3], f64)> {
        let outs: Vec<[f64; 3]> = points
            .iter()
            .map(|&p| self.out_of(p))
            .collect::<Option<_>>()?;
        let middle = unit(outs.iter().fold([0.0; 3], |sum, &out| add(sum, out)))?;
        let half = outs
            .iter()
            .map(|&out| dot(out, middle).clamp(-1.0, 1.0).det_acos())
            .fold(0.0, f64::max);
        if half >= std::f64::consts::FRAC_PI_2 - 1.0e-6 {
            return None;
        }
        let half = half + margin;
        let beside = cross(self.up, middle);
        let from = add(
            scaled(middle, half.det_cos()),
            scaled(beside, -half.det_sin()),
        );
        Some((from, 2.0 * half))
    }
}

/// The bend of a [`RoundCorner`] under a crowned or hollow face: its skin stands off the ring by
/// `rise` in the middle (below 0: into it) and by nothing at both ends, along the base and where the
/// wall starts.
#[derive(Clone, Copy, Debug)]
pub struct BowedRing {
    /// The corner whose bend it is.
    pub corner: RoundCorner,
    /// The unit way out where the face starts.
    pub out: [f64; 3],
    /// How far round it goes from there, counter-clockwise, in radians.
    pub sweep: f64,
    /// The radius of the bend's skin that bears it.
    pub radius: f64,
    /// How far it stands off in the middle.
    pub rise: f64,
    /// Whether it leaves its four sides level with the ring, else at an angle.
    pub level: bool,
}

impl BowedRing {
    /// The part of the rise at the `around` of the way round, 0 to 1, and `angle` round the bend.
    fn share(&self, around: f64, angle: f64) -> f64 {
        let pi = std::f64::consts::PI;
        let share = (pi * around).det_sin() * (pi * angle / self.corner.turn).det_sin();
        if self.level {
            share * share.abs()
        } else {
            share
        }
    }

    /// The point `radius` from the middle of the bend's arcs, there.
    #[must_use]
    pub fn place(&self, around: f64, angle: f64, radius: f64) -> [f64; 3] {
        let (sin, cos) = (self.sweep * around).det_sin_cos();
        let beside = cross(self.corner.up, self.out);
        let out = add(scaled(self.out, cos), scaled(beside, sin));
        self.corner.at(out, radius, angle, 0.0)
    }

    /// The face's point there; it runs on past all four sides.
    #[must_use]
    pub fn at(&self, around: f64, angle: f64) -> [f64; 3] {
        let radius = self.radius + self.rise * self.share(around, angle);
        self.place(around, angle, radius)
    }

    /// How much metal lies between the skin `inner` from the middle of the bend's arcs and the face,
    /// summed on a grid.
    #[must_use]
    pub fn metal(&self, inner: f64) -> f64 {
        let (steps, turn) = (48_u32, self.corner.turn);
        let part = |k: u32| (f64::from(k) + 0.5) / f64::from(steps);
        // at one angle, a piece of the ring as wide as it lies from the axis, out to `radius`
        let up_to = |radius: f64, angle: f64| {
            radius * radius * (self.corner.major / 2.0 + radius * angle.det_sin() / 3.0)
        };
        let mut sum = 0.0;
        for (i, j) in (0..steps).flat_map(|i| (0..steps).map(move |j| (i, j))) {
            let angle = turn * part(j);
            let radius = self.radius + self.rise * self.share(part(i), angle);
            sum += up_to(radius, angle) - up_to(inner, angle);
        }
        sum * self.sweep * turn / f64::from(steps * steps)
    }
}

impl RoundCorner {
    /// The highest crown the bend's skin of `radius` bears over the turn `sweep`: half as high as the
    /// shorter of its two ways is long from an edge to its middle, round the bend and round the axis.
    /// Higher is a spike.
    #[must_use]
    pub fn highest(&self, radius: f64, sweep: f64) -> f64 {
        let round = radius * (self.turn / 2.0).det_sin();
        let half = (sweep / 2.0).min(std::f64::consts::FRAC_PI_2);
        round.min((self.major + round) * half.det_sin()) / 2.0
    }

    /// The stretch of the bend that a cutout with edges through `points` leaves open all across, of the
    /// turn `sweep` from the way out `from` on: where it starts, and how far round it goes. `None` where
    /// that is less than half of it, as over a round hole.
    #[must_use]
    pub fn open_bend(
        &self,
        points: &[[f64; 3]],
        from: [f64; 3],
        sweep: f64,
    ) -> Option<([f64; 3], f64)> {
        let whole = std::f64::consts::TAU;
        let turned: Vec<f64> = points
            .iter()
            .filter_map(|&p| {
                let out = self.out_of(p)?;
                let on_bend =
                    self.distance(p) > self.major - 1.0e-6 && self.along_wall(p, out) < 1.0e-6;
                let angle = self.sweep(from, out);
                // (a little before the start reads as nearly a whole turn)
                let angle = if angle > (sweep + whole) / 2.0 {
                    angle - whole
                } else {
                    angle
                };
                on_bend.then_some(angle)
            })
            .collect();
        let low = turned.iter().copied().fold(f64::INFINITY, f64::min);
        let high = turned.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let middle = f64::midpoint(low, high);
        // each end slants or bends: from its innermost point on
        let (first, last): (Vec<f64>, Vec<f64>) = turned.iter().partition(|&&a| a < middle);
        let start = first.into_iter().fold(0.0, f64::max);
        let open = last.into_iter().fold(sweep, f64::min) - start;
        // (less than half of the cutout: its edges are no two ends)
        let cut = high.min(sweep) - low.max(0.0);
        if turned.is_empty() || open.is_nan() || open < 1.0e-3 || open < 0.5 * cut {
            return None;
        }
        let beside = cross(self.up, from);
        let out = add(
            scaled(from, start.det_cos()),
            scaled(beside, start.det_sin()),
        );
        Some((out, open))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3};

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0e-9)
    }

    fn corner(turn: f64) -> RoundCorner {
        RoundCorner {
            center: [20.0, 20.0, 6.0],
            up: [0.0, 0.0, 1.0],
            major: 14.0,
            turn,
        }
    }

    /// Bends of 6 under a wall rolled 20 about (20, 20): towards -x the base's skin ends at x 6, z 0,
    /// the bend at x 0, z 6 and the wall goes on up; that wall faces -x.
    #[test]
    fn a_rolled_wall_s_section_stands_where_the_bend_leads() {
        let (c, x) = (corner(FRAC_PI_2), [-1.0, 0.0, 0.0]);
        assert!(near(c.at(x, 6.0, 0.0, 0.0), [6.0, 20.0, 0.0]));
        assert!(near(c.at(x, 6.0, FRAC_PI_2, 0.0), [0.0, 20.0, 6.0]));
        assert!(near(c.at(x, 5.0, FRAC_PI_2, 9.0), [1.0, 20.0, 15.0]));
        assert!(near(c.normal(x), x));
        assert!((c.along_wall([0.0, 20.0, 15.0], x) - 9.0).abs() < 1.0e-9);
        assert!((c.distance([17.0, 16.0, 3.0]) - 5.0).abs() < 1.0e-9);
    }

    /// Bent 60 degrees the wall leans out: 10 along it, 5 farther out and 5 √3 up, on either skin.
    #[test]
    fn a_leaning_wall_is_a_cone_s() {
        let (c, y) = (corner(FRAC_PI_3), [0.0, -1.0, 0.0]);
        let (root, start) = (3.0_f64.sqrt(), c.at(y, 6.0, FRAC_PI_3, 0.0));
        assert!(near(start, [20.0, 6.0 - 3.0 * root, 3.0]), "{start:?}");
        let on = c.at(y, 6.0, FRAC_PI_3, 10.0);
        assert!(near(on, [20.0, start[1] - 5.0, 3.0 + 5.0 * root]), "{on:?}");
        assert!((c.along_wall(on, y) - 10.0).abs() < 1.0e-9);
    }

    /// The bend of 6 in a quarter of that corner, raised 0.5: 6.5 from the middle of its arcs halfway round
    /// both ways, 6 along all four sides, level there or not. The metal from 5 out is that of the flush ring,
    /// (14 x 8.6394 + 30.3333) pi / 2 = 237.64 by Pappus, and 55.72 more (integrated apart).
    #[test]
    fn a_bowed_ring_runs_out_on_all_its_sides() {
        let (c, x) = (corner(FRAC_PI_2), [-1.0, 0.0, 0.0]);
        for level in [false, true] {
            let ring = BowedRing {
                corner: c,
                out: x,
                sweep: FRAC_PI_2,
                radius: 6.0,
                rise: 0.5,
                level,
            };
            let half = FRAC_PI_2 / 2.0;
            assert!(near(ring.at(0.5, half), ring.place(0.5, half, 6.5)));
            assert!(near(ring.at(0.0, 0.0), [6.0, 20.0, 0.0]));
            assert!(near(ring.at(1.0, FRAC_PI_2), [20.0, 0.0, 6.0]));
            for (around, angle) in [(0.0, half), (1.0, half), (0.3, 0.0), (0.3, FRAC_PI_2)] {
                assert!(near(ring.at(around, angle), ring.place(around, angle, 6.0)));
            }
            if !level {
                assert!(
                    (ring.metal(5.0) - 293.36).abs() < 0.1,
                    "{}",
                    ring.metal(5.0)
                );
            }
        }
    }

    /// Half as high as its run: 6 / root 2 round the bend on a quarter of the corner; on 6 degrees of it
    /// (14 + 6 / root 2) sin 3 = 0.9548 round the axis.
    #[test]
    fn a_crown_is_half_as_high_as_its_shorter_run() {
        let c = corner(FRAC_PI_2);
        let run = 6.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!((c.highest(6.0, FRAC_PI_2) - run / 2.0).abs() < 1.0e-12);
        let narrow = c.highest(6.0, 6.0_f64.to_radians());
        assert!((narrow - 0.4774).abs() < 1.0e-4, "{narrow}");
    }

    /// Cut away from 20 to 70 degrees round, one end slanting back to 10: open from 20 on for 50. Points in
    /// the base or on the wall do not count, past both joints it is the whole quarter, and a round hole
    /// leaves nothing open all across.
    #[test]
    fn a_cutout_leaves_the_bend_open_between_its_ends() {
        let (c, x) = (corner(FRAC_PI_2), [-1.0, 0.0, 0.0]);
        let on = |degrees: f64, radius: f64, on: f64| {
            let (sin, cos) = degrees.to_radians().det_sin_cos();
            c.at([-cos, -sin, 0.0], radius, 0.7, on)
        };
        let ends = [
            on(10.0, 6.0, 0.0),
            on(20.0, 5.0, 0.0),
            on(70.0, 5.0, 0.0),
            on(45.0, 6.0, 20.0),
            [17.0, 17.0, 0.0],
        ];
        let (out, open) = c.open_bend(&ends, x, FRAC_PI_2).unwrap();
        let start = 20.0_f64.to_radians();
        assert!(near(out, [-start.det_cos(), -start.det_sin(), 0.0]));
        assert!((open.to_degrees() - 50.0).abs() < 1.0e-6, "{open}");
        let past = [on(-5.0, 6.0, 0.0), on(96.0, 6.0, 0.0)];
        let (out, open) = c.open_bend(&past, x, FRAC_PI_2).unwrap();
        assert!(near(out, x) && (open - FRAC_PI_2).abs() < 1.0e-9);
        let hole: Vec<[f64; 3]> = (0..=40)
            .map(|k| on(20.0 + f64::from(k), 6.0, 0.0))
            .collect();
        assert!(c.open_bend(&hole, x, FRAC_PI_2).is_none());
    }

    /// From -x to -y is a quarter turn seen from above, back three. Points 30 degrees either side of -x,
    /// with 6 degrees more, span 72 from 36 before it; points all round span nothing.
    #[test]
    fn a_turn_takes_in_the_points() {
        let c = corner(FRAC_PI_2);
        let (x, y) = ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
        assert!((c.sweep(x, y) - FRAC_PI_2).abs() < 1.0e-9);
        assert!((c.sweep(y, x) - 3.0 * FRAC_PI_2).abs() < 1.0e-9);
        let round = |angle: f64| {
            [
                20.0 - 9.0 * angle.det_cos(),
                20.0 - 9.0 * angle.det_sin(),
                1.0,
            ]
        };
        let sixth = FRAC_PI_3 / 2.0;
        let (from, sweep) = c.span(&[round(-sixth), round(sixth)], sixth / 5.0).unwrap();
        let start = 1.2 * sixth;
        assert!(
            near(from, [-start.det_cos(), start.det_sin(), 0.0]),
            "{from:?}"
        );
        assert!((sweep - 2.4 * sixth).abs() < 1.0e-9);
        assert!(c.span(&[round(0.0), round(2.0), round(4.0)], 0.0).is_none());
        assert!(c.span(&[c.center], 0.0).is_none());
    }
}
