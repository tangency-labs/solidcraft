//! `solid.mirror` of bodies in a placed component (a moved occurrence, a further instance, an
//! inserted design) mirrors each body where it is shown. Before, it mirrored the component's own
//! geometry and put the copy in the active component, so the copy lost the placement.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_values::Vec3;

use super::run;
use crate::*;

fn world_box(s: &Session, body: &str) -> (Vec3, Vec3) {
    let b = s.world_state().unwrap().body(body).unwrap_or_else(|| panic!("no body `{body}`")).mesh().bounds();
    (b.min, b.max)
}

/// The box of `body` mirrored in the world YZ plane.
fn mirrored_yz(s: &Session, body: &str) -> (Vec3, Vec3) {
    let (lo, hi) = world_box(s, body);
    (Vec3::new(-hi.x, lo.y, lo.z), Vec3::new(-lo.x, hi.y, hi.z))
}

fn assert_box(got: (Vec3, Vec3), want: (Vec3, Vec3)) {
    assert!(got.0.dist(want.0) < 1e-6 && got.1.dist(want.1) < 1e-6, "got {got:?}, want {want:?}");
}

/// A component "Arm" holding "ArmBody", its occurrence turned and moved; the root is active.
fn moved_arm(s: &mut Session) -> (u64, u64) {
    let c = run(s, "component.create", json!({"name": "Arm", "grounded": false}));
    let (component, occurrence) = (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap());
    run(s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 4, "height": 6, "body_name": "ArmBody"}));
    run(s, "component.activate", json!({"component": 0}));
    run(s, "occurrence.move", json!({"occurrence": occurrence, "axis": [1, 0, 0], "angle": "90 deg", "translate": [30, 50, 0]}));
    (component, occurrence)
}

fn created(r: &Value) -> String {
    r["created_bodies"][0].as_str().unwrap().to_string()
}

#[test]
fn a_moved_components_body_is_mirrored_where_it_is_shown() {
    let mut s = Session::default();
    let (_, occurrence) = moved_arm(&mut s);
    let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"})));
    assert_box(world_box(&s, &copy), mirrored_yz(&s, "ArmBody"));
    // The copy follows its source when the occurrence moves again.
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "translate": [0, 200, 0]}));
    assert_box(world_box(&s, &copy), mirrored_yz(&s, "ArmBody"));
    // It survives a save and reopen.
    let t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_box(world_box(&t, &copy), mirrored_yz(&t, "ArmBody"));
}

#[test]
fn a_further_instance_is_mirrored_at_its_own_placement() {
    let mut s = Session::default();
    let (component, _) = moved_arm(&mut s);
    run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 0, 40]}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let instance = names.iter().find(|n| n.starts_with("ArmBody (")).cloned().unwrap();
    let r = run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody", instance], "plane": "YZ"}));
    let copies: Vec<String> = r["created_bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert_eq!(copies.len(), 2, "{r}");
    assert_box(world_box(&s, &copies[0]), mirrored_yz(&s, "ArmBody"));
    assert_box(world_box(&s, &copies[1]), mirrored_yz(&s, &instance));
    // A component placed twice would show a copy at both placements: the copies join the
    // innermost component around it that is placed once, here the design itself.
    let st = s.model.state();
    for copy in &copies {
        assert_eq!(s.doc.model_body_component(st.body(copy).unwrap()), 0, "{copy}");
    }
}

#[test]
fn a_plane_picked_on_a_moved_body_is_a_plane_of_the_active_component() {
    let mut s = Session::default();
    moved_arm(&mut s);
    // A world plane x = 30 through the moved body: the copy is mirrored in it, as shown.
    let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": {"origin": [30, 50, 0], "normal": [1, 0, 0]}})));
    let (lo, hi) = world_box(&s, "ArmBody");
    assert_box(world_box(&s, &copy), (Vec3::new(60.0 - hi.x, lo.y, lo.z), Vec3::new(60.0 - lo.x, hi.y, hi.z)));
}

#[test]
fn a_joined_mirror_of_a_moved_body_stays_in_its_component() {
    let mut s = Session::default();
    moved_arm(&mut s);
    // A world plane through the body's far end: the joined body doubles along x where it is.
    let (lo, hi) = world_box(&s, "ArmBody");
    run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": {"origin": [hi.x, 0, 0], "normal": [1, 0, 0]}, "combine": true}));
    let len = hi.x - lo.x;
    assert_box(world_box(&s, "ArmBody"), (lo, Vec3::new(hi.x + len, hi.y, hi.z)));
}

#[test]
fn bodies_in_place_keep_no_placement() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Base"], "plane": "YZ"}));
    let f = s.doc.features.last().unwrap();
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Mirror { placements, .. } if placements.is_empty()), "{:?}", f.kind);
}

#[test]
fn a_position_not_captured_yet_is_refused() {
    let mut s = Session::default();
    let (_, occurrence) = moved_arm(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [5, 0, 0], "capture": false}));
    let e = s.execute("solid.mirror", &json!({"bodies": ["ArmBody"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e.contains("Capture Position"), "{e}");
}

#[test]
fn a_copy_goes_beside_its_source_in_that_component() {
    // Moved or in place, a component's mirrored body is a body of that component.
    for moved in [true, false] {
        let mut s = Session::default();
        let (component, occurrence) = moved_arm(&mut s);
        if !moved {
            run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "base_transform": solidcraft_doc::IDENTITY}));
        }
        let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"})));
        let st = s.model.state();
        assert_eq!(s.doc.model_body_component(st.body(&copy).unwrap()), component, "moved: {moved}");
        assert_box(world_box(&s, &copy), mirrored_yz(&s, "ArmBody"));
        // It stays there through a later feature on it.
        run(&mut s, "solid.move", json!({"bodies": [copy.clone()], "translate": [0, 0, 5]}));
        assert_eq!(s.doc.model_body_component(s.model.state().body(&copy).unwrap()), component, "moved: {moved}");
    }
}

/// Inserting the same file again reuses its body names; a mirror of the first insert's bodies
/// keeps mirroring them (their copies vanished: the names led to the second insert's components).
#[test]
fn inserting_the_same_file_again_keeps_the_mirrored_copies() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mirror-placed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("nested.step").to_string_lossy().replace('\\', "/");
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Outer"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 5, "body_name": "Plate"}));
    let inner = run(&mut s, "component.create", json!({"name": "Inner"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": inner, "axis": [0, 0, 1], "angle": "90 deg", "translate": [100, 0, 0]}));
    run(&mut s, "file.export", json!({"path": file}));

    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": file, "name": "A"}));
    let wanted: Vec<(Vec3, Vec3)> = ["Plate", "Block"].iter().map(|b| mirrored_yz(&s, b)).collect();
    let r = run(&mut s, "solid.mirror", json!({"bodies": ["Plate", "Block"], "plane": "YZ"}));
    let copies: Vec<String> = r["created_bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    run(&mut s, "solid.remove", json!({"bodies": ["Plate", "Block"]}));
    run(&mut s, "component.from_bodies", json!({"bodies": copies}));
    run(&mut s, "file.insert_step", json!({"path": file, "name": "B"}));
    let _ = std::fs::remove_dir_all(&dir);
    for r in &s.model.results {
        assert!(r.error.is_none(), "{}: {:?}", r.name, r.error);
    }
    for (copy, want) in copies.iter().zip(wanted) {
        assert_box(world_box(&s, copy), want);
    }
}

/// Moving an occurrence the mirror does not depend on leaves the mirror alone: before, any
/// occurrence move evaluated it again, and every later command paid for one more mirror.
#[test]
fn moving_an_unrelated_occurrence_does_not_evaluate_the_mirror_again() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [10, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [30, 0, 0], "body_name": "B"}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["A", "B"]}));
    let occurrences: Vec<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    for occurrence in &occurrences {
        run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    }
    assert_eq!(occurrences.len(), 2, "{:?}", s.doc.occurrences);
    let a = s.doc.body_frames(&s.model.state()).into_iter().find(|(name, ..)| name == "A").map(|(_, _, path, _)| path).unwrap();
    let (mine, other) = if a.contains(&occurrences[0]) { (occurrences[0], occurrences[1]) } else { (occurrences[1], occurrences[0]) };
    run(&mut s, "occurrence.move", json!({"occurrence": mine, "translate": [0, 5, 0]}));
    let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["A"], "plane": "YZ"})));
    for _ in 0..3 {
        run(&mut s, "occurrence.move", json!({"occurrence": other, "translate": [0, 0.1, 0]}));
        assert_eq!(s.model.last_recomputed, 0, "an unrelated move evaluated features again");
    }
    // Moving the mirrored body's own occurrence does evaluate it, and the copy follows.
    run(&mut s, "occurrence.move", json!({"occurrence": mine, "translate": [0, 1, 0]}));
    assert!(s.model.last_recomputed > 0);
    assert_box(world_box(&s, &copy), mirrored_yz(&s, "A"));
}

/// Two mirrored copies of overlapping bodies of a placed component intersect as their sources do.
#[test]
fn mirrored_copies_of_a_placed_component_intersect() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Pair", "grounded": false}));
    let occurrence = c["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0], "body_name": "P"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [15, 5, 5], "body_name": "Q"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "30 deg", "translate": [5, 20, 0]}));
    let r = run(&mut s, "solid.mirror", json!({"bodies": ["P", "Q"], "plane": "YZ"}));
    let copies: Vec<String> = r["created_bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    let i = run(&mut s, "inspect.interference", json!({}));
    let pair = i["interferences"].as_array().unwrap().iter().find(|x| x["a"] == copies[0].as_str() || x["b"] == copies[0].as_str()).cloned();
    let pair = pair.unwrap_or_else(|| panic!("{i}"));
    assert!((pair["volume_mm3"].as_f64().unwrap() - 125.0).abs() < 1e-6, "{i}");
    run(&mut s, "solid.combine", json!({"target": copies[0], "tools": [copies[1]], "operation": "intersect", "keep_tools": true}));
    let v = run(&mut s, "inspect.measure", json!({"bodies": [copies[0]]}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - 125.0).abs() < 1e-6, "{v}");
}

/// A saved placement that leads to another component (a stale or edited path) no longer shows the
/// mirrored body: the mirror reports that, instead of mirroring it where the other one is placed.
#[test]
fn a_placement_leading_to_another_component_is_reported_lost() {
    let mut s = Session::default();
    moved_arm(&mut s);
    let other = run(&mut s, "component.create", json!({"name": "Other"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "OtherBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": other, "translate": [-500, 0, 0]}));
    let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"})));
    let mirror = s.doc.features.last().unwrap().id;
    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(mirror)
        && let solidcraft_doc::FeatureKind::Mirror { placements, .. } = &mut f.kind
    {
        *placements = vec![vec![other]];
    }
    s.refresh();
    let e = s.model.result(mirror).and_then(|r| r.error.clone()).unwrap_or_else(|| panic!("mirrored at the wrong placement"));
    assert!(e.contains("no longer shows it"), "{e}");
    assert!(s.world_state().unwrap().body(&copy).is_none());
}

/// A carriage-like part (a bored block and a ring) placed once, free to move: its occurrence and
/// body names.
fn curved_part(s: &mut Session) -> (u64, Vec<String>) {
    let c = run(s, "component.create", json!({"name": "Carriage", "grounded": false}));
    run(s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [10, 5, 0], "body_name": "Block"}));
    run(s, "solid.cylinder", json!({"base": [20, 10, -1], "radius": 3, "height": 12, "operation": "cut", "targets": ["Block"]}));
    run(s, "solid.torus", json!({"center": [20, 10, 20], "major": 6, "minor": 2, "operation": "new", "body_name": "Ring"}));
    run(s, "component.activate", json!({"component": 0}));
    run(s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [0, 7, 3]}));
    (c["occurrence"].as_u64().unwrap(), vec!["Block".into(), "Ring".into()])
}

/// The shown bodies drawn, as a viewport does, and the tessellation that took.
fn drawn(s: &Session) -> f64 {
    let world = s.world_state().unwrap();
    let (_, work) = solidcraft_kernel::profile::capture(|| {
        for b in &world.bodies {
            b.mesh_in_place();
            b.display_plan();
            b.mesh();
        }
    });
    work.tessellate_ms
}

/// What the viewport shows is what a fresh evaluation of the design shows: where the triangles
/// are, which way they face and which faces and edges they belong to.
fn assert_as_evaluated_afresh(s: &Session) {
    let mut fresh = solidcraft_doc::Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&s.doc);
    assert!(fresh.results.iter().all(|r| r.error.is_none()));
    let (shown, want) = (s.world_state().unwrap(), solidcraft_doc::world_state(&s.doc, &fresh.state()).unwrap());
    assert_eq!(shown.bodies.len(), want.bodies.len());
    for (a, b) in shown.bodies.iter().zip(&want.bodies) {
        assert_eq!(a.name, b.name);
        let (x, y) = (a.mesh(), b.mesh());
        assert_eq!(x.triangles, y.triangles, "{}", a.name);
        assert_eq!(x.tri_face, y.tri_face, "{}", a.name);
        assert_eq!(x.edge_faces, y.edge_faces, "{}", a.name);
        assert_eq!(x.seams, y.seams, "{}", a.name);
        assert_eq!(x.positions.len(), y.positions.len(), "{}", a.name);
        assert!(x.edges.iter().flatten().zip(y.edges.iter().flatten()).all(|(p, q)| p.dist(*q) < 1e-7), "{}: edges", a.name);
        assert_same_surface(&x, &y, &a.name);
        // A plan's ties fall by the pose it was made at.
        let (x, y) = (a.plan_mesh().unwrap(), b.plan_mesh().unwrap());
        assert_eq!(x.triangles.len(), y.triangles.len(), "{}: plan", a.name);
        assert_same_surface(&x, &y, &a.name);
    }
}

/// Two meshes of one surface, facing the same way. Their points can differ: a revolved face is
/// turned by where it stands when it is made, which only moves where the surface is sampled.
fn assert_same_surface(x: &solidcraft_geom::Mesh, y: &solidcraft_geom::Mesh, name: &str) {
    let enclosed = |m: &solidcraft_geom::Mesh| {
        m.triangles.iter().fold((0.0, 0.0), |(v, s), t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            (v + a.dot(b.cross(c)) / 6.0, s + (b - a).cross(c - a).len() / 2.0)
        })
    };
    let ((v, s), (w, t)) = (enclosed(x), enclosed(y));
    assert!(v > 0.0 && (v - w).abs() < 1e-4 * w && (s - t).abs() < 1e-4 * t, "{name}: encloses {v}, {s} against {w}, {t}");
    let (a, b) = (x.bounds(), y.bounds());
    assert!(a.min.dist(b.min) < 0.05 && a.max.dist(b.max) < 0.05, "{name}: {a:?} against {b:?}");
}

/// Dragging a part with a mirrored copy moved the copy too, and every frame meshed the copy from
/// nothing: a design with a few dozen curved mirrored bodies dragged at a frame or two a second.
#[test]
fn dragging_a_mirrored_part_meshes_its_copies_once() {
    let mut s = Session::default();
    let (occurrence, bodies) = curved_part(&mut s);
    let first = run(&mut s, "solid.mirror", json!({"bodies": bodies, "plane": "XZ"}));
    // Mirrored again, as four carriages from one are: the source of these copies moves as well.
    run(&mut s, "solid.mirror", json!({"bodies": first["created_bodies"], "plane": "YZ"}));
    drawn(&s);
    for k in 1..=4 {
        let at = f64::from(k) * 3.5;
        run(&mut s, "occurrence.drag", json!({"occurrence": occurrence, "at": [0, 0, 0], "point": [1, at, 2], "continuous": true}));
        assert!(s.model.last_recomputed > 0, "the copies follow the part");
        assert_eq!(drawn(&s), 0.0, "frame {k}: the copies are drawn from triangles already made");
    }
    assert_as_evaluated_afresh(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_as_evaluated_afresh(&s);
}

/// What the viewport draws of a copy doesn't reach what the model reads: a later feature finds
/// the copy's own triangles, as it does in a design opened afresh.
#[test]
fn a_mirrored_copys_shared_triangles_are_display_only() {
    let mut s = Session::default();
    let (occurrence, bodies) = curved_part(&mut s);
    let r = run(&mut s, "solid.mirror", json!({"bodies": bodies, "plane": "XZ"}));
    run(&mut s, "occurrence.drag", json!({"occurrence": occurrence, "at": [0, 0, 0], "point": [0, 3, 0], "continuous": true}));
    drawn(&s);
    let (state, world) = (s.model.state(), s.world_state().unwrap());
    for copy in r["created_bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()) {
        assert!(world.body(copy).is_some_and(|b| b.cached_mesh().is_some()), "{copy} was drawn");
        assert!(state.body(copy).unwrap().cached_mesh().is_none(), "{copy}: the model's own mesh is its own");
    }
}

/// A source changed is mirrored from what it is now, not from the triangles of what it was.
#[test]
fn a_changed_source_gives_its_copy_new_triangles() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "side", "expression": "10 mm"}));
    let c = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": "side", "width": 10, "height": 10, "corner": [10, 0, 0], "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [0, 20, 0]}));
    let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "XZ"})));
    assert_box(world_box(&s, &copy), (Vec3::new(10.0, -30.0, 0.0), Vec3::new(20.0, -20.0, 10.0)));
    run(&mut s, "parameters.change", json!({"name": "side", "expression": "15 mm"}));
    assert_box(world_box(&s, &copy), (Vec3::new(10.0, -30.0, 0.0), Vec3::new(25.0, -20.0, 10.0)));
    assert_as_evaluated_afresh(&s);
}

/// Copies nothing builds on skip the search that readies their revolved faces for a boolean.
/// A feature added later that does build on them gets them readied, as a design opened with that
/// feature has them, whether or not they were mirrored first.
#[test]
fn a_cut_added_after_a_mirror_finds_its_copies_readied() {
    let cut = |s: &mut Session, copy: &str| {
        run(s, "solid.cylinder", json!({"base": [20, -17, 15], "radius": 3, "height": 12, "operation": "cut", "targets": [copy]}));
    };
    let mut s = Session::default();
    let (_, bodies) = curved_part(&mut s);
    let copies = run(&mut s, "solid.mirror", json!({"bodies": bodies, "plane": "XZ"}));
    let ring = copies["created_bodies"][1].as_str().unwrap().to_string();
    let evaluated = s.model.recomputed;
    cut(&mut s, &ring);
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    assert!(s.model.recomputed - evaluated >= 2, "the mirror is evaluated again with the cut");
    let measured = |s: &Session| {
        let v = run(&mut s.scratch(), "inspect.measure", json!({"bodies": [ring]}));
        v["total"]["volume_mm3"].as_f64().unwrap()
    };
    let volume = measured(&s);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(measured(&reopened), volume, "what evaluates here is what opens");
}

/// A part inserted after the mirror keeps its meshes while the mirror moves: evaluating the
/// insert again gives the same solids, and meshing them was as slow as meshing the copies.
#[test]
fn an_insert_after_a_mirror_keeps_its_meshes_through_a_drag() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mirror-insert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("insert.step").to_string_lossy().replace('\\', "/");
    let mut part = Session::default();
    run(&mut part, "solid.sphere", json!({"radius": 5}));
    run(&mut part, "file.export", json!({"path": file}));
    let mut s = Session::default();
    let (occurrence, bodies) = curved_part(&mut s);
    run(&mut s, "solid.mirror", json!({"bodies": bodies, "plane": "XZ"}));
    run(&mut s, "file.insert_step", json!({"path": file, "name": "After"}));
    let _ = std::fs::remove_dir_all(&dir);
    run(&mut s, "component.activate", json!({"component": 0}));
    drawn(&s);
    for k in 1..=3 {
        run(&mut s, "occurrence.drag", json!({"occurrence": occurrence, "at": [0, 0, 0], "point": [0, f64::from(k), 0], "continuous": true}));
        assert_eq!(drawn(&s), 0.0, "frame {k}");
    }
    assert_as_evaluated_afresh(&s);
}

/// The model of `s` against a fresh evaluation of its design: each body's name, volume, bounds
/// and reference mesh. Not the shown meshes: a copy's display triangles can tie differently by
/// the pose they were made at, with or without reuse (as in the drag test above).
fn assert_model_as_evaluated_afresh(s: &Session) {
    let mut fresh = solidcraft_doc::Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&s.doc);
    let errors: Vec<_> = fresh.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let (got, want) = (s.model.state(), fresh.state());
    assert_eq!(got.bodies.len(), want.bodies.len());
    for (a, b) in got.bodies.iter().zip(&want.bodies) {
        assert_eq!(a.name, b.name);
        let (va, vb) = (a.measure().unwrap().volume, b.measure().unwrap().volume);
        assert!((va - vb).abs() < 1e-6, "{}: {va} != {vb}", a.name);
        assert_eq!(a.mesh().triangles, b.mesh().triangles, "{}", a.name);
        let (ma, mb) = (a.mesh().bounds(), b.mesh().bounds());
        assert!(ma.min.dist(mb.min) < 1e-6 && ma.max.dist(mb.max) < 1e-6, "{}: {ma:?} != {mb:?}", a.name);
    }
}

/// Driving a joint evaluates a mirror of the part it moves again, and the features after it
/// only when they read its copy: a box, a sketch and its extrusion, and a cut into another
/// body are kept (#12139).
#[test]
fn a_joint_drive_evaluates_only_what_reads_the_mirrored_copy() {
    for dependent in [false, true] {
        let mut s = Session::default();
        moved_arm(&mut s);
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "revolute", "name": "Pan", "a": 0, "b": "Arm", "at": {"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]}}),
        );
        let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"})));
        run(&mut s, "solid.box", json!({"corner": [0, -100, 0], "length": 10, "width": 10, "height": 10, "body_name": "Later"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-100, -100], "p1": [-90, -90]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 4, "operation": "new"}));
        run(&mut s, "solid.box", json!({"corner": [2, -98, 5], "length": 2, "width": 2, "height": 10, "operation": "cut", "targets": ["Later"]}));
        if dependent {
            run(&mut s, "solid.move", json!({"bodies": [copy.clone()], "translate": [0, 0, 5]}));
        }
        for angle in [20, -35, 60] {
            run(&mut s, "joint.drive", json!({"joint": "Pan", "value": angle, "quiet": true}));
            let recomputed = s.model.last_recomputed + s.model.last_restored;
            if dependent {
                assert_eq!(recomputed, 2, "the mirror and the move of its copy at {angle}°");
            } else {
                assert_eq!(recomputed, 1, "only the mirror at {angle}°");
            }
            assert_box(world_box(&s, &copy), {
                let (lo, hi) = mirrored_yz(&s, "ArmBody");
                if dependent { (lo + Vec3::new(0., 0., 5.), hi + Vec3::new(0., 0., 5.)) } else { (lo, hi) }
            });
            assert_model_as_evaluated_afresh(&s);
        }
        for command in ["edit.undo", "edit.redo"] {
            run(&mut s, command, json!({}));
            assert_model_as_evaluated_afresh(&s);
        }
    }
}

/// A combined mirror inside the part a joint moves, of that part's own body picked where the part
/// is placed, reads nothing that moves relative to the part: driving the joint to a new angle
/// keeps it and the cut after it (#14271). The same mirror made in the root still follows each
/// pose of the part.
#[test]
fn a_joint_drive_keeps_a_combined_mirror_inside_the_part_it_moves() {
    for inside in [true, false] {
        let mut s = Session::default();
        let (component, occurrence) = moved_arm(&mut s);
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "revolute", "name": "Pan", "a": 0, "b": "Arm", "at": {"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]}}),
        );
        if inside {
            run(&mut s, "component.activate", json!({"component": component}));
        }
        // Bare picks of the active component's own bodies leave `placements` empty, so pass
        // `placements` explicitly here to keep exercising relative-frame caching (#14271).
        let params = if inside {
            json!({"bodies": ["ArmBody"], "plane": "YZ", "combine": true, "placements": [[occurrence]]})
        } else {
            json!({"bodies": ["ArmBody"], "plane": "YZ", "combine": true})
        };
        run(&mut s, "solid.mirror", params);
        let placed =
            s.doc.features.iter().any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Mirror { placements, .. } if !placements.is_empty()));
        assert!(placed, "the mirror keeps the placement it picked the body at");
        if inside {
            run(
                &mut s,
                "solid.box",
                json!({"corner": [12, 1, 2], "length": 2, "width": 2, "height": 10, "operation": "cut", "targets": ["ArmBody"]}),
            );
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        for angle in [20, -35, 60] {
            run(&mut s, "joint.drive", json!({"joint": "Pan", "value": angle, "quiet": true}));
            let recomputed = s.model.last_recomputed + s.model.last_restored;
            if inside {
                assert_eq!(recomputed, 0, "nothing in the arm at {angle}°");
            } else {
                assert_eq!(recomputed, 1, "the root's mirror at {angle}°");
            }
            assert_model_as_evaluated_afresh(&s);
        }
        for command in ["edit.undo", "edit.redo"] {
            run(&mut s, command, json!({}));
            assert_model_as_evaluated_afresh(&s);
        }
    }
}

/// A saved model's pose-only mirror was made at the pose the design had when it was saved: one
/// adopted for a design posed otherwise is evaluated again, not taken from the cache (#12139).
#[test]
fn an_adopted_model_mirrors_at_the_designs_own_pose() {
    let mut s = Session::default();
    moved_arm(&mut s);
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "revolute", "name": "Pan", "a": 0, "b": "Arm", "at": {"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]}}),
    );
    run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"}));
    run(&mut s, "solid.box", json!({"corner": [0, -100, 0], "length": 10, "width": 10, "height": 10, "body_name": "Later"}));
    let saved = s.model.saved(&s.doc).unwrap();
    run(&mut s, "joint.drive", json!({"joint": "Pan", "value": 40, "quiet": true}));
    // As opening installs it, before any evaluation; and once evaluated.
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
    assert_model_as_evaluated_afresh(&s);
    let before = s.model.recomputed;
    s.model.evaluate(&s.doc);
    assert_eq!(s.model.recomputed, before, "the adopted model is current");
    assert_model_as_evaluated_afresh(&s);
}

/// The copy where `s`'s design poses it: in the world shown, and in the mirror's own result
/// and in Later's (the feature after it, whose state holds the copy too) as a fresh evaluation
/// has them.
#[track_caller]
fn copy_at_the_designs_pose(s: &Session, copy: &str, lifted: bool, why: &str) {
    let (lo, hi) = mirrored_yz(s, "ArmBody");
    let lift = Vec3::new(0., 0., if lifted { 5. } else { 0. });
    assert_box(world_box(s, copy), (lo + lift, hi + lift));
    let mut fresh = solidcraft_doc::Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&s.doc);
    for name in ["Mirror1", "Lift", "Gap", "Later"] {
        let Some(id) = s.doc.find_feature(name).map(|f| f.id) else { continue };
        let at =
            |m: &solidcraft_doc::Model| m.result(id).unwrap().state.body(copy).unwrap_or_else(|| panic!("{why}: no copy at {name}")).mesh().bounds();
        let (got, want) = (at(&s.model), at(&fresh));
        assert!(got.min.dist(want.min) < 1e-6 && got.max.dist(want.max) < 1e-6, "{why}: the copy at {name} is {got:?}, want {want:?}");
    }
}

/// `saved` as another build wrote it: each feature's fingerprint that build's own way of
/// writing the same feature (here: every bit of it flipped).
fn fingerprinted_by_another_build(saved: &mut solidcraft_doc::SavedModel) {
    for f in saved.records["features"].as_array_mut().unwrap() {
        let fp = u64::from_str_radix(f["fingerprint"].as_str().unwrap(), 16).unwrap();
        f["fingerprint"] = json!(format!("{:016x}", !fp));
    }
}

/// [`an_adopted_model_mirrors_at_the_designs_own_pose`] for another build's model (decision
/// 100, reviews 1222rQ and 1222tG): its pose-only mirror saved without its pose digest (an
/// older writer) or with a stale one (the design driven since); the states all kept, or Gap's
/// or Lift's left out; with or without Lift, a move of the copy after the mirror (in place,
/// 5 up); the design driven since or not. The mirror is evaluated again at the design's pose,
/// a kept Lift too (it reads the copy), and a Lift left out is evaluated on the copy as it now
/// stands, so Lift, Gap and Later hold the copy where they now put it: at once, on an
/// evaluation that changes nothing, and saved and opened again. `another` false: this build's
/// own thinned model (`Model::adopt`), the same path main takes.
fn another_builds_model_mirrors_at_the_designs_own_pose(pose: &str, left_out: Option<&str>, lifted: bool, driven: bool, another: bool) {
    let why = format!("pose {pose}, left out {left_out:?}, the copy moved {lifted}, driven {driven}, another build {another}");
    let mut s = Session::default();
    moved_arm(&mut s);
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "revolute", "name": "Pan", "a": 0, "b": "Arm", "at": {"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]}}),
    );
    let copy = created(&run(&mut s, "solid.mirror", json!({"name": "Mirror1", "bodies": ["ArmBody"], "plane": "YZ"})));
    if lifted {
        run(&mut s, "solid.move", json!({"name": "Lift", "bodies": [copy.clone()], "translate": [0, 0, 5]}));
    }
    run(&mut s, "solid.box", json!({"name": "Gap", "corner": [0, -200, 0], "length": 5, "width": 5, "height": 5, "body_name": "Gap"}));
    run(&mut s, "solid.box", json!({"name": "Later", "corner": [0, -100, 0], "length": 10, "width": 10, "height": 10, "body_name": "Later"}));
    let mut saved = s.model.saved(&s.doc).unwrap();
    if another {
        fingerprinted_by_another_build(&mut saved);
    }
    let left_out_at = left_out.map(|name| s.doc.feature_index(s.doc.find_feature(name).unwrap().id).unwrap());
    for (i, f) in saved.records["features"].as_array_mut().unwrap().iter_mut().enumerate() {
        let f = f.as_object_mut().unwrap();
        if pose == "missing" {
            f.remove("pose");
        }
        if left_out_at == Some(i) {
            assert!(f.remove("state").is_some(), "{why}");
        }
    }
    if driven {
        let old = world_box(&s, &copy);
        run(&mut s, "joint.drive", json!({"joint": "Pan", "value": 40, "quiet": true}));
        assert!(world_box(&s, &copy).0.dist(old.0) > 1.0, "the copy moves with the pose");
    }
    s.model = if another {
        solidcraft_doc::Model::adopt_from_another_build(&s.doc, &saved).unwrap()
    } else {
        solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap()
    };
    copy_at_the_designs_pose(&s, &copy, lifted, &format!("at once, {why}"));
    assert_model_as_evaluated_afresh(&s);
    let before = s.model.recomputed;
    s.model.evaluate(&s.doc);
    assert_eq!(s.model.recomputed, before, "{why}: the adopted model is current");
    copy_at_the_designs_pose(&s, &copy, lifted, &format!("evaluated, {why}"));
    let again = s.model.saved(&s.doc).unwrap();
    s.model = solidcraft_doc::Model::adopt(&s.doc, &again).unwrap();
    assert_eq!(s.model.last_recomputed, 0, "{why}: saved and opened again");
    copy_at_the_designs_pose(&s, &copy, lifted, &format!("opened again, {why}"));
    assert_model_as_evaluated_afresh(&s);
}

#[test]
fn another_builds_model_with_a_stale_pose_mirrors_at_the_designs_own_pose() {
    another_builds_model_mirrors_at_the_designs_own_pose("stale", None, false, true, true);
}

#[test]
fn another_builds_model_without_a_pose_mirrors_at_the_designs_own_pose() {
    another_builds_model_mirrors_at_the_designs_own_pose("missing", None, false, true, true);
}

#[test]
fn another_builds_model_with_a_stale_pose_and_a_state_left_out_mirrors_at_the_designs_own_pose() {
    another_builds_model_mirrors_at_the_designs_own_pose("stale", Some("Gap"), false, true, true);
}

#[test]
fn another_builds_model_without_a_pose_and_with_a_state_left_out_mirrors_at_the_designs_own_pose() {
    another_builds_model_mirrors_at_the_designs_own_pose("missing", Some("Gap"), false, true, true);
}

/// A kept result that reads the changed copy (a move of it) is evaluated again, with an
/// unrelated state left out after it, which does not make what follows it evaluated again.
#[test]
fn another_builds_model_moves_the_copy_the_mirror_makes_again() {
    another_builds_model_mirrors_at_the_designs_own_pose("stale", Some("Gap"), true, true, true);
}

/// The move of the copy is itself the state left out (review 1222tG): it is evaluated on the
/// copy as it now stands, and the kept results after it are not given the unmoved copy back.
#[test]
fn another_builds_model_without_the_move_of_the_copy_lifts_it_where_the_mirror_puts_it() {
    another_builds_model_mirrors_at_the_designs_own_pose("missing", Some("Lift"), true, false, true);
}

/// The same, the design driven since it was saved.
#[test]
fn another_builds_model_without_the_move_of_the_copy_lifts_it_where_the_mirror_puts_it_after_a_drive() {
    another_builds_model_mirrors_at_the_designs_own_pose("missing", Some("Lift"), true, true, true);
}

/// The same through this build's own thinned model (`Model::adopt`, main's path; an upstream
/// fault before this change), the pose digest stale (the design driven since) or missing.
#[test]
fn a_thinned_model_without_the_move_of_the_copy_lifts_it_where_the_mirror_puts_it() {
    another_builds_model_mirrors_at_the_designs_own_pose("stale", Some("Lift"), true, true, false);
    another_builds_model_mirrors_at_the_designs_own_pose("missing", Some("Lift"), true, false, false);
}

/// The control: another build's model saved at the pose the design has is taken as it is.
#[test]
fn another_builds_model_at_the_saved_pose_evaluates_nothing() {
    let mut s = Session::default();
    moved_arm(&mut s);
    let copy = created(&run(&mut s, "solid.mirror", json!({"name": "Mirror1", "bodies": ["ArmBody"], "plane": "YZ"})));
    run(&mut s, "solid.box", json!({"name": "Later", "corner": [0, -100, 0], "length": 10, "width": 10, "height": 10, "body_name": "Later"}));
    let mut saved = s.model.saved(&s.doc).unwrap();
    fingerprinted_by_another_build(&mut saved);
    s.model = solidcraft_doc::Model::adopt_from_another_build(&s.doc, &saved).unwrap();
    assert_eq!(s.model.last_recomputed, 0, "opening evaluated features again");
    copy_at_the_designs_pose(&s, &copy, false, "at the saved pose");
    let before = s.model.recomputed;
    s.model.evaluate(&s.doc);
    assert_eq!(s.model.recomputed, before, "the adopted model is current");
    assert_model_as_evaluated_afresh(&s);
}

/// A saved model opened at the pose it was saved at is taken as it is: the pose-only mirror and
/// every feature after it keep their saved results. Before, opening evaluated the mirror again and
/// every feature after it, so a design with a mirror of a placed part early in its timeline
/// took as long to open as without a saved model. A model saved without the pose (an older file)
/// still evaluates the mirror again.
#[test]
fn an_adopted_model_at_the_saved_pose_evaluates_nothing() {
    let mut s = Session::default();
    moved_arm(&mut s);
    let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"})));
    run(&mut s, "solid.box", json!({"corner": [0, -100, 0], "length": 10, "width": 10, "height": 10, "body_name": "Later"}));
    run(&mut s, "solid.hole", json!({"position": [5, -95, 10], "diameter": 4, "depth": 5}));
    let saved = s.model.saved(&s.doc).unwrap();
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
    assert_eq!(s.model.last_recomputed, 0, "opening evaluated features again");
    assert!(s.model.is_current(&s.doc));
    assert_box(world_box(&s, &copy), mirrored_yz(&s, "ArmBody"));
    let before = s.model.recomputed;
    s.model.evaluate(&s.doc);
    assert_eq!(s.model.recomputed, before, "the adopted model is current");

    let mut older = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    for f in older.records["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("pose");
    }
    s.model = solidcraft_doc::Model::adopt(&s.doc, &older).unwrap();
    assert!(s.model.last_recomputed > 0, "a model saved without the pose evaluates the mirror again");
    assert_model_as_evaluated_afresh(&s);
}

/// A cut revolved about an edge of a mirrored copy turns about it where the copy now is, when
/// a joint drive moves the copy: the axis is a pick of the model, not a body by name (#12139).
/// (Not checked against a fresh evaluation: one without the cache finds no edge at the pick.)
#[test]
fn a_revolve_about_a_mirrored_copys_edge_follows_a_joint_drive() {
    let mut s = Session::default();
    moved_arm(&mut s);
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "revolute", "name": "Pan", "a": 0, "b": "Arm", "at": {"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]}}),
    );
    let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"})));
    // An edge of the copy along X, on its lowest Y and Z.
    let (lo, hi) = world_box(&s, &copy);
    let edge = [(lo.x + hi.x) / 2., lo.y, lo.z];
    let (x, y) = (edge[0], lo.y - 30.);
    run(&mut s, "solid.box", json!({"corner": [x - 50., y - 30., -40], "length": 100, "width": 60, "height": 80, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x - 5., y], "p1": [x + 5., y + 10.]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": {"edge": edge}, "angle": "360 deg", "operation": "cut", "targets": ["Block"]}));
    let block = |s: &Session| s.model.state().body("Block").unwrap().mesh().positions.clone();
    let before = block(&s);
    for angle in [5, -5] {
        run(&mut s, "joint.drive", json!({"joint": "Pan", "value": angle, "quiet": true}));
        assert_eq!(s.model.last_recomputed + s.model.last_restored, 2, "the mirror and the revolve at {angle}°");
        let after = block(&s);
        assert_ne!(after, before, "the cut turned about the old axis at {angle}°");
    }
}

/// An assembly with an unrelated component owning `Bolt` and a component `Part` owning `Bolt (2)`
/// placed at two root occurrences (`Part:1` and `Part:2`). Returns `(other_occ, occ1, occ2)`.
fn shared_body_two_occurrences(s: &mut Session) -> (u64, u64, u64) {
    let other = run(s, "component.create", json!({"name": "Other"}))["occurrence"].as_u64().unwrap();
    run(s, "solid.box", json!({"corner": [100, 0, 0], "length": 4, "width": 4, "height": 4, "body_name": "Bolt"}));
    run(s, "component.activate", json!({"component": 0}));
    let part = run(s, "component.create", json!({"name": "Part", "grounded": false}));
    let (comp, occ1) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
    run(s, "solid.box", json!({"corner": [10, 0, 0], "length": 8, "width": 6, "height": 4, "body_name": "Bolt (2)"}));
    run(s, "component.activate", json!({"component": 0}));
    run(s, "occurrence.move", json!({"occurrence": occ1, "translate": [20, 10, 0]}));
    let occ2 = run(s, "occurrence.copy", json!({"component": comp, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    let world = s.world_state().unwrap();
    assert!(world.body("Bolt (2)").is_some(), "first placement world name");
    assert!(world.body("Bolt (2) (Part:2)").is_some(), "second placement world name");
    (other, occ1, occ2)
}

#[test]
fn mirror_refuses_duplicate_bare_body_name_across_occurrences() {
    let mut s = Session::default();
    shared_body_two_occurrences(&mut s);
    let e = s.execute("solid.mirror", &json!({"bodies": ["Bolt (2)", "Bolt (2)"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e.contains("Bolt (2) (Part:1)") && e.contains("Bolt (2) (Part:2)") && e.contains("placements"), "{e}");
    let e2 = s.execute("solid.mirror", &json!({"bodies": ["Bolt (2)", "Bolt (2) (Part:1)"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e2.contains("Bolt (2) (Part:1)") && e2.contains("Bolt (2) (Part:2)"), "{e2}");
    let e3 = s
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Bolt (2)", "Bolt (2)"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}))
        .unwrap_err()
        .to_string();
    assert!(e3.contains("Bolt (2) (Part:1)") && e3.contains("Bolt (2) (Part:2)"), "{e3}");
}

#[test]
fn mirror_warns_when_bare_name_picks_first_of_multiple_occurrences() {
    let mut s = Session::default();
    shared_body_two_occurrences(&mut s);
    let r = run(&mut s, "solid.mirror", json!({"bodies": ["Bolt (2)"], "plane": "YZ"}));
    let warning = r["warning"].as_str().unwrap_or("");
    assert!(warning.contains("Bolt (2) (Part:1)") && warning.contains("Bolt (2) (Part:2)") && warning.contains("Part:1"), "{r}");
    let copy = created(&r);
    assert_box(world_box(&s, &copy), mirrored_yz(&s, "Bolt (2)"));
}

#[test]
fn mirror_accepts_qualified_occurrence_names_for_first_and_second_placements() {
    let mut s = Session::default();
    shared_body_two_occurrences(&mut s);
    let r1 = run(&mut s, "solid.mirror", json!({"bodies": ["Bolt (2) (Part:1)"], "plane": "YZ"}));
    assert!(r1["warning"].is_null(), "{r1}");
    assert_box(world_box(&s, &created(&r1)), mirrored_yz(&s, "Bolt (2)"));

    let r2 = run(&mut s, "solid.mirror", json!({"bodies": ["Bolt (2) (Part:2)"], "plane": "YZ"}));
    assert!(r2["warning"].is_null(), "{r2}");
    assert_box(world_box(&s, &created(&r2)), mirrored_yz(&s, "Bolt (2) (Part:2)"));

    let mut both = Session::default();
    shared_body_two_occurrences(&mut both);
    let r = run(&mut both, "solid.mirror", json!({"bodies": ["Bolt (2) (Part:1)", "Bolt (2) (Part:2)"], "plane": "YZ"}));
    assert!(r["warning"].is_null(), "{r}");
    let copies: Vec<String> = r["created_bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert_eq!(copies.len(), 2, "{r}");
    assert_box(world_box(&both, &copies[0]), mirrored_yz(&both, "Bolt (2)"));
    assert_box(world_box(&both, &copies[1]), mirrored_yz(&both, "Bolt (2) (Part:2)"));

    let p = run(&mut both, "solid.pattern.rectangular", json!({"bodies": ["Bolt (2) (Part:1)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 20}));
    assert!(p["warning"].is_null(), "{p}");
}

#[test]
fn mirror_accepts_explicit_placements_and_refuses_invalid_ones() {
    let mut s = Session::default();
    let (other, occ1, occ2) = shared_body_two_occurrences(&mut s);

    // Mirror only the second occurrence via bare body name + explicit placements.
    let r = run(&mut s, "solid.mirror", json!({"bodies": ["Bolt (2)"], "placements": [[occ2]], "plane": "YZ"}));
    assert!(r["warning"].is_null(), "{r}");
    assert_box(world_box(&s, &created(&r)), mirrored_yz(&s, "Bolt (2) (Part:2)"));

    // Mirror both occurrences in one feature via repeated bare name + distinct placements.
    let mut both = Session::default();
    let (_, b_occ1, b_occ2) = shared_body_two_occurrences(&mut both);
    let r = run(&mut both, "solid.mirror", json!({"bodies": ["Bolt (2)", "Bolt (2)"], "placements": [[b_occ1], [b_occ2]], "plane": "YZ"}));
    assert!(r["warning"].is_null(), "{r}");
    let copies: Vec<String> = r["created_bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert_eq!(copies.len(), 2, "{r}");
    assert_box(world_box(&both, &copies[0]), mirrored_yz(&both, "Bolt (2)"));
    assert_box(world_box(&both, &copies[1]), mirrored_yz(&both, "Bolt (2) (Part:2)"));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&both.doc.to_json()).unwrap());
    assert_box(world_box(&reopened, &copies[0]), mirrored_yz(&reopened, "Bolt (2)"));
    assert_box(world_box(&reopened, &copies[1]), mirrored_yz(&reopened, "Bolt (2) (Part:2)"));

    // Invalid placement specifications are refused without mutating the design.
    let before = s.doc.features.len();
    for bad_call in [
        json!({"bodies": ["Bolt (2)"], "placements": [[occ1], [occ2]], "plane": "YZ"}),
        json!({"bodies": ["Bolt (2)"], "placements": [[999_999]], "plane": "YZ"}),
        json!({"bodies": ["Bolt (2)"], "placements": [[other]], "plane": "YZ"}),
        json!({"bodies": ["Bolt (2)", "Bolt (2)"], "placements": [[occ1], [occ1]], "plane": "YZ"}),
        json!({"bodies": ["Bolt (2) (Part:2)"], "placements": [[occ1]], "plane": "YZ"}),
        json!({"features": ["Box1"], "placements": [[occ1]], "plane": "YZ"}),
    ] {
        assert!(s.execute("solid.mirror", &bad_call).is_err(), "{bad_call}");
        assert_eq!(s.doc.features.len(), before, "{bad_call}");
    }

    // An uncaptured move on the explicitly targeted placement is refused.
    run(&mut s, "occurrence.move", json!({"occurrence": occ2, "translate": [0, 5, 0], "capture": false}));
    let e = s.execute("solid.mirror", &json!({"bodies": ["Bolt (2)"], "placements": [[occ2]], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e.contains("Capture Position"), "{e}");
}

#[test]
fn mirror_refuses_duplicate_single_placement_and_root_bodies() {
    // Root body with no occurrences in the design.
    let mut root = Session::default();
    run(&mut root, "solid.box", json!({"corner": [10, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Base"}));
    let e = root.execute("solid.mirror", &json!({"bodies": ["Base", "Base"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e.contains("listed more than once"), "{e}");
    let ep = root
        .execute("solid.pattern.rectangular", &json!({"bodies": ["Base", "Base"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}))
        .unwrap_err()
        .to_string();
    assert!(ep.contains("listed more than once"), "{ep}");

    // Single-occurrence component body (`Other:1` owning `Bolt`).
    let mut s = Session::default();
    shared_body_two_occurrences(&mut s);
    let e1 = s.execute("solid.mirror", &json!({"bodies": ["Bolt", "Bolt"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e1.contains("listed more than once"), "{e1}");
    let e2 = s.execute("solid.mirror", &json!({"bodies": ["Bolt", "Bolt (Other:1)"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e2.contains("listed more than once"), "{e2}");
}

#[test]
fn mirror_warns_for_bare_pick_even_when_another_placement_is_qualified() {
    let mut s = Session::default();
    shared_body_two_occurrences(&mut s);
    let r = run(&mut s, "solid.mirror", json!({"bodies": ["Bolt (2)", "Bolt (2) (Part:2)"], "plane": "YZ"}));
    let warning = r["warning"].as_str().unwrap_or("");
    assert!(warning.contains("Bolt (2) (Part:1)") && warning.contains("Bolt (2) (Part:2)") && warning.contains("Part:1"), "{r}");
    let copies: Vec<String> = r["created_bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert_eq!(copies.len(), 2, "{r}");
    assert_box(world_box(&s, &copies[0]), mirrored_yz(&s, "Bolt (2)"));
    assert_box(world_box(&s, &copies[1]), mirrored_yz(&s, "Bolt (2) (Part:2)"));
}

/// An explicit placement on a mirror must not fall back to a same-named body in the root component
/// (neither a plain root body nor an unrelated root pattern copy).
#[test]
fn mirror_explicit_placement_is_not_shadowed_by_same_named_root_body() {
    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "SubAsm", "grounded": false}));
    let occ = sub["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 20, 0]}));

    run(&mut s, "solid.box", json!({"corner": [10, -30, 0], "length": 10, "width": 10, "height": 10, "body_name": "Clamp"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Clamp"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25}));

    let mirror = run(&mut s, "solid.mirror", json!({"bodies": ["Pin"], "plane": "YZ"}))["feature"].as_u64().unwrap();
    assert!(s.model.result(mirror).unwrap().error.is_none());

    // 1) Plain root body paired with `[occ]` must be reported lost instead of mirroring root Clamp.
    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(mirror)
        && let solidcraft_doc::FeatureKind::Mirror { bodies, placements, .. } = &mut f.kind
    {
        *bodies = vec!["Clamp".into()];
        *placements = vec![vec![occ]];
    }
    s.refresh();
    let err_root = s.model.result(mirror).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_root.contains("no longer shows it"), "plain root body must not shadow explicit placement: {err_root:?}");

    // 2) Unrelated root pattern copy paired with `[occ]` must also be reported lost.
    if let Some(f) = std::sync::Arc::make_mut(&mut s.doc).feature_mut(mirror)
        && let solidcraft_doc::FeatureKind::Mirror { bodies, placements, .. } = &mut f.kind
    {
        *bodies = vec!["Clamp (2)".into()];
        *placements = vec![vec![occ]];
    }
    s.refresh();
    let err_copy = s.model.result(mirror).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_copy.contains("no longer shows it"), "root pattern copy must not shadow explicit placement: {err_copy:?}");
}

/// A Thicken that cuts or joins builds its slab from the mirrored copy of a sheet in a part a
/// joint turns: driving the joint moves the copy (a pose-only mirror), so the Thicken is evaluated
/// again and meets its target where the copy now is. The sheet is 10 × 10 at x 10…20, y 0…10 in
/// the part, its copy at x -20…-10 over the root's 10 × 10 × 5 block (z -5…0). Thickened 2 mm
/// down, the cut leaves 500 - 200 = 300; 2 mm up, the join makes 700. Turned 90° about z, the
/// sheet is at x -10…0, y 10…20 and its copy at x 0…10, y 10…20, clear of the block, which keeps
/// its 500 (a cut) or holds its own 500 beside the 200 slab (a join). Only the mirror and the
/// Thicken are evaluated again; a Thicken kept from before would leave the slab where the copy was.
#[test]
fn a_thicken_of_a_mirrored_sheet_follows_a_joint_drive() {
    for (operation, thickness, at_rest, turned) in [("cut", -2, 300.0, 500.0), ("join", 2, 700.0, 700.0)] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sheet sketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "Sheet sketch", "body_name": "Sheet"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "revolute", "name": "Pan", "a": 0, "b": "Arm", "at": {"occurrence": 0, "point": [0, 0, 0], "z": [0, 0, 1]}}),
        );
        let copy = created(&run(&mut s, "solid.mirror", json!({"bodies": ["Sheet"], "plane": "YZ"})));
        run(&mut s, "solid.box", json!({"corner": [-20, 0, -5], "length": 10, "width": 10, "height": 5, "body_name": "Block"}));
        run(&mut s, "surface.thicken", json!({"bodies": [copy], "thickness": thickness, "operation": operation, "targets": ["Block"]}));
        let volume = |s: &Session| s.world_state().unwrap().body("Block").unwrap().measure().unwrap().volume;
        assert!((volume(&s) - at_rest).abs() < 1e-6, "{operation} at rest: {}", volume(&s));
        run(&mut s, "joint.drive", json!({"joint": "Pan", "value": 90, "quiet": true}));
        assert_eq!(s.model.last_recomputed + s.model.last_restored, 2, "the mirror and the {operation} Thicken at 90°");
        assert!((volume(&s) - turned).abs() < 1e-6, "{operation} at 90°: {}", volume(&s));
        assert_model_as_evaluated_afresh(&s);
        run(&mut s, "joint.drive", json!({"joint": "Pan", "value": 0, "quiet": true}));
        assert!((volume(&s) - at_rest).abs() < 1e-6, "{operation} back at 0°: {}", volume(&s));
        assert_model_as_evaluated_afresh(&s);
    }
}

/// The world boxes of every body, each `[min x, min y, max x, max y]` in whole micrometres, sorted.
fn plan_boxes(s: &Session) -> Vec<[i64; 4]> {
    let um = |x: f64| (x * 1000.0).round() as i64;
    let mut boxes: Vec<[i64; 4]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let b = b.mesh().bounds();
            [um(b.min.x), um(b.min.y), um(b.max.x), um(b.max.y)]
        })
        .collect();
    boxes.sort_unstable();
    boxes
}

/// A body of a component patterned or mirrored while that component is active, in a design where
/// a part was moved before: the copies are bodies of the component, so a second placement of it
/// shows them too. Before, they stayed at the first placement alone, without a word, though the
/// same steps with nothing moved gave both placements all of them. The seed is a 10 x 6 x 4 mm box
/// at x 10 to 20, y 0 to 6 in its component; the second placement stands 100 mm further along y.
#[test]
fn every_placement_shows_the_copies_made_inside_a_component() {
    let boxes: [(&str, &[[i64; 4]]); 3] = [
        ("solid.pattern.circular", &[[10, 0, 20, 6], [-6, 10, 0, 20], [-20, -6, -10, 0], [0, -20, 6, -10]]),
        ("solid.pattern.rectangular", &[[10, 0, 20, 6], [30, 0, 40, 6], [50, 0, 60, 6]]),
        ("solid.mirror", &[[10, 0, 20, 6], [-20, 0, -10, 6]]),
    ];
    for (command, local) in boxes {
        for (itself, copied_first) in [(false, false), (true, false), (false, true), (true, true)] {
            let what = format!("{command}, the component itself moved: {itself}, placed again before: {copied_first}");
            let mut s = Session::default();
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 10, "width": 6, "height": 4, "body_name": "Seed"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let moved = if itself { part.clone() } else { run(&mut s, "component.create", json!({"name": "Other", "grounded": false})) };
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "occurrence.move", json!({"occurrence": moved["occurrence"], "translate": [30, 5, 0]}));
            let again = json!({"component": part["component"], "translate": [0, 100, 0]});
            if copied_first {
                run(&mut s, "occurrence.copy", again.clone());
            }
            // Where the component stands, as commands take points: in the world.
            let (x, y) = if itself { (30, 5) } else { (0, 0) };
            let params = match command {
                "solid.pattern.circular" => {
                    json!({"bodies": ["Seed"], "count": 4, "angle": "360 deg", "axis": {"origin": [x, y, 0], "dir": [0, 0, 1]}})
                }
                "solid.pattern.rectangular" => json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}),
                _ => json!({"bodies": ["Seed"], "plane": {"origin": [x, y, 0], "normal": [1, 0, 0]}}),
            };
            run(&mut s, "component.activate", json!({"component": part["component"]}));
            let r = run(&mut s, command, params);
            assert!(r["warning"].is_null(), "{what}: {r}");
            run(&mut s, "component.activate", json!({"component": 0}));
            if !copied_first {
                run(&mut s, "occurrence.copy", again);
            }
            let mut want: Vec<[i64; 4]> = [0, 100]
                .iter()
                .flat_map(|up| local.iter().map(move |b| [b[0] + x, b[1] + y + up, b[2] + x, b[3] + y + up].map(|v| v * 1000)))
                .collect();
            want.sort_unstable();
            assert_eq!(plan_boxes(&s), want, "{what}");
            let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert_eq!(plan_boxes(&reopened), want, "{what}, reopened");
        }
    }
}

/// The same for a body made at the top of the design and moved into the component, as an imported
/// one is: once there it is the component's own.
#[test]
fn every_placement_shows_the_copies_of_a_body_moved_into_the_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 10, "width": 6, "height": 4, "body_name": "Seed"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [30, 5, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Seed"], "component": "Part"}));
    run(&mut s, "component.activate", json!({"component": part["component"]}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": part["component"], "translate": [0, 100, 0]}));
    // The seed stayed where it was in the world.
    let mut want: Vec<[i64; 4]> = [0, 100].iter().flat_map(|y| [10, 30, 50].map(|x| [x, *y, x + 10, y + 6].map(|v| v * 1000))).collect();
    want.sort_unstable();
    assert_eq!(plan_boxes(&s), want);
}

/// A body picked at another placement than the active one is still copied at that placement alone,
/// and a pattern saved with its placement keeps it when it is edited.
#[test]
fn a_placement_picked_or_saved_keeps_the_copies_there() {
    let placements = |s: &Session| match &s.doc.features.last().unwrap().kind {
        solidcraft_doc::FeatureKind::Pattern { placements, .. } | solidcraft_doc::FeatureKind::Mirror { placements, .. } => placements.clone(),
        other => panic!("{other:?}"),
    };
    let part_twice = |s: &mut Session| {
        let part = run(s, "component.create", json!({"name": "Part", "grounded": false}));
        run(s, "solid.box", json!({"corner": [10, 0, 0], "length": 10, "width": 6, "height": 4, "body_name": "Seed"}));
        run(s, "component.activate", json!({"component": 0}));
        let second = run(s, "occurrence.copy", json!({"component": part["component"], "translate": [0, 100, 0]}))["occurrence"].as_u64().unwrap();
        run(s, "component.activate", json!({"component": part["component"]}));
        (part["occurrence"].as_u64().unwrap(), second)
    };
    let mut s = Session::default();
    let (_, second) = part_twice(&mut s);
    run(&mut s, "solid.mirror", json!({"bodies": ["Seed (Part:2)"], "plane": "YZ"}));
    assert_eq!(placements(&s), [vec![second]]);
    assert_eq!(plan_boxes(&s).len(), 3, "both seeds and one copy");

    let mut s = Session::default();
    let (first, _) = part_twice(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "Row"}));
    assert_eq!(plan_boxes(&s).len(), 4, "both placements show the seed and its copy");
    // As earlier versions saved it.
    if let Some(solidcraft_doc::FeatureKind::Pattern { placements, .. }) = s.doc_mut().features.last_mut().map(|f| &mut f.kind) {
        *placements = vec![vec![first]];
    }
    s.refresh();
    assert_eq!(plan_boxes(&s).len(), 3, "the copy at the first placement alone");
    let params = json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
    run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": params}));
    assert_eq!(placements(&s), [vec![first]]);
    assert_eq!(plan_boxes(&s).len(), 4, "both seeds and two copies");
    // A copy picked to skip in the edit's preview is one the edit has.
    let row = s.doc.features.last().unwrap().id;
    let mut params = json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
    let markers = s.pattern_marker_info_for_edit("solid.pattern.rectangular", &params, Some(row)).unwrap().markers;
    assert_eq!(markers.len(), 2);
    params["skip_members"] = json!([markers[0].member]);
    run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": params}));
    assert_eq!(placements(&s), [vec![first]]);
    assert_eq!(plan_boxes(&s).len(), 3, "both seeds and the copy not skipped");
}

/// The copies are made at the component's second placement, turned 90 degrees about z and 200 mm
/// along x, while that one is active: a point (x, y) of the component stands at (200 - y, x) there.
/// The first placement shows the same copies in its own frame.
#[test]
fn copies_made_at_a_turned_second_placement_show_at_the_first() {
    let commands: [(&str, Value, &[[i64; 4]]); 3] = [
        (
            "solid.pattern.circular",
            json!({"count": 4, "angle": "360 deg", "axis": {"origin": [200, 0, 0], "dir": [0, 0, 1]}}),
            &[[10, 0, 20, 6], [-6, 10, 0, 20], [-20, -6, -10, 0], [0, -20, 6, -10]],
        ),
        ("solid.pattern.rectangular", json!({"dir1": [0, 1, 0], "count1": 3, "spacing1": 20}), &[[10, 0, 20, 6], [30, 0, 40, 6], [50, 0, 60, 6]]),
        ("solid.mirror", json!({"plane": {"origin": [200, 0, 0], "normal": [0, 1, 0]}}), &[[10, 0, 20, 6], [-20, 0, -10, 6]]),
    ];
    for (command, mut params, local) in commands {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 10, "width": 6, "height": 4, "body_name": "Seed"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let second = run(&mut s, "occurrence.copy", json!({"component": part["component"], "translate": [0, 100, 0]}))["occurrence"].clone();
        run(&mut s, "occurrence.move", json!({"occurrence": second, "to_matrix": [0, -1, 0, 200, 1, 0, 0, 0, 0, 0, 1, 0]}));
        run(&mut s, "component.activate", json!({"component": part["component"], "occurrence": second, "path": [second]}));
        params["bodies"] = json!(["Seed (Part:2)"]);
        run(&mut s, command, params);
        let turned = |b: &[i64; 4]| [200 - b[3], b[0], 200 - b[1], b[2]];
        let mut want: Vec<[i64; 4]> = local.iter().flat_map(|b| [*b, turned(b)]).map(|b| b.map(|v| v * 1000)).collect();
        want.sort_unstable();
        assert_eq!(plan_boxes(&s), want, "{command}");
    }
}
