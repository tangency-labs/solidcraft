//! The scans of `thin.rs` that were quadratic or cubic (vertex merging, the clearance of an outline
//! from its chain, the grouping of nearby walls) against the linear scans they replaced, which are
//! kept here as the reference. Each is held to the same answer bit for bit, and to far less work,
//! counted (distance comparisons, segments tried, box pairs examined), not timed.

use solidcraft_math::det::DetMath;
use std::cell::Cell;
use std::thread::LocalKey;

use cad_values::{Seg2, Vec2};
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;

use super::{MERGE_TOL, NearIndex, VertexIndex, touching_groups};
use crate::thin_wall_regions;

thread_local! {
    pub(super) static DISTANCES: Cell<u64> = const { Cell::new(0) };
    pub(super) static SEGMENTS: Cell<u64> = const { Cell::new(0) };
    pub(super) static PAIRS: Cell<u64> = const { Cell::new(0) };
    static REFERENCE: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn count(counter: &'static LocalKey<Cell<u64>>) {
    counter.with(|c| c.set(c.get() + 1));
}

fn counted(counter: &'static LocalKey<Cell<u64>>) -> u64 {
    counter.with(Cell::get)
}

fn reset() {
    for c in [&DISTANCES, &SEGMENTS, &PAIRS] {
        c.with(|c| c.set(0));
    }
}

/// Whether the scans run as they did before (see [`with_reference`]).
pub(super) fn reference() -> bool {
    REFERENCE.with(Cell::get)
}

/// Runs `f` with the three scans of `thin.rs` replaced by the references below.
fn with_reference<T>(f: impl FnOnce() -> T) -> T {
    REFERENCE.with(|r| r.set(true));
    let out = f();
    REFERENCE.with(|r| r.set(false));
    out
}

/// The vertex scan as it was: the first vertex within `MERGE_TOL`.
pub(super) fn vertex_reference(verts: &[Vec2], p: Vec2) -> Option<usize> {
    verts.iter().position(|v| {
        count(&DISTANCES);
        v.dist(p) <= MERGE_TOL
    })
}

/// The clearance scan as it was: every segment's box, then the distance where the box holds `p`.
pub(super) fn any_near_reference(segs: &[Seg2], boxes: &[Aabb2], p: Vec2, reach: f64, least: f64) -> bool {
    let near = |(s, bounds): (&Seg2, &Aabb2)| {
        count(&SEGMENTS);
        bounds.inflated(reach).contains(p) && s.point_at(s.closest_param(p)).dist(p) < least
    };
    segs.iter().zip(boxes).any(near)
}

/// The grouping as it was: every pair of boxes, the group of one relabelled onto the other.
pub(super) fn groups_reference(reach: &[Aabb2]) -> (Vec<usize>, Vec<(usize, usize)>) {
    let n = reach.len();
    let mut group: Vec<usize> = (0..n).collect();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, a) in reach.iter().enumerate() {
        for (j, b) in reach.iter().enumerate().skip(i + 1) {
            count(&PAIRS);
            if a.meets(b) {
                pairs.push((i, j));
                let (from, to) = (group.get(j).copied().unwrap_or(j), group.get(i).copied().unwrap_or(i));
                if from != to {
                    for g in &mut group {
                        if *g == from {
                            *g = to;
                        }
                    }
                }
            }
        }
    }
    (group, pairs)
}

/// A small deterministic generator, so a failure replays.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }
    fn pick(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n - 1)
    }
}

/// Points looked up one after another in the index and by the linear scan: same answers, in the
/// same order, so the same vertices.
fn assert_same_vertices(points: &[Vec2]) {
    let mut index = VertexIndex::default();
    let mut verts: Vec<Vec2> = Vec::new();
    for (k, &p) in points.iter().enumerate() {
        let want = vertex_reference(&verts, p);
        let got = index.find(p);
        assert_eq!(got, want, "point {k} {p:?}");
        let id = index.find_or_add(p);
        let want_id = want.unwrap_or_else(|| {
            verts.push(p);
            verts.len() - 1
        });
        assert_eq!(id, want_id, "point {k} {p:?}");
    }
    assert_eq!(index.len(), verts.len());
}

#[test]
fn vertices_match_the_linear_scan_on_random_points() {
    let mut rng = Rng(7);
    for scale in [1e-6, 1e-4, 1.0, 1e3, 1e6] {
        let points: Vec<Vec2> = (0..1500).map(|_| Vec2::new(rng.range(0.0, 40.0 * scale), rng.range(-30.0 * scale, 30.0 * scale))).collect();
        assert_same_vertices(&points);
        // Points a few merge distances from earlier ones: many land close, some within.
        let mut near: Vec<Vec2> = Vec::new();
        for k in 0..2000 {
            let base = if k < 50 { Vec2::new(rng.range(0.0, 30.0), rng.range(0.0, 30.0)) } else { near[rng.pick(near.len())] };
            near.push(Vec2::new(base.x + rng.range(-3.0, 3.0) * MERGE_TOL, base.y + rng.range(-3.0, 3.0) * MERGE_TOL));
        }
        assert_same_vertices(&near);
    }
}

#[test]
fn vertices_match_at_exactly_the_merge_distance() {
    let mut points = Vec::new();
    for base in [0.0, 1.0, 12.345, -7.5, 999_999.999] {
        points.push(Vec2::new(base, base));
        for by in [MERGE_TOL, -MERGE_TOL, MERGE_TOL * (1.0 - 1e-12), MERGE_TOL * (1.0 + 1e-12), MERGE_TOL * 0.5, 2.0 * MERGE_TOL, 3.0 * MERGE_TOL] {
            points.push(Vec2::new(base + by, base));
            points.push(Vec2::new(base, base + by));
            points.push(Vec2::new(base - by, base + by));
        }
        // On the diagonal: the distance is a rounded square root.
        let d = MERGE_TOL / 2f64.sqrt();
        points.extend([Vec2::new(base + d, base + d), Vec2::new(base - d, base + d), Vec2::new(base + d * 1.0000001, base + d)]);
    }
    // Either side of the cell borders (a cell is twice the merge distance wide).
    for k in -20..20 {
        let edge = f64::from(k) * 2.0 * MERGE_TOL;
        for by in [-1e-13, 0.0, 1e-13, MERGE_TOL, -MERGE_TOL] {
            points.push(Vec2::new(edge + by, 0.0));
            points.push(Vec2::new(0.0, edge + by));
        }
    }
    assert_same_vertices(&points);
}

#[test]
fn vertices_match_with_duplicates_and_extremes() {
    let big = [1e9, 1e9 + 1e-7, 1e9 + 1e-6, -1e9, 1e10, 1e15, 1e300, -1e300, f64::MAX, f64::MIN, 9.99999999e8, 1.00000001e9];
    let mut points = Vec::new();
    for &x in &big {
        for &y in &[0.0, 1.0, x, -x] {
            points.push(Vec2::new(x, y));
            points.push(Vec2::new(x, y)); // a duplicate
            points.push(Vec2::new(x + MERGE_TOL, y));
            points.push(Vec2::new(y, x));
        }
    }
    for p in [
        Vec2::new(f64::NAN, 0.0),
        Vec2::new(0.0, f64::NAN),
        Vec2::new(f64::INFINITY, 0.0),
        Vec2::new(f64::NEG_INFINITY, f64::INFINITY),
        Vec2::new(f64::INFINITY, f64::INFINITY),
        Vec2::new(0.0, 0.0),
        Vec2::new(-0.0, 0.0),
        Vec2::new(5e-324, -5e-324),
    ] {
        points.extend([p, p, Vec2::new(0.0, 0.0)]);
    }
    // Finite points near the big ones, after and before them.
    points.extend((0..50).map(|k| Vec2::new(1e9 - 1e-7 * f64::from(k), 1e9)));
    assert_same_vertices(&points);
    let reversed: Vec<Vec2> = points.iter().rev().copied().collect();
    assert_same_vertices(&reversed);
}

fn random_segments(rng: &mut Rng, n: usize, span: f64) -> Vec<Seg2> {
    (0..n)
        .map(|_| {
            let a = Vec2::new(rng.range(0.0, span), rng.range(0.0, span));
            if rng.next() < 0.25 {
                Seg2::Arc { center: a, radius: rng.range(0.05, 3.0), start: rng.range(0.0, 6.0), sweep: rng.range(-3.0, 3.0) }
            } else {
                Seg2::Line { a, b: Vec2::new(a.x + rng.range(-2.0, 2.0), a.y + rng.range(-2.0, 2.0)) }
            }
        })
        .collect()
}

#[test]
fn nearness_matches_the_scan_over_every_segment() {
    let mut rng = Rng(11);
    for (n, span) in [(1, 5.0), (8, 5.0), (300, 40.0), (300, 400.0), (300, 3.0)] {
        let segs = random_segments(&mut rng, n, span);
        let index = NearIndex::new(&segs);
        let boxes: Vec<Aabb2> = segs.iter().map(Seg2::bounds).collect();
        for _ in 0..400 {
            let p = Vec2::new(rng.range(-3.0, span + 3.0), rng.range(-3.0, span + 3.0));
            let reach = rng.range(0.0, 2.0) + 1e-3;
            let least = reach * rng.range(0.1, 1.0);
            assert_eq!(index.any_near(p, reach, least), any_near_reference(&segs, &boxes, p, reach, least), "{p:?} {reach} {least}");
        }
        // On a box's edge, and on a segment's end.
        for s in &segs {
            for p in [s.start(), s.end(), s.mid()] {
                for reach in [0.0, 1e-3, 0.5] {
                    let least = reach * 0.5 + 1e-9;
                    assert_eq!(index.any_near(p, reach, least), any_near_reference(&segs, &boxes, p, reach, least));
                }
            }
            let b = s.bounds();
            for p in [b.min, b.max, Vec2::new(b.max.x + 0.25, b.min.y)] {
                assert_eq!(index.any_near(p, 0.25, 0.2), any_near_reference(&segs, &boxes, p, 0.25, 0.2));
            }
        }
    }
}

#[test]
fn nearness_matches_with_huge_empty_and_non_finite_boxes() {
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let segs = vec![
        line([0.0, 0.0], [1.0, 1.0]),
        line([1e300, 0.0], [-1e300, 1.0]),
        line([f64::NAN, 0.0], [1.0, 1.0]),
        line([0.0, f64::INFINITY], [1.0, 1.0]),
        line([1e15, 1e15], [1e15 + 1.0, 1e15]),
        line([2.0, 2.0], [2.0, 2.0]),
        line([-1e12, 5.0], [1e12, 5.0]),
    ];
    let index = NearIndex::new(&segs);
    let boxes: Vec<Aabb2> = segs.iter().map(Seg2::bounds).collect();
    let probes = [[0.5, 0.5], [2.0, 2.0], [1e15, 1e15], [0.0, 5.0], [1e11, 5.0001], [0.0, 1e300], [-1e300, 0.0], [1e300, 0.5], [3.0, 3.0]];
    for p in probes {
        let p = Vec2::new(p[0], p[1]);
        for (reach, least) in [(1e-3, 1e-3), (1.0, 0.5), (1e-3, 1.0), (0.0, 0.0), (1e12, 1e12)] {
            assert_eq!(index.any_near(p, reach, least), any_near_reference(&segs, &boxes, p, reach, least), "{p:?} {reach} {least}");
        }
    }
    let empty = NearIndex::new(&[]);
    assert!(!empty.any_near(Vec2::ZERO, 1.0, 1.0));
}

fn boxes_of(rng: &mut Rng, n: usize, span: f64, size: f64) -> Vec<Aabb2> {
    (0..n)
        .map(|_| {
            let (x, y) = (rng.range(0.0, span), rng.range(0.0, span));
            Aabb2 { min: Vec2::new(x, y), max: Vec2::new(x + rng.range(0.0, size), y + rng.range(0.0, size)) }
        })
        .collect()
}

fn assert_same_groups(reach: &[Aabb2]) {
    assert_eq!(touching_groups(reach), groups_reference(reach));
}

#[test]
fn groups_match_the_pairwise_scan() {
    let mut rng = Rng(23);
    for (n, span, size) in [
        (0, 10.0, 1.0),
        (1, 10.0, 1.0),
        (2, 10.0, 20.0),
        (60, 10.0, 1.0),
        (400, 100.0, 4.0),
        (400, 100.0, 40.0),
        (400, 20.0, 1.0),
        (500, 1000.0, 1.0),
    ] {
        assert_same_groups(&boxes_of(&mut rng, n, span, size));
    }
    // Boxes sharing only an edge or a corner, identical boxes, flat boxes.
    let b = |x0: f64, y0: f64, x1: f64, y1: f64| Aabb2 { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) };
    let boxes = vec![
        b(0.0, 0.0, 1.0, 1.0),
        b(1.0, 0.0, 2.0, 1.0),
        b(1.0, 1.0, 2.0, 2.0),
        b(0.0, 0.0, 1.0, 1.0),
        b(5.0, 5.0, 5.0, 5.0),
        b(5.0, 5.0, 5.0, 5.0),
        b(2.0, 2.0, 3.0, 3.0),
        b(1.0 + 1e-12, 0.0, 1.5, 1.0),
    ];
    assert_same_groups(&boxes);
    // Rows of chains by hand, as a wall grid has them, in an order that is not by position.
    let mut shuffled: Vec<Aabb2> = (0..200)
        .map(|k| b(f64::from((k * 37) % 20), f64::from((k * 11) % 10), f64::from((k * 37) % 20) + 1.0, f64::from((k * 11) % 10) + 1.0))
        .collect();
    assert_same_groups(&shuffled);
    shuffled.reverse();
    assert_same_groups(&shuffled);
}

#[test]
fn groups_match_with_empty_non_finite_and_huge_boxes() {
    let mut rng = Rng(5);
    let mut boxes = boxes_of(&mut rng, 80, 30.0, 3.0);
    let nan = Vec2::new(f64::NAN, 0.0);
    boxes.insert(3, Aabb2::EMPTY);
    boxes.insert(10, Aabb2 { min: nan, max: nan });
    boxes.insert(20, Aabb2 { min: Vec2::new(-f64::INFINITY, -f64::INFINITY), max: Vec2::new(f64::INFINITY, f64::INFINITY) });
    boxes.insert(30, Aabb2 { min: Vec2::new(5.0, 5.0), max: Vec2::new(1.0, 1.0) });
    boxes.insert(40, Aabb2 { min: Vec2::new(-1e300, 0.0), max: Vec2::new(1e300, 40.0) });
    boxes.push(Aabb2 { min: Vec2::new(1e15, 1e15), max: Vec2::new(1e15 + 1.0, 1e15 + 1.0) });
    boxes.push(Aabb2::EMPTY);
    assert_same_groups(&boxes);
    boxes.reverse();
    assert_same_groups(&boxes);
}

fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
    Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }
}

/// One long open chain of `n` segments, drifting right in a wave.
fn wave(n: usize, amplitude: f64) -> Vec<Vec<Seg2>> {
    let at = |k: usize| [k as f64 * 1.3, amplitude * (k as f64 * 0.7).det_sin()];
    vec![(0..n).map(|k| line(at(k), at(k + 1))).collect()]
}

/// `n` chains of two segments each, on a grid whose cells hold one apiece; `gap` is the room
/// between chains' boxes (a wall's reach is a few thicknesses).
fn grid(n: usize, gap: f64) -> Vec<Vec<Seg2>> {
    let columns = 40;
    (0..n)
        .map(|k| {
            let (x, y) = ((k % columns) as f64 * (2.0 + gap), (k / columns) as f64 * (2.0 + gap));
            vec![line([x, y], [x + 1.5, y]), line([x + 1.5, y], [x + 1.5, y + 1.5])]
        })
        .collect()
}

fn run(curves: &[Vec<Seg2>], thickness: f64) -> String {
    format!("{:?}", thin_wall_regions(curves, thickness, 0.0).map_err(|e| e.to_string()))
}

/// The same walls from the new scans and from the references: identical to the last bit.
#[test]
fn walls_are_bit_identical_to_the_reference_scans() {
    let cases: Vec<(Vec<Vec<Seg2>>, f64)> = vec![
        (wave(60, 3.0), 0.4),
        (wave(60, 0.01), 0.4),
        (grid(70, 6.0), 0.5),
        (grid(70, 0.3), 0.5),
        (grid(70, 2.0), 0.5),
        (grid(30, 1.0), 2.5),
        (vec![line([0.0, 0.0], [5.0, 0.0]), line([5.0, 0.0], [5.0, 5.0]), line([5.0, 5.0], [0.0, 0.0])].into_iter().map(|s| vec![s]).collect(), 0.3),
        (
            vec![vec![line([0.0, 0.0], [5.0, 0.0])], vec![line([5.0 + MERGE_TOL, 0.0], [5.0, 4.0])], vec![line([5.0, 4.0 + MERGE_TOL], [0.0, 4.0])]],
            0.3,
        ),
        (vec![vec![line([0.0, 0.0], [1e9, 0.0])], vec![line([1e9, 0.0], [1e9, 1.0])]], 0.3),
        (vec![vec![line([0.0, 0.0], [f64::NAN, 0.0])]], 0.3),
        (vec![vec![line([0.0, 0.0], [2.0, 0.0])], vec![line([0.0, 0.0], [2.0, 0.0])]], 0.3),
    ];
    for (k, (curves, thickness)) in cases.iter().enumerate() {
        let fresh = run(curves, *thickness);
        let old = with_reference(|| run(curves, *thickness));
        assert_eq!(fresh, old, "case {k}");
    }
}

fn counts() -> [u64; 3] {
    [counted(&DISTANCES), counted(&SEGMENTS), counted(&PAIRS)]
}

/// Work counted, not timed: the new scans compare a small fraction of what the old ones did.
#[test]
fn the_scans_do_a_fraction_of_the_comparisons() {
    let curves = wave(400, 3.0);
    reset();
    let fresh = run(&curves, 0.4);
    let new_chain = counts();
    reset();
    let old = with_reference(|| run(&curves, 0.4));
    let old_chain = counts();
    assert_eq!(fresh, old);
    assert!(new_chain[0] * 20 < old_chain[0], "distances {new_chain:?} against {old_chain:?}");
    assert!(new_chain[1] * 20 < old_chain[1], "segments {new_chain:?} against {old_chain:?}");

    let curves = grid(600, 6.0);
    reset();
    let fresh = run(&curves, 0.5);
    let new_grid = counts();
    reset();
    let old = with_reference(|| run(&curves, 0.5));
    let old_grid = counts();
    assert_eq!(fresh, old);
    assert!(new_grid[0] * 20 < old_grid[0], "distances {new_grid:?} against {old_grid:?}");
    assert!(new_grid[2] * 20 < old_grid[2], "pairs {new_grid:?} against {old_grid:?}");
}

/// The bench of the issue, in the profiling profile:
/// `cargo test --profile profiling -p solidcraft-sketch --lib thin_scan_bench -- --ignored --nocapture`.
/// One long chain of S segments, then C chains of two segments: counts and times, before (the
/// reference scans) and after, and whether the walls are the same bit for bit.
#[test]
#[ignore = "a measurement, not a check"]
fn thin_scan_bench() {
    let sizes = std::env::var("THIN_SCAN_BENCH")
        .ok()
        .and_then(|v| v.split(',').filter_map(|s| s.trim().parse::<usize>().ok()).collect::<Vec<_>>().into())
        .unwrap_or_else(|| vec![1500, 800]);
    let (s, c) = (sizes.first().copied().unwrap_or(1500), sizes.get(1).copied().unwrap_or(800));
    let cases = [("A: one chain, S segments", wave(s, 3.0), 0.4, s), ("B: C chains of 2 segments", grid(c, 6.0), 0.5, 2 * c)];
    for (name, curves, thickness, segments) in cases {
        let mut results = Vec::new();
        for old in [true, false] {
            reset();
            let start = std::time::Instant::now();
            let out = if old { with_reference(|| run(&curves, thickness)) } else { run(&curves, thickness) };
            let took = start.elapsed();
            let [distances, segs, pairs] = counts();
            println!(
                "{name} (S={segments}, C={}): {} distances={distances} segments_tried={segs} box_pairs={pairs} time={took:?}",
                curves.len(),
                if old { "before" } else { "after " }
            );
            results.push(out);
        }
        assert_eq!(results.first(), results.get(1), "{name}: not bit for bit identical");
        println!("{name}: bit for bit identical ({} bytes of output)", results.first().map_or(0, String::len));
    }
}
