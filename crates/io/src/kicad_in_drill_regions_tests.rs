//! Parity and count tests for the drill assignment in `regions_from_loops_noted`: the former
//! implementation is kept here as the reference.

use std::cell::Cell;

use super::*;

thread_local! {
    static REF_TESTS: Cell<usize> = const { Cell::new(0) };
    static REF_AREAS: Cell<usize> = const { Cell::new(0) };
}

fn regions_from_loops_noted_ref(loops: Vec<Loop2>, drills: Option<&[KicadDrill]>, notes: &mut Vec<String>) -> Vec<Region2> {
    let areas: Vec<f64> = loops.iter().map(|l| l.signed_area().abs()).collect();
    let polylines: Vec<_> = loops.iter().map(|l| l.polyline(1e-3)).collect();
    let samples: Vec<Vec2> = loops.iter().zip(&polylines).map(|(l, poly)| loop_sample_cached(l, poly)).collect();
    // Each loop's box: a sample outside it can't be inside the loop, so most pairs skip the polygon test.
    let boxes: Vec<(Vec2, Vec2)> = polylines
        .iter()
        .map(|poly| {
            poly.iter().fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
                (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
            })
        })
        .collect();
    let in_box = |j: usize, p: Vec2| boxes.get(j).is_some_and(|(lo, hi)| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y);
    let mut parents: Vec<Option<usize>> = vec![None; loops.len()];
    for i in 0..loops.len() {
        let mut best: Option<usize> = None;
        for j in 0..loops.len() {
            if i == j || areas[j] <= areas[i] + 1e-9 {
                continue;
            }
            if in_box(j, samples[i]) && polylines[j].contains(samples[i]) && best.is_none_or(|b| areas[j] < areas[b]) {
                best = Some(j);
            }
        }
        parents[i] = best;
    }
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = parents[i] {
            d += 1;
            i = p;
        }
        d
    };
    let mut regions: Vec<(Vec2, Region2)> = Vec::new();
    let mut region_of: HashMap<usize, usize> = HashMap::new();
    for i in 0..loops.len() {
        if depth(i) % 2 != 0 {
            continue;
        }
        let holes: Vec<Loop2> = (0..loops.len()).filter(|j| parents[*j] == Some(i)).filter_map(|j| loops.get(j).cloned()).collect();
        let region = Region2 { outer: loops[i].ccw(), holes: holes.into_iter().map(|h| h.ccw().reversed()).collect() };
        region_of.insert(i, regions.len());
        regions.push((samples[i], region));
    }
    if let Some(drills) = drills {
        for drill in drills {
            let center = Vec2::new(drill.center[0], drill.center[1]);
            let mut best: Option<usize> = None;
            for (i, (_, region)) in regions.iter().enumerate() {
                // A centre exactly on the outline counts as on the board: `contains` answers for
                // one side of an edge only, which dropped the drills on the other two edges.
                REF_TESTS.with(|c| c.set(c.get() + 1));
                let on_board = region.outer.contains(center) || distance_to_loop(&region.outer, center).is_some_and(|d| d < 1e-6);
                if on_board
                    && !region.holes.iter().any(|h| h.contains(center))
                    && best.is_none_or(|b| {
                        REF_AREAS.with(|c| c.set(c.get() + 2));
                        region.outer.signed_area().abs() < regions[b].1.outer.signed_area().abs()
                    })
                {
                    best = Some(i);
                }
            }
            let Some(i) = best else { continue };
            let size = [drill.size[0].abs(), drill.size[1].abs()];
            let r = (size[0].min(size[1]) * 0.5).max(1e-4);
            let hole =
                if (size[0] - size[1]).abs() <= 1e-6 { Loop2::circle_from(center, r, 0.0) } else { slot_loop(center, size[0], size[1], drill.angle) };
            if let Some((_, region)) = regions.get_mut(i) {
                // A drill that reaches the board's edge (a castellated hole) is a notch in the
                // outline, not a hole inside it.
                let reach = size[0].max(size[1]) * 0.5 + 1e-6;
                if distance_to_loop(&region.outer, center).is_some_and(|d| d < reach) {
                    if !drill_crosses(&region.outer, &hole) {
                        // Wholly inside the outline, only near it: an ordinary hole.
                        region.holes.push(hole.reversed());
                        continue;
                    }
                    if let Some(notched) = notch_loop(&region.outer, &hole, center) {
                        region.outer = notched;
                        continue;
                    }
                    notes.push(format!(
                        "the drill at ({:.3}, {:.3}) mm reaches the board's edge but could not be cut as a half-hole: it is kept as a hole",
                        center.x, -center.y
                    ));
                }
                region.holes.push(hole.reversed());
            }
        }
    }
    regions.into_iter().map(|(_, r)| r).collect()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + w, y), Vec2::new(x + w, y + h), Vec2::new(x, y + h)])
}

fn drill(x: f64, y: f64, d: f64) -> KicadDrill {
    KicadDrill { center: [x, y], size: [d, d], angle: 0.0, plated: true }
}

/// The old scan and the new agree on every drill that reaches no cutout's or island's edge. One
/// that does now opens into the cutout (`a_hole_across_a_cutouts_edge_opens_into_it`) and cuts both
/// sides of the gap round an island (`a_hole_over_a_gap_cuts_both_sides`), so it is left out here.
/// So is one that runs into a drill before it, with which it is now one hole
/// (`overlapping_holes_are_one_hole_in_any_order`); one just like it still changes nothing.
/// And so is one the old scan named in a note, which it kept as a hole across the edge: it is now cut
/// there (`half_holes_that_cut_the_board_into_pieces_keep_them_all`).
fn same(loops: Vec<Loop2>, drills: &[KicadDrill]) {
    let board = regions_from_loops(loops.clone(), None);
    let holds = |r: &Region2, p: Vec2| r.holes.iter().any(|hole| hole.contains(p));
    let islands: Vec<&Loop2> = board.iter().map(|r| &r.outer).filter(|outer| board.iter().any(|r| holds(r, outer.centroid()))).collect();
    let at_cutout = |d: &KicadDrill| {
        let (center, reach) = (Vec2::new(d.center[0], d.center[1]), drill_reach(d));
        board.iter().flat_map(|r| &r.holes).chain(islands.iter().copied()).any(|hole| distance_to_loop(hole, center).is_some_and(|away| away < reach))
    };
    let meets = |a: &KicadDrill, b: &KicadDrill| {
        let away = (a.center[0] - b.center[0]).det_hypot(a.center[1] - b.center[1]);
        drill_key(a) != drill_key(b) && away < drill_reach(a) + drill_reach(b)
    };
    let mut compared: Vec<KicadDrill> = Vec::new();
    for drill in drills.iter().filter(|d| !at_cutout(d)) {
        if !compared.iter().any(|earlier| meets(earlier, drill)) {
            compared.push(drill.clone());
        }
    }
    assert!(drills.is_empty() || !compared.is_empty(), "nothing left to compare");
    let old = loop {
        // The counts are those of the last scan alone.
        REF_TESTS.with(|c| c.set(0));
        let mut noted = Vec::new();
        let old = regions_from_loops_noted_ref(loops.clone(), Some(&compared), &mut noted);
        if noted.is_empty() {
            break old;
        }
        let before = compared.len();
        compared.retain(|d| {
            let at = format!("({:.3}, {:.3})", d.center[0], -d.center[1]);
            !noted.iter().any(|note| note.contains(&at))
        });
        assert!(compared.len() < before, "a note names no drill: {noted:?}");
    };
    let mut n_new = Vec::new();
    let new = regions_from_loops_noted(loops, Some(&compared), &mut n_new);
    assert_eq!(format!("{old:?}"), format!("{new:?}"));
    assert!(n_new.is_empty(), "{n_new:?}");
}

/// A panel of `n` x `n` boards, a third with a cutout, a few round.
fn panel(n: usize, rng: &mut Rng) -> Vec<Loop2> {
    let mut loops = Vec::new();
    for gx in 0..n {
        for gy in 0..n {
            let (x, y) = (gx as f64 * 30.0, gy as f64 * 30.0);
            if (gx + gy) % 5 == 4 {
                loops.push(Loop2::circle(Vec2::new(x + 10.0, y + 10.0), 10.0));
            } else {
                loops.push(rect(x, y, 20.0, 20.0));
            }
            if rng.next() < 0.33 {
                loops.push(rect(x + 5.0, y + 5.0, 6.0, 6.0));
            }
        }
    }
    loops
}

fn random_drills(n: usize, extent: f64, rng: &mut Rng) -> Vec<KicadDrill> {
    (0..n)
        .map(|_| {
            let (x, y) = (rng.next() * extent, rng.next() * extent);
            // Some centres land on a grid line: exactly on a board's edge.
            let (x, y) = if rng.next() < 0.2 { ((x / 30.0).floor() * 30.0, y) } else { (x, y) };
            let d = 0.3 + rng.next() * 1.5;
            if rng.next() < 0.15 { KicadDrill { center: [x, y], size: [d, d * 2.0], angle: rng.next() * 3.0, plated: false } } else { drill(x, y, d) }
        })
        .collect()
}

#[test]
fn random_panels_give_the_same_regions() {
    let mut rng = Rng(7);
    let mut cases = Vec::with_capacity(16);
    for n in [1, 2, 4, 6] {
        for _ in 0..4 {
            let loops = panel(n, &mut rng);
            let drills = random_drills(150, n as f64 * 30.0, &mut rng);
            cases.push((loops, drills));
        }
    }
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let cases = &cases;
                let next = &next;
                scope.spawn(move || {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((loops, drills)) = cases.get(i) else { break };
                        same(loops.clone(), drills);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn a_drill_at_the_tolerance_and_duplicates_match() {
    let loops = vec![rect(0.0, 0.0, 10.0, 10.0), rect(20.0, 0.0, 10.0, 10.0), rect(3.0, 3.0, 2.0, 2.0)];
    for off in [0.0, 1e-9, 1e-7, 9.9e-7, 1e-6, 1.1e-6, 1e-5, 1e-4, 2e-4, 5e-4] {
        let drills = [
            drill(10.0 + off, 5.0, 0.4),
            drill(-off, 5.0, 0.4),
            drill(5.0, 10.0 + off, 0.4),
            drill(5.0, -off, 0.4),
            drill(5.0, -off, 0.4),
            drill(4.0, 4.0, 0.2),
        ];
        same(loops.clone(), &drills);
    }
}

#[test]
fn degenerate_loops_and_odd_values_match() {
    let flat = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(10.0, 0.0)]);
    let huge = rect(-1e300, -1e300, 2e300, 2e300);
    let loops = vec![rect(0.0, 0.0, 10.0, 10.0), flat.clone(), rect(0.0, 0.0, 10.0, 10.0), huge];
    let drills = vec![
        drill(5.0, 5.0, 1.0),
        drill(f64::NAN, 5.0, 1.0),
        drill(5.0, f64::INFINITY, 1.0),
        drill(f64::NEG_INFINITY, f64::NAN, 1.0),
        drill(1e299, 1e299, 1.0),
        drill(5.0, 0.0, 0.0),
        drill(5.0, 5.0, f64::NAN),
    ];
    same(loops, &drills);
    same(vec![flat], &drills);
    same(vec![rect(0.0, 0.0, 10.0, 10.0)], &[]);
    same(Vec::new(), &drills);
}

#[test]
fn nested_boards_and_edge_notches_match() {
    let loops = vec![rect(0.0, 0.0, 40.0, 40.0), rect(5.0, 5.0, 30.0, 30.0), rect(10.0, 10.0, 10.0, 10.0), rect(100.0, 0.0, 10.0, 10.0)];
    let mut drills = vec![drill(0.0, 20.0, 1.0), drill(0.0, 20.0, 1.0), drill(40.0, 20.0, 1.0), drill(20.0, 0.0, 2.0)];
    drills.extend((0..60).map(|k| drill(k as f64 * 0.7, 20.0 - k as f64 * 0.1, 0.5)));
    same(loops, &drills);
}

/// A corner that is not finite gives no box: `min` and `max` skip a NaN corner, whose edges
/// `contains` still counts, and the old scan put the drill at (-5, 2) in that region.
#[test]
fn a_non_finite_corner_turns_the_filter_off() {
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    let corner_at = |x: f64, y: f64| Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(x, y)]);
    let drills = [drill(-5.0, 2.0, 0.4), drill(5.0, 5.0, 0.4), drill(15.0, 2.0, 0.4), drill(5.0, -3.0, 0.4), drill(-5.0, 8.0, 0.4)];
    let regions = regions_from_loops_noted_ref(vec![corner_at(nan, 5.0)], Some(&drills[..1]), &mut Vec::new());
    assert_eq!(regions.iter().map(|r| r.holes.len()).sum::<usize>(), 1, "the old scan holes the region");
    same(vec![corner_at(nan, 5.0)], &drills[..1]);
    for (x, y) in [(nan, 5.0), (5.0, nan), (nan, nan), (-inf, 5.0), (inf, 5.0), (5.0, inf), (5.0, -inf), (-inf, nan)] {
        same(vec![corner_at(x, y)], &drills);
        same(vec![corner_at(x, y), rect(100.0, 0.0, 10.0, 10.0)], &drills);
    }
}

/// Boards scattered so that many overlap without either holding the other's sample: both are
/// solid, and a drill in the overlap has two or more candidate regions.
fn overlapping_boards(n: usize, rng: &mut Rng) -> Vec<Loop2> {
    (0..n).map(|_| rect(rng.next() * 60.0, rng.next() * 60.0, 8.0 + rng.next() * 22.0, 8.0 + rng.next() * 22.0)).collect()
}

#[test]
fn overlapping_boards_break_ties_the_same_way() {
    let a = rect(0.0, 0.0, 20.0, 20.0); // area 400, sample (10, 10)
    let b = rect(15.0, 15.0, 12.0, 12.0); // area 144, sample (21, 21): outside a
    let c = rect(14.5, 14.5, 12.0, 12.0); // area 144 too, sample (20.5, 20.5): outside a
    let drills = [drill(17.0, 17.0, 0.4)];
    // The smallest region takes the drill, the first of them on a tie.
    for (loops, taker) in [(vec![a.clone(), b.clone(), c.clone()], 1), (vec![c.clone(), b.clone(), a.clone()], 0), (vec![b.clone(), a.clone()], 0)] {
        REF_AREAS.with(|n| n.set(0));
        same(loops.clone(), &drills);
        assert!(REF_AREAS.with(Cell::get) > 0, "no tie-break between candidate regions");
        let holes: Vec<usize> = regions_from_loops(loops, Some(&drills)).iter().map(|r| r.holes.len()).collect();
        let mut expected = vec![0; holes.len()];
        expected[taker] = 1;
        assert_eq!(holes, expected);
    }
    let mut rng = Rng(23);
    REF_AREAS.with(|n| n.set(0));
    for _ in 0..4 {
        let loops = overlapping_boards(20, &mut rng);
        let drills = random_drills(200, 90.0, &mut rng);
        same(loops, &drills);
    }
    assert!(REF_AREAS.with(Cell::get) > 0, "no tie-break between candidate regions");
}

/// A half-hole makes a board smaller than the one it overlaps: the drill after the cut must weigh
/// the notched outline's area, not the one cached before.
#[test]
fn a_notch_resets_the_cached_area() {
    let x = rect(0.0, 0.0, 20.0, 20.0); // area 400, sample (10, 10)
    let y = rect(15.0, 15.0, 19.0, 21.0); // area 399, sample (24.5, 25.5): outside x
    let drills = [drill(17.0, 17.0, 0.4), drill(5.0, 0.0, 2.0), drill(18.0, 18.0, 0.4)];
    same(vec![x.clone(), y.clone()], &drills);
    let mut notes = Vec::new();
    let regions = regions_from_loops_noted(vec![x, y], Some(&drills), &mut notes);
    assert!(notes.is_empty(), "{notes:?}");
    let notched = regions[0].outer.signed_area().abs();
    assert!(notched < 399.0, "the half-hole is cut: {notched}");
    // Before the cut y is the smaller and takes the first drill; after it, x takes the last.
    let holes: Vec<usize> = regions.iter().map(|r| r.holes.len()).collect();
    assert_eq!(holes, [1, 1]);
}

fn counts(n: usize) -> (usize, usize, usize) {
    let mut rng = Rng(11);
    let loops = panel(n, &mut rng);
    let drills = random_drills(40 * n * n, n as f64 * 30.0, &mut rng);
    REF_TESTS.with(|c| c.set(0));
    REF_AREAS.with(|c| c.set(0));
    super::REGION_TESTS.with(|c| c.set(0));
    same(loops, &drills);
    (REF_TESTS.with(Cell::get), super::REGION_TESTS.with(Cell::get), REF_AREAS.with(Cell::get))
}

#[test]
fn the_filter_cuts_the_outline_tests_by_a_large_factor() {
    let (before, after, _) = counts(10);
    assert!(before >= 40 * after, "{before} outline tests before, {after} after");
}

#[test]
#[ignore = "bench: prints operation counts"]
fn bench_counts() {
    for n in [5, 10, 20] {
        let (before, after, areas) = counts(n);
        println!("panel {n}x{n}: outline tests before {before}, after {after}; area calls before {areas}");
    }
}
