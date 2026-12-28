//! The rounded corner three bends alike meet in, an eighth of a ball, under a crowned or hollow face.
//! Points and directions are `[x, y, z]`, lengths plain numbers.

use crate::vector::{add, cross, dot, scaled, unit};

/// The eighth of a ball between the ways `axes`, its skin raised by `rise` in its middle (below 0:
/// lowered) and by nothing along its three edges.
#[derive(Clone, Copy, Debug)]
pub struct BallCorner {
    /// The ball's middle.
    pub center: [f64; 3],
    /// The unit ways from there to its three corners, square to each other.
    pub axes: [[f64; 3]; 3],
    /// The ball's radius.
    pub radius: f64,
    /// How far the skin stands off the ball in the middle.
    pub rise: f64,
    /// Whether it leaves the three edges level with the ball, else at an angle.
    pub level: bool,
}

impl BallCorner {
    /// How far from the middle [`BallCorner::at`] is asked, both ways, to go past all three edges:
    /// a corner lies at tan(54.74 / 2 degrees) = 0.5176.
    pub const REACH: f64 = 0.6;

    /// The highest crown a ball of `radius` bears: half as high as it is long, square to the edge, from
    /// an edge's middle to the ball's, radius x sin 35.26 degrees = radius / root 3. Higher is a spike.
    #[must_use]
    pub fn highest(radius: f64) -> f64 {
        radius / 12.0_f64.sqrt()
    }

    /// The skin's point at `a` and `b` on the plane that touches the ball in its middle (seen from the
    /// point across, as in a stereographic map). `None` where the three ways span no corner.
    #[must_use]
    pub fn at(&self, a: f64, b: f64) -> Option<[f64; 3]> {
        let [x, y, z] = self.axes;
        let middle = unit(add(x, add(y, z)))?;
        let beside = unit(cross(z, middle))?;
        let up = cross(middle, beside);
        let far = a * a + b * b;
        let way = add(
            scaled(middle, 1.0 - far),
            add(scaled(beside, 2.0 * a), scaled(up, 2.0 * b)),
        );
        let way = scaled(way, 1.0 / (1.0 + far));
        // 1 in the middle, 0 along each edge
        let share = 27.0_f64.sqrt() * dot(way, x) * dot(way, y) * dot(way, z);
        let share = if self.level {
            share * share.abs()
        } else {
            share
        };
        let radius = self.radius + self.rise * share;
        Some(add(self.center, scaled(way, radius)))
    }

    /// The metal the raised skin adds to the eighth of a ball: the third of its radius cubed over all
    /// its ways, with the share's means over them.
    #[must_use]
    pub fn added(&self) -> f64 {
        let pi = std::f64::consts::PI;
        // the integrals of share, its square and its cube: 27^(n/2) times that of (x y z)^n, which is
        // 1/8, pi/210 and 1/480; for the squared share those of the powers 2, 4 and 6
        let [one, two, three] = if self.level {
            [
                27.0 * pi / 210.0,
                729.0 * pi / 10010.0,
                19683.0 * pi * 5.0 / 1_939_938.0,
            ]
        } else {
            [
                27.0_f64.sqrt() / 8.0,
                27.0 * pi / 210.0,
                27.0 * 27.0_f64.sqrt() / 480.0,
            ]
        };
        let (r, h) = (self.radius, self.rise);
        h * (r * r * one + h * (r * two + h * three / 3.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// A ball of 6 between -x, -y and z, 0.5 higher in its middle: 6.5 there, 6 at a corner, 54.74
    /// degrees round (tan of half of it on the map), and 6 halfway along an edge, 35.26 round.
    #[test]
    fn the_crown_runs_out_along_the_three_edges() {
        let axes = [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]];
        let near = |a: Option<[f64; 3]>, b: [f64; 3]| {
            a.is_some_and(|a| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0e-9))
        };
        for level in [false, true] {
            let ball = BallCorner {
                center: [6.0; 3],
                axes,
                radius: 6.0,
                rise: 0.5,
                level,
            };
            let (long, half) = (6.5 / 3.0_f64.sqrt(), 6.0 * std::f64::consts::FRAC_1_SQRT_2);
            assert!(near(
                ball.at(0.0, 0.0),
                [6.0 - long, 6.0 - long, 6.0 + long]
            ));
            let on = |cos: f64| (cos.det_acos() / 2.0).det_tan();
            let (corner, edge) = (on(1.0 / 3.0_f64.sqrt()), on((2.0_f64 / 3.0).sqrt()));
            assert!(corner < BallCorner::REACH);
            assert!(near(ball.at(0.0, corner), [6.0, 6.0, 12.0]));
            assert!(near(ball.at(0.0, -edge), [6.0 - half, 6.0 - half, 6.0]));
        }
        assert!(
            BallCorner {
                center: [0.0; 3],
                axes: [[0.0; 3]; 3],
                radius: 6.0,
                rise: 0.5,
                level: false
            }
            .at(0.0, 0.0)
            .is_none()
        );
    }

    /// As a crown between two bends, half as high as its run: a ball of 6 bears root 3.
    #[test]
    fn a_crown_is_half_as_high_as_its_run() {
        assert!((BallCorner::highest(6.0) - 3.0_f64.sqrt()).abs() < 1.0e-12);
    }

    /// Worked out apart, the integral of ((6 + h share)³ - 6³) / 3 over the eighth of all ways:
    /// 36 h 0.64952 + 6 h² 0.40392 + h³ 0.29228 / 3; level 36 h 0.40392 + 6 h² 0.22879 + h³ 0.15938 / 3.
    #[test]
    fn the_metal_a_crown_adds() {
        for (rise, level, want) in [
            (0.5, false, 12.3094),
            (-0.5, false, -11.0976),
            (0.5, true, 7.6204),
        ] {
            let ball = BallCorner {
                center: [0.0; 3],
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                radius: 6.0,
                rise,
                level,
            };
            assert!((ball.added() - want).abs() < 1.0e-3, "{}", ball.added());
        }
    }
}
