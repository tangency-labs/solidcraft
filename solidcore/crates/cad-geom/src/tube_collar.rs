//! The sections of a ring laid round the foot of a tube whose joint changes from place to place: the tube's outline and the
//! places beside it, the ring's face from its toe on the tube to its toe on the other part, and curves round it through both.
//!
//! A section is drawn with x the way out of the tube's outside and y down along the tube.

use std::f64::consts::PI;

use cad_values::{Loop2, Seg2, Vec2, Vec3};

use crate::blended_curve;
use crate::profile::Seg2Geom;
use crate::vec_geom::Vec2Geom;

/// Pieces of a curve over half a turn, and how long one is along a straight side (mm).
const HALF_TURN: f64 = 24.0;
const STRAIGHT: f64 = 3.0;
/// The most pieces along one side.
const MOST: f64 = 64.0;
/// The step along a side its curves' rates are read over (its share of the side).
const STEP: f64 = 1e-3;
/// How far a toe lies in the metal under it (mm), so that no edge of the ring runs along a part's skin.
const SUNK: f64 = 0.005;

/// A tube's outline, counter-clockwise, side by side.
#[derive(Clone, Debug)]
pub struct TubeOutline {
    /// Each side, and how far a line beside it runs on past its start and its end for each mm it lies out (a mitre).
    sides: Vec<(Seg2, [f64; 2])>,
}

impl TubeOutline {
    /// The outline `outer`. `None` where a corner of it folds back.
    #[must_use]
    pub fn new(outer: &Loop2) -> Option<Self> {
        let whole = |seg: &Seg2| match seg {
            Seg2::Arc { sweep, .. } if sweep.abs() > 1.01 * PI => {
                let (a, b) = seg.split_at(0.5);
                vec![a, b]
            }
            other => vec![*other],
        };
        let segs: Vec<Seg2> = outer.segs.iter().flat_map(whole).collect();
        let before = segs.iter().cycle().skip(segs.len().saturating_sub(1));
        let mitres = before.zip(&segs).map(|(before, after)| {
            let before = before.end_tangent().normalized()?;
            let after = after.start_tangent().normalized()?;
            let open = 1.0 + before.dot(after);
            (open > 0.1).then(|| before.cross(after) / open)
        });
        let mitres: Vec<f64> = mitres.collect::<Option<_>>()?;
        let turns = mitres.iter().zip(mitres.iter().cycle().skip(1));
        let sides = segs
            .iter()
            .zip(turns)
            .map(|(seg, (first, last))| (*seg, [*first, *last]));
        Some(Self {
            sides: sides.collect(),
        })
    }

    /// How many sides it has.
    #[must_use]
    pub fn sides(&self) -> usize {
        self.sides.len()
    }

    /// The least radius of its rounded corners; infinite with none.
    #[must_use]
    pub fn least_round(&self) -> f64 {
        let round = |(seg, _): &(Seg2, [f64; 2])| match seg {
            Seg2::Arc { radius, sweep, .. } if *sweep > 0.0 => Some(*radius),
            _ => None,
        };
        self.sides
            .iter()
            .filter_map(round)
            .fold(f64::INFINITY, f64::min)
    }

    /// The place `out` mm outside side `side` (inside it where negative), at the share `u` of it.
    #[must_use]
    pub fn beside(&self, side: usize, u: f64, out: f64) -> Option<Vec2> {
        let (seg, [first, last]) = self.sides.get(side)?;
        let along = seg.derivative(u).normalized()?;
        Some(seg.point_at(u) - along.perp() * out + along * (out * (last * u - first * (1.0 - u))))
    }

    /// The curves along side `side` through the points `at` gives for a share of it: each in cubic pieces, its control points
    /// end to end. `None` where `at` gives none, or not the same number everywhere.
    pub fn curves(
        &self,
        side: usize,
        at: &dyn Fn(f64) -> Option<Vec<Vec3>>,
    ) -> Option<Vec<Vec<Vec3>>> {
        let pieces = match &self.sides.get(side)?.0 {
            Seg2::Arc { sweep, .. } => sweep.abs() * HALF_TURN / PI,
            other => other.length() / STRAIGHT,
        };
        let pieces = (pieces - 1e-9).ceil().clamp(1.0, MOST);
        let mut curves: Vec<Vec<Vec3>> = at(0.0)?.into_iter().map(|p| vec![p]).collect();
        // the points at `u`, and a third of a piece on from there, read towards the side's own middle
        let read = |u: f64| {
            let step = if u < 0.5 { STEP } else { -STEP };
            let (here, near, far) = (at(u)?, at(u + step)?, at(u + 2.0 * step)?);
            let same = [here.len(), near.len(), far.len()] == [curves.len(); 3];
            let arm = 1.0 / (6.0 * step * pieces);
            let arms = here.iter().zip(&near).zip(&far);
            let arms = arms.map(|((&a, &b), &c)| (b * 4.0 - a * 3.0 - c) * arm);
            same.then(|| (arms.collect::<Vec<Vec3>>(), here.clone()))
        };
        let knots: Vec<(Vec<Vec3>, Vec<Vec3>)> = (0..=pieces as usize)
            .map(|k| read(k as f64 / pieces))
            .collect::<Option<_>>()?;
        for ends in knots.windows(2) {
            let [(leave, from), (arrive, to)] = ends else {
                continue;
            };
            let (starts, ends) = (from.iter().zip(leave), to.iter().zip(arrive));
            for (curve, ((&a, &on), (&b, &back))) in curves.iter_mut().zip(starts.zip(ends)) {
                curve.extend([a + on, b - back, b]);
            }
        }
        Some(curves)
    }
}

/// Where a ring's face ends, and how high it stands.
#[derive(Clone, Copy, Debug)]
pub struct CollarFace {
    /// Its toes: on the tube, and on the other part.
    pub toes: [Vec2; 2],
    /// The other part's slope at its toe (down for each mm out).
    pub slope: f64,
    /// How high its middle stands over the line between its toes; how deep it dips where negative. Not read where blended.
    pub height: f64,
    /// It leaves each skin along it, one curve that turns one way all along.
    pub blended: bool,
}

impl CollarFace {
    /// Its points from the toe on the tube to the one on the other part, `strips` between them; each toe a little in the metal
    /// it lies on.
    #[must_use]
    pub fn points(&self, strips: usize) -> Option<Vec<Vec2>> {
        let [a, b] = self.toes;
        let share = |k: usize, of: usize| k as f64 / of as f64;
        let mut points: Vec<Vec2> = if self.blended {
            // (along the tube, and along the other part)
            let (down, out) = (Vec2::new(0.0, 1.0), Vec2::new(1.0, self.slope));
            let curve = blended_curve::curve((a, down), (b, out))?;
            (0..=strips)
                .map(|k| curve.point_at(share(k, strips)))
                .collect()
        } else {
            let out = (b - a).normalized()?.perp() * -self.height;
            (0..=strips)
                .map(|k| share(k, strips))
                .map(|v| a + (b - a) * v + out * (4.0 * v * (1.0 - v)))
                .collect()
        };
        points.first_mut()?.x -= SUNK;
        points.last_mut()?.y += SUNK;
        Some(points)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// A square of 40 with corners rounded 5 has 8 sides; 2 mm outside its flat side (y = -20) lies y = -22, and the corner's
    /// arc is 7 round. Sharp, the line 2 mm outside runs on to the mitre: from x = -22 to 22.
    #[test]
    fn places_beside_an_outline_meet_at_its_corners() {
        let at = |x: f64, y: f64| Vec2::new(x, y);
        let sharp = [
            at(-20.0, -20.0),
            at(20.0, -20.0),
            at(20.0, 20.0),
            at(-20.0, 20.0),
        ];
        let segs = (0..4).map(|k| Seg2::Line {
            a: sharp[k],
            b: sharp[(k + 1) % 4],
        });
        let square = TubeOutline::new(&Loop2 {
            segs: segs.collect(),
        })
        .unwrap();
        let [a, b] = [0.0, 1.0].map(|u| square.beside(0, u, 2.0).unwrap());
        assert!(a.dist(at(-22.0, -22.0)) < 1e-12 && b.dist(at(22.0, -22.0)) < 1e-12);
        assert!(b.dist(square.beside(1, 0.0, 2.0).unwrap()) < 1e-12);
        assert!(square.least_round().is_infinite());
        let turn = std::f64::consts::TAU;
        let circle = TubeOutline::new(&Loop2 {
            segs: vec![Seg2::Arc {
                center: at(0.0, 0.0),
                radius: 5.0,
                start: 0.0,
                sweep: turn,
            }],
        })
        .unwrap();
        assert_eq!((circle.sides(), circle.least_round()), (2, 5.0));
        // round it 2 mm outside: radius 7, in 24 cubic pieces, nowhere 1e-5 off
        let round = |u: f64| {
            let p = circle.beside(0, u, 2.0)?;
            Some(vec![Vec3::new(p.x, p.y, 0.0)])
        };
        let curve = circle.curves(0, &round).unwrap().remove(0);
        assert_eq!(curve.len(), 3 * 24 + 1);
        for piece in curve.windows(4).step_by(3) {
            let x = (piece[0].x + 3.0 * (piece[1].x + piece[2].x) + piece[3].x) / 8.0;
            let y = (piece[0].y + 3.0 * (piece[1].y + piece[2].y) + piece[3].y) / 8.0;
            assert!((x.det_hypot(y) - 7.0).abs() < 1e-5, "{x} {y}");
        }
    }

    /// A face 1 high over a groove from 10 to 14 down a tube on a level plate: convex its middle stands at x = 1, concave at
    /// x = -1. Blended from y = 8 to 2 out on the plate it is the quarter of an ellipse 2 by 6 about (2, 8), tangent to both,
    /// its middle at (2 - √2, 8 + 6/√2), and it turns one way all along.
    #[test]
    fn a_collars_face_stands_as_high_as_asked() {
        let face = |toes: [Vec2; 2], height: f64, blended: bool| {
            let face = CollarFace {
                toes,
                slope: 0.0,
                height,
                blended,
            };
            face.points(12).unwrap()
        };
        for height in [1.0, -1.0] {
            let points = face([Vec2::new(0.0, 10.0), Vec2::new(0.0, 14.0)], height, false);
            assert_eq!(points.len(), 13);
            assert!(
                points[6].dist(Vec2::new(height, 12.0)) < 1e-12,
                "{points:?}"
            );
        }
        let run = face([Vec2::new(0.0, 8.0), Vec2::new(2.0, 14.0)], 1.0, true);
        let root = 2.0_f64.sqrt();
        assert!(
            run[6].dist(Vec2::new(2.0 - root, 8.0 + 6.0 / root)) < 1e-12,
            "{run:?}"
        );
        // (the toes themselves lie in the metal)
        let turns = |p: &[Vec2]| (p[1] - p[0]).cross(p[2] - p[1]) < 0.0;
        assert!(run[1..12].windows(3).all(turns), "{run:?}");
        assert!((run[0].x + SUNK).abs() < 1e-12 && (run[12].y - 14.0 - SUNK).abs() < 1e-12);
    }
}
