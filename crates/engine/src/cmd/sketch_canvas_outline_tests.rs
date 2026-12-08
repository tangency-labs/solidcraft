//! `weld` (the corners and lines of `fill_outline`) against the scan it replaced.

use solidcraft_math::det::DetMath;
use cad_values::Vec2;

use super::{NEAR_TESTS, weld};

type Ends = [(Vec2, usize); 2];
type Welded = (Vec<(Vec2, usize)>, Vec<(usize, usize)>);

fn dist(a: Vec2, b: Vec2) -> f64 {
    ((a.x - b.x).det_powi(2) + (a.y - b.y).det_powi(2)).sqrt()
}

/// The code `weld` replaced, verbatim, with the number of corner tests and of line comparisons.
fn weld_old(lines: &[Ends], tolerance: f64) -> (Welded, usize, usize) {
    let (mut tests, mut compares) = (0usize, 0usize);
    let mut corners: Vec<(Vec2, usize)> = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for line in lines {
        let mut ends = [0usize; 2];
        for (slot, (at, point)) in ends.iter_mut().zip(*line) {
            *slot = match corners.iter().position(|(q, _)| {
                tests += 1;
                dist(*q, at) <= tolerance
            }) {
                Some(k) => k,
                None => {
                    corners.push((at, point));
                    corners.len() - 1
                }
            };
        }
        let [a, b] = ends;
        compares += edges.len();
        if a != b && !edges.contains(&(a.min(b), a.max(b))) {
            edges.push((a.min(b), a.max(b)));
        }
    }
    ((corners, edges), tests, compares)
}

fn weld_new(lines: &[Ends], tolerance: f64) -> (Welded, usize) {
    NEAR_TESTS.with(|n| n.set(0));
    let out = weld(lines.iter().copied(), tolerance);
    (out, NEAR_TESTS.with(|n| n.get()))
}

fn bits(w: &Welded) -> (Vec<(u64, u64, usize)>, Vec<(usize, usize)>) {
    (w.0.iter().map(|(p, k)| (p.x.to_bits(), p.y.to_bits(), *k)).collect(), w.1.clone())
}

fn same(lines: &[Ends], tolerance: f64) {
    let (old, ..) = weld_old(lines, tolerance);
    let (new, _) = weld_new(lines, tolerance);
    assert_eq!(bits(&old), bits(&new), "tolerance {tolerance}");
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn lines_of(points: &[Vec2]) -> Vec<Ends> {
    points.chunks(2).filter(|c| c.len() == 2).enumerate().map(|(i, c)| [(c[0], 2 * i), (c[1], 2 * i + 1)]).collect()
}

#[test]
fn random_sketches_weld_like_the_scan() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for case in 0..300 {
        let tolerance: f64 = [1e-6, 1e-3, 0.05, 1.0][case % 4];
        let sites = 1 + rng.below(40);
        let jitters = [0.0, 0.3, 0.999, 1.0, 1.0000001, 1.5, 2.0, 3.0];
        let points: Vec<Vec2> = (0..2 * (1 + rng.below(120)))
            .map(|_| {
                let site = rng.below(sites) as f64 * 7.0 * tolerance.max(0.5);
                let mut j = || jitters[rng.below(8) as usize] * tolerance * (rng.unit() * 2.0 - 1.0);
                Vec2::new(site + j() - 20.0 * (case % 3) as f64, 0.5 * site + j())
            })
            .collect();
        same(&lines_of(&points), tolerance);
    }
}

#[test]
fn a_value_exactly_at_the_tolerance_and_just_past_it() {
    for tolerance in [1e-6, 0.25, 1.0, 1e-3] {
        for scale in [0.0, 1.0, 1.0 - f64::EPSILON, 1.0 + 2.0 * f64::EPSILON, 1.0 + 1e-9, 2.0, 2.0 - 1e-9] {
            for origin in [0.0, -tolerance, 3.0 * tolerance, 1e6 + 0.1] {
                let d = scale * tolerance;
                let pts = [(origin, 0.0), (origin + d, 0.0), (origin, 5.0), (origin, 5.0 + d), (origin - d, 0.0), (origin + d, d)];
                let pts: Vec<Vec2> = pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
                same(&lines_of(&pts), tolerance);
            }
        }
    }
}

#[test]
fn duplicates_and_degenerate_lines() {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let same_line = [p(0.0, 0.0), p(1.0, 0.0), p(1.0, 0.0), p(0.0, 0.0), p(0.0, 0.0), p(1.0, 0.0)];
    same(&lines_of(&same_line), 1e-6);
    let zero_length = [p(2.0, 2.0), p(2.0, 2.0), p(2.0, 2.0), p(2.0, 2.0 + 1e-7), p(3.0, 3.0), p(3.0, 4.0)];
    same(&lines_of(&zero_length), 1e-6);
    same(&[], 1e-6);
}

#[test]
fn values_that_are_not_finite_or_are_huge_weld_like_the_scan() {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 1e15, 1e10, 4e9, 0.0, 1.0, f64::MAX, f64::MIN_POSITIVE];
    let mut rng = Rng(7);
    for tolerance in [1e-6, 1.0, f64::NAN, f64::INFINITY, 0.0, -1.0, 1e300] {
        for _ in 0..40 {
            let pts: Vec<Vec2> = (0..30).map(|_| p(odd[rng.below(12) as usize], odd[rng.below(12) as usize])).collect();
            same(&lines_of(&pts), tolerance);
        }
    }
    let mixed = [p(1e300, 1e300), p(1e300, 1e300 + 1.0), p(0.0, 0.0), p(1e-7, 0.0), p(f64::NAN, 0.0), p(f64::NAN, 0.0)];
    same(&lines_of(&mixed), 1e-6);
}

#[test]
fn an_end_with_a_cell_finds_a_corner_without_one() {
    // At a tolerance of 1 (cells of 2), 2e15 / 2 is 1e15 and has no cell; 2e15 - 0.25 has one.
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let lines = lines_of(&[p(2e15, 0.0), p(0.0, 0.0), p(2e15 - 0.25, 0.0), p(5.0, 5.0)]);
    let (old, ..) = weld_old(&lines, 1.0);
    assert_eq!(old.0.len(), 3, "the scan joins the ends a quarter apart");
    same(&lines, 1.0);
    // Ends on both sides of the grid's edge, on each axis and at each sign, in both orders.
    for tolerance in [1.0, 1e-6, 0.3] {
        let edge = 2e15 * tolerance;
        let mut pts = Vec::new();
        for k in -12..=12 {
            let off = k as f64 * tolerance / 4.0;
            for s in [1.0, -1.0] {
                pts.extend([p(s * edge + off, 0.0), p(0.0, s * edge + off), p(s * edge + off, s * edge - off)]);
            }
        }
        same(&lines_of(&pts), tolerance);
        pts.reverse();
        same(&lines_of(&pts), tolerance);
    }
}

#[test]
fn a_tolerance_too_small_to_square_tries_every_corner() {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    for tolerance in [f64::from_bits(1), 1e-200, 1e-101, 1e-100, 1e-99] {
        let lines = lines_of(&[p(0.0, 0.0), p(1.0, 0.0), p(4.0 * tolerance, 0.0), p(1.0, 1.0)]);
        let (old, ..) = weld_old(&lines, tolerance);
        if tolerance < 1e-150 {
            assert_eq!(old.0.len(), 3, "four tolerances squared underflow to 0, so the scan joins them at {tolerance}");
        }
        same(&lines, tolerance);
    }
}

/// A mesh of `n` by `n` vertices: the most lines (`2000`) `fill_outline` reads, in a bitmap tracing's shape.
fn mesh(n: usize) -> Vec<Ends> {
    let at = |i: usize, j: usize| (Vec2::new(i as f64 * 3.0, j as f64 * 3.0 + 1e-8 * (i + j) as f64), i * n + j);
    let mut lines = Vec::new();
    for i in 0..n {
        for j in 0..n {
            if i + 1 < n {
                lines.push([at(i, j), at(i + 1, j)]);
            }
            if j + 1 < n {
                lines.push([at(i, j), at(i, j + 1)]);
            }
        }
    }
    lines.truncate(2000);
    lines
}

#[test]
fn the_mesh_welds_like_the_scan_with_far_fewer_tests() {
    let lines = mesh(32);
    assert_eq!(lines.len(), 1984);
    let ((corners, edges), old_tests, old_compares) = weld_old(&lines, 1e-6);
    let (new, new_tests) = weld_new(&lines, 1e-6);
    assert_eq!(bits(&(corners, edges)), bits(&new));
    assert!(old_tests > 50 * new_tests, "{old_tests} corner tests before, {new_tests} after");
    assert!(old_compares > 50 * lines.len(), "{old_compares} line comparisons before");
}

#[test]
#[ignore = "prints operation counts"]
fn bench_counts() {
    for n in [16, 32, 45] {
        let lines = mesh(n);
        let (_, old_tests, old_compares) = weld_old(&lines, 1e-6);
        let (_, new_tests) = weld_new(&lines, 1e-6);
        println!("{} lines: corner tests {old_tests} -> {new_tests}, line comparisons {old_compares} -> {} set probes", lines.len(), lines.len());
    }
}
