//! #28212: `snap_point`'s `edge_mid` samples a body's edges only while the box that holds them is
//! no farther from the point than the nearest edge found so far. The midpoint it snaps to is the
//! one the full scan found, bit for bit, at every point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::{edge_floor, snap_point};
use crate::Session;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_doc::kernel::{Body, EdgeInfo};
use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_geom::prelude::*;
use std::cell::Cell;

thread_local! {
    /// The bodies `edge_mid` sampled the edges of on this thread, and those edges.
    static SAMPLED: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Counts one body whose `edges` edges `edge_mid` sampled.
pub(super) fn count_sampled(edges: usize) {
    SAMPLED.with(|c| {
        let (bodies, total) = c.get();
        c.set((bodies + 1, total + edges));
    });
}

/// `f`'s result, and the bodies and edges `edge_mid` sampled while it ran.
fn sampled<T>(f: impl FnOnce() -> T) -> (T, (usize, usize)) {
    SAMPLED.with(|c| c.set((0, 0)));
    let out = f();
    (out, SAMPLED.with(Cell::get))
}

/// `snap_point`'s `edge_mid` before #28212, word for word: every body's edges, sampled.
fn edge_mid_before(st: &ModelState, at: Vec3) -> Option<Vec3> {
    let d = |e: &EdgeInfo| e.points.windows(2).map(|w| at.dist_to_segment(w[0], w[1])).fold(f64::MAX, f64::min);
    st.bodies.iter().filter_map(|b| b.body.edges((b.body.size() * 2e-3).max(1e-3)).ok()).flatten().min_by(|a, b| d(a).total_cmp(&d(b))).map(|e| e.mid)
}

/// A body's edges as `edge_mid` samples them.
fn edges_of(b: &Body) -> Option<Vec<EdgeInfo>> {
    b.edges((b.size() * 2e-3).max(1e-3)).ok()
}

/// The distance `edge_mid` measures from `at` to an edge.
fn distance(e: &EdgeInfo, at: Vec3) -> f64 {
    e.points.windows(2).map(|w| at.dist_to_segment(w[0], w[1])).fold(f64::MAX, f64::min)
}

/// The bodies and edges the scan before #28212 sampled: every body's.
fn every_edge(st: &ModelState) -> (usize, usize) {
    st.bodies.iter().filter_map(|b| edges_of(&b.body)).fold((0, 0), |(bodies, edges), e| (bodies + 1, edges + e.len()))
}

fn bits(p: Option<Vec3>) -> Option<[u64; 3]> {
    p.map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
}

/// `edge_mid` at `at`, checked bit for bit against the full scan, and the bodies and edges it
/// sampled. The scan runs after it, so a placed copy `edge_mid` leaves unmoved is read unmoved.
fn same_as_before(st: &ModelState, at: Vec3) -> (Option<Vec3>, (usize, usize)) {
    let (after, counts) = sampled(|| snap_point(st, "edge_mid", at));
    let before = edge_mid_before(st, at);
    assert_eq!(bits(after), bits(before), "edge_mid at {at:?}: {after:?}, the full scan {before:?}");
    (after, counts)
}

/// A fixed-seed xorshift: the same points on every run.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn within(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    fn point(&mut self, lo: f64, hi: f64) -> Vec3 {
        Vec3::new(self.within(lo, hi), self.within(lo, hi), self.within(lo, hi))
    }

    fn index(&mut self, len: usize) -> usize {
        ((self.unit() * len as f64) as usize).min(len.saturating_sub(1))
    }
}

/// The placement turning by `ax` about x, then by `az` about z, then moving by `t`, as a
/// column-major matrix.
fn placement(ax: f64, az: f64, t: [f64; 3]) -> [[f64; 4]; 4] {
    let (sa, ca) = ax.sin_cos();
    let (sz, cz) = az.sin_cos();
    let rz = |v: [f64; 3]| [cz * v[0] - sz * v[1], sz * v[0] + cz * v[1], v[2]];
    let [x, y, z] = [rz([1.0, 0.0, 0.0]), rz([0.0, ca, sa]), rz([0.0, -sa, ca])];
    [[x[0], x[1], x[2], 0.0], [y[0], y[1], y[2], 0.0], [z[0], z[1], z[2], 0.0], [t[0], t[1], t[2], 1.0]]
}

/// `body` placed by `m`: lazily, not moved yet, where the kernel can move its record.
fn placed(body: &Body, m: [[f64; 4]; 4]) -> Body {
    solidcraft_kernel::transform_matrix(body, m).unwrap()
}

fn state(bodies: Vec<Body>) -> ModelState {
    let mut st = ModelState::default();
    st.bodies.extend(bodies.into_iter().enumerate().map(|(i, b)| ModelBody::new(format!("Body{i}"), b, 0)));
    st
}

fn block(lo: [f64; 3], hi: [f64; 3]) -> Body {
    solidcraft_kernel::box_solid(Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2])).unwrap()
}

/// A box, a tilted cylinder, a sphere and a torus apart from each other, then each of them placed
/// again lazily by a turn and a move.
fn parts() -> Vec<Body> {
    let own = [
        block([0.0, 0.0, 0.0], [10.0, 6.0, 4.0]),
        solidcraft_kernel::cylinder(Vec3::new(25.0, 3.0, 0.0), Vec3::new(0.3, -0.4, 1.0), 3.0, 8.0).unwrap(),
        solidcraft_kernel::sphere(Vec3::new(-12.0, 4.0, 2.0), 3.5).unwrap(),
        solidcraft_kernel::torus(Vec3::new(5.0, -15.0, 1.0), 4.0, 1.0).unwrap(),
    ];
    let copies: Vec<Body> = own
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let i = i as f64;
            placed(b, placement(0.4 + 0.3 * i, 1.1 - 0.2 * i, [40.0 * i - 30.0, 35.0, -20.0]))
        })
        .collect();
    own.into_iter().chain(copies).collect()
}

/// `count` copies of a 10 x 6 x 4 box, each placed lazily by its own turn, 30 apart on a grid
/// of ten columns; the corner at the origin of copy `i` goes to [`grid_corner`]`(i)`.
fn grid(count: usize) -> Vec<Body> {
    let part = block([0.0, 0.0, 0.0], [10.0, 6.0, 4.0]);
    let copies: Vec<Body> = (0..count).map(|i| placed(&part, placement(0.1 * i as f64, 0.05 * i as f64, grid_corner(i)))).collect();
    assert!(copies.iter().all(Body::has_pending_lazy_record), "a box placed rigidly is placed lazily");
    copies
}

fn grid_corner(i: usize) -> [f64; 3] {
    [30.0 * (i % 10) as f64, 30.0 * (i / 10) as f64, 0.0]
}

/// An assembly: a part of a plate and a pin, and `copies` more of it 40 apart.
fn assembly(copies: usize) -> Session {
    let mut commands = vec![
        json!({"command": "component.create", "params": {"name": "Part"}}),
        json!({"command": "solid.box", "params": {"length": 20, "width": 12, "height": 6, "corner": [0, 0, 0], "body_name": "Plate", "name": "Shape A"}}),
        json!({"command": "solid.cylinder", "params": {"radius": 3, "height": 10, "base": [10, 6, 6], "axis": "Z", "body_name": "Pin", "name": "Shape B"}}),
        json!({"command": "component.activate", "params": {"component": "root"}}),
    ];
    for i in 1..=copies {
        commands.push(json!({"command": "occurrence.copy", "params": {"component": "Part", "translate": [40 * (i % 6), 40 * (i / 6), 0]}}));
    }
    let mut s = Session::default();
    if let Err(e) = s.run_script(&json!({"commands": commands})) {
        panic!("assembly: {e}");
    }
    s
}

/// Every point the edges of `st` are sampled at.
fn sampled_points(st: &ModelState) -> Vec<Vec3> {
    st.bodies.iter().filter_map(|b| edges_of(&b.body)).flatten().flat_map(|e| e.points).collect()
}

/// A point within `reach` of a random one of `points`.
fn near(points: &[Vec3], rng: &mut Rng, reach: f64) -> Vec3 {
    let p = points.get(rng.index(points.len())).copied().unwrap();
    p + rng.point(-reach, reach)
}

#[test]
fn every_sampled_point_lies_in_its_edge_box_and_beyond_its_floor() {
    let mut rng = Rng(0x2821_2001);
    let bodies = parts();
    // A box's edges are lines, so it has a box; so has its placed copy, read without moving it.
    assert!(bodies[0].edge_point_bounds().is_some());
    assert!(bodies[4].has_pending_lazy_record(), "a box placed rigidly is placed lazily");
    assert!(bodies[4].edge_point_bounds().is_some());
    assert!(bodies[4].has_pending_lazy_record(), "the edge boxes of a placed copy move no record");
    let mut boxed = 0;
    for b in &bodies {
        let pending = b.has_pending_lazy_record();
        let Some([moved, own]) = b.edge_point_bounds() else { continue };
        if own.is_empty() {
            assert!(edges_of(b).unwrap_or_default().is_empty(), "an empty box for a body with edges");
            continue;
        }
        if !pending {
            assert_eq!(moved, own, "one box but for a copy not moved yet");
        }
        let ats: Vec<Vec3> = (0..48).map(|_| rng.point(-70.0, 70.0)).collect();
        let floors: Vec<f64> = ats.iter().map(|at| edge_floor(b, *at).unwrap()).collect();
        assert_eq!(b.has_pending_lazy_record(), pending, "a floor moves no record");
        let Some(edges) = edges_of(b) else { continue };
        boxed += 1;
        let scale = [moved.min, moved.max, own.min, own.max].iter().fold(1.0_f64, |m, v| m.max(v.x.abs()).max(v.y.abs()).max(v.z.abs()));
        let held = |bounds: solidcraft_geom::Aabb3, p: Vec3| bounds.inflated(1e-9 * scale).contains(p);
        // The move succeeds here: every point lies in the moved box.
        for p in edges.iter().flat_map(|e| &e.points) {
            assert!(held(moved, *p), "{p:?} outside {moved:?} (placed and not moved: {pending})");
        }
        for (at, floor) in ats.iter().zip(&floors) {
            for e in &edges {
                assert!(*floor <= distance(e, *at), "an edge nearer {at:?} than its floor {floor}");
            }
        }
        // Moved now: the moved record's own box, given twice, holds them too.
        let [again, same] = b.edge_point_bounds().unwrap();
        assert_eq!(again, same);
        assert!(edges.iter().flat_map(|e| &e.points).all(|p| held(again, *p)));
    }
    assert!(boxed >= 2, "{boxed} bodies with edge boxes");
}

#[test]
fn edge_mid_snaps_where_the_full_scan_did() {
    let mut rng = Rng(0x2821_2002);
    let probe = state(parts());
    let points = sampled_points(&probe);
    for round in 0..8 {
        // Built again each round, so the placed copies start unmoved.
        let st = state(parts());
        for k in 0..40 {
            let at = match k % 4 {
                0 => rng.point(-80.0, 80.0),
                1 => near(&points, &mut rng, 1e-6),
                2 => near(&points, &mut rng, 0.5),
                _ => near(&points, &mut rng, 6.0),
            };
            let (snapped, _) = same_as_before(&st, at);
            assert!(snapped.is_some(), "round {round}: no edge near {at:?}");
        }
    }
    // Edge points themselves, every one of a few edges, and the bodies' own midpoints.
    let st = state(parts());
    for b in &probe.bodies {
        let edges = edges_of(&b.body).unwrap_or_default();
        for e in edges.iter().take(3) {
            for p in e.points.iter().chain([&e.mid]) {
                same_as_before(&st, *p);
            }
        }
    }
}

#[test]
fn edge_mid_ties_go_to_the_first_body_read_or_not() {
    // The second box reaches far down, so its floor is below the first's (the margin grows with
    // the coordinates) and it is read first; both have an edge exactly 1 from the point, and the
    // first box's, listed first, is the one kept.
    let first = block([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]);
    let second = block([0.0, 0.0, -100.0], [1.0, 1.0, 0.0]);
    let at = Vec3::new(0.5, -1.0, 0.0);
    let nearest = |b: &Body| edges_of(b).unwrap().iter().map(|e| distance(e, at)).fold(f64::MAX, f64::min);
    assert_eq!(nearest(&first).to_bits(), 1.0_f64.to_bits());
    assert_eq!(nearest(&second).to_bits(), 1.0_f64.to_bits());
    assert!(edge_floor(&second, at).unwrap() < edge_floor(&first, at).unwrap());
    let st = state(vec![first, second]);
    let (snapped, counts) = same_as_before(&st, at);
    let mid = snapped.unwrap();
    assert!(mid.dist(Vec3::new(1.0, 0.0, 0.0)) < 1e-9, "{mid:?}: the first box's edge");
    assert_eq!(counts.0, 2);
    // The same body twice: the first copy's edge.
    let twice = state(vec![block([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]), block([0.0, 0.0, 0.0], [2.0, 1.0, 1.0])]);
    same_as_before(&twice, at);
}

#[test]
fn edge_mid_at_a_floor_just_past_or_short_of_the_nearest_edge() {
    // The first box's nearest edge is 1 from the point; the second's top edge is `1 + g` from it,
    // and so is its box, less the margin. Around the margin (`1e-6` of the coordinates, about 3
    // here) and at a tie it is read or left out; the snap is the full scan's either way.
    let at = Vec3::new(0.5, -1.0, 0.0);
    let mut gaps = vec![0.0, 1e-15, -1e-15, 1e-12, -1e-12, f64::EPSILON, -f64::EPSILON];
    gaps.extend((-40..=40).map(|k| f64::from(k) * 2.5e-7));
    let mut left_out = 0;
    for g in gaps {
        let below = block([0.0, -3.0 - g, 0.0], [1.0, -2.0 - g, 1.0]);
        let st = state(vec![block([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]), below]);
        let (_, counts) = same_as_before(&st, at);
        left_out += usize::from(counts.0 == 1);
        let swapped = state(vec![block([0.0, -3.0 - g, 0.0], [1.0, -2.0 - g, 1.0]), block([0.0, 0.0, 0.0], [2.0, 1.0, 1.0])]);
        same_as_before(&swapped, at);
    }
    assert!(left_out > 0, "a box past the margin is left out");
}

#[test]
fn points_not_finite_or_huge_read_every_body() {
    let st = state(parts());
    let all = every_edge(&state(parts()));
    let n = f64::NAN;
    let i = f64::INFINITY;
    for at in [
        Vec3::new(n, n, n),
        Vec3::new(n, 0.0, 0.0),
        Vec3::new(0.0, i, 0.0),
        Vec3::new(0.0, 0.0, -i),
        Vec3::new(i, -i, n),
        Vec3::new(1e300, 0.0, 0.0),
        Vec3::new(0.0, -1e300, 2.0),
        Vec3::new(2e100, 1.0, 1.0),
        Vec3::new(f64::MAX, f64::MIN, 0.0),
    ] {
        let (_, counts) = same_as_before(&st, at);
        assert_eq!(counts, all, "every body read at {at:?}");
    }
    // Large but finite, and signed zeros: floors still apply.
    for at in [Vec3::new(1e100, 0.0, 0.0), Vec3::new(-1e50, 3.0, 2.0), Vec3::new(-0.0, -0.0, -0.0), Vec3::new(1e-300, -1e-300, 5e-324)] {
        same_as_before(&st, at);
    }
}

#[test]
fn edge_mid_with_no_body_or_one() {
    let at = Vec3::new(1.0, 2.0, 3.0);
    let (snapped, counts) = same_as_before(&ModelState::default(), at);
    assert_eq!((snapped, counts), (None, (0, 0)));
    let (snapped, counts) = same_as_before(&state(vec![block([0.0, 0.0, 0.0], [10.0, 6.0, 4.0])]), at);
    assert!(snapped.is_some());
    assert_eq!(counts, (1, 12));
}

#[test]
fn far_placed_copies_are_neither_sampled_nor_moved() {
    let st = state(grid(60));
    // Beside the corner of copy 23, inside no other copy's reach (30 apart, each within 12 of its
    // corner).
    let [x, y, z] = grid_corner(23);
    let at = Vec3::new(x + 0.3, y + 0.2, z + 0.1);
    let (snapped, counts) = sampled(|| snap_point(&st, "edge_mid", at));
    assert!(counts.0 <= 3, "{counts:?}: only the copies within reach are sampled");
    let pending = st.bodies.iter().filter(|b| b.body.has_pending_lazy_record()).count();
    assert!(pending >= 57, "{pending} copies left unmoved");
    assert!(!st.bodies[23].body.has_pending_lazy_record(), "the copy by the point is sampled");
    // The full scan moves every copy; the snap is the same before and after.
    assert_eq!(bits(snapped), bits(edge_mid_before(&st, at)));
    assert!(st.bodies.iter().all(|b| !b.body.has_pending_lazy_record()));
    same_as_before(&st, at);
}

#[test]
fn edge_mid_samples_a_tenth_of_the_bodies_or_fewer() {
    let st = state(grid(200));
    let mut rng = Rng(0x2821_2003);
    let (mut after, mut before) = (0, 0);
    for k in 0..20_usize {
        // Not copy 0: every copy not moved yet may stay where the part is, by copy 0.
        let [x, y, z] = grid_corner(1 + rng.index(199));
        let at = Vec3::new(x + rng.within(-1.0, 1.0), y + rng.within(-1.0, 1.0), z + rng.within(-1.0, 1.0));
        let (_, counts) = sampled(|| snap_point(&st, "edge_mid", at));
        after += counts.0;
        before += 200;
        if k.is_multiple_of(5) {
            same_as_before(&st, at);
        }
    }
    assert!(after * 10 <= before, "{after} bodies sampled against {before}");
}

#[test]
fn edge_mid_in_an_assembly_snaps_where_the_full_scan_did() {
    let s = assembly(11);
    let mut rng = Rng(0x2821_2004);
    let world = s.world_state().unwrap();
    assert!(world.bodies.len() >= 12, "{} bodies", world.bodies.len());
    let points = sampled_points(&s.world_state().unwrap());
    for k in 0..60_usize {
        let at = if k.is_multiple_of(2) { rng.point(-20.0, 260.0) } else { near(&points, &mut rng, 2.0) };
        let (snapped, counts) = same_as_before(&world, at);
        assert!(snapped.is_some());
        assert!(counts.0 <= world.bodies.len());
    }
}

#[test]
#[ignore = "bench: prints the bodies and edges edge_mid samples, before and after #28212"]
fn bench_edge_mid_sampled_bodies() {
    let mut rows = Vec::new();
    let mut row = |name: &str, st: &ModelState, at: Vec3| {
        let (_, after) = sampled(|| snap_point(st, "edge_mid", at));
        let before = every_edge(st);
        same_as_before(st, at);
        rows.push(format!(
            "| {name} | {} bodies, {} edges | {} bodies, {} edges | {:.1}x |",
            before.0,
            before.1,
            after.0,
            after.1,
            before.1 as f64 / after.1.max(1) as f64
        ));
    };
    let [x, y, z] = grid_corner(57);
    row("200 placed boxes, a point by one", &state(grid(200)), Vec3::new(x + 0.3, y + 0.2, z + 0.1));
    row("200 placed boxes, a point amid four", &state(grid(200)), Vec3::new(x + 15.0, y + 15.0, z + 2.0));
    let s = assembly(23);
    let world = s.world_state().unwrap();
    row("Assembly, 24 plates with a pin, a point by one plate", &world, Vec3::new(80.5, 40.5, 6.5));
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for r in &rows {
        println!("{r}");
    }
}
