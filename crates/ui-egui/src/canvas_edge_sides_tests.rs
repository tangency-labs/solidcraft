//! `edge_sides` looks at each triangle once for all the faces of an edge, and `blend_grow_dir`
//! asks for those faces once (#28115). The code from before is kept here as the reference:
//! every answer must match it bit for bit, ties, NaN and infinities included.

use super::*;
use crate::scenario::Harness;
use serde_json::json;
use std::cell::Cell;
use std::thread::LocalKey;

thread_local! {
    static OLD_TRIANGLES: Cell<usize> = const { Cell::new(0) };
    static OLD_DISTANCES: Cell<usize> = const { Cell::new(0) };
}

/// `edge_sides` before #28115: a scan of every triangle for each face of the edge, with a
/// triangle's distance worked out again at each comparison. Counted as the new one is.
fn old_edge_sides(m: &Mesh, index: usize, p: Vec3) -> Option<Vec<(Vec3, Vec3)>> {
    let key = |a: &[Vec3; 3]| {
        OLD_DISTANCES.with(|n| n.set(n.get() + 1));
        ((a[0] + a[1] + a[2]) / 3.0).dist(p)
    };
    let faces = m.edge_faces.get(index)?;
    faces
        .iter()
        .map(|f| {
            m.triangles
                .iter()
                .zip(&m.tri_face)
                .inspect(|_| OLD_TRIANGLES.with(|n| n.set(n.get() + 1)))
                .filter(|(_, tf)| *tf == f)
                .filter_map(|(t, _)| m.tri(t))
                .min_by(|a, b| key(a).total_cmp(&key(b)))
                .and_then(|[a, b, c]| Some(((b - a).cross(c - a).normalized()?, (a + b + c) / 3.0)))
        })
        .collect()
}

fn old_edge_bisector(m: &Mesh, index: usize, p: Vec3) -> Option<Vec3> {
    old_edge_sides(m, index, p)?.iter().fold(Vec3::ZERO, |sum, (n, _)| sum + *n).normalized()
}

fn old_edge_concave(m: &Mesh, index: usize, p: Vec3) -> Option<bool> {
    let sides = old_edge_sides(m, index, p)?;
    let [(n1, c1), (n2, c2)] = sides.as_slice() else { return None };
    let s = (*c1 - p).dot(*n2) + (*c2 - p).dot(*n1);
    Some(s > 0.0)
}

fn old_blend_grow_dir(m: &Mesh, index: usize, p: Vec3) -> Option<Vec3> {
    let n = old_edge_bisector(m, index, p)?;
    Some(if old_edge_concave(m, index, p).unwrap_or(false) { n } else { -n })
}

/// A counter's value, set back to zero.
fn take(counter: &'static LocalKey<Cell<usize>>) -> usize {
    counter.with(|n| n.replace(0))
}

/// Triangles looked at and distances worked out since the last call: (old, new).
fn counts() -> ((usize, usize), (usize, usize)) {
    ((take(&OLD_TRIANGLES), take(&OLD_DISTANCES)), (take(&EDGE_SIDE_TRIANGLES), take(&EDGE_SIDE_DISTANCES)))
}

fn bits(v: Vec3) -> [u64; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

fn sides_bits(sides: Option<Vec<(Vec3, Vec3)>>) -> Option<Vec<[[u64; 3]; 2]>> {
    sides.map(|s| s.into_iter().map(|(n, c)| [bits(n), bits(c)]).collect())
}

/// Every answer built on the faces at edge `index` near `p` matches the old code's bits: the
/// sides themselves (what `edge_face_dirs` and the chamfer arrows read), the bisector the
/// anchor arrow uses, the concave test and the fillet's grow direction.
fn assert_same(m: &Mesh, index: usize, p: Vec3) {
    let new = edge_sides(m, index, p);
    assert_eq!(sides_bits(new.clone()), sides_bits(old_edge_sides(m, index, p)), "edge_sides, edge {index} at {p:?}");
    assert_eq!(new.as_deref().and_then(edge_bisector).map(bits), old_edge_bisector(m, index, p).map(bits), "edge_bisector, edge {index} at {p:?}");
    assert_eq!(new.and_then(|s| edge_concave(&s, p)), old_edge_concave(m, index, p), "edge_concave, edge {index} at {p:?}");
    assert_eq!(blend_grow_dir(m, index, p).map(bits), old_blend_grow_dir(m, index, p).map(bits), "blend_grow_dir, edge {index} at {p:?}");
}

/// SplitMix64, for fixed-seed inputs without a dependency.
struct Rng(u64);

impl Rng {
    fn step(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.step() % n
    }

    /// A coordinate on a coarse grid, so that centroids tie often, now and then not finite,
    /// huge or a negative zero.
    fn coord(&mut self) -> f64 {
        match self.below(40) {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => f64::NEG_INFINITY,
            3 => 1e300,
            4 => -0.0,
            k => (k % 7) as f64 - 3.0,
        }
    }

    fn point(&mut self) -> Vec3 {
        Vec3::new(self.coord(), self.coord(), self.coord())
    }
}

/// A small mesh with everything the scan must get through: corners out of range, degenerate
/// triangles, more or fewer face labels than triangles, faces without triangles, and edges with
/// no face, a repeated face or three faces.
fn random_mesh(rng: &mut Rng) -> Mesh {
    let corners = 1 + rng.below(10);
    let positions = (0..corners).map(|_| rng.point()).collect();
    let faces = 1 + rng.below(4);
    let count = rng.below(40) as usize;
    let triangles = (0..count).map(|_| [0; 3].map(|_: u32| rng.below(corners + 1) as u32)).collect();
    let labels = match rng.below(4) {
        0 => count.saturating_sub(3),
        1 => count + 2,
        _ => count,
    };
    let tri_face = (0..labels).map(|_| rng.below(faces + 1) as u32).collect();
    let edge_faces = (0..4).map(|_| (0..rng.below(4)).map(|_| rng.below(faces + 1) as u32).collect()).collect();
    Mesh { positions, triangles, tri_face, edge_faces, ..Mesh::default() }
}

#[test]
fn random_meshes_answer_as_before() {
    let mut rng = Rng(0x2811_5ED6_E51D_E500);
    for _ in 0..3000 {
        let m = random_mesh(&mut rng);
        // Edge 4 is past the end: no faces at all.
        for index in 0..5 {
            for _ in 0..4 {
                let p = rng.point();
                assert_same(&m, index, p);
            }
        }
    }
}

/// Face 0 has two triangles with the same centroid and opposite normals; face 1 lies between
/// them in the list.
fn tied() -> Mesh {
    let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0), Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 0.0, 3.0)];
    Mesh {
        positions,
        triangles: vec![[0, 1, 2], [0, 3, 1], [0, 2, 1]],
        tri_face: vec![0, 1, 0],
        edge_faces: vec![vec![0, 1], vec![1, 0], vec![0, 0], vec![], vec![0, 7], vec![1]],
        ..Mesh::default()
    }
}

#[test]
fn the_first_of_equally_near_triangles_is_kept() {
    let m = tied();
    let p = Vec3::new(1.0, 1.0, 5.0);
    let sides = edge_sides(&m, 0, p).unwrap();
    assert_eq!(sides.len(), 2);
    assert!(sides[0].0.z > 0.0, "the first of the tied triangles: {sides:?}");
    // Reversed in the list, the other one comes first and wins.
    let mut flipped = m.clone();
    flipped.triangles.swap(0, 2);
    assert!(edge_sides(&flipped, 0, p).unwrap()[0].0.z < 0.0);
    for m in [m, flipped] {
        for index in 0..7 {
            for p in [p, Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(f64::INFINITY, 1.0, 1.0), Vec3::new(-0.0, 1e300, -1e300)] {
                assert_same(&m, index, p);
            }
        }
    }
}

#[test]
fn edges_without_a_usable_face_answer_as_before() {
    let m = tied();
    let p = Vec3::new(1.0, 1.0, 1.0);
    // A repeated face gives the same side twice; it has no bisector square to anything.
    let twice = edge_sides(&m, 2, p).unwrap();
    assert_eq!(twice.len(), 2);
    assert_eq!(bits(twice[0].0), bits(twice[1].0));
    // No face: no sides, no direction. A face with no triangle, or an edge past the end: none.
    assert_eq!(edge_sides(&m, 3, p).map(|s| s.len()), Some(0));
    assert!(blend_grow_dir(&m, 3, p).is_none());
    assert!(edge_sides(&m, 4, p).is_none());
    assert!(edge_sides(&m, 6, p).is_none());
    // The nearest triangle of a face is degenerate: no normal, so no sides, even with a good
    // triangle further off.
    let mut flat = m.clone();
    flat.positions.push(Vec3::new(1.0, 1.0, 1.0));
    flat.triangles.push([4, 4, 4]);
    flat.tri_face.push(0);
    assert!(edge_sides(&flat, 0, Vec3::new(1.0, 1.0, 1.0)).is_none());
    // Fewer face labels than triangles: the triangles without one are left out.
    let mut short = m.clone();
    short.tri_face.pop();
    // A corner out of range: that triangle is skipped.
    let mut broken = m.clone();
    broken.triangles[0] = [0, 1, 9];
    for m in [m, flat, short, broken] {
        for index in 0..7 {
            assert_same(&m, index, p);
            assert_same(&m, index, Vec3::new(1.0, 1.0, 1.0));
        }
    }
}

/// `faces` planar patches of `n` x `n` squares, two triangles each, one face after another as a
/// tessellator writes them, every square with corners of its own as a display mesh has. Face 0
/// lies in z = 0 and face 1 in x = 0, meeting along the y axis (edge 0); the others stand apart.
fn patches(faces: u32, n: u32) -> Mesh {
    let mut m = Mesh::default();
    for f in 0..faces {
        let at = |u: u32, v: u32| {
            let (u, v) = (f64::from(u) / f64::from(n), f64::from(v) / f64::from(n));
            match f {
                0 => Vec3::new(u, v, 0.0),
                1 => Vec3::new(0.0, v, u),
                _ => Vec3::new(u, v, f64::from(f)),
            }
        };
        for i in 0..n {
            for j in 0..n {
                let base = u32::try_from(m.positions.len()).unwrap();
                m.positions.extend([at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                m.push_triangle([base, base + 1, base + 2], f);
                m.push_triangle([base, base + 2, base + 3], f);
            }
        }
    }
    m.edges = vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)]];
    m.edge_faces = vec![vec![0, 1]];
    m
}

/// The counts for one edge query on `m`, old and new, after checking they agree.
fn query_counts(m: &Mesh, p: Vec3, grow: bool) -> ((usize, usize), (usize, usize)) {
    counts();
    if grow {
        assert_eq!(blend_grow_dir(m, 0, p).map(bits), old_blend_grow_dir(m, 0, p).map(bits));
    } else {
        assert_eq!(sides_bits(edge_sides(m, 0, p)), sides_bits(old_edge_sides(m, 0, p)));
    }
    counts()
}

#[test]
fn each_triangle_is_looked_at_once_per_query() {
    // 12 faces of 128 triangles.
    let m = patches(12, 8);
    let t = m.triangles.len();
    assert_eq!(t, 1536);
    let p = Vec3::new(0.0, 0.4, 0.0);
    // The anchor's bisector and the chamfer arrows: both faces from one scan, each candidate's
    // distance once, where the old scan walked every triangle per face and worked out two
    // distances at each comparison.
    let (old, new) = query_counts(&m, p, false);
    assert_eq!(old, (2 * t, 2 * 2 * 127));
    assert_eq!(new, (t, 2 * 128));
    // The fillet's grow direction asked for the faces twice (bisector, then concave test).
    let (old, new) = query_counts(&m, p, true);
    assert_eq!(old, (4 * t, 2 * 2 * 2 * 127));
    assert_eq!(new, (t, 2 * 128));
    assert!(old.0 >= 4 * new.0 && old.1 >= 3 * new.1, "{old:?} against {new:?}");
    assert_same(&m, 0, p);
}

/// A 40 x 30 x 20 block with a 20 x 30 x 10 step on its left half (as `blend_arrow_tests`): a
/// real body's display mesh, with outside and inside edges.
#[test]
fn a_real_body_answers_as_before() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10, "corner": [0, 0, 20], "operation": "join"})).unwrap();
    h.frames(2);
    let st = h.app.session.world_state().unwrap();
    let m = st.body("Body1").unwrap().mesh();
    assert!(!m.edge_faces.is_empty());
    let mut grown = 0;
    for (index, edge) in m.edges.iter().enumerate() {
        let mids = edge.windows(2).map(|w| (w[0] + w[1]) * 0.5);
        for p in edge.iter().copied().chain(mids) {
            assert_same(&m, index, p);
            grown += usize::from(blend_grow_dir(&m, index, p).is_some());
        }
    }
    assert!(grown > 0, "some edge has a grow direction");
}

#[test]
#[ignore = "bench: prints the counts before and after"]
fn bench_edge_sides_counts() {
    // 48 faces of 800 triangles: 38 400 triangles, a part with a few curved faces.
    let m = patches(48, 20);
    let p = Vec3::new(0.0, 0.37, 0.0);
    let (sides_old, sides_new) = query_counts(&m, p, false);
    let (grow_old, grow_new) = query_counts(&m, p, true);
    let ratio = |a: usize, b: usize| a as f64 / b.max(1) as f64;
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, old, new) in [
        ("edge_sides: triangles looked at", sides_old.0, sides_new.0),
        ("edge_sides: centroid distances", sides_old.1, sides_new.1),
        ("blend_grow_dir: triangles looked at", grow_old.0, grow_new.0),
        ("blend_grow_dir: centroid distances", grow_old.1, grow_new.1),
    ] {
        println!("| {name} | {old} | {new} | {:.1}x |", ratio(old, new));
    }
}
