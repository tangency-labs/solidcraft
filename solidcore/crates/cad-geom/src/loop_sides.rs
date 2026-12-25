//! Which side of each of its curves a flat loop lies on. Curves that cross bound several loops
//! with the same curves (two circles make a lens and two crescents), and the sides tell them
//! apart whatever their sizes and their order.

use cad_values::{Loop2, Plane, Vec3};

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::profile::Seg2Geom;
use crate::vec_geom::Vec3Geom;

/// The side of a curve that a loop lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopSide {
    /// Toward the centre of a circle or an arc, or on the inner side of a closed curve.
    Inside,
    /// Away from the centre of a circle or an arc, or on the outer side of a closed curve.
    Outside,
    /// Left of the curve as it runs, seen against the loop's plane normal.
    Left,
    /// Right of the curve as it runs, seen against the loop's plane normal.
    Right,
    /// On one side along one part of the curve and on the other along another.
    Both,
}

/// A curve in space by its points in the order it runs, and the centre and unit normal of the
/// circle it lies on, about which it runs counter-clockwise, when they sample one.
#[derive(Clone, Copy, Debug)]
pub struct RunCurve<'a> {
    /// The curve's points.
    pub points: &'a [Vec3],
    /// The centre and the unit normal of its circle.
    pub circle: Option<(Vec3, Vec3)>,
}

impl RunCurve<'_> {
    /// How far `p` lies from the curve, and the way the curve runs where it is nearest. The circle
    /// counts beside the chords, so a point of either is on the curve.
    fn nearest(&self, p: Vec3) -> Option<(f64, Vec3)> {
        let mut best: Option<(f64, Vec3)> = None;
        for (a, b) in self.points.iter().zip(self.points.iter().skip(1)) {
            let run = *b - *a;
            let len2 = run.len2();
            if len2.is_nan() || len2 <= 0.0 {
                continue;
            }
            let t = ((p - *a).dot(run) / len2).clamp(0.0, 1.0);
            let away = p.dist(*a + run * t);
            if best.is_none_or(|(least, _)| away < least) {
                best = Some((away, run));
            }
        }
        let (away, run) = best?;
        let (Some((centre, _)), Some(first), Some(last)) =
            (self.circle, self.points.first(), self.points.last())
        else {
            return Some((away, run));
        };
        // Nearest at one of its ends, it lies past the arc: only the end counts.
        let past = p.dist(*first).min(p.dist(*last)) <= away;
        let off = (p.dist(centre) - first.dist(centre)).abs();
        Some((if past { away } else { away.min(off) }, run))
    }

    /// The normal about which it turns counter-clockwise, `up` or its opposite: its circle's, or
    /// that of a closed curve in a plane with the normal `up`, by the way it turns in going round
    /// once. It turns over with the curve, so a side told by it holds however the figure is turned.
    /// `None` for an open curve, and for one that turns as far one way as the other (an eight).
    fn turns_about(&self, up: Vec3) -> Option<Vec3> {
        if let Some((_, normal)) = self.circle {
            return Some(normal);
        }
        let (first, last) = (self.points.first()?, self.points.last()?);
        let off = |p: &Vec3| (*p - *first).dot(up).abs() > CLOSED;
        if first.dist(*last) > CLOSED || self.points.iter().any(off) {
            return None;
        }
        let pairs = self.points.iter().zip(self.points.iter().skip(1));
        let runs: Vec<Vec3> = pairs
            .map(|(a, b)| *b - *a)
            .filter(|run| run.len() > CLOSED)
            .collect();
        let turned: f64 = runs
            .iter()
            .zip(runs.iter().cycle().skip(1))
            .map(|(a, b)| a.cross(*b).dot(up).det_atan2(a.dot(*b)))
            .sum();
        let rounds = (turned / std::f64::consts::TAU).round();
        (rounds.abs() >= 1.0).then(|| up * rounds.signum())
    }
}

/// How far (mm) apart the ends of a closed curve may lie, and its points from its plane.
const CLOSED: f64 = 1e-5;
/// Where along a piece it is looked at, the first place that lies on one curve alone taken.
const LOOKS: [f64; 3] = [0.5, 0.25, 0.75];
/// Half the stretch of a piece whose chord is its direction there: symmetric, so an arc's is its
/// tangent.
const STRETCH: f64 = 0.1;

/// The side of each of `curves` that the loop `outer` lies on, in their order: `outer` is in
/// `plane`'s coordinates and runs counter-clockwise there, and each of its pieces runs along the
/// one curve within `tol` of it. A piece on several of them (a sliver between two) says nothing.
/// `None` when that leaves a curve no piece.
#[must_use]
pub fn loop_sides(
    plane: &Plane,
    outer: &Loop2,
    curves: &[RunCurve],
    tol: f64,
) -> Option<Vec<LoopSide>> {
    let up = plane.normal();
    let turns: Vec<Option<Vec3>> = curves.iter().map(|c| c.turns_about(up)).collect();
    let mut sides: Vec<Option<LoopSide>> = vec![None; curves.len()];
    for piece in &outer.segs {
        let look = |t: f64| {
            let p = plane.to_world(piece.point_at(t));
            let ahead =
                plane.dir_to_world(piece.point_at(t + STRETCH) - piece.point_at(t - STRETCH));
            let mut on = curves.iter().enumerate().filter_map(|(k, curve)| {
                let (away, run) = curve.nearest(p)?;
                (away <= tol).then(|| (k, ahead.dot(run)))
            });
            let (k, along) = on.next()?;
            if on.next().is_some() || along.is_nan() || along == 0.0 {
                return None;
            }
            // The loop lies on the left of its pieces. An arc has its centre on its left, and a
            // closed curve its inside, seen against its own normal.
            let side = match turns.get(k).copied().flatten() {
                Some(normal) if (along > 0.0) == (normal.dot(up) > 0.0) => LoopSide::Inside,
                Some(_) => LoopSide::Outside,
                None if along > 0.0 => LoopSide::Left,
                None => LoopSide::Right,
            };
            Some((k, side))
        };
        let Some((k, side)) = LOOKS.iter().find_map(|t| look(*t)) else {
            continue;
        };
        if let Some(had) = sides.get_mut(k) {
            *had = match *had {
                Some(other) if other != side => Some(LoopSide::Both),
                _ => Some(side),
            };
        }
    }
    sides.into_iter().collect()
}

/// Whether a plane whose normal was `was` is seen from its other side with the normal `now`: left
/// and right swap there. `None` when it has turned nearer to a right angle than 30 degrees, where
/// neither can be told.
#[must_use]
pub fn seen_from_behind(was: Vec3, now: Vec3) -> Option<bool> {
    let cos = was.normalized()?.dot(now.normalized()?);
    (cos.abs() >= 0.5).then_some(cos < 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::{Seg2, Vec2};

    const TOL: f64 = 1e-3;

    fn at(p: Vec2) -> Vec3 {
        Plane::XY.to_world(p)
    }

    /// The circle of radius 10 about (`x`, 0) as a run of `n` chords, one normal or the other up.
    fn ring(x: f64, n: usize, up: f64) -> Vec<Vec3> {
        (0..=n)
            .map(|k| {
                let a = up * std::f64::consts::TAU * k as f64 / n as f64;
                let (s, c) = crate::det::DetMath::det_sin_cos(a);
                Vec3::new(x + 10.0 * c, 10.0 * s, 0.0)
            })
            .collect()
    }

    /// The circles of radius 10 about 0 and 12 cross at (6, ±8): each region's sides, from arcs, the
    /// curves known as circles or only by their points.
    #[test]
    fn a_lens_and_its_crescents_lie_on_their_own_sides() {
        use LoopSide::{Inside, Outside};
        let half = crate::det::DetMath::det_atan2(8.0_f64, 6.0);
        let turn = std::f64::consts::TAU;
        let arc = |x: f64, start: f64, sweep: f64| Seg2::Arc {
            center: Vec2::new(x, 0.0),
            radius: 10.0,
            start,
            sweep,
        };
        let pi = std::f64::consts::PI;
        // Along the first circle's right part and the second's left part, and round the rest.
        let lens = vec![
            arc(0.0, -half, 2.0 * half),
            arc(12.0, pi - half, 2.0 * half),
        ];
        let left = vec![
            arc(0.0, half, turn - 2.0 * half),
            arc(12.0, pi + half, -2.0 * half),
        ];
        let right = vec![
            arc(12.0, half - pi, turn - 2.0 * half),
            arc(0.0, half, -2.0 * half),
        ];
        for (up, known) in [(1.0, true), (-1.0, true), (1.0, false), (-1.0, false)] {
            let (a, b) = (ring(0.0, 300, 1.0), ring(12.0, 300, up));
            let curves = [
                RunCurve {
                    points: &a,
                    circle: known.then_some((Vec3::ZERO, Vec3::Z)),
                },
                RunCurve {
                    points: &b,
                    circle: known.then_some((Vec3::new(12.0, 0.0, 0.0), Vec3::Z * up)),
                },
            ];
            for (segs, want) in [
                (&lens, [Inside, Inside]),
                (&left, [Inside, Outside]),
                (&right, [Outside, Inside]),
            ] {
                let outer = Loop2 { segs: segs.clone() };
                assert_eq!(
                    loop_sides(&Plane::XY, &outer, &curves, TOL),
                    Some(want.to_vec()),
                    "up {up}, circles {known}"
                );
            }
        }
    }

    /// The two triangles of a bow tie, by the same two bent lines: opposite sides of both. Seen
    /// from behind, left is right.
    #[test]
    fn the_halves_of_a_bow_tie_lie_on_opposite_sides() {
        use LoopSide::{Both, Left, Right};
        let p = Vec2::new;
        let up = [p(0.0, 0.0), p(-4.0, 4.0), p(4.0, -4.0), p(0.0, 0.0)].map(at);
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        // One curve up and over the left and under the right, the other its mirror image.
        let over = [p(-8.0, 0.0), p(-4.0, 4.0), p(4.0, -4.0), p(8.0, 0.0)].map(at);
        let under = [p(-8.0, 0.0), p(-4.0, -4.0), p(4.0, 4.0), p(8.0, 0.0)].map(at);
        let left = Loop2 {
            segs: vec![
                line(p(-8.0, 0.0), p(-4.0, -4.0)),
                line(p(-4.0, -4.0), p(0.0, 0.0)),
                line(p(0.0, 0.0), p(-4.0, 4.0)),
                line(p(-4.0, 4.0), p(-8.0, 0.0)),
            ],
        };
        let right = Loop2 {
            segs: vec![
                line(p(0.0, 0.0), p(4.0, -4.0)),
                line(p(4.0, -4.0), p(8.0, 0.0)),
                line(p(8.0, 0.0), p(4.0, 4.0)),
                line(p(4.0, 4.0), p(0.0, 0.0)),
            ],
        };
        let curves = [&over, &under].map(|c| RunCurve {
            points: c,
            circle: None,
        });
        assert_eq!(
            loop_sides(&Plane::XY, &left, &curves, TOL),
            Some(vec![Right, Left])
        );
        assert_eq!(
            loop_sides(&Plane::XY, &right, &curves, TOL),
            Some(vec![Left, Right])
        );
        // Twice along one curve, once each way; and a curve the loop does not touch.
        let there_and_back = Loop2 {
            segs: vec![
                line(p(-4.0, 4.0), p(4.0, -4.0)),
                line(p(4.0, -4.0), p(-4.0, 4.0)),
            ],
        };
        let curve = [RunCurve {
            points: &up,
            circle: None,
        }];
        assert_eq!(
            loop_sides(&Plane::XY, &there_and_back, &curve, TOL),
            Some(vec![Both])
        );
        assert_eq!(
            loop_sides(&Plane::XY, &there_and_back, &[curve[0], curves[1]], TOL),
            None
        );
        // The same curve twice: no piece lies on one alone.
        assert_eq!(
            loop_sides(&Plane::XY, &left, &[curves[0], curves[0]], TOL),
            None
        );
    }

    #[test]
    fn a_plane_seen_from_behind() {
        let tilted = Vec3::new(0.0, 0.6, 0.8);
        assert_eq!(seen_from_behind(Vec3::Z, tilted), Some(false));
        assert_eq!(seen_from_behind(Vec3::Z, tilted * -3.0), Some(true));
        assert_eq!(seen_from_behind(Vec3::Z, Vec3::Y), None);
        assert_eq!(seen_from_behind(Vec3::Z, Vec3::ZERO), None);
    }
}
