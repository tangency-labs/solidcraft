//! Parity of the gridded `chain` with the original scan (kept here as the reference), and the counts that show the gain.

use super::*;

thread_local! {
    /// How many pieces the reference matched, on this thread.
    static REFERENCE_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The original `chain`: every piece still left is matched, in order, until one is found.
fn reference_chain(mut pieces: Vec<Piece>, tol: f64) -> Vec<(Vec<Piece>, bool)> {
    let mut runs: Vec<(Vec<Piece>, bool)> = Vec::new();
    while let Some(first) = pieces.pop() {
        let (radius, turned) = (first.radius, first.turned);
        let near = |a: V3, b: V3| norm(sub(a, b)) <= tol.max(1e-3 * radius) * 10.0;
        let mut closed = first.closed;
        let mut run = vec![first];
        while !closed {
            let (Some(head), Some(tail)) = (run.first().and_then(|p| p.points.first().copied()), run.last().and_then(|p| p.points.last().copied()))
            else {
                break;
            };
            let found = pieces.iter().position(|p| {
                REFERENCE_TESTS.with(|c| c.set(c.get() + 1));
                !p.closed
                    && p.turned == turned
                    && (p.radius - radius).abs() <= tol
                    && p.points.first().zip(p.points.last()).is_some_and(|(&a, &b)| [a, b].iter().any(|&e| near(e, head) || near(e, tail)))
            });
            let Some(i) = found else { break };
            let mut p = pieces.swap_remove(i);
            let (Some(&a), Some(&b)) = (p.points.first(), p.points.last()) else { break };
            if near(a, tail) {
                run.push(p);
            } else if near(b, tail) {
                p.points.reverse();
                run.push(p);
            } else if near(b, head) {
                run.insert(0, p);
            } else {
                p.points.reverse();
                run.insert(0, p);
            }
            if let (Some(h), Some(t)) = (run.first().and_then(|p| p.points.first().copied()), run.last().and_then(|p| p.points.last().copied()))
                && run.len() > 1
                && near(h, t)
            {
                closed = true;
            }
        }
        runs.push((run, closed));
    }
    runs.reverse();
    runs
}

fn piece(points: Vec<V3>, radius: f64, group: usize) -> Piece {
    Piece { turned: false, points, closed: false, radius, group, area: 1.0 }
}

/// A fixed-seed generator: xorshift64*, uniform in [0, 1).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }
}

/// `runs` open or looping chains of `len` pieces each, scattered over a cube `extent` wide, jittered by `jitter`,
/// with some radii and turned flags mixed, then shuffled.
fn scatter(rng: &mut Rng, runs: usize, len: usize, extent: f64, jitter: f64) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for r in 0..runs {
        let radius = 0.5 + 0.25 * rng.below(3) as f64;
        let turned = rng.below(4) == 0;
        let mut at = [rng.next() * extent, rng.next() * extent, rng.next() * extent];
        for k in 0..len {
            let step = [rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5];
            let to = [at[0] + step[0], at[1] + step[1], at[2] + step[2]];
            let j =
                |v: V3, rng: &mut Rng| [v[0] + (rng.next() - 0.5) * jitter, v[1] + (rng.next() - 0.5) * jitter, v[2] + (rng.next() - 0.5) * jitter];
            let (a, b) = (j(at, rng), j(to, rng));
            let points = if rng.below(2) == 0 { vec![a, b] } else { vec![b, a] };
            let mut p = piece(points, radius + (rng.next() - 0.5) * jitter, r * len + k);
            (p.turned, p.closed) = (turned, rng.below(40) == 0);
            pieces.push(p);
            at = to;
        }
    }
    for i in (1..pieces.len()).rev() {
        pieces.swap(i, rng.below(i + 1));
    }
    pieces
}

/// Both `chain`s agree, run for run, bit for bit (compared as text so that NaN agrees with itself).
fn assert_parity(pieces: Vec<Piece>, tol: f64) {
    assert_eq!(format!("{:?}", chain(pieces.clone(), tol)), format!("{:?}", reference_chain(pieces, tol)), "tol {tol}");
}

#[test]
fn random_scatters_match_the_reference() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for case in 0..60 {
        let (runs, len) = (1 + rng.below(12), 1 + rng.below(9));
        let extent = [0.5, 5.0, 100.0][case % 3];
        let tol = [1e-6, 1e-3, 1e-2, 0.2][case % 4];
        let jitter = [0.0, tol * 0.5, tol * 3.0][case % 3];
        assert_parity(scatter(&mut rng, runs, len, extent, jitter), tol);
    }
}

/// Pieces whose ends sit exactly at, or one step beyond, the reach of the end they meet.
#[test]
fn an_end_exactly_at_the_reach_is_found_as_before() {
    for (tol, radius) in [(1.0f64, 0.5f64), (1e-6, 0.5), (0.0625, 4.0), (0.001, 1.0)] {
        let reach = tol.max(1e-3 * radius) * 10.0;
        for gap in [reach, reach * (1.0 - 1e-12), reach * (1.0 + 1e-12), reach * 0.5, reach * 3.0, reach.next_up(), reach.next_down()] {
            for axis in 0..3 {
                let mut far = [3.0, 0.0, 0.0];
                far[axis] += gap;
                let a = piece(vec![[0.0, 0.0, 0.0], [3.0, 0.0, 0.0]], radius, 0);
                let b = piece(vec![far, [far[0] + 1.0, far[1] + 1.0, far[2]]], radius, 1);
                assert_parity(vec![a, b], tol);
            }
        }
    }
}

/// Ends and radii exactly `tol` apart, and a radius one ulp over it.
#[test]
fn a_radius_exactly_at_the_tolerance_is_matched_as_before() {
    for r in [0.5 + 0.01, (0.5f64 + 0.01).next_up(), 0.5, (0.5f64 + 0.01).next_down()] {
        let a = piece(vec![[0.0; 3], [1.0, 0.0, 0.0]], 0.5, 0);
        let b = piece(vec![[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]], r, 1);
        assert_parity(vec![a, b], 0.01);
    }
}

/// Doublets, triplets, a closed piece, a lone point, a piece with no points: the first match is the same one.
#[test]
fn duplicates_and_degenerate_pieces_match_the_reference() {
    let seg = |g: usize| piece(vec![[0.0; 3], [1.0, 0.0, 0.0]], 0.5, g);
    let mut closed = seg(7);
    closed.closed = true;
    let mut turned = seg(8);
    turned.turned = true;
    let lone = piece(vec![[1.0, 0.0, 0.0]], 0.5, 9);
    let empty = piece(Vec::new(), 0.5, 10);
    let loopback = piece(vec![[1.0, 0.0, 0.0], [0.5, 1.0, 0.0], [0.0; 3]], 0.5, 11);
    for tol in [1e-6, 1e-2] {
        assert_parity(vec![seg(0), seg(1), seg(2), seg(3)], tol);
        assert_parity(vec![seg(0), closed.clone(), turned.clone(), lone.clone(), empty.clone(), seg(1), loopback.clone(), seg(2)], tol);
        assert_parity(vec![empty.clone(), empty.clone(), lone.clone(), lone.clone()], tol);
        assert_parity(vec![closed.clone(), closed.clone()], tol);
        assert_parity(Vec::new(), tol);
    }
}

/// Values the grid cannot count cells for fall back on the full scan, and so agree with it.
#[test]
fn non_finite_and_huge_values_match_the_reference() {
    let mut rng = Rng(42);
    let poison = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 1e15, 1e-310, f64::MAX];
    for (case, &bad) in poison.iter().enumerate() {
        for slot in 0..4 {
            let mut pieces = scatter(&mut rng, 3, 4, 2.0, 0.0);
            let n = pieces.len();
            let p = &mut pieces[(case * 5 + slot) % n];
            match slot {
                0 => p.points[0][0] = bad,
                1 => p.points[1] = [bad; 3],
                2 => p.radius = bad,
                _ => p.points.insert(1, [bad; 3]),
            }
            for tol in [1e-6, 1e-2] {
                assert_parity(pieces.clone(), tol);
            }
        }
        for tol in [bad, -bad, 0.0, -1.0, -0.0, 1e-300] {
            assert_parity(scatter(&mut rng, 4, 4, 2.0, 0.0), tol);
        }
    }
    let mut big = scatter(&mut rng, 3, 4, 1e300, 0.0);
    assert_parity(big.clone(), 1e-6);
    big.extend(scatter(&mut rng, 3, 4, 2.0, 0.0));
    assert_parity(big, 1e290);
}

/// A tolerance of zero or less matches by the radius test alone failing: the scan decides, as before.
#[test]
fn a_tolerance_of_zero_or_less_matches_the_reference() {
    let mut rng = Rng(7);
    for tol in [0.0, -0.0, -1e-3] {
        assert_parity(scatter(&mut rng, 5, 5, 3.0, 0.0), tol);
    }
}

/// The counts: a scene of many short chains, the reference against the grid.
fn counts(runs: usize, len: usize) -> (usize, usize) {
    let mut rng = Rng(2024);
    let pieces = scatter(&mut rng, runs, len, 400.0, 1e-7);
    let tol = 1e-6;
    REFERENCE_TESTS.with(|c| c.set(0));
    CHAIN_TESTS.with(|c| c.set(0));
    let reference = format!("{:?}", reference_chain(pieces.clone(), tol));
    let gridded = format!("{:?}", chain(pieces, tol));
    assert_eq!(reference, gridded);
    (REFERENCE_TESTS.with(|c| c.get()), CHAIN_TESTS.with(|c| c.get()))
}

#[test]
fn the_grid_matches_far_fewer_pieces() {
    let (before, after) = counts(100, 8);
    assert!(after * 20 < before, "before {before}, after {after}");
}

/// Prints the match counts before and after on a realistic scene: `cargo test -p solidcraft-feature-mesh-fit --lib
/// --profile profiling chain_counts -- --ignored --nocapture`.
#[test]
#[ignore]
fn chain_counts() {
    for (runs, len) in [(20, 6), (100, 8), (400, 8), (1000, 6)] {
        let (before, after) = counts(runs, len);
        println!("pieces {:>5}: before {before:>9}, after {after:>7}, ratio {:.1}", runs * len, before as f64 / after.max(1) as f64);
    }
}
