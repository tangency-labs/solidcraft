//! Tests of the nesting lists: the first version of `container_lists` is kept here as the
//! reference, and the faster one must give the same answer, in the same order.
#![allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_cmp)]
use super::*;

/// `container_lists` as it was before the boxes chose the loops to ask: every larger loop is asked
/// about every probe. Also gives the number of `contains` calls.
fn container_lists_ref(loops: &[Loop], areas: &[f64]) -> (Vec<Vec<usize>>, usize) {
    let probes: Vec<Vec2> = loops.iter().map(Loop::interior_probe).collect();
    let mut containers: Vec<Vec<usize>> = Vec::new();
    let mut calls = 0;
    for (i, &q) in probes.iter().enumerate() {
        let ai = areas.get(i).copied().unwrap_or(0.0);
        containers.push(
            loops
                .iter()
                .enumerate()
                .filter(|&(j, other)| {
                    let larger = j != i && areas.get(j).copied().unwrap_or(0.0) > ai;
                    calls += usize::from(larger);
                    larger && other.contains(q)
                })
                .map(|(j, _)| j)
                .collect(),
        );
    }
    (containers, calls)
}

fn counted(loops: &[Loop], areas: &[f64]) -> (Vec<Vec<usize>>, usize) {
    CONTAINS_CALLS.with(|c| c.set(0));
    let r = container_lists(loops, areas);
    (r, CONTAINS_CALLS.with(std::cell::Cell::get))
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// A seeded stream of numbers in `[0, 1)`.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        (mix(self.0) >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop {
    let (a, b, c, d) = (Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1));
    Loop::new(vec![Prim::line(a, b), Prim::line(b, c), Prim::line(c, d), Prim::line(d, a)], None).unwrap()
}

fn disc(x: f64, y: f64, r: f64) -> Loop {
    Loop::new(vec![Prim::arc(Vec2::new(x, y), r, 0.0, TAU)], None).unwrap()
}

fn areas_of(loops: &[Loop]) -> Vec<f64> {
    loops.iter().map(|l| l.signed_area().abs()).collect()
}

fn same(loops: &[Loop], areas: &[f64]) -> (usize, usize) {
    let (old, old_calls) = container_lists_ref(loops, areas);
    let (new, new_calls) = counted(loops, areas);
    assert_eq!(old, new);
    (old_calls, new_calls)
}

/// Cells in a grid, each with a square hole in it.
fn plate(n: usize) -> Vec<Loop> {
    let mut loops = Vec::new();
    for gx in 0..n {
        for gy in 0..n {
            let (x, y) = (gx as f64 * 10.0, gy as f64 * 10.0);
            loops.push(rect(x, y, x + 9.0, y + 9.0));
            loops.push(rect(x + 2.0, y + 2.0, x + 7.0, y + 7.0));
        }
    }
    loops
}

#[test]
fn random_loops_give_the_same_lists() {
    let mut rng = Rng(7);
    for round in 0..40 {
        let count = 1 + (rng.next() * 60.0) as usize;
        // A small span makes the loops overlap and nest a lot; a large one leaves them apart.
        let span = if round % 2 == 0 { 20.0 } else { 200.0 };
        let mut loops = Vec::new();
        for _ in 0..count {
            let (x, y) = ((rng.next() * span).round(), (rng.next() * span).round());
            let (w, h) = (1.0 + (rng.next() * 15.0).round(), 1.0 + (rng.next() * 15.0).round());
            if rng.next() < 0.3 {
                loops.push(disc(x, y, w * 0.5));
            } else {
                loops.push(rect(x, y, x + w, y + h));
            }
        }
        same(&loops, &areas_of(&loops));
    }
}

#[test]
fn nested_squares_and_duplicates() {
    let mut loops: Vec<Loop> = (0..12).map(|k| rect(k as f64, k as f64, 30.0 - k as f64, 30.0 - k as f64)).collect();
    loops.push(loops[3].clone());
    loops.push(loops[3].reversed());
    loops.push(disc(15.0, 15.0, 2.0));
    same(&loops, &areas_of(&loops));
    // Same areas for all: nothing is larger than anything.
    same(&loops, &vec![1.0; loops.len()]);
}

#[test]
fn probe_exactly_on_a_box_edge() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    let p = a.interior_probe();
    // Other loops whose box edge is exactly at the probe, on each side, and one a hair off.
    let loops = vec![
        a.clone(),
        rect(p.x, -5.0, 30.0, 30.0),
        rect(-30.0, -5.0, p.x, 30.0),
        rect(-5.0, p.y, 30.0, 30.0),
        rect(-5.0, -30.0, 30.0, p.y),
        rect(p.x.next_up(), -5.0, 30.0, 30.0),
        rect(-30.0, -5.0, p.x.next_down(), 30.0),
        rect(-5.0, p.y.next_up(), 30.0, 30.0),
        rect(-5.0, -30.0, 30.0, p.y.next_down()),
    ];
    let mut areas = vec![1e3; loops.len()];
    areas[0] = 1.0;
    same(&loops, &areas);
}

#[test]
fn degenerate_loops_and_odd_areas() {
    let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0));
    let flat = Loop::new(vec![Prim::line(a, b), Prim::line(b, a)], None).unwrap();
    let dot = Loop::new(vec![Prim::line(a, a)], None).unwrap();
    let loops = vec![flat, dot, rect(-1.0, -1.0, 6.0, 6.0), rect(0.0, 0.0, 5.0, 5.0)];
    same(&loops, &areas_of(&loops));
    let odd = [f64::NAN, f64::INFINITY, -1.0, 0.0];
    same(&loops, &odd);
    same(&loops, &[]);
    same(&loops, &[1.0, 2.0]);
}

#[test]
fn huge_and_non_finite_probes_ask_every_loop() {
    // The long side overflows, so the probe of the first loop is not a number.
    let big = f64::MAX;
    let corner = |x: f64, y: f64| Vec2::new(x, y);
    let pts = [corner(1.0, -big), corner(1.0, big), corner(0.0, big), corner(0.0, -big)];
    let wide = Loop::new((0..4).map(|k| Prim::line(pts[k], pts[(k + 1) % 4])).collect(), None).unwrap();
    assert!(!wide.interior_probe().x.is_finite() || !wide.interior_probe().y.is_finite());
    let loops = vec![wide, rect(-1e300, -1e300, 1e300, 1e300), rect(0.0, 0.0, 1.0, 1.0), disc(1e300, 0.0, 1e299)];
    same(&loops, &areas_of(&loops));
    same(&loops, &[1.0, 5.0, 3.0, 4.0]);
}

#[test]
fn keepout_roles_are_unchanged() {
    let loops = plate(6);
    let areas = areas_of(&loops);
    let roles = keepout_loops(&loops);
    let (old, _) = container_lists_ref(&loops, &areas);
    let expected: Vec<bool> = old.iter().map(|c| c.len() % 2 == 1).collect();
    assert_eq!(roles, expected);
    assert!(roles.iter().any(|&k| k) && roles.iter().any(|&k| !k));
}

#[test]
fn most_loops_reached_still_gives_the_same_lists() {
    // MAX_LOOPS loops, all sharing one wide box.
    let loops: Vec<Loop> = (0..MAX_LOOPS).map(|k| rect(0.0, k as f64, 100.0 + k as f64, k as f64 + 0.5 + (k % 7) as f64)).collect();
    same(&loops, &areas_of(&loops));
}

#[test]
fn far_fewer_loops_are_asked() {
    let loops = plate(20);
    let (old_calls, new_calls) = same(&loops, &areas_of(&loops));
    assert!(old_calls >= 50 * new_calls.max(1), "{old_calls} {new_calls}");
}

#[test]
#[ignore = "prints the counts"]
fn bench_counts() {
    for n in [10, 20, 30, 40] {
        let loops = plate(n);
        let (old_calls, new_calls) = same(&loops, &areas_of(&loops));
        println!("loops {}: contains calls before {old_calls}, after {new_calls}", loops.len());
    }
}
