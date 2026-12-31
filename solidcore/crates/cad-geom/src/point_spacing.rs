//! How far each point of a scan lies from its nearest neighbours, and the distance past which a
//! point stands apart from the others: a reflection or a speck of dust beside the scanned part.
//!
//! The spacing of a point is the mean of its distances to the `k` points nearest to it. The points
//! are halved again and again on the axis they are spread furthest on (J. L. Bentley,
//! *Multidimensional binary search trees used for associative searching*, CACM 18(9), 1975), and the
//! search looks into a half only when it can hold a nearer point (S. Arya & D. M. Mount, *Algorithms
//! for fast vector quantization*, DCC 1993). The time grows with the number of points, however they
//! are spread: a few points far away do not make the rest slow, as they would with cells of one size.
//!
//! The neighbours are the true nearest ones, and each mean is summed nearest first, so the result
//! does not depend on the order of the search or on how the work is shared out.

use std::ops::Range;

/// The most points that are not halved further.
const LEAF: usize = 8;
/// The most neighbours a spacing is taken over.
pub const MAX_NEIGHBOURS: usize = 50;
/// A gap in the sorted spacings: the next one is at least this many times larger.
const GAP: f64 = 1.5;
/// Only a spacing above this many times the median can stand out.
const ABOVE_MEDIAN: f64 = 2.0;

/// A point and its number in the set.
#[derive(Clone, Copy, Debug)]
struct Entry {
    p: [f32; 3],
    index: u32,
}

/// Where a range of points is halved: the first half lies at or below `at` on `axis`, the second
/// at or above it.
#[derive(Clone, Copy, Debug, Default)]
struct Split {
    axis: usize,
    at: f32,
}

/// A set of points ordered for finding the nearest neighbours of each ([`PointSpacing::each`]).
#[derive(Clone, Debug)]
pub struct PointSpacing {
    entries: Vec<Entry>,
    /// The halvings, a node's two halves at `2 n + 1` and `2 n + 2`.
    splits: Vec<Split>,
    levels: u32,
}

/// The `k` smallest squared distances so far, nearest first.
struct Nearest {
    d2: [f64; MAX_NEIGHBOURS],
    found: usize,
    k: usize,
}

impl Nearest {
    /// What a point must be nearer than to be one of them.
    fn reach(&self) -> f64 {
        if self.found < self.k {
            f64::INFINITY
        } else {
            self.d2.get(self.k - 1).copied().unwrap_or(0.0)
        }
    }
    fn add(&mut self, d2: f64) {
        if d2 >= self.reach() {
            return;
        }
        let kept = self.found.min(self.k - 1);
        let at = self
            .d2
            .iter()
            .take(kept)
            .position(|d| *d > d2)
            .unwrap_or(kept);
        if let Some(moved) = self.d2.get_mut(at..=kept) {
            moved.rotate_right(1);
            if let Some(first) = moved.first_mut() {
                *first = d2;
            }
        }
        self.found = kept + 1;
    }
    fn mean(&self) -> Option<f64> {
        (self.found > 0).then(|| {
            self.d2
                .iter()
                .take(self.found)
                .map(|d| d.sqrt())
                .sum::<f64>()
                / self.found as f64
        })
    }
}

/// The square of the length of `d`.
fn squared([x, y, z]: [f64; 3]) -> f64 {
    x * x + y * y + z * z
}

impl PointSpacing {
    /// Order the points of `values` (`x, y, z` triples); one that is not finite is left out. `None`
    /// once `stop` says so, or when there are more points than a `u32` counts.
    pub fn new(values: &[f32], stop: &dyn Fn() -> bool) -> Option<PointSpacing> {
        let (points, _) = values.as_chunks::<3>();
        let count = u32::try_from(points.len()).ok()?;
        let mut entries: Vec<Entry> = (0..count)
            .zip(points)
            .filter(|(_, p)| p.iter().all(|v| v.is_finite()))
            .map(|(index, p)| Entry { p: *p, index })
            .collect();
        let mut levels = 0;
        while entries.len() >> levels > LEAF {
            levels += 1;
        }
        let mut splits = vec![Split::default(); (1usize << levels) - 1];
        let mut todo = vec![(0usize, 0usize, entries.len())];
        while let Some((node, from, to)) = todo.pop() {
            let Some(split) = splits.get_mut(node) else {
                continue;
            };
            if stop() {
                return None;
            }
            let half = entries.get_mut(from..to)?;
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for e in half.iter() {
                for ((lo, hi), v) in lo.iter_mut().zip(&mut hi).zip(e.p) {
                    *lo = lo.min(v);
                    *hi = hi.max(v);
                }
            }
            let [x, y, z] = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            let axis = if x >= y && x >= z {
                0
            } else {
                1 + usize::from(y < z)
            };
            let on = |e: &Entry| e.p.get(axis).copied().unwrap_or(0.0);
            let middle = half.len() / 2;
            let (_, at, _) = half.select_nth_unstable_by(middle, |a, b| on(a).total_cmp(&on(b)));
            *split = Split { axis, at: on(at) };
            todo.push((2 * node + 2, from + middle, to));
            todo.push((2 * node + 1, from, from + middle));
        }
        Some(PointSpacing {
            entries,
            splits,
            levels,
        })
    }

    /// How many points there are: the places [`PointSpacing::each`] takes run from 0 to this.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// Whether there are no points.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The mean distance of each point in `places` to its `k` nearest neighbours (1 to
    /// [`MAX_NEIGHBOURS`]; all the others where there are fewer), with the point's number in the
    /// set. Points at the same place are each other's neighbours. A point alone has no spacing.
    pub fn each(&self, places: Range<usize>, k: usize, mut give: impl FnMut(u32, f64)) {
        let k = k.clamp(1, MAX_NEIGHBOURS);
        for (place, e) in self
            .entries
            .iter()
            .enumerate()
            .take(places.end)
            .skip(places.start)
        {
            let mut nearest = Nearest {
                d2: [0.0; MAX_NEIGHBOURS],
                found: 0,
                k,
            };
            self.search(
                0,
                0..self.entries.len(),
                self.levels,
                (place, e.p),
                [0.0; 3],
                &mut nearest,
            );
            if let Some(mean) = nearest.mean() {
                give(e.index, mean);
            }
        }
    }

    /// Look for neighbours of the point `q` (its place and coordinates) among the points `at`, a
    /// node's, which lie at least `off` from it on each axis.
    fn search(
        &self,
        node: usize,
        at: Range<usize>,
        levels: u32,
        q: (usize, [f32; 3]),
        off: [f64; 3],
        nearest: &mut Nearest,
    ) {
        let (place, p) = q;
        let split = if levels == 0 {
            None
        } else {
            self.splits.get(node)
        };
        let Some(split) = split else {
            for (i, e) in at.clone().zip(self.entries.get(at).unwrap_or_default()) {
                if i != place {
                    nearest.add(squared(std::array::from_fn(|a| {
                        f64::from(e.p[a]) - f64::from(p[a])
                    })));
                }
            }
            return;
        };
        let middle = at.start + at.len() / 2;
        let (low, high) = (
            (2 * node + 1, at.start..middle),
            (2 * node + 2, middle..at.end),
        );
        let past = f64::from(split.at) - f64::from(p.get(split.axis).copied().unwrap_or(0.0));
        let (near, far) = if past >= 0.0 {
            (low, high)
        } else {
            (high, low)
        };
        self.search(near.0, near.1, levels - 1, q, off, nearest);
        let mut beyond = off;
        if let Some(o) = beyond.get_mut(split.axis) {
            *o = past;
        }
        // The same sum as a point's own distance, term by term, so rounding never drops a point.
        if squared(beyond) < nearest.reach() {
            self.search(far.0, far.1, levels - 1, q, beyond, nearest);
        }
    }
}

/// Where a set of spacings parts into the scanned surface and points that stand apart from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrayLimit {
    /// The middle one of the spacings, or the mean of the middle two.
    pub median: f64,
    /// The largest spacing of the surface's points, or `None` when nothing stands out.
    pub limit: Option<f64>,
    /// How many spacings are above `limit`.
    pub above: usize,
}

/// The median of `spacings` and the limit past which one stands out: in the middle (by ratio) of the
/// first gap above twice the median where the next spacing is at least 1.5 times larger. Without
/// such a gap there is no limit. Numbers that are not finite are left out; `None` when none is left.
#[must_use]
pub fn stray_limit(mut spacings: Vec<f32>) -> Option<StrayLimit> {
    spacings.retain(|s| s.is_finite());
    spacings.sort_unstable_by(f32::total_cmp);
    let half = spacings.len() / 2;
    let upper = f64::from(*spacings.get(half)?);
    let lower = if spacings.len().is_multiple_of(2) {
        f64::from(*spacings.get(half - 1)?)
    } else {
        upper
    };
    let median = f64::midpoint(lower, upper);
    let gap = spacings
        .iter()
        .zip(spacings.iter().skip(1))
        .map(|(a, b)| [*a, *b].map(f64::from))
        .enumerate()
        .skip(half.saturating_sub(1))
        // Over a median of 0 (most points written more than once) every other spacing would stand out.
        .find(|(_, [a, b])| *a > 0.0 && *b > ABOVE_MEDIAN * median && *b >= GAP * a);
    Some(match gap {
        Some((i, [a, b])) => StrayLimit {
            median,
            limit: Some((a * b).sqrt()),
            above: spacings.len() - i - 1,
        },
        None => StrayLimit {
            median,
            limit: None,
            above: 0,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scatter::SplitMix64;

    fn spacings(points: &[[f32; 3]], k: usize) -> Vec<f32> {
        let s = PointSpacing::new(points.as_flattened(), &|| false).unwrap();
        let mut out = vec![f32::NAN; points.len()];
        // In uneven parts, as threads take them.
        for start in (0..s.len()).step_by(37) {
            s.each(start..(start + 37).min(s.len()), k, |i, v| {
                out[i as usize] = v as f32
            });
        }
        out
    }

    /// Every point against every other.
    fn one_by_one(points: &[[f32; 3]], k: usize) -> Vec<f32> {
        let spacing = |(i, p): (usize, &[f32; 3])| {
            let others = points.iter().enumerate().filter(|(j, _)| *j != i);
            let mut d: Vec<f64> = others
                .map(|(_, q)| {
                    (0..3)
                        .map(|a| (f64::from(q[a]) - f64::from(p[a])).powi(2))
                        .sum::<f64>()
                })
                .collect();
            d.sort_by(f64::total_cmp);
            d.truncate(k);
            (d.iter().map(|d| d.sqrt()).sum::<f64>() / d.len() as f64) as f32
        };
        points.iter().enumerate().map(spacing).collect()
    }

    /// The points of a 1 mm grid on the faces of a 40 × 24 × 10 mm box.
    fn plate() -> Vec<[f32; 3]> {
        let mut points = Vec::new();
        for x in 0..=40 {
            for y in 0..=24 {
                for z in 0..=10 {
                    if [0, 40].contains(&x) || [0, 24].contains(&y) || [0, 10].contains(&z) {
                        points.push([x as f32, y as f32, z as f32]);
                    }
                }
            }
        }
        points
    }

    #[test]
    fn the_neighbours_are_the_nearest_however_the_points_lie() {
        let mut draws = SplitMix64::new(39298);
        let mut at = |scale: f64| (draws.next_open_unit() * scale) as f32;
        let mut sets = vec![
            (0..700)
                .map(|_| [at(10.0), at(10.0), at(10.0)])
                .collect::<Vec<_>>(),
            // In a plane, on a line, all in one place, and a dense cluster with points far away.
            (0..700).map(|_| [at(10.0), 3.0, at(200.0)]).collect(),
            (0..300).map(|i| [0.0, (i % 90) as f32, 0.0]).collect(),
            vec![[1.0, 2.0, 3.0]; 100],
            (0..600)
                .map(|i| {
                    if i % 100 == 0 {
                        [at(1e6), at(1e6), -at(1e6)]
                    } else {
                        [at(1e-2), at(1e-2), at(1e-2)]
                    }
                })
                .collect(),
            plate(),
        ];
        sets.extend((1..=20).map(|n| (0..n).map(|_| [at(5.0), at(5.0), at(5.0)]).collect()));
        for (n, points) in sets.iter().enumerate() {
            for k in [1, 3, 8, MAX_NEIGHBOURS] {
                let (found, right) = (spacings(points, k), one_by_one(points, k));
                assert!(
                    found
                        .iter()
                        .zip(&right)
                        .all(|(a, b)| a == b || (a.is_nan() && b.is_nan())),
                    "set {n}, {k} neighbours"
                );
            }
        }
    }

    #[test]
    fn a_point_that_is_no_number_is_left_out_and_work_stops_when_asked() {
        let mut points = plate();
        points.insert(5, [f32::NAN, 0.0, 0.0]);
        let s = PointSpacing::new(points.as_flattened(), &|| false).unwrap();
        assert_eq!((s.len(), s.is_empty()), (3202, false));
        assert!(spacings(&points, 8)[5].is_nan());
        assert!(PointSpacing::new(points.as_flattened(), &|| true).is_none());
        assert!(PointSpacing::new(&[], &|| false).unwrap().is_empty());
        assert_eq!(stray_limit(vec![f32::NAN]), None);
        // Most points written nine times over: a spacing of 0 is no measure for the others.
        assert_eq!(
            stray_limit(vec![0.0, 0.0, 0.0, 0.0, 1.0, 5.0]),
            Some(StrayLimit {
                median: 0.0,
                limit: Some(5.0_f64.sqrt()),
                above: 1
            })
        );
        assert_eq!(
            stray_limit(vec![0.0, 0.0, 0.0, 0.0, 1.0]),
            Some(StrayLimit {
                median: 0.0,
                limit: None,
                above: 0
            })
        );
    }

    #[test]
    fn six_points_off_a_plate_stand_out_and_the_plate_alone_has_none() {
        let mut points = plate();
        assert_eq!(points.len(), 3202);
        // Of a face's point the eight nearest are four at 1 mm and four at √2 mm.
        let median = f64::midpoint(1.0, std::f64::consts::SQRT_2);
        let alone = stray_limit(spacings(&points, 8)).unwrap();
        assert!(
            (alone.median - median).abs() < 1e-6 && alone.limit.is_none() && alone.above == 0,
            "{alone:?}"
        );
        points.extend([
            [20., 12., 36.],
            [-15., 12., 5.],
            [55., 10., 8.],
            [20., -12., 4.],
            [30., 40., 12.],
            [10., 5., -9.],
        ]);
        let found = stray_limit(spacings(&points, 8)).unwrap();
        assert!(
            (found.median - median).abs() < 1e-6 && found.above == 6,
            "{found:?}"
        );
        // The plate's largest spacing is 1.4053 mm at a corner, the nearest stray's 9.0691 mm.
        assert!((found.limit.unwrap() - 3.5700).abs() < 1e-4, "{found:?}");
    }

    #[test]
    fn two_faces_half_a_millimetre_apart_have_no_strays() {
        let points: Vec<_> = (0..60 * 60 * 2)
            .map(|i| {
                [
                    (i % 60) as f32,
                    (i / 60 % 60) as f32,
                    (i / 3600) as f32 * 0.5,
                ]
            })
            .collect();
        assert_eq!(stray_limit(spacings(&points, 8)).unwrap().limit, None);
    }

    #[test]
    fn noise_on_a_plate_is_kept_and_the_strays_around_it_are_found() {
        let mut draws = SplitMix64::new(7);
        let mut noisy = |v: f32, by: f64| v + (draws.next_normal() * by) as f32;
        let mut points: Vec<_> = (0..140 * 140)
            .map(|i| {
                [
                    noisy((i % 140) as f32 * 0.5, 0.05),
                    noisy((i / 140) as f32 * 0.5, 0.05),
                    noisy(0.0, 0.05),
                ]
            })
            .collect();
        let good = points.len();
        // 200 strays 6 mm and more over the plate, at least 6 mm from one another.
        points.extend((0..200).map(|i| {
            [
                (i % 10) as f32 * 7.0,
                (i / 10 % 10) as f32 * 7.0,
                6.0 + (i / 100) as f32 * 7.0,
            ]
        }));
        let s = spacings(&points, 8);
        let found = stray_limit(s.clone()).unwrap();
        let limit = found.limit.unwrap() as f32;
        assert_eq!(
            (
                found.above,
                s[..good].iter().filter(|v| **v > limit).count()
            ),
            (200, 0),
            "{found:?}"
        );
    }
}
