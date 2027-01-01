//! The box round points moved by a matrix, found again and again for other matrices.
//!
//! Moving the corners of the points' own box instead gives a box that is too large as soon as the
//! points are turned. Here the points themselves are measured, and nearly all of them are passed
//! over: they are kept in a tree of boxes, neighbours together, and a box that lies, moved, within
//! what is found already has nothing to add. The points that reached farthest the last time begin
//! the search: from one frame of a motion to the next they are nearly the same.

use cad_values::Vec3;

use crate::affine::Matrix;
use crate::values::Aabb3;

/// Points in the lowest boxes.
const RUN: usize = 16;

/// Boxes in the box above them.
const BRANCH: usize = 8;

/// A tree of boxes round points.
#[derive(Clone, Debug, Default)]
pub struct PointBoxes {
    /// The finite points, neighbours in space near each other.
    points: Vec<Vec3>,
    /// The boxes round each [`RUN`] of them, then round each [`BRANCH`] of those, up to one round
    /// them all.
    levels: Vec<Vec<Aabb3>>,
}

impl PointBoxes {
    /// The tree of `points`, leaving out those that are not finite.
    #[must_use]
    pub fn new(points: &[Vec3]) -> PointBoxes {
        let round = |run: &[Vec3]| {
            let mut b = Aabb3::EMPTY;
            for p in run {
                b.add(*p);
            }
            b
        };
        let all = round(points);
        let finite = points.iter().enumerate().filter(|(_, p)| p.is_finite());
        // (a point's number below its place along the curve)
        let mut order: Vec<u64> = finite
            .map(|(i, p)| (u64::from(place(&all, *p)) << 32) | (i as u64 & 0xffff_ffff))
            .collect();
        order.sort_unstable();
        let points: Vec<Vec3> = order
            .iter()
            .filter_map(|k| points.get((k & 0xffff_ffff) as usize).copied())
            .collect();
        let over = |boxes: &[Aabb3]| boxes.iter().fold(Aabb3::EMPTY, |a, b| a.union(b));
        let mut level: Vec<Aabb3> = points.chunks(RUN).map(round).collect();
        let mut levels = Vec::new();
        while level.len() > 1 {
            let above = level.chunks(BRANCH).map(over).collect();
            levels.push(std::mem::replace(&mut level, above));
        }
        levels.push(level);
        PointBoxes { points, levels }
    }

    /// The box round the points moved by the affine `m`. `last` are the points that reached
    /// farthest each way the last time (any, the first time), and are then those of this time.
    #[must_use]
    pub fn moved(&self, m: &Matrix, last: &mut Farthest) -> Aabb3 {
        let Some(top) = self.levels.len().checked_sub(1) else {
            return Aabb3::EMPTY;
        };
        let [a, b, c, shift] = *m;
        let way = |row: [f64; 3], at: [usize; 2]| Way {
            row,
            lo: f64::INFINITY,
            hi: f64::NEG_INFINITY,
            at,
        };
        let [x, y, z] = last.0;
        let mut search = Search {
            tree: self,
            ways: [
                way([a[0], b[0], c[0]], x),
                way([a[1], b[1], c[1]], y),
                way([a[2], b[2], c[2]], z),
            ],
        };
        for k in last.0.into_iter().flatten() {
            search.measure(k);
        }
        search.under(top, 0);
        let [x, y, z] = search.ways;
        *last = Farthest([x.at, y.at, z.at]);
        let shift = Vec3::new(shift[0], shift[1], shift[2]);
        let found = Aabb3 {
            min: shift + Vec3::new(x.lo, y.lo, z.lo),
            max: shift + Vec3::new(x.hi, y.hi, z.hi),
        };
        if found.is_empty() {
            Aabb3::EMPTY
        } else {
            found
        }
    }
}

/// Which points of a [`PointBoxes`] reached farthest, down and up along each axis.
#[derive(Clone, Copy, Debug, Default)]
pub struct Farthest([[usize; 2]; 3]);

/// One row of the matrix, how far down and up it the points are found to reach, and which do.
struct Way {
    row: [f64; 3],
    lo: f64,
    hi: f64,
    at: [usize; 2],
}

struct Search<'a> {
    tree: &'a PointBoxes,
    ways: [Way; 3],
}

impl Search<'_> {
    fn measure(&mut self, k: usize) {
        let Some(p) = self.tree.points.get(k) else {
            return;
        };
        for w in &mut self.ways {
            let [x, y, z] = w.row;
            let v = x * p.x + y * p.y + z * p.z;
            if v < w.lo {
                w.lo = v;
                w.at[0] = k;
            }
            if v > w.hi {
                w.hi = v;
                w.at[1] = k;
            }
        }
    }

    /// Whether a point in the box `b` could reach farther than those found.
    fn beyond(&self, b: &Aabb3) -> bool {
        let (c, h) = ((b.min + b.max) * 0.5, (b.max - b.min) * 0.5);
        self.ways.iter().any(|w| {
            let [x, y, z] = w.row;
            let middle = x * c.x + y * c.y + z * c.z;
            let reach = x.abs() * h.x + y.abs() * h.y + z.abs() * h.z;
            middle - reach < w.lo || middle + reach > w.hi
        })
    }

    /// Measures the points under box `at` of `level` that could reach farther than those found.
    /// It calls itself once a level, of which there are as many as the count of points has digits
    /// in base 8.
    fn under(&mut self, level: usize, at: usize) {
        let tree = self.tree;
        let Some(below) = level.checked_sub(1) else {
            let first = at * RUN;
            for k in first..first + RUN {
                self.measure(k);
            }
            return;
        };
        let boxes = tree.levels.get(below).map_or(&[][..], Vec::as_slice);
        for (k, b) in boxes.iter().enumerate().skip(at * BRANCH).take(BRANCH) {
            if self.beyond(b) {
                self.under(below, k);
            }
        }
    }
}

/// The place of `p` along a curve through the box `all` that keeps neighbours together: the bits
/// of its three coordinates in turn (Morton's order).
fn place(all: &Aabb3, p: Vec3) -> u32 {
    let size = all.max - all.min;
    let bits = |v: f64, lo: f64, size: f64| {
        let share = if size > 0.0 { (v - lo) / size } else { 0.0 };
        // (1024 steps along each side; a cast takes what is not a number to 0)
        let mut b = (share * 1023.0) as u32 & 0x3ff;
        b = (b | (b << 16)) & 0x0300_00ff;
        b = (b | (b << 8)) & 0x0300_f00f;
        b = (b | (b << 4)) & 0x030c_30c3;
        (b | (b << 2)) & 0x0924_9249
    };
    bits(p.x, all.min.x, size.x)
        | (bits(p.y, all.min.y, size.y) << 1)
        | (bits(p.z, all.min.z, size.z) << 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::{apply_point, rotation, then, translation};
    use crate::test_rng::Rng;
    use crate::vec_geom::Vec3Geom as _;

    /// The same box as every point moved and measured, whatever the order of the points.
    #[test]
    fn the_box_is_the_one_of_every_point_moved() {
        let mut rng = Rng::new(9);
        for count in [0, 1, 31, 32, 33, 257, 5000] {
            let mut number = |size: f64| rng.range(-size * 0.5, size * 0.5);
            let points: Vec<Vec3> = (0..count)
                .map(|_| Vec3::new(number(60.0), number(8.0), number(8.0)))
                .collect();
            let (boxes, mut last) = (PointBoxes::new(&points), Farthest::default());
            for _ in 0..40 {
                let axis = [number(1.0), number(1.0), number(1.0) + 2.0];
                let turn = rotation([3.0, 0.0, 1.0], axis, number(7.0)).unwrap();
                let shift = translation([number(50.0), number(50.0), 5.0]).unwrap();
                let m = then(&turn, &shift).unwrap();
                let mut every = Aabb3::EMPTY;
                for p in &points {
                    let [x, y, z] = apply_point(&m, [p.x, p.y, p.z]);
                    every.add(Vec3::new(x, y, z));
                }
                let found = boxes.moved(&m, &mut last);
                if count == 0 {
                    assert!(found.is_empty());
                    continue;
                }
                let off = (found.min - every.min).length() + (found.max - every.max).length();
                assert!(off < 1e-9, "{count} points: {found:?} for {every:?}");
            }
        }
    }

    /// A bar that lies at 30 degrees, turned back flat: its own box's corners would reach below it.
    #[test]
    fn a_turned_bar_turned_back_is_as_flat_as_it_was() {
        let bar: Vec<Vec3> = [-30.0, 30.0]
            .iter()
            .flat_map(|x| [-4.0, 4.0].map(|z| Vec3::new(*x, 0.0, z)))
            .collect();
        let degrees = |a: f64| rotation([0.0; 3], [0.0, 1.0, 0.0], a.to_radians()).unwrap();
        let moved = |p: &Vec3| {
            let [x, y, z] = apply_point(&degrees(30.0), [p.x, p.y, p.z]);
            Vec3::new(x, y, z)
        };
        let lying: Vec<Vec3> = bar.iter().map(moved).collect();
        let flat = PointBoxes::new(&lying).moved(&degrees(-30.0), &mut Farthest::default());
        assert!((flat.min.z + 4.0).abs() < 1e-9 && (flat.max.x - 30.0).abs() < 1e-9);
    }
}
