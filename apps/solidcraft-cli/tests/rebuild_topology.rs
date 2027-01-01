//! A parameter change gives the same topology as building at the new value from scratch, and
//! changing it back gives the original topology: no stale splits, no faces added to regions
//! nothing touched. Over the design corpus (`tests/corpus`, `tests/action_matrix/designs`), and
//! the README demo's Raspberry Pi case pinned step by step.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::kernel::{FaceSurface, face_surface};
use solidcraft_engine::geom::prelude::*;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// A folder of its own for test `name` (tests run side by side).
fn scratch_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("solidcraft-rebuild-topology-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A body's topology: its face and edge counts, and how many faces lie in each plane.
#[derive(Debug, PartialEq, Eq)]
struct Topology {
    faces: usize,
    edges: usize,
    planes: BTreeMap<[i64; 4], usize>,
}

/// Every solid body's topology, by name.
fn topology(s: &Session) -> BTreeMap<String, Topology> {
    let st = s.world_state().unwrap();
    st.bodies
        .iter()
        .filter(|b| !b.body.is_mesh())
        .map(|b| {
            let mut planes = BTreeMap::new();
            for i in 0..b.body.face_count() {
                if let Some(FaceSurface::Plane { normal, point }) = face_surface(&b.body, i) {
                    let key = [normal.x, normal.y, normal.z, normal.dot(point) / 100.].map(|x| (x * 1e4).round() as i64);
                    *planes.entry(key).or_insert(0) += 1;
                }
            }
            (b.name.clone(), Topology { faces: b.body.face_count(), edges: b.body.edge_count(), planes })
        })
        .collect()
}

fn open(path: &Path) -> Session {
    let mut s = crate::cli_support::session();
    s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    s
}

/// The design built from scratch: saved as it is (timeline only, no cached geometry) and
/// opened again.
fn rebuilt(s: &Session, path: &Path) -> Session {
    let mut t = s.scratch();
    t.execute("file.save", &json!({"path": path.to_string_lossy(), "format": "json"})).unwrap();
    open(path)
}

fn errors(s: &Session) -> Vec<u64> {
    s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect()
}

/// The corpus's design file paths, sorted.
fn design_paths() -> Vec<PathBuf> {
    let root = root();
    let mut out = Vec::new();
    for dir in ["apps/solidcraft-cli/tests/corpus", "tests/action_matrix/designs"] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                (solidcraft_engine::io::is_design_container_path(p) || p.extension().is_some_and(|x| x == "json"))
                    && !p.to_string_lossy().ends_with(".expected.json")
            })
            .collect();
        files.sort();
        out.extend(files);
    }
    out
}

fn load_design(p: &Path) -> (String, Session) {
    let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let s = if solidcraft_engine::io::is_design_container_path(p) {
        open(p)
    } else {
        let mut s = crate::cli_support::session();
        let script: Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        s.run_script(&script).unwrap_or_else(|e| panic!("{name}: {e}"));
        if s.active_sketch.is_some() {
            let _ = s.execute("sketch.finish", &json!({}));
        }
        s
    };
    (name, s)
}

/// For each design and its first length parameter that edits cleanly (the user's first): the parameter
/// scaled by 1.1 gives what a fresh build at that value gives, and setting it back gives the
/// original topology.
#[test]
fn a_parameter_edit_rebuilds_like_a_fresh_build_and_reverts_exactly() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = scratch_dir("corpus");
    let paths = design_paths();
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8).min(paths.len()).max(1);
    let results: Mutex<Vec<(usize, usize, Vec<String>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(p) = paths.get(idx) else { break };
                    let (name, s) = load_design(p);
                    let original = topology(&s);
                    let before = errors(&s);
                    let mut params: Vec<_> = s.doc.params.iter().filter(|p| p.unit == "mm").cloned().collect();
                    params.sort_by_key(|p| p.model);
                    let mut tried = 0;
                    let mut local_problems = Vec::new();
                    for param in params {
                        if tried == 1 {
                            break;
                        }
                        let mut t = s.scratch();
                        let expr = format!("({}) * 1.1", param.expr);
                        if t.execute("parameters.change", &json!({"name": param.name, "expression": expr})).is_err() || errors(&t) != before {
                            continue;
                        }
                        tried += 1;
                        let edited = topology(&t);
                        let fresh = topology(&rebuilt(&t, &dir.join(format!("{idx}-{name}-{}.solidcraft", param.name))));
                        if edited != fresh {
                            local_problems.push(format!("{name}: {} = {expr}: edited {edited:?}\n  fresh {fresh:?}", param.name));
                        }
                        t.execute("parameters.change", &json!({"name": param.name, "expression": param.expr})).unwrap();
                        let back = topology(&t);
                        if back != original {
                            local_problems.push(format!("{name}: {} back to {}: {back:?}\n  original {original:?}", param.name, param.expr));
                        }
                    }
                    results.lock().unwrap().push((idx, tried, local_problems));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(idx, _, _)| *idx);
    let checked: usize = results.iter().map(|(_, c, _)| *c).sum();
    let problems: Vec<String> = results.into_iter().flat_map(|(_, _, p)| p).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(checked >= 8, "only {checked} parameter edits checked");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The README demo's Raspberry Pi case (`examples/demo/enclosure_ui_mcp.py --story pi`): after
/// each feature, each outer side (the four walls and the bottom) is one face and the case is as
/// tall as its height, and a height changed in Parameters rebuilds the same topology as one
/// built at that height: (a) built at height 24, (b) built at 24 and changed to 32, (c) built at
/// 32. The port cut-outs and the floor vents used to split the long wall (or the end wall at 24)
/// into strips along the openings' tops and bottoms.
#[test]
fn pi_case_sides_stay_whole_at_both_heights() {
    let dir = scratch_dir("pi");
    let design: Value = serde_json::from_slice(&std::fs::read(root().join("tests/action_matrix/designs/pi-case.sc")).unwrap()).unwrap();
    let at = |height: &str, file: &str| {
        let mut d = design.clone();
        for p in d["params"].as_array_mut().unwrap() {
            if p["name"] == "height" {
                p["expr"] = json!(height);
            }
        }
        let path = dir.join(file);
        std::fs::write(&path, serde_json::to_vec(&d).unwrap()).unwrap();
        open(&path)
    };
    let mut built = crate::cli_support::run_parallel(2, |i| {
        if i == 0 {
            let a = at("24 mm", "pi-24.solidcraft");
            let mut b = a.scratch();
            b.execute("parameters.change", &json!({"name": "height", "expression": "32 mm"})).unwrap();
            vec![a, b]
        } else {
            vec![at("32 mm", "pi-32.solidcraft")]
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    let c = built.pop().unwrap().pop().unwrap();
    let mut ab = built.pop().unwrap();
    let b = ab.pop().unwrap();
    let a = ab.pop().unwrap();
    let cases = [("(a) at 24", a, 24.), ("(b) 24 changed to 32", b, 32.), ("(c) at 32", c, 32.)];
    for (case, s, _) in &cases {
        assert!(errors(s).is_empty(), "{case}: features fail: {:?}", errors(s));
    }
    // Sketch1 (1) is no body; the box (2) .. RectangularPattern2 (14).
    let steps = crate::cli_support::run_parallel(cases.len() * 13, |idx| {
        let (case_idx, k) = (idx / 13, 2 + (idx % 13));
        let (case, s, h) = &cases[case_idx];
        let mut t = s.scratch();
        t.execute("timeline.rollback", &json!({"position": k})).unwrap();
        let st = t.world_state().unwrap();
        let body = st.bodies.iter().find(|b| b.name == "Body1").unwrap();
        assert!(body.body.validity().is_empty(), "{case}: after feature {k}: {:?}", body.body.validity());
        // Each outer side: the faces in its plane.
        for (n, d) in [([0., -1., 0.], 33.), ([0., 1., 0.], 33.), ([-1., 0., 0.], 47.5), ([1., 0., 0.], 47.5), ([0., 0., -1.], 0.)] {
            let on = (0..body.body.face_count())
                .filter(|&i| match face_surface(&body.body, i) {
                    Some(FaceSurface::Plane { normal, point }) => {
                        (normal.x - n[0]).abs() + (normal.y - n[1]).abs() + (normal.z - n[2]).abs() < 1e-6 && (normal.dot(point) - d).abs() < 1e-6
                    }
                    _ => false,
                })
                .count();
            assert_eq!(on, 1, "{case}: after feature {k} the outer side facing {n:?} is {on} faces");
        }
        let bbox_top = body.mesh().bounds().max.z;
        assert!((bbox_top - h).abs() < 1e-6, "{case}: height {bbox_top}");
        topology(&t)
    });
    // (b) and (c): the same topology after every feature.
    let (b_steps, c_steps) = (&steps[13..26], &steps[26..39]);
    for (k, (x, y)) in b_steps.iter().zip(c_steps).enumerate() {
        assert_eq!(x, y, "after feature {}: (b) differs from (c)", k + 2);
    }
}

/// A cross-shaped blank with two adjacent flared walls. The drafted bend lines are rounded by
/// 0.14 nm, below the 1 nm resolution used to weld the relief's corner.
#[test]
fn exact_relief_between_adjacent_leaning_folds() {
    let run = |s: &mut Session, id: &str, params: Value| s.execute(id, &params).unwrap_or_else(|e| panic!("{id}: {e}"));
    let relief = 35.811_799_086_355_61;
    let tip = 62.811_799_086_355_61;
    let outline = json!([
        [-32.0, -32.0],
        [-32.0, -relief],
        [-32.7, -relief],
        [-36.0, -tip],
        [36.0, -tip],
        [32.7, -relief],
        [32.0, -relief],
        [32.0, -32.0],
        [relief, -32.0],
        [relief, -32.7],
        [tip, -36.0],
        [tip, 36.0],
        [relief, 32.7],
        [relief, 32.0],
        [32.0, 32.0],
        [32.0, relief],
        [32.7, relief],
        [36.0, tip],
        [-36.0, tip],
        [-32.7, relief],
        [-32.0, relief],
        [-32.0, 32.0],
        [-relief, 32.0],
        [-relief, 32.7],
        [-tip, 36.0],
        [-tip, -36.0],
        [-relief, -32.7],
        [-relief, -32.0]
    ]);
    let mut base = crate::cli_support::session();
    run(&mut base, "sheet.manage_rules", json!({"name": "Steel 2", "thickness": 2.0, "bend_radius": 2.0, "k_factor": 0.4, "active": true}));
    run(&mut base, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut base, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut base, "sketch.finish", json!({}));
    run(&mut base, "sheet.flange", json!({"sketch": "Blank"}));

    // Floor, two flat walls, two folded wall trapezoids, and two annular bend sectors.
    let expected = 25_052.542_601_221_72;
    let cases = [(33.905_899_543_177_81, [0, 1]), (33.905_899_543_177_81, [1, 0]), (33.905_899_683_177_81, [0, 1]), (33.905_899_683_177_81, [1, 0])];
    crate::cli_support::run_parallel(cases.len(), |idx| {
        let (bend_line, order) = cases[idx];
        let folds = [
            json!({"points": [[-32.0, -bend_line, 0], [32.0, -bend_line, 0]], "angle": "78 deg", "fixed": [0, 0, 0]}),
            json!({"points": [[bend_line, -32.0, 0], [bend_line, 32.0, 0]], "angle": "78 deg", "fixed": [0, 0, 0]}),
        ];
        let mut s = base.scratch();
        for i in order {
            run(&mut s, "sheet.fold", folds[i].clone());
        }

        let doc = solidcraft_engine::doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut reopened = crate::cli_support::session_new(doc);
        let state = reopened.world_state().unwrap();
        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty() && body.shell_count() == 1);
        assert_eq!(run(&mut reopened, "sheet.flat_pattern", json!({}))["bends"].as_array().unwrap().len(), 2);
        let volume = run(&mut reopened, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - expected).abs() < 1e-3, "expected {expected}, got {volume}");
    });
}
