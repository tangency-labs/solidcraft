//! The points of a large set that can lie near a box, without a look at every one.

use cad_values::Vec3;

use crate::Aabb3;

/// A set of points in order along the axis they are spread furthest on ([`NearPoints::near`]).
#[derive(Clone, Debug)]
pub struct NearPoints {
    axis: Axis,
    /// Each finite point with its index in the set, by its coordinate on `axis`.
    sorted: Vec<(Vec3, usize)>,
}

#[derive(Clone, Copy, Debug)]
enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    fn of(self, p: Vec3) -> f64 {
        match self {
            Axis::X => p.x,
            Axis::Y => p.y,
            Axis::Z => p.z,
        }
    }
}

impl NearPoints {
    /// The set `points`; one that is not finite is near nothing.
    #[must_use]
    pub fn new(points: &[Vec3]) -> NearPoints {
        let mut sorted: Vec<(Vec3, usize)> = points
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_finite())
            .map(|(i, p)| (*p, i))
            .collect();
        let spread = |axis: Axis| {
            let (lo, hi) = sorted
                .iter()
                .map(|(p, _)| axis.of(*p))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                });
            hi - lo
        };
        let axis = Axis::ALL
            .into_iter()
            .max_by(|a, b| spread(*a).total_cmp(&spread(*b)))
            .unwrap_or(Axis::X);
        sorted
            .sort_unstable_by(|(p, i), (q, j)| axis.of(*p).total_cmp(&axis.of(*q)).then(i.cmp(j)));
        NearPoints { axis, sorted }
    }

    /// The indices, ascending, of the points no further than `reach` from `bounds` along each
    /// axis: every point within `reach` of the box, and some a little further, by its corners.
    #[must_use]
    pub fn near(&self, bounds: &Aabb3, reach: f64) -> Vec<usize> {
        let below = |axis: Axis, p: Vec3| axis.of(bounds.min) - axis.of(p) > reach;
        let above = |axis: Axis, p: Vec3| axis.of(p) - axis.of(bounds.max) > reach;
        let from = self.sorted.partition_point(|(p, _)| below(self.axis, *p));
        let mut near: Vec<usize> = self
            .sorted
            .iter()
            .skip(from)
            .take_while(|(p, _)| !above(self.axis, *p))
            .filter(|(p, _)| {
                !Axis::ALL
                    .into_iter()
                    .any(|axis| below(axis, *p) || above(axis, *p))
            })
            .map(|(_, i)| *i)
            .collect();
        near.sort_unstable();
        near
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vec_geom::Vec3Geom as _;

    /// Every point within the reach of a box is found, in order, also where the set is flat along
    /// an axis, on the reach itself, and where points coincide or are not finite.
    #[test]
    fn every_point_within_reach_is_found_in_order() {
        let grid = |turn: usize| -> Vec<Vec3> {
            let mut points: Vec<Vec3> = (0..600)
                .map(|i| {
                    let (a, b) = (f64::from(i % 30), f64::from(i / 30));
                    match turn {
                        0 => Vec3::new(a, b, 0.0),
                        1 => Vec3::new(0.0, a, b),
                        _ => Vec3::new(b, 0.0, a),
                    }
                })
                .collect();
            points.push(points[17]);
            points.push(Vec3::new(f64::NAN, 1.0, 1.0));
            points.push(Vec3::new(1.0, f64::INFINITY, 1.0));
            points
        };
        for turn in 0..3 {
            let points = grid(turn);
            let set = NearPoints::new(&points);
            for (from, to, reach) in [(3, 5, 1.0), (17, 17, 0.0), (0, 599, 0.5), (250, 40, 2.5)] {
                let (a, b) = (points[from], points[to]);
                let bounds = Aabb3 {
                    min: a.min(b),
                    max: a.max(b),
                };
                let near = set.near(&bounds, reach);
                assert!(near.is_sorted());
                let within =
                    |p: Vec3| p.is_finite() && p.dist(p.max(bounds.min).min(bounds.max)) <= reach;
                for (i, p) in points.iter().enumerate() {
                    assert!(
                        !within(*p) || near.contains(&i),
                        "{i} at {p:?}, turn {turn}, reach {reach}"
                    );
                }
                assert!(near.len() < points.len());
            }
        }
        let far = Aabb3 {
            min: Vec3::new(900.0, 900.0, 900.0),
            max: Vec3::new(901.0, 901.0, 901.0),
        };
        assert!(NearPoints::new(&grid(0)).near(&far, 1.0).is_empty());
        assert!(NearPoints::new(&[]).near(&far, 1.0).is_empty());
    }
}
