//! Points of a list no closer together than a spacing, chosen in the list's order: a point is
//! kept unless one kept before it is nearer than the spacing. So every point left out has a kept
//! one within the spacing, and a sparse part of the list keeps all it has.
//!
//! The choice depends on the points, their order and the spacing alone. The cells the kept points
//! are filed under only find the ones near a point; the distance decides. Everything is `+ - *`,
//! `floor` and comparisons, so it is the same on every platform.

use crate::hash::BitsMap;

/// The part of the spacing two points must be closer than for one to be left out. Points a
/// spacing apart in a file (a scan on a grid) are a hair nearer or farther once in single
/// precision, and would otherwise be kept or left out by their rounding.
pub const TIE: f64 = 0.999;

/// No kept point: the end of a cell's list.
const END: u32 = u32::MAX;

/// Points kept so far, each at least [`TIE`] of the spacing from the others.
#[derive(Debug)]
pub struct MinSpacing {
    /// The least squared distance between two kept points.
    least: f64,
    /// Half a cell: the spacing.
    spacing: f64,
    /// Cells per unit of length.
    per_unit: f64,
    kept: Vec<[f32; 3]>,
    /// The kept point filed before each one in its cell, or [`END`].
    before: Vec<u32>,
    /// The kept point filed last in each cell.
    cells: BitsMap<[i64; 3], u32>,
    /// The kept point that last left one out: the next point of a scan is mostly near it too.
    recent: usize,
}

impl MinSpacing {
    /// For points whose coordinates are at most `reach` from zero. `None` when the spacing is not
    /// positive, so small that its square is zero, or so small beside `reach` that its cells
    /// can't be told apart.
    #[must_use]
    pub fn new(spacing: f64, reach: f64) -> Option<Self> {
        // Cell numbers stay well below 2^53, where doubles stop holding every whole number.
        const CELLS: f64 = (1u64 << 51) as f64;
        let per_unit = 0.5 / spacing;
        let least = (spacing * TIE) * (spacing * TIE);
        let fits = spacing.is_finite()
            && spacing > 0.0
            && least > 0.0
            && per_unit.is_finite()
            && per_unit > 0.0
            && reach * per_unit < CELLS;
        fits.then(|| Self {
            least,
            spacing,
            per_unit,
            kept: Vec::new(),
            before: Vec::new(),
            cells: BitsMap::default(),
            recent: 0,
        })
    }

    /// The points kept, in the order they were offered.
    #[must_use]
    pub fn kept(&self) -> &[[f32; 3]] {
        &self.kept
    }

    /// Keep `point` unless a kept point is too near; says whether it was kept. A point that is
    /// not finite is left out.
    pub fn offer(&mut self, point: [f32; 3]) -> bool {
        let p = point.map(f64::from);
        if !p.iter().all(|v| v.is_finite()) || self.near(self.recent, p) {
            return false;
        }
        // Rounding keeps order, so a point within the spacing lies in one of these cells.
        let cell = |v: f64| (v * self.per_unit).floor() as i64;
        let low = p.map(|v| cell(v - self.spacing));
        let high = p.map(|v| cell(v + self.spacing));
        let ([x0, y0, z0], [x1, y1, z1]) = (low, high);
        for x in x0..=x1 {
            for y in y0..=y1 {
                for z in z0..=z1 {
                    let mut at = self.cells.get(&[x, y, z]).copied().unwrap_or(END);
                    while at != END {
                        let i = at as usize;
                        if self.near(i, p) {
                            self.recent = i;
                            return false;
                        }
                        at = self.before.get(i).copied().unwrap_or(END);
                    }
                }
            }
        }
        let home = p.map(cell);
        let i = u32::try_from(self.kept.len()).unwrap_or(END);
        self.before.push(self.cells.insert(home, i).unwrap_or(END));
        self.kept.push(point);
        true
    }

    /// Is kept point `i` too near `p`?
    fn near(&self, i: usize, p: [f64; 3]) -> bool {
        self.kept
            .get(i)
            .is_some_and(|q| squared_distance(p, q.map(f64::from)) < self.least)
    }
}

fn squared_distance([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    let (x, y, z) = (ax - bx, ay - by, az - bz);
    x * x + y * y + z * z
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(points: &[[f32; 3]], spacing: f64) -> Vec<usize> {
        let mut m = MinSpacing::new(spacing, 1e10).unwrap();
        (0..points.len()).filter(|i| m.offer(points[*i])).collect()
    }

    /// The rule as it is stated, comparing every point with every kept one.
    fn by_the_rule(points: &[[f32; 3]], spacing: f64) -> Vec<usize> {
        let mut kept: Vec<usize> = Vec::new();
        for (i, p) in points.iter().enumerate() {
            let near = |k: &usize| {
                let q = points[*k];
                let (x, y, z) = (
                    f64::from(p[0]) - f64::from(q[0]),
                    f64::from(p[1]) - f64::from(q[1]),
                    f64::from(p[2]) - f64::from(q[2]),
                );
                x * x + y * y + z * z < (spacing * TIE) * (spacing * TIE)
            };
            if !kept.iter().any(near) {
                kept.push(i);
            }
        }
        kept
    }

    /// Repeatable numbers in 0..1, from whole-number steps alone.
    fn numbers(seed: u64) -> impl FnMut() -> f32 {
        let mut x = seed;
        move || {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    #[test]
    fn the_choice_is_the_rules_on_any_cloud() {
        for seed in 0..12 {
            let mut n = numbers(seed);
            let mut points: Vec<[f32; 3]> = (0..600)
                .map(|_| [n() * 10.0 - 5.0, n() * 10.0 - 5.0, n() * 2.0 - 1.0])
                .collect();
            // A dense patch, points met twice, points on the cells' borders and far ones.
            points.extend((0..200).map(|_| [n() * 0.5, n() * 0.5, 0.0]));
            points.extend_from_within(100..150);
            points.extend((-10..10).map(|i| [i as f32, 0.0, -0.0]));
            points.extend([[1e9, -1e9, 1e9], [1e9, -1e9, 1e9], [-1e9, 0.0, 0.0]]);
            for spacing in [0.01, 0.25, 0.5, 1.0, 3.7, 1e6, 1e10] {
                assert_eq!(
                    chosen(&points, spacing),
                    by_the_rule(&points, spacing),
                    "seed {seed}, spacing {spacing}"
                );
            }
        }
    }

    /// Points the spacing apart stay, whichever way they round; at twice the density every
    /// other one goes, and a sparse stretch keeps all it has.
    #[test]
    fn an_even_grid_at_the_spacing_stays_whole() {
        let line = |n: u32, step: f64, from: f64| {
            (0..n).map(move |i| [(from + f64::from(i) * step) as f32, 0.0, 0.0])
        };
        let at: Vec<[f32; 3]> = line(5000, 0.1, 0.0).collect();
        assert_eq!(chosen(&at, 0.1).len(), 5000);
        let twice: Vec<[f32; 3]> = line(1000, 0.05, 0.0).collect();
        assert_eq!(
            chosen(&twice, 0.1),
            (0..1000).step_by(2).collect::<Vec<_>>()
        );
        // 101 points 0.01 apart keep 11 at 0.1; the ten a unit apart all stay.
        let mixed: Vec<[f32; 3]> = line(101, 0.01, 0.0).chain(line(10, 1.0, 5.0)).collect();
        assert_eq!(chosen(&mixed, 0.1).len(), 11 + 10);
    }

    #[test]
    fn spacings_and_points_that_make_no_sense_are_refused() {
        for spacing in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e-320, 1e-9] {
            assert!(MinSpacing::new(spacing, 1e10).is_none(), "{spacing}");
        }
        // Its cells could be told apart, but no two points are nearer than a distance of zero.
        assert!(MinSpacing::new(1e-170, 1e-160).is_none());
        let mut m = MinSpacing::new(1.0, 1e10).unwrap();
        assert!(!m.offer([f32::NAN, 0.0, 0.0]) && !m.offer([0.0, f32::INFINITY, 0.0]));
        assert!(m.offer([0.0; 3]) && !m.offer([0.0; 3]));
        assert_eq!(m.kept(), [[0.0; 3]]);
    }
}
