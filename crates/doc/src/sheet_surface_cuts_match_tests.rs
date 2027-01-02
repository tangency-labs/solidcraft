//! The matching of loops, regions, recesses and countersinks read from a sheet's panels against
//! the ones it has (#27957). An index of their points only narrows the candidates the exact tests
//! run on, so every answer must be the plain scan's: the scan as it was is kept here to check it.

use cad_geom::det::DetMath;
use std::cell::Cell;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_geom::prelude::*;

use super::{Countersink, LOOPS, Near, PAIRS, Recess, SCAN_BELOW, same_countersinks, same_loop, same_recesses, same_regions};

/// The matching as it was before the index, counting as the new one does.
mod old {
    use cad_values::{Loop2, Region2};
    use solidcraft_geom::prelude::*;

    use super::super::{Countersink, LOOPS, PAIRS, Recess, count};

    pub(super) fn same_loop(a: &Loop2, b: &Loop2, tol: f64) -> bool {
        count(&LOOPS);
        if a.segs.len() != b.segs.len() {
            return false;
        }
        let length = |l: &Loop2| l.segs.iter().map(|s| s.length()).sum::<f64>();
        (length(a) - length(b)).abs() <= tol * a.segs.len().max(1) as f64
            && a.segs.iter().all(|s| {
                b.segs.iter().any(|t| {
                    count(&PAIRS);
                    t.start().dist(s.start()) <= tol || t.end().dist(s.start()) <= tol
                })
            })
    }

    pub(super) fn same_regions(a: &[Region2], b: &[Region2], tol: f64) -> bool {
        let same = |x: &Region2, y: &Region2| {
            x.holes.len() == y.holes.len()
                && same_loop(&x.outer, &y.outer, tol)
                && x.holes.iter().all(|h| y.holes.iter().any(|k| same_loop(h, k, tol)))
        };
        a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| same(x, y)))
    }

    pub(super) fn same_recesses(a: &[Recess], b: Vec<&Recess>, tol: f64) -> bool {
        a.len() == b.len()
            && a.iter().all(|x| {
                b.iter().any(|y| {
                    count(&PAIRS);
                    x.far == y.far
                        && (x.depth - y.depth).abs() <= tol
                        && same_regions(std::slice::from_ref(&x.region), std::slice::from_ref(&y.region), tol)
                })
            })
    }

    pub(super) fn same_countersinks(a: &[Countersink], b: Vec<&Countersink>, tol: f64) -> bool {
        a.len() == b.len()
            && a.iter().all(|x| {
                b.iter().any(|y| {
                    count(&PAIRS);
                    x.far == y.far
                        && x.center.dist(y.center) <= tol
                        && (x.outer_radius - y.outer_radius).abs() <= tol
                        && (x.half_angle - y.half_angle).abs() <= 1e-6
                        && (x.depth - y.depth).abs() <= tol
                        && (x.head_clearance - y.head_clearance).abs() <= tol
                })
            })
    }
}

/// How near points are one, as a body reads them.
const TOL: f64 = 1e-6;

/// `f`'s answer, with the calls of `same_loop` and the pairs tested while it ran.
fn counted<T>(f: impl FnOnce() -> T) -> (T, u64, u64) {
    let (loops, pairs) = (LOOPS.with(Cell::get), PAIRS.with(Cell::get));
    let out = f();
    (out, LOOPS.with(Cell::get) - loops, PAIRS.with(Cell::get) - pairs)
}

/// A small fixed-seed generator (xorshift64), so every run tests the same inputs.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
    /// An offset round the tolerance: none, well within it, exactly it (along an axis or at a
    /// slant), a hair past it, or well past it.
    fn jitter(&mut self, tol: f64) -> Vec2 {
        let len = match self.below(8) {
            0 => 0.0,
            1 => tol * 0.5,
            2 | 3 => tol,
            4 => tol * (1.0 + 1e-12),
            5 => tol * (1.0 - 1e-12),
            6 => tol * 1.5,
            _ => tol * 3.0,
        };
        if self.chance(0.4) {
            let axis = [Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)];
            axis[self.below(4)] * len
        } else {
            let a = self.range(0.0, TAU);
            Vec2::new(a.det_cos(), a.det_sin()) * len
        }
    }
    /// An offset well within the tolerance: none, a quarter or half of it.
    fn within(&mut self, tol: f64) -> Vec2 {
        let len = tol * [0.0, 0.25, 0.5][self.below(3)];
        let a = self.range(0.0, TAU);
        Vec2::new(a.det_cos(), a.det_sin()) * len
    }
}

fn moved(s: &Seg2, d: Vec2) -> Seg2 {
    match *s {
        Seg2::Line { a, b } => Seg2::Line { a: a + d, b: b + d },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: center + d, radius, start, sweep },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: p0 + d, p1: p1 + d, p2: p2 + d, p3: p3 + d },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: a + d, apex: apex + d, b: b + d, w },
        Seg2::Bezier { n, mut p } => {
            for q in &mut p {
                *q += d;
            }
            Seg2::Bezier { n, p }
        }
        Seg2::Rational { n, mut p, w } => {
            for q in &mut p {
                *q += d;
            }
            Seg2::Rational { n, p, w }
        }
    }
}

/// A loop round `c` of about radius `r`: a circle (one arc or two halves) or a polygon of
/// `1..=max_sides` sides at random radii.
fn shape(rng: &mut Rng, c: Vec2, r: f64, max_sides: usize) -> Loop2 {
    match rng.below(4) {
        0 => Loop2::circle(c, r),
        1 => {
            Loop2 { segs: vec![Seg2::Arc { center: c, radius: r, start: 0.0, sweep: PI }, Seg2::Arc { center: c, radius: r, start: PI, sweep: PI }] }
        }
        _ => {
            let n = 1 + rng.below(max_sides);
            let pts: Vec<Vec2> = (0..n)
                .map(|i| {
                    let a = TAU * i as f64 / n as f64;
                    c + Vec2::new(a.det_cos(), a.det_sin()) * (r * rng.range(0.7, 1.0))
                })
                .collect();
            Loop2::polygon(&pts)
        }
    }
}

/// `l` read again: its pieces started elsewhere, sometimes the other way round, each moved by up
/// to about the tolerance, or the whole of it moved or swapped for another loop.
fn reread(rng: &mut Rng, l: &Loop2, tol: f64) -> Loop2 {
    let mut segs = l.segs.clone();
    if !segs.is_empty() {
        let k = rng.below(segs.len());
        segs.rotate_left(k);
    }
    let mut out = Loop2 { segs };
    if rng.chance(0.15) {
        out = out.reversed();
    }
    match rng.below(10) {
        0 => {
            let d = Vec2::new(rng.range(-5.0, 5.0), rng.range(-5.0, 5.0));
            out.segs = out.segs.iter().map(|s| moved(s, d)).collect();
        }
        1 => {
            out.segs.pop();
        }
        2..=4 => {
            let d = rng.jitter(tol);
            out.segs = out.segs.iter().map(|s| moved(s, d)).collect();
        }
        5..=6 => {
            out.segs = out.segs.iter().map(|s| moved(s, rng.jitter(tol))).collect();
        }
        _ => {}
    }
    out
}

/// A face's region: a rectangle round `c` with `holes` holes inside it.
fn region(rng: &mut Rng, c: Vec2, size: f64, holes: usize) -> Region2 {
    let h = size * 0.5;
    let outer = Loop2::polygon(&[c + Vec2::new(-h, -h), c + Vec2::new(h, -h), c + Vec2::new(h, h), c + Vec2::new(-h, h)]);
    let side = (holes as f64).sqrt().ceil().max(1.0);
    let pitch = size / (side + 1.0);
    let holes = (0..holes)
        .map(|i| {
            // Some holes on a grid, some where they fall, a few on top of another.
            let at = if rng.chance(0.6) {
                let (gx, gy) = ((i as f64 % side) + 1.0, (i as f64 / side).floor() + 1.0);
                c + Vec2::new(-h + gx * pitch, -h + gy * pitch)
            } else {
                c + Vec2::new(rng.range(-h, h), rng.range(-h, h))
            };
            shape(rng, at, pitch * 0.3, 12).reversed()
        })
        .collect();
    Region2 { outer, holes }
}

/// `x` read again: its holes in another order, each read again, a hole now and then doubled or
/// lost.
fn reread_region(rng: &mut Rng, x: &Region2, tol: f64) -> Region2 {
    let outer = if rng.chance(0.8) { reread_close(rng, &x.outer, tol) } else { reread(rng, &x.outer, tol) };
    let mut holes: Vec<Loop2> = x.holes.iter().map(|h| if rng.chance(0.85) { reread_close(rng, h, tol) } else { reread(rng, h, tol) }).collect();
    if rng.chance(0.1) && !holes.is_empty() {
        let k = rng.below(holes.len());
        let twin = holes[k].clone();
        let j = rng.below(holes.len());
        holes[j] = twin;
    }
    if rng.chance(0.05) {
        holes.pop();
    }
    rng.shuffle(&mut holes);
    Region2 { outer, holes }
}

/// `l` read again near where it was: its pieces started elsewhere, all moved by one offset round
/// the tolerance.
fn reread_close(rng: &mut Rng, l: &Loop2, tol: f64) -> Loop2 {
    let mut segs = l.segs.clone();
    if !segs.is_empty() {
        let k = rng.below(segs.len());
        segs.rotate_left(k);
    }
    let d = rng.jitter(tol);
    Loop2 { segs: segs.iter().map(|s| moved(s, d)).collect() }
}

/// `l` read again within the tolerance: its pieces started elsewhere, all moved by at most half of
/// it.
fn reread_within(rng: &mut Rng, l: &Loop2, tol: f64) -> Loop2 {
    let mut segs = l.segs.clone();
    if !segs.is_empty() {
        let k = rng.below(segs.len());
        segs.rotate_left(k);
    }
    let d = rng.within(tol);
    Loop2 { segs: segs.iter().map(|s| moved(s, d)).collect() }
}

/// `x` read again within the tolerance, its holes in another order: the same region.
fn same_region_again(rng: &mut Rng, x: &Region2, tol: f64) -> Region2 {
    let outer = reread_within(rng, &x.outer, tol);
    let mut holes: Vec<Loop2> = x.holes.iter().map(|h| reread_within(rng, h, tol)).collect();
    rng.shuffle(&mut holes);
    Region2 { outer, holes }
}

fn countersink(rng: &mut Rng, center: Vec2) -> Countersink {
    Countersink {
        panel: 0,
        center,
        far: rng.chance(0.3),
        outer_radius: rng.range(2.0, 6.0),
        half_angle: [PI / 4.0, 41.0_f64.to_radians(), PI / 6.0][rng.below(3)],
        depth: rng.range(0.5, 1.5),
        head_clearance: if rng.chance(0.3) { rng.range(0.1, 0.5) } else { 0.0 },
    }
}

/// `x` read again: each number off by up to about the tolerance, now and then another face.
fn reread_countersink(rng: &mut Rng, x: &Countersink, tol: f64) -> Countersink {
    let mut y = x.clone();
    y.center += rng.jitter(tol);
    match rng.below(12) {
        0 => y.far = !y.far,
        1 => y.outer_radius += rng.jitter(tol).x,
        2 => y.half_angle += [0.0, 1e-6, 2e-6, -1e-6][rng.below(4)],
        3 => y.depth += rng.jitter(tol).y,
        4 => y.head_clearance += tol * 2.0,
        _ => {}
    }
    y
}

fn recess(rng: &mut Rng, c: Vec2, holes: usize) -> Recess {
    let size = rng.range(4.0, 12.0);
    Recess { panel: 0, region: region(rng, c, size, holes), far: rng.chance(0.3), depth: rng.range(0.2, 1.0) }
}

fn reread_recess(rng: &mut Rng, x: &Recess, tol: f64) -> Recess {
    let mut y = Recess { panel: x.panel, region: reread_region(rng, &x.region, tol), far: x.far, depth: x.depth };
    match rng.below(10) {
        0 => y.far = !y.far,
        1 => y.depth += tol * [0.5, 1.0, 1.5][rng.below(3)],
        _ => {}
    }
    y
}

/// Points spread over a panel: on a grid, at random, or a few on top of each other.
fn spot(rng: &mut Rng, i: usize, n: usize) -> Vec2 {
    let side = (n as f64).sqrt().ceil().max(1.0);
    if rng.chance(0.7) {
        Vec2::new((i as f64 % side) * 15.0, (i as f64 / side).floor() * 15.0)
    } else {
        Vec2::new(rng.range(0.0, 150.0), rng.range(0.0, 150.0))
    }
}

fn mixed_list<T: Clone>(rng: &mut Rng, a: &[T], again: impl Fn(&mut Rng, &T) -> T) -> Vec<T> {
    let mut b: Vec<T> = a.iter().map(|x| again(rng, x)).collect();
    if rng.chance(0.1) && !b.is_empty() {
        let k = rng.below(b.len());
        let twin = b[k].clone();
        let j = rng.below(b.len());
        b[j] = twin;
    }
    if rng.chance(0.05) {
        b.pop();
    }
    rng.shuffle(&mut b);
    b
}

#[test]
fn loops_match_as_the_scan_did_on_random_loops() {
    let mut rng = Rng(0x2795_7a11_c0ff_ee01);
    let (mut same, mut other) = (0, 0);
    for _ in 0..3000 {
        let tol = [TOL, 1e-4, 1e-2][rng.below(3)];
        let (c, r) = (Vec2::new(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0)), rng.range(0.01, 20.0));
        let a = shape(&mut rng, c, r, 3 * SCAN_BELOW);
        let b = if rng.chance(0.7) { reread_close(&mut rng, &a, tol) } else { reread(&mut rng, &a, tol) };
        for (x, y) in [(&a, &b), (&b, &a)] {
            let want = old::same_loop(x, y, tol);
            assert_eq!(same_loop(x, y, tol), want, "{x:?} against {y:?} at {tol}");
            if want { same += 1 } else { other += 1 }
        }
    }
    // Both answers come up often enough to mean something.
    assert!(same > 1000 && other > 1000, "{same} the same, {other} not");
}

#[test]
fn regions_match_as_the_scan_did_on_random_faces() {
    let mut rng = Rng(0x2_7957_beef_0002);
    let (mut same, mut other) = (0, 0);
    for _ in 0..600 {
        let tol = [TOL, 1e-4][rng.below(2)];
        let n = rng.below(2 * SCAN_BELOW + 2);
        let a: Vec<Region2> = (0..n)
            .map(|i| {
                let c = spot(&mut rng, i, n) * 10.0;
                let holes = rng.below(4 * SCAN_BELOW);
                region(&mut rng, c, 100.0, holes)
            })
            .collect();
        let b = if rng.chance(0.5) {
            mixed_list(&mut rng, &a, |rng, x| reread_region(rng, x, tol))
        } else {
            let mut b: Vec<Region2> = a.iter().map(|x| same_region_again(&mut rng, x, tol)).collect();
            rng.shuffle(&mut b);
            b
        };
        for (x, y) in [(&a, &b), (&b, &a)] {
            let want = old::same_regions(x, y, tol);
            assert_eq!(same_regions(x, y, tol), want, "{n} regions at {tol}");
            if want { same += 1 } else { other += 1 }
        }
    }
    assert!(same > 50 && other > 50, "{same} the same, {other} not");
}

#[test]
fn recesses_match_as_the_scan_did_on_random_panels() {
    let mut rng = Rng(0x2_7957_dead_0003);
    let (mut same, mut other) = (0, 0);
    for _ in 0..400 {
        let tol = [TOL, 1e-5][rng.below(2)];
        let n = rng.below(3 * SCAN_BELOW);
        let a: Vec<Recess> = (0..n)
            .map(|i| {
                let c = spot(&mut rng, i, n);
                let holes = rng.below(3);
                recess(&mut rng, c, holes)
            })
            .collect();
        let b = if rng.chance(0.5) {
            mixed_list(&mut rng, &a, |rng, x| reread_recess(rng, x, tol))
        } else {
            let mut b: Vec<Recess> = a.iter().map(|x| Recess { region: same_region_again(&mut rng, &x.region, tol), ..x.clone() }).collect();
            rng.shuffle(&mut b);
            b
        };
        for (x, y) in [(&a, &b), (&b, &a)] {
            let want = old::same_recesses(x, y.iter().collect(), tol);
            assert_eq!(same_recesses(x, y.iter().collect(), tol), want, "{n} recesses at {tol}");
            if want { same += 1 } else { other += 1 }
        }
    }
    assert!(same > 50 && other > 50, "{same} the same, {other} not");
}

#[test]
fn countersinks_match_as_the_scan_did_on_random_panels() {
    let mut rng = Rng(0x2_7957_cafe_0004);
    let (mut same, mut other) = (0, 0);
    for _ in 0..2000 {
        let tol = [TOL * 10.0, 1e-3][rng.below(2)];
        let n = rng.below(4 * SCAN_BELOW);
        let a: Vec<Countersink> = (0..n)
            .map(|i| {
                let c = spot(&mut rng, i, n);
                countersink(&mut rng, c)
            })
            .collect();
        let b = if rng.chance(0.5) {
            mixed_list(&mut rng, &a, |rng, x| reread_countersink(rng, x, tol))
        } else {
            let mut b: Vec<Countersink> = a.iter().map(|x| Countersink { center: x.center + rng.within(tol), ..x.clone() }).collect();
            rng.shuffle(&mut b);
            b
        };
        for (x, y) in [(&a, &b), (&b, &a)] {
            let want = old::same_countersinks(x, y.iter().collect(), tol);
            assert_eq!(same_countersinks(x, y.iter().collect(), tol), want, "{n} countersinks at {tol}");
            if want { same += 1 } else { other += 1 }
        }
    }
    assert!(same > 300 && other > 300, "{same} the same, {other} not");
}

/// Two points within `tol` of each other are always in neighbouring cells of the grid, wherever
/// they fall on the cells: on a cell's edge, a hair either side of it, far out.
#[test]
fn the_grid_never_leaves_out_a_point_within_its_tolerance() {
    let mut rng = Rng(0x2_7957_0005);
    for tol in [1e-9, TOL, 1e-3, 0.5, 7.0, 1e6] {
        let cell = 2.0 * tol;
        for _ in 0..4000 {
            // A cell's edge, or near it, near the origin or far out.
            let k = [rng.range(-50.0, 50.0).floor(), rng.range(-1e9, 1e9).floor(), 0.0][rng.below(3)];
            let edge = k * cell;
            let base = Vec2::new(edge + [0.0, f64::EPSILON * edge.abs(), -tol * 1e-9, rng.range(-tol, tol)][rng.below(4)], rng.range(-1e3, 1e3));
            let d = rng.jitter(tol);
            let other = base + d;
            let grid = Near::new(tol, [(0, other), (1, base + Vec2::new(tol * 5.0, 0.0))]).unwrap_or_else(|| panic!("{base:?} won't key at {tol}"));
            let found = grid.around(base).unwrap_or_default();
            if other.dist(base) <= tol {
                assert!(found.contains(&0), "{other:?} within {tol} of {base:?} left out");
            }
        }
    }
}

#[test]
fn numbers_the_grid_cant_key_fall_back_to_the_scan() {
    for tol in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MAX] {
        assert!(Near::new(tol, [(0, Vec2::new(1.0, 1.0))]).is_none(), "{tol}");
    }
    for p in [Vec2::new(f64::NAN, 0.0), Vec2::new(0.0, f64::INFINITY), Vec2::new(1e300, 0.0), Vec2::new(0.0, -1e300)] {
        assert!(Near::new(TOL, [(0, Vec2::new(1.0, 1.0)), (1, p)]).is_none(), "{p:?}");
        let grid = Near::new(TOL, [(0, Vec2::new(1.0, 1.0))]);
        assert!(grid.is_some_and(|g| g.around(p).is_none()), "{p:?}");
    }
}

/// Many loops or pieces at once with numbers that send the grid back to the scan, and loops
/// exactly the tolerance apart: the answers are the scan's.
#[test]
fn edge_cases_match_as_the_scan_did() {
    let ring = |c: Vec2| Loop2::circle(c, 1.0).reversed();
    let holes = |at: &dyn Fn(usize) -> Vec2| -> Vec<Loop2> { (0..3 * SCAN_BELOW).map(|i| ring(at(i))).collect() };
    let grid = |i: usize| Vec2::new((i % 5) as f64 * 4.0, (i / 5) as f64 * 4.0);
    let outer = Loop2::polygon(&[Vec2::new(-10.0, -10.0), Vec2::new(40.0, -10.0), Vec2::new(40.0, 40.0), Vec2::new(-10.0, 40.0)]);
    let face = |hs: Vec<Loop2>| Region2 { outer: outer.clone(), holes: hs };
    let base = face(holes(&grid));
    let mut cases: Vec<(String, Region2, Region2, f64)> = Vec::new();
    // Each hole exactly the tolerance off, along an axis and at a slant: a power of two off whole
    // numbers, so the distance is the tolerance to the last bit along an axis.
    let exact = 2f64.det_powi(-20);
    for (name, d) in [("along x", Vec2::new(exact, 0.0)), ("along y", Vec2::new(0.0, -exact)), ("slant", Vec2::new(exact * 0.6, exact * 0.8))] {
        cases.push((format!("exactly at the tolerance {name}"), base.clone(), face(holes(&|i| grid(i) + d)), exact));
        cases.push((format!("a hair past the tolerance {name}"), base.clone(), face(holes(&|i| grid(i) + d * (1.0 + 1e-6))), exact));
    }
    // A hole at a number the grid won't key, on either side.
    for bad in [f64::NAN, f64::INFINITY, 1e300, -1e300] {
        let mut odd = holes(&grid);
        odd[5] = ring(Vec2::new(bad, 3.0));
        cases.push((format!("a hole at {bad}"), base.clone(), face(odd.clone()), TOL));
        cases.push((format!("a hole at {bad}, the other way"), face(odd.clone()), base.clone(), TOL));
        cases.push((format!("both with a hole at {bad}"), face(odd.clone()), face(odd), TOL));
    }
    // Every hole the same, doubled holes, a hole of no pieces.
    cases.push(("every hole the same".into(), face(holes(&|_| Vec2::ZERO)), face(holes(&|_| Vec2::ZERO)), TOL));
    let mut doubled = holes(&grid);
    doubled[3] = doubled[4].clone();
    cases.push(("a hole doubled".into(), face(doubled.clone()), base.clone(), TOL));
    cases.push(("a hole doubled, the other way".into(), base.clone(), face(doubled), TOL));
    let mut empty = holes(&grid);
    empty[7] = Loop2 { segs: Vec::new() };
    cases.push(("a hole of no pieces".into(), face(empty.clone()), face(empty.clone()), TOL));
    cases.push(("a hole of no pieces, against none".into(), face(empty), base.clone(), TOL));
    // Tolerances the grid won't take.
    for tol in [0.0, f64::NAN, f64::INFINITY, 1e300, 5e-324] {
        cases.push((format!("at tolerance {tol}"), base.clone(), face(holes(&grid)), tol));
    }
    for (name, a, b, tol) in &cases {
        let want = old::same_regions(std::slice::from_ref(a), std::slice::from_ref(b), *tol);
        assert_eq!(same_regions(std::slice::from_ref(a), std::slice::from_ref(b), *tol), want, "{name}");
        // The same loops as many regions, and as one loop of many pieces.
        let (xs, ys): (Vec<Region2>, Vec<Region2>) =
            (a.holes.iter().map(|h| face(vec![h.clone()])).collect(), b.holes.iter().map(|h| face(vec![h.clone()])).collect());
        assert_eq!(same_regions(&xs, &ys, *tol), old::same_regions(&xs, &ys, *tol), "{name}, as regions");
        let flat = |r: &Region2| Loop2 { segs: r.holes.iter().flat_map(|h| h.segs.clone()).collect() };
        assert_eq!(same_loop(&flat(a), &flat(b), *tol), old::same_loop(&flat(a), &flat(b), *tol), "{name}, as one loop");
    }
    // Exactly at the tolerance is the same, past it isn't: the cases above test both answers.
    assert!(same_regions(std::slice::from_ref(&cases[0].1), std::slice::from_ref(&cases[0].2), exact));
    assert!(!same_regions(std::slice::from_ref(&cases[1].1), std::slice::from_ref(&cases[1].2), exact));
    // Countersinks exactly the tolerance apart, doubled, at odd numbers.
    let cs = |c: Vec2| Countersink { panel: 0, center: c, far: false, outer_radius: 3.0, half_angle: PI / 4.0, depth: 1.0, head_clearance: 0.0 };
    let tol = 2f64.det_powi(-17);
    let at = |d: Vec2| -> Vec<Countersink> { (0..3 * SCAN_BELOW).map(|i| cs(grid(i) + d)).collect() };
    let mut lists: Vec<(Vec<Countersink>, Vec<Countersink>)> = vec![
        (at(Vec2::ZERO), at(Vec2::new(tol, 0.0))),
        (at(Vec2::ZERO), at(Vec2::new(0.0, tol * (1.0 + 1e-6)))),
        (at(Vec2::ZERO), at(Vec2::new(tol * 0.6, -tol * 0.8))),
    ];
    for bad in [f64::NAN, f64::INFINITY, 1e300] {
        let mut odd = at(Vec2::ZERO);
        odd[2].center = Vec2::new(bad, 0.0);
        lists.push((odd.clone(), at(Vec2::ZERO)));
        lists.push((at(Vec2::ZERO), odd.clone()));
        lists.push((odd.clone(), odd));
    }
    let mut doubled = at(Vec2::ZERO);
    doubled[1] = doubled[2].clone();
    lists.push((doubled.clone(), at(Vec2::ZERO)));
    lists.push((at(Vec2::ZERO), doubled));
    lists.push((vec![cs(Vec2::ZERO); 3 * SCAN_BELOW], vec![cs(Vec2::ZERO); 3 * SCAN_BELOW]));
    for (i, (a, b)) in lists.iter().enumerate() {
        assert_eq!(same_countersinks(a, b.iter().collect(), tol), old::same_countersinks(a, b.iter().collect(), tol), "countersinks {i}");
    }
    assert!(same_countersinks(&lists[0].0, lists[0].1.iter().collect(), tol));
    // Recesses exactly the tolerance apart.
    let rc = |c: Vec2| moved_recess(&Recess { panel: 0, region: face(Vec::new()), far: false, depth: 0.5 }, c);
    let ra: Vec<Recess> = (0..3 * SCAN_BELOW).map(|i| rc(grid(i) * 20.0)).collect();
    for d in [Vec2::new(exact, 0.0), Vec2::new(0.0, exact * (1.0 + 1e-6)), Vec2::new(f64::NAN, 0.0)] {
        let rb: Vec<Recess> = (0..3 * SCAN_BELOW).map(|i| rc(grid(i) * 20.0 + d)).collect();
        assert_eq!(same_recesses(&ra, rb.iter().collect(), exact), old::same_recesses(&ra, rb.iter().collect(), exact), "recesses {d:?}");
    }
    assert!(same_recesses(&ra, (0..3 * SCAN_BELOW).map(|i| rc(grid(i) * 20.0 + Vec2::new(exact, 0.0))).collect::<Vec<_>>().iter().collect(), exact));
}

/// Recess `r` with its region moved by `d`.
fn moved_recess(r: &Recess, d: Vec2) -> Recess {
    let shift = |l: &Loop2| Loop2 { segs: l.segs.iter().map(|s| moved(s, d)).collect() };
    Recess { region: Region2 { outer: shift(&r.region.outer), holes: r.region.holes.iter().map(shift).collect() }, ..r.clone() }
}

/// A realistic panel: a perforated sheet's two faces, its countersinks and recesses, and a long
/// outline read again. Old and new answers and the counts of each.
struct Scenario {
    name: &'static str,
    before: (bool, u64, u64),
    after: (bool, u64, u64),
    /// How many times fewer tests the index must run at least.
    factor: u64,
    /// The tests the exact match alone costs, where the index must leave nothing else to test.
    only_the_match: Option<u64>,
}

fn scenarios() -> Vec<Scenario> {
    let mut out = Vec::new();
    // A perforated panel 600 × 400 with 20 × 20 holes, its far face read a hair off.
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(600.0, 0.0), Vec2::new(600.0, 400.0), Vec2::new(0.0, 400.0)]);
    let holes = |d: Vec2| -> Vec<Loop2> {
        (0..400).map(|i| Loop2::circle(Vec2::new(25.0 + (i % 20) as f64 * 25.0, 25.0 + (i / 20) as f64 * 17.0) + d, 2.5).reversed()).collect()
    };
    let near = vec![Region2 { outer: outer.clone(), holes: holes(Vec2::ZERO) }];
    let far = vec![Region2 { outer: outer.clone(), holes: holes(Vec2::new(1e-7, -1e-7)) }];
    out.push(Scenario {
        name: "400 holes, near face vs far face",
        before: counted(|| old::same_regions(&near, &far, TOL)),
        after: counted(|| same_regions(&near, &far, TOL)),
        factor: 20,
        only_the_match: None,
    });
    // 300 countersinks read again.
    let cs: Vec<Countersink> = (0..300)
        .map(|i| Countersink {
            panel: 0,
            center: Vec2::new(10.0 + (i % 20) as f64 * 20.0, 10.0 + (i / 20) as f64 * 20.0),
            far: i % 3 == 0,
            outer_radius: 4.0,
            half_angle: PI / 4.0,
            depth: 1.0,
            head_clearance: 0.0,
        })
        .collect();
    let again: Vec<Countersink> = cs.iter().map(|c| Countersink { center: c.center + Vec2::new(3e-6, 0.0), ..c.clone() }).collect();
    out.push(Scenario {
        name: "300 countersinks read again",
        before: counted(|| old::same_countersinks(&again, cs.iter().collect(), TOL * 10.0)),
        after: counted(|| same_countersinks(&again, cs.iter().collect(), TOL * 10.0)),
        factor: 20,
        only_the_match: None,
    });
    // 64 recesses, each a pocket with a boss in it, read again.
    let pocket = |c: Vec2| Region2 {
        outer: Loop2::polygon(&[c, c + Vec2::new(8.0, 0.0), c + Vec2::new(8.0, 6.0), c + Vec2::new(0.0, 6.0)]),
        holes: vec![Loop2::circle(c + Vec2::new(4.0, 3.0), 1.0).reversed()],
    };
    let rs: Vec<Recess> = (0..64)
        .map(|i| Recess { panel: 0, region: pocket(Vec2::new((i % 8) as f64 * 12.0, (i / 8) as f64 * 10.0)), far: false, depth: 0.6 })
        .collect();
    let fresh: Vec<Recess> = rs.iter().map(|r| moved_recess(r, Vec2::new(0.0, 2e-7))).collect();
    out.push(Scenario {
        name: "64 recesses read again",
        before: counted(|| old::same_recesses(&fresh, rs.iter().collect(), TOL)),
        after: counted(|| same_recesses(&fresh, rs.iter().collect(), TOL)),
        // Each recess's one candidate is its own, whose exact match costs 11 tests: the pair, the
        // outline (one call, its 4 starts found after 1, 1, 2 and 3 pieces) and the boss (one
        // call, one piece). The scan tests 6 more for each recess before it, so the factor grows
        // with their number: about 18 for 64.
        factor: 10,
        only_the_match: Some(64 * 11),
    });
    // An outline of 2048 lines read again, starting elsewhere.
    let pts: Vec<Vec2> = (0..2048)
        .map(|i| Vec2::new(300.0, 200.0) + Vec2::new((TAU * i as f64 / 2048.0).det_cos(), (TAU * i as f64 / 2048.0).det_sin()) * 150.0)
        .collect();
    let long = Loop2::polygon(&pts);
    let mut turned = long.segs.clone();
    turned.rotate_left(700);
    let turned = Loop2 { segs: turned.iter().map(|s| moved(s, Vec2::new(-4e-7, 0.0))).collect() };
    out.push(Scenario {
        name: "an outline of 2048 lines read again",
        before: counted(|| old::same_loop(&turned, &long, TOL)),
        after: counted(|| same_loop(&turned, &long, TOL)),
        factor: 20,
        only_the_match: None,
    });
    out
}

/// The index cuts the tests the matching runs on a realistic panel by a large factor, with the
/// same answers.
#[test]
fn the_index_cuts_the_tests_on_a_realistic_panel() {
    for s in scenarios() {
        assert_eq!(s.before.0, s.after.0, "{}", s.name);
        assert!(s.after.0, "{} should match", s.name);
        let (before, after) = (s.before.1 + s.before.2, s.after.1 + s.after.2);
        assert!(before >= s.factor * after, "{}: {before} tests before, {after} after", s.name);
        if let Some(only) = s.only_the_match {
            assert_eq!(after, only, "{}: the index left more than the match to test", s.name);
        }
    }
}

/// `cargo test -p solidcraft-doc --lib sheet_surface_cuts::match_tests::bench -- --ignored --nocapture`
#[test]
#[ignore]
fn bench() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for s in scenarios() {
        assert_eq!(s.before.0, s.after.0, "{}", s.name);
        for (what, before, after) in [("same_loop calls", s.before.1, s.after.1), ("pairs tested", s.before.2, s.after.2)] {
            let speedup = if after == 0 { "n/a".to_string() } else { format!("{:.1}x", before as f64 / after as f64) };
            println!("| {} ({what}) | {before} | {after} | {speedup} |", s.name);
        }
    }
}
