//! [`super::chain`] finds the curves that meet a corner through an index of the pool's ends
//! (#28131) instead of testing every pool curve at every corner, which Offset paid on every hover
//! frame through [`super::offset_leaves_out`]. The former walk is kept here as the reference: the
//! chains, closures, strays and answers must be the same, bit for bit.

use std::cell::Cell;
use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_4, TAU};

use cad_values::Vec2;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{ConstraintKind, CurveKind, Sketch};

use super::{
    CHAIN_MEETS, CLOSING_TRIES, END_CELL, ENDPOINT_JOIN, chain, coincident_points, find_point, offset_leaves_out, offset_pool, union_points,
};

thread_local! {
    static BEFORE_MEETS: Cell<usize> = const { Cell::new(0) };
}

fn before_meets() -> usize {
    BEFORE_MEETS.with(Cell::get)
}

fn after_meets() -> usize {
    CHAIN_MEETS.with(Cell::get)
}

/// The former [`super::chain`], verbatim but for the counter: every corner tested against the
/// whole pool.
fn chain_before(sk: &Sketch, start: usize, pool: &[usize], picks: &[usize]) -> (Vec<(usize, bool)>, bool, Vec<usize>) {
    let groups = coincident_points(sk);
    let root = |i: usize| groups.get(i).copied().unwrap_or(i);
    let endpoints: Vec<_> = sk.curves.iter().map(|c| c.kind.ends().map(|(a, b)| (root(a), root(b)))).collect();
    let ends = |c: usize| endpoints.get(c).copied().flatten();
    let Some((s0, s1)) = ends(start) else { return (vec![(start, true)], true, Vec::new()) };
    let mut parent: Vec<usize> = (0..sk.points.len()).collect();
    for constraint in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = constraint.kind {
            union_points(&mut parent, p, q);
        }
    }
    let group: Vec<usize> = (0..parent.len()).map(|i| find_point(&mut parent, i)).collect();
    let same = |a: usize, b: usize| -> bool {
        if a == b {
            return true;
        }
        if group.get(a).zip(group.get(b)).is_some_and(|(x, y)| x == y) {
            return true;
        }
        match (sk.point(a), sk.point(b)) {
            (Some(p), Some(q)) if p.is_finite() && q.is_finite() => p.dist(q) <= ENDPOINT_JOIN,
            _ => false,
        }
    };
    let meets = |c: usize, at: usize| {
        BEFORE_MEETS.with(|n| n.set(n.get() + 1));
        ends(c).is_some_and(|(a, b)| same(a, at) || same(b, at))
    };
    let walk = |picked: &[usize]| -> (Vec<(usize, bool)>, bool) {
        let next = |from: usize, at: usize, used: &[usize]| -> Option<usize> {
            let others: Vec<usize> = pool.iter().copied().filter(|c| *c != from && meets(*c, at)).collect();
            let chosen = match others.as_slice() {
                [only] => *only,
                _ => match others.iter().copied().filter(|c| picked.contains(c)).collect::<Vec<_>>().as_slice() {
                    [only] => *only,
                    _ => return None,
                },
            };
            (!used.contains(&chosen)).then_some(chosen)
        };
        let mut fwd = vec![(start, true)];
        let mut used = vec![start];
        let (mut cur, mut at) = (start, s1);
        while let Some(n) = next(cur, at, &used) {
            let Some((a, b)) = ends(n) else { break };
            let forward = same(a, at);
            fwd.push((n, forward));
            used.push(n);
            cur = n;
            at = if forward { b } else { a };
            if used.len() > 10_000 {
                break;
            }
        }
        if fwd.len() > 1 && same(at, s0) {
            return (fwd, true);
        }
        let stopped = at;
        let (mut cur, mut at) = (start, s0);
        let mut back = Vec::new();
        while let Some(n) = next(cur, at, &used) {
            let Some((a, b)) = ends(n) else { break };
            let forward = same(b, at);
            back.push((n, forward));
            used.push(n);
            cur = n;
            at = if forward { a } else { b };
            if used.len() > 10_000 {
                break;
            }
        }
        let joined = !back.is_empty() && same(at, stopped);
        back.reverse();
        back.extend(fwd);
        (back, joined)
    };
    let branch = |c: usize| ends(c).is_some_and(|(a, b)| [a, b].into_iter().any(|at| pool.iter().filter(|o| meets(**o, at)).count() > 2));
    let (order, closed) = (1..=picks.len())
        .filter(|k| *k == 1 || picks.get(k - 1).is_some_and(|c| branch(*c)))
        .take(CLOSING_TRIES)
        .find_map(|k| picks.get(..k).map(walk).filter(|w| w.1))
        .unwrap_or_else(|| walk(picks));
    let strays = if closed {
        let corners: Vec<usize> = order.iter().filter_map(|(c, _)| ends(*c)).flat_map(|(a, b)| [a, b]).collect();
        let stray = |p: &usize| pool.contains(p) && !order.iter().any(|(c, _)| c == p) && corners.iter().any(|at| meets(*p, *at));
        picks.iter().copied().filter(stray).collect()
    } else {
        Vec::new()
    };
    (order, closed, strays)
}

/// The former [`super::offset_leaves_out`], verbatim, on [`chain_before`].
fn offset_leaves_out_before(sk: &Sketch, picks: &[String], id: &str, use_chain: bool) -> bool {
    let Some(next) = sk.curve_index(id) else { return false };
    let mut pending: Vec<usize> = picks.iter().filter_map(|id| sk.curve_index(id)).collect();
    if pending.contains(&next) {
        return false;
    }
    pending.push(next);
    let eligible: HashSet<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
    while let Some(&first) = pending.first().filter(|c| **c != next && pending.contains(&next)) {
        let pool = offset_pool(sk, first, &pending, &eligible, use_chain);
        let (order, _, strays) = chain_before(sk, first, &pool, &pending);
        if strays.contains(&next) {
            return true;
        }
        pending.retain(|c| *c != first && !strays.contains(c) && !order.iter().any(|(o, _)| o == c));
    }
    false
}

/// SplitMix64: a fixed seed gives the same sketches on every run.
struct Rng(u64);

impl Rng {
    fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.bits() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.bits() % 100 < percent
    }
}

/// How far a point lies from its anchor: on it, inside the join distance, exactly at it, just
/// past it, and a cell or more away.
const NUDGES: [f64; 8] = [0.0, 3e-5, 7e-5, ENDPOINT_JOIN, 1.0001e-4, 2.5e-4, END_CELL, 1.2e-3];

/// Lines, arcs and circles between points that often share a place (a few anchors, nudged),
/// some construction, some ends tied by coincident constraints.
fn random_sketch(rng: &mut Rng, curves: usize) -> Sketch {
    let mut sk = Sketch::new();
    let anchors: Vec<Vec2> = (0..10).map(|_| Vec2::new(rng.below(5) as f64 - 2.0, rng.below(5) as f64 - 2.0)).collect();
    let mut points = vec![0];
    for _ in 0..curves + 4 {
        let anchor = anchors[rng.below(anchors.len())];
        let nudge = NUDGES[rng.below(NUDGES.len())];
        let angle = rng.below(8) as f64 * FRAC_PI_4;
        if let Ok(p) = sk.add_point(Vec2::new(anchor.x + nudge * angle.cos(), anchor.y + nudge * angle.sin()), None) {
            points.push(p);
        }
    }
    for _ in 0..curves {
        let (a, b) = (points[rng.below(points.len())], points[rng.below(points.len())]);
        let (pa, pb) = (sk.point(a).unwrap_or_default(), sk.point(b).unwrap_or_default());
        let made = match rng.below(10) {
            0..=6 => sk.add_line_pts(a, b, None),
            7 | 8 => {
                let c = points[rng.below(points.len())];
                let pc = sk.point(c).unwrap_or_default();
                sk.add_arc(pc, pa, pb, [Some(c), Some(a), Some(b)], None)
            }
            _ => sk.add_circle(pa, 1.0, Some(a), None),
        };
        if let Ok(i) = made
            && rng.chance(15)
        {
            sk.curves[i].construction = true;
        }
    }
    for _ in 0..rng.below(curves / 3 + 1) {
        let (p, q) = (points[rng.below(points.len())], points[rng.below(points.len())]);
        let _ = sk.add_constraint(ConstraintKind::Coincident { p, q }, None);
    }
    sk
}

fn assert_chain_parity(sk: &Sketch, start: usize, pool: &[usize], picks: &[usize]) {
    assert_eq!(chain(sk, start, pool, picks), chain_before(sk, start, pool, picks), "start {start}, pool {pool:?}, picks {picks:?}");
}

/// Every start, the picks given, and each one alone, against both pools; and whether Offset
/// leaves out each curve after those picks, with Chain and without.
fn assert_parity_everywhere(sk: &Sketch, picks: &[Vec<usize>]) {
    let ids: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
    let eligible: HashSet<String> = ids.iter().cloned().collect();
    for picked in picks {
        for start in picked.first().copied().into_iter().chain(0..sk.curves.len()) {
            for use_chain in [true, false] {
                let pool = offset_pool(sk, start, picked, &eligible, use_chain);
                assert_chain_parity(sk, start, &pool, picked);
            }
        }
        let named: Vec<String> = picked.iter().filter_map(|c| ids.get(*c).cloned()).collect();
        for id in ids.iter().map(String::as_str).chain(["unknown"]) {
            for use_chain in [true, false] {
                let (after, before) = (offset_leaves_out(sk, &named, id, use_chain), offset_leaves_out_before(sk, &named, id, use_chain));
                assert_eq!(after, before, "picks {named:?}, hover {id}, chain {use_chain}");
            }
        }
    }
}

#[test]
fn chain_and_leaves_out_match_the_full_scan_on_random_sketches() {
    let mut rng = Rng(0x2813_1000);
    let (mut closed, mut strays, mut left_out) = (0, 0, 0);
    for round in 0..200 {
        let size = 4 + rng.below(36);
        let sk = random_sketch(&mut rng, size);
        let n = sk.curves.len();
        if n == 0 {
            continue;
        }
        let ids: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
        let eligible: HashSet<String> = ids.iter().cloned().collect();
        for _ in 0..4 {
            // Picks may repeat a curve.
            let picks: Vec<usize> = (0..1 + rng.below(8)).map(|_| rng.below(n)).collect();
            let start = picks[0];
            for use_chain in [true, false] {
                let pool = offset_pool(&sk, start, &picks, &eligible, use_chain);
                let got = chain(&sk, start, &pool, &picks);
                assert_eq!(got, chain_before(&sk, start, &pool, &picks), "round {round}, picks {picks:?}, chain {use_chain}");
                closed += usize::from(got.1);
                strays += got.2.len();
            }
            // A pool in no particular order, with repeats.
            let pool: Vec<usize> = (0..rng.below(2 * n)).map(|_| rng.below(n)).collect();
            assert_chain_parity(&sk, rng.below(n), &pool, &picks);
            let mut named: Vec<String> = picks.iter().map(|c| ids[*c].clone()).collect();
            if rng.chance(10) {
                named.insert(rng.below(named.len()), "unknown".into());
            }
            for id in ids.iter().map(String::as_str).chain(["unknown"]) {
                for use_chain in [true, false] {
                    let after = offset_leaves_out(&sk, &named, id, use_chain);
                    assert_eq!(after, offset_leaves_out_before(&sk, &named, id, use_chain), "round {round}, picks {named:?}, hover {id}");
                    left_out += usize::from(after);
                }
            }
        }
    }
    // The sketches reach the cases that matter: closed chains, strays, curves left out.
    assert!(closed > 5 && strays > 5 && left_out > 5, "closed {closed}, strays {strays}, left out {left_out}");
}

/// A point at `q`, set directly: the sketch refuses points past its bounds.
fn place(sk: &mut Sketch, q: Vec2) -> usize {
    let i = sk.add_point(Vec2::ZERO, None).expect("point");
    sk.points[i].pos = q;
    i
}

/// A triangle round `p` whose second side starts at `p` moved by `delta` rather than at `p`, the
/// first side's end, so the triangle closes only when the two ends join; and a fourth line out of
/// `p`, so three curves meet there when they do.
fn pair_at(p: Vec2, delta: Vec2) -> Sketch {
    let mut sk = Sketch::new();
    let a = place(&mut sk, Vec2::new(p.x - 1.0, p.y - 1.0));
    let b = place(&mut sk, p);
    let c = place(&mut sk, Vec2::new(p.x + 1.0, p.y - 1.0));
    let e = place(&mut sk, Vec2::new(p.x + delta.x, p.y + delta.y));
    let top = place(&mut sk, Vec2::new(p.x, p.y + 1.0));
    for (from, to) in [(a, b), (e, c), (c, a), (b, top)] {
        sk.add_line_pts(from, to, None).expect("line");
    }
    sk
}

fn all_picks(sk: &Sketch) -> Vec<Vec<usize>> {
    let n = sk.curves.len();
    let mut picks: Vec<Vec<usize>> = (0..n).map(|c| vec![c]).collect();
    picks.extend((0..n).flat_map(|a| (0..n).map(move |b| vec![a, b])));
    picks.push((0..n).collect());
    picks.push((0..n).rev().collect());
    picks
}

#[test]
fn chain_matches_at_the_join_distance_across_cells_and_out_of_reach() {
    let join = ENDPOINT_JOIN;
    let diagonal = join / 2f64.sqrt();
    let places = [
        Vec2::new(0.0, 0.0),
        Vec2::new(3.0, -2.0),
        // Just below a cell's edge, so a nudge crosses it.
        Vec2::new(END_CELL * 7.0 - 2e-5, -END_CELL * 3.0 + 1e-5),
        Vec2::new(-END_CELL * 11.0 + 3e-6, END_CELL * 5.0 - 3e-6),
        // At the edge of the grid's reach, and past it.
        Vec2::new(1e9, 0.0),
        Vec2::new(-1e9, 1e9),
        Vec2::new(1e9 - 5e-5, 0.0),
        Vec2::new(2e9, -3e9),
        Vec2::new(1e300, 0.0),
    ];
    let deltas = [
        Vec2::ZERO,
        Vec2::new(join, 0.0),
        Vec2::new(-join, 0.0),
        Vec2::new(0.0, join),
        Vec2::new(f64::from_bits(join.to_bits() + 1), 0.0),
        Vec2::new(diagonal, diagonal),
        Vec2::new(-diagonal, diagonal),
        Vec2::new(6e-5, 0.0),
        Vec2::new(1.5e-4, 0.0),
        Vec2::new(END_CELL, 0.0),
        Vec2::new(1e-3 + 1e-5, -1e-3),
    ];
    let mut joined = 0;
    for p in places {
        for delta in deltas {
            let sk = pair_at(p, delta);
            assert_parity_everywhere(&sk, &all_picks(&sk));
            let pool: Vec<usize> = (0..sk.curves.len()).collect();
            joined += usize::from(chain(&sk, 0, &pool, &[0]).1);
        }
    }
    // On every place the ends join at least when they are on each other or 6e-5 apart.
    assert!(joined > 10, "{joined}");
}

#[test]
fn chain_matches_with_non_finite_ends_and_ends_that_are_no_point() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, -f64::MAX] {
        for (x, y) in [(bad, 0.0), (0.0, bad), (bad, bad)] {
            // The second side's start (point 4) is not finite; two more such points on the same
            // place, joined by a line, and a line from them to the first side's end (point 2).
            let mut sk = pair_at(Vec2::new(1.0, 1.0), Vec2::ZERO);
            sk.points[4].pos = Vec2::new(x, y);
            let e = place(&mut sk, Vec2::new(x, y));
            let f = place(&mut sk, Vec2::new(x, y));
            sk.add_line_pts(e, f, None).expect("line");
            sk.add_line_pts(f, 2, None).expect("line");
            assert_parity_everywhere(&sk, &all_picks(&sk));
        }
    }
    // Lines whose ends name no sketch point: two of them share one, a third ends on the origin.
    let mut sk = pair_at(Vec2::new(5.0, 5.0), Vec2::ZERO);
    // A coincident constraint ties two points of the triangle.
    sk.add_constraint(ConstraintKind::Coincident { p: 1, q: 3 }, None).expect("coincident");
    let template = sk.curves[0].clone();
    for (id, a, b) in [("far-a", 5000, 5001), ("far-b", 5001, 5002), ("far-c", 5002, 0)] {
        let mut curve = template.clone();
        curve.id = id.into();
        curve.kind = CurveKind::Line { a, b };
        sk.curves.push(curve);
    }
    assert_parity_everywhere(&sk, &all_picks(&sk));
    let pool: Vec<usize> = (0..sk.curves.len()).collect();
    let far = sk.curves.len() - 3;
    assert_eq!(chain(&sk, far, &pool, &[far]).0.len(), 3, "the lines with no points chain through the one they share");
}

/// A closed polygon of `sides` lines sharing their corners, a stray line out of one corner,
/// and `apart` short lines away from it. Returns the sketch, the sides, the stray and the last
/// line apart.
fn polygon_among_lines(sides: usize, apart: usize) -> (Sketch, Vec<String>, String, String) {
    let mut sk = Sketch::new();
    let corners: Vec<usize> = (0..sides)
        .map(|i| {
            let t = i as f64 * TAU / sides as f64;
            sk.add_point(Vec2::new(20.0 * t.cos(), 20.0 * t.sin()), None).expect("corner")
        })
        .collect();
    let mut ids = Vec::new();
    for (i, a) in corners.iter().enumerate() {
        let line = sk.add_line_pts(*a, corners[(i + 1) % sides], None).expect("side");
        ids.push(sk.curves[line].id.clone());
    }
    let corner = corners[sides / 2];
    let at = sk.point(corner).expect("corner");
    let out = sk.add_point(at * 1.5, None).expect("out");
    let stray = sk.add_line_pts(corner, out, None).expect("stray");
    let stray = sk.curves[stray].id.clone();
    let mut last = String::new();
    for i in 0..apart {
        let (x, y) = (100.0 + (i % 50) as f64 * 3.0, (i / 50) as f64 * 3.0);
        let a = sk.add_point(Vec2::new(x, y), None).expect("apart");
        let b = sk.add_point(Vec2::new(x + 1.0, y + 1.0), None).expect("apart");
        let line = sk.add_line_pts(a, b, None).expect("apart");
        last = sk.curves[line].id.clone();
    }
    (sk, ids, stray, last)
}

/// An open zigzag of `count` lines sharing their ends.
fn zigzag(count: usize) -> (Sketch, Vec<String>) {
    let mut sk = Sketch::new();
    let points: Vec<usize> = (0..=count).map(|i| sk.add_point(Vec2::new(i as f64, (i % 2) as f64), None).expect("point")).collect();
    let mut ids = Vec::new();
    for w in points.windows(2) {
        let line = sk.add_line_pts(w[0], w[1], None).expect("line");
        ids.push(sk.curves[line].id.clone());
    }
    (sk, ids)
}

/// The answer and the corner tests of both versions: (answer, before, after).
fn measure(sk: &Sketch, picks: &[String], id: &str, use_chain: bool) -> (bool, usize, usize) {
    let (b0, a0) = (before_meets(), after_meets());
    let before = offset_leaves_out_before(sk, picks, id, use_chain);
    let (b1, a1) = (before_meets(), after_meets());
    let after = offset_leaves_out(sk, picks, id, use_chain);
    let (b2, a2) = (before_meets(), after_meets());
    assert_eq!(after, before, "hover {id}");
    assert_eq!((a1, b2), (a0, b1), "each version counts only its own tests");
    (after, b1 - b0, a2 - a1)
}

#[test]
fn a_hover_on_a_large_sketch_tests_far_fewer_corners() {
    let (sk, sides, stray, apart) = polygon_among_lines(120, 1500);
    let (out, before, after) = measure(&sk, &sides, &stray, true);
    assert!(out, "the stray on a corner of the closed polygon is left out");
    assert!(before >= 50 * after, "before {before}, after {after}");
    let (out, before, after) = measure(&sk, &sides, &apart, true);
    assert!(!out, "a line apart from the polygon is not left out");
    assert!(before >= 50 * after, "before {before}, after {after}");
    let (sk, lines) = zigzag(400);
    let (out, before, after) = measure(&sk, &lines[..1], &lines[399], true);
    assert!(!out);
    assert!(before >= 50 * after, "before {before}, after {after}");
}

#[test]
#[ignore = "bench: cargo test -p solidcraft-engine --lib offset_leaves_out_tests -- --ignored --nocapture"]
fn bench_offset_leaves_out_corner_tests() {
    let (polygon, sides, stray, apart) = polygon_among_lines(120, 1500);
    let (line, lines) = zigzag(400);
    let few = sides[..3].to_vec();
    let scenarios: [(&str, &Sketch, &[String], &str, bool); 5] = [
        ("120-gon picked among 1500 lines, hover its stray", &polygon, sides.as_slice(), stray.as_str(), true),
        ("120-gon picked among 1500 lines, hover a line apart", &polygon, sides.as_slice(), apart.as_str(), true),
        ("3 sides picked, hover the stray", &polygon, few.as_slice(), stray.as_str(), true),
        ("400-line zigzag, 1 pick, hover the far end", &line, &lines[..1], lines[399].as_str(), true),
        ("120-gon picked, Chain off, hover the stray", &polygon, sides.as_slice(), stray.as_str(), false),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---:|---:|---:|");
    for (name, sk, picks, id, use_chain) in scenarios {
        let (_, before, after) = measure(sk, picks, id, use_chain);
        println!("| {name} | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
    }
}
