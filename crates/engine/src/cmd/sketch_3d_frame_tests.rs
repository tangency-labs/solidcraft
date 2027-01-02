use crate::Session;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::WireSpace;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn near(actual: Vec3, expected: Vec3) {
    assert!(actual.dist(expected) < 1e-7, "{actual:?} != {expected:?}");
}

fn second_frame() -> (Session, u64, u64, u64) {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name":"Wire owner"}));
    let component = c["component"].as_u64().unwrap();
    let first = c["occurrence"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":first}))["occurrence"].as_u64().unwrap();
    // One rigid transform: (x,y,z) -> (20-y,30+x,40+z), independent of implementation math.
    run(&mut s, "occurrence.move", json!({"occurrence":second,"axis":[0,0,1],"angle":"90 deg","translate":[20,30,40]}));
    run(&mut s, "component.activate", json!({"component":component,"occurrence":second,"path":[second]}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Space path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    (s, component, first, second)
}

/// Parallel to an origin axis runs along it, and Perpendicular to it runs square to it, for the
/// design's axes also in a component turned by 90°, whichever of the two is picked first (#39709).
#[test]
fn a_3d_line_is_parallel_or_square_to_an_origin_axis() {
    for (i, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
        for axis_first in [false, true] {
            for cmd in ["sketch.constraint.parallel", "sketch.constraint.perpendicular"] {
                let (mut s, ..) = second_frame();
                let sketch = s.active_sketch.unwrap();
                let line = run(&mut s, "sketch.line3d", json!({"points":[[17,32,45],[21,37,52]]}))["curves"][0].as_str().unwrap().to_string();
                let (a, b) = (json!(line), json!({"axis": axis}));
                let (a, b) = if axis_first { (b, a) } else { (a, b) };
                run(&mut s, cmd, json!({"a": a, "b": b}));
                let world = s.world_state().unwrap();
                let sk = &world.sketch(sketch).unwrap().sketch;
                let fit = &sk.wires[sk.wire_index(&line).unwrap()].fit;
                let d = fit[1] - fit[0];
                let along = [d.x, d.y, d.z][i].abs() / d.dist(Vec3::ZERO);
                let expected = if cmd == "sketch.constraint.parallel" { 1.0 } else { 0.0 };
                assert!((along - expected).abs() < 1e-7, "{cmd} {axis}: {d:?}");
            }
        }
    }
}

/// In a component turned by 30° about Z, only the Z axis lies along one of the component's own:
/// X is refused with the reason, and the line stays as it was (#39709).
#[test]
fn an_origin_axis_askew_to_the_component_is_refused_with_the_reason() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name":"Askew"}));
    let (component, occurrence) = (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap());
    // The first part of a design is grounded when it is made.
    run(&mut s, "occurrence.ground", json!({"occurrence":occurrence,"grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"axis":[0,0,1],"angle":"30 deg","translate":[5,6,7]}));
    run(&mut s, "component.activate", json!({"component":component,"occurrence":occurrence,"path":[occurrence]}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Askew path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let line = run(&mut s, "sketch.line3d", json!({"points":[[17,32,45],[21,37,52]]}))["curves"][0].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let said = s.execute("sketch.constraint.parallel", &json!({"a": line, "b": {"axis": "X"}})).unwrap_err().to_string();
    assert!(said.contains("none of its own axes"), "{said}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "sketch.constraint.parallel", json!({"a": line, "b": {"axis": "Z"}}));
}

#[test]
fn wire_frame_second_occurrence_world_inputs_move_and_reopen() {
    let (mut s, component, first, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.line3d", json!({"points":[[17,32,45],[17,32,55],[14,32,55]]}));
    let a = r["curves"][0].as_str().unwrap().to_string();
    let b = r["curves"][1].as_str().unwrap().to_string();
    let spline = run(&mut s, "sketch.spline3d", json!({"points":[[14,32,55],[12,34,56],[10,35,58]]}))["curves"][0].as_str().unwrap().to_string();
    let point = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    let sk = s.doc.sketch(sketch).unwrap();
    for w in &sk.wires {
        assert_eq!(w.space, WireSpace::Component);
    }
    near(sk.wires[sk.wire_index(&a).unwrap()].fit[0], Vec3::new(2.0, 3.0, 5.0));
    near(sk.wires[sk.wire_index(&point).unwrap()].fit[0], Vec3::new(2.0, 3.0, 5.0));
    let world = s.world_state().unwrap();
    let ws = &world.sketch(sketch).unwrap().sketch;
    let sw = &ws.wires[ws.wire_index(&spline).unwrap()];
    near(sw.fit[0], Vec3::new(14.0, 32.0, 55.0));
    near(sw.pts[0], sw.fit[0]);
    near(*sw.pts.last().unwrap(), Vec3::new(10.0, 35.0, 58.0));
    let before = s.doc.to_json();
    let moved = run(&mut s, "sketch.move3d", json!({"wire":a,"index":1,"by":[1,0,0]}));
    assert_eq!(moved["moved"], 2);
    let sk = s.doc.sketch(sketch).unwrap();
    near(sk.wires[sk.wire_index(&a).unwrap()].fit[1], Vec3::new(2.0, 2.0, 15.0));
    near(sk.wires[sk.wire_index(&b).unwrap()].fit[0], Vec3::new(2.0, 2.0, 15.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "sketch.move3d", json!({"wire":point,"to":[18,33,46]}));
    near(s.doc.sketch(sketch).unwrap().wires.iter().find(|w| w.id == point).unwrap().fit[0], Vec3::new(3.0, 2.0, 6.0));
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires, s.doc.sketch(sketch).unwrap().wires);
    // Same definition at the first placement has the local geometry; selected second is exact.
    run(&mut s, "component.activate", json!({"component":component,"occurrence":first,"path":[first]}));
    near(s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == point).unwrap().fit[0], Vec3::new(3.0, 2.0, 6.0));
    run(&mut s, "component.activate", json!({"component":component,"occurrence":second,"path":[second]}));
    near(s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == point).unwrap().fit[0], Vec3::new(18.0, 33.0, 46.0));
}

#[test]
fn spatial_move_copy_uses_world_axes_in_a_rotated_occurrence_and_preserves_legacy_world_wires() {
    let (mut s, _, _, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[17,32,45],[17,32,55]]}))["curves"][0].as_str().unwrap().to_owned();
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0],"capture":false}));
    run(
        &mut s,
        "sketch.move",
        json!({
            "entities":[line],"spatial":{"rotation":[90,0,0],"center":[22,32,45],"translate":[2,3,4]}
        }),
    );
    let local = &s.doc.sketch(sketch).unwrap().wires[0];
    assert_eq!(local.space, WireSpace::Component);
    near(local.fit[0], Vec3::new(5.0, 1.0, 9.0));
    near(local.fit[1], Vec3::new(-5.0, 1.0, 9.0));
    let state = s.world_state().unwrap();
    let world = &state.sketch(sketch).unwrap().sketch.wires[0];
    near(world.fit[0], Vec3::new(24.0, 35.0, 49.0));
    near(world.fit[1], Vec3::new(24.0, 25.0, 49.0));
    let legacy = s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_wire(&[Vec3::new(1.0, 2.0, 3.0)]).unwrap();
    run(&mut s, "sketch.move", json!({"entities":[legacy],"spatial":{"rotation":[0,0,90],"translate":[1,2,3]}}));
    let wire = s.doc.sketch(sketch).unwrap().wires.iter().find(|wire| wire.id == legacy).unwrap();
    assert_eq!(wire.space, WireSpace::World);
    near(wire.fit[0], Vec3::new(-1.0, 3.0, 6.0));
    let originals = s.doc.sketch(sketch).unwrap().wires.clone();
    let copied = run(&mut s, "sketch.move", json!({"entities":[line,legacy],"copy":true,"spatial":{"translate":[1,0,0]}}));
    let copies = copied["curves"].as_array().unwrap();
    assert_eq!(copies.len(), 2);
    let sk = s.doc.sketch(sketch).unwrap();
    for original in &originals {
        assert_eq!(&sk.wires[sk.wire_index(&original.id).unwrap()], original);
    }
    let local_copy = &sk.wires[sk.wire_index(copies[0].as_str().unwrap()).unwrap()];
    assert_eq!(local_copy.space, WireSpace::Component);
    near(local_copy.fit[0], Vec3::new(5.0, 0.0, 9.0));
    let world_copy = &sk.wires[sk.wire_index(copies[1].as_str().unwrap()).unwrap()];
    assert_eq!(world_copy.space, WireSpace::World);
    near(world_copy.fit[0], Vec3::new(0.0, 3.0, 6.0));
    let state = s.world_state().unwrap();
    near(state.sketch(sketch).unwrap().sketch.wires.iter().find(|wire| wire.id == local_copy.id).unwrap().fit[0], Vec3::new(25.0, 35.0, 49.0));
}

#[test]
fn spatial_drawn_point_moves_joined_ends_once_in_world_rotation_order() {
    let (mut s, sketch) = plane_3d_sketch();
    let created = run(&mut s, "sketch.line3d", json!({"points":[[0,0,5],[2,3,4],[5,5,6]]}));
    let (a, b) = (created["curves"][0].as_str().unwrap(), created["curves"][1].as_str().unwrap());
    let p = json!({"entities":[format!("{a}@1")],"spatial":{"center":[1,1,1],"rotation":[90,90,90],"translate":[10,20,30]}});
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let reply = run(&mut s, "sketch.move", p.clone());
    assert_eq!(reply["curves"], json!([a]));
    assert_eq!(reply["promoted"], json!([]));
    assert_eq!(s.undo.len(), undo + 1);
    let sk = s.doc.sketch(sketch).unwrap();
    let fit = |id: &str| &sk.wires[sk.wire_index(id).unwrap()].fit;
    near(fit(a)[0], Vec3::new(0.0, 0.0, 5.0));
    // Relative [1,2,3] becomes [1,-3,2], then [2,-3,-1], then [3,2,-1].
    near(fit(a)[1], Vec3::new(14.0, 23.0, 30.0));
    near(fit(b)[0], Vec3::new(14.0, 23.0, 30.0));
    near(fit(b)[1], Vec3::new(5.0, 5.0, 6.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);

    let mut copy = p.clone();
    copy["copy"] = json!(true);
    let e = s.execute("sketch.move", &copy).unwrap_err().to_string();
    assert!(e.contains("copying drawn 3D points"), "{e}");
    assert_eq!(s.doc.to_json(), before);

    run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{b}.start")}));
    let fixed = s.doc.to_json();
    let e = s.execute("sketch.move", &p).unwrap_err().to_string();
    assert!(e.contains("fixed"), "{e}");
    assert_eq!(s.doc.to_json(), fixed);
}

#[test]
fn wire_frame_pending_moves_other_owner_and_legacy_world_do_not_join() {
    let (mut s, _, _, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let legacy = s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_wire(&[Vec3::new(2.0, 3.0, 5.0)]).unwrap();
    let local = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    assert_eq!(run(&mut s, "sketch.move3d", json!({"wire":local,"by":[1,0,0]}))["moved"], 1);
    near(s.doc.sketch(sketch).unwrap().wires.iter().find(|w| w.id == legacy).unwrap().fit[0], Vec3::new(2.0, 3.0, 5.0));
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0],"capture":false}));
    let point = run(&mut s, "sketch.point3d", json!({"point":[22,32,45]}))["point"].as_str().unwrap().to_string();
    near(s.doc.sketch(sketch).unwrap().wires.iter().find(|w| w.id == point).unwrap().fit[0], Vec3::new(2.0, 3.0, 5.0));
    near(s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == legacy).unwrap().fit[0], Vec3::new(2.0, 3.0, 5.0));
    near(s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == point).unwrap().fit[0], Vec3::new(22.0, 32.0, 45.0));
    run(&mut s, "component.capture_position", json!({}));
    near(s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == point).unwrap().fit[0], Vec3::new(22.0, 32.0, 45.0));
    // Explicit target in root must not inherit the unrelated active component frame.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));
    let root = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Root path"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    // Starting another component ends the open sketch; the person reopens it.
    run(&mut s, "sketch.finish", json!({}));
    let unrelated = run(&mut s, "component.create", json!({"name":"Unrelated"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":unrelated,"translate":[100,200,300]}));
    run(&mut s, "sketch.edit", json!({"sketch":root}));
    run(&mut s, "sketch.point3d", json!({"sketch":root,"point":[9,8,7]}));
    near(s.doc.sketch(root).unwrap().wires[0].fit[0], Vec3::new(9.0, 8.0, 7.0));
}

#[test]
fn wire_frame_hostile_inputs_rollback_full_session() {
    let (mut s, _, _, second) = second_frame();
    let id = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[1,0,0],"capture":false}));
    run(&mut s, "select.set", json!({"items":[{"type":"occurrence","path":[second]}]}));
    let doc = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let selection = s.selection.clone();
    let history = (s.undo.len(), s.redo.len());
    for (cmd, p) in [
        ("sketch.move3d", json!({"wire":id,"index":u64::MAX,"to":[0,0,0]})),
        ("sketch.move3d", json!({"wire":id,"index":-1,"to":[0,0,0]})),
        ("sketch.move3d", json!({"wire":id,"index":"0","to":[0,0,0]})),
        ("sketch.move3d", json!({"wire":id,"to":[null,0,0],"by":[1,0,0]})),
        ("sketch.point3d", json!({"point":[1e100,0,0]})),
        ("sketch.line3d", json!({"points":[[17,32,45],[17,32,45]]})),
        ("sketch.spline3d", json!({"points":vec![[0,0,0];501]})),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd}: {p}");
        assert_eq!(s.doc.to_json(), doc);
        assert_eq!(s.pending_moves, pending);
        assert_eq!(s.selection, selection);
        assert_eq!((s.undo.len(), s.redo.len()), history);
    }
}

#[test]
fn wire_frame_include_other_component_refresh_break_lost_and_reopen() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
    let component = run(&mut s, "component.create", json!({"name":"Receiver","grounded":false}));
    let occurrence = component["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[20,0,0]}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Include target"}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.include_3d", json!({"refs":[{"edge":[10,10,5],"body":"Body1"}]}));
    let initial = s.doc.sketch(sketch).unwrap().wires[0].clone();
    assert_eq!(initial.space, WireSpace::Component);
    assert!(initial.pts.iter().all(|p| (p.x + 10.0).abs() < 1e-7 && (p.y - 10.0).abs() < 1e-7));
    let link = initial.link.clone().unwrap();
    // A real sketch edit exercises engine refresh, not only document evaluation.
    run(&mut s, "sketch.line", json!({"points":[[0,0],[1,0]]}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert_eq!(sk.wires[0], initial);
    assert!(!sk.link(&link).unwrap().lost);
    let world = s.world_state().unwrap();
    assert!(world.sketch(sketch).unwrap().sketch.wires[0].pts.iter().all(|p| (p.x - 10.0).abs() < 1e-7));
    let before = s.doc.to_json();
    run(&mut s, "sketch.break_link", json!({"link":link}));
    assert_eq!(s.doc.sketch(sketch).unwrap().wires[0].space, WireSpace::Component);
    assert!(s.doc.sketch(sketch).unwrap().wires[0].link.is_none());
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires[0], s.doc.sketch(sketch).unwrap().wires[0]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    // Lost references retain the last coordinates and explicit marker, with no guessing.
    let sk = s.doc_mut().sketch_mut(sketch).unwrap();
    let entry = sk.links.iter_mut().find(|l| l.id == link).unwrap();
    entry.source = solidcraft_sketch::LinkSource::Edge { body: "Missing".into(), at: Vec3::ZERO };
    // The link is the edge it names; without the name it is the edge nearest its point.
    entry.edge_name = None;
    run(&mut s, "sketch.line", json!({"points":[[2,0],[3,0]]}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.link(&link).unwrap().lost);
    assert_eq!(sk.wires[0], initial);
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires[0], initial);
}

#[test]
fn wire_frame_pipe_component_and_world_paths_have_analytic_volume_and_position() {
    for space in [WireSpace::Component, WireSpace::World] {
        let (mut s, _, first, second) = second_frame();
        let sketch = s.active_sketch.unwrap();
        if space == WireSpace::World {
            // A single placed owner lets an immutable world path stay physically fixed;
            // replicated solids still follow their occurrence placements by design.
            run(&mut s, "selection.delete", json!({"items":[{"type":"occurrence","path":[first]}]}));
            // Deleting a body or occurrence ends the open sketch; reopen it.
            run(&mut s, "sketch.edit", json!({"sketch":sketch}));
        }
        let wire = if space == WireSpace::Component {
            run(&mut s, "sketch.line3d", json!({"points":[[17,32,45],[17,32,55]]}))["curves"][0].as_str().unwrap().to_string()
        } else {
            s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_wire(&[Vec3::new(17.0, 32.0, 45.0), Vec3::new(17.0, 32.0, 55.0)]).unwrap()
        };
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.pipe", json!({"path_sketch":sketch,"path":[wire],"diameter":4}));
        let world = s.world_state().unwrap();
        let body = world.bodies.last().unwrap();
        // Property measurement uses fine adaptive tessellation; the viewport mesh alone
        // undershoots a small circular profile by about 0.64% at its display chord tolerance.
        let measure = solidcraft_kernel::measure(&body.body).unwrap();
        assert!((measure.volume - 40.0 * std::f64::consts::PI).abs() < 0.05, "{}", measure.volume);
        let bounds = body.mesh().bounds();
        near((bounds.min + bounds.max) / 2.0, Vec3::new(17.0, 32.0, 50.0));
        run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0]}));
        let world = s.world_state().unwrap();
        let body = world.bodies.last().unwrap();
        let bounds = body.mesh().bounds();
        near((bounds.min + bounds.max) / 2.0, Vec3::new(if space == WireSpace::Component { 22.0 } else { 17.0 }, 32.0, 50.0));
    }
}

#[test]
fn wire_frame_nonactive_repeated_owner_refuses_ambiguous_world_input() {
    let (mut s, _, _, _) = second_frame();
    let target = s.active_sketch.unwrap();
    run(&mut s, "component.activate", json!({"component":0}));
    let before = s.doc.to_json();
    let error = s.execute("sketch.point3d", &json!({"sketch":target,"point":[0,0,5]})).unwrap_err();
    assert!(error.to_string().contains("activate the desired sketch owner occurrence"));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn wire_frame_wide_owner_graph_has_bounded_indexed_traversal() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Target"}));
    let target = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":0}));
    // A legal wide assembly used to force one whole occurrence scan for each leaf.
    let doc = s.doc_mut();
    for i in 0..9998u64 {
        doc.components.push(solidcraft_doc::Component { id: 10_000 + i, name: format!("Sibling{i}"), parent: 0, ..Default::default() });
        doc.occurrences.push(solidcraft_doc::Occurrence {
            id: 100_000 + i,
            component: 10_000 + i,
            parent: 0,
            name: format!("Sibling{i}"),
            transform: solidcraft_doc::IDENTITY,
            base_transform: None,
            grounded: false,
            bom_type: None,
            expressed_moves: Vec::new(),
        });
    }
    assert_eq!(super::inverse_owner_frame(&s, &json!({"sketch":target}), "sketch.point3d").unwrap(), solidcraft_doc::IDENTITY);
}

#[test]
fn wire_frame_cross_owner_sweep_follows_world_path_edit_undo_and_reopen() {
    let mut s = Session::default();
    let path_sketch = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Root path"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points":[[17,32,45],[17,32,55]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let owner = run(&mut s, "component.create", json!({"name":"Sweep owner","grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":owner,"axis":[0,0,1],"angle":"90 deg","translate":[20,30,40]}));
    let profile = run(&mut s, "sketch.create", json!({"plane":"XY","offset":5,"name":"Profile"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[2,3],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch":profile,"path_sketch":path_sketch,"path":[wire],"operation":"new"}));
    let check = |s: &Session, length: f64| {
        let world = s.world_state().unwrap();
        let body = world.bodies.last().unwrap();
        let measure = solidcraft_kernel::measure(&body.body).unwrap();
        assert!((measure.volume - 4.0 * std::f64::consts::PI * length).abs() < 0.05, "{}", measure.volume);
        near(measure.centroid, Vec3::new(17.0, 32.0, 45.0 + length / 2.0));
    };
    check(&s, 10.0);
    let saved = s.doc.to_json();
    run(&mut s, "sketch.edit", json!({"sketch":path_sketch,"restore_marker":false}));
    run(&mut s, "sketch.move3d", json!({"sketch":path_sketch,"wire":wire,"index":1,"by":[0,0,10]}));
    check(&s, 20.0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    check(&s, 10.0);
    let mut reopened = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), ..Default::default() };
    reopened.refresh();
    check(&reopened, 10.0);
}

#[test]
fn wire_frame_three_owner_sweep_profile_move_invalidates_warm_cache() {
    let mut s = Session::default();
    let profile_owner = run(&mut s, "component.create", json!({"name":"Profile owner","parent":0,"grounded":false}));
    let profile_occurrence = profile_owner["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":profile_occurrence,"translate":[4,7,5]}));
    let profile = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Foreign profile"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));

    let path_owner = run(&mut s, "component.create", json!({"name":"Path owner","parent":0}));
    let path_occurrence = path_owner["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":path_occurrence,"translate":[-12,9,-3]}));
    let path_sketch = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Foreign path"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points":[[4,7,5],[4,7,15]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));

    let consumer = run(&mut s, "component.create", json!({"name":"Sweep consumer","parent":0}));
    let consumer_occurrence = consumer["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":consumer_occurrence,"axis":[0,0,1],"angle":"90 deg","translate":[100,-30,20]}));
    run(&mut s, "solid.sweep", json!({"sketch":profile,"path_sketch":path_sketch,"path":[wire],"operation":"new"}));
    let measure = |session: &Session, x: f64| {
        let state = session.world_state().unwrap();
        let body = state.bodies.last().unwrap();
        assert_eq!(body.component, consumer["component"].as_u64().unwrap());
        let result = solidcraft_kernel::measure(&body.body).unwrap();
        assert!((result.volume - 40.0 * std::f64::consts::PI).abs() < 0.05, "{}", result.volume);
        near(result.centroid, Vec3::new(x, 7.0, 10.0));
        result
    };
    measure(&s, 4.0);
    // A repeated refresh warms the exact same evaluator cache before changing only
    // the foreign profile placement, whose frame must be part of Sweep's digest.
    s.refresh();
    measure(&s, 4.0);
    let saved = s.doc.to_json();
    let fixed_path = s.doc.component_transform(path_owner["component"].as_u64().unwrap());
    let fixed_consumer = s.doc.component_transform(consumer["component"].as_u64().unwrap());
    run(&mut s, "occurrence.move", json!({"occurrence":profile_occurrence,"translate":[3,0,0]}));
    assert_eq!(s.doc.component_transform(path_owner["component"].as_u64().unwrap()), fixed_path);
    assert_eq!(s.doc.component_transform(consumer["component"].as_u64().unwrap()), fixed_consumer);
    let warm = measure(&s, 7.0);
    let mut cold = Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), ..Default::default() };
    cold.refresh();
    let reopened = measure(&cold, 7.0);
    near(warm.centroid, reopened.centroid);
    assert!((warm.volume - reopened.volume).abs() < 1e-8);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    measure(&s, 4.0);
}

#[test]
fn arc3d_is_exact_inspectable_movable_and_reopens() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let d = 5.0 * std::f64::consts::SQRT_2;
    let r = run(&mut s, "sketch.arc3d", json!({"start":[10,0,0],"through":[d,d,0],"end":[0,10,0]}));
    let id = r["curves"][0].as_str().unwrap().to_string();
    let sk = s.doc.sketch(sketch).unwrap();
    let w = &sk.wires[sk.wire_index(&id).unwrap()];
    let arc = w.arc.expect("an exact arc is stored");
    assert!((arc.radius - 10.0).abs() < 1e-9, "radius {}", arc.radius);
    assert!(arc.center.dist(Vec3::ZERO) < 1e-9, "centre {:?}", arc.center);
    assert_eq!(w.fit.len(), 3);
    assert_eq!(w.pts.first(), w.fit.first());
    assert_eq!(w.pts.last(), w.fit.get(2));
    assert!(w.pts.iter().all(|p| (arc.center.dist(*p) - arc.radius).abs() < 1e-6));
    let _ = sk;
    let insp = run(&mut s, "sketch.inspect", json!({}));
    let entry = insp["wires"].as_array().unwrap().iter().find(|e| e["id"] == json!(id)).unwrap();
    assert!((entry["arc"]["radius"].as_f64().unwrap() - 10.0).abs() < 1e-9);
    assert!((entry["arc"]["sweep_deg"].as_f64().unwrap() - 90.0).abs() < 1e-6);
    // Pulling the through point in rebuilds the arc exactly.
    run(&mut s, "sketch.move3d", json!({"wire":id,"index":1,"to":[0,5,0]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let arc = sk.wires[sk.wire_index(&id).unwrap()].arc.unwrap();
    assert!((arc.radius - 62.5_f64.sqrt()).abs() < 1e-9, "radius {}", arc.radius);
    let saved = s.doc.to_json();
    let restored = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires, s.doc.sketch(sketch).unwrap().wires);
    let idx = s.doc.sketch(sketch).unwrap().wire_index(&id).unwrap();
    run(&mut s, "edit.undo", json!({}));
    assert!((s.doc.sketch(sketch).unwrap().wires[idx].arc.unwrap().radius - 10.0).abs() < 1e-9);
}

#[test]
fn arc3d_follows_the_sketch_owner_placement() {
    let (mut s, _, _, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let d = 5.0 * std::f64::consts::SQRT_2;
    // World points of a quarter circle whose local centre is (0,0,5), radius 10.
    let id = run(&mut s, "sketch.arc3d", json!({"start":[20,40,45],"through":[20.0 - d,30.0 + d,45],"end":[10,30,45]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    let sk = s.doc.sketch(sketch).unwrap();
    let arc = sk.wires[sk.wire_index(&id).unwrap()].arc.unwrap();
    near(arc.center, Vec3::new(0.0, 0.0, 5.0));
    assert!((arc.radius - 10.0).abs() < 1e-7, "radius {}", arc.radius);
    let _ = sk;
    let world = s.world_state().unwrap();
    let ws = &world.sketch(sketch).unwrap().sketch;
    let arc = ws.wires[ws.wire_index(&id).unwrap()].arc.unwrap();
    near(arc.center, Vec3::new(20.0, 30.0, 45.0));
    near(ws.wires[ws.wire_index(&id).unwrap()].fit[0], Vec3::new(20.0, 40.0, 45.0));
    drop(world);
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0]}));
    let world = s.world_state().unwrap();
    let ws = &world.sketch(sketch).unwrap().sketch;
    let arc = ws.wires[ws.wire_index(&id).unwrap()].arc.unwrap();
    near(arc.center, Vec3::new(25.0, 30.0, 45.0));
    assert!((arc.radius - 10.0).abs() < 1e-7, "radius {}", arc.radius);
}

#[test]
fn arc3d_hostile_inputs_rollback_full_session() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let doc = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    for (cmd, p) in [
        ("sketch.arc3d", json!({"start":[0,0,0],"through":[1,0,0],"end":[2,0,0]})), // collinear
        ("sketch.arc3d", json!({"start":[0,0,0],"through":[0,0,0],"end":[0,10,0]})), // coincident
        ("sketch.arc3d", json!({"start":[0,0,0],"through":[f64::NAN,5,0],"end":[10,0,0]})),
        ("sketch.arc3d", json!({"start":[0,0,0],"through":[1e100,5,0],"end":[10,0,0]})),
        ("sketch.arc3d", json!({"start":[0,0,0],"through":[5,5,0]})), // missing end
        ("sketch.arc3d", json!({"start":[0,0,0],"through":["x",5,0],"end":[10,0,0]})),
        ("sketch.arc3d", json!({"through":[5,5,0],"end":[10,0,0]})), // missing start
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd}: {p}");
        assert_eq!(s.doc.to_json(), doc);
        assert_eq!((s.undo.len(), s.redo.len()), history);
    }
}

#[test]
fn arc3d_pipes_along_the_arc() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let d = 10.0 * std::f64::consts::SQRT_2;
    let wire = run(&mut s, "sketch.arc3d", json!({"start":[20,0,0],"through":[d,d,0],"end":[0,20,0]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch":sketch,"path":[wire],"diameter":4}));
    let world = s.world_state().unwrap();
    let body = world.bodies.last().unwrap();
    let measure = solidcraft_kernel::measure(&body.body).unwrap();
    let quarter = 20.0 * std::f64::consts::FRAC_PI_2;
    assert!((measure.volume - 4.0 * std::f64::consts::PI * quarter).abs() < 0.5, "{}", measure.volume);
}

#[test]
fn a_pipe_that_starts_on_a_3d_curve_stands_square_to_the_curve() {
    // The section was taken square to the chord to the curve's first drawn point, so it leaned:
    // the end faces stood off their planes and the tube was thinner than its diameter.
    let pipe = |draw: &str, p: Value| {
        let (mut s, sketch) = sketch_3d();
        let wire = run(&mut s, draw, p)["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.pipe", json!({"path_sketch":sketch,"path":[wire],"diameter":2}));
        run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone()
    };
    // A half turn of radius 4 from +X to -X: both ends are flat in the XZ plane.
    let arc = pipe("sketch.arc3d", json!({"start":[4,0,0],"through":[0,4,0],"end":[-4,0,0]}));
    let area = std::f64::consts::PI;
    let along = area * 4.0 * std::f64::consts::PI;
    assert!((arc["volume_mm3"].as_f64().unwrap() - along).abs() < 1e-3, "{arc}");
    assert!(arc["bbox"]["min"][1].as_f64().unwrap().abs() < 1e-6, "{arc}");
    // A control point spline leaves its first point towards its second: straight up here.
    let spline = pipe(CONTROL, json!({"points":[[0,0,0],[0,0,4],[4,0,8],[10,0,8]]}));
    assert!(spline["bbox"]["min"][2].as_f64().unwrap().abs() < 1e-6, "{spline}");
}

#[test]
fn line3d_spline3d_point3d_need_a_3d_sketch() {
    // Same rule as sketch.arc3d: these buttons start interactive tools, so they are only
    // offered while a 3D sketch is being edited.
    let ids = ["sketch.line3d", "sketch.spline3d", "sketch.point3d"];
    let mut s = Session::default();
    for id in ids {
        let info = crate::cmd::find_command(id).unwrap().info(&s);
        assert!(!info.enabled, "{id} offered with no sketch being edited");
    }
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    for id in ids {
        let info = crate::cmd::find_command(id).unwrap().info(&s);
        assert!(!info.enabled, "{id} offered in a plain 2D sketch: {:?}", info.disabled_reason);
    }
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    for id in ids {
        let info = crate::cmd::find_command(id).unwrap().info(&s);
        assert!(info.enabled, "{id} not offered inside a 3D sketch: {:?}", info.disabled_reason);
    }
}

/// Is `sketch` a 3D sketch on the XY origin plane?
fn rests_on_xy_with_3d_on(s: &Session, sketch: u64) -> bool {
    use solidcraft_doc::{FeatureKind, PlaneRef};
    s.doc
        .feature(sketch)
        .is_some_and(|f| matches!(&f.kind, FeatureKind::Sketch { plane: PlaneRef::Origin { name }, sketch } if name == "XY" && sketch.view.three_d))
}

/// A plane picked for a sketch that was started by 3D Sketch is that sketch's plane from then on, so
/// its tools stop following the view. One undo takes back the plane and that together.
#[test]
fn redefining_a_3d_sketchs_plane_says_the_plane_was_chosen_in_one_undo_step() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create3d", json!({}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let unchosen = |s: &Session| s.doc.sketch(sketch).unwrap().view.no_plane_chosen;
    assert!(unchosen(&s) && rests_on_xy_with_3d_on(&s, sketch));
    let undo = s.undo.len();
    // Also where the picked plane is the one it was on.
    for plane in ["XZ", "XY"] {
        run(&mut s, "sketch.redefine", json!({"sketch": sketch, "plane": plane}));
        assert!(!unchosen(&s), "{plane} was picked");
        assert!(s.doc.sketch(sketch).unwrap().view.three_d, "it is still a 3D sketch");
        assert_eq!((rests_on_xy_with_3d_on(&s, sketch), s.undo.len()), (plane == "XY", undo + 1), "{plane}");
        run(&mut s, "edit.undo", json!({}));
        assert!(unchosen(&s) && rests_on_xy_with_3d_on(&s, sketch), "one undo brings both back");
    }
}

#[test]
fn create3d_starts_a_3d_sketch_with_no_plane_in_one_undo_step() {
    let mut s = Session::default();
    let empty = s.doc.to_json();
    let undo = s.undo.len();
    let made = run(&mut s, "sketch.create3d", json!({"name": "Rail"}));
    let sketch = made["sketch"].as_u64().unwrap();
    assert_eq!(made["name"], "Rail", "{made}");
    assert_eq!(s.active_sketch, Some(sketch), "the new sketch is the one being edited");
    assert_eq!(s.undo.len(), undo + 1, "the sketch and its 3D option are one undo step");
    assert!(rests_on_xy_with_3d_on(&s, sketch));
    assert!(s.doc.sketch(sketch).unwrap().view.no_plane_chosen, "and says nobody chose that plane");
    // The 3D tools are offered at once: no plane to pick, no option to turn on.
    for id in ["sketch.line3d", "sketch.spline3d", "sketch.arc3d", "sketch.point3d"] {
        let info = crate::cmd::find_command(id).unwrap().info(&s);
        assert!(info.enabled, "{id} not offered in a new 3D sketch: {:?}", info.disabled_reason);
    }
    let created = s.doc.to_json();

    // Line, Fit Point Spline and Point all leave the plane.
    let line = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 30], [20, 10, 30]]}));
    let rise = line["curves"][0].as_str().unwrap().to_string();
    let run_out = line["curves"][1].as_str().unwrap().to_string();
    let spline =
        run(&mut s, "sketch.spline3d", json!({"points": [[40, 0, 0], [50, 5, 15], [60, 10, 30]]}))["curves"][0].as_str().unwrap().to_string();
    let point = run(&mut s, "sketch.point3d", json!({"point": [5, 6, 7]}))["point"].as_str().unwrap().to_string();
    near(fit(&s, &rise, 1), Vec3::new(0.0, 0.0, 30.0));
    near(fit(&s, &run_out, 1), Vec3::new(20.0, 10.0, 30.0));
    near(fit(&s, &spline, 1), Vec3::new(50.0, 5.0, 15.0));
    near(fit(&s, &point, 0), Vec3::new(5.0, 6.0, 7.0));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.curves.is_empty(), "nothing was flattened onto the plane");
    assert_eq!(sk.wires.len(), 4, "two lines, a spline and a point");
    let drawn = s.doc.to_json();

    // Undo takes the drawing back step by step, then the sketch itself; redo brings it all back.
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.to_json(), created);
    assert!(rests_on_xy_with_3d_on(&s, sketch), "the 3D option belongs to the step that made the sketch");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), empty);
    for _ in 0..4 {
        run(&mut s, "edit.redo", json!({}));
    }
    assert_eq!(s.doc.to_json(), drawn);
    assert!(rests_on_xy_with_3d_on(&s, sketch));
}

#[test]
fn create3d_paths_carry_a_pipe_and_a_sweep_and_reopen() {
    let mut s = Session::default();
    let path = run(&mut s, "sketch.create3d", json!({"name": "Path"}))["sketch"].as_u64().unwrap();
    // 10 mm straight up from (17, 32, 45): no point of it is on the sketch's own plane.
    let wire = run(&mut s, "sketch.line3d", json!({"points": [[17, 32, 45], [17, 32, 55]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": path, "path": [wire], "diameter": 6}));
    let profile = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 45, "name": "Profile"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [17, 32], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": profile, "path_sketch": path, "path": [wire], "operation": "new"}));
    let check = |s: &Session| {
        let world = s.world_state().unwrap();
        let n = world.bodies.len();
        assert!(n >= 2, "a pipe and a sweep: {n} bodies");
        // A cylinder along the 10 mm line: the pipe of radius 3, then the swept circle of radius 2.
        for (body, radius) in world.bodies[n - 2..].iter().zip([3.0_f64, 2.0]) {
            let measure = solidcraft_kernel::measure(&body.body).unwrap();
            let expected = std::f64::consts::PI * radius * radius * 10.0;
            assert!((measure.volume - expected).abs() < 0.05, "radius {radius}: {} != {expected}", measure.volume);
            near(measure.centroid, Vec3::new(17.0, 32.0, 50.0));
        }
    };
    check(&s);
    // Saved and read back: still a 3D sketch with the same curve, and the same solids.
    let saved = s.doc.to_json();
    let restored = solidcraft_doc::format::read(&saved).unwrap();
    assert!(restored.sketch(path).unwrap().view.three_d);
    assert_eq!(restored.sketch(path).unwrap().wires, s.doc.sketch(path).unwrap().wires);
    let mut reopened = Session { doc: restored.into(), ..Default::default() };
    reopened.refresh();
    check(&reopened);
    assert!(rests_on_xy_with_3d_on(&reopened, path));
}

#[test]
fn create3d_finishes_the_open_sketch_and_belongs_to_the_active_component() {
    // `second_frame` leaves a sketch open in a component placed by (x,y,z) -> (20-y,30+x,40+z).
    let (mut s, component, _, _) = second_frame();
    let open = s.active_sketch.unwrap();
    run(&mut s, "sketch.line3d", json!({"points": [[17, 32, 45], [17, 32, 55]]}));
    let made = run(&mut s, "sketch.create3d", json!({}));
    let sketch = made["sketch"].as_u64().unwrap();
    assert_ne!(sketch, open);
    assert_eq!(s.active_sketch, Some(sketch), "starting a 3D sketch finishes the sketch that was open");
    assert_eq!(s.doc.sketch(open).unwrap().wires.len(), 1, "and keeps what was drawn in it");
    assert_eq!(s.doc.feature(sketch).unwrap().component, component);
    assert!(rests_on_xy_with_3d_on(&s, sketch), "the XY origin plane is the active component's own");
    // World points come to rest in the component's own coordinates, as in any of its sketches.
    let wire = run(&mut s, "sketch.line3d", json!({"points": [[17, 32, 45], [17, 32, 55]]}))["curves"][0].as_str().unwrap().to_string();
    near(fit(&s, &wire, 0), Vec3::new(2.0, 3.0, 5.0));
    near(fit(&s, &wire, 1), Vec3::new(2.0, 3.0, 15.0));
}

#[test]
fn create3d_reads_no_plane_and_hostile_inputs_change_nothing() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20}));
    let before = s.doc.to_json();
    // A view that is no view id, or names no open view, is refused and nothing is made.
    for p in [json!({"view": "front"}), json!({"view": -1}), json!({"view": 0}), json!({"view": 123456})] {
        assert!(s.execute("sketch.create3d", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
        assert_eq!(s.active_sketch, None, "{p}");
    }
    // A plane has no meaning here. With the parameter check off the key is not read: the sketch
    // does not go onto the box's top face. In strict the call is refused.
    let stray = json!({"plane": {"face": [10, 10, 20]}, "project_edges": true, "offset": 5, "name": 7});
    let sketch = run(&mut s, "sketch.create3d", stray.clone())["sketch"].as_u64().unwrap();
    assert!(rests_on_xy_with_3d_on(&s, sketch));
    assert!(s.doc.sketch(sketch).unwrap().links.is_empty(), "no face edges were projected");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    s.param_check = crate::schema::ParamCheck::Strict;
    let refused = s.execute("sketch.create3d", &stray).unwrap_err().to_string();
    assert!(refused.contains("unknown key"), "{refused}");
    let refused = s.execute("sketch.create3d", &json!({"plane": "XZ"})).unwrap_err().to_string();
    assert!(refused.contains("unknown key `plane`"), "{refused}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn wire_frame_copies_keep_component_and_legacy_coordinates() {
    let (mut s, _, first, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let fit = [Vec3::new(20.0, 40.0, 45.0), Vec3::new(10.0, 30.0, 45.0), Vec3::new(20.0, 20.0, 45.0)];
    let local = run(&mut s, "sketch.arc3d", json!({"start":fit[0],"through":fit[1],"end":fit[2]}))["curves"][0].as_str().unwrap().to_owned();
    let legacy = s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_arc_in(&fit, WireSpace::World).unwrap();
    s.refresh();
    let originals = s.doc.sketch(sketch).unwrap().wires.clone();
    let out = run(&mut s, "sketch.move", json!({"entities":[local,legacy],"copy":true,"translate":[1.6,0],"angle":90}));
    let copied: Vec<_> = out["curves"].as_array().unwrap().iter().map(|id| id.as_str().unwrap().to_owned()).collect();
    assert_eq!(copied.len(), 2);
    let sk = s.doc.sketch(sketch).unwrap();
    assert_eq!(&sk.wires[..2], &originals);
    assert_eq!(sk.wires[2].space, WireSpace::Component);
    assert_eq!(sk.wires[3].space, WireSpace::World);
    near(sk.wires[2].arc.unwrap().center, Vec3::new(1.6, 0.0, 5.0));
    near(sk.wires[3].arc.unwrap().center, Vec3::new(20.0, 31.6, 45.0));
    for wire in s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().filter(|w| copied.contains(&w.id)) {
        near(wire.arc.unwrap().center, Vec3::new(20.0, 31.6, 45.0));
        near(wire.fit[0], Vec3::new(10.0, 31.6, 45.0));
    }
    let component = s.active_component;
    run(&mut s, "component.activate", json!({"component":component,"occurrence":first,"path":[first]}));
    let world = s.world_state().unwrap();
    let wires = &world.sketch(sketch).unwrap().sketch.wires;
    near(wires.iter().find(|w| w.id == copied[0]).unwrap().arc.unwrap().center, Vec3::new(1.6, 0.0, 5.0));
    near(wires.iter().find(|w| w.id == copied[1]).unwrap().arc.unwrap().center, Vec3::new(20.0, 31.6, 45.0));
    run(&mut s, "component.activate", json!({"component":component,"occurrence":second,"path":[second]}));
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires, s.doc.sketch(sketch).unwrap().wires);
}

/// Where a fit point of the active sketch's 3D curve `wire` is.
fn fit(s: &Session, wire: &str, index: usize) -> Vec3 {
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    sk.wires[sk.wire_index(wire).unwrap()].fit[index]
}

#[test]
fn constraints_3d_join_hold_axes_follow_moves_undo_and_reopen() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    // A run along X and a rise along Z, drawn a little off both.
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[100,2,3],[101,3,60]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(1), "the joint: {r}");
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    let last = run(&mut s, "sketch.constraint.along_axis", json!({"line": b, "axis": "z"}));
    near(fit(&s, &a, 0), Vec3::new(0.0, 0.0, 0.0));
    let corner = fit(&s, &a, 1);
    assert!(corner.y.abs() < 1e-9 && corner.z.abs() < 1e-9, "{corner:?}");
    near(fit(&s, &b, 0), corner);
    let top = fit(&s, &b, 1);
    assert!((top.x - corner.x).abs() < 1e-9 && (top.y - corner.y).abs() < 1e-9, "{top:?}");
    // 4 points: 12 coordinates, less the fix (3), the joint (3) and two axes (2 each).
    assert_eq!(last["sketch"]["dof"], 2, "{last}");

    // Dragging the top along X takes the corner with it; the start stays.
    run(&mut s, "sketch.move3d", json!({"wire": b, "index": 1, "by": [5, 0, 0]}));
    near(fit(&s, &a, 0), Vec3::new(0.0, 0.0, 0.0));
    assert!((fit(&s, &a, 1).x - (corner.x + 5.0)).abs() < 1e-6 && (fit(&s, &b, 0).x - (corner.x + 5.0)).abs() < 1e-6);
    // A fixed point does not move, and a move the constraints cannot hold changes nothing.
    let before = s.doc.to_json();
    assert!(s.execute("sketch.move3d", &json!({"wire": a, "index": 0, "to": [1, 1, 1]})).is_err());
    assert!(s.execute("sketch.move3d", &json!({"wire": b, "index": 1, "by": [0, 0, 0.5], "to": [3, 9, 70]})).is_err());
    assert_eq!(s.doc.to_json(), before);
    // A constraint that conflicts is refused, the design unchanged.
    let e = s.execute("sketch.constraint.along_axis", &json!({"line": a, "axis": "y"})).unwrap_err().to_string();
    assert!(e.contains("over-constrain"), "{e}");
    assert_eq!(s.doc.to_json(), before);

    // It is saved and read back; undo takes the last constraint off, and delete removes one.
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wire_constraints, s.doc.sketch(sketch).unwrap().wire_constraints);
    let n = s.doc.sketch(sketch).unwrap().wire_constraints.len();
    let id = last["constraints"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.delete", json!({"entities": [id]}));
    assert_eq!(s.doc.sketch(sketch).unwrap().wire_constraints.len(), n - 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.sketch(sketch).unwrap().wire_constraints.len(), n);
    // Deleting a curve takes its constraints with it.
    run(&mut s, "sketch.delete", json!({"entities": [b]}));
    assert!(s.doc.sketch(sketch).unwrap().wire_constraints.iter().all(|c| !c.kind.wires().contains(&b.as_str())));
}

#[test]
fn coincident_3d_joins_points_puts_a_point_on_a_line_and_keeps_planar_geometry_apart() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let a = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0]]}))["curves"][0].as_str().unwrap().to_string();
    let b = run(&mut s, "sketch.line3d", json!({"points":[[10,1,1],[10,5,9]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": a}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{a}.end"), "b": format!("{b}.start")}));
    near(fit(&s, &b, 0), Vec3::new(10.0, 0.0, 0.0));
    // A 3D point dropped onto the fixed line, straight down.
    let q = run(&mut s, "sketch.point3d", json!({"point":[4,3,4]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": q, "b": a}));
    near(fit(&s, &q, 0), Vec3::new(4.0, 0.0, 0.0));
    // A 3D point on the sketch's 2D origin (#10616): the line's fixed start is there too.
    run(&mut s, "sketch.constraint.coincident", json!({"a": q, "b": "origin"}));
    near(fit(&s, &q, 0), Vec3::new(0.0, 0.0, 0.0));
    // Unfix releases every point of the line.
    let r = run(&mut s, "sketch.constraint.fix", json!({"entity": a, "fixed": false}));
    assert_eq!(r["result"]["changed"], 2, "{r}");
}

/// #40956: a drawn 3D curve's point named as the selection names it, `<sketch id>:<curve>:<n>`, is
/// that point to Coincident, Midpoint, Fix and the dimension; a point of another sketch is not.
#[test]
fn constraints_take_a_selected_3d_point_by_the_selections_name() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create3d", json!({}))["sketch"].as_u64().unwrap();
    let line = |s: &mut Session, points: Value| run(s, "sketch.line3d", json!({"points": points}))["curves"][0].as_str().unwrap().to_string();
    let a = line(&mut s, json!([[0, 0, 0], [20, 0, 10]]));
    let b = line(&mut s, json!([[40, 10, 5], [60, 20, 0]]));
    let c = line(&mut s, json!([[0, 50, 5], [10, 60, 0]]));
    let point = run(&mut s, "sketch.point", json!({"point": [5, 30]}))["point"].as_str().unwrap().to_string();
    let named = |curve: &str, n: usize| format!("{sketch}:{curve}:{n}");

    s.selection = vec![crate::Sel::SketchPoint { id: named(&a, 0) }, crate::Sel::SketchPoint { id: point.clone() }];
    let operands = crate::sketch_selection::coincident_operands(&s.selection).unwrap();
    run(&mut s, "sketch.constraint.fix", json!({"entity": point}));
    run(&mut s, "sketch.constraint.coincident", operands);
    near(fit(&s, &a, 0), Vec3::new(5.0, 30.0, 0.0));

    run(&mut s, "sketch.constraint.fix", json!({"entities": [named(&b, 0), named(&b, 1)]}));
    run(&mut s, "sketch.constraint.midpoint", json!({"a": named(&a, 1), "b": b}));
    near(fit(&s, &a, 1), Vec3::new(50.0, 15.0, 2.5));

    let d = run(&mut s, "sketch.dimension", json!({"entities": [named(&c, 0), named(&c, 1)], "value": 30}));
    assert_eq!(d["type"], "distance", "{d}");
    assert!((fit(&s, &c, 0).dist(fit(&s, &c, 1)) - 30.0).abs() < 1e-6);

    for id in [format!("{}:{a}:0", sketch + 1), named(&a, 9)] {
        let refused = s.execute("sketch.constraint.coincident", &json!({"a": id, "b": format!("{c}.start")}));
        assert!(refused.is_err(), "{id} was taken for a point of this sketch");
    }
}

#[test]
fn a_constrained_3d_line_follows_its_constraints_through_a_drag() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let l = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[50,3,4]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{l}.start")}));
    // Along X with the start fixed: the end drops straight onto the axis, 50 along.
    run(&mut s, "sketch.constraint.along_axis", json!({"line": l, "axis": "x"}));
    near(fit(&s, &l, 1), Vec3::new(50.0, 0.0, 0.0));
    // Stretched along the axis by a drag, it stays on it.
    run(&mut s, "sketch.move3d", json!({"wire": l, "index": 1, "by": [10, 0, 0]}));
    near(fit(&s, &l, 1), Vec3::new(60.0, 0.0, 0.0));
    // With neither end fixed, each end moves half the gap: the line runs at y = 11.5, z = 2.
    let free = run(&mut s, "sketch.line3d", json!({"points":[[0,10,0],[100,13,4]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.along_axis", json!({"line": free, "axis": "x"}));
    near(fit(&s, &free, 0), Vec3::new(0.0, 11.5, 2.0));
    near(fit(&s, &free, 1), Vec3::new(100.0, 11.5, 2.0));
}

#[test]
fn planar_constraints_and_dimensions_count_without_the_3d_curves() {
    // A free 3D line beside a planar line: the planar edits measure the planar sketch alone.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,5,5]]}));
    let l = run(&mut s, "sketch.line", json!({"points":[[2,3],[10,4]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": l, "mode": "horizontal"}));
    // The planar line's 4 less 1, and the 3D line's 6.
    assert_eq!(r["sketch"]["dof"], 3 + 6, "{r}");
    let r = run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 25}));
    assert_eq!(r["sketch"]["dof"], 2 + 6, "{r}");
    let sketch = s.active_sketch.unwrap();
    let st = s.model.state();
    let ss = st.sketch(sketch).unwrap();
    assert_eq!((ss.report.dof, ss.report.shown_dof()), (2, 8));
}

#[test]
fn lines_drawn_one_segment_at_a_time_stay_joined_through_their_constraints() {
    // As the 3D Line tool draws: one call per segment.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let a = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[50,3,4]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.line3d", json!({"points":[[50,3,4],[52,5,40]]}));
    let b = r["curves"][0].as_str().unwrap().to_string();
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(1), "joined to the first: {r}");
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    let r = run(&mut s, "sketch.constraint.along_axis", json!({"line": b, "axis": "z"}));
    assert_eq!(r["created"]["constraints"].as_array().map(Vec::len), Some(1), "{r}");
    near(fit(&s, &b, 0), fit(&s, &a, 1));
    let top = fit(&s, &b, 1);
    assert!((top.x - fit(&s, &b, 0).x).abs() < 1e-9 && (top.y - fit(&s, &b, 0).y).abs() < 1e-9, "the rise stands on the joint: {top:?}");
}

#[test]
fn a_3d_conflict_does_not_block_planar_edits_and_shows() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let l3 = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,5,5]]}))["curves"][0].as_str().unwrap().to_string();
    // A design whose 3D constraints conflict (the end fixed off the axis it is held to).
    let mut doc = (*s.doc).clone();
    let sk = doc.sketch_mut(sketch).unwrap();
    let end = sk.wire_point(&format!("{l3}.end")).unwrap();
    let start = sk.wire_point(&format!("{l3}.start")).unwrap();
    sk.add_wire_constraint(solidcraft_sketch::WireConstraintKind::Fix { p: start, at: Vec3::ZERO, exprs: None }).unwrap();
    sk.add_wire_constraint(solidcraft_sketch::WireConstraintKind::Fix { p: end, at: Vec3::new(10.0, 5.0, 5.0), exprs: None }).unwrap();
    sk.add_wire_constraint(solidcraft_sketch::WireConstraintKind::AlongAxis { line: l3.clone(), axis: solidcraft_sketch::Axis::X }).unwrap();
    s.set_doc(doc);
    let l = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,1]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": l, "mode": "horizontal"}));
    // `solved` is the planar sketch's; the 3D conflict is its own.
    assert_eq!((r["sketch"]["solved"].as_bool(), r["sketch"]["wires_solved"].as_bool()), (Some(true), Some(false)), "{r}");
    let info = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(info["status"], "solved", "{info}");
    assert_eq!(info["wires_solve"]["ok"], false, "{info}");
    let st = s.model.state();
    assert!(!st.sketch(sketch).unwrap().report.shown_ok());
}

#[test]
fn a_3d_curve_and_its_own_constraint_delete_together() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let l = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,1,1]]}))["curves"][0].as_str().unwrap().to_string();
    let k = run(&mut s, "sketch.constraint.along_axis", json!({"line": l, "axis": "x"}))["constraints"][0].as_str().unwrap().to_string();
    let info = run(&mut s, "sketch.inspect", json!({}));
    assert!(info["wire_constraints"].as_array().is_some_and(|a| a.iter().any(|c| c["id"] == k.as_str())), "{info}");
    run(&mut s, "sketch.delete", json!({"entities": [l, k]}));
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    assert!(sk.wires.is_empty() && sk.wire_constraints.is_empty());
}

#[test]
fn a_planar_conflict_does_not_block_3d_edits_and_solved_groups_still_move() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let l = run(&mut s, "sketch.line", json!({"points":[[2,3],[10,4]]}))["curves"][0].as_str().unwrap().to_string();
    // A planar line held both horizontal and vertical: the planar sketch conflicts.
    let mut doc = (*s.doc).clone();
    let sk = doc.sketch_mut(sketch).unwrap();
    let c = sk.curve_index(&l).unwrap();
    sk.add_constraint(solidcraft_sketch::ConstraintKind::Horizontal { l: c }, None).unwrap();
    sk.add_constraint(solidcraft_sketch::ConstraintKind::Vertical { l: c }, None).unwrap();
    s.set_doc(doc);
    // 3D edits go ahead.
    let a = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,1,1]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    let end = fit(&s, &a, 1);
    assert!(end.y.abs() < 1e-9 && end.z.abs() < 1e-9, "{end:?}");
}

#[test]
fn a_3d_line_is_not_squeezed_to_a_point() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let l = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0.000001,0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{l}.start")}));
    let before = s.doc.to_json();
    // Along Y would leave a millionth of a 10 mm line (the limits planar lines have).
    let e = s.execute("sketch.constraint.along_axis", &json!({"line": l, "axis": "y"})).unwrap_err().to_string();
    assert!(e.contains("shrink"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_deleted_joint_stays_deleted() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,1,1],[10,1,20]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    let joint = r["constraints"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    run(&mut s, "sketch.delete", json!({"entities": [joint]}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": b, "axis": "z"}));
    let sketch = s.active_sketch.unwrap();
    let joins = |s: &Session| {
        s.doc
            .sketch(sketch)
            .unwrap()
            .wire_constraints
            .iter()
            .filter(|c| matches!(c.kind, solidcraft_sketch::WireConstraintKind::Coincident { .. }))
            .count()
    };
    assert_eq!(joins(&s), 0, "the deleted joint is not put back");
}

#[test]
fn a_drag_cannot_squeeze_a_3d_line_away() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0],[10,0,20]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": b, "axis": "z"}));
    let before = s.doc.to_json();
    // Dragging the top to x = 1e-6 would leave the run a micron long.
    let e = s.execute("sketch.move3d", &json!({"wire": b, "index": 1, "to": [0.000001, 0, 20]})).unwrap_err().to_string();
    assert!(e.contains("shrink"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn an_older_unjoined_path_is_joined_once_and_a_deleted_joint_stays_gone() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,1,1],[10,1,20]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    // As a design saved before 3D constraints: the path, no joints, not joined yet.
    let mut doc = (*s.doc).clone();
    let sk = doc.sketch_mut(sketch).unwrap();
    sk.wire_constraints.clear();
    sk.wires_joined = false;
    s.set_doc(doc);
    // A curve drawn elsewhere joins the old path too; constraining the first line keeps the second on it.
    run(&mut s, "sketch.line3d", json!({"points":[[50,0,0],[60,0,0]]}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    near(fit(&s, &b, 0), fit(&s, &a, 1));
    // Its only joint deleted (and every other constraint), the next one does not put it back.
    let ids: Vec<String> = s.doc.sketch(sketch).unwrap().wire_constraints.iter().map(|c| c.id.clone()).collect();
    run(&mut s, "sketch.delete", json!({"entities": ids}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": b, "axis": "z"}));
    let joins = s
        .doc
        .sketch(sketch)
        .unwrap()
        .wire_constraints
        .iter()
        .filter(|c| matches!(c.kind, solidcraft_sketch::WireConstraintKind::Coincident { .. }))
        .count();
    assert_eq!(joins, 0);
}

#[test]
fn a_motion_trace_curve_takes_no_constraints_and_counts_no_freedoms() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let t = run(&mut s, "sketch.spline3d", json!({"points":[[0,0,0],[5,2,1],[10,0,3]]}))["curves"][0].as_str().unwrap().to_string();
    let mut doc = (*s.doc).clone();
    doc.assembly.traces.push(solidcraft_doc::motion::MotionTrace {
        sketch,
        wire: t.clone(),
        occurrence: Vec::new(),
        point: solidcraft_doc::joints::JointOrigin::new(
            0,
            solidcraft_doc::joints::Snap::Frame { origin: Vec3::ZERO, z: Vec3::new(0.0, 0.0, 1.0), x: None },
        ),
        motion: solidcraft_doc::motion::TraceMotion::Study { study: 0 },
        samples: None,
        seeds: Vec::new(),
    });
    s.set_doc(doc);
    let e = s.execute("sketch.constraint.fix", &json!({"entity": format!("{t}.start")})).unwrap_err().to_string();
    assert!(e.contains("motion trace"), "{e}");
    let before = s.doc.to_json();
    for pick in [t.clone(), format!("{t}@0")] {
        let e = s.execute("sketch.move", &json!({"entities": [pick], "spatial": {"translate": [0,0,2]}})).unwrap_err().to_string();
        assert!(e.contains("motion trace"), "{e}");
        assert_eq!(s.doc.to_json(), before);
    }
    // Its fit points are no freedoms to take away: a line drawn beside it adds its own 6 only.
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,20,0],[10,20,5]]}));
    assert_eq!(r["sketch"]["dof"], 6, "{r}");
    assert_eq!(r["sketch"]["planar_dof"], 0, "{r}");
    // A copy that lands on the trace's end is not joined to it either, as a drawn curve is not.
    let l = r["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.move", json!({"entities": [l], "copy": true, "translate": [0, -20]}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(!sk.wire_constraints.iter().any(|c| c.kind.wires().iter().any(|w| *w == t)), "{:?}", sk.wire_constraints);
}

#[test]
fn a_move_that_breaks_a_constraint_in_a_group_too_large_to_solve_is_refused() {
    // A path of 521 points along X, each of its 520 lines held along X: more unknowns than one
    // solve takes, so the group is left as it is. Dragging a point off X is refused.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    // In two calls (a call takes at most 500 points), the second joined to the first's end.
    let mut lines = Vec::new();
    for (from, to) in [(0, 300), (299, 521)] {
        let path: Vec<[f64; 3]> = (from..to).map(|x| [f64::from(x), 0.0, 0.0]).collect();
        let r = run(&mut s, "sketch.line3d", json!({"points": path}));
        lines.extend(r["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()));
    }
    let mut doc = (*s.doc).clone();
    let sk = doc.sketch_mut(sketch).unwrap();
    for line in &lines {
        sk.add_wire_constraint(solidcraft_sketch::WireConstraintKind::AlongAxis { line: line.clone(), axis: solidcraft_sketch::Axis::X }).unwrap();
    }
    s.set_doc(doc);
    let before = s.doc.sketch(sketch).unwrap().wires.clone();
    let e = s.execute("sketch.move3d", &json!({"wire": lines[0], "index": 0, "to": [0, 5, 5]})).unwrap_err().to_string();
    assert!(e.contains("cannot hold"), "{e}");
    assert_eq!(s.doc.sketch(sketch).unwrap().wires, before, "nothing moved");
}

/// Where a fit point of 3D curve `wire` lands once the model is evaluated (parameters applied).
fn solved_fit(s: &Session, sketch: u64, wire: &str, index: usize) -> Vec3 {
    let world = s.world_state().unwrap();
    let sk = &world.sketch(sketch).unwrap().sketch;
    sk.wires[sk.wire_index(wire).unwrap()].fit[index]
}

#[test]
fn a_3d_line_placed_by_expressions_follows_the_parameters() {
    // The runner of #10608: a line on the tube top, from mid-length to 370 short of the end.
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "3500 mm"}));
    run(&mut s, "parameters.change", json!({"name": "shs", "expression": "150 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.line3d", json!({"points": [["len / 2", 0, "shs"], ["len - 370 mm", 0, "shs"]]}));
    let l = r["curves"][0].as_str().unwrap().to_string();
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(2), "a placed Fix per point: {r}");
    run(&mut s, "sketch.finish", json!({}));
    near(solved_fit(&s, sketch, &l, 0), Vec3::new(1750.0, 0.0, 150.0));
    near(solved_fit(&s, sketch, &l, 1), Vec3::new(3130.0, 0.0, 150.0));
    run(&mut s, "parameters.change", json!({"name": "shs", "expression": "120 mm"}));
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "3000 mm"}));
    near(solved_fit(&s, sketch, &l, 0), Vec3::new(1500.0, 0.0, 120.0));
    near(solved_fit(&s, sketch, &l, 1), Vec3::new(2630.0, 0.0, 120.0));
    // Renaming a parameter renames it in the point's expressions, and they still evaluate.
    run(&mut s, "parameters.rename", json!({"name": "shs", "new_name": "tube"}));
    run(&mut s, "parameters.change", json!({"name": "tube", "expression": "100 mm"}));
    near(solved_fit(&s, sketch, &l, 0), Vec3::new(1500.0, 0.0, 100.0));
    // An unknown parameter is refused, the design unchanged.
    let before = s.doc.to_json();
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    assert!(s.execute("sketch.point3d", &json!({"point": [0, "nope", 0]})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_3d_point_is_dimensioned_from_3d_and_2d_lines() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let flat = run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0]]}))["curves"][0].as_str().unwrap().to_string();
    let line = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 40], [50, 0, 40]]}))["curves"][0].as_str().unwrap().to_string();
    let point = run(&mut s, "sketch.point3d", json!({"point": [80, 6, 8]}))["point"].as_str().unwrap().to_string();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [point, flat], "value": 20}));
    assert_eq!(d["type"], "distance", "{d}");
    near(fit(&s, &point, 0), Vec3::new(80.0, 12.0, 16.0));
    let d = run(&mut s, "sketch.dimension", json!({"entities": [line, point], "type": "distance", "driven": true}));
    // 12 across and 24 down.
    assert!((d["measured"].as_f64().unwrap() - 720.0_f64.sqrt()).abs() < 1e-6, "{d}");
    // A point that starts on the line goes to the distance asked for.
    let on = run(&mut s, "sketch.point3d", json!({"point": [5, 0, 40]}))["point"].as_str().unwrap().to_string();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [on, line], "value": 2}));
    assert!((d["measured"].as_f64().unwrap() - 2.0).abs() < 1e-6, "{d}");
}

#[test]
fn symmetry_holds_3d_lines_across_an_origin_plane_and_a_model_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 20, "width": 20, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let draw = |s: &mut Session, points: Value| run(s, "sketch.line3d", json!({"points": points}))["curves"][0].as_str().unwrap().to_string();
    let a = draw(&mut s, json!([[10, 0, 5], [30, 0, 25]]));
    let b = draw(&mut s, json!([[-12, 1, 5], [-29, 0, 24]]));
    run(&mut s, "sketch.constraint.fix", json!({"entity": a}));
    let made = run(&mut s, "sketch.constraint.symmetry", json!({"a": a, "b": b, "line": "yz"}));
    assert_eq!(made["constraints"].as_array().unwrap().len(), 2, "{made}");
    near(fit(&s, &b, 0), Vec3::new(-10.0, 0.0, 5.0));
    near(fit(&s, &b, 1), Vec3::new(-30.0, 0.0, 25.0));
    // Across the box's side at x = 100.
    let q = run(&mut s, "sketch.point3d", json!({"point": [165, 3, 24]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.symmetry", json!({"a": format!("{a}.end"), "b": q, "line": {"face": [100, 10, 10]}}));
    near(fit(&s, &q, 0), Vec3::new(170.0, 0.0, 25.0));
    let e = s.execute("sketch.constraint.symmetry", &json!({"a": a, "b": b, "line": "x"})).unwrap_err().to_string();
    assert!(e.contains("across a plane"), "{e}");
    // What only the planar command does is refused, not read as something else.
    for (key, value) in [("point", json!("origin")), ("point", Value::Null), ("mode", json!("lines"))] {
        let mut p = json!({"a": a, "b": b, "line": "yz"});
        p[key] = value;
        let e = s.execute("sketch.constraint.symmetry", &p).unwrap_err().to_string();
        assert!(e.contains("leave out"), "{key}: {e}");
    }
}

#[test]
fn a_3d_arc_is_dimensioned_by_its_diameter_and_its_length() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    // Half a turn of radius 10, off the sketch plane.
    let arc = json!({"start": [-10, 0, 5], "through": [0, 0, 15], "end": [10, 0, 5]});
    let arc = run(&mut s, "sketch.arc3d", arc)["curves"][0].as_str().unwrap().to_string();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [arc], "type": "diameter", "value": 30}));
    assert_eq!(d["type"], "diameter", "{d}");
    assert!((d["measured"].as_f64().unwrap() - 30.0).abs() < 1e-6, "{d}");
    let l = run(&mut s, "sketch.dimension", json!({"entities": [arc], "type": "arc_length", "value": 40}));
    assert_eq!(l["type"], "arc_length", "{l}");
    assert!((l["measured"].as_f64().unwrap() - 40.0).abs() < 1e-6, "{l}");
    // An arc whose diameter is over the limit now takes one within it.
    let wide = json!({"start": [-6e5, 0, 0], "through": [0, 6e5, 0], "end": [6e5, 0, 0]});
    let wide = run(&mut s, "sketch.arc3d", wide)["curves"][0].as_str().unwrap().to_string();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [wide], "type": "diameter", "value": 1e6}));
    assert!((d["measured"].as_f64().unwrap() - 1e6).abs() < 1e-3, "{d}");
}

#[test]
fn dimensions_3d_drive_measure_and_follow_their_parameters() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[100,0,0],[100,0,60]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    // The run's length, as a new user parameter.
    let d = run(&mut s, "sketch.dimension", json!({"entities": [a], "value": "run = 120"}));
    assert_eq!((d["type"].as_str(), d["defined"].as_str()), (Some("length"), Some("run")), "{d}");
    assert!((d["measured"].as_f64().unwrap() - 120.0).abs() < 1e-6, "{d}");
    near(fit(&s, &a, 1), Vec3::new(120.0, 0.0, 0.0));
    // The rise: 60 along Z from the corner, and the angle between run and rise.
    let z = run(&mut s, "sketch.dimension", json!({"entities": [format!("{a}.end"), format!("{b}.end")], "type": "distance_z", "value": 80}));
    assert_eq!(z["type"], "distance_z", "{z}");
    let angle = run(&mut s, "sketch.dimension", json!({"entities": [a, b], "value": "90 deg"}));
    assert_eq!(angle["unit"], "deg", "{angle}");
    let top = fit(&s, &b, 1);
    assert!((top.x - 120.0).abs() < 1e-6 && top.y.abs() < 1e-6 && (top.z - 80.0).abs() < 1e-6, "{top:?}");
    // The parameter drives it after the sketch is closed.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "run", "expression": "150 mm"}));
    near(solved_fit(&s, sketch, &a, 1), Vec3::new(150.0, 0.0, 0.0));
    near(solved_fit(&s, sketch, &b, 1), Vec3::new(150.0, 0.0, 80.0));
    // A dimension the other constraints already settle is refused; driven, it measures.
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let before = s.doc.to_json();
    let e = s
        .execute("sketch.dimension", &json!({"entities": [format!("{a}.start"), format!("{a}.end")], "type": "distance_x"}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("already determined"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    let driven = run(&mut s, "sketch.dimension", json!({"entities": [format!("{a}.start"), format!("{b}.end")], "driven": true}));
    let diagonal = (150.0f64 * 150.0 + 80.0 * 80.0).sqrt();
    assert!((driven["measured"].as_f64().unwrap() - diagonal).abs() < 1e-6, "{driven}");
    // The dimensions' parameters are in use: not pruned, and they survive a save.
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let params = restored.sketch(sketch).unwrap().dimension_params().into_iter().cloned().collect::<Vec<_>>();
    assert_eq!(params.len(), 3, "{params:?}");
    for p in &params {
        assert!(restored.param(p).is_some(), "{p}");
    }
}

/// A run along X from a fixed start, dimensioned by parameter `run`, then a rise from its end.
fn run_and_rise(s: &mut Session) -> (u64, String, String) {
    run(s, "sketch.create", json!({"plane":"XY"}));
    run(s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let r = run(s, "sketch.line3d", json!({"points":[[0,0,0],[100,0,0],[100,0,60]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    run(s, "sketch.dimension", json!({"entities": [a], "value": "run = 100"}));
    (sketch, a, b)
}

#[test]
fn a_parameter_change_stores_the_3d_curves_where_it_puts_them() {
    let mut s = Session::default();
    let (sketch, a, b) = run_and_rise(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "run", "expression": "150 mm"}));
    // The stored sketch, not only the evaluated one: later edits start from it.
    let stored = |s: &Session, w: &str, i: usize| {
        let sk = s.doc.sketch(sketch).unwrap();
        sk.wires[sk.wire_index(w).unwrap()].fit[i]
    };
    near(stored(&s, &a, 1), Vec3::new(150.0, 0.0, 0.0));
    near(stored(&s, &b, 0), Vec3::new(150.0, 0.0, 0.0));
    // The rise's top, held by nothing, stayed put. Moving the corner works from where the
    // change put it, and fixing it holds it there.
    near(stored(&s, &b, 1), Vec3::new(100.0, 0.0, 60.0));
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    run(&mut s, "sketch.move3d", json!({"wire": b, "index": 0, "by": [0, 0, 0]}));
    near(stored(&s, &b, 0), Vec3::new(150.0, 0.0, 0.0));
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{b}.start")}));
    near(stored(&s, &b, 0), Vec3::new(150.0, 0.0, 0.0));
}

#[test]
fn a_parameter_change_that_breaks_the_3d_constraints_is_refused() {
    let mut s = Session::default();
    let (sketch, a, _) = run_and_rise(&mut s);
    // The run's end also fixed: changing its length can only conflict.
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.end")}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    let e = s.execute("parameters.change", &json!({"name": "run", "expression": "150 mm"})).unwrap_err().to_string();
    assert!(e.contains("3D constraints would conflict"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    let _ = sketch;
}

/// #23774 follow-up: a 2D dimension of a 3D sketch that uses the sketch's named 3D driven
/// dimension follows it in the same rebuild, also when that is the sketch's only named driven
/// dimension.
#[test]
fn a_2d_dimension_follows_a_named_3d_driven_dimension_of_its_sketch() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create3d", json!({}))["sketch"].as_u64().unwrap();
    let r = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0], [100, 0, 60]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": a, "axis": "x"}));
    run(&mut s, "sketch.dimension", json!({"entities": [a], "value": "rail = 120"}));
    run(&mut s, "sketch.dimension", json!({"entities": [format!("{a}.end"), format!("{b}.end")], "type": "distance_z", "value": 60}));
    run(&mut s, "sketch.dimension", json!({"entities": [a, b], "value": "90 deg"}));
    // The path's diagonal, a 3D driven dimension named `run3`: the sketch's only named one.
    let driven = run(&mut s, "sketch.dimension", json!({"entities": [format!("{a}.start"), format!("{b}.end")], "driven": true, "name": "run3"}));
    let diagonal = |rail: f64| (rail * rail + 60.0 * 60.0).sqrt();
    assert!((driven["measured"].as_f64().unwrap() - diagonal(120.0)).abs() < 1e-6, "{driven}");
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 50], [20, 50]], "infer": false}));
    let l = line["curve"].as_str().or_else(|| line["curves"][0].as_str()).unwrap().to_string();
    let half = run(&mut s, "sketch.dimension", json!({"entities": [l], "value": "run3 / 2"}))["param"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let length = |s: &Session| {
        let world = s.world_state().unwrap();
        let sk = &world.sketch(sketch).unwrap().sketch;
        sk.constraints.iter().find(|c| c.param.as_deref() == Some(half.as_str())).and_then(|c| c.kind.value()).unwrap()
    };
    assert!((length(&s) - diagonal(120.0) / 2.0).abs() < 1e-6, "{}", length(&s));
    // A longer rail: the diagonal grows, and the 2D line follows in the same rebuild.
    run(&mut s, "parameters.change", json!({"name": "rail", "expression": "150 mm"}));
    assert!((length(&s) - diagonal(150.0) / 2.0).abs() < 1e-6, "{}", length(&s));
}

#[test]
fn a_redundant_3d_dimension_can_be_placed_driven_and_toggled() {
    let mut s = Session::default();
    let (sketch, a, _) = run_and_rise(&mut s);
    // The run along X is its length already.
    let ends = json!([format!("{a}.start"), format!("{a}.end")]);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ends, "type": "distance_x", "if_redundant": "driven"}));
    assert_eq!((r["driven"].as_bool(), r["redundant"].as_bool()), (Some(true), Some(true)), "{r}");
    let k = r["constraint"].as_str().unwrap().to_string();
    // Making it driving would over-constrain: it stays driven.
    let before = s.doc.to_json();
    let e = s.execute("sketch.toggle_driven", &json!({"constraint": k})).unwrap_err().to_string();
    assert!(e.contains("stays driven"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    // The length dimension made driven frees the run; the X distance can then drive it.
    let length = s.doc.sketch(sketch).unwrap().wire_constraints.iter().find(|c| c.param.is_some()).unwrap().id.clone();
    run(&mut s, "sketch.toggle_driven", json!({"constraint": length, "driven": true}));
    let r = run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": false}));
    assert_eq!(r["driven"], false, "{r}");
    let e = s.execute("sketch.dimension_text", &json!({"dimension": k, "at": [1, 2]})).unwrap_err().to_string();
    assert!(e.contains("#10617"), "{e}");
}

/// A 3D sketch with a point fixed at the origin and one 12 mm along X and 16 mm along Y from it, `z`
/// up. Only its height is free, and it is sqrt(12² + 16² + z²) mm from the origin. Returns the ids.
fn point_over_a_corner(s: &mut Session, z: i32) -> (String, String) {
    run(s, "sketch.create3d", json!({}));
    let [o, p] =
        [json!([0, 0, 0]), json!([12, 16, z])].map(|at| run(s, "sketch.point3d", json!({"point": at}))["point"].as_str().unwrap().to_string());
    run(s, "sketch.constraint.fix", json!({"entity": o}));
    for (axis, value) in [("distance_x", 12), ("distance_y", 16)] {
        run(s, "sketch.dimension", json!({"entities": [o, p], "type": axis, "value": value}));
    }
    (o, p)
}

/// At 20 mm the point is level with the origin and cannot leave it: the distance drives it, and it
/// is not one the others settle (#44708).
#[test]
fn a_3d_distance_at_its_shortest_drives() {
    let mut s = Session::default();
    let (o, p) = point_over_a_corner(&mut s, 0);
    let distance = |value: f64| json!({"entities": [o, p], "value": value, "if_redundant": "driven"});
    let r = run(&mut s, "sketch.dimension", distance(20.0));
    assert!(r["driven"].is_null() && r["redundant"].is_null() && r["sketch"]["dof"] == 0, "{r}");
    let k = r["constraint"].as_str().unwrap().to_string();
    near(fit(&s, &p, 0), Vec3::new(12.0, 16.0, 0.0));
    assert!(s.execute("sketch.move3d", &json!({"wire": p, "index": 0, "to": [12, 16, 0.1]})).is_err(), "it holds");
    // The same distance again is refused, and one along Z says nothing new: it is 0 already.
    assert!(s.execute("sketch.dimension", &distance(20.0)).is_err());
    let r = run(&mut s, "sketch.dimension", json!({"entities": [o, p], "type": "distance_z", "if_redundant": "driven"}));
    assert_eq!((r["driven"].as_bool(), r["redundant"].as_bool()), (Some(true), Some(true)), "{r}");

    // As a reference it lets the point go: 25 mm from the origin at 15 mm up. Driving again it keeps
    // that, and 20 mm brings the point back.
    let r = run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    assert_eq!(r["sketch"]["dof"], 1, "{r}");
    run(&mut s, "sketch.move3d", json!({"wire": p, "index": 0, "to": [12, 16, 15]}));
    let r = run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": false}));
    assert_eq!(r["sketch"]["dof"], 0, "{r}");
    near(fit(&s, &p, 0), Vec3::new(12.0, 16.0, 15.0));
}

/// 25 mm has a height on either side and keeps the one it is on, 20 mm ends level with the origin,
/// and 19.999 mm is refused, the design unchanged.
#[test]
fn a_3d_distance_near_its_shortest_solves_from_both_sides() {
    for z in [15, 0, -15] {
        for (value, height) in [(25.0, 15.0), (20.0, 0.0)] {
            let mut s = Session::default();
            let (o, p) = point_over_a_corner(&mut s, z);
            let r = run(&mut s, "sketch.dimension", json!({"entities": [o, p], "value": value}));
            assert_eq!(r["sketch"]["dof"], 0, "{value} from {z}: {r}");
            let up = fit(&s, &p, 0).z;
            assert!((up.abs() - height).abs() < 1e-6 && up * f64::from(z) >= -1e-9, "{value} from {z}: {up}");
        }
        let mut s = Session::default();
        let (o, p) = point_over_a_corner(&mut s, z);
        let before = s.doc.to_json();
        assert!(s.execute("sketch.dimension", &json!({"entities": [o, p], "value": 19.999})).is_err(), "from {z}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn an_angle_at_a_corner_is_the_corner_s_angle() {
    // A bracket drawn as a run out and a return leg back over it (180° apart at the corner).
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[100,0,0],[50,0,40]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(&mut s, "sketch.constraint.fix", json!({"entity": a}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": [a, b], "value": "60 deg"}));
    assert!((d["measured"].as_f64().unwrap() - 60.0).abs() < 1e-6, "{d}");
    // The leg leans back over the run at 60° from the corner, as on a drawing.
    let (corner, tip) = (fit(&s, &b, 0), fit(&s, &b, 1));
    let leg = tip - corner;
    assert!(leg.x < 0.0 && (leg.x / leg.len() + 0.5).abs() < 1e-9, "{leg:?}");
}

#[test]
fn a_driven_3d_dimension_takes_any_value_it_measures_through_edits() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    // A reference distance between two points that are then joined: it measures 0.
    let p = run(&mut s, "sketch.point3d", json!({"point":[0,0,0]}))["point"].as_str().unwrap().to_string();
    let q = run(&mut s, "sketch.point3d", json!({"point":[5,0,0]}))["point"].as_str().unwrap().to_string();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [p, q], "driven": true}));
    assert!(d["created"]["dimensions"].as_array().is_some_and(|a| a.len() == 1), "listed as a dimension: {d}");
    run(&mut s, "sketch.constraint.coincident", json!({"a": p, "b": q}));
    // The sketch still evaluates and takes edits, planar ones too.
    run(&mut s, "sketch.point3d", json!({"point":[1,2,3]}));
    run(&mut s, "sketch.line", json!({"points":[[2,3],[10,4]]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    // A reference length of 1.5 km.
    let l = run(&mut s, "sketch.line3d", json!({"points":[[0,10,0],[1500000,10,0]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.dimension", json!({"entities": [l], "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - 1.5e6).abs() < 1e-3, "{r}");
}

/// A driven (reference) dimension measures: moving what it measures is allowed and it takes the
/// new value. A driving one still holds its curve.
#[test]
fn a_move_changes_what_a_driven_3d_dimension_measures() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0],[10,8,6]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    let arc = run(&mut s, "sketch.arc3d", json!({"start":[40,0,0],"through":[45,5,0],"end":[50,0,0]}))["curves"][0].as_str().unwrap().to_string();
    let value =
        |s: &Session, k: &str| s.doc.sketch(sketch).unwrap().wire_constraints.iter().find(|c| c.id == k).and_then(|c| c.kind.value()).unwrap();
    let dim = |s: &mut Session, entities: Value| {
        let d = run(s, "sketch.dimension", json!({"entities": entities, "driven": true}));
        assert_eq!(d["driven"], true, "{d}");
        d["constraint"].as_str().unwrap().to_string()
    };
    let length = dim(&mut s, json!([a]));
    let angle = dim(&mut s, json!([a, b]));
    let radius = dim(&mut s, json!([arc]));
    // Beside the joint drawing made, then beside a fix too.
    run(&mut s, "sketch.move3d", json!({"wire": a, "index": 0, "to": [-5, 0, 0]}));
    assert!((value(&s, &length) - 15.0).abs() < 1e-9);
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}.start")}));
    run(&mut s, "sketch.move3d", json!({"wire": b, "index": 1, "to": [10, 0, 9]}));
    assert!((value(&s, &angle) - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{}", value(&s, &angle));
    run(&mut s, "sketch.move3d", json!({"wire": arc, "index": 1, "to": [45, 2, 0]}));
    assert!((value(&s, &radius) - 7.25).abs() < 1e-9, "{}", value(&s, &radius));
    // A driving length still refuses a move that would break it.
    run(&mut s, "sketch.dimension", json!({"entities": [b], "value": "9 mm"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{b}.end")}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.move3d", &json!({"wire": b, "index": 0, "to": [10, 3, 3]})).unwrap_err().to_string();
    assert!(e.contains("cannot hold"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_parameter_value_a_3d_dimension_cannot_take_is_refused() {
    let mut s = Session::default();
    let (_, _, _) = run_and_rise(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    for bad in ["0 mm", "-5 mm", "2000000 mm"] {
        let before = s.doc.to_json();
        let e = s.execute("parameters.change", &json!({"name": "run", "expression": bad})).unwrap_err().to_string();
        assert!(e.contains("not changed"), "{bad}: {e}");
        assert_eq!(s.doc.to_json(), before, "{bad}");
    }
}

#[test]
fn a_settled_angle_between_long_oblique_lines_is_placed_driven() {
    // A corner of 53.13010235…° between 300 and 500 mm lines, both fixed: the angle is settled,
    // and its value must not be rounded into a conflict.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[300,0,0],[0,400,0]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(&mut s, "sketch.constraint.fix", json!({"entities": [a, b]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": [a, b], "if_redundant": "driven"}));
    assert_eq!((d["driven"].as_bool(), d["redundant"].as_bool()), (Some(true), Some(true)), "{d}");
}

#[test]
fn a_new_3d_dimension_s_bad_value_is_refused_as_its_value() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let l = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,1,2]]}))["curves"][0].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let e = s.execute("sketch.dimension", &json!({"entities": [l], "value": "-4 mm"})).unwrap_err().to_string();
    assert!(e.contains("value:") && !e.contains("k1:") && !e.contains("k2:"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

fn plane_3d_sketch() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Lifted"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    (s, sketch)
}

/// A line's end on the plane leaves it: both lines through it become drawn 3D lines through the
/// same places, joined at the moved point; one undo puts the plane lines back. #7186: lines drawn
/// with the ordinary Line tool in a 3D sketch stayed on its plane, and `sketch.move3d` of a line's
/// end was refused ("`l1.end` is not an editable drawn 3D curve").
#[test]
fn a_plane_point_lifts_the_lines_through_it() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,5]]}));
    let lines: Vec<String> = s.doc.sketch(sketch).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    assert_eq!(lines.len(), 2);
    let before = s.doc.sketch(sketch).unwrap().clone();
    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{}.end", lines[0]), "by":[0,0,4]}));
    assert_eq!(r["moved"], 2, "{r}");
    let made: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(made.len(), 2, "{r}");
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.curves.iter().all(|c| !lines.contains(&c.id)), "the plane lines are gone");
    let fit = |id: &str| sk.wires[sk.wire_index(id).unwrap()].fit.clone();
    let (a, b) = (fit(&made[0]), fit(&made[1]));
    near(a[0], Vec3::new(0.0, 0.0, 0.0));
    near(a[1], Vec3::new(10.0, 0.0, 4.0));
    near(b[0], Vec3::new(10.0, 0.0, 4.0));
    near(b[1], Vec3::new(10.0, 5.0, 0.0));
    run(&mut s, "edit.undo", json!({}));
    let back = s.doc.sketch(sketch).unwrap();
    assert_eq!((&back.curves, &back.wires, &back.points), (&before.curves, &before.wires, &before.points));
}

/// A fit-point spline's middle point and a lone point leave the plane too; `to` is a world
/// point.
#[test]
fn a_spline_fit_point_and_a_lone_point_lift() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points":[[0,0],[10,5],[20,0]]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let solidcraft_sketch::CurveKind::Spline { pts, .. } = &sk.curves[0].kind else { panic!("{:?}", sk.curves[0].kind) };
    let middle = sk.points[pts[1]].id.clone();
    let r = run(&mut s, "sketch.move3d", json!({"point": middle, "to":[10,5,7]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let w = &sk.wires[sk.wire_index(r["curves"][0].as_str().unwrap()).unwrap()];
    assert_eq!(w.fit.len(), 3);
    near(w.fit[0], Vec3::new(0.0, 0.0, 0.0));
    near(w.fit[1], Vec3::new(10.0, 5.0, 7.0));
    near(w.fit[2], Vec3::new(20.0, 0.0, 0.0));
    assert!(sk.curves.is_empty());

    run(&mut s, "sketch.point", json!({"point":[3,4]}));
    let lone = s.doc.sketch(sketch).unwrap().points.last().unwrap().id.clone();
    let r = run(&mut s, "sketch.move3d", json!({"point": lone, "by":[0,0,-2]}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.points.iter().all(|p| p.id != lone), "the plane point is gone");
    let w = &sk.wires[sk.wire_index(r["curves"][0].as_str().unwrap()).unwrap()];
    assert_eq!(w.fit.len(), 1);
    near(w.fit[0], Vec3::new(3.0, 4.0, -2.0));
}

/// What can't leave the plane says so, and changes nothing: a circle's centre, a point in a
/// flat sketch, `wire` and `point` together.
#[test]
fn a_plane_point_lift_refuses_what_it_cannot_lift() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"diameter":10,"id":"c1"}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.move3d", &json!({"point":"c1.center","by":[0,0,1]})).unwrap_err().to_string();
    assert!(e.contains("is a circle"), "{e}");
    let e = s.execute("sketch.move3d", &json!({"point":"c1.center","wire":"w1","by":[0,0,1]})).unwrap_err().to_string();
    assert!(e.contains("not both"), "{e}");
    assert!(s.execute("sketch.move3d", &json!({"point":"nope","by":[0,0,1]})).is_err());
    assert!(s.execute("sketch.move3d", &json!({"point":"origin","by":[0,0,1]})).is_err());
    assert_eq!(s.doc.to_json(), before, "a refused lift changes nothing");
    run(&mut s, "sketch.options", json!({"sketch_3d":false}));
    run(&mut s, "sketch.line", json!({"points":[[20,0],[30,0]]}));
    let l = s.doc.sketch(sketch).unwrap().curves.last().unwrap().id.clone();
    let e = s.execute("sketch.move3d", &json!({"point": format!("{l}.end"),"by":[0,0,1]})).unwrap_err().to_string();
    assert!(e.contains("3D Sketch"), "{e}");
    assert!(s.doc.sketch(sketch).unwrap().wires.is_empty());
}

// The next two tests come from #7665 (Gabe's split of #4432), adapted to this reply's keys.

/// A spline's middle fit point lifts: the reply says where the point is now (`wire`, `index`),
/// so it can be moved again as a drawn point; two undos put the plane spline back.
#[test]
fn a_lifted_spline_point_moves_again_by_wire_and_index() {
    let (mut s, sketch) = plane_3d_sketch();
    let spline = run(&mut s, "sketch.spline.fit_point", json!({"points":[[0,0],[10,5],[20,0]]}))["curves"][0].as_str().unwrap().to_string();
    let sk = s.doc.sketch(sketch).unwrap();
    let solidcraft_sketch::CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index(&spline).unwrap()].kind else { panic!("a spline") };
    let middle = sk.points[pts[1]].id.clone();
    let before = s.doc.to_json();
    let r = run(&mut s, "sketch.move3d", json!({"point": middle, "by": [0, 0, 7]}));
    assert_eq!(r["index"], 1, "{r}");
    let wire = r["wire"].as_str().unwrap().to_string();
    assert_eq!(r["curves"][0], wire.as_str());
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.curve_index(&spline).is_none(), "the plane spline is gone");
    let w = &sk.wires[sk.wire_index(&wire).unwrap()];
    near(w.fit[0], Vec3::new(0.0, 0.0, 0.0));
    near(w.fit[1], Vec3::new(10.0, 5.0, 7.0));
    near(w.fit[2], Vec3::new(20.0, 0.0, 0.0));
    run(&mut s, "sketch.move3d", json!({"wire": wire, "index": 2, "by": [0, 0, -3]}));
    near(s.doc.sketch(sketch).unwrap().wires.iter().find(|x| x.id == wire).unwrap().fit[2], Vec3::new(20.0, 0.0, -3.0));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// Lines joined at the grabbed point (a polyline's corner) lift together and stay joined there;
/// their far ends stay put.
#[test]
fn lines_through_a_lifted_corner_stay_joined() {
    let (mut s, sketch) = plane_3d_sketch();
    let first = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,10]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{first}.end"), "to": [10, 0, 5]}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 2, "{r}");
    let fits: Vec<Vec<Vec3>> = s.doc.sketch(sketch).unwrap().wires.iter().map(|w| w.fit.clone()).collect();
    assert!(fits.iter().all(|f| f.iter().any(|p| p.dist(Vec3::new(10.0, 0.0, 5.0)) < 1e-9)), "{fits:?}");
    assert!(
        fits.iter().flatten().any(|p| p.dist(Vec3::new(0.0, 0.0, 0.0)) < 1e-9)
            && fits.iter().flatten().any(|p| p.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-9),
        "{fits:?}"
    );
}

/// Off the identity frame: on XZ at offset 5 the plane point (10,0) is world (10,5,0). A line's
/// end lifted `by` [0,0,4] lands at world (10,5,4); the other line keeps its far end at (10,5,-5).
#[test]
fn a_plane_point_lift_on_xz_offset_by_is_world() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XZ","offset":5,"name":"Lifted XZ"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,5]]}));
    let lines: Vec<String> = s.doc.sketch(sketch).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{}.end", lines[0]), "by":[0,0,4]}));
    assert_eq!(r["moved"], 2, "{r}");
    let made: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let sk = s.doc.sketch(sketch).unwrap();
    let fit = |id: &str| sk.wires[sk.wire_index(id).unwrap()].fit.clone();
    let (a, b) = (fit(&made[0]), fit(&made[1]));
    near(a[0], Vec3::new(0.0, 5.0, 0.0));
    near(a[1], Vec3::new(10.0, 5.0, 4.0));
    near(b[0], Vec3::new(10.0, 5.0, 4.0));
    near(b[1], Vec3::new(10.0, 5.0, -5.0));
}

/// The same on XZ offset 5, lifted `to` a world point: the drawn fit point is that point.
#[test]
fn a_plane_point_lift_on_xz_offset_to_is_world() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XZ","offset":5,"name":"Lifted XZ to"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,5]]}));
    let lines: Vec<String> = s.doc.sketch(sketch).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{}.end", lines[0]), "to":[12,5,3]}));
    let made: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let sk = s.doc.sketch(sketch).unwrap();
    let fit = |id: &str| sk.wires[sk.wire_index(id).unwrap()].fit.clone();
    let (a, b) = (fit(&made[0]), fit(&made[1]));
    near(a[0], Vec3::new(0.0, 5.0, 0.0));
    near(a[1], Vec3::new(12.0, 5.0, 3.0));
    near(b[0], Vec3::new(12.0, 5.0, 3.0));
    near(b[1], Vec3::new(10.0, 5.0, -5.0));
}

/// Inside a moved, turned component: the plane point (10,0,0) of the moved occurrence is world
/// (20,40,40). Lifted `to` world (20,40,44), the drawn fit point is (20,40,44) in world and
/// (10,0,4) in the component's own coordinates (the inverse of the occurrence move).
#[test]
fn a_plane_point_lift_to_world_inside_a_moved_component() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,5]]}));
    let lines: Vec<String> = s.doc.sketch(sketch).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{}.end", lines[0]), "to":[20,40,44]}));
    let made: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let sk = s.doc.sketch(sketch).unwrap();
    near(sk.wires[sk.wire_index(&made[0]).unwrap()].fit[1], Vec3::new(10.0, 0.0, 4.0));
    let world = s.world_state().unwrap();
    let ws = &world.sketch(sketch).unwrap().sketch;
    near(ws.wires[ws.wire_index(&made[0]).unwrap()].fit[1], Vec3::new(20.0, 40.0, 44.0));
    near(ws.wires[ws.wire_index(&made[1]).unwrap()].fit[0], Vec3::new(20.0, 40.0, 44.0));
}

/// `index` names a fit point of a `wire`; with `point` it would be silently dropped, so it is
/// refused and the doc is untouched.
#[test]
fn a_plane_point_lift_refuses_an_index() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    let l = s.doc.sketch(sketch).unwrap().curves[0].id.clone();
    let before = s.doc.to_json();
    let e = s.execute("sketch.move3d", &json!({"point": format!("{l}.end"), "index": 2, "to": [0, 0, 1]})).unwrap_err().to_string();
    assert!(e.contains("`index` goes with `wire`"), "{e}");
    assert_eq!(s.doc.to_json(), before, "a refused lift changes nothing");
}

/// Lifting a rectangle's corner: the two lines through it become drawn lines whose far ends sit
/// on the two plane corners they came from. The two plane lines left keep the constraints on
/// them; the two constraints on the lifted lines are gone. Moving a remaining plane corner
/// afterwards moves the plane point but not the drawn line's end: they are not joined.
#[test]
fn a_rectangle_corner_lift_says_what_stays() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]}));
    let corner = s.doc.sketch(sketch).unwrap().points.iter().find(|p| p.pos.x == 20.0 && p.pos.y == 10.0).unwrap().id.clone();
    let r = run(&mut s, "sketch.move3d", json!({"point": corner, "by":[0,0,5]}));
    assert_eq!(r["moved"], 2, "{r}");
    let sk = s.doc.sketch(sketch).unwrap();
    // (a) the far ends are the remaining plane corners (20,0) and (0,10), and the lifted corner is (20,10,5).
    let fit = |id: &str| sk.wires[sk.wire_index(id).unwrap()].fit.clone();
    let (a, b) = (fit(r["curves"][0].as_str().unwrap()), fit(r["curves"][1].as_str().unwrap()));
    near(a[0], Vec3::new(20.0, 0.0, 0.0));
    near(a[1], Vec3::new(20.0, 10.0, 5.0));
    near(b[0], Vec3::new(20.0, 10.0, 5.0));
    near(b[1], Vec3::new(0.0, 10.0, 0.0));
    // (b) the lifted lines' constraints are gone (Horizontal on the top, Vertical on the right),
    // the rest stay with their renumbered lines; no dimension was there to lose.
    let kinds: Vec<String> = sk.constraints.iter().map(|c| format!("{:?}", c.kind)).collect();
    assert_eq!(kinds, ["Horizontal { l: 0 }", "Vertical { l: 1 }", "Coincident { p: 0, q: 1 }"], "{kinds:?}");
    assert!(sk.constraints.iter().all(|c| c.param.is_none()));
    // (c) moving the remaining plane corner (20,0) to (25,0) moves the plane point, not the drawn end.
    let corner_20 = sk.points.iter().find(|p| p.pos.x == 20.0 && p.pos.y == 0.0).unwrap().id.clone();
    run(&mut s, "sketch.move_point", json!({"point": corner_20, "to": [25, 0]}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.points.iter().any(|p| p.pos.x == 25.0 && p.pos.y == 0.0));
    near(sk.wires[sk.wire_index(r["curves"][0].as_str().unwrap()).unwrap()].fit[0], Vec3::new(20.0, 0.0, 0.0));
}

/// Move/Copy's `z` takes what moved off the plane as drawn 3D curves.
#[test]
fn move_with_z_lifts_the_moved_curves() {
    let (mut s, sketch) = plane_3d_sketch();
    let line = run(&mut s, "sketch.line", json!({"points":[[3,3],[13,3]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.move", json!({"entities":[line], "translate":[1,2], "z": 4}));
    let wire = r["curves"][0].as_str().unwrap().to_string();
    let sk = s.doc.sketch(sketch).unwrap();
    let w = &sk.wires[sk.wire_index(&wire).unwrap()];
    near(w.fit[0], Vec3::new(4.0, 5.0, 4.0));
    near(w.fit[1], Vec3::new(14.0, 5.0, 4.0));
}

#[test]
fn move_with_z_joins_the_lifted_curves_where_they_meet() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.line3d", json!({"points":[[50,50,0],[60,50,5]]}));
    let lines: Vec<String> = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,10]]}))["curves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let r = run(&mut s, "sketch.move", json!({"entities": lines, "translate":[0,0], "z": 4}));
    let made: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(made.len(), 2, "{r}");
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.wire_constraints.iter().any(|c| made.iter().all(|w| c.kind.wires().contains(&w.as_str()))), "{:?}", sk.wire_constraints);
}

/// Points placed on the plane first move off it with Move/Copy's `z`: each becomes a drawn 3D
/// point that far up. A copy leaves the point and lifts its copy. A fit point of a spline picked
/// on its own lifts just that point; the spline's other points stay.
#[test]
fn move_with_z_lifts_picked_points_too() {
    let (mut s, sketch) = plane_3d_sketch();
    let a = run(&mut s, "sketch.point", json!({"point":[2,2]}))["created"]["points"][0].as_str().unwrap().to_string();
    let b = run(&mut s, "sketch.point", json!({"point":[5,6]}))["created"]["points"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.move", json!({"entities":[a, b], "translate":[0,0], "z": 3}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 2, "{r}");
    let sk = s.doc.sketch(sketch).unwrap();
    let fits: Vec<Vec3> = sk.wires.iter().flat_map(|w| w.fit.clone()).collect();
    assert!(fits.iter().any(|p| p.dist(Vec3::new(2.0, 2.0, 3.0)) < 1e-9) && fits.iter().any(|p| p.dist(Vec3::new(5.0, 6.0, 3.0)) < 1e-9), "{fits:?}");
    assert!(sk.points.iter().skip(1).all(|p| p.id != a && p.id != b), "the plane points went");
    let c = run(&mut s, "sketch.point", json!({"point":[8,1]}))["created"]["points"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.move", json!({"entities":[c.clone()], "translate":[0,0], "z": -2, "copy": true}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.resolve_point(&c).is_some(), "the original stays");
    assert!(sk.wires.iter().flat_map(|w| w.fit.clone()).any(|p| p.dist(Vec3::new(8.0, 1.0, -2.0)) < 1e-9));
    let spline = run(&mut s, "sketch.spline.fit_point", json!({"points":[[0,10],[5,14],[10,10]]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let ci = sk.curve_index(spline["curves"][0].as_str().unwrap()).unwrap();
    let solidcraft_sketch::CurveKind::Spline { pts, .. } = &sk.curves[ci].kind else { panic!("not a spline") };
    let mid = sk.points[pts[1]].id.clone();
    let r = run(&mut s, "sketch.move", json!({"entities":[mid], "translate":[0,0], "z": 4}));
    let sk = s.doc.sketch(sketch).unwrap();
    let w = r["curves"].as_array().unwrap().iter().filter_map(|c| c.as_str()).find_map(|id| sk.wire_index(id).map(|i| &sk.wires[i])).unwrap();
    near(w.fit[0], Vec3::new(0.0, 10.0, 0.0));
    near(w.fit[1], Vec3::new(5.0, 14.0, 4.0));
}

#[test]
fn moving_a_line_and_a_lone_point_off_the_plane_keeps_the_other_lines() {
    let (mut s, sketch) = plane_3d_sketch();
    let l1 = run(&mut s, "sketch.line", json!({"points":[[20,0],[30,0]]}))["curves"][0].as_str().unwrap().to_string();
    let p = run(&mut s, "sketch.point", json!({"point":[25,5]}))["created"]["points"][0].as_str().unwrap().to_string();
    let l2 = run(&mut s, "sketch.line", json!({"points":[[20,10],[30,10]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.move", json!({"entities":[l1, p.clone()], "translate":[0,0], "z": 5}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.curve_index(&l2).is_some(), "the other line stays: {r}");
    let at = |end: &str, x: f64, y: f64| {
        sk.resolve_point(&format!("{l2}.{end}")).is_some_and(|i| (sk.points[i].pos.x - x).abs() < 1e-9 && (sk.points[i].pos.y - y).abs() < 1e-9)
    };
    assert!(at("start", 20.0, 10.0) && at("end", 30.0, 10.0), "the other line is where it was");
    assert!(sk.point_index(&p).is_none(), "the plane point went");
    let fits: Vec<Vec3> = sk.wires.iter().flat_map(|w| w.fit.clone()).collect();
    assert!(fits.iter().any(|q| q.dist(Vec3::new(25.0, 5.0, 5.0)) < 1e-9), "{fits:?}");
}

/// What can't leave the plane says so and changes nothing: `z` on an ellipse is refused, the
/// doc is the same afterwards.
#[test]
fn move_z_refuses_an_ellipse_and_changes_nothing() {
    let (mut s, _) = plane_3d_sketch();
    let e = run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":5}))["curves"][0].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let err = s.execute("sketch.move", &json!({"entities":[e],"translate":[1,0],"z":2})).unwrap_err().to_string();
    assert!(err.contains("is an ellipse"), "{err}");
    assert_eq!(s.doc.to_json(), before, "a refused lift changes nothing");
}

/// The exact circle `id` of `sketch`: its centre, its in-plane axes and its radius.
fn exact_circle(s: &Session, sketch: u64, id: &str) -> (Vec3, Vec3, Vec3, f64) {
    use solidcraft_kernel::api::record::brep::{Curve, Frame};
    let sk = s.doc.sketch(sketch).unwrap();
    let w = &sk.wires[sk.wire_index(id).unwrap_or_else(|| panic!("no 3D curve `{id}`: {:?}", sk.wires))];
    assert!(w.fit.is_empty() && w.arc.is_none(), "one exact circle, not drawn arcs or a spline: {w:?}");
    let [piece] = w.exact.as_slice() else { panic!("one exact piece: {:?}", w.exact) };
    let Curve::Circle { frame: Frame { origin, x_axis, y_axis }, radius } = &piece.curve else { panic!("a circle: {:?}", piece.curve) };
    let v = |a: &[f64; 3]| Vec3::new(a[0], a[1], a[2]);
    (v(origin), v(x_axis), v(y_axis), *radius)
}

/// #35496: `z` takes a whole circle off the plane, with the in-plane turn and move before it, as
/// one exact circle that keeps its id: its centre where the move put it, its radius, its plane
/// parallel to the sketch's. It is a closed 3D profile, and saving and opening keeps it so.
#[test]
fn move_z_takes_a_circle_off_the_plane_as_one_exact_circle() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":50}));
    let r = run(&mut s, "sketch.move", json!({"entities":["c1"],"angle":-10,"z":10,"translate":[-26,0],"copy":false}));
    assert_eq!(r["curves"], json!(["c1"]), "{r}");
    let check = |s: &mut Session| {
        let sk = s.doc.sketch(sketch).unwrap();
        assert!(sk.curves.is_empty(), "the plane circle went");
        assert_eq!(sk.points.len(), 1, "only the origin is left: the circle's centre went");
        let (centre, x, y, radius) = exact_circle(s, sketch, "c1");
        // Turned -10 degrees about the origin (its centre stays there), moved by (-26, 0) and 10 up.
        near(centre, Vec3::new(-26.0, 0.0, 10.0));
        assert!((radius - 50.0).abs() < 1e-9, "{radius}");
        // Its plane is the sketch's (XY) raised: both axes have no Z.
        assert!(x.z.abs() < 1e-12 && y.z.abs() < 1e-12, "{x:?} {y:?}");
        let info = run(s, "sketch.inspect", json!({"sketch": sketch}));
        let profiles = info["profiles_3d"].as_array().unwrap();
        assert_eq!(profiles.len(), 1, "{info}");
        assert_eq!(profiles[0]["curves"], json!(["c1"]));
        let area = profiles[0]["area_mm2"].as_f64().unwrap();
        assert!((area - std::f64::consts::PI * 2500.0).abs() < 1.0, "{area}");
        let normal = &profiles[0]["plane"]["normal"];
        assert!((normal[2].as_f64().unwrap().abs() - 1.0).abs() < 1e-9, "{normal}");
    };
    check(&mut s);
    let saved = s.doc.to_json();
    let mut reopened = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), ..Default::default() };
    reopened.refresh();
    check(&mut reopened);
}

/// #35496: a circle off the plane, by `z` or by world Move (`spatial`), takes the ordinary Move
/// and Copy (`translate`, `angle`, `z`) and stays one exact circle. A drawn point pick on it and
/// a linked 3D curve are still refused.
#[test]
fn an_exact_circle_off_the_plane_takes_ordinary_move_and_copy() {
    for spatial in [false, true] {
        let (mut s, sketch) = plane_3d_sketch();
        run(&mut s, "sketch.circle.center", json!({"center":[10,0],"radius":5}));
        let lift = if spatial { json!({"entities":["c1"],"spatial":{"translate":[0,0,10]}}) } else { json!({"entities":["c1"],"z":10}) };
        run(&mut s, "sketch.move", lift);
        let circle_at = |s: &Session, id: &str, centre: Vec3| {
            let (c, x, y, radius) = exact_circle(s, sketch, id);
            near(c, centre);
            assert!((radius - 5.0).abs() < 1e-9, "{spatial}: {radius}");
            assert!(x.z.abs() < 1e-12 && y.z.abs() < 1e-12, "{spatial}: the plane stays parallel: {x:?} {y:?}");
        };
        let closed = |s: &mut Session| {
            let info = run(s, "sketch.inspect", json!({"sketch": sketch}));
            info["profiles_3d"].as_array().unwrap().len()
        };
        circle_at(&s, "c1", Vec3::new(10.0, 0.0, 10.0));
        run(&mut s, "sketch.move", json!({"entities":["c1"],"translate":[1,0]}));
        circle_at(&s, "c1", Vec3::new(11.0, 0.0, 10.0));
        assert_eq!(s.doc.sketch(sketch).unwrap().wires.len(), 1);
        assert_eq!(closed(&mut s), 1, "{spatial}");
        run(&mut s, "sketch.move", json!({"entities":["c1"],"angle":90}));
        circle_at(&s, "c1", Vec3::new(0.0, 11.0, 10.0));
        run(&mut s, "sketch.move", json!({"entities":["c1"],"z":5}));
        circle_at(&s, "c1", Vec3::new(0.0, 11.0, 15.0));
        assert_eq!(closed(&mut s), 1, "{spatial}");
        run(&mut s, "sketch.move", json!({"entities":["c1"],"translate":[0,20],"copy":true}));
        circle_at(&s, "c1", Vec3::new(0.0, 11.0, 15.0));
        let sk = s.doc.sketch(sketch).unwrap().clone();
        assert_eq!(sk.wires.len(), 2, "{spatial}: {:?}", sk.wires);
        let copy = sk.wires[1].id.clone();
        assert_ne!(copy, "c1");
        circle_at(&s, &copy, Vec3::new(0.0, 31.0, 15.0));
        sk.validate_wires().unwrap();
        assert_eq!(closed(&mut s), 2, "{spatial}");
        // A drawn point of an exact circle has no meaning; a linked 3D curve stays put.
        let e = s.execute("sketch.move", &json!({"entities":["c1@0"],"translate":[1,0]})).unwrap_err().to_string();
        assert!(e.contains("exact curve"), "{e}");
        let mut linked = sk.wires[0].clone();
        linked.id = "ref".into();
        linked.link = Some("e1".into());
        s.doc_mut().sketch_mut(sketch).unwrap().wires.push(linked);
        let before = s.doc.to_json();
        for copy in [false, true] {
            assert!(s.execute("sketch.move", &json!({"entities":["ref"],"translate":[1,0],"copy":copy})).is_err(), "{spatial} {copy}");
            assert_eq!(s.doc.to_json(), before);
        }
    }
}

/// `z` lifts an arc too (#24977): it becomes an exact drawn 3D arc through its start, middle
/// and end, that far off the plane, and its centre point goes. One undo puts the arc back.
#[test]
fn move_z_lifts_an_arc_to_an_exact_3d_arc() {
    let (mut s, sketch) = plane_3d_sketch();
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[-10,0]}))["curves"][0].as_str().unwrap().to_string();
    let before = s.doc.sketch(sketch).unwrap().clone();
    let r = run(&mut s, "sketch.move", json!({"entities":[arc], "translate":[0,0], "z": 5}));
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.curves.is_empty(), "the plane arc went: {r}");
    assert_eq!(sk.points.len(), 1, "only the origin is left: the arc's centre went");
    assert_eq!(sk.wires.len(), 1);
    let w = &sk.wires[0];
    let a = w.arc.expect("an exact 3D arc");
    near(w.fit[0], Vec3::new(10.0, 0.0, 5.0));
    near(w.fit[1], Vec3::new(0.0, 10.0, 5.0));
    near(w.fit[2], Vec3::new(-10.0, 0.0, 5.0));
    near(a.center, Vec3::new(0.0, 0.0, 5.0));
    assert!((a.radius - 10.0).abs() < 1e-9, "{a:?}");
    run(&mut s, "edit.undo", json!({}));
    let back = s.doc.sketch(sketch).unwrap();
    assert_eq!((&back.curves, &back.wires, &back.points), (&before.curves, &before.wires, &before.points));
}

/// An arc's end leaves the plane as a line's does: the arc becomes an exact 3D arc with just
/// that end moved. Its centre alone cannot leave the plane: the arc would stay behind.
#[test]
fn an_arc_end_lifts_and_its_centre_is_refused() {
    let (mut s, sketch) = plane_3d_sketch();
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[-10,0]}))["curves"][0].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let e = s.execute("sketch.move3d", &json!({"point": format!("{arc}.center"), "by":[0,0,3]})).unwrap_err().to_string();
    assert!(e.contains("centre of arc"), "{e}");
    let e = s.execute("sketch.move", &json!({"entities":[format!("{arc}.center")], "translate":[0,0], "z": 3})).unwrap_err().to_string();
    assert!(e.contains("centre of arc"), "{e}");
    assert_eq!(s.doc.to_json(), before, "a refused lift changes nothing");

    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{arc}.start"), "by":[0,0,3]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let w = &sk.wires[sk.wire_index(r["curves"][0].as_str().unwrap()).unwrap()];
    assert!(w.arc.is_some(), "an exact 3D arc");
    near(w.fit[0], Vec3::new(10.0, 0.0, 3.0));
    near(w.fit[1], Vec3::new(0.0, 10.0, 0.0));
    near(w.fit[2], Vec3::new(-10.0, 0.0, 0.0));
    assert!(sk.curves.is_empty());
}

/// `z` needs a 3D sketch: on a flat sketch it is refused and nothing changes.
#[test]
fn move_z_needs_a_3d_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Flat"}));
    let line = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}))["curves"][0].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let e = s.execute("sketch.move", &json!({"entities":[line],"translate":[1,0],"z":2})).unwrap_err().to_string();
    assert!(e.contains("3D Sketch"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// Copying a drawn 3D curve with `z` leaves the original and makes a drawn copy `z` up along the
/// sketch normal: each fit point of the copy is the original's plus z.
#[test]
fn move_z_copies_a_drawn_curve_up() {
    let (mut s, sketch) = plane_3d_sketch();
    let w = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.move", json!({"entities":[w.clone()], "translate":[0,0], "copy": true, "z": 2}));
    let copy = r["curves"][0].as_str().unwrap().to_string();
    assert_ne!(copy, w, "{r}");
    let sk = s.doc.sketch(sketch).unwrap();
    near(sk.wires[sk.wire_index(&w).unwrap()].fit[1], Vec3::new(10.0, 0.0, 0.0));
    let c = &sk.wires[sk.wire_index(&copy).unwrap()];
    near(c.fit[0], Vec3::new(0.0, 0.0, 2.0));
    near(c.fit[1], Vec3::new(10.0, 0.0, 2.0));
}

/// A plane line and a drawn curve copied together with `z`: the plane line's copy becomes a
/// drawn line `z` up, the drawn copy is `z` up too, and both originals stay where they were.
#[test]
fn move_z_copies_a_plane_line_and_a_drawn_curve_together() {
    let (mut s, sketch) = plane_3d_sketch();
    let line = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}))["curves"][0].as_str().unwrap().to_string();
    let w = run(&mut s, "sketch.line3d", json!({"points":[[0,5,1],[10,5,1]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.move", json!({"entities":[line.clone(), w.clone()], "translate":[0,0], "copy": true, "z": 3}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 2, "{r}");
    let sk = s.doc.sketch(sketch).unwrap();
    assert!(sk.curve_index(&line).is_some(), "the plane line stays");
    near(sk.wires[sk.wire_index(&w).unwrap()].fit[0], Vec3::new(0.0, 5.0, 1.0));
    let fits: Vec<Vec<Vec3>> = r["curves"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c.as_str())
        .filter_map(|id| sk.wire_index(id))
        .map(|i| sk.wires[i].fit.clone())
        .collect();
    let has = |a: Vec3, b: Vec3| fits.iter().any(|f| f.len() == 2 && f[0].dist(a) < 1e-9 && f[1].dist(b) < 1e-9);
    assert!(has(Vec3::new(0.0, 0.0, 3.0), Vec3::new(10.0, 0.0, 3.0)), "{fits:?}");
    assert!(has(Vec3::new(0.0, 5.0, 4.0), Vec3::new(10.0, 5.0, 4.0)), "{fits:?}");
}

/// A line joined to the lifted end by a Coincident constraint lifts with it: the joined line
/// becomes a drawn curve too, and the constraint goes.
#[test]
fn move3d_point_lift_takes_lines_joined_by_coincident() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    run(&mut s, "sketch.line", json!({"points":[[10,0],[10,5]],"connect":false}));
    {
        let sk = s.doc_mut().sketch_mut(sketch).unwrap();
        let end = match &sk.curves[0].kind {
            solidcraft_sketch::CurveKind::Line { b, .. } => *b,
            _ => panic!("first curve is not a line"),
        };
        let start = match &sk.curves[1].kind {
            solidcraft_sketch::CurveKind::Line { a, .. } => *a,
            _ => panic!("second curve is not a line"),
        };
        sk.add_constraint(solidcraft_sketch::ConstraintKind::Coincident { p: end, q: start }, None).unwrap();
    }
    s.refresh();
    let first = s.doc.sketch(sketch).unwrap().curves[0].id.clone();
    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{first}.end"), "by":[0,0,4]}));
    let made: Vec<String> = r["curves"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(made.len(), 2, "{r}");
    let sk = s.doc.sketch(sketch).unwrap();
    let fits: Vec<Vec<Vec3>> = made.iter().map(|w| sk.wires[sk.wire_index(w).unwrap()].fit.clone()).collect();
    let has = |f: &[Vec3], p: Vec3| f.iter().any(|q| q.dist(p) < 1e-7);
    assert!(fits.iter().all(|f| has(f, Vec3::new(10.0, 0.0, 4.0))), "{fits:?}");
    assert!(fits.iter().any(|f| has(f, Vec3::new(0.0, 0.0, 0.0))), "{fits:?}");
    assert!(fits.iter().any(|f| has(f, Vec3::new(10.0, 5.0, 0.0))), "{fits:?}");
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Coincident { .. })), "the coincident constraint goes");
}

/// A joined lift leaves unrelated points where they were: a separate point and a line drawn
/// after the joined lines keep their places.
#[test]
fn move3d_joined_lift_keeps_unrelated_points() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    run(&mut s, "sketch.line", json!({"points":[[10,0],[10,5]],"connect":false}));
    {
        let sk = s.doc_mut().sketch_mut(sketch).unwrap();
        let end = match &sk.curves[0].kind {
            solidcraft_sketch::CurveKind::Line { b, .. } => *b,
            _ => panic!("first curve is not a line"),
        };
        let start = match &sk.curves[1].kind {
            solidcraft_sketch::CurveKind::Line { a, .. } => *a,
            _ => panic!("second curve is not a line"),
        };
        sk.add_constraint(solidcraft_sketch::ConstraintKind::Coincident { p: end, q: start }, None).unwrap();
    }
    s.refresh();
    run(&mut s, "sketch.line", json!({"points":[[20,0],[25,0]]}));
    run(&mut s, "sketch.point", json!({"point":[30,30]}));
    let first = s.doc.sketch(sketch).unwrap().curves[0].id.clone();
    run(&mut s, "sketch.move3d", json!({"point": format!("{first}.end"), "by":[0,0,4]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let at = |x: f64, y: f64| sk.points.iter().any(|q| (q.pos.x - x).abs() < 1e-7 && (q.pos.y - y).abs() < 1e-7);
    assert!(at(30.0, 30.0), "the separate point is gone");
    assert!(at(20.0, 0.0) && at(25.0, 0.0), "the third line lost an end");
}

/// A point joined to the origin does not lift: the lift is refused and nothing changes.
#[test]
fn move3d_point_joined_to_the_origin_is_refused() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.line", json!({"points":[[2,3],[10,0]]}));
    let (line, start_pt) = {
        let sk = s.doc.sketch(sketch).unwrap();
        let start = match &sk.curves[0].kind {
            solidcraft_sketch::CurveKind::Line { a, .. } => sk.points[*a].id.clone(),
            _ => panic!("curve is not a line"),
        };
        (sk.curves[0].id.clone(), start)
    };
    run(&mut s, "sketch.constraint.coincident", json!({"a": start_pt, "b": "origin"}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.move3d", &json!({"point": format!("{line}.start"), "by":[0,0,4]})).unwrap_err().to_string();
    assert!(e.contains("joined to the origin"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A lifted point's curves are joined to the drawn 3D ends they meet, and the lift is a 3D move:
/// one that would break a held 3D constraint is refused, the sketch unchanged (#10608).
#[test]
fn a_plane_point_lift_keeps_the_3d_constraints() {
    let (mut s, sketch) = plane_3d_sketch();
    run(&mut s, "sketch.line", json!({"points":[[20,0],[30,0]]}));
    let plane_line = s.doc.sketch(sketch).unwrap().curves[0].id.clone();
    // A drawn 3D line along X ends where the plane line starts; its start is fixed.
    let r = run(&mut s, "sketch.line3d", json!({"points":[[10,0,0],[20,0,0]]}));
    let held = r["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{held}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": held, "axis": "x"}));
    let before = s.doc.sketch(sketch).unwrap().clone();
    // Lifting the shared point off the X axis would tear the held line off it.
    let e = s.execute("sketch.move3d", &json!({"point": format!("{plane_line}.start"), "by":[0,0,5]})).unwrap_err().to_string();
    assert!(e.contains("cannot hold"), "{e}");
    let sk = s.doc.sketch(sketch).unwrap();
    assert_eq!((&sk.curves, &sk.wires, sk.wire_constraints.len()), (&before.curves, &before.wires, before.wire_constraints.len()), "nothing changed");
    // Along X it can go: the lifted line is joined to the held one, which follows.
    let r = run(&mut s, "sketch.move3d", json!({"point": format!("{plane_line}.start"), "by":[3,0,0]}));
    let lifted = r["wire"].as_str().unwrap().to_string();
    assert!(r["created"]["constraints"].as_array().is_some_and(|c| !c.is_empty()), "the joint: {r}");
    let sk = s.doc.sketch(sketch).unwrap();
    let fit = |id: &str| sk.wires[sk.wire_index(id).unwrap()].fit.clone();
    near(fit(&lifted)[0], Vec3::new(23.0, 0.0, 0.0));
    near(fit(&held)[1], Vec3::new(23.0, 0.0, 0.0));
    near(fit(&held)[0], Vec3::new(10.0, 0.0, 0.0));
}

#[test]
fn a_tangent_line_leaves_a_fixed_arc_along_its_end_and_a_loose_line_is_refused() {
    // A quarter arc of radius 20 about the origin, from (20,0,0) round to (0,20,0), with a line
    // into it along +Y and a line out of it drawn off true; Tangent turns the second one onto -X.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let d = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    let into = run(&mut s, "sketch.line3d", json!({"points":[[20,-30,0],[20,0,0]]}))["curves"][0].as_str().unwrap().to_string();
    let arc = run(&mut s, "sketch.arc3d", json!({"start":[20,0,0],"through":[d,d,0],"end":[0,20,0]}))["curves"][0].as_str().unwrap().to_string();
    let out = run(&mut s, "sketch.line3d", json!({"points":[[0,20,0],[-30,25,3]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [into, arc]}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": out, "b": arc}));
    // The way out now runs along -X from the arc's end (its free end swung onto that line).
    near(fit(&s, &out, 0), Vec3::new(0.0, 20.0, 0.0));
    let end = fit(&s, &out, 1);
    assert!((end.y - 20.0).abs() < 1e-7 && end.z.abs() < 1e-7 && end.x < -25.0, "{end:?}");
    // A line not touching the arc has no tangent to take.
    let loose = run(&mut s, "sketch.line3d", json!({"points":[[50,50,0],[60,50,0]]}))["curves"][0].as_str().unwrap().to_string();
    let e = s.execute("sketch.constraint.tangent", &json!({"a": loose, "b": arc})).unwrap_err().to_string();
    assert!(e.contains("meet"), "{e}");
}

#[test]
fn relations_3d_square_up_a_frame_corner_and_hold_it_to_the_origin_planes() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    // Three legs from one corner, drawn roughly, and a second leg along the first.
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[100,4,2]]}));
    let x = r["curves"][0].as_str().unwrap().to_string();
    let y = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[3,80,5]]}))["curves"][0].as_str().unwrap().to_string();
    let z = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[2,6,70]]}))["curves"][0].as_str().unwrap().to_string();
    let far = run(&mut s, "sketch.line3d", json!({"points":[[0,60,3],[90,63,1]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{x}.start")}));
    for leg in [&y, &z] {
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{x}.start"), "b": format!("{leg}.start")}));
    }
    // x lies in XY; y square to x and in XY too; z square to both.
    run(&mut s, "sketch.constraint.parallel", json!({"a": x, "b": "xy"}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": y, "b": "xy"}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": x, "b": y}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": x, "b": z}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": y, "b": z}));
    // The far rail: parallel to x, as long as x, its start on XY.
    run(&mut s, "sketch.constraint.parallel", json!({"a": far, "b": x}));
    run(&mut s, "sketch.constraint.equal", json!({"a": far, "b": x}));
    run(&mut s, "sketch.constraint.on_plane", json!({"point": format!("{far}.start"), "plane": "xy"}));
    let (dx, dy, dz) = (fit(&s, &x, 1), fit(&s, &y, 1), fit(&s, &z, 1));
    assert!(dx.z.abs() < 1e-7 && dy.z.abs() < 1e-7, "{dx:?} {dy:?}");
    assert!(dx.dot(dy).abs() < 1e-6 && dx.dot(dz).abs() < 1e-6 && dy.dot(dz).abs() < 1e-6, "{dx:?} {dy:?} {dz:?}");
    let (f0, f1) = (fit(&s, &far, 0), fit(&s, &far, 1));
    assert!(f0.z.abs() < 1e-7);
    assert!(((f1 - f0).len() - dx.len()).abs() < 1e-6 && (f1 - f0).cross(dx).len() < 1e-6 * dx.len() * (f1 - f0).len());
    // A dimension to a plane: the upright's top 50 above XY. The far rail's end is already on
    // XY (parallel to x, which lies in XY, from a start on it), so a height there is refused.
    let h = run(&mut s, "sketch.dimension", json!({"entities": [format!("{z}.end"), "xy"], "value": 50}));
    assert_eq!(h["type"], "plane_distance", "{h}");
    assert!((fit(&s, &z, 1).z - 50.0).abs() < 1e-6);
    assert!(s.execute("sketch.dimension", &json!({"entities": [format!("{far}.end"), "xy"], "value": 25})).is_err());
    let e = s.execute("sketch.constraint.collinear", &json!({"a": x, "b": "xy"})).unwrap_err().to_string();
    assert!(e.contains("Parallel, Perpendicular and Tangent take a plane") && e.contains("along_axis"), "{e}");
    assert!(s.execute("sketch.constraint.perpendicular", &json!({"a": x, "b": "xy"})).is_err());
}

#[test]
fn an_upright_set_to_80_degrees_to_xy_and_on_plane_take_plane_names_either_case() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    // Drawn lying in XY: the angle to it starts at 0.
    let l = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{l}.start")}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": [l, "xy"], "value": "80 deg"}));
    assert!((d["measured"].as_f64().unwrap() - 80.0).abs() < 1e-6, "{d}");
    let top = fit(&s, &l, 1);
    assert!((top.z / top.len() - 80f64.to_radians().det_sin()).abs() < 1e-9, "{top:?}");
    let q = run(&mut s, "sketch.point3d", json!({"point":[3,4,5]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"point": q, "plane": "XY"}));
    assert!(fit(&s, &q, 0).z.abs() < 1e-9);
    // A line held on XY at both ends: each end moves straight down, as little as it can.
    let w = run(&mut s, "sketch.line3d", json!({"points":[[0,10,5],[100,10,9]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"points": [format!("{w}.start"), format!("{w}.end")], "plane": "xy"}));
    near(fit(&s, &w, 0), Vec3::new(0.0, 10.0, 0.0));
    near(fit(&s, &w, 1), Vec3::new(100.0, 10.0, 0.0));
}

#[test]
fn a_paste_shifted_along_a_plane_keeps_the_distance_from_it_with_the_geometry() {
    // A point 20 above XY by a dimension (its parameter `h`), a point on XZ; pasted 10 up and
    // 5 along Y, each lands where the paste put it and stays there when solved.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name": "Path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let q = run(&mut s, "sketch.point3d", json!({"point":[3,4,20]}))["point"].as_str().unwrap().to_string();
    let o = run(&mut s, "sketch.point3d", json!({"point":[7,0,6]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.dimension", json!({"entities": [q, "xy"], "value": "h = 20"}));
    run(&mut s, "sketch.constraint.on_plane", json!({"point": o, "plane": "xz"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.copy", json!({"features": ["Path"]}));
    // Into another design.
    let mut t = Session { foreign_copy: s.foreign_copy.clone(), ..Default::default() };
    let pasted = run(&mut t, "timeline.paste", json!({"from_design": true, "translate": [0, 5, 10]}))["pasted"][0]["id"].as_u64().unwrap();
    near(solved_fit(&t, pasted, &q, 0), Vec3::new(3.0, 9.0, 30.0));
    near(solved_fit(&t, pasted, &o, 0), Vec3::new(7.0, 5.0, 16.0));
    // The pasted distance still follows `h`: 25 above XY, plus the 10 the paste added.
    let h = t.doc.params.iter().find(|p| !p.model).map(|p| p.name.clone()).unwrap();
    run(&mut t, "parameters.change", json!({"name": h, "expression": "25 mm"}));
    near(solved_fit(&t, pasted, &q, 0), Vec3::new(3.0, 9.0, 35.0));
}

#[test]
fn a_driven_angle_to_a_plane_made_driving_keeps_the_side_the_line_is_on() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let l = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{l}.start")}));
    let k = run(&mut s, "sketch.dimension", json!({"entities": [l, "xy"], "driven": true}))["constraint"].as_str().unwrap().to_string();
    // The line is moved to run down at 30°; its driven angle reads 30°.
    run(&mut s, "sketch.move3d", json!({"wire": l, "index": 1, "to": [8.660254037844386, 0, -5]}));
    run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": false}));
    let end = fit(&s, &l, 1);
    assert!(end.z < 0.0 && (end.z / end.len() + 0.5).abs() < 1e-6, "still down at 30°: {end:?}");
}

#[test]
fn move_copy_moves_drawn_points_and_curves() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let point = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[10,30,40],[10,30,50]]}))["curves"][0].as_str().unwrap().to_string();
    let plane = s.world_state().unwrap().sketch(sketch).unwrap().plane;
    let (x, y) = (plane.x, plane.y);
    let shown = |s: &Session, w: &str| s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|q| q.id == w).unwrap().fit.clone();
    let undo = s.undo.len();
    run(&mut s, "sketch.move", json!({"entities":[format!("{point}@0")],"translate":[3,0]}));
    near(shown(&s, &point)[0], Vec3::new(17.0, 32.0, 45.0) + x * 3.0);
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    run(&mut s, "sketch.move", json!({"entities":[line.clone()],"translate":[0,4]}));
    let fit = shown(&s, &line);
    near(fit[0], Vec3::new(10.0, 30.0, 40.0) + y * 4.0);
    near(fit[1], Vec3::new(10.0, 30.0, 50.0) + y * 4.0);
    let e = s.execute("sketch.move", &json!({"entities":[format!("{point}@0")],"translate":[1,0],"copy":true})).unwrap_err().to_string();
    assert!(e.contains("not supported yet"), "{e}");
    near(shown(&s, &point)[0], Vec3::new(17.0, 32.0, 45.0) + x * 3.0);
}

#[test]
fn ink_scale_keeps_the_center_of_the_active_occurrence() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let out = run(&mut s, "sketch.brush_3d", json!({"points":[[17,32,45],[17,36,45]],"diameter":2}));
    let wire = out["curves"][0].as_str().unwrap();
    run(&mut s, "sketch.scale_ink", json!({"strokes":[{"sketch":sketch,"wire":wire}],"factor":2}));
    let world = s.world_state().unwrap();
    let scaled = world.sketch(sketch).unwrap().sketch.wires.iter().find(|w| w.id == wire).unwrap();
    near(scaled.fit[0], Vec3::new(17.0, 30.0, 45.0));
    near(scaled.fit[1], Vec3::new(17.0, 38.0, 45.0));
    assert_eq!(scaled.ink_diameter, Some(4.0));
}

#[test]
fn ink_paste_clears_the_whole_body_selection() {
    let mut s = Session { selection_all_bodies: true, ..Session::default() };
    let pasted = run(&mut s, "sketch.paste_ink", json!({"strokes":[{"points":[[1,2,3],[4,5,6]],"diameter":1}]}));
    assert_eq!(s.selection.len(), 1);
    assert!(matches!(&s.selection[0], crate::Sel::ExternalSketchCurve { sketch, id }
        if Some(*sketch) == pasted["sketch"].as_u64() && Some(id.as_str()) == pasted["strokes"][0].as_str()));
    assert!(!s.selection_all_bodies);
}

#[test]
fn ink_erase_removes_the_named_stroke_and_undo_restores_it() {
    let mut s = Session::default();
    let pasted =
        run(&mut s, "sketch.paste_ink", json!({"strokes":[{"points":[[0,0,0],[10,0,0]],"diameter":1},{"points":[[0,5,0],[10,5,0]],"diameter":2}]}));
    let sketch = pasted["sketch"].as_u64().unwrap();
    let first = pasted["strokes"][0].as_str().unwrap();
    let second = pasted["strokes"][1].as_str().unwrap();
    let before = s.doc.to_json();
    let erased = run(&mut s, "sketch.erase_ink", json!({"strokes":[{"sketch":sketch,"wire":first}]}));
    assert_eq!(erased["strokes"], 1);
    let wires = &s.doc.sketch(sketch).unwrap().wires;
    assert_eq!(wires.len(), 1);
    assert_eq!(wires[0].id, second);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn move_drawn_point_past_the_end_changes_nothing() {
    let (mut s, _, _, _) = second_frame();
    let point = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let e = s.execute("sketch.move", &json!({"entities":[format!("{point}@9")],"translate":[3,0]})).unwrap_err().to_string();
    assert!(!e.is_empty());
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn move_mixed_plane_and_drawn_picks_move_together() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let point = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    let plane_line = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}))["curves"][0].as_str().unwrap().to_string();
    let plane = s.world_state().unwrap().sketch(sketch).unwrap().plane;
    let y = plane.y;
    let undo = s.undo.len();
    let r = run(&mut s, "sketch.move", json!({"entities":[format!("{point}@0"), plane_line.clone()],"translate":[0,2]}));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let shown = s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|q| q.id == point).unwrap().fit.clone();
    near(shown[0], Vec3::new(17.0, 32.0, 45.0) + y * 2.0);
    let curves: Vec<&str> = r["curves"].as_array().unwrap().iter().filter_map(|c| c.as_str()).collect();
    assert!(curves.contains(&point.as_str()), "the moved drawn curve is listed: {curves:?}");
    assert!(s.doc.sketch(sketch).unwrap().curve_index(&plane_line).is_some(), "the plane line stays");
}

#[test]
fn move_joined_drawn_curves_moves_their_shared_point_once() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.line3d", json!({"points":[[10,30,40],[10,30,50],[20,30,50]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    let x = s.world_state().unwrap().sketch(sketch).unwrap().plane.x;
    run(&mut s, "sketch.move", json!({"entities":[a.clone(), b.clone()],"translate":[3,0]}));
    let wires = s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.clone();
    let fit = |w: &str| wires.iter().find(|q| q.id == w).unwrap().fit.clone();
    near(fit(&a)[0], Vec3::new(10.0, 30.0, 40.0) + x * 3.0);
    near(fit(&a)[1], Vec3::new(10.0, 30.0, 50.0) + x * 3.0);
    near(fit(&b)[0], Vec3::new(10.0, 30.0, 50.0) + x * 3.0);
    near(fit(&b)[1], Vec3::new(20.0, 30.0, 50.0) + x * 3.0);
}

#[test]
fn move_drawn_line_along_itself_by_its_length() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let x = s.world_state().unwrap().sketch(sketch).unwrap().plane.x;
    let start = Vec3::new(10.0, 30.0, 40.0);
    let end = start + x * 10.0;
    let line = run(&mut s, "sketch.line3d", json!({"points":[[start.x, start.y, start.z],[end.x, end.y, end.z]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.move", json!({"entities":[line.clone()],"translate":[10,0]}));
    let fit = s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|q| q.id == line).unwrap().fit.clone();
    near(fit[0], end);
    near(fit[1], end + x * 10.0);
}

#[test]
fn move_copy_3d_without_holding_constraints_matches_direct_move() {
    use solidcraft_sketch::{WireConstraintKind, WirePoint};

    for unsatisfied_dimension in [false, true] {
        let mut sk = solidcraft_sketch::Sketch::new();
        let line = sk.add_drawn_wire(&[Vec3::new(1.0, 2.0, 3.0), Vec3::new(11.0, 2.0, 3.0)]).unwrap();
        if unsatisfied_dimension {
            // A pre-existing 20 mm dimension does not hold this 10 mm line. Solving it
            // would conflict with the rigid selection; main simply moves the line.
            sk.add_wire_dimension(
                WireConstraintKind::Distance {
                    a: WirePoint { wire: line.clone(), index: 0 },
                    b: WirePoint { wire: line.clone(), index: 1 },
                    value: 20.0,
                },
                None,
                false,
            )
            .unwrap();
        }
        assert!(sk.wire_constraints_holding().is_empty());
        // Translation by (4, -6, 8): add each component to each endpoint by hand.
        let moves = [(line.clone(), 0, Vec3::new(5.0, -4.0, 11.0)), (line.clone(), 1, Vec3::new(15.0, -4.0, 11.0))];
        let mut direct = sk.clone();
        assert_eq!(direct.move_drawn_points(&moves).unwrap(), 2);
        assert_eq!(super::move_drawn_points_checked(&mut sk, "sketch.move", &moves).unwrap(), 2);
        assert_eq!(sk, direct, "no holding constraint must take main's direct move path");
        let wire = &sk.wires[sk.wire_index(&line).unwrap()];
        assert_eq!(wire.fit, vec![Vec3::new(5.0, -4.0, 11.0), Vec3::new(15.0, -4.0, 11.0)]);
    }
}

#[test]
fn move_drawn_curve_with_a_fixed_point_is_refused() {
    let (mut s, _, _, _) = second_frame();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[10,30,40],[10,30,50]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{line}.start")}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.move", &json!({"entities":[line],"translate":[3,0]})).unwrap_err().to_string();
    assert!(e.contains("fixed"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn move_drawn_curve_that_breaks_a_3d_constraint_is_refused() {
    let (mut s, _) = plane_3d_sketch();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[0,0,5],[10,0,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.along_axis", json!({"line": line, "axis": "x"}));
    // Both ends are fixed, so no pose of the line is free to move towards a quarter turn.
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{line}.start")}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{line}.end")}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.move", &json!({"entities":[line],"angle":90})).unwrap_err().to_string();
    assert!(e.contains("cannot hold"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// A line held along X asked for a quarter turn about the origin: its ends are asked to (0, 0, 5)
/// and (0, 10, 5). The nearest pose along X with its 10 mm has the same midpoint as the targets,
/// (0, 5, 5), so the line lies from (-5, 5, 5) to (5, 5, 5): moved as far as the constraint
/// allows, as one piece, and not reshaped.
#[test]
fn move_drawn_curve_turned_against_an_axis_constraint_takes_the_nearest_pose() {
    let (mut s, sketch) = plane_3d_sketch();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[0,0,5],[10,0,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.along_axis", json!({"line": line, "axis": "x"}));
    run(&mut s, "sketch.move", json!({"entities":[line.clone()],"angle":90}));
    let after = stored_wire(&s, sketch, &line);
    assert!((after.fit[0] - Vec3::new(-5.0, 5.0, 5.0)).len() < 1e-4, "{:?}", after.fit[0]);
    assert!((after.fit[1] - Vec3::new(5.0, 5.0, 5.0)).len() < 1e-4, "{:?}", after.fit[1]);
}

/// `z` lifts drawn picks along the sketch normal, drawn-only: a drawn point and a whole drawn
/// curve, each in one undo step.
#[test]
fn move_z_lifts_drawn_picks_along_the_normal() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let point = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[10,30,40],[10,30,50]]}))["curves"][0].as_str().unwrap().to_string();
    let plane = s.world_state().unwrap().sketch(sketch).unwrap().plane;
    let (x, n) = (plane.x, plane.normal());
    let shown = |s: &Session, w: &str| s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.iter().find(|q| q.id == w).unwrap().fit.clone();
    let undo = s.undo.len();
    run(&mut s, "sketch.move", json!({"entities":[format!("{point}@0")],"translate":[3,0],"z":2}));
    near(shown(&s, &point)[0], Vec3::new(17.0, 32.0, 45.0) + x * 3.0 + n * 2.0);
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    run(&mut s, "sketch.move", json!({"entities":[line.clone()],"translate":[0,0],"z":-5}));
    let fit = shown(&s, &line);
    near(fit[0], Vec3::new(10.0, 30.0, 40.0) - n * 5.0);
    near(fit[1], Vec3::new(10.0, 30.0, 50.0) - n * 5.0);
    assert_eq!(s.undo.len(), undo + 2, "one undo step per move");
    let r = run(&mut s, "sketch.line3d", json!({"points":[[30,30,40],[30,30,50],[40,30,50]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    run(&mut s, "sketch.move", json!({"entities":[a.clone(), b.clone()],"translate":[0,0],"z":2}));
    near(shown(&s, &a)[1], Vec3::new(30.0, 30.0, 50.0) + n * 2.0);
    near(shown(&s, &b)[0], Vec3::new(30.0, 30.0, 50.0) + n * 2.0);
    near(shown(&s, &b)[1], Vec3::new(40.0, 30.0, 50.0) + n * 2.0);
}

/// `z` on a plane line and a drawn point picked together: both move along the normal in one
/// command, and the plane line becomes a drawn line lifted by `z`.
#[test]
fn move_z_mixed_plane_and_drawn_picks_lift_together() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let point = run(&mut s, "sketch.point3d", json!({"point":[17,32,45]}))["point"].as_str().unwrap().to_string();
    let plane_line = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}))["curves"][0].as_str().unwrap().to_string();
    let plane = s.world_state().unwrap().sketch(sketch).unwrap().plane;
    let (x, y, n) = (plane.x, plane.y, plane.normal());
    let undo = s.undo.len();
    let r = run(&mut s, "sketch.move", json!({"entities":[format!("{point}@0"), plane_line.clone()],"translate":[0,2],"z":3}));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let wires = s.world_state().unwrap().sketch(sketch).unwrap().sketch.wires.clone();
    let shown = wires.iter().find(|q| q.id == point).unwrap().fit.clone();
    near(shown[0], Vec3::new(17.0, 32.0, 45.0) + y * 2.0 + n * 3.0);
    let lifted_id = r["curves"].as_array().unwrap().iter().filter_map(|c| c.as_str()).find(|c| *c != point).unwrap();
    let lifted = &wires.iter().find(|w| w.id == lifted_id).unwrap().fit;
    assert_eq!(lifted.len(), 2, "the plane line is lifted as one drawn line");
    let a = plane.origin + y * 2.0 + n * 3.0;
    near(lifted[0], a);
    near(lifted[1], a + x * 10.0);
}

/// A 3D sketch on XY with 3D drawing on.
fn sketch_3d_on_xy(s: &mut Session) -> u64 {
    run(s, "sketch.create", json!({"plane":"XY", "name": "Path"}));
    run(s, "sketch.options", json!({"sketch_3d":true}));
    s.active_sketch.unwrap()
}

#[test]
fn a_3d_line_is_held_to_the_sketchs_2d_point_and_line() {
    let mut s = Session::default();
    let sketch = sketch_3d_on_xy(&mut s);
    let p2 = run(&mut s, "sketch.point", json!({"point":[5,5]}))["point"].as_str().unwrap().to_string();
    let l2 = run(&mut s, "sketch.line", json!({"points":[[0,20],[10,20]]}))["curves"][0].as_str().unwrap().to_string();
    let w = run(&mut s, "sketch.line3d", json!({"points":[[4,6,30],[3,22,31]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{w}.start"), "b": p2}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{w}.end"), "b": l2}));
    near(fit(&s, &w, 0), Vec3::new(5.0, 5.0, 0.0));
    let end = fit(&s, &w, 1);
    assert!((end.y - 20.0).abs() < 1e-7 && end.z.abs() < 1e-7, "on the 2D line, in the sketch plane: {end:?}");
    // Dragging the 2D point takes the 3D line's start with it.
    run(&mut s, "sketch.move", json!({"entities": [p2], "translate": [3, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    near(solved_fit(&s, sketch, &w, 0), Vec3::new(8.0, 5.0, 0.0));
}

#[test]
fn coincident_3d_accepts_model_picks_and_keeps_them_linked() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "h"}));
    let sketch = sketch_3d_on_xy(&mut s);
    let line = run(&mut s, "sketch.line3d", json!({"points": [[1, 1, 12], [30, 2, 15]]}))["curves"][0].as_str().unwrap().to_string();
    let vertex = json!({"body": "Body1", "vertex": [0, 0, 10]});
    let edge = json!({"body": "Body1", "edge": [20, 0, 10]});

    // A curve-to-curve pick must refuse the edit, including the tentative model link.
    let before = s.doc.to_json();
    let error = s.execute("sketch.constraint.coincident", &json!({"a": edge, "b": line})).unwrap_err();
    assert!(error.to_string().contains("give two points"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // A vertex keeps its true height (#45704), as the edge below does.
    let result = run(&mut s, "sketch.constraint.coincident", json!({"a": vertex, "b": format!("{line}.start")}));
    assert!(result["constraint"].is_string(), "{result}");
    near(fit(&s, &line, 0), Vec3::new(0.0, 0.0, 10.0));

    // The edge pick keeps its true height. The reverse operand order works too.
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.end"), "b": edge}));
    let end = fit(&s, &line, 1);
    near(end, Vec3::new(end.x, 0.0, 10.0));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    let end = solved_fit(&s, sketch, &line, 1);
    near(end, Vec3::new(end.x, 0.0, 25.0));
    near(solved_fit(&s, sketch, &line, 0), Vec3::new(0.0, 0.0, 25.0));
}

/// #45704: a corner that lies on the sketch plane when it is picked is a point in space too, so a
/// 3D line's end held to it follows the corner when a change of the body takes it off the plane.
/// The same corner included before as a flat point does not stand in for it.
#[test]
fn a_3d_line_end_held_to_a_corner_on_the_plane_follows_it_off_the_plane() {
    for included_before in [false, true] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "h", "expression": "14 mm"}));
        run(&mut s, "solid.box", json!({"length": 36, "width": 22, "height": "h"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 14], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let sketch = s.active_sketch.unwrap();
        let line = run(&mut s, "sketch.line3d", json!({"points": [[45, 30, 20], [60, 35, 33]]}))["curves"][0].as_str().unwrap().to_string();
        let corner = json!({"body": "Body1", "vertex": [36, 22, 14]});
        if included_before {
            run(&mut s, "sketch.include_3d", json!({"refs": [corner]}));
        }
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.start"), "b": corner}));
        near(fit(&s, &line, 0), Vec3::new(36.0, 22.0, 14.0));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "27 mm"}));
        near(solved_fit(&s, sketch, &line, 0), Vec3::new(36.0, 22.0, 27.0));
    }
}

/// #45704: Repair Link to a corner on the sketch plane keeps the point in space, and with it the
/// constraint that names it.
#[test]
fn a_corner_in_space_repaired_to_one_on_the_plane_keeps_its_constraint() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 36, "width": 22, "height": 14}));
    sketch_3d_on_xy(&mut s);
    let sketch = s.active_sketch.unwrap();
    let line = run(&mut s, "sketch.line3d", json!({"points": [[45, 30, 20], [60, 35, 33]]}))["curves"][0].as_str().unwrap().to_string();
    let corner = json!({"body": "Body1", "vertex": [36, 22, 14]});
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{line}.start"), "b": corner}));
    let link = {
        let state = s.model.state();
        let sk = &state.sketch(sketch).unwrap().sketch;
        assert_eq!(sk.links.len(), 1);
        sk.links[0].id.clone()
    };
    let r = run(&mut s, "sketch.repair_link", json!({"link": link, "ref": {"body": "Body1", "vertex": [36, 22, 0]}}));
    assert_eq!(r["points"], json!([]), "no flat point: {r}");
    run(&mut s, "sketch.finish", json!({}));
    near(solved_fit(&s, sketch, &line, 0), Vec3::new(36.0, 22.0, 0.0));
}

/// #45704: Symmetry in 3D takes a corner where it is in space as well.
#[test]
fn symmetry_3d_mirrors_a_point_from_a_corner_in_space() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 36, "width": 22, "height": 14}));
    sketch_3d_on_xy(&mut s);
    let line = run(&mut s, "sketch.line3d", json!({"points": [[-30, 20, 10], [-50, 40, 30]]}))["curves"][0].as_str().unwrap().to_string();
    let corner = json!({"body": "Body1", "vertex": [36, 22, 14]});
    run(&mut s, "sketch.constraint.symmetry", json!({"a": corner, "b": format!("{line}.start"), "line": "yz"}));
    near(fit(&s, &line, 0), Vec3::new(-36.0, 22.0, 14.0));
}

#[test]
fn coincident_3d_accepts_a_model_vertex_and_the_whole_3d_line() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    sketch_3d_on_xy(&mut s);
    let line = run(&mut s, "sketch.line3d", json!({"points": [[1, 1, 12], [30, 2, 15]]}))["curves"][0].as_str().unwrap().to_string();
    let result = run(&mut s, "sketch.constraint.coincident", json!({"a": {"body": "Body1", "vertex": [0, 0, 10]}, "b": line}));
    assert!(result["constraint"].is_string(), "{result}");
    let start = fit(&s, &line, 0);
    let direction = fit(&s, &line, 1) - start;
    assert!(direction.len() > 1.0);
    let from_vertex = start - Vec3::new(0.0, 0.0, 10.0);
    assert!(from_vertex.cross(direction).len() / direction.len() < 1e-7, "{start:?}, {direction:?}");
}

/// #29215: a corner included with Include 3D Geometry is a fixed 3D point, and a 3D line's end
/// made coincident with it meets the corner itself, off the sketch plane, not its projection.
#[test]
fn a_3d_lines_end_meets_an_included_corner_where_it_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    let sketch = sketch_3d_on_xy(&mut s);
    let line = run(&mut s, "sketch.line3d", json!({"points": [[1, 1, 12], [30, 2, 15]]}))["curves"][0].as_str().unwrap().to_string();
    let link = run(&mut s, "sketch.include_3d", json!({"refs": [{"vertex": [40, 20, 10], "body": "Body1"}]}))["links"][0]["link"]
        .as_str()
        .unwrap()
        .to_string();
    let corner = {
        let sk = s.doc.sketch(sketch).unwrap();
        let wires = sk.link_wires(&link);
        assert_eq!(wires.len(), 1, "the corner is one included 3D point");
        sk.wires[wires[0]].id.clone()
    };
    let result = run(&mut s, "sketch.constraint.coincident", json!({"a": corner, "b": format!("{line}.start")}));
    assert!(result["constraint"].is_string(), "{result}");
    near(fit(&s, &line, 0), Vec3::new(40.0, 20.0, 10.0));
}

/// Parallel, Perpendicular and Collinear take a model edge picked with a drawn 3D line (#27810):
/// the edge is included first, at its true height, and a refused pick leaves no included edge.
#[test]
fn relations_3d_include_a_picked_model_edge_first() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "body_name": "Pin"}));
    let sketch = sketch_3d_on_xy(&mut s);
    let draw = |s: &mut Session, points: Value| run(s, "sketch.line3d", json!({"points": points}))["curves"][0].as_str().unwrap().to_string();
    let ends = |s: &Session, w: &str| (fit(s, w, 0), fit(s, w, 1) - fit(s, w, 0));
    // The box's upright edge through the origin, from (0,0,0) to (0,0,20).
    let upright = json!({"body": "Block", "edge": [0, 0, 10]});

    let a = draw(&mut s, json!([[80, 0, 0], [90, 10, 40]]));
    let result = run(&mut s, "sketch.constraint.parallel", json!({"a": a, "b": upright}));
    assert!(result["constraint"].is_string(), "{result}");
    let (_, d) = ends(&s, &a);
    assert!(d.len() > 1.0 && d.cross(Vec3::new(0.0, 0.0, 1.0)).len() / d.len() < 1e-7, "{d:?}");
    // The edge came into the sketch as a fixed 3D curve that keeps its height.
    let sk = s.doc.sketch(sketch).unwrap();
    let linked: Vec<_> = sk.wires.iter().filter(|w| w.link.is_some()).collect();
    assert_eq!(linked.len(), 1);
    assert!(linked[0].pts.iter().any(|p| (p.z - 20.0).abs() < 1e-7), "{:?}", linked[0].pts);

    // The model edge may be the first operand.
    let b = draw(&mut s, json!([[80, 40, 5], [95, 50, 30]]));
    let result = run(&mut s, "sketch.constraint.perpendicular", json!({"a": upright, "b": b}));
    assert!(result["constraint"].is_string(), "{result}");
    let (_, d) = ends(&s, &b);
    assert!(d.len() > 1.0 && d.z.abs() / d.len() < 1e-7, "{d:?}");

    let c = draw(&mut s, json!([[1, 1, 25], [3, 2, 60]]));
    let result = run(&mut s, "sketch.constraint.collinear", json!({"a": c, "b": upright}));
    assert!(result["constraint"].is_string(), "{result}");
    let (start, d) = ends(&s, &c);
    assert!(d.len() > 1.0 && start.x.abs() < 1e-7 && start.y.abs() < 1e-7 && d.x.abs() < 1e-7 && d.y.abs() < 1e-7, "{start:?}, {d:?}");

    // A round edge is no line: the command is refused and the edge is not left in the sketch.
    let before = s.doc.to_json();
    let error = s.execute("sketch.constraint.parallel", &json!({"a": a, "b": {"body": "Pin", "edge": [3, 0, 20]}})).unwrap_err();
    assert!(error.to_string().contains("this takes two lines"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_3d_line_held_to_an_included_model_edge_follows_the_model() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "h"}));
    let sketch = sketch_3d_on_xy(&mut s);
    // The box's top front edge, from (0,0,10) to (40,0,10), included as a fixed 3D curve.
    let inc = run(&mut s, "sketch.include_3d", json!({"refs": [{"edge": [20, 0, 10], "body": "Body1"}]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let edge = sk.wires.iter().find(|w| w.link.is_some()).map(|w| w.id.clone()).unwrap_or_else(|| panic!("{inc}"));
    let start = if sk.wires[sk.wire_index(&edge).unwrap()].pts[0].x < 1.0 { "start" } else { "end" };
    let w = run(&mut s, "sketch.line3d", json!({"points":[[1,1,12],[30,2,15]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{w}.start"), "b": format!("{edge}.{start}")}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{w}.end"), "b": edge}));
    near(fit(&s, &w, 0), Vec3::new(0.0, 0.0, 10.0));
    let end = fit(&s, &w, 1);
    assert!(end.y.abs() < 1e-7 && (end.z - 10.0).abs() < 1e-7, "{end:?}");
    // A taller box moves the edge, and the 3D line with it.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    near(solved_fit(&s, sketch, &w, 0), Vec3::new(0.0, 0.0, 25.0));
    let end = solved_fit(&s, sketch, &w, 1);
    assert!(end.y.abs() < 1e-7 && (end.z - 25.0).abs() < 1e-7, "{end:?}");
}

#[test]
fn a_3d_point_held_on_a_construction_plane_follows_it() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Shelf"}));
    let sketch = sketch_3d_on_xy(&mut s);
    let q = run(&mut s, "sketch.point3d", json!({"point":[3,4,9]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"point": q, "plane": "Shelf"}));
    near(fit(&s, &q, 0), Vec3::new(3.0, 4.0, 5.0));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "Shelf", "set": {"plane.distance": "8"}}));
    near(solved_fit(&s, sketch, &q, 0), Vec3::new(3.0, 4.0, 8.0));
}

#[test]
fn a_3d_point_is_held_on_a_planar_face_and_dimensioned_from_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "h"}));
    let sketch = sketch_3d_on_xy(&mut s);
    let w = run(&mut s, "sketch.line3d", json!({"points":[[5,5,12],[30,8,40]]}))["curves"][0].as_str().unwrap().to_string();
    // The start on the box's top face; the end 15 above it.
    run(&mut s, "sketch.constraint.on_plane", json!({"point": format!("{w}.start"), "plane": {"face": [20, 10, 10]}}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": [format!("{w}.end"), {"face": [20, 10, 10], "body": "Body1"}], "value": 15}));
    assert_eq!(d["type"], "plane_distance", "{d}");
    assert!((fit(&s, &w, 0).z - 10.0).abs() < 1e-7 && (fit(&s, &w, 1).z - 25.0).abs() < 1e-7);
    // A point on an edge between two face planes is refused, not guessed.
    let e = s.execute("sketch.constraint.on_plane", &json!({"point": format!("{w}.end"), "plane": {"face": [40, 0, 10]}})).unwrap_err().to_string();
    assert!(e.contains("different planes meet"), "{e}");
    // The face is kept by its name: a taller box lifts both points.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "20 mm"}));
    assert!((solved_fit(&s, sketch, &w, 0).z - 20.0).abs() < 1e-7);
    assert!((solved_fit(&s, sketch, &w, 1).z - 35.0).abs() < 1e-7);
    // Saved and opened, it is found again.
    let reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    assert!((solved_fit(&reopened, sketch, &w, 1).z - 35.0).abs() < 1e-7);
}

/// A 3D point held on the top face of a further placement of a part (`Block (Part:2)`, the box
/// 30 up) keeps following that face once the part, then the body, then the placement is renamed
/// (`Block (Panel:2)`, `Lid (Panel:2)`, then `Lid (Cover)`): a taller box lifts it, in the session and in the reopened design.
#[test]
fn a_3d_point_on_a_further_placements_face_follows_renames() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": "h", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 0, 30]}));
    let sketch = sketch_3d_on_xy(&mut s);
    let q = run(&mut s, "sketch.point3d", json!({"point": [5, 5, 50]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"point": q, "plane": {"face": [5, 5, 40], "body": "Block (Part:2)"}}));
    near(fit(&s, &q, 0), Vec3::new(5.0, 5.0, 40.0));
    run(&mut s, "sketch.finish", json!({}));
    let renames = [
        ("component.rename", json!({"component": "Part", "name": "Panel"})),
        ("body.rename", json!({"body": "Block", "name": "Lid"})),
        ("occurrence.rename", json!({"occurrence": "Panel:2", "name": "Cover"})),
    ];
    for (k, (cmd, p)) in renames.into_iter().enumerate() {
        run(&mut s, cmd, p.clone());
        let h = 15.0 + 5.0 * k as f64;
        run(&mut s, "parameters.change", json!({"name": "h", "expression": format!("{h} mm")}));
        let reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        for (what, s) in [("session", &s), ("reopened", &reopened)] {
            let error = s.model.result(sketch).and_then(|r| r.error.clone());
            assert!(error.is_none(), "{cmd} {p}, {what}: {error:?}");
            let z = solved_fit(s, sketch, &q, 0).z;
            assert!((z - (30.0 + h)).abs() < 1e-7, "{cmd} {p}, {what}: the point is at z = {z}, not on the face at {}", 30.0 + h);
        }
    }
}

#[test]
fn a_paste_into_another_design_drops_what_is_held_to_this_designs_model() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    sketch_3d_on_xy(&mut s);
    let q = run(&mut s, "sketch.point3d", json!({"point":[3,4,9]}))["point"].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.point3d", json!({"point":[6,4,9]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"point": q, "plane": {"face": [20, 10, 10]}}));
    run(&mut s, "sketch.constraint.on_plane", json!({"point": r, "plane": "xy"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.copy", json!({"features": ["Path"]}));
    let mut t = Session { foreign_copy: s.foreign_copy.clone(), ..Default::default() };
    let reply = run(&mut t, "timeline.paste", json!({"from_design": true}));
    let pasted = reply["pasted"][0]["id"].as_u64().unwrap();
    let kinds: Vec<_> = t.doc.sketch(pasted).unwrap().wire_constraints.iter().map(|c| c.kind.clone()).collect();
    assert_eq!(kinds.len(), 1, "{kinds:?}");
    let gone = &s.doc.sketch(s.doc.features[1].id).unwrap().wire_constraints[0].id;
    let notices = reply["notices"].as_array().unwrap();
    assert!(notices.len() == 1 && notices[0].as_str().unwrap().ends_with(&format!(": {gone}")), "{reply}");
    assert!(kinds[0].model_plane().is_none());
    assert!(matches!(&kinds[0], solidcraft_sketch::WireConstraintKind::OnPlane { p, plane }
        if p.wire == r && p.index == 0 && plane.origin_plane() == Some(solidcraft_sketch::OriginPlane::Xy)));
}

/// A box `h` high and the 3D sketch `Path` of two points: `q` on the box's top face, `r` on the
/// construction plane `Shelf`, 5 up. The sketch is finished; its id and the points come back.
fn path_on_a_face_and_a_shelf(s: &mut Session) -> (u64, String, String) {
    run(s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(s, "solid.box", json!({"length": 40, "width": 20, "height": "h", "name": "Block"}));
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Shelf"}));
    let sketch = sketch_3d_on_xy(s);
    let q = run(s, "sketch.point3d", json!({"point": [3, 4, 9]}))["point"].as_str().unwrap().to_string();
    let r = run(s, "sketch.point3d", json!({"point": [6, 4, 9]}))["point"].as_str().unwrap().to_string();
    run(s, "sketch.constraint.on_plane", json!({"point": q, "plane": {"face": [20, 10, 10]}}));
    run(s, "sketch.constraint.on_plane", json!({"point": r, "plane": "Shelf"}));
    run(s, "sketch.finish", json!({}));
    (sketch, q, r)
}

fn paste_of(s: &mut Session, features: Value, params: Value) -> Value {
    run(s, "timeline.copy", json!({"features": features}));
    let reply = run(s, "timeline.paste", params);
    assert_eq!(reply["errors"], json!([]), "{reply}");
    reply
}

fn pasted_id(reply: &Value, from: &str) -> u64 {
    reply["pasted"].as_array().unwrap().iter().find(|p| p["from"] == from).unwrap()["id"].as_u64().unwrap()
}

/// #40172: the copy is held to the same face and plane as its original and follows them.
#[test]
fn a_paste_in_the_same_design_stays_held_to_its_face_and_plane() {
    let mut s = Session::default();
    let (sketch, q, r) = path_on_a_face_and_a_shelf(&mut s);
    let reply = paste_of(&mut s, json!(["Path"]), json!({}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let copy = pasted_id(&reply, "Path");
    let dof = |s: &mut Session, id: u64| run(s, "sketch.inspect", json!({"sketch": id}))["dof"].clone();
    assert_eq!(dof(&mut s, copy), dof(&mut s, sketch));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    run(&mut s, "timeline.edit", json!({"feature": "Shelf", "set": {"plane.distance": "8"}}));
    let reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for s in [&s, &reopened] {
        near(solved_fit(s, copy, &q, 0), Vec3::new(3.0, 4.0, 25.0));
        near(solved_fit(s, copy, &r, 0), Vec3::new(6.0, 4.0, 8.0));
    }
}

/// Moved off its face, the copy is as far from it as it was pasted, as from an origin plane;
/// moved along it, it stays on it.
#[test]
fn a_moved_paste_keeps_its_distance_from_the_face() {
    let mut s = Session::default();
    let (_, q, r) = path_on_a_face_and_a_shelf(&mut s);
    let off = pasted_id(&paste_of(&mut s, json!(["Path"]), json!({"translate": [1, 0, 7]})), "Path");
    let along = pasted_id(&paste_of(&mut s, json!(["Path"]), json!({"translate": [1, 2, 0]})), "Path");
    near(solved_fit(&s, off, &q, 0), Vec3::new(4.0, 4.0, 17.0));
    let kinds = |id: u64| s.doc.sketch(id).unwrap().wire_constraints.iter().map(|c| c.kind.clone()).collect::<Vec<_>>();
    assert!(kinds(off).iter().all(|k| matches!(k, solidcraft_sketch::WireConstraintKind::PlaneDistance { .. })), "{:?}", kinds(off));
    assert!(kinds(along).iter().all(|k| matches!(k, solidcraft_sketch::WireConstraintKind::OnPlane { .. })), "{:?}", kinds(along));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "20 mm"}));
    near(solved_fit(&s, off, &q, 0), Vec3::new(4.0, 4.0, 27.0));
    near(solved_fit(&s, off, &r, 0), Vec3::new(7.0, 4.0, 12.0));
    near(solved_fit(&s, along, &q, 0), Vec3::new(4.0, 6.0, 20.0));
}

/// Symmetry across a face goes with the copy as well, unless the paste moves it off the face's middle.
#[test]
fn a_paste_keeps_its_symmetry_across_a_face() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "h", "name": "Block"}));
    sketch_3d_on_xy(&mut s);
    let mut point = |at: Value| run(&mut s, "sketch.point3d", json!({"point": at}))["point"].as_str().unwrap().to_string();
    let (low, high) = (point(json!([3, 4, 2])), point(json!([5, 5, 17])));
    run(&mut s, "sketch.constraint.fix", json!({"entity": low}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": low, "b": high, "line": {"face": [20, 10, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = paste_of(&mut s, json!(["Path"]), json!({}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let copy = pasted_id(&reply, "Path");
    near(solved_fit(&s, copy, &high, 0), Vec3::new(3.0, 4.0, 18.0));
    let off = paste_of(&mut s, json!(["Path"]), json!({"translate": [0, 0, 5]}));
    assert_eq!(off["notices"].as_array().unwrap().len(), 1, "{off}");
    let off = pasted_id(&off, "Path");
    // The face goes up by 5: the copy's upper point by 10, the moved copy's not at all.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "15 mm"}));
    near(solved_fit(&s, copy, &low, 0), Vec3::new(3.0, 4.0, 2.0));
    near(solved_fit(&s, copy, &high, 0), Vec3::new(3.0, 4.0, 28.0));
    near(solved_fit(&s, off, &high, 0), Vec3::new(3.0, 4.0, 23.0));
}

/// Pasted together with its body and plane, the copy is held to theirs.
#[test]
fn a_paste_with_its_body_and_plane_is_held_to_the_copies() {
    let mut s = Session::default();
    let (_, q, r) = path_on_a_face_and_a_shelf(&mut s);
    let reply = paste_of(&mut s, json!(["Block", "Shelf", "Path"]), json!({"translate": [100, 0, 30]}));
    let (copy, shelf) = (pasted_id(&reply, "Path"), pasted_id(&reply, "Shelf"));
    near(solved_fit(&s, copy, &q, 0), Vec3::new(103.0, 4.0, 40.0));
    near(solved_fit(&s, copy, &r, 0), Vec3::new(106.0, 4.0, 35.0));
    let state = s.model.state();
    let planes: Vec<_> = state.sketch(copy).unwrap().sketch.wire_constraints.iter().filter_map(|c| c.kind.model_plane()).collect();
    assert_eq!(planes.len(), 2, "{planes:?}");
    assert!(planes.iter().any(|p| p.source == solidcraft_sketch::LinkSource::ConstructionPlane { feature: shelf }), "{planes:?}");
    let face = planes.iter().find(|p| matches!(p.source, solidcraft_sketch::LinkSource::Face { .. })).unwrap();
    let bodies = face.source.bodies();
    assert!(bodies.len() == 1 && bodies[0] != "Body1" && state.body(bodies[0]).is_some(), "{face:?}");
    assert!(face.resolved_face.is_some(), "the copied body has the face: {face:?}");
}

/// The original is deleted and its plane turned before the paste: a move along the plane as it is
/// now is no distance from it.
#[test]
fn a_moved_paste_goes_by_the_plane_as_it_is_now() {
    let mut s = Session::default();
    let (_, _, r) = path_on_a_face_and_a_shelf(&mut s);
    run(&mut s, "timeline.copy", json!({"features": ["Path"]}));
    run(&mut s, "timeline.delete", json!({"feature": "Path"}));
    let turned = json!({"feature": "Shelf", "command": "construct.plane.offset", "params": {"base": "XZ", "offset": 0}});
    run(&mut s, "timeline.redefine", turned);
    let reply = run(&mut s, "timeline.paste", json!({"translate": [2, 0, 7]}));
    assert_eq!(reply["errors"], json!([]), "{reply}");
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let copy = pasted_id(&reply, "Path");
    let on = s.doc.sketch(copy).unwrap().wire_constraints[1].kind.clone();
    assert!(matches!(on, solidcraft_sketch::WireConstraintKind::OnPlane { .. }), "{on:?}");
    near(solved_fit(&s, copy, &r, 0), Vec3::new(8.0, 0.0, 12.0));
}

/// A face or plane that is gone when the copy is pasted: the paste names the constraint it leaves out.
#[test]
fn a_paste_names_the_constraints_whose_plane_is_gone() {
    let mut s = Session::default();
    let (sketch, q, _) = path_on_a_face_and_a_shelf(&mut s);
    let shelf = s.doc.sketch(sketch).unwrap().wire_constraints[1].id.clone();
    run(&mut s, "timeline.copy", json!({"features": ["Path"]}));
    run(&mut s, "timeline.delete", json!({"feature": "Path"}));
    run(&mut s, "timeline.delete", json!({"feature": "Shelf"}));
    let reply = run(&mut s, "timeline.paste", json!({}));
    let copy = pasted_id(&reply, "Path");
    near(solved_fit(&s, copy, &q, 0), Vec3::new(3.0, 4.0, 10.0));
    assert_eq!(s.doc.sketch(copy).unwrap().wire_constraints.len(), 1);
    let notices = reply["notices"].as_array().unwrap();
    assert!(notices.len() == 1 && notices[0].as_str().unwrap().ends_with(&format!(": {shelf}")), "{reply}");
}

/// Out of a component placed elsewhere, the copy in the root stays on the face where it is in the
/// world; a face of a further placement is found as well.
#[test]
fn a_paste_into_the_root_stays_on_a_placed_parts_face() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let (_, q, _) = path_on_a_face_and_a_shelf(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [50, 0, 30], "capture": true}));
    let reply = paste_of(&mut s, json!(["Path"]), json!({"component": 0}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let copy = pasted_id(&reply, "Path");
    near(solved_fit(&s, copy, &q, 0), Vec3::new(53.0, 4.0, 40.0));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "20 mm"}));
    near(solved_fit(&s, copy, &q, 0), Vec3::new(53.0, 4.0, 50.0));

    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 0, 100]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Second"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let p = run(&mut s, "sketch.point3d", json!({"point": [60, 10, 155]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"point": p, "plane": {"face": [60, 10, 150], "body": "Body1 (Part:2)"}}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = paste_of(&mut s, json!(["Second"]), json!({}));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let copy = pasted_id(&reply, "Second");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "15 mm"}));
    near(solved_fit(&s, copy, &p, 0), Vec3::new(60.0, 10.0, 145.0));
}

#[test]
fn the_beam_runner_rides_the_tube_top_and_follows_len_and_shs() {
    // #10608's beam: a runner on the top of a `shs` tube, from half its length to 370 short of
    // its far end, held to the faces and dimensioned from them rather than placed by numbers.
    // Strict, as a script runs: the typed contracts take the faces as the handlers do.
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "3000 mm"}));
    run(&mut s, "parameters.add", json!({"name": "shs", "expression": "150 mm"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": "shs", "height": "shs"}));
    let sketch = sketch_3d_on_xy(&mut s);
    let w = run(&mut s, "sketch.line3d", json!({"points":[[1400,70,160],[2700,80,155]]}))["curves"][0].as_str().unwrap().to_string();
    let top = json!({"face": [1000, 75, 150], "body": "Body1"});
    let far_end = json!({"face": [3000, 75, 75], "body": "Body1"});
    let near_end = json!({"face": [0, 75, 75], "body": "Body1"});
    run(&mut s, "sketch.constraint.on_plane", json!({"points": [format!("{w}.start"), format!("{w}.end")], "plane": top}));
    run(&mut s, "sketch.constraint.parallel", json!({"a": w, "b": "xz"}));
    run(&mut s, "sketch.dimension", json!({"entities": [format!("{w}.start"), near_end], "value": "len / 2"}));
    run(&mut s, "sketch.dimension", json!({"entities": [format!("{w}.end"), far_end], "value": 370}));
    run(&mut s, "sketch.finish", json!({}));
    let ends = |s: &Session| (solved_fit(s, sketch, &w, 0), solved_fit(s, sketch, &w, 1));
    let (a, b) = ends(&s);
    assert!((a.x - 1500.0).abs() < 1e-6 && (b.x - 2630.0).abs() < 1e-6 && (a.z - 150.0).abs() < 1e-6 && (b.z - 150.0).abs() < 1e-6, "{a:?} {b:?}");
    run(&mut s, "parameters.change", json!({"name": "shs", "expression": "120 mm"}));
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "3500 mm"}));
    let (a, b) = ends(&s);
    assert!((a.x - 1750.0).abs() < 1e-6 && (b.x - 3130.0).abs() < 1e-6 && (a.z - 120.0).abs() < 1e-6 && (b.z - 120.0).abs() < 1e-6, "{a:?} {b:?}");
}

#[test]
fn a_3d_point_held_to_a_second_occurrences_face_follows_the_copy() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let copy = run(&mut s, "occurrence.copy", json!({"component":part["component"],"translate":[50,0,5]}))["occurrence"].as_u64().unwrap();
    let sketch = sketch_3d_on_xy(&mut s);
    let q = run(&mut s, "sketch.point3d", json!({"point":[60,10,18]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"point":q,"plane":{"body":"Block (Part:2)","face":[60,10,15]}}));
    near(fit(&s, &q, 0), Vec3::new(60.0, 10.0, 15.0));
    run(&mut s, "sketch.finish", json!({}));
    near(solved_fit(&s, sketch, &q, 0), Vec3::new(60.0, 10.0, 15.0));
    let reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    near(solved_fit(&reopened, sketch, &q, 0), Vec3::new(60.0, 10.0, 15.0));
    // Only the second placement moves: its top face rises from 15 to 20.
    run(&mut s, "occurrence.move", json!({"occurrence":copy,"translate":[0,0,5],"capture":true}));
    near(solved_fit(&s, sketch, &q, 0), Vec3::new(60.0, 10.0, 20.0));
}

#[test]
fn a_3d_attachment_follows_a_named_planes_owner_placement_and_rename() {
    let mut s = Session::default();
    let owner = run(&mut s, "component.create", json!({"name":"Plane owner","grounded":false}));
    let occurrence = owner["occurrence"].as_u64().unwrap();
    let shelf = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":5,"name":"Shelf"}))["feature"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[0,0,10],"capture":true}));
    let sketch = sketch_3d_on_xy(&mut s);
    let q = run(&mut s, "sketch.point3d", json!({"point":[3,4,19]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.on_plane", json!({"point":q,"plane":"Shelf"}));
    near(fit(&s, &q, 0), Vec3::new(3.0, 4.0, 15.0));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[0,0,5],"capture":true}));
    near(solved_fit(&s, sketch, &q, 0), Vec3::new(3.0, 4.0, 20.0));
    run(&mut s, "timeline.rename", json!({"feature":"Shelf","name":"Deck"}));
    let source = &s.doc.sketch(sketch).unwrap().wire_constraints[0].kind.model_plane().unwrap().source;
    assert_eq!(*source, solidcraft_sketch::LinkSource::ConstructionPlane { feature: shelf });
    let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    near(solved_fit(&reopened, sketch, &q, 0), Vec3::new(3.0, 4.0, 20.0));
    run(&mut reopened, "timeline.edit", json!({"feature":"Deck","set":{"plane.distance":"8"}}));
    near(solved_fit(&reopened, sketch, &q, 0), Vec3::new(3.0, 4.0, 23.0));
}

#[test]
fn axis_dimensions_keep_the_side_of_fixed_and_drawn_operands() {
    for fixed in [true, false] {
        for explicit in [true, false] {
            let mut s = Session::default();
            sketch_3d_on_xy(&mut s);
            let a = if fixed {
                run(&mut s, "sketch.point", json!({"point":[10,0]}))["point"].as_str().unwrap().to_string()
            } else {
                run(&mut s, "sketch.point3d", json!({"point":[10,0,0]}))["point"].as_str().unwrap().to_string()
            };
            let b = run(&mut s, "sketch.point3d", json!({"point":[5,0,0]}))["point"].as_str().unwrap().to_string();
            let mut params = json!({"entities":[a,b],"type":"distance_x"});
            if explicit {
                params["value"] = json!(5);
            }
            let result = run(&mut s, "sketch.dimension", params);
            assert_eq!(result["measured"], 5.0, "{result}");
            near(fit(&s, &b, 0), Vec3::new(5.0, 0.0, 0.0));
        }
    }
}

#[test]
fn a_new_3d_dimension_measures_the_current_included_endpoint() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"h","expression":"10 mm"}));
    run(&mut s, "solid.box", json!({"length":40,"width":20,"height":"h"}));
    let sketch = sketch_3d_on_xy(&mut s);
    run(&mut s, "sketch.include_3d", json!({"refs":[{"edge":[20,0,10],"body":"Body1"}]}));
    let edge = s.doc.sketch(sketch).unwrap().wires.iter().find(|w| w.link.is_some()).unwrap().id.clone();
    let q = run(&mut s, "sketch.point3d", json!({"point":[3,4,40]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name":"h","expression":"25 mm"}));
    let result = run(&mut s, "sketch.dimension", json!({"entities":[format!("{edge}.start"),q],"type":"distance_z"}));
    assert_eq!(result["measured"], 15.0, "the current top is at 25, so 40 - 25 = 15: {result}");
    near(fit(&s, &q, 0), Vec3::new(3.0, 4.0, 40.0));
}

#[test]
fn toggling_a_driven_plane_angle_uses_the_refreshed_plane() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"tilt","expression":"30 deg"}));
    run(&mut s, "construct.plane.at_angle", json!({"base":"XY","axis":"X","angle":"tilt","name":"Slope"}));
    let sketch = sketch_3d_on_xy(&mut s);
    let line = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[0,10,0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{line}.start")}));
    let dimension = run(&mut s, "sketch.dimension", json!({"entities":[line,"Slope"],"driven":true}))["constraint"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name":"tilt","expression":"15 deg"}));
    run(&mut s, "sketch.toggle_driven", json!({"constraint":dimension,"driven":false}));
    let slot = s.doc.sketch(sketch).unwrap().wire_constraints.iter().find(|c| c.id == dimension).unwrap();
    let value = s.doc.param_values().0[slot.param.as_ref().unwrap()].to_kind(solidcraft_doc::expr::Kind::Angle).unwrap();
    assert!((value - 15.0_f64.to_radians()).abs() < 1e-9, "{value}");
    near(fit(&s, &line, 1), Vec3::new(0.0, 10.0, 0.0));
}

#[test]
fn a_foreign_model_plane_dimension_does_not_consume_the_paste_parameter_budget() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10}));
    sketch_3d_on_xy(&mut s);
    let q = run(&mut s, "sketch.point3d", json!({"point":[3,4,15]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.dimension", json!({"entities":[q,{"face":[20,10,10]}],"value":5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.copy", json!({"features":["Path"]}));
    let mut target = Session { foreign_copy: s.foreign_copy.clone(), ..Default::default() };
    for index in 0..solidcraft_doc::MAX_PARAMS {
        target.doc_mut().params.push(solidcraft_doc::Param {
            name: format!("p{index}"),
            expr: "1 mm".into(),
            unit: "mm".into(),
            comment: String::new(),
            model: false,
        });
    }
    let result = run(&mut target, "timeline.paste", json!({"from_design":true}));
    let id = result["pasted"][0]["id"].as_u64().unwrap();
    assert!(target.doc.sketch(id).unwrap().wire_constraints.is_empty());
    assert_eq!(target.doc.params.len(), solidcraft_doc::MAX_PARAMS);
}

const CONTROL: &str = "sketch.spline3d.control_point";

/// A 3D sketch on the XY plane being edited, and its id.
fn sketch_3d() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let sketch = s.active_sketch.unwrap();
    (s, sketch)
}

/// The drawn 3D curve `wire` of `sketch`, as stored.
fn stored_wire(s: &Session, sketch: u64, wire: &str) -> solidcraft_sketch::Wire {
    let sk = s.doc.sketch(sketch).unwrap();
    sk.wires[sk.wire_index(wire).unwrap()].clone()
}

/// The volume of the body made last.
fn last_volume(s: &Session) -> f64 {
    let world = s.world_state().unwrap();
    solidcraft_kernel::measure(&world.bodies.last().unwrap().body).unwrap().volume
}

/// Length of the cubic Bézier over `p`, by Simpson's rule on the speed
/// |B'(t)| = 3 |(1-t)² (P1-P0) + 2t(1-t) (P2-P1) + t² (P3-P2)| (2000 steps: far below the
/// tolerances here).
fn cubic_length(p: [Vec3; 4]) -> f64 {
    let speed = |t: f64| ((p[1] - p[0]) * ((1.0 - t) * (1.0 - t)) + (p[2] - p[1]) * (2.0 * t * (1.0 - t)) + (p[3] - p[2]) * (t * t)).len() * 3.0;
    let n = 2000;
    let h = 1.0 / n as f64;
    (0..=n)
        .map(|i| {
            speed(i as f64 * h)
                * if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                }
        })
        .sum::<f64>()
        * h
        / 3.0
}

/// Three control points of the parabola z = x²/20 over x in -20…20, in the XZ plane: the
/// quadratic Bézier from (-20, 0, 20) to (20, 0, 20) whose tangents meet at (0, 0, -20). Its
/// length is 10 (2√5 + asinh 2), and it bends no tighter than radius 10 (at its vertex).
const PARABOLA: [[f64; 3]; 3] = [[-20.0, 0.0, 20.0], [0.0, 0.0, -20.0], [20.0, 0.0, 20.0]];

fn parabola_length() -> f64 {
    10.0 * (2.0 * 5.0_f64.sqrt() + 2.0_f64.det_asinh())
}

#[test]
fn a_3d_control_point_spline_is_drawn_over_its_control_points_in_one_undo_step() {
    let (mut s, sketch) = sketch_3d();
    let ctrl =
        [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 40.0), Vec3::new(40.0, 20.0, 40.0), Vec3::new(60.0, 30.0, 60.0)];
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let r = run(&mut s, CONTROL, json!({"points": ctrl}));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let id = r["curves"][0].as_str().unwrap().to_string();
    let w = stored_wire(&s, sketch, &id);
    assert_eq!(w.fit, ctrl.to_vec());
    assert_eq!(w.control, Some(solidcraft_sketch::WireControl { degree: 3 }));
    assert!(w.arc.is_none() && w.link.is_none());
    // The curve starts and ends on its end control points and passes the others by: the two
    // spans of five control points join at (P1 + 2 P2 + P3) / 4, by inserting the knot ½.
    assert_eq!((w.pts.first(), w.pts.last()), (ctrl.first(), ctrl.last()));
    near(w.pts[(w.pts.len() - 1) / 2], (ctrl[1] + ctrl[2] * 2.0 + ctrl[3]) * 0.25);
    assert!(w.pts.iter().all(|p| ctrl[1..4].iter().all(|c| p.dist(*c) > 1.0)));
    let insp = run(&mut s, "sketch.inspect", json!({}));
    let entry = insp["wires"].as_array().unwrap().iter().find(|e| e["id"] == json!(id)).unwrap();
    assert_eq!(entry["control"], json!({"degree": 3, "points": ctrl}));
    // A spline through fit points says nothing of control points.
    let fit = run(&mut s, "sketch.spline3d", json!({"points": [[0, 50, 0], [10, 60, 10], [20, 50, 20]]}))["curves"][0].as_str().unwrap().to_string();
    let insp = run(&mut s, "sketch.inspect", json!({}));
    assert!(insp["wires"].as_array().unwrap().iter().find(|e| e["id"] == json!(fit)).unwrap().get("control").is_none());
    run(&mut s, "edit.undo", json!({}));
    // Undo takes the curve away whole; redo draws the same curve again.
    let drawn = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), drawn);
    assert_eq!(stored_wire(&s, sketch, &id), w);
}

#[test]
fn a_3d_control_point_moves_its_curve_through_undo_redo_and_reopening() {
    let (mut s, sketch) = sketch_3d();
    let id = run(&mut s, CONTROL, json!({"points": [[0, 0, 0], [0, 0, 20], [20, 0, 40], [40, 20, 40]]}))["curves"][0].as_str().unwrap().to_string();
    let drawn = stored_wire(&s, sketch, &id);
    let undo = s.undo.len();
    let r = run(&mut s, "sketch.move3d", json!({"wire": id, "index": 2, "to": [20, 10, 30]}));
    assert_eq!(r["moved"], json!(1));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let moved = stored_wire(&s, sketch, &id);
    let ctrl = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 20.0), Vec3::new(20.0, 10.0, 30.0), Vec3::new(40.0, 20.0, 40.0)];
    assert_eq!(moved.fit, ctrl.to_vec());
    assert_eq!(moved.control, drawn.control);
    // Four control points are one cubic Bézier: its middle is (P0 + 3 P1 + 3 P2 + P3) / 8, off
    // the control point that moved.
    near(moved.pts[(moved.pts.len() - 1) / 2], (ctrl[0] + ctrl[1] * 3.0 + ctrl[2] * 3.0 + ctrl[3]) * 0.125);
    // A move by an offset, on an end: the curve still ends on its last control point.
    run(&mut s, "sketch.move3d", json!({"wire": id, "index": 3, "by": [0, 0, 5]}));
    let ended = stored_wire(&s, sketch, &id);
    assert_eq!(ended.pts.last(), Some(&Vec3::new(40.0, 20.0, 45.0)));
    // Saved and read back, the curve is the same control point spline.
    let saved = s.doc.to_json();
    let file: Value = serde_json::from_str(&saved).unwrap();
    let wires: Vec<&Value> = file["features"].as_array().unwrap().iter().filter_map(|f| f["sketch"]["wires"].as_array()).flatten().collect();
    assert_eq!(wires.len(), 1);
    assert_eq!(wires[0]["control"], json!({"degree": 3}), "the design saves the curve's control form");
    let restored = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires, s.doc.sketch(sketch).unwrap().wires);
    assert_eq!(restored.to_json(), saved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(stored_wire(&s, sketch, &id), moved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(stored_wire(&s, sketch, &id), drawn);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(stored_wire(&s, sketch, &id), ended);
    // There is no fifth control point, and a control point cannot land on its neighbour.
    let before = s.doc.to_json();
    assert!(s.execute("sketch.move3d", &json!({"wire": id, "index": 4, "to": [1, 2, 3]})).is_err());
    assert!(s.execute("sketch.move3d", &json!({"wire": id, "index": 1, "to": [0, 0, 0]})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_3d_control_point_spline_refuses_hostile_input_and_needs_a_3d_sketch() {
    let mut s = Session::default();
    assert!(!crate::cmd::find_command(CONTROL).unwrap().info(&s).enabled, "offered with no sketch being edited");
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    assert!(!crate::cmd::find_command(CONTROL).unwrap().info(&s).enabled, "offered in a plain 2D sketch");
    let good = json!({"points": [[0, 0, 0], [0, 0, 20], [20, 0, 40]]});
    let off = s.execute(CONTROL, &good).unwrap_err().to_string();
    assert!(off.contains("3D Sketch"), "{off}");
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    assert!(crate::cmd::find_command(CONTROL).unwrap().info(&s).enabled);
    let doc = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    let many: Vec<Value> = (0..501).map(|i| json!([i, 0, 0])).collect();
    for p in [
        json!({}),
        json!({"points": [[0, 0, 0], [0, 0, 20]]}),             // two control points are a line
        json!({"points": [[0, 0, 0], [0, 0, 0], [20, 0, 40]]}), // neighbours at one place
        json!({"points": [[0, 0, 0], [f64::NAN, 0, 20], [20, 0, 40]]}),
        json!({"points": [[0, 0, 0], [1e100, 0, 20], [20, 0, 40]]}),
        json!({"points": [[0, 0, 0], ["nope", 0, 20], [20, 0, 40]]}),
        json!({"points": [[0, 0, 0], [0, 20], [20, 0, 40]]}),
        json!({"points": many}),
        json!({"points": "x"}),
    ] {
        assert!(s.execute(CONTROL, &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), doc);
        assert_eq!((s.undo.len(), s.redo.len()), history);
    }
    let two = s.execute(CONTROL, &json!({"points": [[0, 0, 0], [0, 0, 20]]})).unwrap_err().to_string();
    assert!(two.contains("`points` needs 3 to 500 points"), "{two}");
    run(&mut s, CONTROL, good);
}

#[test]
fn a_pipe_follows_a_3d_control_point_spline_and_its_moved_control_point() {
    let (mut s, sketch) = sketch_3d();
    let wire = run(&mut s, CONTROL, json!({"points": PARABOLA}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch":sketch,"path":[wire],"diameter":4}));
    // A round tube along a curve that bends wider than the tube holds its section's area times
    // the curve's length (Pappus): 4π mm² along the parabola, not along the longer way
    // through the control point at the bottom.
    let area = 4.0 * std::f64::consts::PI;
    let along_parabola = area * parabola_length();
    assert!((last_volume(&s) - along_parabola).abs() < 0.5, "{} is not {along_parabola}", last_volume(&s));
    // Reopened, the pipe is built along the same curve.
    let saved = s.doc.to_json();
    let mut reopened = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), ..Default::default() };
    reopened.refresh();
    assert!((last_volume(&reopened) - along_parabola).abs() < 0.5, "{}", last_volume(&reopened));
    // The middle control point lifted between the ends: the curve is the straight 40 mm between
    // them, and the pipe follows it; undo puts the parabola back.
    run(&mut s, "sketch.edit", json!({"sketch":sketch,"restore_marker":false}));
    run(&mut s, "sketch.move3d", json!({"wire":wire,"index":1,"to":[0,0,20]}));
    assert!((last_volume(&s) - area * 40.0).abs() < 0.05, "{} is not {}", last_volume(&s), area * 40.0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    assert!((last_volume(&s) - along_parabola).abs() < 0.5, "{}", last_volume(&s));
}

#[test]
fn a_sweep_follows_the_spans_of_a_3d_control_point_spline() {
    let (mut s, path_sketch) = sketch_3d();
    // Five control points leaving the origin straight up, then turning out of the XZ plane.
    let c =
        [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 40.0), Vec3::new(40.0, 20.0, 40.0), Vec3::new(60.0, 40.0, 40.0)];
    let wire = run(&mut s, CONTROL, json!({"points": c}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let profile = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Profile"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch":profile,"path_sketch":path_sketch,"path":[wire],"operation":"new"}));
    // Knots 0 0 0 0 ½ 1 1 1 1: inserting ½ until it is there three times leaves two cubic
    // Béziers, P0 P1 (P1+P2)/2 J and J (P2+P3)/2 P3 P4, joined at J = (P1 + 2 P2 + P3) / 4.
    let joint = (c[1] + c[2] * 2.0 + c[3]) * 0.25;
    let length = cubic_length([c[0], c[1], (c[1] + c[2]) * 0.5, joint]) + cubic_length([joint, (c[2] + c[3]) * 0.5, c[3], c[4]]);
    let swept = 4.0 * std::f64::consts::PI * length;
    assert!((last_volume(&s) - swept).abs() < 0.5, "{} is not {swept}", last_volume(&s));
    // A spline through the same five points is a longer curve: the sweep did not take that one.
    let through: f64 = c.windows(2).map(|w| w[0].dist(w[1])).sum();
    assert!(length < through - 5.0, "{length} against the polygon's {through}");
}

#[test]
fn a_3d_control_point_spline_follows_its_owner_takes_constraints_and_copies() {
    let (mut s, _, _, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    // World points; the owner's placement is (x, y, z) -> (20 - y, 30 + x, 40 + z).
    let id =
        run(&mut s, CONTROL, json!({"points": [[20, 30, 40], [20, 30, 60], [10, 50, 60], [0, 50, 80]]}))["curves"][0].as_str().unwrap().to_string();
    let local = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 20.0), Vec3::new(20.0, 10.0, 20.0), Vec3::new(20.0, 20.0, 40.0)];
    let w = stored_wire(&s, sketch, &id);
    for (p, q) in w.fit.iter().zip(local) {
        near(*p, q);
    }
    assert_eq!(w.space, WireSpace::Component);
    let shown = |s: &Session, id: &str| {
        let world = s.world_state().unwrap();
        let sk = &world.sketch(sketch).unwrap().sketch;
        sk.wires[sk.wire_index(id).unwrap()].clone()
    };
    let placed = shown(&s, &id);
    assert_eq!(placed.control, w.control);
    near(placed.fit[2], Vec3::new(10.0, 50.0, 60.0));
    near(placed.pts[(placed.pts.len() - 1) / 2], (placed.fit[0] + placed.fit[1] * 3.0 + placed.fit[2] * 3.0 + placed.fit[3]) * 0.125);
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[5,0,0]}));
    near(shown(&s, &id).fit[2], Vec3::new(15.0, 50.0, 60.0));
    // Moving the occurrence ended the sketch; open it again.
    run(&mut s, "sketch.edit", json!({"sketch":sketch}));
    // A line drawn from its end is joined to it; a control point takes On Plane and Fix.
    let line = run(&mut s, "sketch.line3d", json!({"points": [[5, 50, 80], [5, 50, 100]]}));
    assert_eq!(line["constraints"].as_array().map(Vec::len), Some(1), "joined to the spline's end: {line}");
    run(&mut s, "sketch.constraint.on_plane", json!({"point": format!("{id}.1"), "plane": "yz"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": [format!("{id}.2")]}));
    let held = s.execute("sketch.move3d", &json!({"wire": id, "index": 2, "by": [0, 0, 1]})).unwrap_err().to_string();
    assert!(held.contains("fixed"), "{held}");
    // World -X is the owner's +Y: a slide within the owner's YZ plane.
    run(&mut s, "sketch.move3d", json!({"wire": id, "index": 1, "by": [-3, 0, 0]}));
    let slid = stored_wire(&s, sketch, &id);
    near(slid.fit[1], Vec3::new(0.0, 3.0, 20.0));
    assert_eq!(slid.pts, solidcraft_sketch::control_polyline(&slid.fit, 3));
    // A distance between two control points drives them, and the curve follows.
    let d = run(&mut s, "sketch.dimension", json!({"entities": [format!("{id}.start"), format!("{id}.1")], "value": 25}));
    assert_eq!(d["type"], "distance", "{d}");
    let slid = stored_wire(&s, sketch, &id);
    assert!((slid.fit[0].dist(slid.fit[1]) - 25.0).abs() < 1e-6, "{:?}", slid.fit);
    assert!(slid.fit[1].x.abs() < 1e-6, "still on the YZ plane: {:?}", slid.fit[1]);
    assert_eq!(slid.pts, solidcraft_sketch::control_polyline(&slid.fit, 3));
    // A copy is a control point spline too, over the copied control points.
    let out = run(&mut s, "sketch.move", json!({"entities":[id],"copy":true,"translate":[0,0],"z":7}));
    let copy = out["curves"][0].as_str().unwrap().to_string();
    let copied = stored_wire(&s, sketch, &copy);
    assert_eq!(copied.control, slid.control);
    for (p, q) in copied.fit.iter().zip(&slid.fit) {
        near(*p, *q + Vec3::new(0.0, 0.0, 7.0));
    }
    assert_eq!(copied.pts, solidcraft_sketch::control_polyline(&copied.fit, 3));
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires, s.doc.sketch(sketch).unwrap().wires);
}

const BLEND: &str = "sketch.blend_curve3d";

/// A line along +X ending at (10, 0, 0) and a line along +Z starting at (20, 10, 5): the ends are
/// 15 mm apart (10² + 10² + 5² = 225), so each inner control point of the blend is 5 mm from its
/// end, on along +X from the first and back along −Z from the second.
#[test]
fn blend_curve3d_joins_two_drawn_ends_with_the_tangent_cubic() {
    let (mut s, sketch) = sketch_3d();
    let a = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0]]}))["curves"][0].as_str().unwrap().to_string();
    let b = run(&mut s, "sketch.line3d", json!({"points":[[20,10,5],[20,10,25]]}))["curves"][0].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let r = run(&mut s, BLEND, json!({"a": format!("{a}.end"), "b": format!("{b}.start")}));
    let id = r["curves"][0].as_str().unwrap().to_string();
    let blend = stored_wire(&s, sketch, &id);
    assert_eq!(blend.fit.len(), 4, "{:?}", blend.fit);
    for (got, want) in blend.fit.iter().zip([[10.0, 0.0, 0.0], [15.0, 0.0, 0.0], [20.0, 10.0, 0.0], [20.0, 10.0, 5.0]]) {
        near(*got, Vec3::new(want[0], want[1], want[2]));
    }
    assert_eq!(blend.control.map(|c| c.degree), Some(3), "kept as a cubic control point spline");
    assert_eq!(blend.pts, solidcraft_sketch::control_polyline(&blend.fit, 3));
    assert_eq!(blend.space, WireSpace::Component);
    assert_eq!(blend.blend, None, "with no continuity named it keeps its shape, as before");
    // Joined to both ends: the blend follows an end that moves.
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(2), "{r}");
    run(&mut s, "sketch.move3d", json!({"wire": a, "index": 1, "by": [0, 0, 2]}));
    near(stored_wire(&s, sketch, &id).fit[0], Vec3::new(10.0, 0.0, 2.0));
    run(&mut s, "edit.undo", json!({}));
    // It is saved as the control point spline it is, and it is one undo step.
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires, s.doc.sketch(sketch).unwrap().wires);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #34066, the issue's example: the line (0, 0, 0)–(10, 0, 0) and the arc from A = (20, 5, 5)
/// through (25, 10, 8) to (30, 15, 5), whose radius is R = 59/6 about C = (25, 10, −11/6) (its
/// middle point is 3 above the chord's midpoint, a chord of half-length √50: R = (50 + 9)/6).
/// With `continuity: g2` the blend is a quintic (six control points) whose curvature vector is
/// zero where it leaves the line and (C − A)/R² where it meets the arc, 1/R long. It follows the
/// arc when its middle point moves, keeps meeting it with the new arc's curvature, and its
/// inner control points cannot be moved.
#[test]
fn blend_curve3d_g2_meets_the_curvature_of_the_issues_line_and_arc_and_follows_them() {
    let (mut s, sketch) = sketch_3d();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0]]}))["curves"][0].as_str().unwrap().to_string();
    let arc = run(&mut s, "sketch.arc3d", json!({"start":[20,5,5],"through":[25,10,8],"end":[30,15,5]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, BLEND, json!({"a": format!("{line}.end"), "b": format!("{arc}.start"), "continuity": "g2"}));
    let id = r["curves"][0].as_str().unwrap().to_string();
    let jet = |s: &Session, wire: &str, t: f64| {
        let c = stored_wire(s, sketch, wire).control_curve().unwrap();
        match solidcraft_kernel::curves::curve_at(&c.curve, t, solidcraft_kernel::curves::CurveOrder::Jet).unwrap().unwrap() {
            solidcraft_kernel::curves::CurveAt::Jet { tangent, curvature, .. } => (tangent, curvature),
            other => panic!("{other:?}"),
        }
    };
    let blend = stored_wire(&s, sketch, &id);
    assert_eq!((blend.fit.len(), blend.control.map(|c| c.degree)), (6, Some(5)));
    let rad = 59.0 / 6.0;
    let (start, end) = (jet(&s, &id, 0.0), jet(&s, &id, 1.0));
    near(start.0, Vec3::new(1.0, 0.0, 0.0));
    near(start.1, Vec3::ZERO);
    near(end.1, (Vec3::new(25.0, 10.0, -11.0 / 6.0) - Vec3::new(20.0, 5.0, 5.0)) * (1.0 / (rad * rad)));
    assert!((end.1.len() - 1.0 / rad).abs() < 1e-9, "{end:?}");
    // The arc bends: its middle point moves up, and the blend meets the new arc's curvature.
    run(&mut s, "sketch.move3d", json!({"wire": arc, "index": 1, "to": [25, 10, 10]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let new_arc = &sk.wires[sk.wire_index(&arc).unwrap()];
    let (piece, t, _) = new_arc.end_piece(solidcraft_sketch::WireEnd::Start).unwrap();
    let Some(solidcraft_kernel::curves::CurveAt::Jet { curvature, .. }) =
        solidcraft_kernel::curves::curve_at(&piece, t, solidcraft_kernel::curves::CurveOrder::Jet).unwrap()
    else {
        panic!("no jet");
    };
    // Now the middle point is 5 above the chord: R = (50 + 25)/10 = 7.5.
    assert!((curvature.len() - 1.0 / 7.5).abs() < 1e-9, "{curvature:?}");
    near(jet(&s, &id, 1.0).1, curvature);
    near(jet(&s, &id, 0.0).1, Vec3::ZERO);
    // Its inner control points are the curves' to set.
    let e = s.execute("sketch.move3d", &json!({"wire": id, "index": 2, "by": [0, 0, 1]})).unwrap_err().to_string();
    assert!(e.contains("follows its curves"), "{e}");
    let e = s.execute("sketch.move", &json!({"entities": [format!("{id}@2")], "spatial": {"translate": [0, 0, 1]}})).unwrap_err().to_string();
    assert!(e.contains("follows its curves"), "{e}");
    // A point index past any curve's is refused as no such point, never overflowing.
    let huge = format!("{id}@18446744073709551615");
    for params in [json!({"entities": [&huge], "translate": [1, 0]}), json!({"entities": [&huge], "spatial": {"translate": [0, 0, 1]}})] {
        let e = s.execute("sketch.move", &params).unwrap_err();
        assert!(!matches!(e, crate::EngineError::Internal(..)), "{e}");
    }
    // It is saved knowing what it follows.
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(restored.sketch(sketch).unwrap().wires, s.doc.sketch(sketch).unwrap().wires);
    assert!(stored_wire(&s, sketch, &id).blend.is_some());
    // A driven dimension to an inner control point only measures; turned driving, it takes the
    // blend over as one added driving does: it removes a freedom, so it is placed, and the blend
    // keeps its shape from then on.
    let k = run(&mut s, "sketch.dimension", json!({"entities": [format!("{id}.2"), format!("{arc}.end")], "driven": true}))["constraint"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(stored_wire(&s, sketch, &id).blend.is_some());
    run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": false}));
    assert_eq!(stored_wire(&s, sketch, &id).blend, None);
}

/// A box 40 × 20 × h (h = 10) with its top front edge, from (0, 0, h) to (40, 0, h), included in
/// the sketch, and a line coming down −Z to (60, 30, 20). The edge runs on past (40, 0, 10) along
/// +X, and the two ends are √(20² + 30² + 10²) = √1400 apart, so the inner control points are a
/// third of that below the line's end and beyond the edge's end.
#[test]
fn blend_curve3d_joins_a_drawn_end_to_an_included_model_edge_and_stays_on_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "h"}));
    let sketch = sketch_3d_on_xy(&mut s);
    let inc = run(&mut s, "sketch.include_3d", json!({"refs": [{"edge": [20, 0, 10], "body": "Body1"}]}));
    let sk = s.doc.sketch(sketch).unwrap();
    let edge = sk.wires.iter().find(|w| w.link.is_some()).map(|w| w.id.clone()).unwrap_or_else(|| panic!("{inc}"));
    let far = if sk.wires[sk.wire_index(&edge).unwrap()].pts[0].x > 39.0 { "start" } else { "end" };
    let line = run(&mut s, "sketch.line3d", json!({"points":[[60,30,40],[60,30,20]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, BLEND, json!({"a": format!("{line}.end"), "b": format!("{edge}.{far}")}));
    let id = r["curves"][0].as_str().unwrap().to_string();
    let reach = 1400.0_f64.sqrt() / 3.0;
    let blend = stored_wire(&s, sketch, &id);
    for (got, want) in blend.fit.iter().zip([[60.0, 30.0, 20.0], [60.0, 30.0, 20.0 - reach], [40.0 + reach, 0.0, 10.0], [40.0, 0.0, 10.0]]) {
        near(*got, Vec3::new(want[0], want[1], want[2]));
    }
    // One joint to the line's end, one to the edge's end.
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(2), "{r}");
    // A taller box moves the edge, and the blend's end with it.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    near(solved_fit(&s, sketch, &id, 3), Vec3::new(40.0, 0.0, 25.0));
    near(solved_fit(&s, sketch, &id, 0), Vec3::new(60.0, 30.0, 20.0));
}

#[test]
fn blend_curve3d_needs_a_3d_sketch_and_two_curve_ends_and_changes_nothing_when_refused() {
    let mut s = Session::default();
    let offered = |s: &Session| crate::cmd::find_command(BLEND).unwrap().info(s).enabled;
    assert!(!offered(&s), "offered with no sketch being edited");
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    assert!(!offered(&s), "offered in a plain 2D sketch");
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    assert!(offered(&s), "not offered inside a 3D sketch");
    let r = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0],[10,0,10]]}));
    let (a, b) = (r["curves"][0].as_str().unwrap().to_string(), r["curves"][1].as_str().unwrap().to_string());
    let point = run(&mut s, "sketch.point3d", json!({"point":[5,5,5]}))["point"].as_str().unwrap().to_string();
    let doc = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    for (p, why) in [
        (json!({}), "must be an end of a 3D curve"),
        (json!({"a": format!("{a}.start")}), "`b` must be an end of a 3D curve"),
        (json!({"a": a, "b": format!("{b}.end")}), "`a` must be an end of a 3D curve"),
        (json!({"a": format!("{a}.middle"), "b": format!("{b}.end")}), "`a` must be an end of a 3D curve"),
        (json!({"a": 5, "b": format!("{b}.end")}), "`a` must be an end of a 3D curve"),
        (json!({"a": format!("{a}.start"), "b": null}), "`b` must be an end of a 3D curve"),
        (json!({"a": format!("{a}.start"), "b": "w99.end"}), "`w99` is not a 3D curve of the sketch"),
        (json!({"a": format!("{a}.start"), "b": format!("{point}.end")}), "is a 3D point"),
        // The two lines meet at (10, 0, 0): there is nothing between those ends to join.
        (json!({"a": format!("{a}.end"), "b": format!("{b}.start")}), "same place"),
        (json!({"a": format!("{a}.start"), "b": format!("{a}.start")}), "same place"),
    ] {
        let e = s.execute(BLEND, &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
        assert_eq!(s.doc.to_json(), doc, "{p}");
        assert_eq!((s.undo.len(), s.redo.len()), history, "{p}");
    }
    // The free ends of the two lines can be joined: it closes the path.
    run(&mut s, BLEND, json!({"a": format!("{b}.end"), "b": format!("{a}.start")}));
}

#[test]
fn midpoint_3d_points_endpoints_and_planar_operands_follow_the_line() {
    for endpoint in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.options", json!({"sketch_3d":true}));
        let l = run(&mut s, "sketch.line3d", json!({"points":[[2,4,6],[10,12,14]]}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.constraint.fix", json!({"entity":l}));
        let q = if endpoint {
            run(&mut s, "sketch.line3d", json!({"points":[[5,7,9],[20,20,20]]}))["curves"][0].as_str().unwrap().to_string()
        } else {
            run(&mut s, "sketch.point3d", json!({"point":[5,7,9]}))["point"].as_str().unwrap().to_string()
        };
        let point = if endpoint { format!("{q}.start") } else { q.clone() };
        run(&mut s, "sketch.constraint.midpoint", json!({"point":point,"line":l}));
        near(fit(&s, &q, 0), Vec3::new(6.0, 8.0, 10.0));
        run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{l}.end"),"fixed":false}));
        run(&mut s, "sketch.move3d", json!({"wire":l,"index":1,"to":[14,16,18]}));
        near(fit(&s, &q, 0), Vec3::new(8.0, 10.0, 12.0));
    }
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let l = run(&mut s, "sketch.line", json!({"points":[[2,4],[10,12]]}))["curves"][0].as_str().unwrap().to_string();
    let q = run(&mut s, "sketch.point3d", json!({"point":[5,7,9]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.midpoint", json!({"a":q,"b":l}));
    near(fit(&s, &q, 0), Vec3::new(6.0, 8.0, 0.0));
    let w = run(&mut s, "sketch.line3d", json!({"points":[[0,0,3],[12,16,3]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.midpoint", json!({"a":w,"b":"origin"}));
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let p = sk.point_operand("origin").unwrap();
    assert!(
        sk.wire_constraints
            .iter()
            .any(|c| matches!(&c.kind, solidcraft_sketch::WireConstraintKind::Midpoint { p: held, line } if *held == p && *line == w))
    );
    near((fit(&s, &w, 0) + fit(&s, &w, 1)) * 0.5, Vec3::ZERO);
}

/// #45724: 3D MidPoint takes a body's edge and vertex where they are in space, and follows them.
#[test]
fn midpoint_3d_takes_a_model_edge_and_vertex_in_space() {
    for named in [false, true] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": 26, "width": 18, "height": "h"}));
        let sketch = sketch_3d_on_xy(&mut s);
        let a = run(&mut s, "sketch.line3d", json!({"points": [[40, 3, 4], [55, 9, 12]]}))["curves"][0].as_str().unwrap().to_string();
        let b = run(&mut s, "sketch.line3d", json!({"points": [[30, 40, 2], [44, 50, 8]]}))["curves"][0].as_str().unwrap().to_string();
        let (start, edge) = (format!("{a}.start"), json!({"body": "Body1", "edge": [20, 0, 10]}));
        let corner = json!({"body": "Body1", "vertex": [26, 18, 10]});
        // The edge's middle, then the corner as the middle of the other line: named, or either way round.
        if named {
            run(&mut s, "sketch.constraint.midpoint", json!({"point": start, "line": edge}));
            run(&mut s, "sketch.constraint.midpoint", json!({"point": corner, "line": b}));
        } else {
            run(&mut s, "sketch.constraint.midpoint", json!({"a": edge, "b": start}));
            run(&mut s, "sketch.constraint.midpoint", json!({"a": b, "b": corner}));
        }
        near(fit(&s, &a, 0), Vec3::new(13.0, 0.0, 10.0));
        near((fit(&s, &b, 0) + fit(&s, &b, 1)) * 0.5, Vec3::new(26.0, 18.0, 10.0));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "16 mm"}));
        near(solved_fit(&s, sketch, &a, 0), Vec3::new(13.0, 0.0, 16.0));
        near((solved_fit(&s, sketch, &b, 0) + solved_fit(&s, sketch, &b, 1)) * 0.5, Vec3::new(26.0, 18.0, 16.0));
    }
}

/// #45724: a round edge has no middle for 3D MidPoint, and two lines are no point and line: refused
/// with nothing left behind of the edge that was taken in.
#[test]
fn midpoint_3d_refuses_a_round_edge_and_two_lines_and_changes_nothing() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 26, "width": 18, "height": 10}));
    run(&mut s, "solid.fillet", json!({"body": "Body1", "edges": [[26, 18, 5]], "radius": 6}));
    sketch_3d_on_xy(&mut s);
    let line = run(&mut s, "sketch.line3d", json!({"points": [[40, 3, 4], [55, 9, 12]]}))["curves"][0].as_str().unwrap().to_string();
    let (doc, history) = (s.doc.to_json(), (s.undo.len(), s.redo.len()));
    // On the rounded corner's top edge, a quarter circle about (20, 12).
    let r = 6.0 * std::f64::consts::FRAC_1_SQRT_2;
    let round = json!({"body": "Body1", "edge": [20.0 + r, 12.0 + r, 10.0]});
    let straight = json!({"body": "Body1", "edge": [10, 0, 10]});
    for p in [json!({"a": format!("{line}.start"), "b": round}), json!({"a": line, "b": straight})] {
        let e = s.execute("sketch.constraint.midpoint", &p).unwrap_err().to_string();
        assert!(e.contains("midpoint needs a point and a straight line"), "{p}: {e}");
        assert_eq!(s.doc.to_json(), doc, "{p}");
        assert_eq!((s.undo.len(), s.redo.len()), history, "{p}");
    }
}

#[test]
fn midpoint_3d_rejects_own_end_without_collapsing_the_line() {
    let mut s = Session::default();
    sketch_3d_on_xy(&mut s);
    let line = run(&mut s, "sketch.line3d", json!({"points":[[2,4,6],[10,12,14]]}))["curves"][0].as_str().unwrap().to_string();
    let doc = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    for end in ["start", "end"] {
        for p in [json!({"point":format!("{line}.{end}"),"line":line}), json!({"a":line,"b":format!("{line}.{end}")})] {
            let e = s.execute("sketch.constraint.midpoint", &p).unwrap_err().to_string();
            assert!(e.contains("a line's own end can't be its midpoint"), "{p}: {e}");
            assert_eq!(s.doc.to_json(), doc, "{p}");
            assert_eq!((s.undo.len(), s.redo.len()), history, "{p}");
        }
    }
}

/// The issue's planar/3D perpendicular pair retains free translation and rotation.
#[test]
fn move_copy_3d_perpendicular_uses_free_directions() {
    let (mut s, sketch) = plane_3d_sketch();
    let plane = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}))["curves"][0].as_str().unwrap().to_string();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[20,0,5],[20,10,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.perpendicular", json!({"a":plane,"b":line}));
    let before = stored_wire(&s, sketch, &line);
    // A turn asks for an X component the perpendicular relation forbids. The
    // translation in Y and Z remains available; the targets must not become pins.
    run(&mut s, "sketch.move", json!({"entities":[line],"translate":[3,4],"angle":30,"z":2}));
    let after = stored_wire(&s, sketch, &line);
    let direction = after.fit[1] - after.fit[0];
    assert!(direction.len() > 1.0);
    assert!(direction.dot(Vec3::new(1.0, 0.0, 0.0)).abs() / direction.len() < 1e-6);
    assert!(after.fit.iter().zip(&before.fit).any(|(a, b)| (a.y - b.y).abs() > 1e-6));
    assert!(after.fit.iter().zip(&before.fit).all(|(a, b)| (a.z - b.z - 2.0).abs() < 1e-6));
    // The line moves as one piece: it keeps its 10 mm.
    assert!((direction.len() - 10.0).abs() < 1e-6, "length {}", direction.len());
}

#[test]
fn move_copy_3d_fully_fixed_line_stays_fixed() {
    let (mut s, sketch) = plane_3d_sketch();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[20,0,5],[20,10,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{line}.start")}));
    run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{line}.end")}));
    let before = s.doc.to_json();
    let error = s.execute("sketch.move", &json!({"entities":[line],"translate":[3,4],"z":2})).unwrap_err();
    assert!(error.to_string().contains("fixed"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(stored_wire(&s, sketch, &line).fit.len(), 2);
}

/// A translation cannot leave a fixed start where it is, so it is refused by name rather than
/// stretching the line to its free end's target.
#[test]
fn move_copy_3d_translating_a_line_with_a_fixed_start_is_refused() {
    let (mut s, sketch) = plane_3d_sketch();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[20,0,5],[20,10,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{line}.start")}));
    let before = s.doc.to_json();
    let error = s.execute("sketch.move", &json!({"entities":[line],"translate":[3,4],"z":2})).unwrap_err();
    assert!(error.to_string().contains("fixed"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(stored_wire(&s, sketch, &line).fit.len(), 2);
}

/// A turn is the motion a fixed end allows: the line turns about its fixed start and keeps its
/// length, its free end moving.
#[test]
fn move_copy_3d_turning_a_line_with_a_fixed_start_turns_it_about_that_start() {
    let (mut s, sketch) = plane_3d_sketch();
    let line = run(&mut s, "sketch.line3d", json!({"points":[[20,0,5],[20,10,5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{line}.start")}));
    let before = stored_wire(&s, sketch, &line);
    run(&mut s, "sketch.move", json!({"entities":[line],"angle":30}));
    let after = stored_wire(&s, sketch, &line);
    assert!((after.fit[0] - before.fit[0]).len() < 1e-6, "the fixed start stays: {:?}", after.fit[0]);
    assert!(((after.fit[1] - after.fit[0]).len() - 10.0).abs() < 1e-6, "the line keeps its length");
    assert!((after.fit[1] - before.fit[1]).len() > 1e-3, "the free end turns: {:?}", after.fit[1]);
}

/// #31004: a point of a drawn 3D curve is named with `@` as with `.`, and one out of range gets
/// the 3D refusal, not the planar "unknown entity".
#[test]
fn fix_reads_the_at_form_of_a_3d_point_and_refuses_one_out_of_range_as_3d() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let a = run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[10,0,0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{a}@0")}));
    let err = s.execute("sketch.constraint.fix", &json!({"entity": format!("{a}@99")})).unwrap_err().to_string();
    assert!(err.contains("is not a drawn 3D curve or point"), "{err}");
}

#[test]
fn perpendicular_3d_line_to_origin_plane_construction_plane_and_planar_face() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "h"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "30 deg", "name": "Tilted"}));
    let sketch = sketch_3d_on_xy(&mut s);

    let l_xy = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [10, 0, 0]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{l_xy}.start")}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": l_xy, "b": "xy"}));
    let d = fit(&s, &l_xy, 1) - fit(&s, &l_xy, 0);
    assert!(d.x.abs() < 1e-6 && d.y.abs() < 1e-6 && d.z.abs() > 1.0, "{d:?}");

    let l_face = run(&mut s, "sketch.line3d", json!({"points": [[5, 5, 10], [15, 10, 20]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{l_face}.start")}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": l_face, "b": {"body": "Body1", "face": [20, 10, 10]}}));
    let d = fit(&s, &l_face, 1) - fit(&s, &l_face, 0);
    assert!(d.x.abs() < 1e-6 && d.y.abs() < 1e-6 && d.z.abs() > 1.0, "{d:?}");

    let l_plane = run(&mut s, "sketch.line3d", json!({"points": [[0, 20, 0], [0, 30, 5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{l_plane}.start")}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": l_plane, "b": "Tilted"}));
    let d = fit(&s, &l_plane, 1) - fit(&s, &l_plane, 0);
    let expected = Vec3::new(0.0, -0.5, 0.75_f64.sqrt());
    assert!(d.cross(expected).len() < 1e-5 * d.len(), "perpendicular to Tilted plane: {d:?}");

    // Save and reopen, then update parameter driving the face.
    run(&mut s, "sketch.finish", json!({}));
    let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    run(&mut reopened, "parameters.change", json!({"name": "h", "expression": "22 mm"}));
    let d = solved_fit(&reopened, sketch, &l_face, 1) - solved_fit(&reopened, sketch, &l_face, 0);
    assert!(d.x.abs() < 1e-6 && d.y.abs() < 1e-6 && d.z.abs() > 1.0, "{d:?}");
}

#[test]
fn equal_3d_follows_a_2d_circle_and_a_model_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 20, "width": 20, "height": 35}));
    sketch_3d_on_xy(&mut s);
    let c2 = run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 8}))["curves"][0].as_str().unwrap().to_string();
    let arc = run(&mut s, "sketch.arc3d", json!({"start": [0, 0, 0], "through": [10, 10, 3], "end": [20, 0, 6]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.equal", json!({"a": arc, "b": c2}));
    let measured = |s: &mut Session, id: &str| run(s, "sketch.dimension", json!({"entities": [id], "driven": true}))["measured"].as_f64().unwrap();
    assert!((measured(&mut s, &arc) - 8.0).abs() < 1e-6);
    let line = run(&mut s, "sketch.line3d", json!({"points": [[0, 30, 0], [5, 40, 9]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.equal", json!({"a": line, "b": {"edge": [100, 0, 17]}}));
    assert!((measured(&mut s, &line) - 35.0).abs() < 1e-6);
    // Deleting the 2D circle takes the Equal held to it along, and nothing else.
    let sketch = s.active_sketch.unwrap();
    let equals = |s: &Session| {
        let all = &s.doc.sketch(sketch).unwrap().wire_constraints;
        all.iter().filter(|c| matches!(c.kind, solidcraft_sketch::WireConstraintKind::Equal { .. })).count()
    };
    assert_eq!(equals(&s), 2);
    run(&mut s, "sketch.delete", json!({"entities": [c2]}));
    assert_eq!(equals(&s), 1);
    s.doc.sketch(sketch).unwrap().validate_wire_constraints().unwrap();
}

#[test]
fn tangent_3d_to_2d_curves_model_edges_and_planar_faces() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "20 mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "d", "height": 10}));
    let sketch = sketch_3d_on_xy(&mut s);

    let c2 = run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 8}))["curves"][0].as_str().unwrap().to_string();
    let l2 = run(&mut s, "sketch.line", json!({"points": [[0, 25], [20, 25]]}))["curves"][0].as_str().unwrap().to_string();

    // 1. 3D line tangent to 2D circle.
    let w_line = run(&mut s, "sketch.line3d", json!({"points": [[24, 12, 3], [38, 11, 5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": w_line, "b": c2}));
    let (ls, le) = (fit(&s, &w_line, 0), fit(&s, &w_line, 1));
    assert!(ls.z.abs() < 1e-6 && le.z.abs() < 1e-6, "{ls:?} {le:?}");
    let dir = (le - ls).normalized().unwrap();
    assert!(((ls - Vec3::new(30.0, 0.0, 0.0)).cross(dir).len() - 8.0).abs() < 1e-5, "{ls:?} {le:?}");

    // 2. 3D arc tangent to 2D line.
    let w_arc = run(&mut s, "sketch.arc3d", json!({"start": [5, 22, 4], "through": [10, 22, 9], "end": [15, 22, 4]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": w_arc, "b": l2}));
    let arc_start = fit(&s, &w_arc, 0);
    assert!((arc_start.y - 25.0).abs() < 1e-6 && arc_start.z.abs() < 1e-6, "arc on 2D line: {arc_start:?}");
    let arc_tan = arc_end_tangent(&s, &w_arc, false);
    assert!(arc_tan.cross(Vec3::X).len() < 1e-6, "arc tangent parallel to l2: {arc_tan:?}");

    // 2b. 3D arc tangent to 2D circle.
    let w_arc_c2 = run(&mut s, "sketch.arc3d", json!({"start": [39, 0.5, 2], "through": [43, 0.5, 7], "end": [48, 0.5, 2]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": w_arc_c2, "b": c2}));
    let arc_c2_start = fit(&s, &w_arc_c2, 0);
    let c2_center = Vec3::new(30.0, 0.0, 0.0);
    assert!(arc_c2_start.z.abs() < 1e-6 && ((arc_c2_start - c2_center).len() - 8.0).abs() < 1e-5, "arc on 2D circle: {arc_c2_start:?}");
    let arc_c2_tan = arc_end_tangent(&s, &w_arc_c2, false);
    let c2_tan = Vec3::Z.cross(arc_c2_start - c2_center).normalized().unwrap();
    assert!(arc_c2_tan.cross(c2_tan).len() < 1e-6, "arc tangent parallel to c2: {arc_c2_tan:?} {c2_tan:?}");

    // 3. 3D line and 3D arc tangent to circular model edge (auto-included at Z=10).
    let w_cyl = run(&mut s, "sketch.line3d", json!({"points": [[10, -5, 10], [10, 12, 14]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": w_cyl, "b": {"body": "Body1", "edge": [10, 0, 10]}}));
    let (cs, ce) = (fit(&s, &w_cyl, 0), fit(&s, &w_cyl, 1));
    assert!((cs.z - 10.0).abs() < 1e-6 && (ce.z - 10.0).abs() < 1e-6, "tangent line on top rim Z=10: {cs:?} {ce:?}");
    let cdir = (ce - cs).normalized().unwrap();
    assert!(((cs - Vec3::new(0.0, 0.0, 10.0)).cross(cdir).len() - 10.0).abs() < 1e-5, "{cs:?} {ce:?}");

    let w_arc_cyl = run(&mut s, "sketch.arc3d", json!({"start": [11, 0.5, 12], "through": [15, 0.5, 17], "end": [20, 0.5, 12]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": w_arc_cyl, "b": {"body": "Body1", "edge": [10, 0, 10]}}));
    let arc_cyl_start = fit(&s, &w_arc_cyl, 0);
    let cyl_center = Vec3::new(0.0, 0.0, 10.0);
    assert!(
        (arc_cyl_start.z - 10.0).abs() < 1e-6 && ((arc_cyl_start - cyl_center).len() - 10.0).abs() < 1e-5,
        "arc on model rim Z=10: {arc_cyl_start:?}"
    );
    let arc_cyl_tan = arc_end_tangent(&s, &w_arc_cyl, false);
    let cyl_tan = Vec3::Z.cross(arc_cyl_start - cyl_center).normalized().unwrap();
    assert!(arc_cyl_tan.cross(cyl_tan).len() < 1e-6, "arc tangent parallel to rim: {arc_cyl_tan:?} {cyl_tan:?}");

    // 4. 3D control-point spline tangent to 2D line, and 3D arc tangent to top planar face.
    let sp = run(&mut s, "sketch.spline3d.control_point", json!({"points": [[2, 23, 2], [8, 28, 4], [14, 34, 8], [20, 40, 12]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": format!("{sp}.start"), "b": l2}));
    let (sp0, sp1) = (fit(&s, &sp, 0), fit(&s, &sp, 1));
    assert!((sp0.y - 25.0).abs() < 1e-6 && sp0.z.abs() < 1e-6 && (sp1.y - 25.0).abs() < 1e-6 && sp1.z.abs() < 1e-6, "{sp0:?} {sp1:?}");
    let sp_tan = (sp1 - sp0).normalized().unwrap();
    assert!(sp_tan.cross(Vec3::X).len() < 1e-6, "spline start leg parallel to l2: {sp_tan:?}");

    let face_arc = run(&mut s, "sketch.arc3d", json!({"start": [-5, -5, 12], "through": [0, -5, 17], "end": [5, -5, 12]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": face_arc, "b": {"body": "Body1", "face": [0, 0, 10]}}));
    assert!((fit(&s, &face_arc, 0).z - 10.0).abs() < 1e-6);
    assert!(arc_end_tangent(&s, &face_arc, false).z.abs() < 1e-6, "face arc tangent in face plane");

    // Changing cylinder diameter updates the tangent line on reopen.
    run(&mut s, "sketch.finish", json!({}));
    let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    run(&mut reopened, "parameters.change", json!({"name": "d", "expression": "30 mm"}));
    let (rs, re) = (solved_fit(&reopened, sketch, &w_cyl, 0), solved_fit(&reopened, sketch, &w_cyl, 1));
    let rdir = (re - rs).normalized().unwrap();
    assert!(((rs - Vec3::new(0.0, 0.0, 10.0)).cross(rdir).len() - 15.0).abs() < 1e-5, "{rs:?} {re:?}");
}

/// Regression for the 0.63.0 uninitialized-frame bug (#25294): constraining a 3D line to a
/// 2D line of the same sketch must work on the very first constraint and after reopening a saved
/// design, when `Sketch::frame` has not been populated yet.
#[test]
fn first_3d_to_2d_constraints_work_without_intermediate_edits_or_after_reopen() {
    let mut s = Session::default();
    let sketch = sketch_3d_on_xy(&mut s);
    let l2 = run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 10]]}))["curves"][0].as_str().unwrap().to_string();
    let w1 = run(&mut s, "sketch.line3d", json!({"points": [[2, 4, 5], [8, 18, 12]]}))["curves"][0].as_str().unwrap().to_string();
    // Immediately constrain `w1` to `l2` with no other 3D edits in between.
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{w1}.end"), "b": l2}));
    let end = fit(&s, &w1, 1);
    assert!((end.y - 10.0).abs() < 1e-6 && end.z.abs() < 1e-6, "{end:?}");

    // Reopen the saved design and immediately add 3D-to-2D Perpendicular and Parallel on fresh lines.
    run(&mut s, "sketch.finish", json!({}));
    let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    run(&mut reopened, "sketch.edit", json!({"sketch": sketch}));
    let w2 = run(&mut reopened, "sketch.line3d", json!({"points": [[0, 0, 5], [10, 5, 10]]}))["curves"][0].as_str().unwrap().to_string();
    let w3 = run(&mut reopened, "sketch.line3d", json!({"points": [[0, 20, 5], [5, 30, 12]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut reopened, "sketch.constraint.perpendicular", json!({"a": w2, "b": l2}));
    run(&mut reopened, "sketch.constraint.parallel", json!({"a": w3, "b": l2}));
    let d2 = fit(&reopened, &w2, 1) - fit(&reopened, &w2, 0);
    let d3 = fit(&reopened, &w3, 1) - fit(&reopened, &w3, 0);
    assert!(d2.x.abs() < 1e-6, "perpendicular to X-aligned 2D line: {d2:?}");
    assert!(d3.y.abs() < 1e-6 && d3.z.abs() < 1e-6, "parallel to X-aligned 2D line: {d3:?}");
}

/// A mixed-space component sketch (containing both `WireSpace::Component` and `WireSpace::World`
/// wires) reopened at a moved occurrence must resolve transient `sk.frame` in component-local
/// coordinates when computing closer endpoints for a `WireSpace::Component` curve.
#[test]
fn tangent_in_reopened_mixed_space_component_sketch_picks_local_closer_end() {
    let (mut s, component, _first, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    let l2 = run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"][0].as_str().unwrap().to_string();
    // Start (0, 1, 0) is distance 1 from local l2 (y = 0, z = 0), whereas end (15, 35, 0) would
    // be closer to world-transformed l2 (x = 20, y = 30..50, z = 40).
    let sp = s
        .doc_mut()
        .sketch_mut(sketch)
        .unwrap()
        .add_drawn_control_in(
            &[Vec3::new(0.0, 1.0, 0.0), Vec3::new(5.0, 10.0, 0.0), Vec3::new(10.0, 20.0, 0.0), Vec3::new(15.0, 35.0, 0.0)],
            3,
            WireSpace::Component,
        )
        .unwrap();
    // Unrelated world-space wire in the same sketch.
    let _world_arc = s
        .doc_mut()
        .sketch_mut(sketch)
        .unwrap()
        .add_drawn_arc_in(&[Vec3::new(20.0, 40.0, 45.0), Vec3::new(10.0, 30.0, 45.0), Vec3::new(20.0, 20.0, 45.0)], WireSpace::World)
        .unwrap();
    s.refresh();
    run(&mut s, "sketch.finish", json!({}));

    let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    run(&mut reopened, "component.activate", json!({"component": component, "occurrence": second, "path": [second]}));
    run(&mut reopened, "sketch.edit", json!({"sketch": sketch}));
    assert!(reopened.doc.sketch(sketch).unwrap().frame.0.is_none());

    run(&mut reopened, "sketch.constraint.tangent", json!({"a": sp, "b": l2}));
    let sk = reopened.doc.sketch(sketch).unwrap();
    assert!(
        sk.wire_constraints.iter().any(|c| matches!(
            &c.kind,
            solidcraft_sketch::WireConstraintKind::TangentCurve { curve, target, end: Some(0), .. } if curve == &sp && target == &l2
        )),
        "expected TangentCurve on start end (index 0): {:?}",
        sk.wire_constraints
    );
    let (sp0, sp1) = (fit(&reopened, &sp, 0), fit(&reopened, &sp, 1));
    assert!(sp0.y.abs() < 1e-6 && sp0.z.abs() < 1e-6 && sp1.y.abs() < 1e-6 && sp1.z.abs() < 1e-6, "{sp0:?} {sp1:?}");
}

/// A STEP assembly has a component's curves at each of its placements, also a curve of an older
/// design that stays where it is in the world: with the component placed twice, the reply says so.
/// The flat file has that curve once, where it is, and nothing to say.
#[test]
fn an_exported_assembly_says_that_a_world_curve_is_at_each_placement() {
    let (mut s, _, _, _) = second_frame();
    let sketch = s.active_sketch.unwrap();
    s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_wire(&[Vec3::new(17.0, 32.0, 45.0), Vec3::new(17.0, 32.0, 55.0)]).unwrap();
    s.refresh();
    run(&mut s, "sketch.finish", json!({}));
    let path = std::env::temp_dir().join(format!("solidcraft-world-curve-{}.step", std::process::id()));
    let file = path.to_string_lossy().into_owned();
    let mut export = |mut p: Value| {
        p["path"] = Value::from(file.as_str());
        p["sketch_curves"] = Value::from(true);
        let reply = run(&mut s, "file.export_step", p);
        let sets = std::fs::read_to_string(&path).unwrap().matches("=GEOMETRIC_CURVE_SET(").count();
        (sets, reply["warnings"].to_string().contains("do not move with the component"))
    };
    assert_eq!(export(json!({})), (1, true));
    assert_eq!(export(json!({"structure": "products"})), (1, false));
    let _ = std::fs::remove_file(&path);
}

/// Beside chosen bodies the placements are parts of their own, so a curve that stays where it is in
/// the world is in the file once: in the part at the placement the sketch is drawn at, in that
/// part's coordinates. The curve that moves with the component is at each. With a body chosen at
/// the other placement alone the first curve has no place, and the reply says so.
#[test]
fn a_world_curve_beside_chosen_bodies_is_where_it_stands_or_said_to_be_missing() {
    let (mut s, component, first, second) = second_frame();
    let sketch = s.active_sketch.unwrap();
    s.doc_mut().sketch_mut(sketch).unwrap().add_drawn_wire(&[Vec3::new(17.0, 32.0, 45.0), Vec3::new(17.0, 32.0, 55.0)]).unwrap();
    s.refresh();
    // In the component from (1,1,1) to (1,1,8): (x,y,z) of it is (20-y,30+x,40+z) of the world here.
    run(&mut s, "sketch.line3d", json!({"points":[[19,31,41],[19,31,48]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Block"}));
    let path = std::env::temp_dir().join(format!("solidcraft-world-curve-chosen-{}.step", std::process::id()));
    let file = path.to_string_lossy().into_owned();
    // The first point of each line of each part's curve set, and whether the reply says that one is
    // missing.
    let export = |s: &mut Session, bodies: &[&str]| {
        let reply = run(s, "file.export_step", json!({"path": file, "bodies": bodies, "sketch_curves": true}));
        let text = std::fs::read_to_string(&path).unwrap().replace('\n', "");
        let entity: std::collections::BTreeMap<&str, &str> = text.split(';').filter_map(|e| e.split_once('=')).collect();
        // The references in one entity's text, in order.
        let refs = |of: &str| -> Vec<String> {
            let ids = of.split('#').skip(1).map(|x| x.chars().take_while(char::is_ascii_digit).collect::<String>());
            ids.map(|id| format!("#{id}")).collect()
        };
        // `TRIMMED_CURVE(name, basis, (first point, parameter), …)`
        let first = |line: &str| -> Vec<i64> {
            let point = entity[refs(entity[line])[1].as_str()].strip_prefix("CARTESIAN_POINT('',(").unwrap();
            point.trim_end_matches(')').split(',').map(|x| x.parse::<f64>().unwrap().round() as i64).collect()
        };
        let sets = entity.values().filter(|e| e.starts_with("GEOMETRIC_CURVE_SET("));
        let mut lines: Vec<Vec<i64>> = sets.flat_map(|set| refs(set)).map(|line| first(&line)).collect();
        lines.sort();
        (lines, reply["warnings"].to_string().contains("so they are left out"))
    };
    let (at_first, at_second) = ("Block", "Block (Wire owner:2)");
    // While the second placement is edited the sketch is drawn there: (2,3,5) of the component.
    assert_eq!(export(&mut s, &[at_second]), (vec![vec![1, 1, 1], vec![2, 3, 5]], false));
    assert_eq!(export(&mut s, &[at_first]), (vec![vec![1, 1, 1]], true));
    // At the first placement, which moves nothing, it is the world's own point.
    run(&mut s, "component.activate", json!({"component":component,"occurrence":first,"path":[first]}));
    assert_eq!(export(&mut s, &[at_first]), (vec![vec![1, 1, 1], vec![17, 32, 45]], false));
    assert_eq!(export(&mut s, &[at_first, at_second]), (vec![vec![1, 1, 1], vec![1, 1, 1], vec![17, 32, 45]], false));
    assert_eq!(export(&mut s, &[at_second]), (vec![vec![1, 1, 1]], true));
    assert!(s.doc.occurrences.iter().any(|o| o.id == second));
    let _ = std::fs::remove_file(&path);
}

fn arc_end_tangent(s: &Session, id: &str, at_end: bool) -> Vec3 {
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let w = sk.wires.iter().find(|w| w.id == id).unwrap();
    let arc = w.arc.as_ref().unwrap();
    let pt = if at_end { arc.end } else { arc.start };
    arc.normal.cross(pt - arc.center).normalized().unwrap()
}

/// Regression for #29799: in a 3D sketch on another plane, constraints must work with both
/// wires previously included from another sketch via `sketch.include_3d` and direct
/// `{sketch, curve}` references (auto-including at 3D height and reusing existing includes),
/// and continue following source edits after reopen.
#[test]
fn cross_sketch_3d_constraints_use_included_and_external_curves() {
    let mut s = Session::default();
    let s1 = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let l1 = run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 10]]}))["curves"][0].as_str().unwrap().to_string();
    let l_del = run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]]}))["curves"][0].as_str().unwrap().to_string();
    let c1 = run(&mut s, "sketch.circle.center", json!({"center": [30, 10], "radius": 6}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let w_s1 = run(&mut s, "sketch.line3d", json!({"points": [[0, 10, 5], [0, 30, 5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));

    let s2 = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));

    // 1. Explicitly included line from Sketch 1 (off the XZ plane at y = 10, z = 0).
    let inc_link = run(&mut s, "sketch.include_3d", json!({"refs": [{"sketch": s1, "curve": l1}]}))["links"][0]["link"].as_str().unwrap().to_string();
    let inc_l1 = s.doc.sketch(s2).unwrap().wires.iter().find(|w| w.link.as_deref() == Some(inc_link.as_str())).unwrap().id.clone();

    let w_perp = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 2], [10, 8, 6]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": w_perp, "b": inc_l1}));
    let d_perp = fit(&s, &w_perp, 1) - fit(&s, &w_perp, 0);
    assert!(d_perp.x.abs() < 1e-6, "perpendicular to included Sketch 1 line: {d_perp:?}");

    // 2. Direct `{sketch, curve}` reference to `l1` reuses the existing `Include` link/wire.
    let wires_before = s.doc.sketch(s2).unwrap().wires.len();
    let links_before = s.doc.sketch(s2).unwrap().links.len();
    let w_par = run(&mut s, "sketch.line3d", json!({"points": [[0, 5, 10], [5, 15, 18]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.parallel", json!({"a": w_par, "b": {"sketch": s1, "curve": l1}}));
    let sk2 = s.doc.sketch(s2).unwrap();
    assert_eq!(sk2.links.len(), links_before, "existing Include link should be reused");
    assert_eq!(sk2.wires.len(), wires_before + 1, "only w_par was added, no duplicate included wire");
    let d_par = fit(&s, &w_par, 1) - fit(&s, &w_par, 0);
    assert!(d_par.y.abs() < 1e-6 && d_par.z.abs() < 1e-6, "parallel to Sketch 1 line: {d_par:?}");

    // 3. Perpendicular & Collinear directly against Sketch 1's 3D line `w_s1` (along +Y at x = 0, z = 5).
    let w_ext3d = run(&mut s, "sketch.line3d", json!({"points": [[2, 0, 2], [6, 12, 8]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": w_ext3d, "b": {"sketch": s1, "curve": w_s1}}));
    let d_ext3d = fit(&s, &w_ext3d, 1) - fit(&s, &w_ext3d, 0);
    assert!(d_ext3d.y.abs() < 1e-6, "perpendicular to Sketch 1 3D line: {d_ext3d:?}");

    let w_col = run(&mut s, "sketch.line3d", json!({"points": [[4, 15, 9], [9, 25, 12]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.collinear", json!({"a": w_col, "b": {"sketch": s1, "curve": w_s1}}));
    for idx in [0, 1] {
        let p = fit(&s, &w_col, idx);
        assert!(p.x.abs() < 1e-6 && (p.z - 5.0).abs() < 1e-6, "collinear with Sketch 1 3D line: {p:?}");
    }

    // 4. Coincident point on `l1` stays at `l1`'s true 3D height (y = 10, z = 0), not projected to XZ.
    let w_coinc = run(&mut s, "sketch.line3d", json!({"points": [[5, 3, 4], [15, 4, 8]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{w_coinc}.start"), "b": {"sketch": s1, "curve": l1}}));
    let p_coinc = fit(&s, &w_coinc, 0);
    assert!((p_coinc.y - 10.0).abs() < 1e-6 && p_coinc.z.abs() < 1e-6, "coincident on true 3D l1: {p_coinc:?}");

    // 5. Tangent to Sketch 1's 2D circle `c1` (center [30, 10, 0], radius 6).
    let w_tan = run(&mut s, "sketch.line3d", json!({"points": [[24, 18, 3], [38, 17, 5]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.tangent", json!({"a": w_tan, "b": {"sketch": s1, "curve": c1}}));
    let (ts, te) = (fit(&s, &w_tan, 0), fit(&s, &w_tan, 1));
    assert!(ts.z.abs() < 1e-6 && te.z.abs() < 1e-6, "tangent line lies in circle's Z=0 plane: {ts:?} {te:?}");
    let dist = cad_geom::vec_geom::line_point_distance(ts, te - ts, Vec3::new(30.0, 10.0, 0.0));
    assert!((dist - 6.0).abs() < 1e-5, "{ts:?} {te:?} dist={dist}");

    // Include `l_del` while healthy; deleting `l_del` in Sketch 1 marks it lost and blocks reuse.
    run(&mut s, "sketch.include_3d", json!({"refs": [{"sketch": s1, "curve": l_del}]}));

    // 6. Edit Sketch 1 so `l1` rotates to `(20, 20, 0)` and `l_del` is deleted, then reopen.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.edit", json!({"sketch": s1}));
    run(&mut s, "sketch.move_point", json!({"point": format!("{l1}.end"), "to": [20, 30]}));
    run(&mut s, "sketch.delete", json!({"entities": [l_del]}));
    run(&mut s, "sketch.finish", json!({}));

    let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    let d_perp_after = solved_fit(&reopened, s2, &w_perp, 1) - solved_fit(&reopened, s2, &w_perp, 0);
    assert!(
        (d_perp_after.x + d_perp_after.y).abs() < 1e-6 && d_perp_after.x.abs() + d_perp_after.y.abs() + d_perp_after.z.abs() > 1.0,
        "perpendicular updated: {d_perp_after:?}"
    );
    let d_par_after = solved_fit(&reopened, s2, &w_par, 1) - solved_fit(&reopened, s2, &w_par, 0);
    assert!(
        (d_par_after.x - d_par_after.y).abs() < 1e-6 && d_par_after.z.abs() < 1e-6 && d_par_after.x.abs() > 1.0,
        "parallel updated: {d_par_after:?}"
    );

    run(&mut reopened, "sketch.edit", json!({"sketch": s2}));
    let w_lost = run(&mut reopened, "sketch.line3d", json!({"points": [[0, 25, 2], [10, 25, 4]]}))["curves"][0].as_str().unwrap().to_string();
    assert!(
        reopened.execute("sketch.constraint.parallel", &json!({"a": w_lost, "b": {"sketch": s1, "curve": l_del}})).is_err(),
        "lost Include link should not be reused"
    );
}

/// Measure gives a 3D spline's length along the curve, not along the polyline drawn for it,
/// which runs inside it: the parabola's own length, 10 (2√5 + asinh 2).
#[test]
fn measure_gives_a_3d_splines_length_along_the_curve() {
    let (mut s, sketch) = sketch_3d();
    let wire = run(&mut s, CONTROL, json!({"points": PARABOLA}))["curves"][0].as_str().unwrap().to_string();
    let drawn: f64 = stored_wire(&s, sketch, &wire).pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "sketch_curve", "id": wire, "sketch": sketch}]}));
    let length = r["items"][0]["length_mm"].as_f64().unwrap();
    assert!((length - parabola_length()).abs() < 1e-6, "{length} against {}: {r}", parabola_length());
    assert!(drawn < length - 1e-9, "the drawn polyline {drawn} should run inside the curve");
    // A spline through fit points the same: longer than its drawn polyline, and no longer than
    // the control polygon of its Bézier spans lets it be (the spans' control points bound it).
    let fit =
        run(&mut s, "sketch.spline3d", json!({"points": [[0, 0, 0], [5, 2, 1], [10, 0, 3], [15, 4, 2]]}))["curves"][0].as_str().unwrap().to_string();
    let drawn: f64 = stored_wire(&s, sketch, &fit).pts.windows(2).map(|w| w[0].dist(w[1])).sum();
    let r = run(&mut s, "inspect.measure", json!({"items": [{"type": "sketch_curve", "id": fit, "sketch": sketch}]}));
    let length = r["items"][0]["length_mm"].as_f64().unwrap();
    assert!(length > drawn + 1e-9 && length < drawn * 1.01, "{length} against the drawn {drawn}: {r}");
}
