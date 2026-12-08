//! Parity of the grid-assisted [`chain`] with the original linear scan, and its predicate counts.

use super::*;
use solidcraft_math::det::DetMath;
use std::cell::Cell;

thread_local! {
    static OLD_CALLS: Cell<usize> = const { Cell::new(0) };
}

fn old_touches(s: &Seg2, end: Vec2, close: f64) -> bool {
    OLD_CALLS.with(|c| c.set(c.get() + 1));
    s.start().distance(end) <= close || s.end().distance(end) <= close
}

/// The original `chain`: a linear `position` over the remaining pieces at every step.
fn chain_old(segs: Vec<Seg2>, tolerance: f64) -> Result<Loop2> {
    let close = 10.0 * tolerance;
    let mut iter = segs.into_iter();
    let first = iter.next().ok_or_else(|| invalid("gusset support face has an empty loop"))?;
    let mut segs: Vec<_> = iter.collect();
    let mut out = vec![first];
    while !segs.is_empty() {
        let end = out.last().map(Seg2::end).ok_or_else(|| invalid("gusset support face has an empty loop"))?;
        let next = segs.iter().position(|s| old_touches(s, end, close));
        let i = next.ok_or_else(|| invalid("gusset support face has an open loop"))?;
        let s = *segs.get(i).ok_or_else(|| invalid("gusset support face has an open loop"))?;
        let last = segs.pop().ok_or_else(|| invalid("gusset support face has an open loop"))?;
        if let Some(slot) = segs.get_mut(i) {
            *slot = last;
        }
        out.push(if s.start().distance(end) <= close { s } else { s.reversed() });
    }
    if out.first().zip(out.last()).is_none_or(|(a, b)| a.start().distance(b.end()) > close) {
        return Err(invalid("gusset support face has an open loop"));
    }
    Ok(Loop2 { segs: out })
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 31) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
    Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
}

/// A closed ring of `n` pieces, shuffled and with random orientations.
fn ring(rng: &mut Lcg, n: usize, radius: f64, jitter: f64) -> Vec<Seg2> {
    let pts: Vec<(f64, f64)> = (0..n)
        .map(|k| {
            let t = k as f64 / n as f64 * std::f64::consts::TAU;
            (radius * t.det_cos() + (rng.unit() - 0.5) * jitter, radius * t.det_sin() + (rng.unit() - 0.5) * jitter)
        })
        .collect();
    let mut segs: Vec<Seg2> = (0..n)
        .map(|k| {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            if rng.below(2) == 0 { line(a, b) } else { line(b, a) }
        })
        .collect();
    // Keep the first piece, shuffle the rest.
    for i in (2..n).rev() {
        segs.swap(1 + rng.below(i), i);
    }
    segs
}

fn same(segs: Vec<Seg2>, tol: f64) {
    let new = chain(segs.clone(), tol);
    let old = chain_old(segs, tol);
    assert_eq!(format!("{new:?}"), format!("{old:?}"));
}

#[test]
fn random_rings_match() {
    let mut rng = Lcg(0x5eed);
    for round in 0..300 {
        let n = 1 + rng.below(60);
        let tol = [1e-6, 1e-3, 0.05, 1.0][round % 4];
        let jitter = tol * 10.0 * rng.unit() * 0.9;
        let radius = 5.0 + 50.0 * rng.unit();
        same(ring(&mut rng, n, radius, jitter), tol);
    }
}

#[test]
fn random_soup_matches() {
    // Pieces that mostly don't chain: errors and ties must agree too.
    let mut rng = Lcg(77);
    for round in 0..300 {
        let n = 1 + rng.below(40);
        let span = [1.0, 5.0, 100.0][round % 3];
        let segs: Vec<Seg2> = (0..n).map(|_| line((rng.unit() * span, rng.unit() * span), (rng.unit() * span, rng.unit() * span))).collect();
        same(segs, 0.1);
    }
}

#[test]
fn duplicates_and_ties_pick_the_same_piece() {
    // Several pieces touch the same end: the lowest remaining slot must win.
    let a = line((0.0, 0.0), (1.0, 0.0));
    let b = line((1.0, 0.0), (1.0, 1.0));
    let c = line((1.0, 1.0), (1.0, 0.0));
    let d = line((1.0, 0.0), (0.0, 0.0));
    same(vec![a, b, b, c, d, b], 1e-6);
    same(vec![a, d, d, a, b, c], 1e-6);
    same(vec![a, a, a, a, a], 1e-6);
}

#[test]
fn exactly_at_the_tolerance_matches() {
    // Distance exactly `close`, a hair under and a hair over, on both axes and diagonally.
    let tol = 0.1;
    let close = 10.0 * tol;
    for gap in [close, close * (1.0 - 1e-12), close * (1.0 + 1e-12), close * 2.0, close * 0.5] {
        for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.6, 0.8)] {
            let a = line((0.0, 0.0), (10.0, 0.0));
            let b = line((10.0 + gap * dx, gap * dy), (0.0, 0.0));
            same(vec![a, b], tol);
            same(vec![a, b, line((0.0, 0.0), (10.0, 0.0))], tol);
        }
    }
    // Pieces straddling a cell border.
    let cell = 2.0 * close;
    for k in [-3.0, -1.0, 0.0, 1.0, 7.0] {
        let x = k * cell;
        let a = line((x - 5.0, 0.0), (x - 1e-15, 0.0));
        let b = line((x + 1e-15, 0.0), (x + 5.0, 0.0));
        let c = line((x + 5.0, 0.0), (x - 5.0, 0.0));
        same(vec![a, b, c], tol);
    }
}

#[test]
fn degenerate_and_nonfinite_fall_back() {
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    let ok = line((0.0, 0.0), (1.0, 0.0));
    let back = line((1.0, 0.0), (0.0, 0.0));
    let dot = line((1.0, 0.0), (1.0, 0.0));
    same(vec![], 0.1);
    same(vec![ok], 0.1);
    same(vec![ok, dot, back], 0.1);
    same(vec![dot, dot, dot], 0.1);
    same(vec![ok, line((nan, 0.0), (0.0, 0.0)), back], 0.1);
    same(vec![ok, line((1.0, 0.0), (inf, 0.0)), back], 0.1);
    same(vec![line((nan, nan), (nan, nan)), back], 0.1);
    same(vec![ok, line((1e300, 0.0), (0.0, 0.0)), back], 0.1);
    same(vec![line((1e300, 1e300), (1e300, 1e300)), line((1e300, 1e300), (0.0, 0.0))], 0.1);
    for tol in [0.0, -1.0, nan, inf, 1e300] {
        same(vec![ok, back, ok, back], tol);
    }
}

#[test]
fn open_loops_agree() {
    let mut rng = Lcg(5);
    for _ in 0..50 {
        let mut segs = ring(&mut rng, 20, 10.0, 0.0);
        segs.remove(1 + rng.below(19));
        same(segs, 1e-3);
    }
}

fn predicate_counts(segs: &[Seg2], tol: f64) -> (usize, usize) {
    OLD_CALLS.with(|c| c.set(0));
    PREDICATE_CALLS.with(|c| c.set(0));
    let old = chain_old(segs.to_vec(), tol);
    let new = chain(segs.to_vec(), tol);
    assert_eq!(format!("{new:?}"), format!("{old:?}"));
    (OLD_CALLS.with(Cell::get), PREDICATE_CALLS.with(Cell::get))
}

#[test]
fn predicate_calls_drop_by_a_large_factor() {
    let mut rng = Lcg(2024);
    let segs = ring(&mut rng, 1500, 400.0, 0.0);
    let (old, new) = predicate_counts(&segs, 1e-4);
    assert!(new * 50 < old, "old {old}, new {new}");
}

/// Prints the predicate counts before and after on a shuffled ring: `--ignored --nocapture`.
#[test]
#[ignore = "bench: prints counts"]
fn bench_chain_counts() {
    for n in [500, 2000, 8000] {
        let mut rng = Lcg(9);
        let segs = ring(&mut rng, n, 1000.0, 0.0);
        let (old, new) = predicate_counts(&segs, 1e-4);
        println!("chain pieces={n} predicate calls: before={old} after={new}");
    }
}
