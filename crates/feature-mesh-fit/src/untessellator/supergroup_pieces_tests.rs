//! Parity of supergroup::touching_pieces with the pairwise scan it replaced (kept below as the reference), and counts.

use super::{PROBES, PieceBufs, find, touching_pieces};
use std::collections::{BTreeMap, HashMap};

/// The reference: the old closure body of join_neighbours' `pieces`, from its members on, with `steepest` the sparse
/// map of the steepest edge between touching groups. `pairs` counts the (a, b) pairs it looks up.
fn reference(
    n: usize,
    members: &[usize],
    steepest: &BTreeMap<(usize, usize), f64>,
    crease: f64,
    class: impl Fn(usize) -> u8,
    pairs: &mut usize,
) -> Vec<Vec<usize>> {
    if members.len() < 2 {
        return Vec::new();
    }
    let cls: HashMap<usize, u8> = members.iter().map(|&g| (g, class(g))).collect();
    let mut rep: Vec<usize> = (0..n).collect();
    for (i, &a) in members.iter().enumerate() {
        for &b in &members[i + 1..] {
            *pairs += 1;
            let joins = steepest.get(&(a, b)).is_some_and(|&angle| angle < crease) && cls[&a] == cls[&b];
            if joins {
                let (ra, rb) = (find(&mut rep, a), find(&mut rep, b));
                rep[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let mut by_root: BTreeMap<usize, Vec<usize>> = Default::default();
    for &g in members {
        by_root.entry(find(&mut rep, g)).or_default().push(g);
    }
    by_root.into_values().filter(|p| p.len() >= 2).collect()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, m: usize) -> usize {
        (self.next() % m as u64) as usize
    }
}

fn adjacency(n: usize, steepest: &BTreeMap<(usize, usize), f64>) -> Vec<Vec<(usize, f64)>> {
    let mut adj = vec![Vec::new(); n];
    for (&(a, b), &angle) in steepest {
        adj[a].push((b, angle));
    }
    adj
}

/// Runs both on one input; returns (reference pairs, new probes).
fn check(n: usize, members: &[usize], steepest: &BTreeMap<(usize, usize), f64>, crease: f64, cls: &[u8]) -> (usize, usize) {
    let adj = adjacency(n, steepest);
    let mut bufs = PieceBufs::new(n);
    let mut pairs = 0;
    let want = reference(n, members, steepest, crease, |g| cls[g], &mut pairs);
    PROBES.with(|p| p.set(0));
    let got = touching_pieces(members, &adj, crease, |g| cls[g], &mut bufs);
    assert_eq!(got, want, "members {members:?} crease {crease}");
    // the buffers come back clean: a second call on the same buffers gives the same answer
    assert!(bufs.cls.iter().all(|&c| c == super::NOT_MEMBER));
    assert_eq!(touching_pieces(members, &adj, crease, |g| cls[g], &mut bufs), want);
    (pairs, PROBES.with(|p| p.get()) / 2)
}

fn random_case(rng: &mut Rng) -> (usize, Vec<usize>, BTreeMap<(usize, usize), f64>, f64, Vec<u8>) {
    let n = 2 + rng.below(40);
    let members: Vec<usize> = (0..n).filter(|_| rng.below(3) != 0).collect();
    let crease = 0.5;
    let mut steepest = BTreeMap::new();
    for _ in 0..rng.below(4 * n) {
        let (a, b) = (rng.below(n), rng.below(n));
        if a != b {
            let angle = match rng.below(8) {
                0 => crease, // exactly at the crease: not joined
                1 => f64::NAN,
                2 => f64::INFINITY,
                3 => f64::NEG_INFINITY,
                4 => crease - f64::EPSILON,
                _ => rng.below(1000) as f64 / 1000.0,
            };
            steepest.insert((a.min(b), a.max(b)), angle);
        }
    }
    let cls = (0..n).map(|_| rng.below(3) as u8).collect();
    (n, members, steepest, crease, cls)
}

#[test]
fn parity_random() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3000 {
        let (n, members, steepest, crease, cls) = random_case(&mut rng);
        check(n, &members, &steepest, crease, &cls);
    }
}

#[test]
fn parity_crease_and_nonfinite() {
    let steepest: BTreeMap<_, _> = [
        ((0, 1), 0.5),
        ((1, 2), 0.5 - f64::EPSILON),
        ((2, 3), f64::NAN),
        ((3, 4), f64::NEG_INFINITY),
        ((4, 5), f64::INFINITY),
        ((0, 5), 1e300),
        ((5, 6), -1e300),
    ]
    .into();
    let all: Vec<usize> = (0..7).collect();
    for crease in [0.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, 1e300] {
        check(7, &all, &steepest, crease, &[0; 7]);
    }
}

#[test]
fn parity_degenerate() {
    let steepest: BTreeMap<_, _> = [((0, 1), 0.1), ((1, 2), 0.1)].into();
    for members in [vec![], vec![1], vec![0, 2], vec![0, 1], vec![0, 1, 2]] {
        check(3, &members, &steepest, 0.5, &[0, 0, 0]);
    }
    // differing verdicts never join, equal ones do
    check(3, &[0, 1, 2], &steepest, 0.5, &[0, 1, 0]);
    check(3, &[0, 1, 2], &steepest, 0.5, &[2, 2, 2]);
    // no edges at all
    check(5, &[0, 1, 2, 3, 4], &BTreeMap::new(), 0.5, &[0; 5]);
    // a chain joins through a member only when the middle one is a member too
    let chain: BTreeMap<_, _> = (0..9).map(|i| ((i, i + 1), 0.1)).collect();
    check(10, &(0..10).collect::<Vec<_>>(), &chain, 0.5, &[0; 10]);
    check(10, &[0, 1, 3, 4, 5, 8, 9], &chain, 0.5, &[0; 10]);
}

/// A realistic case: M groups one candidate holds, each touching a few neighbours (a mesh's face adjacency is sparse).
fn realistic(m: usize) -> (BTreeMap<(usize, usize), f64>, Vec<usize>) {
    let mut rng = Rng(0xDEAD_BEEF_1234_5678);
    let mut steepest = BTreeMap::new();
    for a in 0..m {
        for _ in 0..3 {
            let b = (a + 1 + rng.below(20)) % m;
            if a != b {
                steepest.insert((a.min(b), a.max(b)), rng.below(100) as f64 / 100.0);
            }
        }
    }
    (steepest, (0..m).collect())
}

#[test]
fn counts_drop_by_a_large_factor() {
    let m = 1500;
    let (steepest, members) = realistic(m);
    let (pairs, probes) = check(m, &members, &steepest, 0.5, &vec![0; m]);
    assert_eq!(pairs, m * (m - 1) / 2);
    assert!(probes <= steepest.len());
    assert!(pairs >= 100 * probes, "pairs {pairs} probes {probes}");
}

#[test]
#[ignore = "prints the counts before and after on a realistic input"]
fn bench_counts() {
    for m in [200, 1000, 3000] {
        let (steepest, members) = realistic(m);
        let (pairs, probes) = check(m, &members, &steepest, 0.5, &vec![0; m]);
        println!("members {m}: pairs looked up before {pairs}, edges scanned after {probes}");
    }
}
