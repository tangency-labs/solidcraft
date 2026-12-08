//! `crosses_itself` swept over the pieces' boxes, against the all-pairs original kept below.
//!
//! `pairs_bench` (ignored; run with `--ignored --nocapture`) prints the pairs and boxes each
//! one visits on a 1000-piece outline.
use super::*;
use crate::tests::Lcg;
use solidcraft_math::det::DetMath;
use std::cell::Cell;

thread_local! {
    /// Pairs the swept `crosses_itself` lists, and those of them whose boxes overlap (the ones
    /// that reach the intersection tests), on this thread.
    pub(super) static PAIRS: Cell<usize> = const { Cell::new(0) };
    pub(super) static BOXED: Cell<usize> = const { Cell::new(0) };
    static OLD_PAIRS: Cell<usize> = const { Cell::new(0) };
    static OLD_BOXED: Cell<usize> = const { Cell::new(0) };
}

/// The original, every pair tested, with the same counters.
pub(super) fn crosses_itself_old(outline: &[Outline], touching: bool) -> bool {
    let n = outline.len();
    if !(2..=1000).contains(&n) {
        return false;
    }
    // Tolerances from the outline's own size, plus the coordinates' rounding.
    let ends = || outline.iter().flat_map(|(_, a, b, _)| [*a, *b]);
    let (lo, hi) = ends().fold((Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN)), |(lo, hi), p| {
        (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
    });
    let reach = ends().fold(0.0f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
    let extent = (hi.x - lo.x).max(hi.y - lo.y).max(1e-9);
    let tol = 1e-9 * extent + 1e-12 * reach;
    let near = 1e-6 * extent + 1e-12 * reach;
    let bounds = |s: &Shape| match *s {
        Shape::Line { a, b } => (a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)),
        Shape::Round { c, r, .. } => (c.x - r, c.y - r, c.x + r, c.y + r),
    };
    for i in 0..n {
        for j in i + 1..n {
            OLD_PAIRS.with(|c| c.set(c.get() + 1));
            let (Some(x), Some(y)) = (outline.get(i), outline.get(j)) else { continue };
            let (bx, by) = (bounds(&x.0), bounds(&y.0));
            if bx.2 < by.0 - tol || by.2 < bx.0 - tol || bx.3 < by.1 - tol || by.3 < bx.1 - tol {
                continue;
            }
            OLD_BOXED.with(|c| c.set(c.get() + 1));
            let neighbours = j == i + 1 || (i == 0 && j == n - 1);
            // Neighbours meet at their shared end, where a tangent pair's crossings are rounding
            // noise.
            let shared: Vec<Vec2> = [x.1, x.2].into_iter().filter(|p| p.dist(y.1).min(p.dist(y.2)) <= tol).collect();
            let on = |piece: &Outline, p: Vec2, with_ends: bool| {
                piece.0.param_on(p, tol).is_some() || (with_ends && (piece.1.dist(p) <= tol || piece.2.dist(p) <= tol))
            };
            let with_ends = touching && !neighbours;
            if with_ends && !shared.is_empty() {
                return true;
            }
            if intersections(&x.0, &y.0)
                .into_iter()
                .any(|p| on(x, p, with_ends) && on(y, p, with_ends) && (with_ends || shared.iter().all(|s| s.dist(p) > near)))
            {
                return true;
            }
            // Two lines along one another: no crossing point, but they overlap.
            if let (Shape::Line { a, b }, Shape::Line { a: c, b: d }) = (x.0, y.0)
                && let Some(u) = (b - a).normalized()
            {
                let off = |p: Vec2| ((p - a).x * u.y - (p - a).y * u.x).abs();
                let along = |p: Vec2| (p - a).dot(u);
                let (s0, s1) = (along(c).min(along(d)), along(c).max(along(d)));
                if off(c) <= tol && off(d) <= tol && s1.min(a.dist(b)) - s0.max(0.0) > near {
                    return true;
                }
            }
        }
    }
    false
}

fn line(a: Vec2, b: Vec2) -> Outline {
    (Shape::Line { a, b }, a, b, None)
}

fn arc(c: Vec2, r: f64, start: f64, sweep: f64) -> Outline {
    let at = |t: f64| Vec2::new(c.x + r * t.det_cos(), c.y + r * t.det_sin());
    (Shape::Round { c, r, start, sweep }, at(start), at(start + sweep), Some(sweep >= 0.0))
}

fn polygon(points: &[Vec2]) -> Vec<Outline> {
    (0..points.len()).filter_map(|i| Some(line(*points.get(i)?, *points.get((i + 1) % points.len())?))).collect()
}

/// Both answers, the same on `touching` either way, with the counts `(old, new)` of pairs visited
/// and of boxes overlapping.
fn both(outline: &[Outline]) -> ((usize, usize), (usize, usize)) {
    for touching in [false, true] {
        for c in [&PAIRS, &BOXED, &OLD_PAIRS, &OLD_BOXED] {
            c.with(|c| c.set(0));
        }
        let (old, new) = (crosses_itself_old(outline, touching), crosses_itself(outline, touching));
        assert_eq!(old, new, "touching {touching}: {outline:?}");
        if !touching {
            continue;
        }
        // An answer found early stops both; only a full pass has the same counts to compare.
        if !old {
            assert_eq!(OLD_BOXED.with(Cell::get), BOXED.with(Cell::get));
        }
    }
    ((OLD_PAIRS.with(Cell::get), OLD_BOXED.with(Cell::get)), (PAIRS.with(Cell::get), BOXED.with(Cell::get)))
}

#[test]
fn random_polygons_and_arcs_agree() {
    let mut rng = Lcg(0x5eed_0ff5);
    for case in 0..600 {
        let n = 2 + (rng.next() * 14.0) as usize;
        // Some on a coarse grid so that ends, overlaps and boxes meet exactly.
        let grid = case % 3 == 0;
        let mut p = || {
            let (x, y) = (rng.range(-10.0, 10.0), rng.range(-10.0, 10.0));
            if grid { Vec2::new(x.round(), y.round()) } else { Vec2::new(x, y) }
        };
        let points: Vec<Vec2> = (0..n).map(|_| p()).collect();
        let mut outline = polygon(&points);
        if case % 2 == 0 {
            for k in 0..outline.len() {
                if rng.next() < 0.3 {
                    let (c, r) = (Vec2::new(rng.range(-8.0, 8.0), rng.range(-8.0, 8.0)), rng.range(0.1, 6.0));
                    if let Some(slot) = outline.get_mut(k) {
                        *slot = arc(c, r, rng.range(0.0, 6.0), rng.range(-6.0, 6.0));
                    }
                }
            }
        }
        both(&outline);
    }
}

#[test]
fn simple_rings_agree_and_are_not_crossing() {
    for n in [3usize, 4, 7, 50, 999, 1000] {
        let ring: Vec<Vec2> =
            (0..n).map(|i| Vec2::new(50.0 * (i as f64 / n as f64 * TAU).det_cos(), 50.0 * (i as f64 / n as f64 * TAU).det_sin())).collect();
        let outline = polygon(&ring);
        assert!(!crosses_itself(&outline, true));
        both(&outline);
    }
}

const TAU: f64 = std::f64::consts::TAU;

#[test]
fn edge_cases_agree() {
    let v = Vec2::new;
    let square = [v(0.0, 0.0), v(4.0, 0.0), v(4.0, 4.0), v(0.0, 4.0)];
    let mut cases: Vec<Vec<Outline>> = vec![
        polygon(&[v(0.0, 0.0), v(4.0, 4.0), v(4.0, 0.0), v(0.0, 4.0)]),
        // Two lines along one another.
        vec![line(v(0.0, 0.0), v(4.0, 0.0)), line(v(2.0, 0.0), v(6.0, 0.0)), line(v(6.0, 0.0), v(6.0, 3.0)), line(v(6.0, 3.0), v(0.0, 0.0))],
        // Duplicated and zero-length pieces.
        vec![line(v(0.0, 0.0), v(4.0, 0.0)), line(v(0.0, 0.0), v(4.0, 0.0)), line(v(4.0, 0.0), v(4.0, 0.0)), line(v(4.0, 0.0), v(0.0, 0.0))],
        polygon(&[v(1.0, 1.0), v(1.0, 1.0), v(1.0, 1.0)]),
        polygon(&square),
        // A full circle with its own arcs.
        vec![arc(v(0.0, 0.0), 3.0, 0.0, TAU), arc(v(0.0, 0.0), 3.0, 0.0, TAU)],
        vec![arc(v(0.0, 0.0), 3.0, 0.0, 3.0), arc(v(2.0, 0.0), 3.0, 2.0, 3.0), line(v(5.0, 5.0), v(-5.0, -5.0))],
        // An arc whose box is much larger than its ends.
        vec![arc(v(0.0, 0.0), 10.0, 0.0, 3.0), line(v(-9.0, 5.0), v(9.0, 5.0))],
    ];
    // Boxes a hair either side of the tolerance (about 1e-9 of the extent 20) from touching.
    for gap in [0.0, 1e-12, 1e-10, 2e-8, 1.9e-8, 2.1e-8, 1e-6, 1e-3] {
        cases.push(vec![
            line(v(0.0, 0.0), v(10.0, 0.0)),
            line(v(10.0 + gap, 1.0), v(20.0, 1.0)),
            line(v(20.0, 1.0), v(20.0, 5.0)),
            line(v(20.0, 5.0), v(0.0, 0.0)),
        ]);
    }
    // Non-finite and huge coordinates fall back to every pair.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, f64::MAX, 1e-300] {
        for at in 0..4 {
            let mut pts = square;
            if let Some(p) = pts.get_mut(at) {
                p.x = bad;
            }
            cases.push(polygon(&pts));
            let mut pts = square;
            if let Some(p) = pts.get_mut(at) {
                p.y = bad;
            }
            cases.push(polygon(&pts));
        }
        cases.push(vec![arc(v(0.0, 0.0), bad, 0.0, 3.0), line(v(0.0, 0.0), v(1.0, 1.0)), line(v(1.0, 1.0), v(2.0, 0.0))]);
        cases.push(vec![arc(v(bad, 0.0), 1.0, 0.0, 3.0), line(v(0.0, 0.0), v(1.0, 1.0)), line(v(1.0, 1.0), v(2.0, 0.0))]);
    }
    cases.push(vec![arc(v(0.0, 0.0), -2.0, 0.0, 3.0), line(v(0.0, 0.0), v(1.0, 1.0)), line(v(1.0, 1.0), v(2.0, 0.0))]);
    for case in &cases {
        both(case);
    }
}

#[test]
fn the_piece_limits_are_kept() {
    let ring = |n: usize| polygon(&(0..n).map(|i| Vec2::new(i as f64, (i * i % 7) as f64)).collect::<Vec<_>>());
    for n in [0usize, 1, 2, 3, 1000, 1001, 1200] {
        let outline = ring(n);
        both(&outline);
        if !(2..=1000).contains(&n) {
            assert!(!crosses_itself(&outline, true));
        }
    }
}

/// A wavy ring of `n` pieces, like a gear or a lettering outline.
fn wavy(n: usize) -> Vec<Outline> {
    polygon(
        &(0..n)
            .map(|i| {
                let t = i as f64 / n as f64 * TAU;
                let r = 40.0 + 6.0 * (12.0 * t).det_sin();
                Vec2::new(r * t.det_cos(), r * t.det_sin())
            })
            .collect::<Vec<_>>(),
    )
}

#[test]
fn the_sweep_visits_far_fewer_pairs() {
    let ((old_pairs, old_boxed), (pairs, boxed)) = both(&wavy(1000));
    assert_eq!(old_pairs, 1000 * 999 / 2);
    assert_eq!(old_boxed, boxed);
    assert!(pairs * 20 < old_pairs, "{pairs} of {old_pairs}");
}

#[test]
#[ignore = "prints counts"]
fn pairs_bench() {
    for n in [100, 300, 1000] {
        let ((old_pairs, old_boxed), (pairs, boxed)) = both(&wavy(n));
        println!("n={n}: pairs old {old_pairs} new {pairs}; boxes overlapping old {old_boxed} new {boxed}");
    }
}
