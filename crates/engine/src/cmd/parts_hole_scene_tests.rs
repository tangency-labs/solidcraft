//! `parts.insert` with `at`: the world, the placed document and the body paths are read once for
//! all the picks, not once per pick. `old_hole_wall` is the code before that change.

use serde_json::{Value, json};

use super::*;
use crate::Session;
use cad_values::Vec3;

fn old_hole_wall(s: &Session, a: Vec3) -> Result<Option<(HoleWall, Vec<u64>)>> {
    // Project `a` onto the exact cylindrical wall `c`, inset slightly from either rim so
    // `joint.create` binds to the cylinder cleanly.
    let project = |c: solidcraft_kernel::CylinderFace| -> Option<Vec3> {
        let v = a - c.axis_point;
        let along = v.dot(c.axis);
        let radial = v - c.axis * along;
        let r_len = radial.len();
        if r_len <= 1e-12 || c.end <= c.start {
            return None;
        }
        let margin = ((c.end - c.start) * 0.01).min(1e-3);
        let inset = (c.end - c.start).min(1.0) * 0.1;
        let along_on = if along > c.start + margin && along < c.end - margin { along } else { along.clamp(c.start + inset, c.end - inset) };
        Some(c.axis_point + c.axis * along_on + radial * (c.radius / r_len))
    };
    HOLE_SCENES.with(|n| n.set(n.get() + 1));
    // Picks are in world coordinates, including rims on already placed standard parts.
    let Ok(world) = s.world_state() else {
        return Ok(None);
    };
    let st = s.model.state();
    let placed = s.placed_document();
    let body_paths: std::collections::HashMap<String, Vec<u64>> =
        placed.body_frames_with_source(&st).into_iter().map(|(name, _, _, path, _)| (name, path)).collect();
    let dirs = [Vec3::Z * -1.0, Vec3::Z, Vec3::X, Vec3::X * -1.0, Vec3::Y, Vec3::Y * -1.0];
    let steps = [0.2, 0.5, 1.0, 2.0];
    // Only B-rep bodies a probe can reach are inspected, each through a copy that keeps its mesh
    // if a fallback needs one, leaving mesh bodies and distant bodies untouched (#6552, #27268).
    let reach = steps.iter().copied().fold(0.0, f64::max);
    let bodies: Vec<_> = world
        .bodies
        .iter()
        .filter(|b| {
            if b.body.is_mesh() {
                return false;
            }
            let tol = b.display_tol().max(1e-3);
            b.body.exact_bounds().map_or(true, |bb| bb.inflated(reach + tol + 2.0 * b.body.tolerance()).contains(a))
        })
        .map(|b| (b.body.keeping_meshes(), b.display_tol().max(1e-3), body_paths.get(&b.name).cloned().unwrap_or_default()))
        .collect();
    // Check exact trimmed cylindrical faces within display tolerance at `a` first so picks on a
    // tessellated display mesh (slightly off the mathematical cylinder), tilted walls, thin
    // walls, and rims resolve cleanly, and genuinely equidistant distinct bores are refused.
    let mut direct_hits: Vec<(f64, HoleWall, Vec<u64>)> = Vec::new();
    for (b, tol, path) in &bodies {
        let mut found_on_body = false;
        let mut needs_mesh_fallback = false;
        match b.faces_within(a, *tol) {
            Ok(near_faces) => {
                for (face, dist) in near_faces {
                    if let Some(c) = solidcraft_kernel::cylinder_between_rims(b, face) {
                        let v = a - c.axis_point;
                        let along = v.dot(c.axis);
                        let radial_err = ((v - c.axis * along).len() - c.radius).abs();
                        if radial_err <= *tol
                            && along >= c.start - *tol
                            && along <= c.end + *tol
                            && let Some(q) = project(c)
                        {
                            direct_hits.push((dist, wall_from_cylinder(b, c, q), path.clone()));
                            found_on_body = true;
                        }
                    } else if matches!(solidcraft_kernel::face_surface(b, face), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })) {
                        needs_mesh_fallback = true;
                    }
                }
            }
            Err(_) => needs_mesh_fallback = true,
        }
        if !found_on_body
            && needs_mesh_fallback
            && let Some(c) = solidcraft_doc::kernel::cylinder_face_at(b, a)
        {
            let v = a - c.axis_point;
            let along = v.dot(c.axis);
            let radial_err = ((v - c.axis * along).len() - c.radius).abs();
            if radial_err <= *tol
                && along >= c.start - *tol
                && along <= c.end + *tol
                && let Some(q) = project(c)
            {
                direct_hits.push((c.off(a), wall_from_cylinder(b, c, q), path.clone()));
            }
        }
    }
    if !direct_hits.is_empty() {
        let min_dist = direct_hits.iter().map(|(d, _, _)| *d).fold(f64::INFINITY, f64::min);
        let tie_tol = 1e-6;
        let mut tied: Vec<(HoleWall, Vec<u64>)> = Vec::new();
        for (dist, wall, path) in direct_hits {
            if dist <= min_dist + tie_tol {
                if let Some((prior, _)) = tied.iter_mut().find(|(w, _)| w.same_hole(&wall)) {
                    if !prior.open && wall.open {
                        *prior = wall;
                    }
                } else {
                    tied.push((wall, path));
                }
            }
        }
        if tied.len() > 1 {
            return Err(bad("parts.insert (Insert Fastener)", "ambiguous `at` pick: equidistant from multiple holes (select the hole face or edge)"));
        }
        return Ok(tied.into_iter().next());
    }
    for step in steps {
        for (b, _, path) in &bodies {
            for d in dirs {
                let q = a + d * step;
                if let Some(c) = solidcraft_doc::kernel::cylinder_face_at(b, q) {
                    let v = q - c.axis_point;
                    let along = v.dot(c.axis);
                    let on_wall = ((v - c.axis * along).len() - c.radius).abs() < 1e-3 && along > c.start && along < c.end;
                    if on_wall {
                        return Ok(Some((wall_from_cylinder(b, c, q), path.clone())));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A plate of `n` holes in a component, placed twice (the copy 100 mm along y).
fn plate(n: usize) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate", "grounded": true}));
    let comp = s.active_component;
    run(&mut s, "solid.box", json!({"length": 20 * n + 20, "width": 30, "height": 10, "body_name": "Block"}));
    for i in 0..n {
        run(&mut s, "solid.hole", json!({"position": [10 + 20 * i, 15, 10], "diameter": 6.4}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [0, 100, 0]}));
    s
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn same(s: &Session, a: Vec3) {
    // The face a wall was found on (#36051) is the search's own note, which the old code lacks.
    let walls = |r: Result<Option<(HoleWall, Vec<u64>)>>| format!("{:?}", r.map(|w| w.map(|(w, path)| (HoleWall { face: None, ..w }, path))));
    let old = walls(old_hole_wall(s, a));
    assert_eq!(walls(hole_wall(s, a)), old, "{a:?}");
    assert_eq!(walls(hole_wall_in(hole_scene(s).as_ref(), a)), old, "{a:?}");
}

fn scenes() -> usize {
    HOLE_SCENES.with(std::cell::Cell::get)
}

#[test]
fn hole_wall_matches_the_old_code_on_random_picks() {
    let s = plate(4);
    let mut rng = Lcg(0x5EED);
    for _ in 0..120 {
        same(&s, Vec3::new(rng.next() * 100.0 - 10.0, rng.next() * 160.0 - 10.0, rng.next() * 16.0 - 3.0));
    }
    for i in 0..4 {
        for y in [15.0, 115.0] {
            for r in [3.2, 3.2 + 1e-3, 3.2 - 1e-3, 3.2 + 1e-9, 3.3, 2.0] {
                same(&s, Vec3::new(10.0 + 20.0 * i as f64 + r, y, 10.0));
                same(&s, Vec3::new(10.0 + 20.0 * i as f64, y + r, 5.0));
            }
        }
    }
}

#[test]
fn hole_wall_matches_the_old_code_on_degenerate_picks() {
    let s = plate(2);
    for a in [
        Vec3::new(f64::NAN, 15.0, 10.0),
        Vec3::new(13.2, f64::INFINITY, 10.0),
        Vec3::new(13.2, 15.0, f64::NEG_INFINITY),
        Vec3::new(1e300, 15.0, 10.0),
        Vec3::new(10.0, 15.0, 10.0),
        Vec3::new(10.0, 15.0, 0.0),
        Vec3::new(30.0, 15.0, 5.0),
    ] {
        same(&s, a);
        // A world that cannot be read finds no hole, as the old code's early `Ok(None)` did.
        assert!(matches!(hole_wall_in(None, a), Ok(None)), "{a:?}");
    }
    same(&Session::default(), Vec3::new(1.0, 2.0, 3.0));
}

#[test]
fn insert_reads_the_scene_once_for_all_the_holes() {
    let mut s = plate(6);
    let ats: Vec<Value> = (0..6).map(|i| json!([13.2 + 20.0 * i as f64, 15, 10])).collect();
    let before = scenes();
    let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16, "at": ats}));
    assert_eq!(scenes() - before, 1, "{r}");
    let before = scenes();
    let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16}));
    assert_eq!(scenes() - before, 0, "{r}");
}

/// Of two bores that meet on one axis the open one is kept, with the placement it lies in (#42949
/// review): the joint was made to the other bore's placement.
#[test]
fn the_open_one_of_two_bores_is_kept_with_its_own_path() {
    let bore = |radius: f64, open: bool, to: f64| HoleWall {
        at: Vec3::new(radius, 0., 0.),
        seat: Vec3::ZERO,
        axis: Some(Vec3::Z),
        ends: Some([Vec3::ZERO, Vec3::new(0., 0., to)]),
        open,
        radius,
        face: None,
        flat_support: None,
    };
    let (narrow, wide) = ((0., bore(3., false, -5.), vec![1, 4]), (0., bore(5., true, 5.), vec![2]));
    let (kept, path) = nearest_hole(vec![narrow, wide]).unwrap().unwrap();
    assert_eq!((kept.radius, path), (5., vec![2]));
}

/// Prints the scene reads for 25 and 100 holes, before and after.
/// `cargo test -p solidcraft-engine --lib hole_scene_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn hole_scene_bench() {
    println!("| Scenario | Before | After | Speedup |");
    println!("| --- | --- | --- | --- |");
    for n in [25, 100] {
        let s = plate(n);
        let picks: Vec<Vec3> = (0..n).map(|i| Vec3::new(13.2 + 20.0 * i as f64, 15.0, 10.0)).collect();
        let before = scenes();
        let old: Vec<_> = picks.iter().map(|a| format!("{:?}", old_hole_wall(&s, *a))).collect();
        let (old_scenes, mid) = (scenes() - before, scenes());
        let scene = hole_scene(&s);
        let new: Vec<_> = picks.iter().map(|a| format!("{:?}", hole_wall_in(scene.as_ref(), *a))).collect();
        let new_scenes = scenes() - mid;
        assert_eq!(old, new);
        println!("| {n} holes: world/placed/frames reads | {old_scenes} | {new_scenes} | x{} |", old_scenes / new_scenes);
    }
}
