//! Tests of the voronoi grid's outline moving: the first version of `inset_loops` is kept here as
//! the reference, and the faster one must give the same answer to the bit.
#![allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_cmp)]
use std::f64::consts::PI;

use super::*;

/// `inset_loops` as it was before the pairs were pruned and remembered: every pair of loops is
/// tested again at every turn.
fn inset_loops_ref(loops: &[Loop], (fields, keepouts): (bool, bool), w: f64) -> Option<(Vec<Loop>, Vec<Loop>)> {
    let roles = keepout_loops(loops);
    let mut moved: Vec<Option<Loop>> = Vec::new();
    for (lp, &keepout) in loops.iter().zip(&roles) {
        if !(if keepout { keepouts } else { fields }) {
            moved.push(None);
            continue;
        }
        let m = inset_loop(&lp.clone().oriented(!keepout), w).filter(|m| (m.signed_area() > 0.0) != keepout);
        match m {
            Some(m) => moved.push(Some(m)),
            None if keepout => moved.push(None),
            None => return None,
        }
    }
    let mut stuck: Vec<bool> = roles.iter().zip(&moved).map(|(&k, m)| k && keepouts && m.is_none()).collect();
    loop {
        let now: Vec<Loop> = loops
            .iter()
            .zip(&moved)
            .zip(&stuck)
            .map(|((lp, m), &s)| match m {
                Some(m) if !s => m.clone(),
                _ => lp.clone(),
            })
            .collect();
        let role = |k: usize| roles.get(k).copied().unwrap_or(false);
        let is_moved = |k: usize| moved.get(k).is_some_and(Option::is_some) && !stuck.get(k).copied().unwrap_or(true);
        let mut blame: Vec<usize> = Vec::new();
        for (i, a) in now.iter().enumerate() {
            for (j, b) in now.iter().enumerate().skip(i + 1) {
                if loops_cross(a, b) {
                    let mine = [i, j].into_iter().filter(|&k| role(k) && is_moved(k));
                    let before = blame.len();
                    blame.extend(mine);
                    if blame.len() == before {
                        return None;
                    }
                }
            }
        }
        if blame.is_empty() {
            let nested = keepout_loops(&now);
            if nested == roles {
                let left = (0..loops.len()).filter(|&i| stuck.get(i).copied().unwrap_or(false)).filter_map(|i| loops.get(i).cloned()).collect();
                return Some((now, left));
            }
            let changed = |k: &usize| nested.get(*k) != roles.get(*k);
            blame = (0..loops.len()).filter(|&k| role(k) && is_moved(k)).collect();
            if blame.iter().any(changed) {
                blame.retain(changed);
            }
            if blame.is_empty() {
                return None;
            }
        }
        for k in blame {
            if let Some(s) = stuck.get_mut(k) {
                *s = true;
            }
        }
    }
}

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn poly(pts: &[(f64, f64)]) -> Loop {
    let n = pts.len();
    let prims = (0..n).map(|k| Prim::line(v(pts[k].0, pts[k].1), v(pts[(k + 1) % n].0, pts[(k + 1) % n].1))).collect();
    Loop::new(prims, Some(false)).unwrap()
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Loop {
    poly(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
}

fn circle(x: f64, y: f64, r: f64) -> Loop {
    Loop::new(vec![Prim::arc(v(x, y), r, 0.0, PI), Prim::arc(v(x, y), r, PI, PI)], Some(false)).unwrap()
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
}

fn same(a: &Option<(Vec<Loop>, Vec<Loop>)>, b: &Option<(Vec<Loop>, Vec<Loop>)>) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

/// Both versions on one input; `true` when they agree to the bit. The answer is returned too.
fn parity(loops: &[Loop], fills: (bool, bool), w: f64) -> (bool, Option<(Vec<Loop>, Vec<Loop>)>) {
    let old = inset_loops_ref(loops, fills, w);
    let new = inset_loops(loops, fills, w);
    (same(&old, &new), new)
}

fn counted<T>(f: impl FnOnce() -> T) -> (T, usize) {
    LOOPS_CROSS_CALLS.with(|c| c.set(0));
    let r = f();
    (r, LOOPS_CROSS_CALLS.with(std::cell::Cell::get))
}

const ALL_FILLS: [(bool, bool); 3] = [(true, true), (true, false), (false, true)];

fn random_field(rng: &mut Rng, holes: usize) -> Vec<Loop> {
    let mut loops = vec![rect(0.0, 0.0, 60.0, 40.0)];
    for _ in 0..holes {
        let (x, y) = (rng.between(-3.0, 58.0), rng.between(-3.0, 38.0));
        loops.push(match (rng.next() * 3.0) as u32 {
            0 => rect(x, y, rng.between(0.5, 9.0), rng.between(0.5, 9.0)),
            1 => circle(x, y, rng.between(0.4, 4.0)),
            _ => poly(&[(x, y), (x + rng.between(1.0, 8.0), y + rng.between(-1.0, 2.0)), (x + rng.between(0.0, 5.0), y + rng.between(2.0, 9.0))]),
        });
    }
    loops
}

#[test]
fn random_fields_give_the_same_answer() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut stuck_cases, mut none_cases) = (0, 0);
    for case in 0..300 {
        let holes = 1 + case % 14;
        let loops = random_field(&mut rng, holes);
        let w = rng.between(0.2, 2.5);
        for fills in ALL_FILLS {
            let (ok, got) = parity(&loops, fills, w);
            assert!(ok, "case {case} fills {fills:?} w {w}");
            match &got {
                Some((_, left)) if !left.is_empty() => stuck_cases += 1,
                None => none_cases += 1,
                _ => {}
            }
        }
    }
    // The inputs reach both the answers that leave keep-outs as drawn and the refusals.
    assert!(stuck_cases > 10, "{stuck_cases}");
    assert!(none_cases > 0, "{none_cases}");
}

#[test]
fn pairs_exactly_at_the_tolerance_and_duplicates_give_the_same_answer() {
    let w = 1.0;
    for gap in [1.999_999, 2.0, 2.000_001, 1.0, 0.0, 4.0] {
        let loops = vec![rect(0.0, 0.0, 40.0, 40.0), rect(5.0, 5.0, 4.0, 4.0), rect(9.0 + gap, 5.0, 4.0, 4.0)];
        for fills in ALL_FILLS {
            assert!(parity(&loops, fills, w).0, "gap {gap} {fills:?}");
        }
    }
    // The same keep-out twice, and one inside another's hole.
    let loops = vec![
        rect(0.0, 0.0, 40.0, 40.0),
        rect(5.0, 5.0, 4.0, 4.0),
        rect(5.0, 5.0, 4.0, 4.0),
        rect(20.0, 20.0, 10.0, 10.0),
        rect(22.0, 22.0, 2.0, 2.0),
    ];
    for fills in ALL_FILLS {
        assert!(parity(&loops, fills, w).0, "{fills:?}");
    }
    // A keep-out touching the outline, one over the edge, one as large as the field.
    let loops = vec![rect(0.0, 0.0, 40.0, 40.0), rect(0.0, 10.0, 4.0, 4.0), rect(-2.0, 20.0, 4.0, 4.0), rect(0.0, 0.0, 40.0, 40.0)];
    for fills in ALL_FILLS {
        assert!(parity(&loops, fills, w).0, "{fills:?}");
    }
}

#[test]
fn degenerate_and_huge_loops_give_the_same_answer() {
    // A sliver, a needle, a point-like square and a zero move.
    let loops = vec![
        rect(0.0, 0.0, 40.0, 40.0),
        rect(5.0, 5.0, 1e-9, 4.0),
        rect(10.0, 10.0, 1e-12, 1e-12),
        poly(&[(20.0, 20.0), (25.0, 20.0), (30.0, 20.0)]),
    ];
    for fills in ALL_FILLS {
        for w in [0.0, 1e-9, 0.5, 30.0] {
            assert!(parity(&loops, fills, w).0, "{fills:?} {w}");
        }
    }
    // Coordinates near the limit of what a loop may hold.
    for big in [1e6, 1e150, 1e300] {
        let loops = vec![
            rect(-big, -big, 2.0 * big, 2.0 * big),
            rect(-big / 2.0, -big / 2.0, big / 4.0, big / 4.0),
            rect(big / 8.0, 0.0, big / 4.0, big / 4.0),
        ];
        for fills in ALL_FILLS {
            assert!(parity(&loops, fills, 1.0).0, "{big} {fills:?}");
            assert!(parity(&loops, fills, big / 100.0).0, "{big} {fills:?}");
        }
    }
    assert!(parity(&[], (true, true), 1.0).0);
}

#[test]
fn the_sweep_finds_the_pairs_a_scan_of_the_bounds_finds() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for case in 0..100 {
        let loops = random_field(&mut rng, case % 40);
        let mut scan = Vec::new();
        for (i, a) in loops.iter().enumerate() {
            for (j, b) in loops.iter().enumerate().skip(i + 1) {
                if a.bounds().overlaps(&b.bounds(), 0.0) {
                    scan.push((i, j));
                }
            }
        }
        assert_eq!(bounds_overlapping(&loops), scan, "case {case}");
    }
    // Equal bounds, and bounds that only touch.
    let loops = vec![
        rect(0.0, 0.0, 1.0, 1.0),
        rect(0.0, 0.0, 1.0, 1.0),
        rect(1.0, 1.0, 1.0, 1.0),
        rect(1.0, 0.0, 1.0, 1.0),
        rect(2.0 + 1e-12, 0.0, 1.0, 1.0),
    ];
    assert_eq!(bounds_overlapping(&loops), vec![(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
}

/// Keep-outs in rows, as a perforated plate: `n` by `n`, close enough that the moved neighbours
/// meet in every other column.
fn plate(n: usize) -> Vec<Loop> {
    let side = 4.0;
    // Columns alternate a gap of 1 and of 3; rows keep a gap of 1.
    let xs: Vec<f64> = (0..n)
        .scan(3.0, |x, i| {
            let at = *x;
            *x += side + if i % 2 == 0 { 1.0 } else { 3.0 };
            Some(at)
        })
        .collect();
    let width = xs.last().map_or(6.0, |x| x + side + 3.0);
    let height = n as f64 * (side + 1.0) + 5.0;
    let mut loops = vec![rect(0.0, 0.0, width, height)];
    for &x in &xs {
        for j in 0..n {
            loops.push(rect(x, 3.0 + j as f64 * (side + 1.0), side, side));
        }
    }
    loops
}

#[test]
fn a_plate_gives_the_same_answer_with_far_fewer_pairs() {
    let loops = plate(14);
    let (old, old_calls) = counted(|| inset_loops_ref(&loops, (true, true), 0.8));
    let (new, new_calls) = counted(|| inset_loops(&loops, (true, true), 0.8));
    assert!(same(&old, &new));
    assert!(new.as_ref().is_some_and(|(_, left)| !left.is_empty()));
    assert!(old_calls >= 10 * new_calls.max(1), "{old_calls} {new_calls}");
}

#[test]
#[ignore = "prints the counts"]
fn bench_counts() {
    for n in [10, 20, 30, 40] {
        let loops = plate(n);
        let (old, old_calls) = counted(|| inset_loops_ref(&loops, (true, true), 0.8));
        let (new, new_calls) = counted(|| inset_loops(&loops, (true, true), 0.8));
        assert!(same(&old, &new));
        println!("loops {}: loops_cross calls before {old_calls}, after {new_calls}", loops.len());
    }
}
