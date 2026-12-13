//! #28134: `body_with_face_at` reads the triangles of the bodies whose mesh box is within pick
//! reach of the point only. The body it finds is the one the full scan found, at every point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::{body_with_face_at, out_of_pick_reach};
use crate::Session;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::appearance::{nearest_face, pick_tolerance};
use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use std::cell::Cell;

thread_local! {
    /// The bodies `body_with_face_at` read the triangles of on this thread, and those triangles.
    static SCANNED: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Counts one body whose triangles `body_with_face_at` reads.
pub(super) fn count_scan(b: &ModelBody) {
    let triangles = b.mesh().triangles.len();
    SCANNED.with(|c| {
        let (bodies, total) = c.get();
        c.set((bodies + 1, total + triangles));
    });
}

/// `f`'s result, and the bodies and triangles `body_with_face_at` read while it ran.
fn scanned<T>(f: impl FnOnce() -> T) -> (T, (usize, usize)) {
    SCANNED.with(|c| c.set((0, 0)));
    let out = f();
    (out, SCANNED.with(Cell::get))
}

/// `body_with_face_at` before #28134, word for word: it reads every kept body's triangles.
fn body_with_face_at_before(st: &ModelState, p: Vec3, keep: impl Fn(&ModelBody) -> bool) -> Option<&ModelBody> {
    st.bodies
        .iter()
        .filter(|b| !b.body.is_mesh() && keep(b))
        .filter_map(|b| {
            let (d, _) = nearest_face(b, p)?;
            (d <= pick_tolerance(b)).then_some((d, b))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, b)| b)
}

/// The bodies and triangles `body_with_face_at_before` reads.
fn scanned_before(st: &ModelState, keep: impl Fn(&ModelBody) -> bool) -> (usize, usize) {
    st.bodies.iter().filter(|b| !b.body.is_mesh() && keep(b)).fold((0, 0), |(n, t), b| (n + 1, t + b.mesh().triangles.len()))
}

/// `appearance::closest_on_triangle` (private to the document crate), word for word: the point
/// `nearest_face` measures each triangle to.
fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let den = va + vb + vc;
    if den.abs() < 1e-300 {
        return a;
    }
    a + ab * (vb / den) + ac * (vc / den)
}

/// A fixed-seed xorshift: the same numbers on every run.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    fn index(&mut self, n: usize) -> usize {
        ((self.unit() * n as f64) as usize).min(n.saturating_sub(1))
    }
    fn vec(&mut self, size: f64) -> Vec3 {
        Vec3::new(self.range(-size, size), self.range(-size, size), self.range(-size, size))
    }
    /// A vector of size `10^e`, `e` taken in `lo..hi`.
    fn scaled(&mut self, lo: f64, hi: f64) -> Vec3 {
        let size = 10f64.det_powf(self.range(lo, hi));
        self.vec(size)
    }
}

fn run(s: &mut Session, command: &str, params: Value) {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
}

/// A ring of `posts` cylinders 3 mm in radius and 10 mm tall at `radius` about Z (the first is
/// `Post`, the others its pattern's placed copies), a 10 mm `Block` at the origin with a `Twin`
/// in the very same place (a tie), a `Touch` box against its +X face, and a 1 mm `Far` cube.
fn model(posts: u32, radius: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [radius, 0, 0], "axis": "Z", "body_name": "Post"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Post"], "axis": "Z", "count": posts}));
    let cube = |size: f64, corner: [f64; 3], name: &str| {
        let mut params = json!({"length": size, "width": size, "height": size, "corner": corner});
        params["operation"] = json!("new");
        params["body_name"] = json!(name);
        params
    };
    run(&mut s, "solid.box", cube(10.0, [-5.0, -5.0, 0.0], "Block"));
    run(&mut s, "solid.box", cube(10.0, [-5.0, -5.0, 0.0], "Twin"));
    run(&mut s, "solid.box", cube(10.0, [5.0, -5.0, 0.0], "Touch"));
    run(&mut s, "solid.box", cube(1.0, [200.0, 200.0, 200.0], "Far"));
    s
}

fn body<'a>(st: &'a ModelState, name: &str) -> &'a ModelBody {
    st.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body `{name}`"))
}

/// The same body, or none for both.
fn same(before: Option<&ModelBody>, after: Option<&ModelBody>) -> bool {
    match (before, after) {
        (None, None) => true,
        (Some(x), Some(y)) => std::ptr::eq(x, y),
        _ => false,
    }
}

/// What the pick takes from the bodies: all, the posts only, all but the block.
fn keeps() -> [fn(&ModelBody) -> bool; 3] {
    [|_: &ModelBody| true, |b: &ModelBody| b.name.starts_with("Post"), |b: &ModelBody| b.name != "Block"]
}

/// Picks the old scan and the new one alike at `points`; how many picked a body.
fn assert_same_picks(st: &ModelState, points: &[Vec3]) -> usize {
    let mut found = 0;
    for p in points {
        for keep in keeps() {
            let before = body_with_face_at_before(st, *p, keep);
            let after = body_with_face_at(st, *p, keep);
            let name = |b: Option<&ModelBody>| b.map(|b| b.name.clone());
            assert!(same(before, after), "at {p:?}: {:?} before, {:?} after", name(before), name(after));
            found += usize::from(before.is_some());
        }
    }
    found
}

#[test]
fn the_same_body_is_picked_at_random_points_and_beside_every_body() {
    let s = model(8, 40.0);
    let st = s.model.state();
    assert!(st.bodies.len() >= 12, "{} bodies", st.bodies.len());
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut points: Vec<Vec3> = (0..400).map(|_| Vec3::new(rng.range(-60.0, 60.0), rng.range(-60.0, 60.0), rng.range(-10.0, 25.0))).collect();
    // Beside the meshes: a corner of a random body's mesh moved by up to twice its tolerance.
    for _ in 0..800 {
        let b = &st.bodies[rng.index(st.bodies.len())];
        let mesh = b.mesh();
        let corner = mesh.positions[rng.index(mesh.positions.len())];
        points.push(corner + rng.vec(2.0 * pick_tolerance(b)));
    }
    let found = assert_same_picks(&st, &points);
    assert!(found > 500, "only {found} picks found a body");
}

#[test]
fn points_that_are_not_finite_huge_or_at_the_tolerance_pick_as_before() {
    let s = model(8, 40.0);
    let st = s.model.state();
    let (block, far) = (body(&st, "Block"), body(&st, "Far"));
    let (tol, far_tol) = (pick_tolerance(block), pick_tolerance(far));
    let mut points = vec![
        Vec3::new(f64::NAN, 0.0, 5.0),
        Vec3::new(0.0, f64::NAN, 5.0),
        Vec3::new(f64::INFINITY, 0.0, 5.0),
        Vec3::new(f64::NEG_INFINITY, 0.0, 5.0),
        Vec3::new(-5.0, 0.0, f64::INFINITY),
        Vec3::new(1e300, 0.0, 5.0),
        Vec3::new(-1e300, -1e300, -1e300),
        Vec3::new(f64::MAX, f64::MAX, f64::MAX),
        Vec3::new(1e61, 0.0, 5.0),
        Vec3::new(f64::MIN_POSITIVE, 0.0, 5.0),
        Vec3::ZERO,
        // Inside the block and its twin, on their face, on the face the touching box shares.
        Vec3::new(0.0, 0.0, 5.0),
        Vec3::new(-5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 5.0, 10.0),
    ];
    // At the tolerance from the block's -X face and the far cube's -X face, a few units in the
    // last place either side, and where the margin of the box test ends.
    for (face, tol, y, z) in [(-5.0, tol, 0.0, 5.0), (200.0, far_tol, 200.5, 200.5)] {
        for gap in [tol, tol * (1.0 + 1e-12), tol * (1.0 - 1e-12), tol * (1.0 + 1e-9), tol * (1.0 + 1e-8), tol + 1e-7, 2.0 * tol] {
            let mut x: f64 = face - gap;
            for _ in 0..4 {
                points.extend([x, x.next_up(), x.next_down()].map(|x| Vec3::new(x, y, z)));
                x = x.next_down();
            }
        }
    }
    let found = assert_same_picks(&st, &points);
    assert!(found >= 10, "only {found} picks found a body");
}

#[test]
fn a_pick_reads_the_triangles_of_the_bodies_in_reach_only() {
    let s = model(8, 40.0);
    let st = s.model.state();
    let all = |_: &ModelBody| true;
    let before = scanned_before(&st, all);
    // On the side of the first post, far from every other body.
    let (picked, after) = scanned(|| body_with_face_at(&st, Vec3::new(43.0, 0.0, 5.0), all).map(|b| b.name.clone()));
    assert_eq!(picked.as_deref(), Some("Post"));
    assert_eq!(after.0, 1, "{after:?} read, {before:?} before");
    assert!(after.1 * 4 < before.1, "{after:?} read, {before:?} before");
    // In empty space, no body's triangles at all.
    let (none, empty) = scanned(|| body_with_face_at(&st, Vec3::new(0.0, 25.0, 50.0), all).is_none());
    assert!(none);
    assert_eq!(empty, (0, 0), "{before:?} before");
}

#[test]
fn a_box_is_out_of_reach_only_for_finite_moderate_values() {
    let unit = Aabb3 { min: Vec3::ZERO, max: Vec3::new(1.0, 1.0, 1.0) };
    let at = |x: f64| Vec3::new(x, 0.5, 0.5);
    assert!(out_of_pick_reach(&unit, at(3.0), 1.0));
    assert!(out_of_pick_reach(&unit, at(-2.0), 1.0));
    // At the tolerance, within the margin and inside: the triangles decide.
    assert!(!out_of_pick_reach(&unit, at(2.0), 1.0));
    assert!(!out_of_pick_reach(&unit, at(2.0 + 1e-12), 1.0));
    assert!(!out_of_pick_reach(&unit, at(0.5), 1.0));
    for p in [at(f64::NAN), at(f64::INFINITY), at(f64::NEG_INFINITY), at(1e61), Vec3::new(0.5, f64::NAN, 1e9)] {
        assert!(!out_of_pick_reach(&unit, p, 1.0), "{p:?}");
    }
    for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(!out_of_pick_reach(&unit, at(1e9), tol), "{tol}");
    }
    let huge = Aabb3 { min: Vec3::ZERO, max: Vec3::new(1e61, 1.0, 1.0) };
    let nan = Aabb3 { min: Vec3::new(f64::NAN, 0.0, 0.0), max: Vec3::new(1.0, 1.0, 1.0) };
    for bounds in [Aabb3::EMPTY, huge, nan] {
        assert!(!out_of_pick_reach(&bounds, Vec3::new(0.5, 1e9, 0.5), 1.0), "{bounds:?}");
    }
}

/// The largest gap from `p` to `bounds` along an axis (negative inside).
fn gap(bounds: &Aabb3, p: Vec3) -> f64 {
    let along = |lo: f64, hi: f64, x: f64| (lo - x).max(x - hi);
    along(bounds.min.x, bounds.max.x, p.x).max(along(bounds.min.y, bounds.max.y, p.y)).max(along(bounds.min.z, bounds.max.z, p.z))
}

/// Tolerances about the gap from `p` to `bounds`, where the box test changes its mind.
fn tolerances(rng: &mut Rng, gap: f64) -> [f64; 7] {
    let g = gap.abs();
    [0.0, g * 0.5, g * (1.0 - 1e-12), g, g * (1.0 + 1e-12), g * rng.range(0.0, 1.5), g * rng.range(0.99, 1.0)]
}

#[test]
fn no_nearest_point_of_a_triangle_lies_in_reach_of_a_point_said_out_of_reach() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut skipped = 0;
    for i in 0..200_000_usize {
        let offset = [0.0, 1e3, 1e6, 1e9][i % 4];
        let a = Vec3::new(offset, -offset, offset) + rng.vec(10.0);
        let d = rng.scaled(-3.0, 2.0);
        let tiny = |rng: &mut Rng| rng.scaled(-18.0, -6.0);
        let (b, c) = match (i / 4) % 4 {
            // Any triangle.
            0 => (a + d, a + rng.vec(d.len())),
            // A sliver: the third corner on or by the line of the first two.
            1 => (a + d, a + d * rng.range(-1.0, 2.0) + tiny(&mut rng)),
            // Corners nearly one point.
            2 => (a + tiny(&mut rng), a + tiny(&mut rng)),
            // Flat in one coordinate, as on the face of a box.
            _ => (Vec3::new(a.x + d.x, a.y + d.y, a.z), Vec3::new(a.x - d.y, a.y + d.x * rng.unit(), a.z)),
        };
        let bounds: Aabb3 = [a, b, c].into_iter().collect();
        let far = 10f64.det_powf(rng.range(-3.0, 1.0));
        let p = bounds.center() + rng.vec((bounds.diagonal() + 1e-9) * far);
        let q = closest_on_triangle(p, a, b, c);
        // The point lies in the corners' box, up to rounding: what `out_of_pick_reach` rests on.
        let scale = [a, b, c].iter().fold(0.0_f64, |m, v| m.max(v.x.abs()).max(v.y.abs()).max(v.z.abs()));
        // (NaN where two corners are one point: 0 / 0 on their edge.)
        assert!(!q.is_finite() || bounds.inflated(1e-13 * scale + 1e-300).contains(q), "{a:?} {b:?} {c:?} at {p:?}: {q:?}");
        for tol in tolerances(&mut rng, gap(&bounds, p)) {
            if out_of_pick_reach(&bounds, p, tol) {
                skipped += 1;
                assert!(!(q.dist(p) <= tol), "{a:?} {b:?} {c:?} at {p:?}: {q:?} within {tol}");
            }
        }
    }
    assert!(skipped > 100_000, "only {skipped} skipped");
}

#[test]
fn a_triangle_with_a_corner_that_is_not_finite_never_comes_in_reach() {
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    let mut skipped = 0;
    for i in 0..36_000_usize {
        let mut corners = [rng.vec(10.0), rng.vec(10.0), rng.vec(10.0)];
        let bad = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e300][i % 4];
        let corner = &mut corners[(i / 4) % 3];
        match (i / 12) % 3 {
            0 => corner.x = bad,
            1 => corner.y = bad,
            _ => corner.z = bad,
        }
        let [a, b, c] = corners;
        // The box of the finite corners, as the box of a mesh skips the others.
        let bounds: Aabb3 = corners.into_iter().collect();
        let p = rng.vec(30.0);
        let q = closest_on_triangle(p, a, b, c);
        for tol in [0.0, 0.5, 5.0, 50.0] {
            if out_of_pick_reach(&bounds, p, tol) {
                skipped += 1;
                assert!(!(q.dist(p) <= tol), "{a:?} {b:?} {c:?} at {p:?}: {q:?} within {tol}");
            }
        }
    }
    assert!(skipped > 10_000, "only {skipped} skipped");
}

/// Why the nearest point inside a triangle lies in its corners' box, on every six numbers in
/// -3..=3: where the six region tests of `closest_on_triangle` all fail, no weight is negative.
#[test]
fn the_interior_weights_are_never_negative() {
    let mut inside = 0;
    for n in 0..7_i64.pow(6) {
        let d: [i64; 6] = std::array::from_fn(|k| (n / 7_i64.pow(k as u32)) % 7 - 3);
        let [d1, d2, d3, d4, d5, d6] = d;
        let (va, vb, vc) = (d3 * d6 - d5 * d4, d5 * d2 - d1 * d6, d1 * d4 - d3 * d2);
        let region = (d1 <= 0 && d2 <= 0)
            || (d3 >= 0 && d4 <= d3)
            || (vc <= 0 && d1 >= 0 && d3 <= 0)
            || (d6 >= 0 && d5 <= d6)
            || (vb <= 0 && d2 >= 0 && d6 <= 0)
            || (va <= 0 && d4 - d3 >= 0 && d5 - d6 >= 0);
        if !region {
            inside += 1;
            assert!(va >= 0 && vb >= 0 && vc >= 0, "{d:?}: {va} {vb} {vc}");
        }
    }
    assert!(inside > 1000, "{inside}");
}

/// Triangles read by picks on a ring of 64 posts beside a block, before and after #28134.
/// `cargo test -p solidcraft-engine --lib cmd::features::body_face_at_tests -- --ignored --nocapture`
#[test]
#[ignore = "bench: prints the triangles read"]
fn bench_triangles_read_by_a_pick() {
    let s = model(64, 150.0);
    let st = s.model.state();
    let all = |_: &ModelBody| true;
    let mut rng = Rng(0x5DEE_CE66_D1CE_4E5B);
    let ring: Vec<Vec3> = (0..500)
        .map(|_| {
            let (angle, r) = (rng.range(0.0, std::f64::consts::TAU), rng.range(140.0, 160.0));
            Vec3::new(r * angle.det_cos(), r * angle.det_sin(), rng.range(-2.0, 12.0))
        })
        .collect();
    let scenarios: [(&str, Vec<Vec3>); 4] = [
        ("pick on a post's side", vec![Vec3::new(153.0, 0.0, 5.0)]),
        ("pick on the block's top", vec![Vec3::new(0.0, 0.0, 10.0)]),
        ("pick in empty space", vec![Vec3::new(0.0, 60.0, 50.0)]),
        ("500 picks about the ring", ring),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, points) in scenarios {
        let (mut before, mut after) = (0, 0);
        for p in &points {
            let (picked, read) = scanned(|| body_with_face_at(&st, *p, all));
            assert!(same(body_with_face_at_before(&st, *p, all), picked), "at {p:?}");
            before += scanned_before(&st, all).1;
            after += read.1;
        }
        let speedup = if after == 0 { "every body skipped".to_string() } else { format!("{:.1}x", before as f64 / after as f64) };
        println!("| {name} | {before} | {after} | {speedup} |");
    }
}
