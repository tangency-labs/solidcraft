//! Tests of `simple`: the first version (every pair of pieces tested) is kept here as the
//! reference, and the swept one must give the same answer.
#![allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_cmp)]
use solidcraft_math::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI, SQRT_2, TAU};

use super::*;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// `simple` as it was: every pair of pieces goes through `overlap` and `piece_hits`. Returns the
/// answer and the number of pairs examined.
fn simple_ref(prims: &[Prim]) -> (bool, usize) {
    let n = prims.len();
    let mut pairs = 0;
    for a in 0..n {
        for b in a + 1..n {
            let (Some(p), Some(q)) = (prims.get(a), prims.get(b)) else {
                return (false, pairs);
            };
            pairs += 1;
            if overlap(p, q) {
                return (false, pairs);
            }
            let adjacent = b == a + 1 || (a == 0 && b == n - 1);
            let joints: Vec<Vec2> = if adjacent {
                [(p.end(), q.start()), (q.end(), p.start())].into_iter().filter(|(x, y)| x.distance(*y) <= EPS).map(|(x, _)| x).collect()
            } else {
                Vec::new()
            };
            if piece_hits(p, q).into_iter().any(|x| !joints.iter().any(|j| j.distance(x) <= EPS)) {
                return (false, pairs);
            }
        }
    }
    (true, pairs)
}

/// The pairs `simple` examines on this input, and its answer.
fn simple_counted(prims: &[Prim]) -> (bool, usize) {
    PAIRS.with(|c| c.set(0));
    let ok = simple(prims);
    (ok, PAIRS.with(std::cell::Cell::get))
}

/// Both versions must agree; returns the answer.
fn same(prims: &[Prim]) -> bool {
    let want = simple_ref(prims).0;
    assert_eq!(simple(prims), want, "different answer for {} pieces", prims.len());
    want
}

/// A fixed-seed generator (splitmix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    /// In `[lo, hi)`.
    fn float(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (self.next() >> 11) as f64 / (1u64 << 53) as f64 * (hi - lo)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A star-shaped ring of `n` lines round the origin: simple.
fn ring(rng: &mut Rng, n: usize, lo: f64, hi: f64) -> Vec<Prim> {
    let pts: Vec<Vec2> = (0..n)
        .map(|k| {
            let a = (k as f64 + rng.float(-0.4, 0.4)) * TAU / n as f64;
            let r = rng.float(lo, hi);
            v(r * a.det_cos(), r * a.det_sin())
        })
        .collect();
    (0..n).map(|k| Prim::line(pts[k], pts[(k + 1) % n])).collect()
}

fn square() -> Vec<Prim> {
    vec![
        Prim::line(v(0.0, 0.0), v(10.0, 0.0)),
        Prim::line(v(10.0, 0.0), v(10.0, 10.0)),
        Prim::line(v(10.0, 10.0), v(0.0, 10.0)),
        Prim::line(v(0.0, 10.0), v(0.0, 0.0)),
    ]
}

#[test]
fn random_rings_agree() {
    let mut rng = Rng(7);
    let (mut yes, mut no) = (0, 0);
    for round in 0..400 {
        let n = 3 + rng.below(40);
        let mut prims = ring(&mut rng, n, 5.0, 10.0);
        match round % 4 {
            // Untouched: simple.
            0 => {}
            // One vertex thrown elsewhere: usually crossing.
            1 => {
                let k = rng.below(n);
                let to = v(rng.float(-12.0, 12.0), rng.float(-12.0, 12.0));
                let (before, after) = (prims[(k + n - 1) % n], prims[k]);
                prims[(k + n - 1) % n] = Prim::line(before.start(), to);
                prims[k] = Prim::line(to, after.end());
            }
            // Arcs far out, round the ring: simple unless two arcs meet.
            2 => {
                for _ in 0..rng.below(5) {
                    let (a, d) = (rng.float(0.0, TAU), rng.float(20.0, 60.0));
                    prims.insert(
                        rng.below(prims.len() + 1),
                        Prim::arc(v(d * a.det_cos(), d * a.det_sin()), rng.float(1.0, 15.0), rng.float(-PI, PI), rng.float(-5.0, 5.0)),
                    );
                }
            }
            // Arcs anywhere, a line replaced by a copy of another.
            _ => {
                prims.push(Prim::arc(v(rng.float(-8.0, 8.0), rng.float(-8.0, 8.0)), rng.float(0.5, 9.0), rng.float(-PI, PI), rng.float(-6.0, 6.0)));
                let (i, j) = (rng.below(n), rng.below(n));
                prims[i] = prims[j];
            }
        }
        if same(&prims) {
            yes += 1;
        } else {
            no += 1;
        }
    }
    assert!(yes > 80 && no > 80, "both answers must be exercised: {yes} simple, {no} not");
}

#[test]
fn random_pieces_on_a_coarse_grid_agree() {
    // Coordinates on a lattice of 0.5 (and 1 + EPS offsets) so that pieces touch, run along each
    // other and share ends all the time.
    let mut rng = Rng(11);
    for _ in 0..3000 {
        let count = 2 + rng.below(8);
        let prims: Vec<Prim> = (0..count)
            .map(|_| {
                let pt = |rng: &mut Rng| {
                    let jitter = [0.0, EPS, -EPS, 2.0 * EPS, 1e-9][rng.below(5)];
                    v(rng.below(9) as f64 * 0.5 + jitter, rng.below(9) as f64 * 0.5)
                };
                if rng.below(5) == 0 {
                    let c = pt(&mut rng);
                    Prim::arc(c, 0.5 * (1 + rng.below(4)) as f64, rng.below(8) as f64 * PI / 4.0, [PI / 2.0, -PI, 2.0 * PI][rng.below(3)])
                } else {
                    Prim::line(pt(&mut rng), pt(&mut rng))
                }
            })
            .collect();
        same(&prims);
    }
}

#[test]
fn a_piece_exactly_at_the_tolerance_agrees() {
    for k in [0.0, 0.5, 0.999_999, 1.0, 1.000_001, 1.5, 2.0, 3.0, 3.5, 4.0, 6.0, 7.0, 10.0] {
        let d = k * EPS;
        // Along a side, overlapping it by a stretch.
        let mut a = square();
        a.push(Prim::line(v(2.0, d), v(8.0, d)));
        same(&a);
        // Beside a side, past its end, or reaching toward it.
        let mut b = square();
        b.push(Prim::line(v(10.0 + d, 3.0), v(10.0 + d, 7.0)));
        same(&b);
        let mut c = square();
        c.push(Prim::line(v(5.0, -3.0), v(5.0, -d)));
        same(&c);
        let mut e = square();
        e.push(Prim::line(v(10.0 + d, 10.0), v(14.0, 12.0)));
        same(&e);
        // An arc ending at distance `d` of a side, and one lying on it.
        let mut f = square();
        f.push(Prim::arc(v(5.0, -3.0), 3.0 - d, PI / 2.0, 0.4));
        same(&f);
        let mut g = square();
        g.push(Prim::arc(v(5.0, -2.0), 2.0 + d, 0.0, PI));
        same(&g);
        // Two arcs of the one circle, apart by `d` of angle-length, and nearly concentric.
        let arcs = [Prim::arc(v(0.0, 0.0), 4.0, 0.0, 1.0), Prim::arc(v(d, 0.0), 4.0, 1.0 + d / 4.0, 1.0)];
        same(&arcs);
        same(&[Prim::arc(v(0.0, 0.0), 100.0, 0.0, 1.0), Prim::arc(v(2e-6, 0.0), 100.0 + 3e-6 + d, 3.0, 1.0)]);
    }
}

#[test]
fn duplicates_and_degenerate_pieces_agree() {
    let mut doubled = square();
    doubled.extend(square());
    same(&doubled);
    let mut twice = square();
    twice.push(twice[1]);
    same(&twice);
    let mut reversed = square();
    reversed.push(reversed[2].reversed());
    same(&reversed);
    for dot in [v(5.0, 5.0), v(30.0, 30.0), v(0.0, 0.0), v(10.0, 10.0)] {
        let mut s = square();
        s.push(Prim::line(dot, dot));
        same(&s);
        let mut t = square();
        t.insert(2, Prim::line(dot, dot + v(1e-9, 0.0)));
        same(&t);
    }
    same(&[]);
    same(&[Prim::line(v(0.0, 0.0), v(1.0, 0.0))]);
    same(&[Prim::arc(v(0.0, 0.0), 1.0, 0.0, 0.0), Prim::arc(v(0.0, 0.0), 0.0, 0.0, 1.0)]);
    same(&[Prim::arc(v(0.0, 0.0), 1.0, 0.0, TAU), Prim::arc(v(0.0, 0.0), 1.0, 1.0, 1.0)]);
}

#[test]
fn values_not_finite_or_huge_agree_on_pieces_that_cross_the_square() {
    // The arcs' circle crosses the square's right side. With a start angle that big, or a sweep
    // of more than a turn, the old scan finds that crossing on the arc.
    let mut crossing = 0;
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 1e150, 1e100, 9e99, 1e17, 100.0] {
        for slot in 0..4 {
            let mut s = square();
            let mut pts = [s[slot].start(), s[slot].end()];
            pts[slot % 2] = v(bad, 3.0);
            s[slot] = Prim::line(pts[0], pts[1]);
            same(&s);
            let mut t = square();
            t.push(Prim::line(v(2.0, bad), v(6.0, 4.0)));
            same(&t);
        }
        let mut a = square();
        a.push(Prim::arc(v(bad, 0.0), 3.0, 0.0, 1.0));
        same(&a);
        let mut b = square();
        b.push(Prim::arc(v(12.0, 5.0), bad, 0.0, 1.0));
        same(&b);
        let mut c = square();
        c.push(Prim::arc(v(12.0, 5.0), 3.0, bad, 7.0));
        let mut d = square();
        d.push(Prim::arc(v(12.0, 5.0), 3.0, 0.0, bad));
        for s in [c, d] {
            if !same(&s) {
                crossing += 1;
            }
        }
    }
    assert!(crossing > 0, "no arc crossed the square");
}

/// Two lines nearly on one line (`rho` radians apart) with a small gap between them along it,
/// and two far lines between them in the ring so that they are not neighbours. The two lines
/// cross in the gap, so a hit is rounding. Their boxes are more than `2 (3 EPS + 1e-9 span)`
/// apart on one axis.
fn near_collinear(rng: &mut Rng, rho: f64) -> Vec<Prim> {
    let phi = rng.float(0.0, TAU);
    let (e, e2) = (v(phi.det_cos(), phi.det_sin()), v((phi + rho).det_cos(), (phi + rho).det_sin()));
    let far = v(-e.y, e.x) * 200.0;
    let o = v(rng.float(-100.0, 100.0), rng.float(-100.0, 100.0));
    let (l1, l2) = (rng.float(10.0, 50.0), rng.float(10.0, 50.0));
    // The span stays below 500.
    let margin = 3.0 * EPS + 1e-9 * 500.0;
    let (lo, hi) = (2.0 * SQRT_2 * margin, 5e-4 * l1.min(l2));
    let gap = lo * (hi / lo).det_powf(rng.float(0.0, 1.0));
    let b = o + e * l1;
    let c = b + e * (0.5 * gap) + e2 * (0.5 * gap);
    vec![Prim::line(o, b), Prim::line(o + far, o + far + e), Prim::line(c, c + e2 * l2), Prim::line(o - far + e, o - far)]
}

#[test]
fn nearly_collinear_lines_a_small_gap_apart_agree() {
    let mut rng = Rng(13);
    let mut rounding_hits = 0;
    for k in 0..5000 {
        let rho = [1e-7, 1e-8, 1e-9, 1e-10, 1e-11][k % 5] * rng.float(1.0, 2.0);
        if !same(&near_collinear(&mut rng, rho)) {
            rounding_hits += 1;
        }
    }
    println!("nearly collinear lines: {rounding_hits} hits made of rounding");
    assert!(rounding_hits > 0, "no hit made of rounding: the test does not bite");
}

#[test]
fn an_arc_with_a_huge_start_angle_agrees() {
    // `a0 + sweep == a0`: the arc's box is one point, and every point of its circle is on it.
    let mut s = square();
    s.push(Prim::arc(v(30.0, 0.0), 3.0, 1e17, 7.0));
    s.push(Prim::line(v(26.9, 0.0), v(27.1, 0.0)));
    assert!(!simple_ref(&s).0);
    assert!(!same(&s));
}

#[test]
fn an_arc_with_a_huge_radius_takes_the_full_scan() {
    for big in [1e6, 1e10, 1e12, 1e14] {
        // Nearly straight, from about (1, 0) to (-1, 0), with lines across its end.
        let arc = Prim::arc(v(0.0, -big), big, FRAC_PI_2 - 1.0 / big, 2.0 / big);
        for k in [-3.0, -1.0, 0.0, 0.5, 1.0, 2.0, 5.0, 10.0] {
            let x = 1.0 + k * EPS;
            let across = Prim::line(v(x, -0.5), v(x, 0.5));
            let prims = [arc, Prim::line(v(-5.0, -5.0), v(-4.0, -5.0)), across, Prim::line(v(-4.0, 5.0), v(-5.0, 5.0))];
            same(&prims);
            assert_eq!(simple_counted(&prims), simple_ref(&prims), "radius {big}, line at {x}");
        }
    }
}

#[test]
fn an_arc_whose_stored_ends_are_off_it_agrees() {
    // Both stored ends at the arc's end: they alone would box only that end.
    let arc = Prim::arc(v(30.0, 0.0), 3.0, 0.0, 1.0);
    let mut s = square();
    s.push(arc.with_start(arc.end()));
    s.push(Prim::line(v(32.9, 0.1), v(33.1, 0.1)));
    assert!(!simple_ref(&s).0);
    assert!(!same(&s));
}

#[test]
fn far_from_the_origin_and_short_pieces_agree() {
    let mut rng = Rng(5);
    for scale in [1e-3, 1.0, 1e3, 1e6] {
        for _ in 0..40 {
            let n = 3 + rng.below(12);
            let mut prims = ring(&mut rng, n, 5.0 * scale, 10.0 * scale);
            for p in &mut prims {
                *p = p.moved(0.0, v(100.0 * scale, -50.0 * scale));
            }
            same(&prims);
        }
    }
}

/// A closed staircase outline of `steps` steps with `n` teeth along the bottom: axis-aligned
/// pieces, as a cell grid snapped to its lattice gives.
fn comb(teeth: usize) -> Vec<Prim> {
    let mut pts = vec![v(0.0, 0.0)];
    for k in 0..teeth {
        let x = 4.0 * k as f64;
        pts.extend([v(x, 3.0), v(x + 2.0, 3.0), v(x + 2.0, 1.0), v(x + 4.0, 1.0)]);
    }
    let end = teeth as f64 * 4.0;
    pts.extend([v(end, -2.0), v(0.0, -2.0)]);
    (0..pts.len()).map(|k| Prim::line(pts[k], pts[(k + 1) % pts.len()])).collect()
}

/// A ring of `n` almost equal arcs of one big circle, ends shared: rounded-cell outline.
fn arcs_ring(n: usize) -> Vec<Prim> {
    (0..n).map(|k| Prim::arc(v(0.0, 0.0), 50.0, k as f64 * TAU / n as f64, TAU / n as f64)).collect()
}

fn count_pair(name: &str, prims: &[Prim]) -> (usize, usize) {
    let (old_ok, old) = simple_ref(prims);
    let (new_ok, new) = simple_counted(prims);
    assert_eq!(old_ok, new_ok, "{name}");
    println!("{name}: {} pieces, simple = {new_ok}, pairs examined: before {old}, after {new}", prims.len());
    (old, new)
}

#[test]
fn the_sweep_examines_far_fewer_pairs() {
    let mut rng = Rng(3);
    let (old, new) = count_pair("ring of 1500 lines", &ring(&mut rng, 1500, 90.0, 100.0));
    assert!(old >= 40 * new, "ring: {old} pairs before, {new} after");
    let (old, new) = count_pair("comb of 300 teeth", &comb(300));
    assert!(old >= 40 * new, "comb: {old} pairs before, {new} after");
}

#[test]
fn a_loop_that_fails_late_still_fails() {
    // The failing pair is the last one the old scan reached.
    let mut prims = comb(40);
    let last = prims.len() - 1;
    prims.insert(last, Prim::line(v(1.0, -3.0), v(1.0, 4.0)));
    assert!(!same(&prims));
    // Arcs: two arcs on one circle that overlap, among many lines.
    let mut mixed = ring(&mut Rng(9), 200, 5.0, 10.0);
    mixed.extend([Prim::arc(v(40.0, 0.0), 5.0, 0.0, 2.0), Prim::arc(v(40.0, 0.0), 5.0, 1.5, 2.0)]);
    assert!(!same(&mixed));
}

/// `cargo test -p solidcraft-feature-cell-grid --profile goldens --lib bench_simple_pairs -- --ignored --nocapture`
#[test]
#[ignore = "prints counts for the review"]
fn bench_simple_pairs() {
    let mut rng = Rng(1);
    for n in [200, 800, 3000] {
        count_pair(&format!("ring {n}"), &ring(&mut rng, n, 90.0, 100.0));
        count_pair(&format!("comb {n}"), &comb(n / 5));
        count_pair(&format!("arcs {n}"), &arcs_ring(n / 20));
    }
}
