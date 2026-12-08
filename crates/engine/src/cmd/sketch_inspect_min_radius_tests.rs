//! `inspect.minimum_radius` with nothing picked measures every face of a body in one pass over
//! its mesh (#28127). These tests hold it to the scan of the whole mesh for each face that it
//! replaces: the same radius, the same place and the same choice between equal radii, bit for bit.
//! The bench prints the triangles read before and after:
//! `cargo test -p solidcraft-engine --lib cmd::sketch_inspect::min_radius_tests -- --ignored --nocapture`.

use std::cell::Cell;
use std::time::Instant;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;

use super::{TRIANGLES_READ, face_min_radius};
use crate::Session;
use crate::schema::sketch_inspect::RadiusItem;

thread_local! {
    /// Triangles the old scan below has read on this thread.
    static OLD_TRIANGLES_READ: Cell<u64> = const { Cell::new(0) };
}

/// The old `face_min_radius`, as it was before #28127: a scan of the whole mesh for one face.
fn old_face_min_radius(m: &Mesh, face: u32) -> Option<(f64, Vec3)> {
    let mut best: Option<(f64, Vec3)> = None;
    for (ti, t) in m.triangles.iter().enumerate() {
        OLD_TRIANGLES_READ.with(|n| n.set(n.get() + 1));
        if m.tri_face.get(ti) != Some(&face) {
            continue;
        }
        for k in 0..3 {
            let (i, j) = (t[k] as usize, t[(k + 1) % 3] as usize);
            let (Some(pi), Some(pj), Some(ni), Some(nj)) = (m.positions.get(i), m.positions.get(j), m.normals.get(i), m.normals.get(j)) else {
                continue;
            };
            let d = *pj - *pi;
            let dd = d.dot(d);
            if dd < 1e-18 {
                continue;
            }
            let kappa = ((*nj - *ni).dot(d) / dd).abs();
            if kappa > 1e-6 && best.is_none_or(|b| 1.0 / kappa < b.0) {
                best = Some((1.0 / kappa, (*pi + *pj) * 0.5));
            }
        }
    }
    best
}

/// The faces `minimum_radius` measures on a body with nothing picked.
fn face_count(m: &Mesh) -> u32 {
    m.tri_face.iter().copied().max().map(|x| x + 1).unwrap_or(0).min(100_000)
}

/// The old every-face loop of `minimum_radius` on one body's mesh: one scan a face.
fn old_every_face(m: &Mesh) -> Vec<Option<(f64, Vec3)>> {
    (0..face_count(m)).map(|f| old_face_min_radius(m, f)).collect()
}

/// The every-face call `minimum_radius` makes now on one body's mesh.
fn new_every_face(m: &Mesh) -> Vec<Option<(f64, Vec3)>> {
    face_min_radius(m, 0, face_count(m))
}

/// A face's result as bits, so `-0.0`, NaN and the last bit all count.
fn bits(r: Option<(f64, Vec3)>) -> Option<[u64; 4]> {
    r.map(|(k, p)| [k.to_bits(), p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])
}

fn all_bits(r: &[Option<(f64, Vec3)>]) -> Vec<Option<[u64; 4]>> {
    r.iter().copied().map(bits).collect()
}

/// The next of a seeded sequence (splitmix64).
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A whole number below `n` (`n` > 0).
fn below(state: &mut u64, n: u64) -> u64 {
    splitmix(state) % n
}

/// A coordinate: mostly on a coarse grid (so edges repeat, collapse and tie on their radius),
/// otherwise anywhere in ±10; with `hostile`, now and then NaN, ±inf, ±1e300 or -0.0.
fn coordinate(state: &mut u64, hostile: bool) -> f64 {
    if hostile && below(state, 20) == 0 {
        return [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, -0.0][below(state, 6) as usize];
    }
    if below(state, 2) == 0 {
        return below(state, 3) as f64 - 1.0;
    }
    (splitmix(state) >> 11) as f64 / (1u64 << 53) as f64 * 20.0 - 10.0
}

fn point(state: &mut u64, hostile: bool) -> Vec3 {
    Vec3::new(coordinate(state, hostile), coordinate(state, hostile), coordinate(state, hostile))
}

/// A random mesh of `faces` faces. With `hostile`, some vertices have no normal, some triangle
/// corners name no vertex, values are not finite, and `tri_face` is shorter or longer than
/// `triangles`.
fn random_mesh(seed: u64, vertices: u64, triangles: u64, faces: u32, hostile: bool) -> Mesh {
    let mut state = seed;
    let positions: Vec<Vec3> = (0..vertices).map(|_| point(&mut state, hostile)).collect();
    let normal_count = if hostile { vertices.saturating_sub(below(&mut state, 3)) } else { vertices };
    let normals: Vec<Vec3> = (0..normal_count).map(|_| point(&mut state, hostile)).collect();
    let corner = |state: &mut u64| {
        let past = if hostile { 2 } else { 0 };
        below(state, vertices + past) as u32
    };
    let triangles: Vec<[u32; 3]> = (0..triangles).map(|_| [corner(&mut state), corner(&mut state), corner(&mut state)]).collect();
    let mut tri_face: Vec<u32> = (0..triangles.len()).map(|_| below(&mut state, u64::from(faces)) as u32).collect();
    if hostile {
        match below(&mut state, 3) {
            0 => tri_face.truncate(tri_face.len().saturating_sub(5)),
            1 => tri_face.extend([faces + 3, 0, faces + 1]),
            _ => {}
        }
    }
    Mesh { positions, normals, triangles, tri_face, ..Default::default() }
}

/// Every face of random meshes, plain and hostile, gives the old scan's result bit for bit.
#[test]
fn every_face_matches_the_old_scan_on_random_meshes() {
    for seed in 0..300u64 {
        let hostile = seed % 3 == 0;
        let mut state = seed;
        let (vertices, triangles, faces) = (1 + below(&mut state, 40), below(&mut state, 120), 1 + below(&mut state, 25) as u32);
        let m = random_mesh(seed, vertices, triangles, faces, hostile);
        let (old, new) = (old_every_face(&m), new_every_face(&m));
        assert_eq!(old.len(), new.len(), "seed {seed}");
        assert_eq!(all_bits(&old), all_bits(&new), "seed {seed}");
    }
}

/// One picked face, any face id (one no triangle has, the largest), gives the old scan's result.
#[test]
fn one_picked_face_matches_the_old_scan() {
    for seed in 1000..1200u64 {
        let m = random_mesh(seed, 30, 80, 12, seed % 2 == 0);
        for face in (0..15).chain([99_999, 100_000, u32::MAX - 1, u32::MAX]) {
            let new = face_min_radius(&m, face, 1);
            assert_eq!(new.len(), 1);
            assert_eq!(bits(new[0]), bits(old_face_min_radius(&m, face)), "seed {seed}, face {face}");
        }
    }
}

/// A run of faces that does not start at 0 gives each face the old scan's result.
#[test]
fn a_run_of_faces_from_any_first_matches_the_old_scan() {
    for seed in 2000..2100u64 {
        let m = random_mesh(seed, 25, 60, 10, seed % 2 == 1);
        for (first, count) in [(0, 0), (3, 4), (9, 5), (12, 3), (u32::MAX, 1), (u32::MAX - 2, 3)] {
            let old: Vec<Option<(f64, Vec3)>> = (0..count).map(|i| old_face_min_radius(&m, first + i)).collect();
            assert_eq!(all_bits(&face_min_radius(&m, first, count)), all_bits(&old), "seed {seed}, faces {first} + {count}");
        }
    }
}

/// No triangles, no faces: nothing to measure, as before.
#[test]
fn an_empty_mesh_has_no_faces() {
    let m = Mesh::default();
    assert!(new_every_face(&m).is_empty());
    assert!(old_every_face(&m).is_empty());
    assert_eq!(face_min_radius(&m, 0, 1), vec![None]);
    assert_eq!(old_face_min_radius(&m, 0), None);
}

/// Two triangles of one face with the same radius: the first one's place is kept, before and
/// after; the same triangle again on a second face gives that face its radius too; a face whose
/// triangles do not bend (or collapse) has no radius.
#[test]
fn equal_radii_keep_the_first_place() {
    let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let up = Vec3::new(0.0, 0.0, 1.0);
    let positions = vec![p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0), p(5.0, 0.0), p(6.0, 0.0), p(5.0, 1.0), p(9.0, 9.0)];
    // The normals turn by 1 along x over a length of 1: radius 1 on the triangles' x sides.
    let normals = vec![up, up + Vec3::new(1.0, 0.0, 0.0), up, up, up + Vec3::new(1.0, 0.0, 0.0), up, up];
    let triangles = vec![[0, 1, 2], [3, 4, 5], [0, 1, 2], [6, 6, 6], [2, 0, 6]];
    let tri_face = vec![0, 0, 1, 1, 2];
    let m = Mesh { positions, normals, triangles, tri_face, ..Default::default() };
    let new = new_every_face(&m);
    assert_eq!(all_bits(&new), all_bits(&old_every_face(&m)));
    // Face 0: the first triangle's x side, not the second's (the same radius, further on).
    assert_eq!(new[0], Some((1.0, p(0.5, 0.0))));
    assert_eq!(new[1], Some((1.0, p(0.5, 0.0))));
    // Face 2: no side whose normals turn, and one collapsed triangle on face 1 changed nothing.
    assert_eq!(new[2], None);
}

/// Non-finite and huge values give the old results: NaN radii are never kept, infinite ones are.
#[test]
fn non_finite_values_match_the_old_scan() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let positions = vec![v(0.0, 0.0, 0.0), v(f64::NAN, 0.0, 0.0), v(f64::INFINITY, 1.0, 0.0), v(1e300, -1e300, 0.0), v(-0.0, 1e-200, 0.0)];
    let normals = vec![v(0.0, 0.0, 1.0), v(1.0, f64::NAN, 1.0), v(f64::NEG_INFINITY, 0.0, 1.0), v(1e300, 0.0, 1.0), v(-0.0, 0.0, 1.0)];
    let triangles = vec![[0, 1, 2], [0, 3, 4], [2, 3, 4], [4, 0, 3], [1, 1, 1], [0, 4, 2]];
    for tri_face in [vec![0, 1, 2, 0, 1, 2], vec![2, 2, 2, 2, 2, 2], vec![0, 1], vec![5, 4, 3, 2, 1, 0, 7]] {
        let m = Mesh { positions: positions.clone(), normals: normals.clone(), triangles: triangles.clone(), tri_face, ..Default::default() };
        assert_eq!(all_bits(&new_every_face(&m)), all_bits(&old_every_face(&m)), "{:?}", m.tri_face);
    }
}

/// Face ids past the 100 000 faces measured are left out, as before: the result stops at the
/// cap, whatever larger ids the triangles carry.
#[test]
fn faces_past_the_cap_are_left_out() {
    let mut m = random_mesh(7, 20, 40, 5, false);
    m.tri_face[3] = 100_000;
    m.tri_face[11] = 150_000;
    m.tri_face[20] = 99_999;
    let (old, new) = (old_every_face(&m), new_every_face(&m));
    assert_eq!(new.len(), 100_000);
    assert_eq!(all_bits(&old), all_bits(&new));
}

/// Every face of a mesh reads each triangle once, where the old scan read every triangle once a
/// face: `faces` times as many. This fails on the old code, whose counter rose by that much.
#[test]
fn every_face_reads_each_triangle_once() {
    let (triangles, faces) = (3000u64, 60u32);
    let mut m = random_mesh(11, 500, triangles, faces, false);
    m.tri_face = (0..triangles).map(|i| (i % u64::from(faces)) as u32).collect();
    TRIANGLES_READ.with(|n| n.set(0));
    OLD_TRIANGLES_READ.with(|n| n.set(0));
    let new = new_every_face(&m);
    let old = old_every_face(&m);
    let (after, before) = (TRIANGLES_READ.with(Cell::get), OLD_TRIANGLES_READ.with(Cell::get));
    assert_eq!(all_bits(&old), all_bits(&new));
    assert_eq!(after, triangles, "one pass over the triangles");
    assert_eq!(before, triangles * u64::from(faces), "the old scan: one pass a face");
    assert!(before >= 50 * after, "{before} before, {after} after");
}

/// A plate with a 5 × 5 grid of holes and a cylinder beside it.
fn plate_with_holes() -> Session {
    let mut s = Session::default();
    let plate = s.execute("sketch.create", &json!({"plane": "XY", "name": "Plate"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [100, 100]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.extrude", &json!({"sketch": plate, "distance": 6})).unwrap();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "HolePts", "offset": 6})).unwrap();
    for i in 0..5 {
        for j in 0..5 {
            s.execute("sketch.point", &json!({"point": [10 + 20 * i, 10 + 20 * j]})).unwrap();
        }
    }
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.hole", &json!({"sketch": "HolePts", "diameter": 3, "name": "Holes"})).unwrap();
    s.execute("solid.cylinder", &json!({"base": [150, 0, 0], "radius": 8, "height": 10})).unwrap();
    s
}

/// What the old code replied with nothing picked, from the old scan: the items, the smallest
/// radius and where it is, as JSON text (exact for every bit of a finite number).
fn old_reply(s: &Session) -> (String, String, String) {
    let st = s.model.state();
    let mut items: Vec<(String, Option<(f64, Vec3)>)> = Vec::new();
    for b in &st.bodies {
        let m = b.mesh();
        let n = m.tri_face.iter().copied().max().map(|x| x + 1).unwrap_or(0);
        for f in 0..n.min(100_000) {
            items.push((format!("{}:face{f}", b.name), old_face_min_radius(&m, f)));
        }
    }
    let overall = items.iter().filter_map(|i| i.1).min_by(|a, b| a.0.total_cmp(&b.0));
    let items: Vec<RadiusItem> =
        items.into_iter().map(|(item, x)| RadiusItem { item, min_radius: x.map(|x| x.0), at: x.map(|x| x.1.into()) }).collect();
    let at: Option<[f64; 3]> = overall.map(|o| o.1.into());
    (serde_json::to_value(items).unwrap().to_string(), json!(overall.map(|o| o.0)).to_string(), json!(at).to_string())
}

/// The command on a real design: the same reply as the old scan, and each body's mesh read once.
#[test]
fn the_command_reads_each_body_mesh_once_with_the_old_reply() {
    let mut s = plate_with_holes();
    let (triangles, faces) = {
        let st = s.model.state();
        let meshes: Vec<_> = st.bodies.iter().map(|b| b.mesh()).collect();
        let triangles: u64 = meshes.iter().map(|m| m.triangles.len().min(m.tri_face.len()) as u64).sum();
        let faces: u64 = meshes.iter().map(|m| u64::from(face_count(m))).sum();
        (triangles, faces)
    };
    assert!(faces > 25, "the holes cut the plate: {faces} faces");
    TRIANGLES_READ.with(|n| n.set(0));
    let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
    let after = TRIANGLES_READ.with(Cell::get);
    OLD_TRIANGLES_READ.with(|n| n.set(0));
    let (items, min_radius, at) = old_reply(&s);
    let before = OLD_TRIANGLES_READ.with(Cell::get);
    assert_eq!(r["items"].to_string(), items);
    assert_eq!(r["min_radius"].to_string(), min_radius);
    assert_eq!(r.get("at").unwrap_or(&Value::Null).to_string(), at);
    assert!(r["min_radius"].as_f64().is_some_and(|x| x > 0.0), "the holes and the cylinder bend: {r}");
    assert_eq!(after, triangles, "one pass over each body's triangles");
    assert!(before >= 10 * after, "{before} before, {after} after");
}

/// Triangles read and time taken before and after on a mesh, after checking the results agree.
fn bench_row(name: &str, m: &Mesh) {
    OLD_TRIANGLES_READ.with(|n| n.set(0));
    let t = Instant::now();
    let old = old_every_face(m);
    let old_ms = t.elapsed().as_secs_f64() * 1000.0;
    TRIANGLES_READ.with(|n| n.set(0));
    let t = Instant::now();
    let new = new_every_face(m);
    let new_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(all_bits(&old), all_bits(&new), "{name}");
    let (before, after) = (OLD_TRIANGLES_READ.with(Cell::get), TRIANGLES_READ.with(Cell::get));
    let speedup = before as f64 / after.max(1) as f64;
    println!("| {name} | {before} | {after} | {speedup:.0}× |");
    println!("|   time (ms, indicative) | {old_ms:.1} | {new_ms:.2} | {:.0}× |", old_ms / new_ms.max(1e-6));
}

/// Triangles read to measure every face, before and after (counts, the proof; times indicative).
#[test]
#[ignore = "bench: prints the counts"]
fn bench_every_face_min_radius() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (faces, triangles) in [(200u32, 20_000u64), (2_000, 100_000)] {
        let mut m = random_mesh(42, triangles / 2, triangles, faces, false);
        m.tri_face = (0..triangles).map(|i| (i % u64::from(faces)) as u32).collect();
        bench_row(&format!("{faces} faces, {triangles} triangles"), &m);
    }
    let s = plate_with_holes();
    let st = s.model.state();
    for b in &st.bodies {
        let m = b.mesh();
        bench_row(&format!("{} ({} faces, {} triangles)", b.name, face_count(&m), m.triangles.len()), &m);
    }
}
