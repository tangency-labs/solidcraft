//! A closed strip laid over two round bars whose edges, the toes, run out on the bars and round off
//! into the strip: where such a toe ends on a round skin, and the arc from there into the strip.

use cad_values::Vec3;

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

/// The step along a toe (its parameter) its direction on the skin is read over.
const STEP: f64 = 1e-3;
/// The step across the strip (its share) its slope is read over.
const SLOPE: f64 = 1e-4;
/// How often the place where the strip takes over is halved in.
const HALVINGS: usize = 32;

/// A round skin, seen from a line along it.
#[derive(Clone, Copy, Debug)]
pub struct RoundSkin {
    /// A point of that line.
    pub crest: Vec3,
    /// The unit axis.
    pub axis: Vec3,
    /// The unit way out of the skin at the line.
    pub up: Vec3,
    /// The radius.
    pub radius: f64,
}

/// Where a toe ends on a round skin.
#[derive(Clone, Copy, Debug)]
pub struct RunOut {
    /// The place.
    pub at: Vec3,
    /// The way out of the skin there.
    pub normal: Vec3,
    /// The way the toe has run there, along the skin.
    pub away: Vec3,
}

impl RoundSkin {
    /// How far along the skin and how far round it from its line `p` lies.
    fn read(&self, p: Vec3) -> [f64; 2] {
        let w = p - self.crest + self.up * self.radius;
        let round = w.dot(self.axis.cross(self.up)).det_atan2(w.dot(self.up));
        [w.dot(self.axis), self.radius * round]
    }

    /// The end of a toe run out `run` from the closed curve `toe` on this skin at `t`: square to the
    /// curve, away from the skin's line's point, as on the skin laid flat. `None` where the curve
    /// stands still.
    #[must_use]
    pub fn run_out(&self, toe: &dyn Fn(f64) -> Vec3, t: f64, run: f64) -> Option<RunOut> {
        let ([x0, y0], [x1, y1]) = (self.read(toe(t - STEP)), self.read(toe(t + STEP)));
        let [x, y] = self.read(toe(t));
        let (dx, dy) = (x1 - x0, y1 - y0);
        let long = (dx * dx + dy * dy).sqrt();
        if long.is_nan() || long <= 0.0 {
            return None;
        }
        let (nx, ny) = (dy / long, -dx / long);
        let turn = if nx * x + ny * y < 0.0 { -1.0 } else { 1.0 };
        let (nx, ny) = (nx * turn, ny * turn);
        let (sin, cos) = ((y + ny * run) / self.radius).det_sin_cos();
        let side = self.axis.cross(self.up);
        let normal = side * sin + self.up * cos;
        Some(RunOut {
            at: self.crest - self.up * self.radius
                + self.axis * (x + nx * run)
                + normal * self.radius,
            normal,
            away: self.axis * nx + (side * cos - self.up * sin) * ny,
        })
    }
}

/// The arc from the `end` of a toe, along its skin there, into the strip `face` (its points across,
/// from the toe itself at 0 to its middle at 0.5): `steps` even pieces' points, and the place of the
/// strip it ends at. `None` where it would reach over the strip's middle.
#[must_use]
pub fn rounded(end: &RunOut, face: &dyn Fn(f64) -> Vec3, steps: usize) -> Option<(Vec<Vec3>, f64)> {
    let back = end.away * -1.0;
    // where the skin's slope at the end and the strip's at `v` come nearest each other: how far that
    // is from the end, how far back from the strip's place, that place, and the corner
    let corner = |v: f64| {
        let q = face(v);
        let ahead = (face(v + SLOPE) - q).normalized()?;
        let w = end.at - q;
        let (b, d, f) = (back.dot(ahead), back.dot(w), ahead.dot(w));
        let square = 1.0 - b * b;
        if square < 1e-12 {
            return None;
        }
        let from_end = (b * f - d) / square;
        Some((from_end, (b * d - f) / square, q, end.at + back * from_end))
    };
    // an arc touches both slopes as far from their corner
    let (from_end, from_place, ..) = corner(0.5 - 2.0 * SLOPE)?;
    if !(from_end > 0.0 && from_place > from_end) {
        return None;
    }
    let (mut low, mut high) = (0.0, 0.5 - 2.0 * SLOPE);
    for _ in 0..HALVINGS {
        let middle = 0.5 * (low + high);
        let (from_end, from_place, ..) = corner(middle)?;
        if from_place < from_end {
            low = middle;
        } else {
            high = middle;
        }
    }
    let v = 0.5 * (low + high);
    let (from_end, _, q, corner) = corner(v)?;
    if from_end.is_nan() || from_end <= 0.0 {
        return None;
    }
    // (a circle's arc as a conic: its corner weighs the cosine of half its turn)
    let weight = 0.5 * end.at.dist(q) / from_end;
    let points = (0..=steps).map(|k| {
        let u = k as f64 / steps as f64;
        let (a, b, c) = ((1.0 - u) * (1.0 - u), 2.0 * u * (1.0 - u) * weight, u * u);
        (end.at * a + corner * b + q * c) * (1.0 / (a + b + c))
    });
    Some((points.collect(), v))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKIN: RoundSkin = RoundSkin {
        crest: Vec3::new(0.0, 0.0, 0.0),
        axis: Vec3::new(1.0, 0.0, 0.0),
        up: Vec3::new(0.0, 0.0, 1.0),
        radius: 10.0,
    };

    /// A ring on a 20 mm bar, 30 degrees round it and as far (5.236) along it: run out 2 along the
    /// bar it ends at 7.236; round it at 30 + 11.459 = 41.459 degrees, 6.6212 across and 2.5057 down,
    /// where the skin goes on down at that slope.
    #[test]
    fn a_toe_runs_out_along_and_round_a_bar_as_worked_out_by_hand() {
        let far = std::f64::consts::PI / 6.0;
        let ring = |t: f64| {
            let (sin, cos) = (far * t.det_sin()).det_sin_cos();
            Vec3::new(10.0 * far * t.det_cos(), -10.0 * sin, 10.0 * cos - 10.0)
        };
        let along = SKIN.run_out(&ring, 0.0, 2.0).unwrap();
        assert!(
            along.at.dist(Vec3::new(7.23599, 0.0, 0.0)) < 1e-4,
            "{along:?}"
        );
        assert!(
            along.away.dist(Vec3::new(1.0, 0.0, 0.0)) < 1e-4,
            "{along:?}"
        );
        let round = SKIN
            .run_out(&ring, std::f64::consts::FRAC_PI_2, 2.0)
            .unwrap();
        assert!(
            round.at.dist(Vec3::new(0.0, -6.6212, -2.5057)) < 1e-3,
            "{round:?}"
        );
        assert!(
            round.away.dist(Vec3::new(0.0, -0.74943, -0.66212)) < 1e-3,
            "{round:?}"
        );
    }

    /// Along a bar a strip rises at 45 degrees from its toe, 6 root 2 = 8.4853 wide. A toe run out 2 turns 45
    /// degrees into it on a circle of 2 / tan 22.5 = 4.8284, meeting it 2 up it (2 of 8.4853); its
    /// middle is 4.8284 (sin 22.5, 1 - cos 22.5) = (1.8478, 0.3675) from its end. Run out 5, past the
    /// strip's middle at 4.2426, it does not fit.
    #[test]
    fn a_toe_rounds_off_into_a_strip_as_worked_out_by_hand() {
        let face = |v: f64| Vec3::new(-6.0 * v, 0.0, 6.0 * v);
        let end = |run: f64| RunOut {
            at: Vec3::new(run, 0.0, 0.0),
            normal: SKIN.up,
            away: SKIN.axis,
        };
        let (points, v) = rounded(&end(2.0), &face, 4).unwrap();
        assert_eq!(points.len(), 5);
        assert!((v - 2.0 / 72.0_f64.sqrt()).abs() < 1e-6, "{v}");
        assert!(points[0].dist(Vec3::new(2.0, 0.0, 0.0)) < 1e-9);
        assert!(
            points[2].dist(Vec3::new(0.1522, 0.0, 0.3675)) < 1e-3,
            "{points:?}"
        );
        assert!(points[4].dist(Vec3::new(-(2.0_f64.sqrt()), 0.0, 2.0_f64.sqrt())) < 1e-5);
        assert!(rounded(&end(5.0), &face, 4).is_none());
    }
}
