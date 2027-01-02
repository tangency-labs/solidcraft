//! Finding points of a large set: the ones that can lie near a box, without a look at every one,
//! and those at given places or nearest to them, in one pass over the points.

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

/// For each of `wanted`, a place and how far from it its point may be, the index of the point
/// there, `None` when there is none. The nearest wins, and of points equally near the first.
#[must_use]
pub fn points_at(
    points: impl IntoIterator<Item = [f64; 3]>,
    wanted: &[([f64; 3], f64)],
) -> Vec<Option<usize>> {
    let mut order: Vec<(f64, usize)> = wanted
        .iter()
        .enumerate()
        .map(|(i, ([x, _, _], _))| (*x, i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let widest = wanted.iter().fold(0.0_f64, |m, (_, t)| m.max(*t));
    let mut best: Vec<Option<(f64, usize)>> = vec![None; wanted.len()];
    for (index, p) in points.into_iter().enumerate() {
        let [x, _, _] = p;
        let from = order.partition_point(|(w, _)| *w < x - widest);
        for (_, i) in order
            .iter()
            .skip(from)
            .take_while(|(w, _)| *w <= x + widest)
        {
            let (Some((w, tolerance)), Some(best)) = (wanted.get(*i), best.get_mut(*i)) else {
                continue;
            };
            let d = distance_squared(p, *w);
            if d <= tolerance * tolerance && best.is_none_or(|(b, _)| d < b) {
                *best = Some((d, index));
            }
        }
    }
    best.into_iter().map(|b| b.map(|(_, i)| i)).collect()
}

/// For each of `wanted`, the index of the point nearest to it, of points equally near the first;
/// `None` when there are no points. Points without an index of their own (`None`) are passed over.
#[must_use]
pub fn nearest_points(
    points: impl IntoIterator<Item = Option<[f64; 3]>>,
    wanted: &[[f64; 3]],
) -> Vec<Option<usize>> {
    let mut best: Vec<(f64, Option<usize>)> = vec![(f64::INFINITY, None); wanted.len()];
    for (index, p) in points.into_iter().enumerate() {
        let Some(p) = p else { continue };
        for (best, w) in best.iter_mut().zip(wanted) {
            let d = distance_squared(p, *w);
            if d < best.0 {
                *best = (d, Some(index));
            }
        }
    }
    best.into_iter().map(|(_, i)| i).collect()
}

fn distance_squared([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    let (x, y, z) = (ax - bx, ay - by, az - bz);
    x * x + y * y + z * z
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

    const POINTS: [[f64; 3]; 5] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [1.0, 0.0, 0.0],
        [5.0, 5.0, 5.0],
    ];

    #[test]
    fn a_place_finds_its_point_and_the_first_of_two_the_same() {
        // Each has its own tolerance: the last two are the same place.
        let wanted = [
            ([1.0, 2.0, 0.0], 0.0),
            ([1.0, 0.0, 0.0], 1e-3),
            ([1.0, 1.0, 0.0], 1e-3),
            ([5.0, 5.0, 5.000_5], 1e-3),
            ([5.0, 5.0, 5.000_5], 1e-4),
        ];
        assert_eq!(
            points_at(POINTS, &wanted),
            [Some(2), Some(1), None, Some(4), None]
        );
        assert_eq!(points_at([], &wanted[..1]), [None]);
    }

    #[test]
    fn the_nearest_point_is_found_and_left_out_ones_are_not() {
        let shown = POINTS
            .iter()
            .enumerate()
            .map(|(i, p)| (i != 4).then_some(*p));
        assert_eq!(
            nearest_points(shown, &[[9.0, 9.0, 9.0], [0.4, 0.0, 0.0]]),
            [Some(2), Some(0)]
        );
        assert_eq!(nearest_points([], &[[0.0; 3]]), [None]);
    }
}
