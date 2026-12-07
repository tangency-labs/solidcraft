//! Parity of the grid in `merge_ends` with the all-pairs scan it replaced.

use super::*;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

/// The scan `build_sketch` used to run: every pair of curve ends, tested in order. Returns the pairs tested.
fn merge_ends_all_pairs(keys: &[(Locus, Vec2)], merge: &mut Merge) -> usize {
    let ends: Vec<usize> = keys.iter().enumerate().filter(|(_, ((_, r), _))| matches!(r, Role::Start | Role::End)).map(|(i, _)| i).collect();
    let mut tested = 0;
    for (n, &i) in ends.iter().enumerate() {
        for &j in ends.iter().skip(n + 1) {
            if let (Some((_, a)), Some((_, b))) = (keys.get(i), keys.get(j)) {
                tested += 1;
                if a.dist(*b) < SAME_POINT {
                    merge.union(i, j);
                }
            }
        }
    }
    tested
}

fn roots(keys: &[(Locus, Vec2)], run: impl FnOnce(&[(Locus, Vec2)], &mut Merge)) -> Vec<usize> {
    let mut merge = Merge { parent: (0..keys.len()).collect() };
    run(keys, &mut merge);
    (0..keys.len()).map(|i| merge.find(i)).collect()
}

fn check(keys: &[(Locus, Vec2)]) -> Vec<usize> {
    let old = roots(keys, |k, m| {
        merge_ends_all_pairs(k, m);
    });
    let new = roots(keys, merge_ends);
    assert_eq!(old, new);
    new
}

fn keys_of(points: &[(Role, f64, f64)]) -> Vec<(Locus, Vec2)> {
    points.iter().enumerate().map(|(i, &(r, x, y))| ((format!("e{i}"), r), Vec2::new(x, y))).collect()
}

fn pairs_new(keys: &[(Locus, Vec2)]) -> usize {
    PAIRS_TESTED.with(|c| c.set(0));
    roots(keys, merge_ends);
    PAIRS_TESTED.with(|c| c.get())
}

#[test]
fn random_inputs_match_the_all_pairs_scan() {
    let mut rng = StdRng::seed_from_u64(27786);
    for round in 0..200 {
        let n = rng.gen_range(0..120);
        let spread = [1e-6, 1e-5, 1.0, 1e3][round % 4];
        let pts: Vec<(Role, f64, f64)> = (0..n)
            .map(|_| {
                let role = [Role::Start, Role::End, Role::Center, Role::Point][rng.gen_range(0..4)];
                // Lattice nodes with jitters around the tolerance, so many pairs sit on either side of it.
                let node = |r: &mut StdRng| r.gen_range(0..4) as f64 * spread;
                let jitter = |r: &mut StdRng| r.gen_range(-2.5e-7..2.5e-7);
                (role, node(&mut rng) + jitter(&mut rng), node(&mut rng) + jitter(&mut rng))
            })
            .collect();
        check(&keys_of(&pts));
    }
}

#[test]
fn a_distance_exactly_at_the_tolerance_is_not_joined() {
    let keys =
        keys_of(&[(Role::Start, 0.0, 0.0), (Role::End, SAME_POINT, 0.0), (Role::End, 0.0, SAME_POINT * 0.999), (Role::Start, -SAME_POINT, 0.0)]);
    let r = check(&keys);
    assert_eq!(r[1], 1);
    assert_eq!(r[2], 0);
    assert_eq!(r[3], 3);
    // Across a cell border.
    let c = 2.0 * SAME_POINT;
    check(&keys_of(&[(Role::Start, c - 1e-9, 0.0), (Role::End, c + 1e-9, 0.0), (Role::End, -1e-9, c - 1e-9), (Role::Start, 1e-9, c + 1e-9)]));
}

#[test]
fn duplicates_and_degenerate_ends_join_to_the_lowest_key() {
    let keys = keys_of(&[(Role::Start, 5.0, 5.0), (Role::End, 5.0, 5.0), (Role::Center, 5.0, 5.0), (Role::End, 5.0, 5.0), (Role::Start, 5.0, 5.0)]);
    assert_eq!(check(&keys), vec![0, 0, 2, 0, 0]);
}

#[test]
fn non_finite_and_huge_values_fall_back_to_the_full_scan() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 1e9] {
        let keys = keys_of(&[
            (Role::Start, 0.0, 0.0),
            (Role::End, bad, 0.0),
            (Role::Start, 0.0, bad),
            (Role::End, 1e-8, 0.0),
            (Role::End, bad, bad),
            (Role::Start, bad, bad),
            (Role::End, 1e300, 1e300),
            (Role::Start, 1e300, 1e300),
        ]);
        check(&keys);
    }
}

/// A chain of `n` lines whose ends meet, with a few ends off by less than the tolerance.
fn chain(n: usize) -> Vec<(Locus, Vec2)> {
    let mut pts = Vec::new();
    for i in 0..n {
        let p = |k: usize| (k as f64 * 0.37, (k % 13) as f64);
        pts.push((Role::Start, p(i).0 + if i % 7 == 0 { 3e-8 } else { 0.0 }, p(i).1));
        pts.push((Role::End, p(i + 1).0, p(i + 1).1));
    }
    keys_of(&pts)
}

#[test]
fn a_full_sketch_matches_and_tests_far_fewer_pairs() {
    // 2000 lines: the sketch cap, 4000 ends.
    let keys = chain(MAX_SKETCH_ITEMS);
    let r = check(&keys);
    // Each line's end meets the next line's start: one root per junction.
    assert_eq!(r.iter().enumerate().filter(|&(i, &root)| root != i).count(), MAX_SKETCH_ITEMS - 1);
    let old = merge_ends_all_pairs(&keys, &mut Merge { parent: (0..keys.len()).collect() });
    let new = pairs_new(&keys);
    assert_eq!(old, 4000 * 3999 / 2);
    assert!(new * 1000 < old, "{new} pairs after, {old} before");
}

#[test]
#[ignore = "prints the counts"]
fn bench_pairs_tested() {
    for n in [500, 1000, 2000] {
        let keys = chain(n);
        let old = merge_ends_all_pairs(&keys, &mut Merge { parent: (0..keys.len()).collect() });
        println!("ends {:>5}: pairs tested before {old:>9}, after {:>6}", keys.len(), pairs_new(&keys));
    }
}
