//! The foot of a round part on a flat face: a cone that stands square on it, or a ball that it cuts off. The foot is a
//! circle. In the half plane through the axis (`x` up from the face, `y` out from the axis) the wall is one straight line or
//! one arc, and a leg of a given length up the wall ends at one place. A weld bead round such a part is that section turned
//! round the axis.
//!
//! Every function takes plain values and returns a value, or `None` on input that is no such foot; none panics.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::det::{self, DetMath};
use crate::vector::{add, cross, dot, scaled, sub, unit};

type P3 = [f64; 3];

/// A length (mm) or an angle (radians) under this is none.
const LEAST: f64 = 1e-6;

/// The wall that rises from the foot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoundWall {
    /// A cone's.
    Cone {
        /// How much its radius grows for each unit up from the face, negative where it narrows.
        grow: f64,
    },
    /// A ball's.
    Ball {
        /// The ball's radius.
        radius: f64,
        /// How far its middle lies up from the face, negative under it.
        up: f64,
    },
}

/// A round foot on a flat face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundFoot {
    /// Where the axis meets the face.
    pub centre: P3,
    /// The unit way up from the face, along the axis.
    pub up: P3,
    /// Two unit ways in the face, square to each other.
    pub across: [P3; 2],
    /// The radius of the foot.
    pub radius: f64,
    /// What rises from it.
    pub wall: RoundWall,
}

impl RoundFoot {
    fn new(centre: P3, up: P3, radius: f64, wall: RoundWall) -> Option<Self> {
        let y = unit(cross(up, [1.0, 0.0, 0.0])).or_else(|| unit(cross(up, [0.0, 1.0, 0.0])))?;
        (radius > LEAST).then_some(Self {
            centre,
            up,
            across: [y, cross(up, y)],
            radius,
            wall,
        })
    }

    /// The foot of the cone with the apex `apex`, the unit `axis` from there into it and the half angle `half`, on the flat
    /// face through `on` with the unit normal `up`. `None` for a cone that does not stand square on the face, one that is
    /// a cylinder or flat, and a face that meets the other side of the apex.
    #[must_use]
    pub fn of_cone(apex: P3, axis: P3, half: f64, on: P3, up: P3) -> Option<Self> {
        let (square, tan) = (dot(axis, up), half.det_tan());
        if square.abs() < 1.0 - 1e-6 || !(half > LEAST && half < FRAC_PI_2 - LEAST) {
            return None;
        }
        let centre = add(apex, scaled(axis, dot(sub(on, apex), up) / square));
        let along = dot(sub(centre, apex), axis);
        if along <= LEAST {
            return None;
        }
        Self::new(
            centre,
            up,
            along * tan,
            RoundWall::Cone { grow: square * tan },
        )
    }

    /// The foot of the ball about `middle` with `radius` on the flat face through `on` with the unit normal `up`. `None`
    /// where the face passes the ball by.
    #[must_use]
    pub fn of_ball(middle: P3, radius: f64, on: P3, up: P3) -> Option<Self> {
        let off = dot(sub(middle, on), up);
        if radius <= LEAST || off.abs() >= radius - LEAST {
            return None;
        }
        let foot = (radius * radius - off * off).sqrt();
        Self::new(
            sub(middle, scaled(up, off)),
            up,
            foot,
            RoundWall::Ball { radius, up: off },
        )
    }

    /// Whether `normal`, the wall's at its place `at`, looks away from the axis, as the outside of a solid part does and the
    /// hollow of a bore does not.
    #[must_use]
    pub fn looks_out(&self, at: P3, normal: P3) -> bool {
        let out = sub(at, self.centre);
        dot(normal, sub(out, scaled(self.up, dot(out, self.up)))) > 0.0
    }

    /// The cosine of the angle between the face and the wall, outside the part, at the foot.
    #[must_use]
    pub fn cosine(&self) -> f64 {
        match self.wall {
            RoundWall::Cone { grow } => grow / det::hypot(1.0, grow),
            RoundWall::Ball { radius, up } => (up / radius).clamp(-1.0, 1.0),
        }
    }

    /// The angle between the face and the wall, outside the part, at the foot (radians).
    #[must_use]
    pub fn angle(&self) -> f64 {
        match self.wall {
            RoundWall::Cone { grow } => 1.0_f64.det_atan2(grow),
            RoundWall::Ball { .. } => self.cosine().det_acos(),
        }
    }

    /// The angle between the face and a straight leg `long` from the foot up the wall ([`Self::leg_end`]), outside the part
    /// (radians): [`Self::angle`] up a cone, and half the leg's arc more on a ball, whose chord leans back from the tangent at the
    /// foot. With a leg on the face it makes the triangle whose height is a weld's throat.
    #[must_use]
    pub fn leg_angle(&self, long: f64) -> f64 {
        match self.wall {
            RoundWall::Cone { .. } => self.angle(),
            RoundWall::Ball { radius, .. } => {
                self.angle() + (long / (2.0 * radius)).clamp(-1.0, 1.0).det_asin()
            }
        }
    }

    /// The length of the foot, all the way round.
    #[must_use]
    pub fn length(&self) -> f64 {
        TAU * self.radius
    }

    /// How far off the axis the wall lies `up` from the face. `None` past a ball's top.
    #[must_use]
    pub fn wall_at(&self, up: f64) -> Option<f64> {
        match self.wall {
            RoundWall::Cone { grow } => Some(self.radius + grow * up),
            RoundWall::Ball { radius, up: middle } => {
                let left = radius * radius - (up - middle) * (up - middle);
                (left >= 0.0).then(|| left.sqrt())
            }
        }
    }

    /// The place on the wall, `[up, out]`, where a straight leg `long` from the foot ends: along a cone's wall, and across
    /// a ball's as a chord. `None` for a leg that ends on the axis or under the face, and a chord longer than the ball.
    #[must_use]
    pub fn leg_end(&self, long: f64) -> Option<[f64; 2]> {
        let [up, out] = match self.wall {
            RoundWall::Cone { grow } => {
                let up = long * self.angle().det_sin();
                [up, self.radius + grow * up]
            }
            RoundWall::Ball { radius, up } => {
                if !(long > 0.0 && long < 2.0 * radius) {
                    return None;
                }
                // the ball's normal at the foot, and the chord: the tangent there, turned in by half the arc's angle
                let normal = [-up / radius, self.radius / radius];
                let sin = long / (2.0 * radius);
                let cos = (1.0 - sin * sin).sqrt();
                let way = [
                    cos * normal[1] - sin * normal[0],
                    -cos * normal[0] - sin * normal[1],
                ];
                [long * way[0], self.radius + long * way[1]]
            }
        };
        (up > LEAST && out > LEAST).then_some([up, out])
    }

    /// The unit way back down the wall to the foot from the place `from` on it, both `[up, out]`: straight down a cone's, and
    /// along the tangent of a ball's, which bulges out past the chord there.
    #[must_use]
    pub fn way_down(&self, from: [f64; 2]) -> [f64; 2] {
        match self.wall {
            RoundWall::Cone { grow } => {
                let long = det::hypot(1.0, grow);
                [-1.0 / long, -grow / long]
            }
            RoundWall::Ball { radius, up } => [-from[1] / radius, (from[0] - up) / radius],
        }
    }

    /// The arc of a ball's wall from its place `from` (`[up, out]`) down to the foot: where it starts and how far it turns
    /// (radians) about the ball's middle, which lies `up` on the axis. `None` for a cone, whose wall is straight.
    #[must_use]
    pub fn arc_down(&self, from: [f64; 2]) -> Option<[f64; 2]> {
        let RoundWall::Ball { up, .. } = self.wall else {
            return None;
        };
        let start = from[1].det_atan2(from[0] - up);
        let turn = self.radius.det_atan2(-up) - start;
        // (the shorter way round)
        let turn = if turn > PI {
            turn - TAU
        } else if turn <= -PI {
            turn + TAU
        } else {
            turn
        };
        Some([start, turn])
    }

    /// The place at `angle` round the circle of `radius` about the axis, `up` from the face.
    #[must_use]
    pub fn round(&self, angle: f64, radius: f64, up: f64) -> P3 {
        let [y, z] = self.across;
        let out = add(scaled(y, angle.det_cos()), scaled(z, angle.det_sin()));
        add(self.centre, add(scaled(self.up, up), scaled(out, radius)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: P3 = [0.0, 0.0, 1.0];

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9 * b.abs().max(1.0)
    }

    /// A cone 40 wide at its foot and 20 wide 50 up, its apex 100 up: it narrows by 0.2 per unit, the angle outside is
    /// 90 degrees and `atan 0.2`, and a leg of `sqrt(1 + 0.2²)` ends 1 up and 0.2 in.
    #[test]
    fn a_cone_s_foot_its_angle_and_a_leg_up_it() {
        let half = 0.2_f64.det_atan2(1.0);
        let foot = RoundFoot::of_cone(
            [5.0, 7.0, 108.0],
            [0.0, 0.0, -1.0],
            half,
            [90.0, 0.0, 8.0],
            UP,
        )
        .unwrap();
        assert!(
            near(foot.radius, 20.0)
                && foot
                    .centre
                    .iter()
                    .zip([5.0, 7.0, 8.0])
                    .all(|(a, b)| near(*a, b))
        );
        assert!(
            near(foot.angle(), FRAC_PI_2 + half) && near(foot.cosine(), foot.angle().det_cos())
        );
        assert!(near(foot.leg_angle(9.0), foot.angle()) && near(foot.length(), 40.0 * PI));
        let [up, out] = foot.leg_end(1.04_f64.sqrt()).unwrap();
        assert!(near(up, 1.0) && near(out, 19.8) && near(foot.wall_at(1.0).unwrap(), 19.8));
        let [down, outward] = foot.way_down([up, out]).map(|x| x * 1.04_f64.sqrt());
        assert!(near(down, -1.0) && near(outward, 0.2), "down the leg");
        assert!(
            foot.looks_out([25.0, 7.0, 8.0], [1.0, 0.0, 0.2])
                && !foot.looks_out([25.0, 7.0, 8.0], [-1.0, 0.0, -0.2])
        );
        assert!(foot.arc_down([up, out]).is_none(), "its wall is straight");
    }

    /// A ball of 70 on a foot of 60, cut off over its middle (121 degrees outside) and under it (59): the end of a leg lies on the
    /// ball, as far from the foot as the leg is long, and the arc from there ends at the foot.
    #[test]
    fn a_ball_s_foot_and_the_chord_of_a_leg() {
        let off = 1300.0_f64.sqrt();
        for up in [-off, 0.0, off] {
            let foot = RoundFoot::of_ball([1.0, 2.0, 8.0 + up], 70.0, [0.0, 0.0, 8.0], UP).unwrap();
            assert!(
                near(foot.radius, (4900.0 - up * up).sqrt())
                    && near(foot.angle(), (up / 70.0).det_acos())
            );
            let [x, y] = foot.leg_end(6.0).unwrap();
            assert!(near(det::hypot(x - up, y), 70.0), "on the ball");
            assert!(
                near(det::hypot(x, y - foot.radius), 6.0),
                "as long as asked"
            );
            assert!(near(foot.wall_at(x).unwrap(), y));
            // (the leg's own angle, off the way straight up from the foot)
            let leans = (y - foot.radius).det_atan2(x);
            assert!(near(foot.leg_angle(6.0), FRAC_PI_2 - leans));
            // down the ball again: square to its radius, and off the leg by half the arc's angle
            let [down, out] = foot.way_down([x, y]);
            assert!(near(down * (x - up) + out * y, 0.0) && near(det::hypot(down, out), 1.0));
            let back = -(down * x + out * (y - foot.radius)) / 6.0;
            assert!(near(back, (1.0 - 9.0 / 4900.0_f64).sqrt()), "{back}");
            let [start, turn] = foot.arc_down([x, y]).unwrap();
            let end = start + turn;
            assert!(
                near(up + 70.0 * end.det_cos(), 0.0) && near(70.0 * end.det_sin(), foot.radius),
                "down to the foot"
            );
            assert!(
                near(70.0 * 2.0 * (turn.abs() / 2.0).det_sin(), 6.0),
                "the short way"
            );
        }
    }

    #[test]
    fn what_is_no_round_foot_is_none() {
        let half = 0.2;
        let cone = |axis: P3, half: f64, z: f64| {
            RoundFoot::of_cone([0.0, 0.0, 100.0], axis, half, [0.0, 0.0, z], UP)
        };
        assert!(cone([0.0, 0.0, -1.0], half, 0.0).is_some());
        assert!(
            cone([0.0, 0.0, -1.0], half, 150.0).is_none(),
            "the other side of the apex"
        );
        assert!(
            cone([0.1_f64.det_sin(), 0.0, -0.1_f64.det_cos()], half, 0.0).is_none(),
            "it leans"
        );
        assert!(
            cone([0.0, 0.0, -1.0], 0.0, 0.0).is_none()
                && cone([0.0, 0.0, -1.0], FRAC_PI_2, 0.0).is_none()
        );
        assert!(cone([0.0, 0.0, -1.0], f64::NAN, 0.0).is_none());
        let ball = |r: f64, z: f64| RoundFoot::of_ball([0.0, 0.0, z], r, [0.0; 3], UP);
        assert!(ball(5.0, 5.0).is_none() && ball(5.0, -7.0).is_none() && ball(0.0, 0.0).is_none());
        let foot = ball(5.0, 0.0).unwrap();
        assert!(
            foot.leg_end(10.0).is_none()
                && foot.leg_end(0.0).is_none()
                && foot.leg_end(f64::NAN).is_none()
        );
        assert!(foot.wall_at(5.1).is_none());
    }

    #[test]
    fn a_place_round_the_foot() {
        let foot = RoundFoot::of_ball([1.0, 2.0, 8.0], 5.0, [0.0, 0.0, 8.0], UP).unwrap();
        for k in 0..8 {
            let [x, y, z] = foot.round(TAU * f64::from(k) / 8.0, 6.0, 3.0);
            assert!(near(det::hypot(x - 1.0, y - 2.0), 6.0) && near(z, 11.0));
        }
    }
}
