//! The corner two bends of a folded sheet make where both are carried on across it: the line their
//! skins meet in, and how the mitre between them leans. Points and directions are `[x, y, z]`,
//! lengths and angles plain numbers.

use crate::det::DetMath;
use crate::vector::{add, dot, scaled};

/// One skin of a bend: a cylinder that leaves a flat sheet, the base, tangent to it.
#[derive(Clone, Copy, Debug)]
pub struct BendSkin {
    /// A point of the bend's axis.
    pub origin: [f64; 3],
    /// The axis' unit direction, into the corner.
    pub axis: [f64; 3],
    /// The unit way along the base, away from the bend, square to `axis`.
    pub along: [f64; 3],
    /// The unit way from the axis to the base, square to both.
    pub down: [f64; 3],
    /// The skin's radius.
    pub radius: f64,
    /// How far the bend turns, in radians, over 0 and under π.
    pub turn: f64,
}

impl BendSkin {
    /// The point `s` along the axis from `origin`, on the skin `angle` round from the base.
    #[must_use]
    pub fn at(&self, s: f64, angle: f64) -> [f64; 3] {
        let (out, down) = (
            -self.radius * angle.det_sin(),
            self.radius * angle.det_cos(),
        );
        self.place(s, out, down)
    }

    /// `s` along the axis from `origin`, `out` along the base and `down` towards it.
    fn place(&self, s: f64, out: f64, down: f64) -> [f64; 3] {
        let on_axis = add(self.origin, scaled(self.axis, s));
        add(
            on_axis,
            add(scaled(self.along, out), scaled(self.down, down)),
        )
    }

    /// How high over the base the bend ends and its wall starts.
    fn top(&self) -> f64 {
        self.radius * (1.0 - self.turn.det_cos())
    }

    /// Where the skin lies along the base `high` over it: on the bend, or on the wall it ends in.
    fn out(&self, high: f64) -> f64 {
        let over = high - self.top();
        if over > 0.0 {
            return -self.radius * self.turn.det_sin()
                - over * self.turn.det_cos() / self.turn.det_sin();
        }
        let level = (self.radius - high).clamp(-self.radius, self.radius);
        -(self.radius * self.radius - level * level).max(0.0).sqrt()
    }

    /// How far along the axis from `origin` the point of this skin lies that is `out` along the base, at
    /// the height `level` over it, where the skin of `next` crosses it. `None` where the bends run side
    /// by side.
    fn to(&self, next: &BendSkin, out: f64, level: f64) -> Option<f64> {
        let across = dot(self.axis, next.along);
        let apart = dot(self.origin, next.along) - dot(next.origin, next.along);
        (across.abs() >= 1.0e-9)
            .then(|| (next.out(level) - out * dot(self.along, next.along) - apart) / across)
    }
}

/// A face laid over a bend's skin where it runs on to its crease with the next bend's: flush where it
/// starts along the bend and at both sheets the bend joins, `rise` off the skin halfway round the
/// crease.
#[derive(Clone, Copy, Debug)]
pub struct CrownedSkin {
    /// The skin it lies on.
    pub bend: BendSkin,
    /// The skin it runs on to.
    pub next: BendSkin,
    /// Where it starts, along the axis from `bend`'s origin.
    pub start: f64,
    /// How far it stands off away from the axis, below 0 towards it.
    pub rise: f64,
    /// Whether it leaves the skin tangent to it, not at an angle.
    pub level_toe: bool,
}

impl CrownedSkin {
    /// Half a sine wave round the bend.
    fn wave(&self, angle: f64) -> f64 {
        (std::f64::consts::PI * angle / self.bend.turn).det_sin()
    }

    /// Where the crease is along the axis, `angle` round from the base. `None` where the bends run side
    /// by side.
    #[must_use]
    pub fn crease(&self, angle: f64) -> Option<f64> {
        let radius = self.bend.radius;
        let (out, level) = (-radius * angle.det_sin(), radius * (1.0 - angle.det_cos()));
        let flush = self.bend.to(&self.next, out, level)?;
        Some(flush * (radius + self.rise * self.wave(angle)) / radius)
    }

    /// Its point `s` along the axis, `angle` round from the base. A little behind where it starts it runs
    /// on as it leaves the skin, so that a spline through its points has no kink there.
    #[must_use]
    pub fn at(&self, s: f64, angle: f64) -> Option<[f64; 3]> {
        let long = (self.crease(angle)? - self.start).max(1.0e-9);
        let u = ((s - self.start) / long).clamp(-0.25, 1.0);
        let on = u.max(0.0);
        let share = if self.level_toe {
            on * on * (3.0 - 2.0 * on)
        } else {
            u * (2.0 - on)
        };
        let radius = self.bend.radius + self.rise * self.wave(angle) * share;
        Some(
            BendSkin {
                radius,
                ..self.bend
            }
            .at(s, angle),
        )
    }
}

/// The line the skins `p` and `q` of two bends out of one base meet in, from the base up to where
/// the higher bend's wall starts, in `steps` equal turns of that bend: `steps + 1` points. `None`
/// where the bends run side by side, or a number is not finite.
#[must_use]
pub fn crease(p: &BendSkin, q: &BendSkin, steps: u32) -> Option<Vec<[f64; 3]>> {
    if steps == 0 {
        return None;
    }
    let high = if p.top() < q.top() { q } else { p };
    let points: Vec<[f64; 3]> = (0..=steps)
        .map(|k| {
            let round = high.turn * f64::from(k) / f64::from(steps);
            let level = high.radius * (1.0 - round.det_cos());
            // on `p`'s skin at that level, as far along its axis as `q`'s skin stands there
            let out = p.out(level);
            Some(p.place(p.to(q, out, level)?, out, p.radius - level))
        })
        .collect::<Option<_>>()?;
    points
        .iter()
        .flatten()
        .all(|x| x.is_finite())
        .then_some(points)
}

/// How far a bend whose unit axis is `axis` runs on past the corner to the mitre between it and
/// another bend alike, for each millimetre its skin stands out from the base's edge: 1 at a square
/// corner, the cotangent of half the base's angle at any other. `alongs`: the unit ways along the
/// base away from each bend, its own first. `None` where the bends run side by side.
#[must_use]
pub fn mitre_lean(axis: [f64; 3], alongs: [[f64; 3]; 2]) -> Option<f64> {
    let [own, other] = alongs;
    let across = dot(axis, other).abs();
    (across > 1.0e-9).then(|| (1.0 - dot(own, other)) / across)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: [f64; 3] = [0.0, 0.0, 1.0];

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0e-9)
    }

    /// The corner at the origin of a base on z 0 whose bends rise from it: one along x, its base
    /// towards +y, one along the edge at `plan` radians from x.
    fn corner(plan: f64, radii: [f64; 2], turn: f64) -> [BendSkin; 2] {
        let (sin, cos) = (plan.det_sin(), plan.det_cos());
        let bend = |axis, along, radius| BendSkin {
            origin: [0.0, 0.0, radius],
            axis,
            along,
            down: UP.map(|x| -x),
            radius,
            turn,
        };
        [
            bend([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], radii[0]),
            bend([-cos, -sin, 0.0], [sin, -cos, 0.0], radii[1]),
        ]
    }

    /// Two bends of 4 that turn 60 degrees at a square corner: from the origin to where the walls
    /// start, 4 sin 60 out both ways and 4 - 4 cos 60 up, halfway round 2 out and 4 - 4 cos 30 up.
    #[test]
    fn two_bends_alike_meet_over_the_corner_s_diagonal() {
        let turn = std::f64::consts::FRAC_PI_3;
        let [p, q] = corner(std::f64::consts::FRAC_PI_2, [4.0, 4.0], turn);
        let line = crease(&p, &q, 2).unwrap();
        let (far, up) = (12.0_f64.sqrt(), 4.0 - 12.0_f64.sqrt());
        assert!(near(line[0], [0.0; 3]), "{line:?}");
        assert!(near(line[1], [-2.0, -2.0, up]), "{line:?}");
        assert!(near(line[2], [-far, -far, 2.0]), "{line:?}");
        assert!(near(p.at(0.0, turn), [0.0, -far, 2.0]));
    }

    /// Bends of 4 and 6 through a quarter turn: past the smaller one's 4 its wall goes on straight
    /// up, so the line ends 6 up, 6 out from the larger bend and 4 from the smaller.
    #[test]
    fn a_smaller_bend_s_wall_carries_the_line_on() {
        let square = std::f64::consts::FRAC_PI_2;
        let [p, q] = corner(square, [4.0, 6.0], square);
        for line in [crease(&p, &q, 16).unwrap(), crease(&q, &p, 16).unwrap()] {
            assert!(
                near(line[0], [0.0; 3]) && near(line[16], [-6.0, -4.0, 6.0]),
                "{line:?}"
            );
        }
    }

    /// Over a bend of 4 that runs on to one of 6, 0.5 off: halfway round, 4 - 4 cos 45 = 1.17157 up, the one of 6
    /// stands sqrt(36 - 4.82843^2) = 3.56185 out, times 4.5 / 4 for the face itself; there it is 4.5 from the
    /// axis, half of that run on 4 + 0.5 x 0.75. Flush where it starts, at the base and at the wall. Behind its start
    /// it runs on by 2 x 0.5 for each run, a quarter of one at most: 4 - 0.25; level there, it stays flush.
    #[test]
    fn a_face_stands_highest_halfway_round_the_crease() {
        let square = std::f64::consts::FRAC_PI_2;
        let [p, q] = corner(square, [4.0, 6.0], square);
        let face = CrownedSkin {
            bend: p,
            next: q,
            start: 0.0,
            rise: 0.5,
            level_toe: false,
        };
        let half = square / 2.0;
        let crease = face.crease(half).unwrap();
        assert!((crease - 3.561_85 * 1.125).abs() < 1.0e-4, "{crease}");
        let far = |s: f64, angle: f64| {
            let [_, y, z] = face.at(s, angle).unwrap();
            (y * y + (z - 4.0) * (z - 4.0)).sqrt()
        };
        assert!((far(crease, half) - 4.5).abs() < 1.0e-9 && (far(9.0, half) - 4.5).abs() < 1.0e-9);
        assert!((far(crease / 2.0, half) - 4.375).abs() < 1.0e-9);
        for (s, angle) in [(0.0, half), (-3.0, 0.0), (2.0, 0.0), (2.0, square)] {
            assert!((far(s, angle) - 4.0).abs() < 1.0e-9, "{s}, {angle}");
        }
        assert!((far(-crease / 10.0, half) - 3.9).abs() < 1.0e-9);
        assert!((far(-3.0, half) - 3.75).abs() < 1.0e-9);
        let soft = CrownedSkin {
            level_toe: true,
            ..face
        };
        assert!(
            (far(0.0, half) - 4.0).abs() < 1.0e-9
                && soft.at(crease / 10.0, half) != face.at(crease / 10.0, half)
                && soft.at(-3.0, half) == soft.at(0.0, half).map(|[x, y, z]| [x + 3.0, y, z])
        );
    }

    /// The cotangent of half the base's angle: of 45, 60 and 30 degrees.
    #[test]
    fn the_mitre_leans_by_half_the_corner_s_angle() {
        let third = std::f64::consts::FRAC_PI_3;
        let root = 3.0_f64.sqrt();
        for (plan, want) in [(1.5 * third, 1.0), (2.0 * third, 1.0 / root), (third, root)] {
            let [p, q] = corner(plan, [4.0, 4.0], third);
            for (own, other) in [(&p, &q), (&q, &p)] {
                let lean = mitre_lean(own.axis, [own.along, other.along]).unwrap();
                assert!((lean - want).abs() < 1.0e-9, "{plan}: {lean}");
            }
        }
        assert!(mitre_lean([1.0, 0.0, 0.0], [[0.0, 1.0, 0.0]; 2]).is_none());
    }

    /// At a corner of 120 degrees the line lies over the bisector: 4 out from both bends' edges,
    /// 4 cot 60 past the corner along x. Side by side they meet nowhere.
    #[test]
    fn a_corner_that_is_not_square_meets_over_its_bisector() {
        let square = std::f64::consts::FRAC_PI_2;
        let [p, q] = corner(2.0 * std::f64::consts::FRAC_PI_3, [4.0, 4.0], square);
        let line = crease(&p, &q, 4).unwrap();
        assert!(
            near(line[4], [-4.0 / 3.0_f64.sqrt(), -4.0, 4.0]),
            "{line:?}"
        );
        assert!(crease(&p, &p, 4).is_none());
    }
}
