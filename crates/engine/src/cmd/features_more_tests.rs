use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use cad_values::Vec3;
use solidcraft_doc::kernel::{Body, EdgeInfo};
use solidcraft_doc::{ModelBody, ModelState};
use std::cell::Cell;

use super::{edge_floor, edge_mid};
use crate::Session;

#[test]
fn grouped_face_auto_operation_keeps_implicit_and_explicit_participants() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Stock"}));
    run(&mut s, "component.activate", json!({"component":0}));
    for offset in [0., 30.] {
        if offset != 0. {
            run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[offset,0,0]}));
        }
        // To Object follows the target's side, even when the distance and
        // direction fields still describe the opposite extrusion.
        for (height, expected) in [(8., "cut"), (12., "join")] {
            let params = json!({"faces":[[offset+2.,2,10],[offset+8.,8,10]],"face_body":"Stock",
                "to":[offset+5.,5,height],"direction":"negative"});
            assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some(expected));
        }
        for distance in [-2., 2.] {
            let mut params = json!({"faces":[[offset+2.,2,10],[offset+8.,8,10]],"distance":distance});
            let expected = if distance < 0. { "cut" } else { "join" };
            assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some(expected));
            params["face_body"] = json!("Stock");
            assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some(expected));
            let mut actual = s.scratch();
            if offset != 0. {
                run(&mut actual, "component.activate", json!({"component":part["component"]}));
            }
            params["operation"] = json!("auto");
            let made = run(&mut actual, "solid.extrude", params);
            let body = actual.model.state().body("Stock").unwrap().body.clone();
            let volume = solidcraft_kernel::measure(&body).unwrap().volume;
            assert!(
                (volume - (1000. + 100. * distance)).abs() < 1e-6,
                "offset={offset}, distance={distance}, volume={volume}, feature={:?}",
                actual.doc.feature(made["feature"].as_u64().unwrap())
            );
        }
        if offset != 0. {
            // Outside the edited component, grouping keeps the original explicit
            // face command's coordinate and participant behavior.
            let mut grouped = s.scratch();
            let mut single = s.scratch();
            run(&mut grouped, "solid.extrude", json!({"faces":[[32,2,10],[38,8,10]],"face_body":"Stock","distance":-2,"operation":"cut"}));
            run(&mut single, "solid.extrude", json!({"face":[32,2,10],"face_body":"Stock","distance":-2,"operation":"cut"}));
            let volume = |session: &Session| solidcraft_kernel::measure(&session.model.state().body("Stock").unwrap().body).unwrap().volume;
            assert!((volume(&grouped) - volume(&single)).abs() < 1e-6);
        }
    }
    run(&mut s, "solid.box", json!({"corner":[100,0,0],"length":10,"width":10,"height":10,"body_name":"Other"}));
    let mut params = json!({"faces":[[32,2,10],[38,8,10]],"face_body":"Stock","distance":-2});
    // The picked part takes part beside the active component's own body (#5679): going in cuts
    // it, and the top level's own body is left alone.
    assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some("cut"), "the picked body takes part beside the active component's own");
    for operation in ["auto", "cut"] {
        let mut t = s.scratch();
        let mut p = params.clone();
        p["operation"] = json!(operation);
        run(&mut t, "solid.extrude", p);
        let volume = |name: &str| solidcraft_kernel::measure(&t.model.state().body(name).unwrap().body).unwrap().volume;
        assert!(
            (volume("Stock") - 800.).abs() < 1e-6 && (volume("Other") - 1000.).abs() < 1e-6,
            "{operation}: {} {}",
            volume("Stock"),
            volume("Other")
        );
    }
    params["participants"] = json!(["Stock"]);
    assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some("cut"));
    params["participants"] = json!(["Other"]);
    assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some("join"));
}

/// Grouped faces are picked in the world, so a construction plane they extrude to is read there
/// too, not in the frame of the moved component that is active (#8527).
#[test]
fn grouped_face_auto_operation_reads_a_root_plane_in_the_world() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Stock"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[0,0,20]}));
    run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":"25 mm","name":"Below"}));
    run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":"35 mm","name":"Above"}));
    run(&mut s, "component.activate", json!({"component":part["component"]}));
    // The top face is at z = 30 in the world: Below (z = 25) is inside the part, Above 5 mm over it.
    for (plane, expected, volume) in [("Below", "cut", 500.), ("Above", "join", 1500.)] {
        let params = json!({"faces":[[2,2,30],[8,8,30]],"face_body":"Stock","to":{"plane":plane}});
        assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some(expected), "{plane}");
        let mut actual = s.scratch();
        let mut params = params;
        params["operation"] = json!("auto");
        run(&mut actual, "solid.extrude", params);
        let got = solidcraft_kernel::measure(&actual.model.state().body("Stock").unwrap().body).unwrap().volume;
        assert!((got - volume).abs() < 1e-6, "{plane}: {got}, want {volume}");
    }
}

/// A part inserted into a new design (a STEP file) sits in its own component under the empty
/// root. A sketch on its face must join it going out and cut it going in, never make a
/// separate body beside it.
#[test]
fn sketch_on_a_part_in_another_component_joins_and_cuts_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Stock"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "sketch.create", json!({"plane":{"face":[5,5,10]},"project_edges":false}));
    run(&mut s, "sketch.rectangle.center", json!({"center":[5,5],"corner":[6,6]}));
    run(&mut s, "sketch.circle.center", json!({"center":[2,2],"radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    let added = 3. * (4. + std::f64::consts::PI);
    for (params, expected, volume) in [
        (json!({"distance":3}), "join", 1000. + added),
        (json!({"distance":-3}), "cut", 1000. - added),
        (json!({"distance":3,"direction":"negative"}), "cut", 1000. - added),
        // Through All with no distance cut nothing and made a separate body.
        (json!({"through_all":true,"direction":"negative"}), "cut", 1000. - 10. / 3. * added),
    ] {
        assert_eq!(crate::auto_operation(&s, &params).unwrap(), Some(expected), "{params}");
        for operation in ["auto", expected] {
            let mut t = s.scratch();
            let mut p = params.clone();
            p["operation"] = json!(operation);
            p["profiles"] = json!("all");
            run(&mut t, "solid.extrude", p);
            let st = t.model.state();
            assert_eq!(st.bodies.len(), 1, "{params} {operation}: no separate body");
            let got = solidcraft_kernel::measure(&st.body("Stock").unwrap().body).unwrap().volume;
            assert!((got - volume).abs() < 1e-2, "{params} {operation}: volume {got}, expected {volume}");
        }
    }
}

/// Every way an extrude can go into a part inserted in its own component (negative distance,
/// negative direction, Through All, symmetric, To Object, a start offset, past the far side,
/// a face instead of a sketch) cuts that part, with `auto` and with an explicit Cut; going
/// out joins it. None makes a separate body.
#[test]
fn every_inward_extrude_into_a_part_in_another_component_cuts_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Stock"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let mut sketched = s.scratch();
    run(&mut sketched, "sketch.create", json!({"plane":{"face":[5,5,10]},"project_edges":false}));
    run(&mut sketched, "sketch.rectangle.center", json!({"center":[5,5],"corner":[6,6]}));
    run(&mut sketched, "sketch.circle.center", json!({"center":[2,2],"radius":1}));
    run(&mut sketched, "sketch.finish", json!({}));
    let area = 4. + std::f64::consts::PI;
    let sketch = |p: Value, depth: f64, op: &'static str| (p, depth, op, true);
    let face = |p: Value, depth: f64, op: &'static str| (p, depth, op, false);
    let cases = [
        sketch(json!({"distance":-3}), 3., "cut"),
        sketch(json!({"distance":3,"direction":"negative"}), 3., "cut"),
        sketch(json!({"distance":"-3 mm"}), 3., "cut"),
        sketch(json!({"distance":-25}), 10., "cut"),
        sketch(json!({"through_all":true,"direction":"negative"}), 10., "cut"),
        sketch(json!({"extent":"through_all","direction":"negative"}), 10., "cut"),
        sketch(json!({"distance":6,"direction":"symmetric"}), 3., "cut"),
        sketch(json!({"distance":-3,"start_offset":-2}), 3., "cut"),
        sketch(json!({"to":[5,5,0]}), 10., "cut"),
        sketch(json!({"to":[5,5,4]}), 6., "cut"),
        sketch(json!({"distance":3}), -3., "join"),
        sketch(json!({"distance":-3,"direction":"negative"}), -3., "join"),
        face(json!({"face":[5,5,10],"distance":-3}), 3., "cut"),
        face(json!({"face":[5,5,10],"distance":3,"direction":"negative"}), 3., "cut"),
        face(json!({"face":[5,5,10],"distance":3}), -3., "join"),
    ];
    let mut wrong = Vec::new();
    for (params, depth, expected, from_sketch) in cases {
        // A face extrude moves the whole 10 x 10 face; a sketch only its two profiles.
        let volume = 1000. - depth * if from_sketch { area } else { 100. };
        for operation in ["auto", expected] {
            let mut t = if from_sketch { sketched.scratch() } else { s.scratch() };
            let mut p = params.clone();
            p["operation"] = json!(operation);
            if from_sketch {
                p["profiles"] = json!("all");
            }
            let auto = crate::auto_operation(&t, &p).unwrap();
            if operation == "auto" && auto != Some(expected) {
                wrong.push(format!("{params}: auto reads {auto:?}, expected {expected}"));
            }
            if let Err(e) = t.execute("solid.extrude", &p) {
                wrong.push(format!("{params} {operation}: {e}"));
                continue;
            }
            let st = t.model.state();
            let names: Vec<_> = st.bodies.iter().map(|b| b.name.to_string()).collect();
            let got = st.body("Stock").and_then(|b| solidcraft_kernel::measure(&b.body).ok()).map(|m| m.volume);
            if names != ["Stock"] || got.is_none_or(|v| (v - volume).abs() > 1e-2) {
                wrong.push(format!("{params} {operation}: bodies {names:?}, Stock volume {got:?}, expected {volume:.3}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// #5679's part: a 10 mm cube `Stock` in component Part, its placement moved to (30, 5, 2) and
/// turned 35 degrees about (1, 2, 0), with the top level active; with `base`, the top level has a
/// body of its own, a 20 x 20 x 5 `Base` at (-40, -40, 0). Returns Part's placement.
fn turned_part(base: bool) -> (Session, solidcraft_doc::Mat) {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Stock"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [30, 5, 2], "axis": [1, 2, 0], "angle": "35 deg"}));
    run(&mut s, "component.capture_position", json!({}));
    if base {
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [-40, -40, 0], "operation": "new", "body_name": "Base"}));
    }
    let placed = s.doc.component_transform(part["component"].as_u64().unwrap());
    (s, placed)
}

/// A sketch on the face at world point `at`, with `draw` given the point's place in the sketch.
fn sketch_on_face(s: &mut Session, at: cad_values::Vec3, draw: impl FnOnce(&mut Session, cad_values::Vec2, cad_values::Plane)) {
    run(s, "sketch.create", json!({"plane": {"face": [at.x, at.y, at.z]}, "project_edges": false}));
    let plane = s
        .doc
        .features
        .iter()
        .rev()
        .find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { plane, .. }, .. } => Some(*plane),
            _ => None,
        })
        .unwrap();
    draw(s, plane.to_local(at), plane);
    run(s, "sketch.finish", json!({}));
}

fn body_volume(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume
}

/// #5679: with the top level active, a circle sketched on the top face of a part in a moved and
/// turned sub-component reads as a Cut going in and a Join going out, and either one, automatic
/// or chosen, changes that part's body in its own component: the hole is where the circle is
/// shown, not where the numbers would be in the part's frame. The top level's own body is left
/// alone, whether it has one or not.
#[test]
fn a_sketch_on_a_turned_sub_components_face_cuts_and_joins_it_from_the_top_level() {
    let hole = std::f64::consts::PI * 4.0 * 3.0;
    for base in [false, true] {
        let (mut s, placed) = turned_part(base);
        let top = solidcraft_doc::apply_point(&placed, cad_values::Vec3::new(5.0, 5.0, 10.0));
        sketch_on_face(&mut s, top, |s, c, _| {
            run(s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 2}));
        });
        for (distance, expected) in [(-3.0, "cut"), (3.0, "join")] {
            assert_eq!(crate::auto_operation(&s, &json!({"distance": distance})).unwrap(), Some(expected), "base {base}, {distance}");
            for operation in ["auto", expected] {
                let mut t = s.scratch();
                run(&mut t, "solid.extrude", json!({"distance": distance, "operation": operation}));
                let case = format!("base {base}, {distance} {operation}");
                let names: Vec<String> = t.model.state().bodies.iter().map(|b| b.name.clone()).collect();
                assert_eq!(names, if base { vec!["Stock", "Base"] } else { vec!["Stock"] }, "{case}");
                let want = if expected == "cut" { 1000.0 - hole } else { 1000.0 + hole };
                assert!((body_volume(&t, "Stock") - want).abs() < 1e-3 * hole, "{case}: {}", body_volume(&t, "Stock"));
                // In the part's own frame: through the middle of its top, not beside it.
                let stock = t.model.state().body("Stock").unwrap().mesh();
                let at = |x: f64, y: f64, z: f64| stock.contains(cad_values::Vec3::new(x, y, z));
                if expected == "cut" {
                    assert!(!at(5.0, 5.0, 8.0) && at(5.0, 5.0, 6.0) && at(1.0, 1.0, 9.0), "{case}");
                } else {
                    assert!(at(5.0, 5.0, 12.0) && !at(1.0, 1.0, 12.0), "{case}");
                }
                if base {
                    assert!((body_volume(&t, "Base") - 2000.0).abs() < 1e-6, "{case}");
                }
            }
        }
    }
}

/// A Cut with no bodies named (the Extrude window's All, `all_bodies_touched`) from a sketch on a
/// part's face cuts every body of that part it meets and nothing else
/// ([T-6296](https://tickets.solidcraft.io/t/6296)). The top level owns R (x 0..10, y 20..30),
/// part A holds A1 (x 0..10) and A2 (x 20..30), part B holds B1 (x 40..50), all 10 mm cubes. A
/// rectangle from (2, 2) to (48, 28) on A1's top face, cut 4 mm down, meets every one of them:
/// 8 x 8 x 4 = 256 mm3 of A1, 10 x 8 x 4 = 320 of A2. R and B1 keep their 1000 mm3, whether part
/// A or the top level is active. From the top level the cut stores the part, not its bodies: A3
/// (x 12..18, 6 x 10 x 10 = 600 mm3), added to part A and moved before the cut, loses
/// 6 x 8 x 4 = 192 too.
#[test]
fn a_cut_at_all_from_a_parts_face_cuts_that_part_and_no_other() {
    for top_level in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner":[0,20,0],"length":10,"width":10,"height":10,"body_name":"R"}));
        let a = run(&mut s, "component.create", json!({"name":"A"}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A1"}));
        run(&mut s, "solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"body_name":"A2"}));
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "component.create", json!({"name":"B"}));
        run(&mut s, "solid.box", json!({"corner":[40,0,0],"length":10,"width":10,"height":10,"body_name":"B1"}));
        run(&mut s, "component.activate", json!({"component": if top_level { json!(0) } else { a["component"].clone() }}));
        sketch_on_face(&mut s, cad_values::Vec3::new(5.0, 5.0, 10.0), |s, _, plane| {
            let p0 = plane.to_local(cad_values::Vec3::new(2.0, 2.0, 10.0));
            let p1 = plane.to_local(cad_values::Vec3::new(48.0, 28.0, 10.0));
            run(s, "sketch.rectangle.two_point", json!({"p0": [p0.x, p0.y], "p1": [p1.x, p1.y]}));
        });
        let cut = run(&mut s, "solid.extrude", json!({"distance": -4, "operation": "cut", "all_bodies_touched": true, "name": "Cut"}));
        let volumes = |s: &Session, case: &str, want: &[(&str, f64)]| {
            for (name, want) in want {
                let got = body_volume(s, name);
                assert!((got - want).abs() < 1e-6, "top level {top_level}, {case}: {name} is {got} mm3, not {want}");
            }
        };
        volumes(&s, "cut", &[("R", 1000.0), ("A1", 744.0), ("A2", 680.0), ("B1", 1000.0)]);
        if !top_level {
            continue;
        }
        let stored = s.doc.feature(cut["feature"].as_u64().unwrap()).unwrap();
        assert_eq!(stored.part_scope(), a["component"].as_u64(), "the part, not today's bodies: {:?}", stored.participants);
        run(&mut s, "component.activate", json!({"component": a["component"]}));
        let added = run(&mut s, "solid.box", json!({"corner":[12,0,0],"length":6,"width":10,"height":10,"body_name":"A3"}));
        let at = s.doc.features.iter().position(|f| f.name == "Cut").unwrap();
        run(&mut s, "timeline.reorder", json!({"feature": added["feature"], "position": at}));
        volumes(&s, "A3 added before the cut", &[("R", 1000.0), ("A1", 744.0), ("A2", 680.0), ("A3", 408.0), ("B1", 1000.0)]);
    }
}

/// A pattern's or mirror's copies of a cut stored as a part scope (T-6296) cut that part's bodies,
/// as the cut does, and no other part's. Part A holds A1 (x 0..10), A2 (x -10..0) and A3
/// (x 40..50); part B holds B1 (x 20..30); all 10 mm cubes. From the top level a 4 x 4 square on
/// A1's top face (x, y 2..6) cut 4 mm down takes 4 x 4 x 4 = 64 mm3 from A1. Patterned 3 times
/// 20 mm along x, the copies land over B1 (x 22..26: B is another part, it keeps 1000) and over
/// A3 (x 42..46: loses 64). Mirrored across YZ, the copy lands over A2 (x -6..-2: loses 64).
#[test]
fn copies_of_a_part_scoped_cut_cut_that_part() {
    let made = || {
        let mut s = Session::default();
        let a = run(&mut s, "component.create", json!({"name":"A"}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A1"}));
        run(&mut s, "solid.box", json!({"corner":[-10,0,0],"length":10,"width":10,"height":10,"body_name":"A2"}));
        run(&mut s, "solid.box", json!({"corner":[40,0,0],"length":10,"width":10,"height":10,"body_name":"A3"}));
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "component.create", json!({"name":"B"}));
        run(&mut s, "solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"body_name":"B1"}));
        run(&mut s, "component.activate", json!({"component":0}));
        sketch_on_face(&mut s, cad_values::Vec3::new(5.0, 5.0, 10.0), |s, _, plane| {
            let p0 = plane.to_local(cad_values::Vec3::new(2.0, 2.0, 10.0));
            let p1 = plane.to_local(cad_values::Vec3::new(6.0, 6.0, 10.0));
            run(s, "sketch.rectangle.two_point", json!({"p0": [p0.x, p0.y], "p1": [p1.x, p1.y]}));
        });
        let cut = run(&mut s, "solid.extrude", json!({"distance": -4, "operation": "cut", "all_bodies_touched": true, "name": "Cut"}));
        assert_eq!(s.doc.feature(cut["feature"].as_u64().unwrap()).unwrap().part_scope(), a["component"].as_u64());
        s
    };
    let volumes = |s: &Session, case: &str, want: &[(&str, f64)]| {
        for (name, want) in want {
            let got = body_volume(s, name);
            assert!((got - want).abs() < 1e-6, "{case}: {name} is {got} mm3, not {want}");
        }
    };
    let mut s = made();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Cut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    volumes(&s, "pattern", &[("A1", 936.0), ("A2", 1000.0), ("A3", 936.0), ("B1", 1000.0)]);
    let mut s = made();
    run(&mut s, "solid.mirror", json!({"features": ["Cut"], "plane": "YZ", "name": "Mirror"}));
    volumes(&s, "mirror", &[("A1", 936.0), ("A2", 936.0), ("A3", 1000.0), ("B1", 1000.0)]);
}

/// #5679: a revolve from the top level, from a profile on the turned part's top face, joins or
/// cuts that part. A 6 x 1 rectangle turned about its long edge, which lies on the face, is a
/// cylinder of radius 1 half above the face and half in the part: a Join adds 3π, a Cut takes it.
#[test]
fn a_revolve_from_a_turned_sub_components_face_joins_and_cuts_it_from_the_top_level() {
    let half = std::f64::consts::PI * 3.0;
    for (operation, want) in [("join", 1000.0 + half), ("cut", 1000.0 - half)] {
        let (mut s, placed) = turned_part(true);
        let top = solidcraft_doc::apply_point(&placed, cad_values::Vec3::new(5.0, 5.0, 10.0));
        let mut axis = json!(null);
        sketch_on_face(&mut s, top, |s, c, plane| {
            run(s, "sketch.rectangle.two_point", json!({"p0": [c.x - 3.0, c.y], "p1": [c.x + 3.0, c.y + 1.0]}));
            axis = json!({"origin": [top.x, top.y, top.z], "dir": [plane.x.x, plane.x.y, plane.x.z]});
        });
        run(&mut s, "solid.revolve", json!({"axis": axis, "operation": operation}));
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["Stock", "Base"], "{operation}");
        assert_eq!(s.model.state().body("Stock").map(|b| b.body.shell_count()), Some(1), "{operation}");
        assert!((body_volume(&s, "Stock") - want).abs() < 1e-3 * half, "{operation}: {}", body_volume(&s, "Stock"));
        assert!((body_volume(&s, "Base") - 2000.0).abs() < 1e-6, "{operation}");
    }
}

/// A fixed face keeps no attachment, so the Cut's scope is the picked face's body (#5679): a
/// quarter cylinder of radius 10 comes out of the turned part and the top level's body stays.
#[test]
fn a_fixed_face_revolve_from_the_top_level_cuts_the_picked_faces_body() {
    let (mut s, placed) = turned_part(true);
    let at = |x: f64, y: f64, z: f64| solidcraft_doc::apply_point(&placed, cad_values::Vec3::new(x, y, z));
    let (top, origin, along) = (at(5.0, 5.0, 10.0), at(0.0, 0.0, 10.0), at(1.0, 0.0, 10.0));
    let dir = along - origin;
    run(
        &mut s,
        "solid.revolve",
        json!({"face": [top.x, top.y, top.z], "fixed": true, "axis": {"origin": [origin.x, origin.y, origin.z], "dir": [dir.x, dir.y, dir.z]},
               "angle": "180 deg", "direction": "symmetric", "operation": "cut"}),
    );
    let quarter = std::f64::consts::PI * 100.0 / 4.0 * 10.0;
    assert!((body_volume(&s, "Stock") - (1000.0 - quarter)).abs() < 1e-3 * quarter, "Stock {}", body_volume(&s, "Stock"));
    assert!((body_volume(&s, "Base") - 2000.0).abs() < 1e-6);
}

/// A revolve's `direction` is `symmetric` or `positive`, in any case, or nothing (#33324). With
/// the parameter check off, any other text or a number is refused by name and adds no feature.
/// `symmetric` splits the angle; `positive`, `null` and no `direction` turn one way.
#[test]
fn a_revolve_refuses_a_direction_it_does_not_know() {
    let mut s = Session { param_check: crate::schema::ParamCheck::Off, ..Default::default() };
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let base = json!({"axis": "y", "angle": "90 deg"});
    for cmd in ["solid.revolve", "surface.revolve"] {
        for (direction, shown) in [(json!("negative"), "`negative`"), (json!(1), "`1`")] {
            let mut p = base.clone();
            p["direction"] = direction;
            let features = s.doc.features.len();
            let refused = s.execute(cmd, &p).unwrap_err().to_string();
            assert!(refused.contains(shown) && refused.contains("symmetric or positive"), "{cmd}: {refused}");
            assert_eq!(s.doc.features.len(), features, "{cmd}");
        }
        for (direction, want) in [
            (Some(json!("symmetric")), true),
            (Some(json!("SYMMETRIC")), true),
            (Some(json!("positive")), false),
            (Some(json!("Positive")), false),
            (Some(Value::Null), false),
            (None, false),
        ] {
            let mut t = s.scratch();
            t.param_check = crate::schema::ParamCheck::Off;
            let mut p = base.clone();
            if let Some(d) = direction {
                p["direction"] = d;
            }
            let made = run(&mut t, cmd, p.clone());
            let symmetric = match &t.doc.feature(made["feature"].as_u64().unwrap()).unwrap().kind {
                solidcraft_doc::FeatureKind::Revolve { symmetric, .. } | solidcraft_doc::FeatureKind::SurfaceRevolve { symmetric, .. } => *symmetric,
                other => panic!("{cmd} {p}: {other:?}"),
            };
            assert_eq!(symmetric, want, "{cmd} {p}");
        }
    }
}

/// #5679 for Loft (and Sweep, through the same join target): with the top level active, a loft
/// from a circle on the turned part's top face to one 5 mm above joins the part, in one piece.
#[test]
fn a_loft_from_a_turned_sub_components_face_joins_it_from_the_top_level() {
    let (mut s, placed) = turned_part(true);
    let top = solidcraft_doc::apply_point(&placed, cad_values::Vec3::new(5.0, 5.0, 10.0));
    let mut centre = cad_values::Vec2::new(0.0, 0.0);
    sketch_on_face(&mut s, top, |s, c, _| {
        run(s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 2}));
        centre = c;
    });
    let low = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let high = run(&mut s, "sketch.create", json!({"plane": {"face": [top.x, top.y, top.z]}, "offset": 5, "project_edges": false}))["sketch"].clone();
    run(&mut s, "sketch.circle.center", json!({"center": [centre.x, centre.y], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": low}, {"sketch": high}], "operation": "join"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Stock", "Base"]);
    assert_eq!(s.model.state().body("Stock").map(|b| b.body.shell_count()), Some(1));
    let added = std::f64::consts::PI * 4.0 * 5.0;
    assert!((body_volume(&s, "Stock") - 1000.0 - added).abs() < 1e-3 * added, "{}", body_volume(&s, "Stock"));
    assert!((body_volume(&s, "Base") - 2000.0).abs() < 1e-6);
}

/// #5679: the part changes in its component, so a second placement of it shows the hole too. A
/// sketch on that second placement's face would draw the hole where the first one is: the cut
/// is refused with the reason, and the design stays as it was.
#[test]
fn a_cut_from_the_top_level_shows_in_every_placement_and_a_later_placement_is_refused() {
    let (mut s, placed) = turned_part(true);
    let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 40, 0]}))["occurrence"].as_u64().unwrap();
    let top = solidcraft_doc::apply_point(&placed, cad_values::Vec3::new(5.0, 5.0, 10.0));
    let mut first = s.scratch();
    sketch_on_face(&mut first, top, |s, c, _| {
        run(s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 2}));
    });
    run(&mut first, "solid.extrude", json!({"distance": -3, "operation": "cut"}));
    let world = first.world_state().unwrap();
    let placements: Vec<f64> =
        world.bodies.iter().filter(|b| b.definition_name() == "Stock").map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
    let want = 1000.0 - std::f64::consts::PI * 4.0 * 3.0;
    assert_eq!(placements.len(), 2, "{placements:?}");
    assert!(placements.iter().all(|v| (v - want).abs() < 1e-2), "{placements:?}");

    let (_, moved) = s.doc.path_placement(&[second]).unwrap();
    let top = solidcraft_doc::apply_point(&moved, cad_values::Vec3::new(5.0, 5.0, 10.0));
    sketch_on_face(&mut s, top, |s, c, _| {
        run(s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 2}));
    });
    let features = s.doc.features.len();
    for operation in ["cut", "join"] {
        let refused = s.execute("solid.extrude", &json!({"distance": -3, "operation": operation})).unwrap_err().to_string();
        assert!(refused.contains("placed more than once") && refused.contains("activate"), "{refused}");
    }
    assert_eq!(s.doc.features.len(), features);
    assert!((body_volume(&s, "Stock") - 1000.0).abs() < 1e-6);
}

/// #5679: with the top level's own body as the target, nothing changes: a cut from a sketch on
/// its face keeps the default scope (no bodies stored), cuts it, and leaves the part alone.
#[test]
fn a_sketch_on_a_top_level_body_beside_a_turned_part_cuts_only_that_body() {
    let (mut s, _) = turned_part(true);
    sketch_on_face(&mut s, cad_values::Vec3::new(-30.0, -30.0, 5.0), |s, c, _| {
        run(s, "sketch.circle.center", json!({"center": [c.x, c.y], "radius": 2}));
    });
    assert_eq!(crate::auto_operation(&s, &json!({"distance": -2})).unwrap(), Some("cut"));
    assert_eq!(crate::auto_operation(&s, &json!({"distance": 2})).unwrap(), Some("join"));
    let made = run(&mut s, "solid.extrude", json!({"distance": -2, "operation": "auto"}));
    let feature = s.doc.feature(made["feature"].as_u64().unwrap()).unwrap();
    assert!(feature.participants.is_empty(), "{:?}", feature.participants);
    let hole = std::f64::consts::PI * 4.0 * 2.0;
    assert!((body_volume(&s, "Base") - (2000.0 - hole)).abs() < 1e-3 * hole, "{}", body_volume(&s, "Base"));
    assert!((body_volume(&s, "Stock") - 1000.0).abs() < 1e-6);
}

/// A box given both `corner` and `center` that are not the same box, and a scale given `factor`
/// beside `factors`: one was used and the other dropped without a word.
#[test]
fn a_box_or_scale_given_two_ways_that_disagree_is_refused() {
    let mut s = Session::default();
    let box_at = |extra: Value| {
        let mut p = json!({"length": 4, "width": 4, "height": 4});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let e = s.execute("solid.box", &box_at(json!({"corner": [20, 20, 20], "center": [0, 0, 0]}))).unwrap_err().to_string();
    assert!(e.contains("corner") && e.contains("center") && e.contains("22"), "{e}");
    assert!(s.doc.features.is_empty());
    // The same box said both ways builds.
    run(&mut s, "solid.box", box_at(json!({"corner": [-2, -2, -2], "center": [0, 0, 0]})));
    let e = s.execute("solid.scale", &json!({"bodies": ["Body1"], "factor": 2, "factors": [1, 1, 3]})).unwrap_err().to_string();
    assert!(e.contains("factor") && e.contains("factors") && e.contains('3'), "{e}");
    let before = s.doc.features.len();
    run(&mut s, "solid.scale", json!({"bodies": ["Body1"], "factor": 1, "factors": [1, 1, 3]}));
    assert_eq!(s.doc.features.len(), before + 1);
    // Agreeing to everyday rounding is the same: a centre given to four decimals places the same
    // box, and a `factor` of 2 beside `factors` [2.0001, 2, 2] is the same scale. 0.1 % off is not.
    run(&mut s, "solid.box", box_at(json!({"corner": [-2, -2, -2], "center": [0.0001, 0, -0.0001]})));
    let e = s.execute("solid.box", &box_at(json!({"corner": [-2, -2, -2], "center": [0.01, 0, 0]}))).unwrap_err().to_string();
    assert!(e.contains("corner") && e.contains("center"), "{e}");
    // The tolerance is the box's size along each axis, not its longest: a centre a whole thin side
    // away from the box at `corner` is a different box however long the box is.
    let long = |center: [f64; 3]| box_at(json!({"length": 100000, "width": 1, "height": 1, "corner": [0, 0, 0], "center": center}));
    let e = s.execute("solid.box", &long([50000.0, 1.5, 0.5])).unwrap_err().to_string();
    assert!(e.contains("corner") && e.contains("center"), "{e}");
    let before = s.doc.features.len();
    run(&mut s, "solid.scale", json!({"bodies": ["Body1"], "factor": 2, "factors": [2.0001, 2, 2]}));
    assert_eq!(s.doc.features.len(), before + 1);
    let e = s.execute("solid.scale", &json!({"bodies": ["Body1"], "factor": 2, "factors": [2.01, 2, 2]})).unwrap_err().to_string();
    assert!(e.contains("factor") && e.contains("factors"), "{e}");
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn auto_emboss_params(mut p: Value, auto: bool) -> Value {
    if auto {
        if let Some(params) = p.get_mut("params").and_then(Value::as_object_mut) {
            params.remove("face");
        } else if let Some(object) = p.as_object_mut() {
            object.remove("face");
        }
    }
    p
}

fn measure(s: &mut Session) -> Value {
    run(s, "inspect.measure", json!({}))
}

fn volume(s: &mut Session) -> f64 {
    measure(s)["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

#[test]
fn separated_profile_cut_preserves_participants_and_removes_only_consumed_bodies() {
    for explicit in [false, true] {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 10), ("C", 30)] {
            run(&mut s, "solid.box", json!({"length":5,"width":5,"height":10,"corner":[x,0,0],"body_name":name}));
        }
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Cutters"}));
        for (a, b) in [([-1, -1], [6, 6]), ([12, 2], [14, 4]), ([32, 2], [34, 4])] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":a,"p1":b}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let before = s.doc.to_json();
        let mut params = json!({"sketch":"Cutters","profiles":"all","distance":10,"operation":"cut"});
        if explicit {
            params["participants"] = json!(["A", "B"]);
        }
        run(&mut s, "solid.extrude", params);
        let check = |session: &Session| {
            let state = session.model.state();
            assert_eq!(state.bodies.len(), 2);
            assert!(state.body("A").is_none());
            for (name, expected) in [("B", 210.), ("C", if explicit { 250. } else { 210. })] {
                let body = &state.body(name).unwrap().body;
                assert!((solidcraft_kernel::measure(body).unwrap().volume - expected).abs() < 1e-6);
                assert!(body.validity().is_empty());
            }
        };
        check(&s);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        check(&s);
    }
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// An L bracket: a 40 x 20 x 5 base and a 5 x 20 x 40 wall at x = 0..5.
fn bracket() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "L"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 20, "height": 40, "corner": [0, 0, 0], "operation": "join"}));
    assert!(rel(volume(&mut s), 4000.0 + 3500.0) < 1e-9);
    // Mid-plane of the bracket (y = 10): sketch x = X, sketch y = Z.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 25], [25, 5]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

#[test]
fn rib_to_the_next_face_fills_the_corner() {
    let mut s = bracket();
    run(&mut s, "solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4}));
    // The triangle (5,5)-(5,25)-(25,5) of area 200, 4 thick.
    assert!(rel(volume(&mut s), 7500.0 + 800.0) < 1e-6, "{}", volume(&mut s));
    assert_eq!(measure(&mut s)["body_count"], 1);
    // The thickness is a parameter.
    let t = s.doc.features.last().and_then(|f| f.param_names.first().cloned()).unwrap_or_default();
    run(&mut s, "parameters.change", json!({"name": t, "expression": "2"}));
    assert!(rel(volume(&mut s), 7500.0 + 400.0) < 1e-6);
}

/// A plate ending at Z=0, with runs along X on the datum Z=10.
fn inclined_rib_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,-5],"length":40,"width":40,"height":5,"body_name":"Base"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":10,"name":"R"}));
    for (id, y) in [("l1", 10), ("l2", 20), ("miss", 35)] {
        run(&mut s, "sketch.line", json!({"points":[[10,y],[30,y]],"ids":[id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

#[test]
fn inclined_rib_and_web_keep_the_datum_and_hit_the_plate_7_5_mm_along_y() {
    for (cmd, ids, dir, flip, count) in
        [("solid.rib", json!(["l1"]), json!([0, 3, -4]), false, 1), ("solid.web", json!(["l1", "l2"]), json!([0, -6e-18, 8e-18]), true, 2)]
    {
        let mut s = inclined_rib_plate();
        run(&mut s, cmd, json!({"sketch":"R","curves":ids,"thickness":"2 mm","direction":"custom","growth":dir,"flip":flip}));
        let check = |s: &mut Session| {
            let st = s.model.state();
            assert_eq!(st.bodies.len(), 1);
            let body = &st.body("Base").unwrap().body;
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            // A 20 × 2 strip translated 12.5 mm. At constant Z the two sides are
            // 2 / 0.8 = 2.5 mm apart, with the same slope all the way to the plate.
            for i in 1..=count {
                let y = f64::from(i) * 10.;
                let on = |y, z| body.face_within(Vec3::new(20., y, z), 1e-6).unwrap().is_some();
                assert!(on(y, 10.));
                for z in [1., 5., 8.] {
                    let mid = y + 7.5 - 0.75 * z;
                    assert!(on(mid - 1.25, z) && on(mid + 1.25, z), "{cmd} at Z={z}");
                }
                assert_eq!(body.classify_point(Vec3::new(20., y + 7.5, 0.)).unwrap(), solidcraft_kernel::PointClass::Inside);
            }
            assert!(rel(volume(s), 8000. + 20. * 2. * 12.5 * f64::from(count)) < 1e-6);
        };
        check(&mut s);
        check(&mut Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
        run(&mut s, "edit.undo", json!({}));
        assert!(rel(volume(&mut s), 8000.) < 1e-6);
    }
}

/// Walls growing along (0, 3, -4) meet the plate at `a` = atan(4/3) on one side and 180 - `a` on the
/// other. A round of radius r between faces at an angle `a` adds r²·(cot(a / 2) - (180 - a) / 2) to
/// the section: the cotangents are 2 and 1/2 and the two arcs make a half turn, so each 20 mm wall
/// gains 20·r²·(5/2 - pi/2), to the next face and with a depth that runs into the plate. Rounded
/// after a draft (whose own volume differs), the wall has the same two rounds more.
#[test]
fn inclined_rib_and_web_round_both_roots_of_each_wall() {
    for (cmd, ids, walls) in [("solid.rib", json!(["l1"]), 1.0), ("solid.web", json!(["l1", "l2"]), 2.0)] {
        for depth in [None, Some(14)] {
            let mut volumes = Vec::new();
            for radius in [0.0, 1.0, 1.5] {
                let mut s = inclined_rib_plate();
                let mut p = json!({"sketch":"R","curves":ids,"thickness":2,"direction":"custom","growth":[0,3,-4],"fillet":radius});
                if let Some(depth) = depth {
                    p["depth"] = json!(depth);
                }
                run(&mut s, cmd, p.clone());
                assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{cmd} {depth:?} {radius}: {:?}", s.model.results);
                let state = s.model.state();
                assert_eq!(state.bodies.len(), 1, "{cmd} {depth:?} {radius}");
                assert!(state.bodies[0].body.validity().is_empty(), "{cmd} {depth:?} {radius}: {:?}", state.bodies[0].body.validity());
                drop(state);
                volumes.push(volume(&mut s));
                if radius == 1.0 {
                    let faces = |s: &Session| s.model.state().bodies[0].body.face_count();
                    let round = faces(&s);
                    let mut drafted = inclined_rib_plate();
                    p["draft"] = json!("2 deg");
                    run(&mut drafted, cmd, p.clone());
                    p["fillet"] = json!(0);
                    let mut sharp = inclined_rib_plate();
                    run(&mut sharp, cmd, p);
                    let more = (walls * 2.0) as usize;
                    assert_eq!((faces(&drafted), faces(&drafted)), (faces(&sharp) + more, round), "{cmd} {depth:?}, drafted");
                }
            }
            for (radius, made) in [(1.0, volumes[1]), (1.5, volumes[2])] {
                let want = walls * 20.0 * radius * radius * (2.5 - std::f64::consts::FRAC_PI_2);
                assert!((made - volumes[0] - want).abs() < 1e-3, "{cmd} {depth:?} {radius}: {} for {want}", made - volumes[0]);
            }
        }
    }
}

/// A second body lies behind the plate. In the wall's section let `s` be the travel along
/// (0, 3, -4)/5 and `n` the distance across the wall along (0, 4, 3)/5, both from the run at Z = 10:
/// Z = 10 - 0.8 s + 0.6 n. The wall is 2 mm thick at the run and both sides tilt about it against
/// the growth, so |n| <= 1 + s t with t = tan(draft). The plate's top, Z = 0, is s = 12.5 + 0.75 n.
/// It meets the side n = 1 + s t at p = 13.25 / (1 - 0.75 t) and the side n = -(1 + s t) at
/// q = 11.75 / (1 + 0.75 t). The section (0, -1), (q, -1 - q t), (p, 1 + p t), (0, 1) has the area
/// p + q + p q t (25 without a draft, as above), and the wall is 20 mm long with square ends.
#[test]
fn inclined_rib_and_web_draft_ends_on_the_first_of_two_supports() {
    let mut refused = Vec::new();
    for (cmd, ids, count) in [("solid.rib", json!(["l1"]), 1), ("solid.web", json!(["l1", "l2"]), 2)] {
        for (draft, t) in [("2 deg", 2.0_f64.to_radians().det_tan()), ("-2 deg", -2.0_f64.to_radians().det_tan())] {
            let mut s = inclined_rib_plate();
            run(&mut s, "solid.box", json!({"corner":[0,0,-20],"length":40,"width":60,"height":10,"operation":"new","body_name":"Behind"}));
            let p = json!({"sketch":"R","curves":ids,"thickness":2,"direction":"custom","growth":[0,3,-4],"draft":draft});
            if let Err(e) = s.execute(cmd, &p) {
                refused.push(format!("{cmd} {draft}: {e}"));
                continue;
            }
            let (long, short) = (13.25 / (1. - 0.75 * t), 11.75 / (1. + 0.75 * t));
            let wall = 20. * (long + short + long * short * t);
            let st = s.model.state();
            assert_eq!(st.bodies.len(), 2, "{cmd} {draft}");
            for (name, expected) in [("Base", 8000. + f64::from(count) * wall), ("Behind", 24000.)] {
                let body = &st.body(name).unwrap().body;
                assert!(body.validity().is_empty(), "{cmd} {draft} {name}: {:?}", body.validity());
                assert_eq!(body.lumps().unwrap().len(), 1, "{cmd} {draft} {name}");
                let actual = solidcraft_kernel::measure(body).unwrap().volume;
                assert!(rel(actual, expected) < 1e-7, "{cmd} {draft} {name}: {actual} vs {expected}");
            }
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

#[test]
fn inclined_rib_follows_an_edited_axis_and_a_saved_edge() {
    use solidcraft_doc::{FeatureKind, ObjectRef, RibGrowth, construct::GeoRef};
    let mut s = inclined_rib_plate();
    let axis = |dy| json!({"name":"Lean","a":{"point":[0,0,10]},"b":{"point":[0,dy,6]}});
    run(&mut s, "construct.axis.two_points", axis(3));
    let p = json!({"sketch":"R","curves":["l1"],"thickness":2,"direction":"custom","growth":{"axis":"Lean"}});
    run(&mut s, "solid.rib", p.clone());
    assert!(rel(volume(&mut s), 8500.) < 1e-6);
    run(&mut s, "timeline.rename", json!({"feature":"Lean","name":"Slope"}));
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut s, "timeline.redefine", json!({"feature":"Slope","command":"construct.axis.two_points","params":axis(0)}));
    assert!(rel(volume(&mut s), 8400.) < 1e-6);

    let mut s = inclined_rib_plate();
    let mut edge = p;
    edge["growth"] = json!({"edge":[0,0,-2.5]});
    edge["flip"] = json!(true);
    run(&mut s, "solid.web", edge);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(matches!(
        &reopened.doc.features.last().unwrap().kind,
        FeatureKind::Rib { growth: Some(RibGrowth::Reference { line: ObjectRef(GeoRef::Edge { name: Some(_), .. }) }), .. }
    ));
    assert!(rel(volume(&mut reopened), 8400.) < 1e-6);
    // The old point still lies on an edge. A lost name must not rebind there.
    let mut broken = reopened.doc.as_ref().clone();
    let id = broken.features.last().unwrap().id;
    let FeatureKind::Rib { growth: Some(RibGrowth::Reference { line: ObjectRef(GeoRef::Edge { name, .. }) }), .. } =
        &mut broken.feature_mut(id).unwrap().kind
    else {
        panic!("saved edge")
    };
    *name = Some("missing edge".into());
    let lost = Session::new(broken);
    let result = lost.model.results.iter().find(|r| r.id == id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect the rib direction")), "{:?}", result.error);
    let base = solidcraft_kernel::measure(&lost.model.state().body("Base").unwrap().body).unwrap().volume;
    assert!(rel(base, 8000.) < 1e-6);
}

#[test]
fn inclined_rib_rebuilds_an_older_model_instead_of_freezing_its_fallback() {
    let mut s = inclined_rib_plate();
    run(&mut s, "solid.rib", json!({"name":"Wall","sketch":"R","curves":["l1"],"thickness":2,"direction":"custom","growth":[0,3,-4]}));
    let live = s.model.saved(&s.doc).unwrap();
    assert_eq!(live.records["rib_growth_records"], 1);
    let mut older = inclined_rib_plate();
    run(&mut older, "solid.rib", json!({"name":"Wall","sketch":"R","curves":["l1"],"thickness":2,"direction":"normal"}));
    let fallback = older.model.saved(&older.doc).unwrap();
    assert!(fallback.supports_wall_directions(&older.doc));
    assert!(!fallback.supports_wall_directions(&s.doc));
    assert!(solidcraft_doc::Model::adopt(&s.doc, &fallback).is_err());
    let before = s.doc.to_json();
    let warnings = crate::cmd::open_saved_model::keep_saved_model(&mut s, &fallback);
    assert!(!warnings.is_empty());
    assert_eq!(s.doc.to_json(), before);
    assert!(rel(volume(&mut s), 8500.) < 1e-6);
    let name = s.doc.features.last().unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":name,"expression":"4 mm"}));
    assert!(rel(volume(&mut s), 9000.) < 1e-6);
}

#[test]
fn inclined_rib_reach_ignores_distant_nonparticipants() {
    let mut s = inclined_rib_plate();
    // Through All with its 2% margin would exceed the 10,000,000 mm limit
    // if the unrelated body were included in the travel.
    run(&mut s, "solid.box", json!({"corner":[0,0,-9900000],"length":5,"width":5,"height":5,"body_name":"Far"}));
    run(&mut s, "solid.rib", json!({"sketch":"R","curves":["l1"],"thickness":2,"direction":"custom","growth":[0,0,-1],"participants":["Base"]}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2);
    for (name, expected) in [("Base", 8400.), ("Far", 125.)] {
        let body = &st.body(name).unwrap().body;
        assert!(body.validity().is_empty());
        assert!(rel(solidcraft_kernel::measure(body).unwrap().volume, expected) < 1e-6);
    }
}

#[test]
fn inclined_rib_web_with_fixed_depth_can_leave_a_wall_apart() {
    let mut s = inclined_rib_plate();
    let mut p = json!({"sketch":"R","curves":["l1","miss"],"thickness":2,"direction":"custom","growth":[0,3,-4]});
    assert!(s.execute("solid.web", &p).is_err_and(|e| e.to_string().contains("miss")));
    p["depth"] = json!(14);
    let reply = run(&mut s, "solid.web", p);
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.body("Base").unwrap().body.lumps().unwrap().len(), 2);
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("2 separate pieces")), "{reply}");
    // One wall reaches the plate after 12.5 mm. The other travels all 14 mm in air.
    assert!(rel(volume(&mut s), 8000. + 20. * 2. * (12.5 + 14.)) < 1e-6);
}

#[test]
fn inclined_rib_copies_keep_an_edge_consumed_by_the_seed_join() {
    let mut s = inclined_rib_plate();
    // The short post is wholly inside the finished wall. Its vertical
    // edge can only be resolved before the wall joins the plate.
    run(&mut s, "solid.box", json!({"corner":[12,9.5,0],"length":2,"width":1,"height":6,"operation":"join","targets":["Base"]}));
    run(
        &mut s,
        "solid.rib",
        json!({"name":"Wall","sketch":"R","curves":["l1"],"thickness":2,"depth":11,"direction":"custom","growth":{"edge":[12,9.5,3]},"flip":true}),
    );
    assert!(s.model.state().body("Base").unwrap().body.face_within(Vec3::new(12., 9.5, 3.), 1e-6).unwrap().is_none());
    for (command, p) in [
        ("solid.mirror", json!({"features":["Wall"],"plane":{"origin":[0,20,0],"normal":[0,1,0]}})),
        ("solid.pattern.rectangular", json!({"features":["Wall"],"dir1":[0,1,0],"count1":2,"reference1":{"face":[20,40,-2.5]},"offset1":10})),
    ] {
        let mut copy = s.scratch();
        run(&mut copy, command, p);
        assert_eq!(copy.model.state().bodies.len(), 1);
        assert!(rel(volume(&mut copy), 8800.) < 1e-6);
    }
}

#[test]
fn inclined_rib_pattern_reference_uses_the_wall_above_the_plate() {
    let mut s = inclined_rib_plate();
    run(&mut s, "solid.rib", json!({"name":"Wall","sketch":"R","curves":["l1"],"thickness":2,"direction":"custom","growth":[0,3,-4]}));
    run(&mut s, "solid.pattern.rectangular", json!({"features":["Wall"],"dir1":[0,1,0],"count1":2,"reference1":{"face":[20,40,-2.5]},"offset1":10}));
    // At the datum the low Y corner is 10 - 0.8. At Z=0 the high Y
    // corner is 17.5 + 1.25. Position that box's centre at Y=40-10.
    // Rebuilding against the joined material instead would include the
    // plate's 5 mm of thickness and shift the copy along Y.
    let shift = 30. - (9.2 + 18.75) / 2.;
    let st = s.model.state();
    let body = &st.body("Base").unwrap().body;
    assert!(body.face_within(Vec3::new(20., 10. + shift, 10.), 1e-6).unwrap().is_some());
    assert_eq!(body.classify_point(Vec3::new(20., 17.5 + shift, 0.)).unwrap(), solidcraft_kernel::PointClass::Inside);
}

#[test]
fn inclined_rib_mirror_reflects_the_growth_vector_and_keeps_it_unitless() {
    let mut s = inclined_rib_plate();
    run(&mut s, "document.units", json!({"units":"cm"}));
    run(&mut s, "solid.rib", json!({"name":"Lean","sketch":"R","curves":["l1"],"thickness":"0.2 cm","direction":"custom","growth":[0,3,-4]}));
    run(&mut s, "solid.mirror", json!({"features":["Lean"],"plane":{"origin":[0,20,0],"normal":[0,1,0]}}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let b = &st.body("Base").unwrap().body;
    for y in [17.5, 22.5] {
        assert_eq!(b.classify_point(Vec3::new(20., y, 0.)).unwrap(), solidcraft_kernel::PointClass::Inside);
    }
    assert!(rel(volume(&mut s), 9000.) < 1e-6);
}

#[test]
fn inclined_rib_checks_every_wall_and_never_substitutes_a_missing_direction() {
    let mut s = inclined_rib_plate();
    let before = s.doc.features.len();
    for (ids, growth) in [
        (json!(["l1", "miss"]), json!([0, 3, -4])),
        (json!(["l1"]), json!([0, 3, 4])),
        (json!(["l1"]), json!([1, 0, 0])),
        (json!(["l1"]), json!([0, 0, 0])),
        (json!(["l1"]), json!([0, 3])),
        (json!(["l1"]), json!([0, 3, "4 mm"])),
        (json!(["l1"]), json!({"axis":"Gone"})),
        (json!(["l1"]), json!({"type":"edge","at":[0,0,-2.5],"name":"gone"})),
        (json!(["l1"]), Value::Null),
    ] {
        let p = json!({"sketch":"R","curves":ids,"thickness":2,"direction":"custom","growth":growth});
        assert!(s.execute("solid.web", &p).is_err(), "{p}");
        assert_eq!(s.doc.features.len(), before);
    }
    // Retain a component along the run, including at the first face.
    run(&mut s, "solid.rib", json!({"sketch":"R","curves":["l1"],"thickness":2,"direction":"custom","growth":[2,0,-4]}));
    let st = s.model.state();
    let b = &st.body("Base").unwrap().body;
    assert!(b.face_within(Vec3::new(12.5, 10., 5.), 1e-6).unwrap().is_some());
    assert!(b.face_within(Vec3::new(32.5, 10., 5.), 1e-6).unwrap().is_some());

    // A circular edge can supply a revolve axis, but is not a straight growth line.
    let mut s = inclined_rib_plate();
    run(&mut s, "solid.cylinder", json!({"radius":5,"height":3,"base":[60,0,0]}));
    let p = json!({"sketch":"R","curves":["l1"],"thickness":2,"direction":"custom","growth":{"edge":[60,5,3]},"flip":true});
    assert!(s.execute("solid.rib", &p).is_err());
}

/// A straight wall 20 long, from z = 15 down to a plate at z = 5. Each side inclines
/// independently, with 2 mm at the sketch and 2 + 20 tan(a) at the root for a +Z pull.
/// The ends stay square. A crossing web's overlap is the integral of the squared width.
#[test]
fn rib_draft_keeps_the_sketch_thickness_and_follows_the_pull() {
    let slope = 2.0_f64.to_radians().det_tan();
    for (command, normal, pull, sign) in [
        ("solid.rib", false, Value::Null, 1.0),
        ("solid.rib", true, json!([0, 0, -1]), -1.0),
        ("solid.web", false, json!("Z"), 1.0),
        ("solid.web", true, Value::Null, 1.0),
    ] {
        let grid = normal && command == "solid.web";
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0]}));
        let plane = if normal {
            json!({"origin": [0, 20, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]})
        } else {
            json!({"origin": [0, 20, 15], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]})
        };
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [30, 0]], "ids": ["l1"]}));
        if grid {
            run(&mut s, "sketch.line", json!({"points": [[20, -10], [20, 10]], "ids": ["l2"]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "draft": "2 deg"});
        if normal {
            params["direction"] = json!("normal");
        }
        if grid {
            params["curves"] = json!(["l1", "l2"]);
        }
        if !pull.is_null() {
            params["pull"] = pull;
        }
        run(&mut s, command, params.clone());
        let mut saved = s.model.saved(&s.doc).unwrap();
        assert!(saved.supports_rib_draft(&s.doc));
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let manifest: Value = serde_json::from_reader(archive.by_name("cache/model.json").unwrap()).unwrap();
        assert_eq!(manifest["format"], "solidcraft-model-cache/12+rib-draft");
        saved.records.as_object_mut().unwrap().remove("rib_draft_records");
        assert!(!saved.supports_rib_draft(&s.doc));
        assert!(solidcraft_doc::Model::adopt_from_another_build(&s.doc, &saved).is_err());
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        let body = &bodies[0].body;
        assert!(body.validity().is_empty());
        // Check both sides at two heights, away from the join and the crossing wall.
        for h in [1.0, 9.0] {
            for side in [-1.0, 1.0] {
                let at = Vec3::new(15.0, 20.0 + side * (1.0 + sign * h * slope), 15.0 - h);
                assert!(body.face_within(at, 1e-6).unwrap().is_some(), "{command} {params} {at:?}");
            }
        }
        let wall = 20.0 * 10.0 * (2.0 + sign * 10.0 * slope);
        // Integral, 0 to 10, of (2 + 2 h tan(a))².
        let overlap = 40.0 + 400.0 * slope + 4000.0 * slope * slope / 3.0;
        let expected = 8000.0 + if grid { 2.0 * wall - overlap } else { wall };
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for actual in [volume(&mut s), volume(&mut reopened)] {
            assert!(rel(actual, expected) < 1e-7, "{command} {params}: {actual} vs {expected}");
        }
        let angle = reopened.doc.features.last().unwrap().param_names.last().unwrap().clone();
        run(&mut reopened, "parameters.change", json!({"name": angle, "expression": "0 deg"}));
        assert!(rel(volume(&mut reopened), if grid { 8760.0 } else { 8400.0 }) < 1e-7);
    }
}

#[test]
fn rib_draft_tapers_both_sides_of_sampled_normal_curves() {
    for (command, curve) in [
        ("sketch.arc.three_point", json!({"start": [5, 8], "through": [20, 12], "end": [35, 8], "id": "s1"})),
        ("sketch.spline.fit_point", json!({"points": [[5, 8], [12, 12], [20, 7], [28, 11], [35, 9]], "ids": ["s1"]})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15, "name": "Over"}));
        run(&mut s, command, curve);
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"sketch": "Over", "curves": ["s1"], "thickness": 2, "direction": "normal", "whole_curves": false});
        let mut parallel = s.scratch();
        run(&mut parallel, "solid.rib", params.clone());
        params["draft"] = json!("2 deg");
        run(&mut s, "solid.rib", params);
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        assert!(bodies[0].body.validity().is_empty());
        // The chord mitres widen both sides uniformly with depth. Over 5 mm of wall
        // the average width increases from 2 to 2 + 5 tan(2°), with square ends.
        let expected = 8000. + (volume(&mut parallel) - 8000.) * (1. + 2.5 * 2.0_f64.to_radians().det_tan());
        assert!(rel(volume(&mut s), expected) < 1e-7, "{command}");
    }
}

/// Between a plate topped at z = 5 and one starting at z = 25: a wall 20 long and 2 thick, drawn at
/// height `z`, with a 2° draft. `normal`: drawn from above and grown along the sketch's normal,
/// else drawn from the front and grown in the sketch plane.
fn wall_between_plates(command: &str, normal: bool, z: f64, more: &Value) -> Session {
    let mut s = Session::default();
    for (name, bottom) in [("Low", 0), ("High", 25)] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 200, "width": 200, "height": 5, "corner": [-100, -100, bottom], "operation": "new", "body_name": name}),
        );
    }
    let up = if normal { json!([0, 1, 0]) } else { json!([0, 0, 1]) };
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, z], "x_dir": [1, 0, 0], "y_dir": up}, "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut params = json!({"sketch": "W", "curves": ["l1"], "thickness": 2, "draft": "2 deg", "name": "Wall"});
    if normal {
        params["direction"] = json!("normal");
    }
    for (key, value) in more.as_object().unwrap() {
        params[key.as_str()] = value.clone();
    }
    run(&mut s, command, params);
    s
}

/// The volume of such a wall between the plates: `with` its height from the sketch along the pull
/// and `against` its height the other way. Its width is 2 at the sketch, 2 tan(2°) less for each
/// mm along the pull and as much more against it.
fn drafted_wall(with: f64, against: f64) -> f64 {
    20.0 * (2.0 * (with + against) + 2.0_f64.to_radians().det_tan() * (against * against - with * with))
}

/// Every copy of a drafted wall narrows the way the wall does: mirrored (which turns the sketch's
/// normal over), patterned, turned half round, or nearer to the other plate. With both sides, one
/// side and a pull direction, along the normal and in the sketch plane.
#[test]
fn a_copied_ribs_draft_narrows_the_way_the_rib_does() {
    const PLATES: f64 = 2.0 * 200.0 * 200.0 * 5.0;
    let step = 1616.0_f64.sqrt();
    // Each copy with the height of its sketch, and whether it turned the wall upside down.
    let copies = |z: f64| {
        [
            ("solid.mirror", json!({"plane": "YZ"}), z, false),
            ("solid.mirror", json!({"plane": "XZ"}), z, false),
            ("solid.pattern.rectangular", json!({"dir1": [1, 0, 0], "count1": 2, "spacing1": 30}), z, false),
            ("solid.pattern.circular", json!({"axis": "Z", "count": 2}), z, false),
            // 4 mm higher, 40 mm along: nearer to the high plate than to the low one.
            ("solid.pattern.rectangular", json!({"dir1": [40, 0, 4], "count1": 2, "spacing1": step}), z + 4.0, false),
            // Half round about a line halfway between the plates.
            ("solid.pattern.circular", json!({"axis": {"origin": [0, 0, 15], "dir": [1, 0, 0]}, "count": 2}), 30.0 - z, true),
        ]
    };
    let mut wrong = Vec::new();
    let mut checked = 0;
    for command in ["solid.rib", "solid.web"] {
        for normal in [false, true] {
            // The wall's options, and whether it narrows upwards.
            for (more, up) in [
                (json!({"symmetric": true}), true),
                (json!({"symmetric": true, "flip": true}), true),
                (json!({"symmetric": true, "pull": [0, 0, 1]}), true),
                (json!({"symmetric": true, "pull": [0, 0, -1]}), false),
                (json!({"symmetric": true, "depth": 15}), true),
            ] {
                let z = 13.0;
                let heights = |z: f64, up: bool| if up { (25.0 - z, z - 5.0) } else { (z - 5.0, 25.0 - z) };
                let wall = |z: f64, up: bool| {
                    let (with, against) = heights(z, up);
                    drafted_wall(with, against)
                };
                let mut first = wall_between_plates(command, normal, z, &more);
                if more.get("depth").is_some() {
                    // A depth runs the wall on past the low plate: what is below it is the wall's too.
                    let (mut other, mut mirrored) = (first.scratch(), first.scratch());
                    let one = volume(&mut other) - PLATES;
                    run(&mut mirrored, "solid.mirror", json!({"plane": "YZ", "features": ["Wall"]}));
                    let two = volume(&mut mirrored) - PLATES;
                    if rel(two, 2.0 * one) > 1e-7 {
                        wrong.push(format!("{command} normal {normal} {more} mirrored: {two} for two walls of {one}"));
                    }
                    checked += 1;
                    continue;
                }
                let alone = PLATES + wall(z, up);
                assert!(rel(volume(&mut first), alone) < 1e-7, "{command} normal {normal} {more}: {} vs {alone}", volume(&mut first));
                for (copy, mut params, at, turned) in copies(z) {
                    let mut s = first.scratch();
                    params["features"] = json!(["Wall"]);
                    run(&mut s, copy, params.clone());
                    let expected = alone + wall(at, up != turned);
                    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                    for actual in [volume(&mut s), volume(&mut reopened)] {
                        if (actual - expected).abs() > 1e-3 {
                            wrong.push(format!("{command} normal {normal} {more} {copy} {params}: {} vs {}", actual - alone, expected - alone));
                        }
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked}:\n{}", wrong.len(), wrong.join("\n"));
}

/// The same for walls kept as separate bodies, one or two of them: each copy narrows the way the
/// rib's own walls do, though they are fitted and united into one body.
#[test]
fn a_copied_separate_ribs_draft_narrows_the_way_the_rib_does() {
    const PLATES: f64 = 2.0 * 200.0 * 200.0 * 5.0;
    let (z, step) = (13.0, 1616.0_f64.sqrt());
    let wall = |z: f64, up: bool| if up { drafted_wall(25.0 - z, z - 5.0) } else { drafted_wall(z - 5.0, 25.0 - z) };
    for (command, normal, lines) in [("solid.rib", false, 1), ("solid.rib", true, 1), ("solid.web", false, 1), ("solid.web", false, 2)] {
        let mut first = wall_between_plates(command, normal, z, &json!({"symmetric": true, "operation": "new"}));
        if lines == 2 {
            run(&mut first, "edit.undo", json!({}));
            run(&mut first, "sketch.create", json!({"plane": {"origin": [0, 20, z], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Two"}));
            run(&mut first, "sketch.line", json!({"points": [[20, 0], [40, 0]], "ids": ["l1"]}));
            run(&mut first, "sketch.line", json!({"points": [[-50, 0], [-30, 0]], "ids": ["l2"]}));
            run(&mut first, "sketch.finish", json!({}));
            let two = json!({"sketch": "Two", "curves": ["l1", "l2"], "thickness": 2, "draft": "2 deg", "symmetric": true, "operation": "new", "name": "Wall"});
            run(&mut first, command, two);
        }
        let alone = PLATES + f64::from(lines) * wall(z, true);
        assert!(rel(volume(&mut first), alone) < 1e-7, "{command} normal {normal} {lines}: {} vs {alone}", volume(&mut first));
        for (copy, mut params, at, turned) in [
            ("solid.mirror", json!({"plane": "XZ"}), z, false),
            // 4 mm higher: nearer to the high plate than to the low one.
            ("solid.pattern.rectangular", json!({"dir1": [0, 40, 4], "count1": 2, "spacing1": step}), z + 4.0, false),
            // Half round about a line halfway between the plates.
            ("solid.pattern.circular", json!({"axis": {"origin": [0, 0, 15], "dir": [1, 0, 0]}, "count": 2}), 30.0 - z, true),
        ] {
            let mut s = first.scratch();
            params["features"] = json!(["Wall"]);
            run(&mut s, copy, params);
            let expected = alone + f64::from(lines) * wall(at, !turned);
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            for actual in [volume(&mut s), volume(&mut reopened)] {
                assert!((actual - expected).abs() < 1e-3, "{command} normal {normal} {lines} {copy}: {} vs {}", actual - alone, expected - alone);
            }
        }
    }
}

/// A drafted wall on one side of its sketch narrows against its growth, or along its pull
/// direction, in every copy of it; and copies of the whole body or component keep its shape.
#[test]
fn copies_of_a_one_sided_drafted_rib_and_of_its_body_keep_its_taper() {
    for normal in [false, true] {
        for (more, up) in [(json!({}), true), (json!({"pull": [0, 0, 1]}), true), (json!({"pull": [0, 0, -1]}), false)] {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Part"}));
            run(&mut s, "solid.box", json!({"length": 200, "width": 200, "height": 5, "corner": [-100, -100, 0], "body_name": "Low"}));
            let y = if normal { json!([0, 1, 0]) } else { json!([0, 0, 1]) };
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 15], "x_dir": [1, 0, 0], "y_dir": y}, "name": "W"}));
            run(&mut s, "sketch.line", json!({"points": [[20, 0], [40, 0]], "ids": ["l1"]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = json!({"sketch": "W", "curves": ["l1"], "thickness": 2, "draft": "2 deg", "name": "Wall"});
            if normal {
                params["direction"] = json!("normal");
            }
            if let Some(pull) = more.get("pull") {
                params["pull"] = pull.clone();
            }
            run(&mut s, "solid.rib", params);
            let wall = if up { drafted_wall(0.0, 10.0) } else { drafted_wall(10.0, 0.0) };
            let plate = 200.0 * 200.0 * 5.0;
            assert!(rel(volume(&mut s), plate + wall) < 1e-9, "normal {normal} {more}: {}", volume(&mut s));
            for (copy, mut params) in [
                ("solid.mirror", json!({"plane": "YZ"})),
                ("solid.mirror", json!({"plane": "XZ"})),
                ("solid.pattern.rectangular", json!({"dir1": [1, 0, 0], "count1": 2, "spacing1": 30})),
                ("solid.pattern.circular", json!({"axis": "Z", "count": 2})),
            ] {
                let mut s = s.scratch();
                params["features"] = json!(["Wall"]);
                run(&mut s, copy, params);
                assert!((volume(&mut s) - plate - 2.0 * wall).abs() < 1e-3, "normal {normal} {more} {copy}: {}", volume(&mut s) - plate);
            }
            for (copy, params) in [
                ("solid.mirror", json!({"bodies": ["Low"], "plane": {"origin": [0, 0, 50], "normal": [0, 0, 1]}, "combine": false})),
                ("solid.move", json!({"bodies": ["Low"], "axis": [1, 0, 0], "origin": [0, 0, 50], "angle": "180 deg", "copy": true})),
                ("component.mirror", json!({"components": ["Part"], "plane": {"origin": [0, 0, 50], "normal": [0, 0, 1]}, "as": "opposite_hand"})),
            ] {
                let mut s = s.scratch();
                run(&mut s, copy, params);
                assert!(rel(volume(&mut s), 2.0 * (plate + wall)) < 1e-9, "normal {normal} {more} {copy}: {}", volume(&mut s));
            }
        }
    }
}

/// `rib-draft-copies-0.70.0.sc` was saved by SolidCraft 0.70.0, whose copies of a drafted wall on
/// both sides of its sketch could taper the other way (#37203): between plates at z 5 and 25, a
/// Normal wall drawn at z = 13 and mirrored over YZ, and one in the sketch's plane drawn at z = 12
/// and patterned by (40, 0, 4), nearer to the upper plate. It opens as saved, says that it came out
/// differently, and Undo shows both copies tapering as their walls do.
#[test]
fn copies_of_a_drafted_rib_saved_by_0_70_0_open_as_saved_and_say_they_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-draft-copies-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    // The two plates and the two walls themselves, which 0.70.0 built right.
    let right = 2.0 * 200.0 * 200.0 * 5.0 + drafted_wall(12.0, 8.0) + drafted_wall(13.0, 7.0);
    let saved = right + drafted_wall(8.0, 12.0) + drafted_wall(11.0, 9.0);
    let rebuilt = right + drafted_wall(12.0, 8.0) + drafted_wall(9.0, 11.0);
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!((volume(&mut s) - saved).abs() < 1e-3, "{} for {saved}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((volume(&mut s) - saved).abs() < 1e-3, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - rebuilt).abs() < 1e-3, "{} for {rebuilt}", volume(&mut s));
}

/// A text drawn twice a tenth of a micron apart is a body per letter. The `d` was left out without
/// a word, with the crumbs between its two drawings beside it. Drawn once, it takes 119.307 mm³ at
/// 1 mm high.
/// So was the `Z`, and of the `q` only the plug of its hole was built. Of the texts turned 30
/// degrees, the `F` and the `4` went from one drawing over to the other at a corner, the `l` had
/// two crumbs beside it, and the straight `k` is in one group of curves with another letter.
#[test]
fn a_text_drawn_twice_keeps_every_letter() {
    let bodies = |text: &str, height: f64, angle: f64, places: &[[f64; 2]]| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
        for at in places {
            run(&mut s, "sketch.text", json!({"text": text, "at": at, "height": height, "angle": angle}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 1, "operation": "new", "name": "F", "profiles": "all"}));
        let measured = run(&mut s, "inspect.measure", json!({}));
        let mut volumes: Vec<f64> = measured["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
        volumes.sort_by(f64::total_cmp);
        volumes
    };
    for (text, height, angle, at, letters) in [
        ("Owsd", 20.0, 0.0, [0.0001, -4.7152524090479035e-05], 4),
        ("KDh", 20.0, 0.0, [0.0001, -9.9171266631736e-05], 3),
        ("q", 20.0, 0.0, [0.0001, 0.0], 1),
        ("Z3f", 20.0, 0.0, [0.0001, 0.0], 3),
        ("FdoL", 20.0, 30.0, [0.0001, 0.0], 4),
        ("EJbAo", 20.0, 30.0, [4.16775800049172e-05, -9.090093137550202e-05], 5),
        ("8el", 60.0, 30.0, [3.5466021609630242e-06, 9.993708827613428e-05], 3),
        ("d46", 5.0, 30.0, [9.245876305269556e-05, 3.8096943903225345e-05], 3),
        ("kJeu", 60.0, 30.0, [-1.5931465844351186e-05, -9.872278559709644e-05], 4),
    ] {
        let (once, twice) = (bodies(text, height, angle, &[[0.0, 0.0]]), bodies(text, height, angle, &[[0.0, 0.0], at]));
        assert_eq!((once.len(), twice.len()), (letters, letters), "{text}: {twice:?} for {once:?}");
        for (a, b) in twice.iter().zip(&once) {
            // A tenth of a micron along an outline of 10 times the height or less.
            assert!((a - b).abs() < 0.0001 * 10.0 * height, "{text}: {twice:?} for {once:?}");
        }
        assert!(text != "Owsd" || twice.iter().any(|v| (v - 119.307).abs() < 0.01), "{twice:?}");
    }
}

/// An ellipse drawn twice 1e-5 mm apart in a plate: the plate has its hole, with no crumb left
/// beside it, and builds. The plate alone, and the ellipse alone (pi x 100.70 x 57.21), are
/// picked by a point.
#[test]
fn a_plate_round_an_ellipse_drawn_twice_builds_with_its_hole() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [542.676, 0.0], [542.676, 501.6], [0.0, 501.6]], "closed": true}));
    for (center, major, minor) in [
        ([270.5687745563288, 205.63845432119447], [370.8781083578777, 214.5369342606363], 57.20846979797968),
        ([270.56878396001594, 205.63844759607727], [370.87811812679513, 214.53692756791878], 57.20847456302614),
    ] {
        run(&mut s, "sketch.ellipse", json!({"center": center, "major": major, "minor_radius": minor}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let areas = run(&mut s, "sketch.inspect", json!({"sketch": "S"}));
    assert_eq!(areas["profiles"].as_array().unwrap().len(), 2, "{areas}");
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 1, "operation": "new", "profiles": [0]}));
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let half = (100.3093338f64.det_powi(2) + 8.8984799f64.det_powi(2)).sqrt();
    let plate = 542.676 * 501.6 - std::f64::consts::PI * half * 57.2084698;
    assert!((volume - plate).abs() < 0.05, "{volume} for {plate}");
}

/// `side-drawn-twice-0.70.0.sc` was saved by SolidCraft 0.70.0: a box outline whose top is drawn
/// twice with nearly the same splines, extruded 2 mm. 0.70.0 found only two crumbs between the
/// tops, not the area under them (#38165). It opens as saved, says that it came out differently,
/// and Undo shows the box.
#[test]
fn an_area_closed_by_a_side_drawn_twice_saved_by_0_70_0_opens_as_saved_and_undo_shows_it_whole() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/side-drawn-twice-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    // The two crumbs: 0.00019 and 0.01817 mm2, 2 mm high.
    let crumbs = 2.0 * (0.000192368 + 0.018167233);
    assert!((volume(&mut s) - crumbs).abs() < 1e-5, "{} for {crumbs}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((volume(&mut s) - crumbs).abs() < 1e-5, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    // All that either top closes: the area under the drawn splines (Green's theorem) is
    // 548.168 mm2, and the chords between crossings stay within 0.07 mm2 of it.
    assert!((volume(&mut s) - 2.0 * 548.168).abs() < 2.0 * 0.07, "{}", volume(&mut s));
}

/// `area-beside-a-side-drawn-twice-0.74.0.sc` was saved by SolidCraft 0.74.0: a plate with a small
/// block on it and a curved side drawn twice, 0.0005 mm apart, the block and the plate each
/// extruded 2 mm. 0.75.0 ran the two areas together and found neither (#42633). Both build as they
/// were saved, and follow an edit.
#[test]
fn areas_beside_a_side_drawn_twice_saved_by_0_74_0_rebuild_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/area-beside-a-side-drawn-twice-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{said:?}");
    let volume = |s: &mut Session, body: &str| {
        let all = run(s, "inspect.measure", json!({}));
        all["bodies"].as_array().unwrap().iter().find(|b| b["name"] == body).unwrap()["volume_mm3"].as_f64().unwrap()
    };
    for (feature, body, saved) in [("Extrude1", "Block", 71.91828), ("Extrude2", "Plate", 2610.19732)] {
        assert!((volume(&mut s, body) - saved).abs() < 1e-4, "{body}: {}", volume(&mut s, body));
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"extent.distance": "3"}}));
        assert!((volume(&mut s, body) - 1.5 * saved).abs() < 1e-4, "{body}, 3 mm: {}", volume(&mut s, body));
    }
}

/// `plate-across-splines-0.72.0.sc` was saved by SolidCraft 0.72.0: a 96.3 x 59.962 mm rectangle
/// with a spline drawn twice across it, 1e-5 mm apart, its one area extruded 1 mm. 0.72.0 did not
/// see that the splines divide the rectangle. Rebuilt, the pick takes both parts, so it is the
/// same plate and follows an edit.
#[test]
fn a_plate_picked_whole_across_a_spline_drawn_twice_saved_by_0_72_0_rebuilds_whole() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plate-across-splines-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let measured = |s: &mut Session| {
        let all = run(s, "inspect.measure", json!({}));
        (all["bodies"].as_array().unwrap().len(), all["total"]["volume_mm3"].as_f64().unwrap())
    };
    let plate = 96.3 * 59.962;
    let whole = |(bodies, volume): (usize, f64), height: f64| bodies == 1 && (volume - plate * height).abs() < 1e-3;
    assert!(whole(measured(&mut s), 1.0), "{:?}", measured(&mut s));
    s.settle_recheck(true);
    assert!(whole(measured(&mut s), 1.0), "{:?}", measured(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "2"}}));
    assert!(whole(measured(&mut s), 2.0), "{:?}", measured(&mut s));
}

/// `outline-drawn-twice-0.70.0.sc` was saved by SolidCraft 0.70.0: an outline of three splines drawn
/// twice, a hair apart, extruded 1 mm with four profiles picked by number: the area and three
/// crumbs beside it, saved as the names of the curves of both drawings (#38512). It opens as
/// saved. Rebuilt it is the area alone, picked by the same names, and follows an edit.
#[test]
fn an_outline_drawn_twice_saved_by_0_70_0_keeps_its_area_without_the_crumbs() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/outline-drawn-twice-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let measured = |s: &mut Session| {
        let all = run(s, "inspect.measure", json!({}));
        (all["bodies"].as_array().unwrap().len(), all["total"]["volume_mm3"].as_f64().unwrap())
    };
    let saved = measured(&mut s);
    assert!(saved.0 == 4 && (saved.1 - 99.1323).abs() < 1e-3, "{saved:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    assert_eq!(measured(&mut s), saved, "kept as saved");
    run(&mut s, "timeline.use_rebuilt", json!({}));
    // The area inside the first drawing's splines (Green's theorem): 99.1331941 mm2.
    let rebuilt = measured(&mut s);
    assert!(rebuilt.0 == 1 && (rebuilt.1 - 99.1331941).abs() < 1e-4, "{rebuilt:?}");
    run(&mut s, "timeline.edit", json!({"feature": "F", "set": {"extent.distance": "2"}}));
    let edited = measured(&mut s);
    assert!(edited.0 == 1 && (edited.1 - 2.0 * 99.1331941).abs() < 2e-4, "{edited:?}");
}

/// `splines-across-a-block-0.70.0.sc` was saved by SolidCraft 0.70.0: a 66.796 x 42.579 rectangle with
/// a spline drawn twice across it, up to 0.003 mm apart, extruded 1 mm with every area. 0.70.0 missed
/// an area and saved one body of 1355.84042 mm3. Now the whole rectangle is found, under other names.
/// The saved body stays as it was, alone: the whole rectangle holds its material too, and beside it
/// that would be there twice. Undo shows the rectangle.
#[test]
fn a_block_missing_an_area_saved_by_0_70_0_keeps_its_body_alone() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/splines-across-a-block-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = s.model.state().body("Body1").unwrap().clone();
    let size = |body: &solidcraft_doc::ModelBody| solidcraft_kernel::measure(&body.body).unwrap().volume;
    assert!((size(&saved) - 1355.84042).abs() < 1e-4, "{}", size(&saved));
    assert_eq!(s.model.state().bodies.len(), 1);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(said.contains("Undo shows the rebuilt one") && !said.contains("was not in the design"), "{said}");
    let state = s.model.state();
    assert_eq!(crate::cmd::open_saved_model::difference(&saved, state.body("Body1")), None);
    assert_eq!(state.bodies.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    // The rectangle 1 mm high.
    let whole = 66.796 * 42.579;
    let rebuilt = volume(&mut s);
    assert!((rebuilt - whole).abs() < 1e-2, "{rebuilt} for {whole}");
}

#[test]
fn rib_draft_refuses_bad_angles_and_directions_without_adding_a_wall() {
    let mut s = bracket();
    let before = s.doc.to_json();
    for (angle, pull) in
        [(Value::Null, json!("Z")), (json!("2 mm"), json!("Z")), (json!(true), json!("Z")), (json!(95), json!("Z")), (json!(2), json!([0, 0, 0]))]
    {
        let params = json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 2, "draft": angle, "pull": pull});
        assert!(s.execute("solid.rib", &params).is_err(), "{params}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// A rib's or a web's depth, or an Align's turn, given as no number or expression (a number past
/// 1e9, `true`, a list) is refused naming it, never read as left out: before, a rib with
/// `depth: 1e10` was built to the next face and an Align with `angle: true` moved without a turn,
/// both with no error. Left out or blank, each still means its default.
#[test]
fn a_rib_depth_or_align_angle_given_as_no_number_is_refused_naming_it() {
    let mut wrong = Vec::new();
    for (given, want) in [
        (json!(1e10), "must be a number between -1e9 and 1e9"),
        (json!(true), "must be a number or an expression"),
        (json!([]), "must be a number or an expression"),
    ] {
        let mut s = bracket();
        let before = s.doc.features.len();
        for (command, p, key) in [
            ("solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "depth": given}), "depth"),
            ("solid.web", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "depth": given}), "depth"),
            ("solid.align", json!({"bodies": ["L"], "from": [0, 0, 0], "to": [0, 0, 2], "angle": given}), "angle"),
        ] {
            let want = format!("`{key}` {want}");
            match s.execute(command, &p) {
                Ok(_) => wrong.push(format!("{command} {key}={given}: accepted")),
                Err(e) if !e.to_string().contains(&want) => wrong.push(format!("{command} {key}={given}: {e}")),
                Err(_) => {}
            }
        }
        assert_eq!(s.doc.features.len(), before, "{given}");
    }
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
    let mut s = bracket();
    run(&mut s, "solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "depth": ""}));
    assert!(rel(volume(&mut s), 7500.0 + 800.0) < 1e-6, "{}", volume(&mut s));
}

/// A rib whose curve stops short of a curved wall runs its end on to the wall (#13019): a base,
/// a wall at x = 0..5 and above them a cylinder along X (bottom at z = 29 in the sketch plane);
/// the rib's line runs up from the base at x = 20 and stops at z = 25. Without `extend` (the
/// default, and every design saved before the option) the rib ends at the line's end as it did.
#[test]
fn rib_runs_its_ends_on_to_a_curved_wall() {
    let added = |extend: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "P"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 20, "height": 40, "corner": [0, 0, 0], "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 40, "base": [0, 10, 35], "axis": "X", "operation": "join"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"}));
        run(&mut s, "sketch.line", json!({"points": [[20, 5], [20, 25]], "ids": ["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        let mut rib = json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4});
        if extend {
            rib["extend"] = json!(true);
        }
        run(&mut s, "solid.rib", rib);
        assert_eq!(measure(&mut s)["body_count"], 1);
        volume(&mut s) - before
    };
    // Up to the line's end: 15 from the line to the wall, 20 high, 4 thick.
    let short = added(false);
    assert!(rel(short, 1200.0) < 1e-6, "{short}");
    // On to the cylinder, which is 29 above the base at the sketch plane and 29.34 at the rib's
    // faces: at least 4 higher, and below the cylinder's axis.
    let long = added(true);
    assert!(long > 1200.0 + 15.0 * 4.0 * 4.0 * 0.98 && long < 1200.0 + 15.0 * 4.0 * 10.0, "{long}");
}

/// The end probe just inside a diagonal extends beyond the plate when applied to
/// the corner itself. Check both ends of a chain in each growth mode (#22902).
#[test]
fn rib_and_web_stay_inside_the_corner_of_a_plate() {
    for (command, points) in [("solid.web", [[0, 0], [12, 9]]), ("solid.rib", [[12, 9], [0, 0]])] {
        for symmetric in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":24, "width":18, "height":10, "corner":[0,0,0], "body_name":"Base"}));
            run(&mut s, "solid.cylinder", json!({"radius":4.7, "height":8, "base":[12,9,10], "operation":"join"}));
            let base = volume(&mut s);
            run(&mut s, "sketch.create", json!({"plane":"XY", "offset":10, "name":"S"}));
            run(&mut s, "sketch.line", json!({"points":points, "ids":["a"]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, command, json!({"sketch":"S", "curves":["a"], "thickness":2, "symmetric":symmetric}));
            let added = volume(&mut s) - base;
            assert!(added > if symmetric { 17.0 } else { 8.0 }, "{command}, {symmetric}: {added}");
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 1, "{command}, symmetric={symmetric}");
            let part = &state.body("Base").unwrap().body;
            assert!(part.validity().is_empty());
            let min = part.exact_bounds().unwrap().min;
            assert!(min.x.abs() < 1e-6 && min.y.abs() < 1e-6, "{command}, {symmetric}: {min:?}");
        }
    }
}

/// SolidCraft 0.69.0 saved the symmetric Web from the plate above with its tip
/// just past the corner. Keep that shape until Undo shows the rebuilt wall.
#[test]
fn a_corner_web_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/web-plate-corner-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let min_x = |s: &Session| s.model.state().body("Base").unwrap().body.exact_bounds().unwrap().min.x;
    let saved = min_x(&opened);
    assert!((saved + 0.002).abs() < 1e-6, "as saved by 0.69.0: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Base came out differently"), "{said}");
    assert!((min_x(&opened) - saved).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = min_x(&opened);
    assert!(rebuilt.abs() < 1e-6, "rebuilt at the plate corner: {rebuilt}");
}

#[test]
fn rib_ending_flush_with_a_wall_keeps_a_square_end() {
    // A tray 60 x 40 x 20 with 3 mm walls and floor (16788 mm³); a rib on XZ at y = 20 along
    // z = 12, 4 thick, runs down to the floor at z = 3. An end flush with the inner face of a
    // wall (x = 3 or x = 57) must stay square, whichever way the line runs.
    for (from, to, volume_expected) in [
        (3.0, 57.0, 16788.0 + 54.0 * 4.0 * 9.0),
        (57.0, 3.0, 16788.0 + 54.0 * 4.0 * 9.0),
        (10.0, 57.0, 16788.0 + 47.0 * 4.0 * 9.0),
        (3.0, 50.0, 16788.0 + 47.0 * 4.0 * 9.0),
        (10.0, 50.0, 16788.0 + 40.0 * 4.0 * 9.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "T"}));
        run(&mut s, "solid.box", json!({"length": 54, "width": 34, "height": 20, "corner": [3, 3, 3], "operation": "cut", "targets": ["T"]}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 20, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[from, -12.0], [to, -12.0]], "ids": ["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.rib", json!({"sketch": "R", "curves": ["l1"], "thickness": 4}));
        let v = volume(&mut s);
        assert!(rel(v, volume_expected) < 1e-6, "{from} -> {to}: {v}, expected {volume_expected}");
        assert_eq!(measure(&mut s)["body_count"], 1, "{from} -> {to}");
    }
}

#[test]
fn rib_finds_a_tray_floor_whatever_the_tray_length() {
    // An open tray L x 30 x 12 with 2 mm walls and floor, a rib line across it at z = 8 on the
    // mid plane x = L / 2: the rib runs down to the floor. Finding the material side and the
    // floor by samples spaced by the tray's size passed over the 2 mm floor at some lengths
    // and refused the rib (#16874). Without `extend` (the default) it builds as before; with its
    // ends run on (`extend`, #13019) the rib reaches
    // the side walls at y = 2 and 28 and is 26 long; a thin rib's outline closes there too.
    let sizes = [(40.0, 0.1), (80.0, 0.1), (100.0, 0.1), (150.0, 0.1), (160.0, 0.1), (200.0, 0.1), (400.0, 0.1), (400.0, 4.0)];
    for ((l, t), extend) in sizes.into_iter().flat_map(|size| [(size, false), (size, true)]) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": l, "width": 30, "height": 12, "corner": [0, 0, 0], "operation": "new", "body_name": "T"}));
        run(&mut s, "solid.box", json!({"length": l - 4.0, "width": 26, "height": 12, "corner": [2, 2, 2], "operation": "cut", "targets": ["T"]}));
        let tray = l * 30.0 * 12.0 - (l - 4.0) * 26.0 * 10.0;
        assert!(rel(volume(&mut s), tray) < 1e-9, "L = {l}");
        run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": l / 2.0, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[5, 8], [25, 8]], "closed": false}));
        run(&mut s, "sketch.finish", json!({}));
        let mut rib = json!({"sketch": "R", "curves": ["l1"], "thickness": t});
        if extend {
            rib["extend"] = json!(true);
        }
        run(&mut s, "solid.rib", rib);
        // 20 long (26 with its ends run on), 6 from the line down to the floor; it goes into the
        // 2 mm floor to merge but not out below it, however thick the rib.
        let long = if extend { 26.0 } else { 20.0 };
        assert!(rel(volume(&mut s), tray + long * 6.0 * t) < 1e-6, "L = {l}, t = {t}, extend = {extend}: {}", volume(&mut s));
        assert_eq!(measure(&mut s)["body_count"], 1, "L = {l}, t = {t}, extend = {extend}");
    }
}

/// #36666: changing either end of the wall leaves the shared 40 mm sketch line alone.
#[test]
fn rib_path_ends_trim_the_wall_and_follow_sketch_edits() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    for (command, normal) in [("solid.rib", false), ("solid.web", true)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60,"width":40,"height":5,"corner":[0,0,0],"body_name":"Plate"}));
        let y = if normal { [0, 1, 0] } else { [0, 0, 1] };
        run(&mut s, "sketch.create", json!({"plane":{"origin":[0,20,15],"x_dir":[1,0,0],"y_dir":y},"name":"R"}));
        run(&mut s, "sketch.line", json!({"points":[[10,0],[50,0]],"ids":["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = s.doc.to_json();
        let mut params = json!({"sketch":"R","curves":["l1"],"thickness":2,
            "start_mode":"distance","start_offset":"3 mm","end_mode":"distance","end_offset":5});
        if normal {
            params["direction"] = json!("normal");
        }
        let plate = 60. * 40. * 5.;
        run(&mut s, command, params.clone());
        assert!(rel(volume(&mut s) - plate, 32. * 2. * 10.) < 1e-8);
        let probes = [12.9, 13.1, 44.9, 45.1].map(|x| Vec3::new(x, 20., 10.));
        let state = s.model.state();
        assert_eq!(state.body("Plate").unwrap().body.classify_points(&probes).unwrap(), [Outside, Inside, Inside, Outside]);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(rel(volume(&mut reopened) - plate, 640.) < 1e-8);
        run(&mut reopened, "sketch.edit", json!({"sketch":"R"}));
        run(&mut reopened, "sketch.move_point", json!({"point":"l1.end","to":[54,0]}));
        run(&mut reopened, "sketch.finish", json!({}));
        assert!(rel(volume(&mut reopened) - plate, 36. * 2. * 10.) < 1e-8);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        params["start_offset"] = json!(35);
        let err = s.execute(command, &params).unwrap_err();
        assert!(err.to_string().contains("longer than"), "{err}");
        assert_eq!(s.doc.to_json(), before);
        let mut missing = params.clone();
        missing["start_mode"] = json!("support");
        missing["start_offset"] = json!("");
        let err = s.execute(command, &missing).unwrap_err();
        assert!(err.to_string().contains("no support"), "{err}");
        assert_eq!(s.doc.to_json(), before);
        params["start_offset"] = json!(-3);
        run(&mut s, command, params);
        assert!(rel(volume(&mut s) - plate, 38. * 2. * 10.) < 1e-8);
    }
}

#[test]
fn rib_path_ends_keep_small_in_plane_clearances_open() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    for command in ["solid.rib", "solid.web"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"body_name":"Tray","length":60,"width":40,"height":25,"corner":[-30,-20,0]}));
        run(&mut s, "solid.shell", json!({"thickness":2,"faces":[[0,0,25]]}));
        run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,12],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"R"}));
        run(&mut s, "sketch.line", json!({"points":[[-20,0],[20,0]],"ids":["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let tray = volume(&mut s);
        let mut p = json!({"sketch":"R","curves":["l1"],"thickness":2,"start_mode":"support","start_offset":0.1});
        run(&mut s, command, p.clone());
        // The floor is at z=2. Leave the gap between the inside wall at -28 and the tip at -27.9.
        let probes = [-27.95, -27.85].map(|x| Vec3::new(x, 0., 7.));
        assert_eq!(s.model.state().body("Tray").unwrap().body.classify_points(&probes).unwrap(), [Outside, Inside]);
        assert!(rel(volume(&mut s) - tray, 47.9 * 2. * 10.) < 1e-8);
        run(&mut s, "edit.undo", json!({}));
        p["start_offset"] = json!(0);
        run(&mut s, command, p);
        assert_eq!(s.model.state().body("Tray").unwrap().body.classify_points(&probes).unwrap(), [Inside, Inside]);
        assert!(rel(volume(&mut s) - tray, 48. * 2. * 10.) < 1e-8);
    }
}

#[test]
fn rib_path_ends_find_the_nearest_support_and_leave_a_gap() {
    for command in ["solid.rib", "solid.web"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60,"width":40,"height":25,"corner":[-30,-20,0]}));
        run(&mut s, "solid.shell", json!({"thickness":2,"faces":[[0,0,25]]}));
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":12,"name":"R"}));
        run(&mut s, "sketch.line", json!({"points":[[-20,8],[20,8]],"ids":["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let tray = volume(&mut s);
        let mut p = json!({"name":"Wall","sketch":"R","curves":["l1"],"thickness":2,"direction":"normal",
            "start_mode":"support","start_offset":-1,"end_mode":"sketch"});
        assert!(s.execute(command, &p).is_err());
        p["start_offset"] = json!("");
        run(&mut s, command, p.clone());
        assert!(rel(volume(&mut s) - tray, 48. * 2. * 10.) < 1e-8);
        run(&mut s, "edit.undo", json!({}));
        p["start_offset"] = json!(2);
        run(&mut s, command, p.clone());
        // The inside walls stand at x = ±28, floor at z = 2. Only the start moves to -26.
        assert!(rel(volume(&mut s) - tray, 46. * 2. * 10.) < 1e-8);
        run(&mut s, "edit.undo", json!({}));
        p["end_mode"] = json!("support");
        p["end_offset"] = json!(3);
        run(&mut s, command, p);
        assert!(rel(volume(&mut s) - tray, 51. * 2. * 10.) < 1e-8);
        run(&mut s, "solid.mirror", json!({"features":["Wall"],"plane":"XZ"}));
        assert!(rel(volume(&mut s) - tray, 2. * 51. * 2. * 10.) < 1e-8);
    }
}

/// Chosen ends and root rounds together: the wall is as long as the ends leave it, and each of its
/// two long roots gains 1 - pi/4 per mm. Trimmed 3 and 5 it is 32 long, run on 3 and trimmed 5 it is
/// 38 long, and a drawn end kept beside a trimmed one leaves 35.
#[test]
fn rib_path_ends_and_root_fillets_work_together() {
    for (command, normal) in [("solid.rib", false), ("solid.web", true)] {
        for (start, long) in [
            (json!({"start_mode":"distance","start_offset":3}), 32.),
            (json!({"start_mode":"distance","start_offset":-3}), 38.),
            (json!({"start_mode":"sketch"}), 35.),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":60,"width":40,"height":5,"corner":[0,0,0],"body_name":"Plate"}));
            let y = if normal { [0, 1, 0] } else { [0, 0, 1] };
            run(&mut s, "sketch.create", json!({"plane":{"origin":[0,20,15],"x_dir":[1,0,0],"y_dir":y},"name":"R"}));
            run(&mut s, "sketch.line", json!({"points":[[10,0],[50,0]],"ids":["l1"]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut p = json!({"sketch":"R","curves":["l1"],"thickness":2,"fillet":1,"end_mode":"distance","end_offset":5});
            for (key, value) in start.as_object().unwrap() {
                p[key] = value.clone();
            }
            if normal {
                p["direction"] = json!("normal");
            }
            run(&mut s, command, p);
            let want = 60. * 40. * 5. + long * (2. * 10. + 2. * (1. - std::f64::consts::FRAC_PI_4));
            assert!(rel(volume(&mut s), want) < 1e-8, "{command} {start}: {} for {want}", volume(&mut s));
            assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty(), "{command} {start}");
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert!(rel(volume(&mut reopened), want) < 1e-8, "{command} {start}, reopened");
        }
    }
}

/// Chosen ends move the run a wall along a selected direction grows from. That wall adds
/// 2 x 12.5 mm² per mm of its run, as in [`inclined_rib_plate`]'s other tests, and with 1 mm roots
/// 5/2 - pi/2 more. The run is 20 long from x = 10. A post stands at x = 35.
#[test]
fn rib_path_ends_move_the_run_of_an_inclined_wall() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    for (command, ids, walls) in [("solid.rib", json!(["l1"]), 1.), ("solid.web", json!(["l1", "l2"]), 2.)] {
        for (ends, from, to) in [
            (json!({"start_mode":"distance","start_offset":3,"end_mode":"distance","end_offset":5}), 13., 25.),
            (json!({"start_mode":"distance","start_offset":-3,"end_mode":"sketch"}), 7., 30.),
            (json!({"start_mode":"sketch","end_mode":"support","end_offset":1}), 10., 34.),
        ] {
            for radius in [0., 1.] {
                let mut s = inclined_rib_plate();
                run(&mut s, "solid.box", json!({"corner":[35,0,0],"length":5,"width":40,"height":20,"operation":"join"}));
                let before = volume(&mut s);
                let mut p = json!({"sketch":"R","curves":ids,"thickness":2,"direction":"custom","growth":[0,3,-4],"fillet":radius});
                for (key, value) in ends.as_object().unwrap() {
                    p[key] = value.clone();
                }
                run(&mut s, command, p);
                let want = walls * (to - from) * (25. + 2. * radius * radius * (1.25 - std::f64::consts::FRAC_PI_4));
                let got = volume(&mut s) - before;
                assert!((got - want).abs() < 1e-3, "{command} {ends} {radius}: {got} for {want}");
                let state = s.model.state();
                let body = &state.body("Base").unwrap().body;
                assert!(body.validity().is_empty(), "{command} {ends} {radius}");
                // Half way down, the first wall's middle is at y = 13.75.
                let probes = [from - 0.1, from + 0.1, to - 0.1, to + 0.1].map(|x| Vec3::new(x, 13.75, 5.));
                assert_eq!(body.classify_points(&probes).unwrap(), [Outside, Inside, Inside, Outside], "{command} {ends} {radius}");
            }
        }
        let mut s = inclined_rib_plate();
        let before = s.doc.to_json();
        let short = json!({"sketch":"R","curves":ids,"thickness":2,"direction":"custom","growth":[0,3,-4],"start_mode":"distance","start_offset":20});
        let err = s.execute(command, &short).unwrap_err();
        assert!(err.to_string().contains("longer than"), "{err}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// On a round wall, an end run to the support closes against it across the whole thickness, as one
/// drawn on that wall does (#29931): both make the same part. An end with a gap stays where it was
/// asked to stop. The boss has a radius of 10 and the wall runs along its axis plane to x = 10.
#[test]
fn rib_path_ends_meet_a_round_wall_only_in_contact() {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    for command in ["solid.rib", "solid.web"] {
        let part = |to: f64, more: Value| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":80,"width":40,"height":5,"corner":[-40,-20,-5],"body_name":"Plate"}));
            run(&mut s, "solid.cylinder", json!({"base":[0,0,0],"radius":10,"height":20,"operation":"join"}));
            run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,10],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"R"}));
            run(&mut s, "sketch.line", json!({"points":[[30,0],[to,0]],"ids":["l1"]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut p = json!({"sketch":"R","curves":["l1"],"thickness":6});
            for (key, value) in more.as_object().unwrap() {
                p[key] = value.clone();
            }
            run(&mut s, command, p);
            s
        };
        // At the wall's faces, y = 3, the boss is at x = 9.539.
        let beside = [9.7, 9.95].map(|x| Vec3::new(x, 2.9, 5.));
        let at = |s: &Session, points: &[Vec3]| s.model.state().body("Plate").unwrap().body.classify_points(points).unwrap();
        let mut drawn = part(10., json!({}));
        let mut run_to = part(20., json!({"end_mode":"support"}));
        assert_eq!(at(&drawn, &beside), [Inside, Inside], "{command}");
        assert_eq!(at(&run_to, &beside), [Inside, Inside], "{command}");
        let (drawn, run_to) = (volume(&mut drawn), volume(&mut run_to));
        assert!(rel(run_to, drawn) < 1e-8, "{command}: {run_to} for {drawn}");
        let gap = part(20., json!({"end_mode":"support","end_offset":0.5}));
        let tip = [10.4, 10.6].map(|x| Vec3::new(x, 0., 5.));
        assert_eq!(at(&gap, &tip), [Outside, Inside], "{command}");
    }
}

/// A rib meets a face that curves across its thickness along both of its faces, not only on its
/// mid plane (#18261). A tube (outside radius 10, bore 7) stands on a plate; a rib 12 thick on
/// XZ runs from a line at x = 25 to the tube. On the mid plane the tube is at x = 10, at the
/// rib's faces (y = ±6) at x = 8: a wall run to the mid plane's face, plus at most half the
/// 3 mm tube wall, stopped at x = 8.5 and left a sliver of air at the rib's faces, wider the
/// thicker the rib. The wall must close against the tube across its whole thickness, and still
/// not come out into the bore.
#[test]
fn rib_meets_a_curved_face_across_its_whole_thickness() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 5, "corner": [-40, -40, 0], "body_name": "Seat"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 5], "axis": "Z", "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 7, "height": 40, "base": [0, 0, 5], "axis": "Z", "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[25, 5], [25, 35]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "R", "curves": ["l1"], "thickness": 12}));
    assert_eq!(measure(&mut s)["body_count"], 1);
    let class = |p: [f64; 3]| {
        let bodies = &s.model.state().bodies;
        bodies.iter().any(|b| b.body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
    };
    // Just outside the tube (radius 10.03) near the rib's face, between the tube and where the
    // old wall stopped: material now.
    for z in [8.0, 20.0, 32.0] {
        assert!(class([8.25, 5.7, z]), "a gap between the rib and the tube at z = {z}");
        assert!(class([8.25, -5.7, z]), "a gap between the rib and the tube at z = {z}");
    }
    // The bore stays clear.
    for p in [[6.5, 0.0, 20.0], [5.0, 4.0, 20.0], [0.0, 0.0, 20.0]] {
        assert!(!class(p), "the rib came out into the bore at {p:?}");
    }
    // Beside the rib, outside the tube, nothing was added.
    assert!(!class([8.25, 6.5, 20.0]));
}

/// #36490: the two rounds add a square less a quarter disc per mm of each wall side.
/// Both ends are free, so a round around either end would also change this volume.
#[test]
fn rib_root_fillet_rounds_only_the_two_long_roots() {
    use solidcraft_kernel::PointClass::{Inside, Outside};

    for (command, normal) in [("solid.rib", false), ("solid.web", true)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
        let plane = if normal {
            json!({"origin": [0, 10, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]})
        } else {
            json!({"origin": [0, 10, 15], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]})
        };
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[5, 0], [35, 0]], "ids": ["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "fillet": "1 mm"});
        if normal {
            params["direction"] = json!("normal");
        }
        let before = s.doc.to_json();
        run(&mut s, command, params.clone());
        let sharp = 40. * 20. * 5. + 30. * 2. * 10.;
        let expected = sharp + 2. * 30. * (1. - std::f64::consts::FRAC_PI_4);
        let got = volume(&mut s);
        assert!(rel(got, expected) < 1e-8, "{command}: {got} vs {expected}");
        let points = [Vec3::new(20., 8.8, 5.2), Vec3::new(20., 11.2, 5.2), Vec3::new(4.8, 10., 5.2)];
        let state = s.model.state();
        let plate = &state.body("Plate").unwrap().body;
        assert!(plate.validity().is_empty());
        assert_eq!(plate.classify_points(&points).unwrap(), [Inside, Inside, Outside]);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(rel(volume(&mut reopened), expected) < 1e-8);
        run(&mut reopened, "sketch.edit", json!({"sketch": "R"}));
        run(&mut reopened, "sketch.move_point", json!({"point": "l1.end", "to": [25, 0]}));
        run(&mut reopened, "sketch.finish", json!({}));
        let shorter = 40. * 20. * 5. + 20. * (2. * 10. + 2. * (1. - std::f64::consts::FRAC_PI_4));
        assert!(rel(volume(&mut reopened), shorter) < 1e-8);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        for bad in [json!(-1), json!(true), json!(100)] {
            params["fillet"] = bad;
            assert!(s.execute(command, &params).is_err());
            assert_eq!(s.doc.to_json(), before);
        }
        params["fillet"] = json!(0);
        run(&mut s, command, params);
        assert!(rel(volume(&mut s), sharp) < 1e-8);
    }
}

#[test]
fn rib_root_fillet_follows_a_radius_edit_and_a_mirrored_wall() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "root_radius", "expression": "1 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, -10, 0]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 5], [35, 5]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.rib",
        json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "direction": "normal", "fillet": "root_radius", "name": "Wall"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Wall"], "plane": "XZ"}));
    let expected = |r: f64| 40. * 20. * 5. + 2. * 30. * (2. * 10. + 2. * r * r * (1. - std::f64::consts::FRAC_PI_4));
    assert!(rel(volume(&mut s), expected(1.)) < 1e-8);
    run(&mut s, "parameters.change", json!({"name": "root_radius", "expression": "2 mm"}));
    assert!(rel(volume(&mut s), expected(2.)) < 1e-8);
}

#[test]
fn rib_root_fillet_leaves_the_mirrored_crossing_sharp() {
    use solidcraft_kernel::PointClass::{Inside, Outside};

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, -10], [10, 10]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.rib",
        json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "direction": "normal", "depth": 11, "fillet": 1, "name": "Wall"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Wall"], "plane": "XZ"}));
    let state = s.model.state();
    let plate = &state.body("Plate").unwrap().body;
    assert!(plate.validity().is_empty());
    // At 1.7 / sqrt(2) mm from each diagonal the probes are 0.20 mm outside the
    // sides. Each plate root adds material here, a sharp crossing at mid-height does not.
    for sign in [-1., 1.] {
        let points = [
            Vec3::new(5., 5. + sign * 1.7, 5.2),
            Vec3::new(5., -5. + sign * 1.7, 5.2),
            Vec3::new(sign * 1.7, 0., 10.),
            Vec3::new(0., sign * 1.7, 10.),
        ];
        assert_eq!(plate.classify_points(&points).unwrap(), [Inside, Inside, Outside, Outside]);
    }
}

#[test]
fn rib_root_fillet_allows_a_detached_fixed_depth_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 10], [35, 10]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.rib",
        json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "direction": "normal", "depth": 11, "fillet": 1, "name": "Wall"}),
    );
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Wall"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
    assert!(reply["warning"].as_str().unwrap_or_default().contains("separate pieces"), "{reply}");
    assert_eq!(s.model.state().body("Plate").unwrap().body.lumps().unwrap().len(), 2);
    // Only the original overlaps the plate by 1 mm and has two rounds.
    let expected = 40. * 20. * 5. + 30. * 2. * (10. + 11.) + 2. * 30. * (1. - std::f64::consts::FRAC_PI_4);
    assert!(rel(volume(&mut s), expected) < 1e-8);
}

#[test]
fn web_root_fillet_leaves_the_crossing_sharp() {
    use solidcraft_kernel::PointClass::{Inside, Outside};

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 10], [35, 10]], "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 3], [20, 17]], "ids": ["l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.web", json!({"sketch": "R", "curves": ["l1", "l2"], "thickness": 2, "direction": "normal", "fillet": 1}));
    // Material at all eight roots. At mid-height the re-entrant edges of the crossing stay sharp.
    let state = s.model.state();
    let plate = &state.body("Plate").unwrap().body;
    assert!(plate.validity().is_empty());
    for dx in [-1.2, 1.2] {
        for dy in [-1.2, 1.2] {
            let points = [Vec3::new(20. + dx, 10. + 3. * dy, 5.2), Vec3::new(20. + 3. * dx, 10. + dy, 5.2), Vec3::new(20. + dx, 10. + dy, 10.)];
            assert_eq!(plate.classify_points(&points).unwrap(), [Inside, Inside, Outside]);
        }
    }
}

/// A drafted wall stands at 90° plus the draft to the plate, so each round adds `r² (cot(θ/2) -
/// (π - θ)/2)` per mm for `θ` = 92° (#36490 with #36499). A mirrored copy gets the same rounds.
#[test]
fn rib_root_fillet_rounds_a_drafted_wall_and_its_copy() {
    for command in ["solid.rib", "solid.web"] {
        let added = |copies: usize| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, -20, 0], "body_name": "Plate"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"}));
            run(&mut s, "sketch.line", json!({"points": [[5, 10], [35, 10]], "ids": ["l1"]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut volumes = Vec::new();
            for fillet in [0, 1] {
                let wall = json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "direction": "normal", "draft": "2 deg", "fillet": fillet, "name": "Wall"});
                run(&mut s, command, wall);
                if copies == 2 {
                    run(&mut s, "solid.mirror", json!({"features": ["Wall"], "plane": "XZ"}));
                }
                assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty());
                volumes.push(volume(&mut s));
                for _ in 0..copies {
                    run(&mut s, "edit.undo", json!({}));
                }
            }
            volumes[1] - volumes[0]
        };
        let theta = 92.0_f64.to_radians();
        let side = 30.0 * (1.0 / (theta / 2.0).det_tan() - (std::f64::consts::PI - theta) / 2.0);
        for copies in [1, 2] {
            let (got, want) = (added(copies), 2.0 * side * copies as f64);
            assert!(rel(got, want) < 1e-6, "{command}, {copies} walls: {got} vs {want}");
        }
    }
}

/// A wall kept as a body of its own has no root on the part, so a radius is refused in words and
/// nothing is added; zero is no radius (#36490 with #36492).
#[test]
fn rib_root_fillet_needs_a_joined_wall() {
    for command in ["solid.rib", "solid.web"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[5, 10], [35, 10]], "ids": ["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = s.doc.to_json();
        let mut wall =
            json!({"sketch": "R", "curves": ["l1"], "thickness": 2, "direction": "normal", "operation": "new", "body_name": "Wall", "fillet": 1});
        let error = s.execute(command, &wall).unwrap_err().to_string();
        assert!(error.contains("joined to the part"), "{command}: {error}");
        assert_eq!(s.doc.to_json(), before);
        wall["fillet"] = json!(0);
        run(&mut s, command, wall);
        assert!(rel(body_volume(&s, "Wall"), 30.0 * 2.0 * 10.0) < 1e-8);
        assert!(rel(body_volume(&s, "Plate"), 40.0 * 20.0 * 5.0) < 1e-8);
    }
}

/// The walls end at the top of the unchanged plate. Two crossing walls share the
/// 2 by 2 square where they intersect, counted only once (#36492).
#[test]
fn rib_and_web_make_separate_fitted_walls() {
    for (command, curves, length) in [("solid.rib", json!(["a"]), 30.0), ("solid.web", json!(["a", "b"]), 30.0 + 20.0 - 2.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":3,"corner":[0,0,0],"body_name":"Base"}));
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":15,"name":"R"}));
        run(&mut s, "sketch.line", json!({"points":[[5,15],[35,15]],"ids":["a"]}));
        run(&mut s, "sketch.line", json!({"points":[[20,5],[20,25]],"ids":["b"]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch":"R","curves":curves,"direction":"normal","thickness":2,"body_name":"Divider","operation":"cut"});
        assert!(s.execute(command, &p).is_err());
        p["operation"] = json!("new");
        run(&mut s, command, p);
        assert_eq!(measure(&mut s)["body_count"], 2);
        assert!(rel(body_volume(&s, "Base"), 40.0 * 30.0 * 3.0) < 1e-8);
        let mut saved = s.model.saved(&s.doc).unwrap();
        assert!(saved.supports_rib_new_body(&s.doc));
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let manifest: Value = serde_json::from_reader(archive.by_name("cache/model.json").unwrap()).unwrap();
        assert_eq!(manifest["format"], "solidcraft-model-cache/12+rib-new-body");
        saved.records.as_object_mut().unwrap().remove("rib_new_body_records");
        assert!(!saved.supports_rib_new_body(&s.doc));
        assert!(solidcraft_doc::Model::adopt_from_another_build(&s.doc, &saved).is_err());
        assert!(rel(body_volume(&s, "Divider"), length * 2.0 * 12.0) < 1e-8);
    }
}

/// The first line is in free space, the second is buried in the block. Uniting
/// the two walls first used to hide the loss of the second when cutting the block.
#[test]
fn new_body_web_reports_a_wall_entirely_inside_a_support() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10,"corner":[0,0,0],"body_name":"Block"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":5,"name":"R"}));
    run(&mut s, "sketch.line", json!({"points":[[5,25],[35,25]],"ids":["free"]}));
    run(&mut s, "sketch.line", json!({"points":[[5,10],[35,10]],"ids":["buried"]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    let p = json!({"sketch":"R","curves":["free","buried"],"direction":"normal","depth":3,"thickness":2,"operation":"new"});
    let error = s.execute("solid.web", &p).unwrap_err().to_string();
    assert!(error.contains("buried") && error.contains("Block"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// A design with a drafted wall and separate walls keeps both marks: a file names both, and a
/// saved model without either one is evaluated again. A drafted separate wall is tapered before
/// it is cut to the plate, so it is `20 * 10 * (2 + 10 tan 2°)`, as the joined one is (#36492, #36499).
#[test]
fn drafted_and_separate_walls_are_saved_together() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":40,"height":5,"corner":[0,0,0],"body_name":"Base"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":15,"name":"R"}));
    for (id, y) in [("fin", 8), ("plain", 20), ("tapered", 32)] {
        run(&mut s, "sketch.line", json!({"points":[[10,y],[30,y]],"ids":[id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let wall = |curve: &str| json!({"sketch":"R","curves":[curve],"direction":"normal","thickness":2});
    let mut fin = wall("fin");
    fin["draft"] = json!("2 deg");
    run(&mut s, "solid.rib", fin);
    let mut plain = wall("plain");
    plain["operation"] = json!("new");
    plain["body_name"] = json!("Plain");
    run(&mut s, "solid.rib", plain);
    let saved = s.model.saved(&s.doc).unwrap();
    let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let manifest: Value = serde_json::from_reader(archive.by_name("cache/model.json").unwrap()).unwrap();
    assert_eq!(manifest["format"], "solidcraft-model-cache/12+rib-draft+rib-new-body");
    assert!(solidcraft_doc::Model::adopt_from_another_build(&s.doc, &saved).is_ok());
    for (record, draft, new_body) in [("rib_draft_records", false, true), ("rib_new_body_records", true, false)] {
        let mut older = s.model.saved(&s.doc).unwrap();
        older.records.as_object_mut().unwrap().remove(record);
        assert_eq!((older.supports_rib_draft(&s.doc), older.supports_rib_new_body(&s.doc)), (draft, new_body), "{record}");
        assert!(solidcraft_doc::Model::adopt_from_another_build(&s.doc, &older).is_err(), "{record}");
    }
    let mut tapered = wall("tapered");
    tapered["draft"] = json!("2 deg");
    tapered["operation"] = json!("new");
    tapered["body_name"] = json!("Tapered");
    run(&mut s, "solid.rib", tapered);
    let drafted = 20.0 * 10.0 * (2.0 + 10.0 * 2.0_f64.to_radians().det_tan());
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&s, &reopened] {
        assert_eq!(s.model.state().bodies.len(), 3);
        for (name, expected) in [("Base", 8000.0 + drafted), ("Plain", 400.0), ("Tapered", drafted)] {
            let actual = body_volume(s, name);
            assert!(rel(actual, expected) < 1e-7, "{name}: {actual} vs {expected}");
        }
    }
}

#[test]
fn rib_with_a_depth_and_web() {
    let mut s = bracket();
    run(&mut s, "solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "depth": 2}));
    let v = volume(&mut s);
    assert!(v > 7500.0 + 100.0 && v < 7500.0 + 800.0, "{v}");
    let mut s = bracket();
    run(&mut s, "solid.web", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4}));
    assert!(rel(volume(&mut s), 8300.0) < 1e-6);
    // Curves that face no body.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Far"}));
    run(&mut s, "sketch.line", json!({"points": [[50, 50], [60, 60]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.rib", &json!({"sketch": "Far", "curves": ["l1"], "thickness": 1}));
    assert!(e.is_err_and(|e| e.to_string().contains("do not face a body")));
}

/// The volume of a tray: a box 80 x 50 x 25, its upright edges rounded `corner` and its bottom ones
/// `foot`, shelled to `wall` with the top open. A rounded block's section `s` in from its sides is
/// `(80 - 2s)(50 - 2s) - (4 - pi)(corner - s)^2`, and `s = foot (1 - cos u)` at `foot (1 - sin u)`
/// above the bottom, summed over `u`; the hollow is a block of the same kind.
fn tray_volume(corner: f64, foot: f64, wall: f64) -> f64 {
    use std::f64::consts::PI;
    let block = |length: f64, width: f64, height: f64, corner: f64, foot: f64| {
        let section = |s: f64| (length - 2.0 * s) * (width - 2.0 * s) - (4.0 - PI) * (corner - s) * (corner - s);
        let n = 20_000;
        let step = 0.5 * PI / f64::from(n);
        let round: f64 = (0..n)
            .map(|i| {
                let u = (f64::from(i) + 0.5) * step;
                section(foot * (1.0 - u.det_cos())) * foot * u.det_cos() * step
            })
            .sum();
        section(0.0) * (height - foot) + round
    };
    block(80.0, 50.0, 25.0, corner, foot) - block(80.0 - 2.0 * wall, 50.0 - 2.0 * wall, 25.0 - wall, corner - wall, foot - wall)
}

/// Two crossing lines in a rounded tray, each grown in the sketch plane to the wall it meets.
///
/// Along y = 25 and x = 40, the middle of the tray, both walls are equally near: each line grows to
/// its left as drawn, not to the side the last digit of a distance names. Line 1, from x 13.252 to
/// 56.643, fills y 25 to 48.363, line 2, from y 14.074 to 41.029, fills x 1.637 to 40, and they
/// share x 13.252 to 40 by y 25 to 41.029: 19953.562. Along y = 24 and x = 39 the nearer walls are
/// below and to the left: 20255.965.
///
/// Run on to the walls (`extend`), each line fills its half of the hollow up to the rounded corners,
/// three quarters together, less three corners: 24670.4326. The run where a line enters the wall
/// jumps from the far side to that wall; its step stood 0.00001 beside the wall's face, and the
/// join was refused.
#[test]
fn webs_in_a_rounded_tray_grow_to_the_nearer_wall_and_join_it() {
    use std::f64::consts::PI;
    let web = |[corner, foot, wall]: [f64; 3], z: f64, lines: [[[f64; 2]; 2]; 2], thickness: f64, extend: bool| {
        crate::kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 80, "width": 50, "height": 25, "body_name": "Tray"}));
            run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 12.5], [80, 0, 12.5], [0, 50, 12.5], [80, 50, 12.5]], "radius": corner}));
            run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 0]], "radius": foot}));
            run(&mut s, "solid.shell", json!({"faces": [[40, 25, 25]], "thickness": wall}));
            let (got, want) = (volume(&mut s), tray_volume(corner, foot, wall));
            assert!(rel(got, want) < 1e-7, "the tray: {got} against {want}");
            let plane = json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
            run(&mut s, "sketch.create", json!({"plane": plane, "name": "W"}));
            for (line, id) in lines.iter().zip(["l1", "l2"]) {
                run(&mut s, "sketch.line", json!({"points": line, "ids": [id]}));
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.web", json!({"sketch": "W", "curves": ["l1", "l2"], "thickness": thickness, "extend": extend}));
            volume(&mut s) - got
        })
    };
    let (tray, wall, thickness) = ([7.179, 4.05, 1.637], 1.637, 2.941);
    let (x0, x1, y0, y1) = (13.252, 56.643, 14.074, 41.029);
    for (x, y, shared) in [(40.0, 25.0, (40.0 - x0) * (y1 - 25.0)), (39.0, 24.0, (39.0 - x0) * (24.0 - y0))] {
        // the nearer wall is at `wall` below or to the left, and as far above from the middle
        let want = thickness * ((x1 - x0) * (y - wall) + (y1 - y0) * (x - wall) - shared);
        let got = web(tray, 16.736, [[[x0, y], [x1, y]], [[x, y0], [x, y1]]], thickness, false);
        assert!((got - want).abs() < 1e-3, "at {x}, {y}: {got} against {want}");
    }
    let (tray, wall, thickness) = ([8.332, 3.019, 2.469], 2.469, 0.86);
    let inner = 8.332 - wall;
    let want = thickness * (0.75 * (80.0 - 2.0 * wall) * (50.0 - 2.0 * wall) - 3.0 * (1.0 - PI / 4.0) * inner * inner);
    let got = web(tray, 18.734, [[[10.543, 25.0], [68.585, 25.0]], [[40.0, 9.904], [40.0, 37.046]]], thickness, true);
    assert!((got - want).abs() < 1e-3, "run on to the walls: {got} against {want}");
}

/// A rib along a fit spline through five points, drawn 5-9 above a 40 x 20 x 10 box on the
/// vertical plane through its middle: its side along the spline is one face, named after it,
/// where the sampled outline made one per sample; with a depth the box does not cut short the
/// far side is the spline moved down, one face too (two spline faces, two ends, two sides).
/// `whole_curves: false` keeps the sampled outline, as ribs saved before do, and a design saved
/// before the field keeps it through a reopening and an Edit Feature.
#[test]
fn a_rib_along_a_spline_follows_it_exactly() {
    let setup = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Mid"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[5, 16], [12, 19], [20, 15], [28, 18], [35, 16]], "ids": ["s1"]}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let faces = |s: &Session| -> Vec<usize> { s.world_state().unwrap().bodies.iter().map(|b| b.body.face_count()).collect() };
    let spline_faces = |s: &mut Session| -> usize {
        let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        names
            .iter()
            .map(|body| {
                let f = run(s, "model.faces", json!({ "body": body }));
                f["faces"].as_array().into_iter().flatten().filter(|x| x["name"].as_str().is_some_and(|n| n.contains("side:s1"))).count()
            })
            .sum()
    };
    // To the box: one body, its top one face along the spline.
    let mut exact = setup();
    run(&mut exact, "solid.rib", json!({"sketch": "Mid", "curves": ["s1"], "thickness": 2, "name": "Rib"}));
    assert_eq!(measure(&mut exact)["body_count"], 1);
    assert_eq!(spline_faces(&mut exact), 1, "{:?}", faces(&exact));
    let mut sampled = setup();
    run(&mut sampled, "solid.rib", json!({"sketch": "Mid", "curves": ["s1"], "thickness": 2, "whole_curves": false}));
    assert!(faces(&sampled)[0] > faces(&exact)[0] + 20, "{:?} vs {:?}", faces(&sampled), faces(&exact));
    // The sampled top cuts the spline's chords: a little less wall, the same within 0.1 %.
    let (v_exact, v_sampled) = (volume(&mut exact), volume(&mut sampled));
    assert!(v_exact > v_sampled && rel(v_exact, v_sampled) < 1e-3, "{v_exact} vs {v_sampled}");
    // A depth of 2 stays clear of the box (the spline is 5 or more above it): the wall's both
    // long sides are the spline, each one face.
    let mut floating = setup();
    run(&mut floating, "solid.rib", json!({"sketch": "Mid", "curves": ["s1"], "thickness": 2, "depth": 2}));
    // The box's 6 faces and the wall's: two spline faces, two ends, two sides (the wall is
    // kept with the box as a separate piece of the same body).
    let counts = faces(&floating);
    assert_eq!(counts.iter().sum::<usize>(), 6 + 6, "{counts:?}");
    // The wall's outline is the spline and the spline moved 2 down, closed by two vertical
    // ends 30 apart (the spline runs from x = 5 to 35): its area is 2 x 30 whatever the curve
    // between (the strip between a curve and its copy moved straight across the chord), times
    // the thickness 2.
    let v = volume(&mut floating) - 40.0 * 20.0 * 10.0;
    assert!(rel(v, 2.0 * 30.0 * 2.0) < 1e-9, "{v}");
    // A design saved before the field: its rib has none, and keeps the sampled outline.
    let mut old: Value = serde_json::from_str(&exact.doc.to_json()).unwrap();
    for feature in old["features"].as_array_mut().unwrap() {
        if feature["type"] == "rib" {
            feature.as_object_mut().unwrap().remove("whole_curves");
        }
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(faces(&reopened), faces(&sampled), "a rib saved before keeps its outline");
    run(
        &mut reopened,
        "timeline.redefine",
        json!({"feature": "Rib", "command": "solid.rib", "params": {"sketch": "Mid", "curves": ["s1"], "thickness": 2}}),
    );
    assert_eq!(faces(&reopened), faces(&sampled), "Edit Feature keeps the outline the rib has");
    let cold = Session::new(solidcraft_doc::Document::from_json(&exact.doc.to_json()).unwrap());
    assert_eq!(faces(&cold), faces(&exact));
}

#[test]
fn a_rib_along_the_sketch_normal_follows_its_spline_exactly() {
    // A spline on a sketch 5 above a 40 x 20 x 10 box, over its top; the rib runs down to it.
    let setup = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Over"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[5, 8], [12, 12], [20, 7], [28, 11], [35, 9]], "ids": ["s1"]}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let faces = |s: &Session| -> Vec<usize> { s.world_state().unwrap().bodies.iter().map(|b| b.body.face_count()).collect() };
    let spline_faces = |s: &mut Session| -> usize {
        let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        names
            .iter()
            .map(|body| {
                let f = run(s, "model.faces", json!({ "body": body }));
                f["faces"].as_array().into_iter().flatten().filter(|x| x["name"].as_str().is_some_and(|n| n.contains("s1"))).count()
            })
            .sum()
    };
    let mut exact = setup();
    run(&mut exact, "solid.rib", json!({"sketch": "Over", "curves": ["s1"], "thickness": 2, "direction": "normal", "name": "Rib"}));
    assert_eq!(measure(&mut exact)["body_count"], 1);
    // The box's 6 faces and the wall's 5: its two sides along the spline, one face each, its
    // two ends and its top.
    assert_eq!(faces(&exact), vec![6 + 5]);
    assert_eq!(spline_faces(&mut exact), 2, "{:?}", faces(&exact));
    let mut sampled = setup();
    run(&mut sampled, "solid.rib", json!({"sketch": "Over", "curves": ["s1"], "thickness": 2, "direction": "normal", "whole_curves": false}));
    assert!(faces(&sampled)[0] > faces(&exact)[0] + 20, "{:?} vs {:?}", faces(&sampled), faces(&exact));
    // Both bands are 2 wide about the spline (the exact one's area is 2 x its length): the same
    // wall within 0.1 %.
    let (v_exact, v_sampled) = (volume(&mut exact), volume(&mut sampled));
    assert!(rel(v_exact, v_sampled) < 1e-3, "{v_exact} vs {v_sampled}");
    // A design saved before the field keeps the sampled band.
    let mut old: Value = serde_json::from_str(&exact.doc.to_json()).unwrap();
    for feature in old["features"].as_array_mut().unwrap() {
        if feature["type"] == "rib" {
            feature.as_object_mut().unwrap().remove("whole_curves");
        }
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(faces(&reopened), faces(&sampled), "a rib saved before keeps its band");
    let cold = Session::new(solidcraft_doc::Document::from_json(&exact.doc.to_json()).unwrap());
    assert_eq!(faces(&cold), faces(&exact));
}

/// Two 40 x 10 x 20 blocks 10 apart (y = -15..-5 and 5..15) and a 20 mm line along X between them
/// on the mid plane (#22902). A rib grows to one side of its curves by default (to the nearer block,
/// the other left alone); `symmetric` grows it to both sides, so it fills the 10 mm gap, 4 thick,
/// and joins the blocks. Both directions: across the plane, and along the sketch normal.
#[test]
fn rib_symmetric_grows_to_both_sides_of_its_curves() {
    for (direction, plane) in [
        ("in_plane", json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]})),
        ("normal", json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]})),
    ] {
        let build = |symmetric: Option<bool>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 20, "corner": [-20, 5, -10], "body_name": "A"}));
            run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 20, "corner": [-20, -15, -10], "body_name": "B"}));
            run(&mut s, "sketch.create", json!({"plane": plane.clone(), "name": "R"}));
            run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["l1"]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut p = json!({"sketch": "R", "curves": ["l1"], "thickness": 4, "direction": direction});
            if let Some(v) = symmetric {
                p["symmetric"] = json!(v);
            }
            run(&mut s, "solid.rib", p);
            s
        };
        // As before: one block only.
        for default in [None, Some(false)] {
            let mut s = build(default);
            assert_eq!(measure(&mut s)["body_count"], 2, "{direction}: one side by default");
        }
        let mut s = build(Some(true));
        assert_eq!(measure(&mut s)["body_count"], 1, "{direction}: both blocks joined");
        // Blocks 16000 + the 20 x 10 x 4 wall in the gap.
        assert!(rel(volume(&mut s), 16800.0) < 1e-3, "{direction}: {}", volume(&mut s));
        let inside = |s: &Session, p: [f64; 3]| {
            s.model
                .state()
                .bodies
                .iter()
                .any(|b| b.body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
        };
        for p in [[0.0, 2.5, 0.0], [0.0, -2.5, 0.0], [9.0, 0.0, 1.5]] {
            assert!(inside(&s, p), "{direction}: wall missing at {p:?}");
        }
        for p in [[0.0, 2.5, 3.0], [11.0, 0.0, 0.0]] {
            assert!(!inside(&s, p), "{direction}: material outside the wall at {p:?}");
        }
        // The option is saved and reloaded.
        let again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(again.model.state().bodies.len(), 1, "{direction}: reload");
    }
}

/// A floor and a wall, and a slanted line above them run on to both (#32930). The line's other
/// side faces no body, so a symmetric rib grows toward the floor and the wall alone: it is the
/// one-sided rib, face for face. It had a point of its outline for every sample along the line
/// instead of the line, and the wall's free side came out as 152 sliver faces (162 faces, 480
/// edges).
fn rib_over_a_floor_and_a_wall(symmetric: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 3], [0, 3]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "40", "operation": "new", "sketch": 1, "profiles": [0]}));
    run(&mut s, "solid.box", json!({"length": 3, "width": 40, "height": 35, "corner": [0, 0, 0], "operation": "join"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 20, "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[5, -25], [30, -5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "R", "curves": ["l1"], "thickness": "1", "extend": true, "symmetric": symmetric}));
    s
}

/// The one body's kernel face and edge counts.
fn kernel_counts(s: &mut Session) -> (u64, u64) {
    let m = measure(s);
    let kernel = &m["bodies"][0]["kernel"];
    (kernel["faces"].as_u64().unwrap(), kernel["edges"].as_u64().unwrap())
}

#[test]
fn rib_symmetric_with_one_open_side_is_the_one_sided_wall() {
    let mut one = rib_over_a_floor_and_a_wall(false);
    let mut both = rib_over_a_floor_and_a_wall(true);
    assert_eq!(kernel_counts(&mut one), (11, 27));
    assert_eq!(kernel_counts(&mut both), (11, 27));
    assert!(rel(volume(&mut both), volume(&mut one)) < 1e-12, "{} against {}", volume(&mut both), volume(&mut one));
    // The option is saved and the reloaded rib is the same.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&both.doc.to_json()).unwrap());
    assert_eq!(kernel_counts(&mut again), (11, 27));
}

/// `rib-symmetric-open-side-0.64.0.sc` was saved by the SolidCraft 0.64.0 release CLI from the
/// symmetric rib above, its wall's free side 152 sliver faces (#32930). The rebuild makes that
/// side one face of the same shape, so the body is shown as rebuilt with nothing said, and an
/// edit of the rib shows at once (#37506).
///
/// The base is a 40 x 40 x 3 plate (4800) and a 3 x 40 x 32 wall (3840); the rib is the right
/// triangle between them, legs 29.5 and 23.6, 348.1 in area, as thick as the rib: 8640 + 348.1
/// is 8988.1 at 1 mm, and 8640 + 3 x 348.1 is 9684.3 at 3 mm.
#[test]
fn a_symmetric_rib_saved_by_0_64_0_opens_as_rebuilt_with_other_faces() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-symmetric-open-side-0.64.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Default::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(kernel_counts(&mut opened), (162, 480), "shown as 0.64.0 saved it at first");
    let mut made = rib_over_a_floor_and_a_wall(true);
    assert_eq!(kernel_counts(&mut made), (11, 27));
    let body = |s: &Session| s.model.state().bodies[0].body.clone();
    assert_eq!(crate::cmd::open_saved_model::divided_otherwise(&body(&opened), &body(&made)), Ok(()));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(kernel_counts(&mut opened), (11, 27));
    assert!(rel(volume(&mut opened), 8988.1) < 1e-9, "{}", volume(&mut opened));
    run(&mut opened, "parameters.change", json!({"name": "d6", "expression": "3 mm"}));
    assert!(rel(volume(&mut opened), 9684.3) < 1e-9, "{}", volume(&mut opened));
}

/// A 30 x 10 x 5 bar with two 2 x 2 x 1 bosses at `at` along it, and, with `split`, its top
/// divided across the middle.
fn bar_with_bosses(at: [f64; 2], split: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Bar"}));
    for x in at {
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 1, "corner": [x - 1.0, 4, 5], "operation": "join"}));
    }
    if split {
        run(&mut s, "solid.split_face", json!({"faces": [[15, 2, 5]], "body": "Bar", "plane": {"origin": [15, 0, 0], "normal": [1, 0, 0]}}));
    }
    s
}

/// A divided face is no other shape; bosses moved evenly about the middle are, though the volume
/// (1500 + 2 x 4), the area (1000 + 2 x 8) and the centre stay and the face counts differ too.
#[test]
fn a_divided_face_is_the_same_shape_and_moved_bosses_are_not() {
    use super::super::open_saved_model::difference;
    let (whole, divided, moved) = (bar_with_bosses([5.0, 25.0], false), bar_with_bosses([5.0, 25.0], true), bar_with_bosses([8.0, 22.0], true));
    let (whole, divided, moved) = (whole.model.state(), divided.model.state(), moved.model.state());
    let (a, b, c) = (&whole.bodies[0], &divided.bodies[0], &moved.bodies[0]);
    assert!(b.body.face_count() > a.body.face_count());
    assert_eq!(difference(a, Some(b)), None);
    assert_eq!(difference(b, Some(a)), None);
    assert!(difference(a, Some(c)).is_some());
    assert!(difference(c, Some(a)).is_some());
}

#[test]
fn rib_along_the_sketch_normal_reaches_the_body() {
    // A 20 x 20 x 10 box; a line along X on a sketch 10 in front of it (y = -10), whose plane
    // the box does not cross, so only a rib along the sketch normal can reach it.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Front"}));
    run(&mut s, "sketch.line", json!({"points": [[2, 5], [18, 5]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.rib", &json!({"sketch": "Front", "curves": ["l1"], "thickness": 2}));
    assert!(e.is_err_and(|e| e.to_string().contains("do not face a body")));
    run(&mut s, "solid.rib", json!({"sketch": "Front", "curves": ["l1"], "thickness": 2, "direction": "normal"}));
    // 16 long, 2 thick, 10 from the sketch to the box.
    assert!(rel(volume(&mut s), 4000.0 + 320.0) < 1e-6, "{}", volume(&mut s));
    assert_eq!(measure(&mut s)["body_count"], 1);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "Front", "curves": ["l1"], "thickness": 2, "direction": "normal", "depth": 4}));
    assert!(rel(volume(&mut s), 4000.0 + 128.0) < 1e-6, "{}", volume(&mut s));
    let e = s.execute("solid.rib", &json!({"sketch": "Front", "curves": ["l1"], "thickness": 2, "direction": "sideways"}));
    assert!(e.is_err_and(|e| e.to_string().contains("unknown direction")));
}

#[test]
fn rib_along_the_sketch_normal_stops_at_a_thin_plate() {
    // A 0.5 thick plate 3.8 behind the sketch (y = -6.2..-5.7) and a 300 long block far
    // beyond it. Steps of the block's size (about 1.5) passed over the plate and ran the rib
    // on to the block, 310 away (#16874); it stops at the plate, going into it but not out
    // beyond it.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 0.5, "height": 10, "corner": [0, -6.2, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 300, "height": 10, "corner": [0, 300, 0], "operation": "new", "body_name": "Block"}));
    let before = volume(&mut s);
    assert!(rel(before, 100.0 + 60000.0) < 1e-9, "{before}");
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Front"}));
    run(&mut s, "sketch.line", json!({"points": [[2, 5], [18, 5]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "Front", "curves": ["l1"], "thickness": 2, "direction": "normal"}));
    // 16 long, 2 thick, the 3.8 to the plate; what goes into the plate adds nothing.
    let added = volume(&mut s) - before;
    assert!(rel(added, 32.0 * 3.8) < 1e-6, "{added}");
}

/// Two 100 x 40 x 5 plates, at z = -15…-10 and z = 10…15, and a 20 mm line from (10, 0) to
/// (30, 0) on XY with a 2 mm `solid.rib` or `solid.web` along the normal, named `Wall`.
fn normal_wall_between_plates(command: &str, more: &Value) -> Session {
    let mut s = Session::default();
    for (name, bottom) in [("Low", -15), ("High", 10)] {
        let plate = json!({"length": 100, "width": 40, "height": 5, "corner": [-50, -20, bottom], "operation": "new", "body_name": name});
        run(&mut s, "solid.box", plate);
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [30, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut params = json!({"sketch": "W", "curves": ["l1"], "thickness": 2, "direction": "normal", "name": "Wall"});
    for (key, value) in more.as_object().unwrap() {
        params[key.as_str()] = value.clone();
    }
    run(&mut s, command, params);
    s
}

/// Both walls reach the upper plate. Each adds (20 - 3 - 5) × 2 × 10 = 240 mm³.
#[test]
fn mirrored_normal_walls_keep_both_trims_and_the_growth_side() {
    for command in ["solid.rib", "solid.web"] {
        let trims = json!({"start_mode": "distance", "start_offset": 3, "end_mode": "distance", "end_offset": 5});
        let mut s = normal_wall_between_plates(command, &trims);
        run(&mut s, "solid.mirror", json!({"plane": "YZ", "features": ["Wall"]}));
        assert!(rel(body_volume(&s, "High"), 20480.0) < 1e-7, "{command}");
        assert!(rel(body_volume(&s, "Low"), 20000.0) < 1e-7, "{command}");
    }
}

/// With a plate on each side of its sketch the wall goes along the sketch's normal, and its
/// mirrored copy goes the same way as the mirror carries it (#37240): the copy's own sketch plane
/// has its normal turned over. Each wall is 20 long, 2 thick and 10 from the sketch to a plate,
/// 400 mm3; what reaches into the plate adds nothing. A plate is 20000.
#[test]
fn a_mirrored_wall_along_the_normal_goes_to_the_side_the_wall_took() {
    for command in ["solid.rib", "solid.web"] {
        for (flip, low, high) in [(false, 20000.0, 20800.0), (true, 20800.0, 20000.0)] {
            let mut s = normal_wall_between_plates(command, &json!({"flip": flip}));
            run(&mut s, "solid.mirror", json!({"plane": "YZ", "features": ["Wall"]}));
            let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            for s in [&s, &reopened] {
                assert!(rel(body_volume(s, "Low"), low) < 1e-7, "{command} flip {flip}: {}", body_volume(s, "Low"));
                assert!(rel(body_volume(s, "High"), high) < 1e-7, "{command} flip {flip}: {}", body_volume(s, "High"));
            }
        }
        // Mirrored in the sketch plane itself the copy goes down, to the other plate, and the two
        // walls join the plates into one body: 40000 + 2 x 400.
        let mut s = normal_wall_between_plates(command, &json!({}));
        run(&mut s, "solid.mirror", json!({"plane": "XY", "features": ["Wall"]}));
        assert!(rel(volume(&mut s), 40800.0) < 1e-7, "{command}: {}", volume(&mut s));
    }
}

#[test]
fn mirrored_root_fillets_stay_on_the_plate_the_wall_chose() {
    for command in ["solid.rib", "solid.web"] {
        let mut s = normal_wall_between_plates(command, &json!({"fillet": 1}));
        run(&mut s, "solid.mirror", json!({"plane": "YZ", "features": ["Wall"]}));
        // Both walls reach the upper plate. Each adds two 20 mm roots with a unit
        // square minus a quarter circle as their cross section.
        let high = 20000.0 + 2.0 * 400.0 + 4.0 * 20.0 * (1.0 - std::f64::consts::FRAC_PI_4);
        assert!(rel(body_volume(&s, "High"), high) < 1e-7, "{command}");
        assert!(rel(body_volume(&s, "Low"), 20000.0) < 1e-7, "{command}");
    }
}

/// Walls kept as separate bodies (#36492) are mirrored to the same side too: both walls stand on
/// the sketch at z = 0 and end on the upper plate at z = 10, 400 mm3 each, and the plates keep
/// their 20000.
#[test]
fn a_mirrored_separate_wall_along_the_normal_goes_to_the_side_the_wall_took() {
    for command in ["solid.rib", "solid.web"] {
        let mut s = normal_wall_between_plates(command, &json!({"operation": "new"}));
        run(&mut s, "solid.mirror", json!({"plane": "YZ", "features": ["Wall"]}));
        let measured = measure(&mut s);
        let bodies = measured["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 4, "{command}: {measured}");
        let walls = bodies.iter().filter(|b| {
            let z = |end: &str| b["bbox"][end][2].as_f64().unwrap_or(f64::NAN);
            z("min").abs() < 1e-6 && (z("max") - 10.0).abs() < 1e-6
        });
        assert_eq!(walls.count(), 2, "{command}: {measured}");
        assert!(rel(volume(&mut s), 40800.0) < 1e-7, "{command}: {}", volume(&mut s));
    }
}

/// A copy with no plate on the side its wall took still grows to the plate it does have: here a
/// 40 x 40 x 5 plate (8000) below the copy, 100 along.
#[test]
fn a_copied_wall_along_the_normal_with_nothing_on_its_side_reaches_the_other_way() {
    let mut s = normal_wall_between_plates("solid.rib", &json!({}));
    let under = json!({"length": 40, "width": 40, "height": 5, "corner": [100, -20, -15], "operation": "new", "body_name": "Under"});
    run(&mut s, "solid.box", under);
    run(&mut s, "solid.pattern.rectangular", json!({"dir1": [1, 0, 0], "count1": 2, "spacing1": 100, "features": ["Wall"]}));
    assert!(rel(body_volume(&s, "High"), 20400.0) < 1e-7, "{}", body_volume(&s, "High"));
    assert!(rel(body_volume(&s, "Under"), 8400.0) < 1e-7, "{}", body_volume(&s, "Under"));
}

/// `rib-mirrored-both-sides-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI from the
/// rib above and its mirrored copy, which went to the lower plate. It keeps that result, also
/// after the rib is edited.
#[test]
fn a_mirrored_wall_along_the_normal_saved_by_0_69_0_keeps_its_side() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-mirrored-both-sides-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Default::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    for name in ["Low", "High"] {
        assert!(rel(body_volume(&opened, name), 20400.0) < 1e-7, "{name}: {}", body_volume(&opened, name));
    }
    run(&mut opened, "timeline.edit", json!({"feature": "Wall", "set": {"thickness": "4 mm"}}));
    // The edited walls are 4 thick: 800 mm3, one on each plate.
    for name in ["Low", "High"] {
        assert!(rel(body_volume(&opened, name), 20800.0) < 1e-7, "{name}: {}", body_volume(&opened, name));
    }
}

/// At radius 72 the top of the rib is just above z = 21. The foot at z = 10
/// is below it and above the floor at 8, clear of the wall at 74 (#43040).
#[test]
fn a_rib_on_the_inside_of_a_round_wall_reaches_the_floor_at_every_angle() {
    use solidcraft_kernel::PointClass::{Inside, Outside};

    // Fixed points on the 72 mm circle, spaced by 45 degrees from 0 and 10 degrees.
    const STRAIGHT: [[f64; 2]; 8] = [
        [72.0, 0.0],
        [50.9116882, 50.9116882],
        [0.0, 72.0],
        [-50.9116882, 50.9116882],
        [-72.0, 0.0],
        [-50.9116882, -50.9116882],
        [0.0, -72.0],
        [50.9116882, -50.9116882],
    ];
    const TURNED: [[f64; 2]; 8] = [
        [70.9061582, 12.5026688],
        [41.2975034, 58.9789472],
        [-12.5026688, 70.9061582],
        [-58.9789472, 41.2975034],
        [-70.9061582, -12.5026688],
        [-41.2975034, -58.9789472],
        [12.5026688, -70.9061582],
        [58.9789472, -41.2975034],
    ];

    for (degrees, foot) in [(0, false), (10, false), (0, true)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":80,"height":40,"operation":"new","body_name":"Cup"}));
        run(&mut s, "solid.cylinder", json!({"base":[0,0,8],"radius":74,"height":40,"operation":"cut"}));
        run(&mut s, "solid.cylinder", json!({"base":[0,0,8],"radius":15,"height":52,"operation":"join"}));
        let (x, y, feet) = if degrees == 0 { (1.0, 0.0, &STRAIGHT) } else { (0.984807753012208, 0.17364817766693033, &TURNED) };
        run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[x,y,0],"y_dir":[0,0,1]},"name":"Path"}));
        // The end can also run down the inside of the wall to the floor, as in the report.
        let (points, ids) =
            if foot { (json!([[15, 50], [74, 20], [74, 8]]), json!(["slope", "foot"])) } else { (json!([[15, 50], [74, 20]]), json!(["slope"])) };
        run(&mut s, "sketch.line", json!({"points":points,"ids":ids}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.rib", json!({"sketch":"Path","curves":ids,"thickness":6,"extend":foot,"name":"Rib"}));
        let check = |s: &Session, count: usize| {
            let state = s.model.state();
            let body = &state.body("Cup").unwrap().body;
            for (i, &[x, y]) in feet.iter().take(count).enumerate() {
                let points = [10.0, 24.0].map(|z| Vec3::new(x, y, z));
                assert_eq!(body.classify_points(&points).unwrap(), [Inside, Outside], "{degrees} degrees, foot={foot}, rib {i}");
            }
        };
        check(&s, 1);
        run(&mut s, "solid.pattern.circular", json!({"features":["Rib"],"axis":"Z","count":8}));
        check(&s, 8);
    }
}

/// A rib whose line ends on a wall that is not square to it fills out to that wall (#31260): the
/// wedge between its square end and the wall is part of the rib. The line runs from the top edge
/// of a tall boss to the top edge of a short one, over a plate, and the rib is the whole 2 mm slab
/// of the region between them, as an extrude of that outline would be.
#[test]
fn a_rib_ending_on_a_slanted_wall_fills_out_to_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 180, "width": 60, "height": 8, "corner": [-50, -30, 0], "operation": "new", "body_name": "Body1"}));
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 60, "base": [0, 0, 0], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 26, "base": [105, 0, 0], "operation": "join"}));
    let before = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 60], [80, 26]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"thickness": 2, "curves": ["l1"]}));
    // 1400 mm2 between the line, the tall boss, the plate top and the short boss, 2 thick; the
    // rib runs a little into the bosses and the plate, which adds nothing.
    let added = volume(&mut s) - before;
    assert!((added - 2800.0).abs() < 8.0, "{added}");
    // At the rib's faces the short boss stands 0.02 further off than at its middle: no sliver.
    assert!(in_body(&s, "Body1", [80.01, 0.99, 18.0]) && in_body(&s, "Body1", [80.01, -0.99, 18.0]));
}

#[test]
fn emboss_and_deboss_on_a_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 10]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2}));
    assert!(rel(volume(&mut s), 12000.0 + 200.0) < 1e-6, "{}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 3, "mode": "deboss"}));
    assert!(rel(volume(&mut s), 12000.0 - 300.0) < 1e-6);
    assert!(s.execute("solid.emboss", &json!({"sketch": "Logo", "depth": 1, "mode": "sideways"})).is_err());
}

/// Ribs drawn up to a round boss: on a radius 90 plate 8 thick stands a radius 40 boss, 60 high, and
/// each 6 mm rib's curves run from the boss's wall at z = 50 out to x = 60 and down to the plate at
/// x = 80. An end on the wall used to touch it along one line, with a sliver face to each side of it,
/// and copies of such a rib could fail to join (#29931).
///
/// One rib adds its outline, 42 x 60 + 42 x 20 / 2, times 6, less the part the boss takes: 42 times the
/// integral of sqrt(1600 - y^2) over y from -3 to 3, which is 3 sqrt(1591) + 1600 asin(3 / 40). The boss
/// and the plate have 5 faces, and each rib adds its two sides, its top and its slope.
fn assert_ribs_on_a_boss(s: &mut Session, ribs: u32) {
    let pi = std::f64::consts::PI;
    let one = 6.0 * (42.0 * 60.0 + 420.0) - 42.0 * (3.0 * 1591.0_f64.sqrt() + 1600.0 * 0.075_f64.det_asin());
    let want = pi * (90.0 * 90.0 * 8.0 + 40.0 * 40.0 * 52.0) + f64::from(ribs) * one;
    let got = volume(s);
    assert!((got - want).abs() < 1e-6, "{ribs} ribs: {got} vs {want}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert_eq!(state.bodies[0].body.face_count(), 5 + 4 * ribs as usize, "{ribs} ribs: no slivers");
}

#[test]
fn a_rib_whose_end_is_drawn_on_a_round_wall_meets_it_across_the_whole_thickness() {
    for extend in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 90, "height": 8, "base": [0, 0, 0], "operation": "new", "body_name": "Body1"}));
        run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 60, "base": [0, 0, 0], "operation": "join"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
        run(&mut s, "sketch.line", json!({"points": [[40, 50], [60, 50], [80, 8]], "ids": ["top", "slope"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top", "slope"], "extend": extend, "name": "Rib1"}));
        assert_ribs_on_a_boss(&mut s, 1);
        run(
            &mut s,
            "solid.pattern.circular",
            json!({"features": ["Rib1"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "angle": "360 deg", "count": 8}),
        );
        assert_ribs_on_a_boss(&mut s, 8);
    }
}

/// The same rib drawn flush with the boss's top, from its upper edge at z = 60: the end meets the wall
/// across the whole thickness there too. Its outline is 52 high: 52 x 60 + 52 x 20 / 2.
#[test]
fn a_rib_drawn_flush_with_the_top_of_a_round_wall_meets_it_across_the_whole_thickness() {
    for (extend, symmetric) in [(false, false), (true, false), (false, true)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 90, "height": 8, "base": [0, 0, 0], "operation": "new", "body_name": "Body1"}));
        run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 60, "base": [0, 0, 0], "operation": "join"}));
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
        run(&mut s, "sketch.line", json!({"points": [[40, 60], [60, 60], [80, 8]], "ids": ["top", "slope"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top", "slope"], "extend": extend, "symmetric": symmetric}));
        let want = 6.0 * (52.0 * 60.0 + 520.0) - 52.0 * (3.0 * 1591.0_f64.sqrt() + 1600.0 * 0.075_f64.det_asin());
        let got = volume(&mut s) - before;
        let faces = s.model.state().bodies[0].body.face_count();
        assert!((got - want).abs() < 1e-6 && faces == 9, "extend {extend}, symmetric {symmetric}: {got} vs {want}, {faces} faces");
    }
}

/// An end in a post thinner than the rib has no material at the rib's faces to run on to, so it is not
/// run out of the post's far side, at x = 10.
#[test]
fn a_rib_ending_in_a_post_thinner_than_itself_stays_on_its_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 4, "corner": [0, -10, 0], "operation": "new", "body_name": "Body1"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 2, "height": 20, "corner": [10, -1, 4], "operation": "join"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.line", json!({"points": [[12, 14], [40, 14]], "ids": ["top"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top"], "extend": true}));
    assert!(in_body(&s, "Body1", [20.0, 2.5, 9.0]), "the rib");
    assert!(!in_body(&s, "Body1", [9.5, 2.5, 9.0]) && !in_body(&s, "Body1", [9.5, 0.0, 9.0]), "past the post");
}

/// The same post with a thick wall 0.05 mm behind it, both standing on one plate: the wall is wide
/// enough for the rib, but it is across a gap, so the rib doesn't fill the gap to reach it.
#[test]
fn a_rib_ending_in_a_thin_post_does_not_cross_a_narrow_gap_to_the_wall_behind_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 4, "corner": [0, -10, 0], "operation": "new", "body_name": "Body1"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 2, "height": 20, "corner": [10, -1, 4], "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 3.95, "width": 8, "height": 20, "corner": [6, -4, 4], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.line", json!({"points": [[12, 14], [40, 14]], "ids": ["top"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top"], "extend": false}));
    assert!(in_body(&s, "Body1", [20.0, 2.5, 9.0]), "the rib");
    assert!(!in_body(&s, "Body1", [9.975, 0.0, 9.0]) && !in_body(&s, "Body1", [9.975, 2.5, 9.0]), "the gap");
}

/// The rib's end drawn 0.002 mm inside the post, with a wide wall 0.002 mm past the post's face:
/// a gap that close to the end is still a gap, so the rib doesn't run on into the wall.
#[test]
fn a_rib_ending_a_hair_inside_a_post_does_not_cross_a_gap_just_past_its_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 4, "corner": [0, -10, 0], "operation": "new", "body_name": "Body1"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 2, "height": 20, "corner": [10, -1, 4], "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 3.998, "width": 8, "height": 20, "corner": [6, -4, 4], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.line", json!({"points": [[10.002, 14], [40, 14]], "ids": ["top"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top"], "extend": false}));
    assert!(in_body(&s, "Body1", [20.0, 2.5, 9.0]), "the rib");
    assert!(!in_body(&s, "Body1", [9.999, 0.0, 9.0]) && !in_body(&s, "Body1", [9.999, 2.5, 9.0]), "the gap");
}

/// A round post barely thicker than the rib, r 3.005 against 6: at the rib's faces it is only
/// 2 sqrt(3.005^2 - 9) = 0.35 deep, so the end stops inside it and not past its far side. The rib adds
/// 40 x 6 x 10 less the half of the post it runs into: 10 times 3 sqrt(r^2 - 9) + r^2 asin(3 / r).
#[test]
fn a_rib_ending_on_a_round_post_barely_thicker_than_itself_stays_inside_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 4, "corner": [-10, -10, 0], "operation": "new", "body_name": "Body1"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3.005, "height": 20, "base": [0, 0, 4], "operation": "join"}));
    let before = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.line", json!({"points": [[3.005, 14], [40, 14]], "ids": ["top"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top"], "extend": false}));
    let r: f64 = 3.005;
    let want = 10.0 * (240.0 - 3.0 * (r * r - 9.0).sqrt() - r * r * (3.0 / r).det_asin());
    let got = volume(&mut s) - before;
    assert!((got - want).abs() < 1e-4, "{got} vs {want}");
}

/// A symmetric rib's end drawn on a round wall goes on into it too. Without a slab above the line the
/// rib runs down to the plate alone, 10; with one it fills the 20 between the two. It is that high
/// times 40 x 6 from the post's axis, less the half of the post it runs into:
/// 3 sqrt(r^2 - 9) + r^2 asin(3 / r) for r = 10.
#[test]
fn a_symmetric_rib_ending_on_a_round_wall_meets_it_across_the_whole_thickness() {
    for (slab, high) in [(false, 10.0), (true, 20.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 4, "corner": [-15, -15, 0], "operation": "new", "body_name": "Body1"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 4], "operation": "join"}));
        if slab {
            run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 4, "corner": [-15, -15, 24], "operation": "join"}));
        }
        assert_eq!(s.model.state().bodies.len(), 1);
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 14], [40, 14]], "ids": ["top"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top"], "extend": false, "symmetric": true}));
        let want = high * (240.0 - 3.0 * 91.0_f64.sqrt() - 100.0 * 0.3_f64.det_asin());
        let got = volume(&mut s) - before;
        assert!((got - want).abs() < 1e-4, "slab {slab}: {got} vs {want}");
    }
}

/// A symmetric rib's end drawn on a round flange, r 10 from z = 12 to 16, held on a stem of r 2 above
/// the plate, with a slab over it all, so that the rib runs both ways. Below and above the flange
/// nothing is at x = 10, so the end's edge can't go on as a whole: the rib stays where it was drawn,
/// not run into the open there.
#[test]
fn a_symmetric_rib_end_does_not_run_into_the_gap_below_a_round_flange() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 4, "corner": [-15, -15, 0], "operation": "new", "body_name": "Body1"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 8, "base": [0, 0, 4], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 4, "base": [0, 0, 12], "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 3, "width": 30, "height": 20, "corner": [42, -15, 4], "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 4, "corner": [-15, -15, 24], "operation": "join"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 14], [40, 14]], "ids": ["top"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"thickness": 6, "curves": ["top"], "extend": false, "symmetric": true}));
    for (z, what) in [(8.0, "below"), (20.0, "above")] {
        assert!(in_body(&s, "Body1", [20.0, 2.5, z]), "the rib {what} the line");
        assert!(!in_body(&s, "Body1", [9.8, 0.0, z]) && !in_body(&s, "Body1", [9.8, 2.5, z]), "{what} the flange");
    }
}

/// `rib-ends-on-round-wall-0.69.0.sc` was saved by the 0.69.0 release: the eight ribs of
/// [`assert_ribs_on_a_boss`], with two slivers at each. It rebuilds without them; where the rebuild
/// says it came out differently it keeps the saved shape, and Undo shows the new one.
#[test]
fn ribs_ending_on_a_round_wall_saved_by_0_69_0_rebuild_without_slivers() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-ends-on-round-wall-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(opened.model.state().bodies[0].body.face_count(), 53, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    if said.contains("came out differently") {
        assert_eq!(opened.model.state().bodies[0].body.face_count(), 53, "kept as saved");
        run(&mut opened, "edit.undo", json!({}));
    }
    assert_ribs_on_a_boss(&mut opened, 8);
}

/// `rib-slanted-wall-0.63.0.sc` was saved by SolidCraft 0.63.0 from the design above, when the
/// rib left a wedge of air against the short boss. Opened now, the rebuild says it came out
/// differently, keeps it as saved, and Undo shows it filled.
#[test]
fn a_rib_on_a_slanted_wall_saved_by_0_63_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-slanted-wall-0.63.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(volume(&mut opened) - saved > 1.0, "{} then {saved}", volume(&mut opened));
}

/// This original design was saved by 0.69.0, whose rib used cylinder mesh chords.
/// At each z in [-4,4] the new material runs from y=-10+sqrt(25-z²) to y=3,
/// for one mm along x. Its volume is 104 - (12 + 25 asin(4/5)); the cylinder
/// contributes 4 pi 5². Check the rebuilt design even if opening retained its saved shape.
#[test]
fn a_rib_on_a_cylinder_saved_by_0_69_0_rebuilds_from_exact_faces() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-cylinder-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    let said = opened.settle_recheck(true).join(" ");
    if said.contains("Cylinder came out differently") {
        assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
        run(&mut opened, "edit.undo", json!({}));
    } else {
        assert!(said.is_empty(), "{said}");
    }
    let want = 100.0 * std::f64::consts::PI + 92.0 - 25.0 * 0.8_f64.det_asin();
    assert!((volume(&mut opened) - want).abs() < 1e-5, "{} versus {want}", volume(&mut opened));
}

/// What a rib at 45° adds to a wall with a hole below its upper end (#43908). The rib is `t` thick on
/// the plane y = 0 and runs from (0, c) on the wall down to (c, 0) on the floor, so it fills
/// t c²/2 before the wall. In the hole, `r` across half and centred at height `z`, it fills what
/// lies below the run through the hole's top edge, x > height - (z + r): at a height u above the
/// centre that is r - u long, and over a slice of half height h the integral is 2 r h. Over the
/// thickness h is `r` for a square hole, and sqrt(r² - y²) for a round one, whose integral from
/// -t/2 to t/2 is t/2 sqrt(r² - t²/4) + r² asin(t / 2r).
fn rib_over_a_hole_adds(c: f64, r: f64, t: f64, round: bool) -> f64 {
    let over_thickness = if round { t / 2.0 * (r * r - t * t / 4.0).sqrt() + r * r * (t / 2.0 / r).det_asin() } else { r * t };
    t * c * c / 2.0 + 2.0 * r * over_thickness
}

/// Where the rib is refused with the step between the run into the wall above the hole and the run
/// down the hole at the hole's edge, that step stands off the edge by 0.003 t, along a run up to
/// 2 √2 r long: at most that much is missing.
fn rib_over_a_hole_fits(got: f64, want: f64, r: f64, t: f64) -> bool {
    got < want + 1e-2 && got > want - 0.003 * t * t * 8.0_f64.sqrt() * r - 1e-2
}

/// #43908: a rib whose upper end meets the wall over a hole was refused, two of its edges lying on
/// each other, since its step from one run to the other stood a hair beside the hole's edge. The
/// ribs that built with the step there (`exact`) keep it, and their whole volume.
#[test]
fn a_rib_ending_over_a_hole_in_the_wall_builds() {
    for (c, z, r, t, round, exact) in [
        (20., 8., 3., 3., true, false),
        (24., 9., 2., 2., true, false),
        (24., 10., 3., 2., true, false),
        (22., 9., 3., 3., true, true),
        (22., 9., 3., 2., false, true),
        (20., 8., 3., 3., false, true),
    ] {
        let mut s = Session::default();
        let wall = 2.0 * r + 3.0;
        run(&mut s, "solid.box", json!({"corner":[-wall,-15,-4],"length":wall + 40.0,"width":30,"height":4,"body_name":"Bracket"}));
        run(&mut s, "solid.box", json!({"corner":[-wall,-15,-1],"length":wall,"width":30,"height":c + 7.0,"operation":"join"}));
        if round {
            let hole = json!({"base":[-wall - 1.0,0,z],"axis":[1,0,0],"radius":r,"height":wall + 2.0,"operation":"cut"});
            run(&mut s, "solid.cylinder", hole);
        } else {
            let hole = json!({"corner":[-wall - 1.0,-r,z - r],"length":wall + 2.0,"width":2.0 * r,"height":2.0 * r,"operation":"cut"});
            run(&mut s, "solid.box", hole);
        }
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"S"}));
        let line = run(&mut s, "sketch.line", json!({"points":[[c - 1.0, 1], [2, c - 2.0]]}))["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.rib", json!({"sketch":"S","curves":[line],"thickness":t,"extend":true}));
        let (added, want) = (volume(&mut s) - before, rib_over_a_hole_adds(c, r, t, round));
        assert!(rib_over_a_hole_fits(added, want, r, t), "c {c}, z {z}, r {r}, t {t}, round {round}: {added} versus {want}");
        assert!(!exact || (added - want).abs() < 1e-2, "c {c}, z {z}, r {r}, t {t}, round {round}: {added} versus {want}");
        assert_eq!(s.model.state().bodies.len(), 1);
    }
}

/// A rib at 45° over a shelf standing out of the wall keeps its whole volume (#43908): it has a
/// step at the shelf's front edge, with no material behind it, and builds with the step there.
/// The rib is `t` thick and runs from (0, c) on the wall down to (c, 0) on the floor, t c²/2 before
/// the wall. The shelf, `d` deep and `s` thick with its underside at `u` ≥ d, keeps from it what lies
/// behind the shelf along the rib's growth at 45°: over a depth x < d, from the line up to the
/// front's lower edge, u - d + x, to the shelf's top, u + s. That is d s + d²/2 in all.
#[test]
fn a_rib_over_a_shelf_on_the_wall_keeps_its_whole_volume() {
    for (c, u, s, d, t) in [(20., 8., 1., 6., 3.), (20., 9., 1., 7., 3.), (24., 8., 2., 5., 4.)] {
        let mut session = Session::default();
        run(&mut session, "solid.box", json!({"corner":[-9,-15,-4],"length":49,"width":30,"height":4,"body_name":"Bracket"}));
        run(&mut session, "solid.box", json!({"corner":[-9,-15,-1],"length":9,"width":30,"height":c + 7.0,"operation":"join"}));
        run(&mut session, "solid.box", json!({"corner":[-1,-15,u],"length":d + 1.0,"width":30,"height":s,"operation":"join"}));
        let before = volume(&mut session);
        run(&mut session, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"S"}));
        let line = run(&mut session, "sketch.line", json!({"points":[[c - 1.0, 1], [2, c - 2.0]]}))["curves"][0].clone();
        run(&mut session, "sketch.finish", json!({}));
        run(&mut session, "solid.rib", json!({"sketch":"S","curves":[line],"thickness":t,"extend":true}));
        let (added, want) = (volume(&mut session) - before, t * (c * c / 2.0 - d * s - d * d / 2.0));
        assert!((added - want).abs() < 1e-2, "c {c}, u {u}, s {s}, d {d}, t {t}: {added} versus {want}");
        assert_eq!(session.model.state().bodies.len(), 1);
    }
}

/// The first of those ribs in a design saved by 0.76.0, which built it: opening it keeps the rib,
/// also where it is built again. The wall is 9 x 30 x 26 on a floor of 49 x 30 x 4, the hole
/// goes through its 9 mm.
#[test]
fn a_rib_over_a_hole_saved_by_0_76_0_is_still_there_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-over-a-hole-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let part = 49.0 * 30.0 * 4.0 + 9.0 * 30.0 * 26.0 - 81.0 * std::f64::consts::PI;
    let want = part + rib_over_a_hole_adds(20.0, 3.0, 3.0, true);
    // 0.76.0 met the hole's edge on the display mesh, up to 0.16 mm³ short.
    let saved = volume(&mut s);
    assert!((saved - want).abs() < 0.2, "saved {saved} versus {want}");
    let said = s.settle_recheck(true).join(" ");
    assert!((volume(&mut s) - want).abs() < 0.2, "{} versus {want}: {said}", volume(&mut s));
    if said.contains("Bracket came out differently") {
        // Kept as saved; undoing that shows the rib as it builds now.
        run(&mut s, "edit.undo", json!({}));
    } else {
        assert!(said.is_empty(), "{said}");
    }
    let built = volume(&mut s);
    assert!(rib_over_a_hole_fits(built, want, 3.0, 3.0), "built {built} versus {want}");
}

/// STL walls remain triangle-defined: x spans 0..20, the wall enters at -4
/// and leaves at -6 along the growth axis. A unit curve has four in-plane
/// intervals, giving overlap 2*(1/4)=0.5; normal growth overlaps t/2=1.
/// An unrelated STL must also leave exact-body probing available.
#[test]
fn ribs_and_webs_build_beside_and_onto_imported_mesh_bodies() {
    let dir = std::env::temp_dir().join(format!("solidcraft-rib-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for command in ["solid.rib", "solid.web"] {
        for normal in [false, true] {
            for onto_mesh in [false, true] {
                let stl = dir.join(format!("wall-{normal}-{onto_mesh}.stl"));
                let mut source = Session::default();
                let x = if onto_mesh { 0 } else { 100 };
                let corner = if normal { json!([x, -5, -6]) } else { json!([x, -6, -5]) };
                let size = if normal { [20, 10, 2] } else { [20, 2, 10] };
                run(&mut source, "solid.box", json!({"corner":corner,"length":size[0],"width":size[1],"height":size[2]}));
                run(&mut source, "file.export", json!({"path":stl}));
                let mut s = Session::default();
                run(&mut s, "file.insert_mesh", json!({"path":stl}));
                run(&mut s, "component.activate", json!({"component":"root"}));
                let x = if onto_mesh { 100 } else { 0 };
                let corner = if normal { json!([x, -5, -6]) } else { json!([x, -6, -5]) };
                run(&mut s, "solid.box", json!({"corner":corner,"length":20,"width":size[1],"height":size[2],"body_name":"Exact"}));
                run(&mut s, "sketch.create", json!({"plane":"XY","name":"RibSketch"}));
                run(&mut s, "sketch.line", json!({"points":[[9.5,0],[10.5,0]],"ids":["l1"]}));
                run(&mut s, "sketch.finish", json!({}));
                run(
                    &mut s,
                    command,
                    json!({"sketch":"RibSketch","curves":["l1"],"thickness":2,"direction":if normal { "normal" } else { "in_plane" }}),
                );
                assert!(s.model.state().bodies.iter().any(|b| b.body.is_mesh()));
                let state = s.model.state();
                let rib = state
                    .bodies
                    .iter()
                    .find(|b| {
                        !b.body.is_mesh() && b.body.exact_bounds().is_ok_and(|bb| if normal { bb.max.z.abs() < 1e-8 } else { bb.max.y.abs() < 1e-8 })
                    })
                    .expect("the rib built");
                // Short of x = 50 only the rib and the wall it meets: beside an imported wall
                // the unrelated box at x = 100 can be in the rib's body, and reaches -6.
                let mesh = rib.mesh();
                let end = mesh.positions.iter().filter(|p| p.x < 50.0).map(|p| if normal { p.z } else { p.y }).fold(f64::INFINITY, f64::min);
                // A join onto the exact wall includes its full depth. A mesh wall is kept
                // separately, so the new exact rib's end shows the overlap directly.
                let want = if !onto_mesh {
                    -6.0
                } else if normal {
                    -5.0
                } else {
                    -4.5
                };
                assert!((end - want).abs() < 1e-7, "normal={normal}, mesh={onto_mesh}: {end}");
            }
        }
    }
}

/// `fillet-numbered-split-rim-0.69.0.sc` was saved by SolidCraft 0.69.0: a Ø20 x 12 cylinder whose
/// top a groove at x = -4 splits, its rim at (8.66, 5) rounded r 0.5. The second groove cuts beside
/// the part, at x = 30. Moved to x = 4, it splits the top again and gives the pieces new numbers.
/// The fillet stays on the rim at its saved point, and the part is the one made at once with both
/// grooves (#34786).
#[test]
fn a_fillet_saved_by_0_69_0_on_a_numbered_piece_follows_an_edit_that_splits_the_face_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-numbered-split-rim-0.69.0.sc");
    let mut saved = Session::default();
    run(&mut saved, "doc.open", json!({"path": path}));
    run(&mut saved, "parameters.change", json!({"name": "g1", "expression": "4 mm"}));
    let errors: Vec<_> = saved.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");

    let mut fresh = Session::default();
    run(&mut fresh, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 10, "height": 12, "body_name": "B"}));
    run(&mut fresh, "sketch.create", json!({"plane": {"origin": [0, 30, 12], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "G"}));
    for x in [-4, 4] {
        run(&mut fresh, "sketch.circle.center", json!({"center": [x, 0], "radius": 1}));
    }
    run(&mut fresh, "sketch.finish", json!({}));
    run(&mut fresh, "solid.extrude", json!({"sketch": "G", "distance": 60, "operation": "cut", "targets": ["B"]}));
    let sharp = volume(&mut fresh);
    run(&mut fresh, "solid.fillet", json!({"edges": [[8.660254037844387, 5, 12]], "radius": 0.5, "tangent_chain": false, "body": "B"}));
    let (after, want) = (volume(&mut saved), volume(&mut fresh));
    assert!(sharp - want > 0.1, "the fillet takes material: {sharp} to {want}");
    assert!(rel(after, want) < 1e-9, "{after} against {want}");
}

/// An Emboss on a picked face keeps the name of the face's body, and a design file refuses a
/// name with a control character there. Body names took one (`Lid<TAB>Top`), so the design saved
/// with the emboss was refused ("this design would not open again"). A body name with a control
/// character is now refused where it is given; the design with the emboss saves.
#[test]
fn an_emboss_on_a_picked_face_leaves_a_design_that_saves() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    for name in ["Lid\tTop", "Lid\nTop", "Lid\u{7}"] {
        let e = s.execute("body.rename", &json!({"body": "Body1", "name": name})).unwrap_err().to_string();
        assert!(e.contains("control characters"), "{name:?}: {e}");
        let e =
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": name})).unwrap_err().to_string();
        assert!(e.contains("control characters"), "{name:?}: {e}");
        let e = s
            .execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_names": ["Ok", name]}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("control characters"), "{name:?}: {e}");
        // One name given as `body_names`, without a list.
        let e =
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_names": name})).unwrap_err().to_string();
        assert!(e.contains("control characters"), "{name:?}: {e}");
    }
    // A `body_name` takes at most the 128 characters `body.rename` gives: a longer one took no
    // sketch on its faces ("invalid configuration face target").
    let long = "é".repeat(129);
    let e = s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": long})).unwrap_err().to_string();
    assert!(e.contains("at most 128 characters"), "{e}");
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "é".repeat(128)}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [62, 2, 5]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.model.state().bodies.len(), 2, "only the box named in 128 characters was added");
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 10]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2, "face": [20, 15, 10]}));
    // Renamed after the emboss, which follows the rename: still refused, the design still saves.
    assert!(s.execute("body.rename", &json!({"body": "Body1", "name": "Lid\tTop"})).is_err());
    run(&mut s, "body.rename", json!({"body": "Body1", "name": "Lid Top"}));
    let file = s.design_container(solidcraft_io::DesignCompression::Fast, false, false).unwrap_or_else(|e| panic!("the design saves: {e}"));
    let reopened = solidcraft_io::read_design(&file).unwrap();
    let face = reopened.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } => Some(face.body.0.clone()),
        _ => None,
    });
    assert_eq!(face.as_deref(), Some("Lid Top"));
}

/// A body is given a name by the commands that make it and by `timeline.edit`, and `body.rename`
/// keeps a name without the spaces around it. A name with spaces (`  Lid  `) was kept as typed by
/// the first two: the browser showed it as `Lid`, a feature naming `Lid` found no body, and a second
/// body named ` Lid` looked the same. A blank name made a body of that name. Edit took a name with
/// a control character or over 128 characters that the commands refuse.
#[test]
fn body_names_are_kept_as_body_rename_keeps_them_by_the_commands_and_by_edit() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "  Lid  "}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0], "operation": "new", "body_name": "   "}));
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Lid", "Body1"], "spaces around a name are not part of it, and a blank one is no name");
    run(&mut s, "solid.move", json!({"bodies": ["Lid"], "translate": [0, 20, 0]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "a feature finds the body by the name the browser shows");
    run(&mut s, "timeline.edit", json!({"feature": "Box1", "set": {"body_names": ["  Plate  "]}}));
    assert_eq!(names(&s)[0], "Plate");
    for name in ["Lid\tTop", "Lid\nTop", "Lid\u{7}"] {
        let e = s.execute("timeline.edit", &json!({"feature": "Box1", "set": {"body_names": [name]}})).unwrap_err().to_string();
        assert!(e.contains("control characters"), "{name:?}: {e}");
    }
    let e = s.execute("timeline.edit", &json!({"feature": "Box1", "set": {"body_names": ["é".repeat(129)]}})).unwrap_err().to_string();
    assert!(e.contains("at most 128 characters"), "{e}");
    assert_eq!(names(&s)[0], "Plate", "a refused edit leaves the name");
}

/// A script that makes `" Lid "` and names it so again built before the name was trimmed: a given
/// name that no body has as written is looked up without its spaces, and the feature stores that.
#[test]
fn a_script_that_names_a_body_with_the_spaces_it_made_it_with_still_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": " Lid "}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "operation": "new", "body_name": " Pin "}));
    run(&mut s, "solid.move", json!({"bodies": [" Lid "], "translate": [0, 1, 0]}));
    run(&mut s, "solid.move", json!({"bodies": " Pin ", "translate": [0, 1, 0]}));
    run(&mut s, "timeline.edit", json!({"feature": "Move1", "set": {"bodies": [" Lid "]}}));
    run(&mut s, "solid.combine", json!({"target": " Lid ", "tools": [" Pin "], "operation": "join"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    run(&mut s, "body.rename", json!({"body": " Lid ", "name": "Cap"}));
    assert_eq!(s.model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Cap"]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let e = s.execute("solid.move", &json!({"bodies": [" Gone "], "translate": [0, 1, 0]})).unwrap_err().to_string();
    assert!(e.contains(" Gone "), "a name no body has is quoted as given: {e}");

    // `participants`, the plate lists and clearance pairs name bodies too.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 3, "body_name": " Base "}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 3, "height": 20, "operation": "new", "body_name": " Wall "}));
    run(&mut s, "solid.move", json!({"bodies": [" Wall "], "translate": [5, 20, 3]}));
    run(&mut s, "inspect.clearance", json!({"pairs": [[" Base ", " Wall "]]}));
    run(&mut s, "solid.tab_slot", json!({"tab_plates": [" Wall "], "slot_plates": [{"body": " Base "}]}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 3], "diameter": 2, "participants": [" Base "]}));
    // Queries and tables name bodies under keys of their own.
    run(&mut s, "inspect.clearance", json!({"bodies": [" Base "], "against": [" Wall "]}));
    run(&mut s, "inspect.interference", json!({"bodies": [" Base "], "against": [" Wall "], "exclude_pairs": [[" Base ", " Wall "]]}));
    run(&mut s, "config.configure", json!({"materials": [" Base "], "appearances": [" Wall "]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #26155: a 0.001 mm projected emboss or deboss on a planar face is shallower than geometric face
/// matching's tolerance (`size * 1e-4`), so without kernel lineage the letter caps steal the base
/// face's stem (`F1:+z`) and share its appearance. Keeping lineage names the surviving base face
/// exactly (`F1:+z`) and gives each embossed/debossed letter face its own `F<emboss>:face:<i>`
/// name, so face appearances stay independent and survive changing depth from 0.1 mm to 0.001 mm.
#[test]
fn shallow_projected_emboss_and_deboss_keep_distinct_face_names_and_appearances() {
    for mode in ["deboss", "emboss"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 30}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [2, 2, 30]}, "name": "Label"}));
        run(&mut s, "sketch.text", json!({"text": "FO", "at": [6, 11], "height": 8}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.emboss", json!({"sketch": "Label", "depth": 0.1, "mode": mode, "face": [2, 2, 30], "name": "Mark"}));
        let mark_id = s.doc.find_feature("Mark").unwrap().id;
        let expected_prefix = format!("F{mark_id}:face:");

        // Collect the base face and the two letter cap faces at 0.1 mm, paint them distinct
        // colours, then redefine depth down to 0.001 mm and verify names and appearances hold.
        let find_caps = |s: &mut Session, expected_z: f64| -> (Value, Vec<Value>) {
            let faces = run(s, "model.faces", json!({"body": "Body1"}))["faces"].as_array().unwrap().clone();
            let base = faces
                .iter()
                .find(|f| {
                    f["plane_normal"].as_array().is_some_and(|n| n[2].as_f64().unwrap_or(0.0) > 0.99)
                        && (f["point"][2].as_f64().unwrap() - 30.0).abs() < 1e-4
                        && f["area"].as_f64().unwrap_or(0.0) > 500.0
                })
                .expect("surviving top base face")
                .clone();
            let mut caps: Vec<Value> = faces
                .iter()
                .filter(|f| {
                    f["plane_normal"].as_array().is_some_and(|n| n[2].as_f64().unwrap_or(0.0) > 0.99)
                        && (f["point"][2].as_f64().unwrap() - expected_z).abs() < 1e-4
                })
                .cloned()
                .collect();
            caps.sort_by(|a, b| a["point"][0].as_f64().unwrap().total_cmp(&b["point"][0].as_f64().unwrap()));
            (base, caps)
        };
        let cap_z = |d: f64| if mode == "deboss" { 30.0 - d } else { 30.0 + d };

        let (base_deep, caps_deep) = find_caps(&mut s, cap_z(0.1));
        assert_eq!(caps_deep.len(), 2, "{mode} at 0.1 mm should have 2 letter caps: {caps_deep:?}");
        run(&mut s, "appearance.assign", json!({"faces": [base_deep["point"]], "color": [0, 0, 255]}));
        run(&mut s, "appearance.assign", json!({"faces": [caps_deep[0]["point"]], "color": [255, 0, 0]}));
        run(&mut s, "appearance.assign", json!({"faces": [caps_deep[1]["point"]], "color": [0, 255, 0]}));

        run(
            &mut s,
            "timeline.redefine",
            json!({"feature": "Mark", "command": "solid.emboss", "params": {"sketch": "Label", "depth": 0.001, "mode": mode, "face": [2, 2, 30]}}),
        );
        let (base_shallow, caps_shallow) = find_caps(&mut s, cap_z(0.001));
        assert_eq!(caps_shallow.len(), 2, "{mode} at 0.001 mm should have 2 letter caps: {caps_shallow:?}");
        let base_name = base_shallow["name"].as_str().unwrap();
        assert_eq!(solidcraft_doc::naming::strip_piece(base_name), "F1:+z", "{mode} base face name: {base_name}");
        assert_eq!(base_shallow["exact"], json!(true), "{mode} base face should be exact");
        for cap in &caps_shallow {
            let name = cap["name"].as_str().unwrap();
            assert!(name.starts_with(&expected_prefix), "{mode} cap stole base stem instead of {expected_prefix}*: {name}");
        }
        assert_ne!(caps_shallow[0]["name"], caps_shallow[1]["name"], "{mode} letters must have distinct names");

        let effective_color = |s: &mut Session, face_idx: u64| -> String {
            let chain = run(s, "appearance.chain", json!({"target": {"body": "Body1", "face": face_idx}}));
            chain["steps"][0]["look"]["color"].as_str().unwrap().to_string()
        };
        assert_eq!(effective_color(&mut s, base_shallow["index"].as_u64().unwrap()), "#0000ff", "{mode} base stayed blue");
        assert_eq!(effective_color(&mut s, caps_shallow[0]["index"].as_u64().unwrap()), "#ff0000", "{mode} first letter stayed red");
        assert_eq!(effective_color(&mut s, caps_shallow[1]["index"].as_u64().unwrap()), "#00ff00", "{mode} second letter stayed green");

        // Re-assigning the base face colour at 0.001 mm must not overwrite either letter.
        run(&mut s, "appearance.assign", json!({"faces": [base_shallow["point"]], "color": [255, 255, 0]}));
        assert_eq!(effective_color(&mut s, base_shallow["index"].as_u64().unwrap()), "#ffff00", "{mode} base updated to yellow");
        assert_eq!(effective_color(&mut s, caps_shallow[0]["index"].as_u64().unwrap()), "#ff0000", "{mode} first letter remained red");
        assert_eq!(effective_color(&mut s, caps_shallow[1]["index"].as_u64().unwrap()), "#00ff00", "{mode} second letter remained green");
    }
}

/// #26155: a 0.001 mm wrapped cylinder emboss or deboss (`emboss_cylinder_at`) builds its caps
/// with `FaceOrigin::Cap`, so `history_names` must also keep those caps distinct from the
/// surviving cylinder wall's exact name and appearance.
#[test]
fn shallow_cylinder_wrap_emboss_and_deboss_keep_distinct_face_names_and_appearances() {
    for mode in ["deboss", "emboss"] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 15, "height": 30, "body_name": "Drum"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [15, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Wrap"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 10], "p1": [3, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.emboss",
            json!({"sketch": "Wrap", "depth": 0.001, "mode": mode, "face": [15, 0, 15], "targets": ["Drum"], "name": "Badge"}),
        );
        let badge_id = s.doc.find_feature("Badge").unwrap().id;
        let expected_prefix = format!("F{badge_id}:face:");
        let expected_r = if mode == "deboss" { 14.999 } else { 15.001 };

        let faces = run(&mut s, "model.faces", json!({"body": "Drum"}))["faces"].as_array().unwrap().clone();
        let radius_of = |f: &Value| {
            let p = f["point"].as_array().unwrap();
            p[0].as_f64().unwrap().det_hypot(p[1].as_f64().unwrap())
        };
        let wall = faces.iter().find(|f| f["surface_type"] == "cylinder" && (radius_of(f) - 15.0).abs() < 2e-4).expect("surviving cylinder wall");
        let cap = faces
            .iter()
            .find(|f| f["surface_type"] == "cylinder" && (radius_of(f) - expected_r).abs() < 2e-4)
            .expect("embossed/debossed cylinder cap");

        let wall_name = wall["name"].as_str().unwrap();
        let cap_name = cap["name"].as_str().unwrap();
        assert_eq!(wall["exact"], json!(true), "{mode} cylinder wall should be exact");
        assert!(cap_name.starts_with(&expected_prefix), "{mode} cylinder cap stole wall stem {wall_name}: {cap_name}");
        assert_ne!(
            solidcraft_doc::naming::strip_piece(wall_name),
            solidcraft_doc::naming::strip_piece(cap_name),
            "{mode} wall and cap stems must differ"
        );

        run(&mut s, "appearance.assign", json!({"faces": [wall["point"]], "color": [0, 0, 255]}));
        run(&mut s, "appearance.assign", json!({"faces": [cap["point"]], "color": [255, 0, 0]}));
        let effective_color = |s: &mut Session, face_idx: u64| -> String {
            let chain = run(s, "appearance.chain", json!({"target": {"body": "Drum", "face": face_idx}}));
            chain["steps"][0]["look"]["color"].as_str().unwrap().to_string()
        };
        assert_eq!(effective_color(&mut s, wall["index"].as_u64().unwrap()), "#0000ff", "{mode} wall is blue");
        assert_eq!(effective_color(&mut s, cap["index"].as_u64().unwrap()), "#ff0000", "{mode} cap is red");
    }
}

#[test]
fn projected_emboss_on_a_full_revolve_changes_only_the_sketch_side() {
    use cad_values::Vec3;
    use solidcraft_kernel::PointClass;

    // The flat top keeps the spline wall clear of the revolve axis. The mark is 6 by 4 mm.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"Profile"}));
    run(&mut s, "sketch.spline.control_point", json!({"points":[[20,0],[20,20],[10,30],[5,30]]}));
    run(&mut s, "sketch.line", json!({"points":[[5,30],[0,30],[0,0],[20,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":"y","angle":"360 deg","operation":"new","body_name":"Dome"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,-60,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"Mark"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-3,8],"p1":[3,12]}));
    run(&mut s, "sketch.finish", json!({}));

    // At z = 10 the cubic has radius 19.08248 mm. Offsetting its meridian by 1 mm along
    // the outward unit normal gives radius 20.10069 mm at the same height.
    let points = [Vec3::new(0.0, -20.08, 10.0), Vec3::new(0.0, 19.5, 10.0), Vec3::new(0.0, -20.12, 10.0)];
    let classes = |s: &Session| s.model.state().body("Dome").unwrap().body.classify_points(&points).unwrap();
    assert_eq!(classes(&s), [PointClass::Outside; 3]);
    run(
        &mut s,
        "solid.emboss",
        json!({"sketch":"Mark","depth":1,"face":[12.790737518975714,-14.613635681307521,7.741993784911808],"targets":"Dome"}),
    );
    assert_eq!(classes(&s), [PointClass::Inside, PointClass::Outside, PointClass::Outside]);
    assert_eq!(s.model.state().body("Dome").unwrap().body.shell_count(), 1);
}

/// #34092: a turned barrel's side, an arc of radius 50 whose centre lies 30 past the axis, is read
/// as a torus with a negative ring radius (a lemon), where before it had no analytic surface. An
/// emboss of a 6 by 4 mm mark on it still takes the slab cropped under the mark (#21347), not the
/// whole side's offset: it builds one valid body, and the volume it adds is what it added before,
/// the part of the mark's prism between the side and its offset by 1 mm, the lemon of radius 51:
/// ∫∫ √(ρ₅₁(z)² - x²) - √(ρ₅₀(z)² - x²) over |x| ≤ 3, |z| ≤ 2, with ρₖ(z) = √(k² - z²) - 30.
#[test]
fn emboss_on_a_turned_barrels_side_adds_what_it_did_before_it_was_read_as_a_torus() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -15], [17.69696, -15]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [17.69696, -15], "through": [20, 0], "end": [17.69696, 15]}));
    run(&mut s, "sketch.line", json!({"points": [[17.69696, 15], [0, 15], [0, -15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Barrel"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -60, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Mark"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, -2], "p1": [3, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = body_volume(&s, "Barrel");
    run(&mut s, "solid.emboss", json!({"sketch": "Mark", "depth": 1, "face": [0, -20, 0], "targets": "Barrel"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let st = s.model.state();
    let barrel = &st.body("Barrel").unwrap().body;
    assert_eq!(barrel.shell_count(), 1);
    assert!(barrel.validity().is_empty(), "{:?}", barrel.validity());
    let added = body_volume(&s, "Barrel") - before;
    // ∫ √(a² - x²) dx over |x| ≤ 3, in closed form; Simpson's rule in z on 400 steps.
    let across = |a: f64| 3.0 * (a * a - 9.0).sqrt() + a * a * (3.0 / a).det_asin();
    let strip = |z: f64| across((51.0 * 51.0 - z * z).sqrt() - 30.0) - across((50.0 * 50.0 - z * z).sqrt() - 30.0);
    let n = 400;
    let h = 4.0 / f64::from(n);
    let want = (0..=n)
        .map(|i| {
            strip(-2.0 + h * f64::from(i))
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
        / 3.0;
    eprintln!("emboss on the barrel's side adds {added:.9} mm³; the closed form gives {want:.9}");
    assert!((added - want).abs() < 1e-5 * want, "added {added}, want {want}");
    // What main (1fd6504826) adds, where the side had no analytic surface.
    let on_main = 24.092952390;
    // The same to a part in ten million: offset across the whole side, it added 24.092961724,
    // 3.9e-7 more, so this tells the two paths apart.
    assert!((added - on_main).abs() <= 1e-7 * on_main, "added {added}, main added {on_main}");
}

#[test]
fn projected_emboss_keeps_a_tilted_profile_that_already_fit() {
    use cad_values::Vec3;
    use solidcraft_kernel::PointClass;

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"Profile"}));
    run(&mut s, "sketch.line", json!({"points":[[20,0],[10,30],[0,30],[0,0],[20,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":"y","angle":"360 deg","operation":"new","body_name":"Cone"}));
    let root = 17.0_f64.sqrt();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,-60,0],"x_dir":[1,0,0],"y_dir":[0,-1.0/root,4.0/root]},"name":"Mark"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-3,-11],"p1":[3,-8]}));
    run(&mut s, "sketch.finish", json!({}));

    // The tilt takes the mark over the lower rim on the picked side, but it fully crosses
    // the far wall. The whole slab separates the prism, so emboss already built both patches.
    // Both witnesses are between the original radius 20 - z/3 and its 1 mm normal offset.
    let points = [Vec3::new(0.0, -20.6, 0.4), Vec3::new(0.0, 17.0, 10.0)];
    let classes = |s: &Session| s.model.state().body("Cone").unwrap().body.classify_points(&points).unwrap();
    assert_eq!(classes(&s), [PointClass::Outside; 2]);
    run(&mut s, "solid.emboss", json!({"sketch":"Mark","depth":1,"face":[0,-52.0/3.0,8],"targets":"Cone"}));
    assert_eq!(classes(&s), [PointClass::Inside; 2]);
    assert_eq!(s.model.state().body("Cone").unwrap().body.shell_count(), 1);
}

/// #34357: a 90 degree pipe elbow (tube radius 25.4, bend radius 76.2) and a rectangle on a
/// plane square to its 45 degree line, across the bend's axis from it. Projected along the
/// sketch normal, the rectangle crosses the tube's inner side, then the outer side picked. Only
/// the outer side is raised. Without a Target Face the rectangle is raised from its sketch plane,
/// clear of the elbow, and the Emboss is refused rather than leave a separate plate.
#[test]
fn emboss_on_a_pipe_elbow_raises_only_the_picked_side() {
    use solidcraft_kernel::PointClass;

    let elbow = |w: f64, h: f64| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [-76.2, 0], "radius": 25.4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "Y", "angle": 90}));
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [106, 106]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Sketch2", "curve": "l1"}, "t": "0.76", "name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "P"}));
        let (x, y) = (w / 2.0, h / 2.0);
        run(&mut s, "sketch.line", json!({"points": [[-x, -y], [x, -y], [x, y], [-x, y]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    // 0.5 mm outside the inner side near the elbow's end, and 0.5 mm outside the outer side
    // under the profile's middle.
    let points = [Vec3::new(-50.231, 0.0, 2.633), Vec3::new(-72.2, 0.0, 72.2)];
    let classes = |s: &Session| s.model.state().body("Body1").unwrap().body.classify_points(&points).unwrap();
    // The added volume, integrated numerically: between the tube's radius and 1 mm out on the
    // outer side, under the rectangle laid along the sketch normal (30 x 60: as the issue measured).
    for (w, h, added) in [(45.0, 90.0, 5103.36), (30.0, 60.0, 1949.59)] {
        let mut s = elbow(w, h);
        let before = body_volume(&s, "Body1");
        assert_eq!(classes(&s), [PointClass::Outside; 2]);
        run(&mut s, "solid.emboss", json!({"sketch": "Sketch3", "depth": "1 mm", "face": [-71.84, 0, 71.84]}));
        assert_eq!(classes(&s), [PointClass::Outside, PointClass::Inside], "{w} x {h}");
        assert!(rel(body_volume(&s, "Body1") - before, added) < 2e-3, "{w} x {h}: {}", body_volume(&s, "Body1") - before);
        assert_eq!(s.model.state().body("Body1").unwrap().body.shell_count(), 1);

        let mut s = elbow(w, h);
        let e = s.execute("solid.emboss", &json!({"sketch": "Sketch3", "depth": "1 mm"})).unwrap_err().to_string();
        assert!(e.contains("doesn't touch `Body1`") && e.contains("Target Face"), "{w} x {h}: {e}");
        assert!(rel(body_volume(&s, "Body1"), before) < 1e-12);
    }
}

/// The volume over a sketch rectangle `[x0, x1] x [y0, y1]` (sketch normal +z) between two
/// heights of a closed face, `top(x, y) - bottom(x, y)`, by the midpoint rule on an n x n grid.
fn volume_between(x: [f64; 2], y: [f64; 2], n: usize, gap: impl Fn(f64, f64) -> f64) -> f64 {
    let (dx, dy) = ((x[1] - x[0]) / n as f64, (y[1] - y[0]) / n as f64);
    (0..n * n).map(|k| gap(x[0] + dx * ((k % n) as f64 + 0.5), y[0] + dy * ((k / n) as f64 + 0.5))).sum::<f64>() * dx * dy
}

#[test]
fn emboss_and_deboss_on_a_whole_sphere_or_torus_face_follow_it() {
    // #23220: a sphere's and a torus's one face closes on itself, so its offset copy is a closed
    // solid, which thicken takes as it does an open sheet. The profile, projected along the sketch
    // normal, raises or sinks only the picked side.
    use cad_values::Vec3;
    use solidcraft_kernel::PointClass;
    let d = 0.5;
    let shell = |r0: f64, r1: f64| move |rho2: f64| (r1 * r1 - rho2).max(0.0).sqrt() - (r0 * r0 - rho2).max(0.0).sqrt();
    // Sphere r = 20, an 8 x 8 square over its top pole.
    for (mode, sign) in [("emboss", 1.0), ("deboss", -1.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"radius": 20, "body_name": "Ball"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -4], "p1": [4, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = body_volume(&s, "Ball");
        run(&mut s, "solid.emboss", json!({"sketch": "S", "depth": d, "mode": mode, "face": [0, 0, 20], "targets": ["Ball"]}));
        let change = (body_volume(&s, "Ball") - before) * sign;
        let (r0, r1) = if sign > 0.0 { (20.0, 20.0 + d) } else { (20.0 - d, 20.0) };
        let want = volume_between([-4.0, 4.0], [-4.0, 4.0], 400, |x, y| shell(r0, r1)(x * x + y * y));
        // Projected along z, the shell is a little thicker than d away from the pole.
        assert!(rel(change, want) < 1e-3 && change > 64.0 * d && change < 64.0 * d * 1.05, "{mode}: {change} vs {want}");
        let state = s.model.state();
        let body = &state.body("Ball").unwrap().body;
        assert!(body.validity().is_empty() && body.shell_count() == 1, "{mode}");
        // The top follows the sphere: at the square's corner, halfway through the depth along the
        // radius is changed, but a flat top at the pole's height would reach past r + d there.
        // The far side of the ball is untouched.
        let corner = Vec3::new(3.9, 3.9, 0.0);
        let at_radius = |r: f64| corner + Vec3::new(0.0, 0.0, (r * r - corner.dot(corner)).sqrt());
        let points =
            [at_radius(20.0 + sign * d / 2.0), at_radius(20.0 + d * 1.5), Vec3::new(0.0, 0.0, -20.0 - d / 2.0), Vec3::new(0.0, 0.0, -20.0 + d / 2.0)];
        let inside = if sign > 0.0 { PointClass::Inside } else { PointClass::Outside };
        assert_eq!(body.classify_points(&points).unwrap(), [inside, PointClass::Outside, PointClass::Outside, PointClass::Inside], "{mode}");
    }
    // Text: "Hello" on the sphere changes about its area times the depth (the same text embossed
    // on a flat top), a little more as the shell slopes away from the pole.
    let text = |s: &mut Session, z: f64| {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "T"}));
        run(s, "sketch.text", json!({"text": "Hello", "at": [-8, -2], "height": 5}));
        run(s, "sketch.finish", json!({}));
    };
    let mut flat = Session::default();
    run(&mut flat, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    text(&mut flat, 10.0);
    let plate = body_volume(&flat, "Plate");
    run(&mut flat, "solid.emboss", json!({"sketch": "T", "profiles": "all", "depth": d, "face": [0, 0, 10], "targets": ["Plate"]}));
    let area_depth = body_volume(&flat, "Plate") - plate;
    assert!(area_depth > 0.0);
    for (mode, sign) in [("emboss", 1.0), ("deboss", -1.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"radius": 20, "body_name": "Ball"}));
        text(&mut s, 20.0);
        let before = body_volume(&s, "Ball");
        run(&mut s, "solid.emboss", json!({"sketch": "T", "profiles": "all", "depth": d, "mode": mode, "face": [0, 0, 20], "targets": ["Ball"]}));
        let ratio = (body_volume(&s, "Ball") - before) * sign / area_depth;
        assert!((1.0..1.12).contains(&ratio), "{mode}: {ratio}");
        let state = s.model.state();
        let body = &state.body("Ball").unwrap().body;
        assert!(body.validity().is_empty() && body.shell_count() == 1, "{mode}");
    }
    // Torus 20 / 6, a 6 x 4 rectangle over the top of its tube at x = 20, 1 deep.
    for (mode, sign) in [("emboss", 1.0), ("deboss", -1.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"major": 20, "minor": 6, "body_name": "Ring"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 6], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, -2], "p1": [3, 2]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = body_volume(&s, "Ring");
        run(&mut s, "solid.emboss", json!({"sketch": "S", "depth": 1, "mode": mode, "face": [20, 0, 6], "targets": ["Ring"]}));
        let change = (body_volume(&s, "Ring") - before) * sign;
        let (r0, r1) = if sign > 0.0 { (6.0, 7.0) } else { (5.0, 6.0) };
        let want = volume_between([17.0, 23.0], [-2.0, 2.0], 400, |x, y| {
            let u = (x * x + y * y).sqrt() - 20.0;
            shell(r0, r1)(u * u)
        });
        assert!(rel(change, want) < 1e-3 && change > 24.0, "{mode}: {change} vs {want}");
        let state = s.model.state();
        let body = &state.body("Ring").unwrap().body;
        assert!(body.validity().is_empty() && body.shell_count() == 1, "{mode}");
        // At x = 22.9 the tube's top is at z = 5.19: the raised or sunk top follows it down.
        let z = |r: f64| (r * r - 2.9 * 2.9_f64).sqrt();
        let points = [Vec3::new(22.9, 0.0, z(6.0 + sign * 0.5)), Vec3::new(22.9, 0.0, 6.5), Vec3::new(20.0, 0.0, -6.5)];
        let inside = if sign > 0.0 { PointClass::Inside } else { PointClass::Outside };
        assert_eq!(body.classify_points(&points).unwrap(), [inside, PointClass::Outside, PointClass::Outside], "{mode}");
    }
}

#[test]
fn overlapping_text_glyphs_deboss_and_emboss() {
    // #20422: negative letter_spacing crosses curved glyph outlines, leaving vertical self-touching
    // polynomial spline edges across sequential profile booleans. Both with and without an explicit
    // face pick, deboss and emboss build one valid closed body with equal removed/added volume.
    let box_vol = 115.0 * 17.5 * 10.0;
    for face in [Some([0.0, -8.75, 5.0]), None] {
        let mut vols = [0.0; 2];
        for (i, mode) in ["deboss", "emboss"].into_iter().enumerate() {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 115, "width": 17.5, "height": 10, "corner": [-57.5, -8.75, 0], "body_name": "Plate"}));
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -8.75, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Text"}));
            run(&mut s, "sketch.text", json!({"text": "te", "at": [0, 2], "height": 5, "align": "center", "letter_spacing": -1.2}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = json!({"sketch": "Text", "depth": "1.2", "mode": mode});
            if let Some(f) = face {
                params["face"] = json!(f);
            }
            run(&mut s, "solid.emboss", params);
            assert_eq!(measure(&mut s)["body_count"], 1, "{mode} {face:?}");
            let state = s.model.state();
            let body = &state.body("Plate").unwrap().body;
            assert!(body.validity().is_empty(), "{mode} {face:?}: {:?}", body.validity());
            assert_eq!(body.shell_count(), 1, "{mode} {face:?}");
            drop(state);
            vols[i] = volume(&mut s);
        }
        let removed = box_vol - vols[0];
        let added = vols[1] - box_vol;
        assert!(removed > 0.0, "{face:?}: removed={removed}");
        assert!(rel(removed, added) < 1e-6, "{face:?}: removed={removed} added={added}");
    }
}

#[test]
fn emboss_on_a_face_refuses_a_profile_off_it_and_leaves_the_design() {
    // Two squares over a 40 x 40 top, one of them beside it: the emboss is refused as a whole
    // rather than raising one square and leaving the other out.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Marks"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [15, 15]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 10], "p1": [55, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let saved = s.doc.to_json();
    let v = volume(&mut s);
    let e = s.execute("solid.emboss", &json!({"sketch": "Marks", "profiles": "all", "depth": 1, "face": [20, 20, 20]})).unwrap_err().to_string();
    assert!(e.contains("not fitting the selected target face") && e.contains("(profile 2 of 2 lies off it: a profile at (52.5, 12.5))"), "{e}");
    assert_eq!(s.doc.to_json(), saved);
    assert_eq!(volume(&mut s), v);
}

/// #38825: a refused emboss names the text whose letters lie off the face, once, and where it
/// stands in its sketch, also when the emboss moves the profiles.
#[test]
fn emboss_names_the_text_that_lies_off_the_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 2, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 10, 0], "diameter": 6, "height": 2, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "T"}));
    run(&mut s, "sketch.text", json!({"text": "AB", "at": [3, 8], "height": 3}));
    run(&mut s, "sketch.text", json!({"text": "CD", "at": [27, 8], "height": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let ask = json!({"sketch": "T", "depth": 0.3, "mode": "deboss", "face": [1, 1, 2]});
    let e = s.execute("solid.emboss", &ask).unwrap_err().to_string();
    assert!(e.contains(r#"(profiles 3 and 4 of 4 lie off it: text "CD" at (27, 8))"#), "{e}");
    let mut moved = ask;
    moved["offset_y"] = json!(1);
    let e = s.execute("solid.emboss", &moved).unwrap_err().to_string();
    assert!(e.contains(r#"off it: text "CD" at (27, 8))"#), "{e}");
}

/// A sketch `Marks` on `plane` with the closed `outlines`, and the refusal of an emboss at `face` of
/// the profiles at the points `picks`, moved by `offset_x`.
fn refused_marks(s: &mut Session, plane: Value, outlines: &[Vec<[i32; 2]>], picks: &[[f64; 2]], face: [i32; 3], offset_x: f64) -> String {
    run(s, "sketch.create", json!({"plane": plane, "name": "Marks"}));
    for outline in outlines {
        let closed: Vec<[i32; 2]> = outline.iter().chain(outline.first()).copied().collect();
        run(s, "sketch.line", json!({ "points": closed }));
    }
    run(s, "sketch.finish", json!({}));
    let picks: Vec<Value> = picks.iter().map(|p| json!({ "point": p })).collect();
    let ask = json!({"sketch": "Marks", "profiles": picks, "depth": 0.5, "face": face, "offset_x": offset_x});
    s.execute("solid.emboss", &ask).unwrap_err().to_string()
}

fn corners([x0, y0, x1, y1]: [i32; 4]) -> Vec<[i32; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// #38830 review: where profiles that share an edge are joined and lie off the face, the refusal
/// names those two and not a third that fits, though it lies in the box round them. On a 7 x 7 plate
/// with a square at (5.5, 5.5) that fits: two bars that make an L round the plate; a ring round it
/// and an L, whose centres lie outside themselves, each with a bar at its side.
#[test]
fn emboss_names_only_the_joined_profiles_that_lie_off_the_face() {
    let fits = corners([5, 5, 6, 6]);
    let l = vec![[-3, -3], [10, -3], [10, -1], [-1, -1], [-1, 10], [-3, 10]];
    // The L is two bars of areas 26 and 22 with their middles at (3.5, -2) and (-2, 4.5).
    let l_at = format!("({:.6}, {:.6})", (26.0 * 3.5 - 22.0 * 2.0) / 48.0, (22.0 * 4.5 - 26.0 * 2.0) / 48.0);
    let ring = [corners([-5, -5, 12, 12]), corners([-2, -2, 9, 9])];
    for (outlines, picks, named) in [
        (vec![corners([-3, -3, 10, -1]), corners([-3, -1, -1, 10])], [[0.0, -2.0], [-2.0, 5.0]], ["(3.5, -2)", "(-2, 4.5)"]),
        ([&ring[..], &[corners([12, 0, 15, 3])]].concat(), [[-4.0, 0.0], [13.5, 1.5]], ["(3.5, 3.5)", "(13.5, 1.5)"]),
        (vec![l, corners([-6, -3, -3, 0])], [[0.0, -2.0], [-4.5, -1.5]], [l_at.as_str(), "(-4.5, -1.5)"]),
    ] {
        for offset_x in [0.0, 0.5] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 7, "width": 7, "height": 2, "body_name": "Plate"}));
            let outlines = [outlines.clone(), vec![fits.clone()]].concat();
            let top = json!({"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
            let e = refused_marks(&mut s, top, &outlines, &[picks[0], picks[1], [5.5, 5.5]], [1, 1, 2], offset_x);
            assert!(e.contains("(profile 1 of 2 lies off it: "), "{e}");
            for at in named {
                assert!(e.contains(&format!("a profile at {at}")), "{at}, moved {offset_x}: {e}");
            }
            assert_eq!(e.matches("a profile at").count(), 2, "moved {offset_x}: {e}");
        }
    }
}

/// #38830 review: on a cylinder's wall too every profile off it is named, and one between them that
/// fits is not. A rod of radius 20, 40 high, and squares 10 off its side above, on and below it.
#[test]
fn emboss_on_a_cylinder_names_every_profile_off_its_wall() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "diameter": 40, "height": 40, "body_name": "Rod"}));
    let side = json!({"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    let marks = [corners([-3, 50, 3, 55]), corners([-3, 10, 3, 15]), corners([-3, -20, 3, -15])];
    let e = refused_marks(&mut s, side, &marks, &[[0.0, 52.0], [0.0, 12.0], [0.0, -17.0]], [0, -20, 20], 0.0);
    assert!(e.contains(" of 3 lie off it: ") && e.contains("a profile at (0, 52.5)") && e.contains("a profile at (0, -17.5)"), "{e}");
    assert_eq!(e.matches("a profile at").count(), 2, "{e}");
}

/// The point an Emboss feature saved for its face.
fn saved_emboss_face(s: &Session, name: &str) -> cad_values::Vec3 {
    match s.doc.find_feature(name).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. }) => *face.at,
        other => panic!("{name} saved no face: {other:?}"),
    }
}

#[test]
fn emboss_on_a_tangent_ring_refused_by_the_round_under_the_text_says_why() {
    // #21423: text that runs past the top of the back half cylinder of a slot-shaped side. With a
    // flat side picked, the round under the text is the face it would go on, and it refuses the
    // text; the refusal gives the round's reason, not only that the text is not fitting the flat
    // side. With the round picked the round's own refusal is kept as it was.
    for (face, picked_elsewhere) in [([10.0, 0.0, 6.0], true), ([0.0, 25.0, 6.0], false)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 12, "center": [0, 0, 6], "body_name": "b"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, -15, 0], "operation": "join", "targets": ["b"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, 15, 0], "operation": "join", "targets": ["b"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 25, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Back"}));
        run(&mut s, "sketch.text", json!({"text": "D", "at": [-4, 9], "height": 5}));
        run(&mut s, "sketch.finish", json!({}));
        let saved = s.doc.to_json();
        let before = volume(&mut s);
        let e = s
            .execute("solid.emboss", &json!({"sketch": "Back", "depth": "0.2 mm", "targets": ["b"], "face": face, "name": "E"}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("runs past an end face of the cylindrical wall"), "{face:?}: {e}");
        assert_eq!(e.contains("not on the picked face"), picked_elsewhere, "{face:?}: {e}");
        // An error of another kind, here a parameter's, is kept as it is.
        let e = s
            .execute("solid.emboss", &json!({"sketch": "Back", "depth": "0.2 mm", "targets": ["b"], "face": face, "touching": "invalid"}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("`touching` must be") && !e.contains("not on the picked face"), "{face:?}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{face:?}");
        assert_eq!(volume(&mut s), before, "{face:?}");
    }
}

#[test]
fn a_deboss_reaching_the_edge_of_a_cylinder_wall_cuts_its_notch() {
    // #32011: a sunk profile that runs onto or past the wall face's ends, or a partial wall's
    // side, is cut from the body as its wrapped cavity, as a deboss on a planar face is: 6 mm round
    // the wall of radius 20 is 0.3 rad, so 1 mm deep the notch is 0.5 * 0.3 * (20² - 19²) per mm
    // of height. Raised, a profile past the end is still refused.
    let notch = |height: f64| 0.5 * 0.3 * (400.0 - 361.0) * height;
    // A whole cylinder, the profile from its bottom end (or past it) up to 7 mm.
    for bottom in [0.0, -2.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [0, 0, 0], "axis": [0, 0, 1], "body_name": "C"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 5], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[-3, bottom - 5.0], [3, bottom - 5.0], [3, 2], [-3, 2]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        if bottom < 0.0 {
            let raised = s.execute("solid.emboss", &json!({"sketch": "S", "depth": 1, "face": [20, 0, 5]})).unwrap_err().to_string();
            assert!(raised.contains("past an end face"), "{raised}");
        }
        run(&mut s, "solid.emboss", json!({"sketch": "S", "depth": 1, "mode": "deboss", "face": [20, 0, 5]}));
        assert!((before - volume(&mut s) - notch(7.0)).abs() < 1e-6, "bottom {bottom}: {} vs {}", before - volume(&mut s), notch(7.0));
        assert!(s.world_state().unwrap().bodies.iter().all(|b| b.body.validity().is_empty()));
    }
    // A second profile wholly past the end would cut nothing: the deboss is refused, not built
    // without it.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "base": [0, 0, 0], "axis": [0, 0, 1], "body_name": "C"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 5], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-3, -3], [3, -3], [3, -1], [-3, -1]], "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[-3, 7], [3, 7], [3, 9], [-3, 9]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.emboss", &json!({"sketch": "S", "depth": 1, "mode": "deboss", "face": [20, 0, 3]})).unwrap_err().to_string();
    assert!(e.contains("lies off the cylindrical face"), "{e}");
    // The issue's notch: a half cylinder's corner, the whole height of its round wall, from 6 mm
    // round from its side line to that line (or 2 mm past it, where there is no body to cut).
    for past in [0.0, 2.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [0, 0, 0], "axis": [0, 0, 1], "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 60, "corner": [-20, 0, 0], "operation": "intersect", "targets": ["A"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 30], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
        let side = 10.0 * std::f64::consts::PI;
        run(&mut s, "sketch.line", json!({"points": [[side - 6.0, -30], [side + past, -30], [side + past, 30], [side - 6.0, 30]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        run(&mut s, "solid.emboss", json!({"sketch": "S", "depth": 1, "mode": "deboss", "face": [0, 20, 30]}));
        assert!((before - volume(&mut s) - notch(60.0)).abs() < 1e-6, "past {past}: {} vs {}", before - volume(&mut s), notch(60.0));
        assert!(s.world_state().unwrap().bodies.iter().all(|b| b.body.validity().is_empty()));
    }
    // The issue's own profile is a triangle on the side line and an end, its third side slanted
    // (a fitted edge): a wrapped area A sunk 1 mm takes A * (20² - 19²) / (2 * 20).
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [0, 0, 0], "axis": [0, 0, 1], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 60, "corner": [-20, 0, 0], "operation": "intersect", "targets": ["A"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 30], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    let side = 10.0 * std::f64::consts::PI;
    run(&mut s, "sketch.line", json!({"points": [[side, -30], [side, 30], [side - 6.0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.emboss", json!({"sketch": "S", "depth": 1, "mode": "deboss", "face": [0, 20, 30]}));
    let want = 180.0 * 39.0 / 40.0;
    assert!((before - volume(&mut s) - want).abs() < 1e-3, "triangle: {} vs {want}", before - volume(&mut s));
    assert!(s.world_state().unwrap().bodies.iter().all(|b| b.body.validity().is_empty()));
}

#[test]
fn emboss_on_a_face_picked_elsewhere_on_a_tangent_ring_takes_the_face_under_the_text() {
    // #22845: a slot-shaped side (two half cylinders joined by two flat sides, all tangent) is one
    // smooth ring. Text on the back half cylinder, with the face picked on the back wall, on a
    // flat side or on the front wall across the part, embosses the same: onto the ring's face
    // under the text.
    let mut vols = Vec::new();
    for face in [[0.0, 25.0, 6.0], [10.0, 0.0, 6.0], [0.0, -25.0, 6.0]] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 12, "center": [0, 0, 6], "body_name": "b"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, -15, 0], "operation": "join", "targets": ["b"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, 15, 0], "operation": "join", "targets": ["b"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 25, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Back"}));
        run(&mut s, "sketch.text", json!({"text": "CD", "at": [-4, 4], "height": 5}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        let done = s.execute("solid.emboss", &json!({"sketch": "Back", "depth": "0.2 mm", "targets": ["b"], "face": face, "name": "E"}));
        assert!(done.is_ok(), "{face:?}: {:?}", done.err().map(|e| e.to_string()));
        assert_eq!(measure(&mut s)["body_count"], 1, "{face:?}");
        // The saved face is the back half cylinder under the text (axis x = 0, y = 15, radius
        // 10), not the front one, which has the same radius and would give the same volume.
        let at = saved_emboss_face(&s, "E");
        assert!(((at.x * at.x + (at.y - 15.0).det_powi(2)).sqrt() - 10.0).abs() < 1e-9 && at.y > 15.0 + 1e-6, "{face:?}: saved {at:?}");
        let state = s.model.state();
        let body = &state.body("b").unwrap().body;
        assert!(body.validity().is_empty(), "{face:?}: {:?}", body.validity());
        drop(state);
        let after = volume(&mut s);
        assert!(after > before, "{face:?}: {before} -> {after}");
        vols.push(after);
    }
    for v in &vols[1..] {
        assert!(rel(*v, vols[0]) < 1e-9, "{vols:?}");
    }
    // The top meets the ring at sharp edges: it is off the ring, so a pick there is not moved
    // onto the wall, and is refused as before.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 12, "center": [0, 0, 6], "body_name": "b"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, -15, 0], "operation": "join", "targets": ["b"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, 15, 0], "operation": "join", "targets": ["b"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 25, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Back"}));
    run(&mut s, "sketch.text", json!({"text": "CD", "at": [-4, 4], "height": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let refused = s.execute("solid.emboss", &json!({"sketch": "Back", "depth": "0.2 mm", "targets": ["b"], "face": [0, 0, 12]}));
    assert!(refused.is_err(), "a pick off the ring is refused");
}

#[test]
fn emboss_on_a_round_of_a_tangent_ring_takes_the_flat_side_the_text_lies_on() {
    // #22845: text drawn on a flat side of a slot-shaped part, with the face picked on either half
    // cylinder of its ring, is raised from the flat side, as with the flat side picked.
    let mut vols = Vec::new();
    for face in [[10.0, 0.0, 6.0], [0.0, 25.0, 6.0], [0.0, -25.0, 6.0]] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 12, "center": [0, 0, 6], "body_name": "b"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, -15, 0], "operation": "join", "targets": ["b"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, 15, 0], "operation": "join", "targets": ["b"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Side"}));
        run(&mut s, "sketch.text", json!({"text": "CD", "at": [-4, 4], "height": 5}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        let done = s.execute("solid.emboss", &json!({"sketch": "Side", "depth": "0.2 mm", "targets": ["b"], "face": face, "name": "E"}));
        assert!(done.is_ok(), "{face:?}: {:?}", done.err().map(|e| e.to_string()));
        assert_eq!(measure(&mut s)["body_count"], 1, "{face:?}");
        // The saved face is the flat side at x = 10 the text lies on, not either half cylinder.
        let at = saved_emboss_face(&s, "E");
        assert!((at.x - 10.0).abs() < 1e-9 && at.y.abs() <= 15.0, "{face:?}: saved {at:?}");
        let state = s.model.state();
        let body = &state.body("b").unwrap().body;
        assert!(body.validity().is_empty(), "{face:?}: {:?}", body.validity());
        drop(state);
        let after = volume(&mut s);
        assert!(after > before, "{face:?}: {before} -> {after}");
        vols.push(after);
    }
    for v in &vols[1..] {
        assert!(rel(*v, vols[0]) < 1e-9, "{vols:?}");
    }
}

#[test]
fn emboss_with_no_face_raises_a_profile_on_a_flat_top_with_rounded_edges() {
    // #21195: the rounded top edges are cylinders touching the sketch's plane. A profile within
    // their reach (here 3 mm from the round's tangent line) was sent to the cylinder wrap and
    // refused, though it lies on the flat top. It is raised from that face, as with a face picked.
    for face in [None, Some([0.0, 0.0, 10.0])] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 20, 10], [0, -20, 10], [30, 0, 10], [-30, 0, 10]], "radius": 2}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Label"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -15], "p1": [10, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        let mut params = json!({"sketch": "Label", "depth": 1});
        if let Some(f) = face {
            params["face"] = json!(f);
        }
        run(&mut s, "solid.emboss", params);
        assert!(rel(volume(&mut s) - before, 600.0) < 1e-6, "{face:?}: {}", volume(&mut s) - before);
    }
}

#[test]
fn emboss_with_no_face_carries_a_profile_off_a_flat_top_round_the_side_beside_it() {
    // #21420: a D-shaped part, its flat top running smoothly into a half round of radius 10 at
    // x = 20. A 15 x 8 mm profile on the top, its last 5 mm past x = 20, was raised as a flat block
    // of 120 mm³ hanging past the curve.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "center": [0, 0, 10], "body_name": "D"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [20, -10, 10], "axis": "Y", "operation": "join", "targets": ["D"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Label"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -4], "p1": [25, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.emboss", json!({"sketch": "Label", "depth": 1}));
    // 10 x 8 x 1 on the top, and 5 x 8 round the side: 40 * (11^2 - 10^2) / (2 * 10).
    let added = volume(&mut s) - before;
    assert!((added - 122.0).abs() < 1e-6, "{added}");
    assert!(s.model.state().body("D").unwrap().body.validity().is_empty());
    // Where the block's end stood off the curve there is nothing now.
    assert!(!in_body(&s, "D", [24.9, 0.0, 20.9]));

    // Sunk, the same profile is still cut straight down from the top: 10 x 8 x 1, and past x = 20
    // what lies between z = 19 and the round, sqrt(100 - u^2) - 9 high at u from the seam, until
    // the round drops under z = 19 at u = sqrt(19).
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - before).abs() < 1e-9);
    run(&mut s, "solid.emboss", json!({"sketch": "Label", "depth": 1, "mode": "deboss"}));
    let end = 19f64.sqrt();
    let under = 0.5 * (end * 9.0 + 100.0 * (end / 10.0).det_asin()) - 9.0 * end;
    let sunk = before - volume(&mut s);
    assert!((sunk - 8.0 * (10.0 + under)).abs() < 1e-6, "{sunk}");

    // Where no single round can take the profile it is raised flat, as before, and the warning says
    // that part of it stands off. Round at both ends, and the profile past both: 36 x 4 x 1.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 12, "center": [0, 0, 6], "body_name": "b"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, -15, 0], "operation": "join", "targets": ["b"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [0, 15, 0], "operation": "join", "targets": ["b"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Side"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-18, 4], "p1": [18, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    let reply = run(&mut s, "solid.emboss", json!({"sketch": "Side", "depth": 1}));
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("stands off `b`")), "{reply}");
    assert!((volume(&mut s) - before - 144.0).abs() < 1e-6);
}

#[test]
fn emboss_with_no_face_raises_what_no_round_can_take_flat_and_says_so() {
    // #21420: a profile that runs off a flat face over a round that cannot take it keeps the flat pad.
    let top = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let raise = |s: &mut Session, pad: &str, z: f64, p0: [f64; 2], p1: [f64; 2]| {
        run(s, "sketch.create", json!({"plane": top(z), "name": pad}));
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(s, "sketch.finish", json!({}));
        let before = volume(s);
        let reply = run(s, "solid.emboss", json!({"sketch": pad, "depth": 1}));
        let added = volume(s) - before;
        run(s, "edit.undo", json!({}));
        (added, reply["warning"].as_str().unwrap_or_default().to_string())
    };
    // The whole top of a plate, its top edges rounded at 2 mm: two of them, or all four, which meet
    // at the corners. The pad is the plate's full size, 60 x 40.
    let ends = [[30, 0, 10], [-30, 0, 10]];
    let all = [[30, 0, 10], [-30, 0, 10], [0, 20, 10], [0, -20, 10]];
    for edges in [&ends[..], &all[..]] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 2}));
        let (added, warning) = raise(&mut s, "Whole", 10.0, [-30.0, -20.0], [30.0, 20.0]);
        assert!((added - 2400.0).abs() < 1e-6, "{} edges: {added}", edges.len());
        assert!(warning.contains("stands off `Plate`"), "{} edges: {warning}", edges.len());
        // On the flat top alone nothing stands off, and nothing is said.
        let (added, warning) = raise(&mut s, "Inside", 10.0, [-20.0, -10.0], [20.0, 10.0]);
        assert!((added - 800.0).abs() < 1e-6 && warning.is_empty(), "{} edges: {added}, {warning}", edges.len());
    }
    // A quarter round of radius 2 that ends in a sharp edge, 3.14 mm round. A label 4 mm past the
    // flat face would run past that edge: 14 x 8 x 1 flat. One 3 mm past it goes round:
    // 10 x 8 on the top and 24 * (3^2 - 2^2) / (2 * 2) on the round.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 2, "center": [0, 0, 1], "body_name": "D"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 20, "base": [20, -10, 0], "axis": "Y", "operation": "join", "targets": ["D"]}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10, "center": [0, 0, -5], "operation": "cut", "targets": ["D"]}));
    let (added, warning) = raise(&mut s, "Past", 2.0, [10.0, -4.0], [24.0, 4.0]);
    assert!((added - 112.0).abs() < 1e-6, "{added}");
    assert!(warning.contains("stands off `D`"), "{warning}");
    let (added, warning) = raise(&mut s, "Round", 2.0, [10.0, -4.0], [23.0, 4.0]);
    assert!((added - 110.0).abs() < 1e-6 && warning.is_empty(), "{added}, {warning}");
}

#[test]
fn emboss_with_no_face_raises_a_profile_on_a_pocket_floor_with_rounded_inside_corners() {
    // #21195: the same refusal on a pocket's floor, whose edges are rounded on the inside: those
    // rounds are cylinders touching the floor's plane from above. The profile lies on the floor.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "center": [0, 0, 10], "body_name": "Tray"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 24, "height": 20, "center": [0, 0, 20], "operation": "cut", "targets": ["Tray"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 12, 10], [0, -12, 10], [20, 0, 10], [-20, 0, 10]], "radius": 2}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Label"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-8, -6], "p1": [8, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.emboss", json!({"sketch": "Label", "depth": 1}));
    assert!(rel(volume(&mut s) - before, 16.0 * 12.0) < 1e-6, "{}", volume(&mut s) - before);
}

#[test]
fn emboss_on_a_picked_round_with_the_profile_on_the_flat_top_beside_it_takes_the_top() {
    // #21195 refused a round picked as the target with the profile on the flat top beside it: a
    // projection onto the round could not check the profile against that round's corners and
    // left a stray sliver. The round and the top are one tangent ring, so the pick stands for the
    // ring and the profile is raised from the top it lies on, as with the top picked (#22845);
    // nothing is projected onto the round.
    let round = [0.0, 18.0 + std::f64::consts::FRAC_1_SQRT_2 * 2.0, 8.0 + std::f64::consts::FRAC_1_SQRT_2 * 2.0];
    let mut vols = Vec::new();
    for face in [[0.0, 0.0, 10.0], round] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 20, 10], [0, -20, 10], [30, 0, 10], [-30, 0, 10]], "radius": 2}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Label"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -15], "p1": [10, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        let done = s.execute("solid.emboss", &json!({"sketch": "Label", "depth": 1, "face": face}));
        assert!(done.is_ok(), "{face:?}: {:?}", done.err().map(|e| e.to_string()));
        assert_eq!(measure(&mut s)["body_count"], 1, "{face:?}");
        let state = s.model.state();
        let body = &state.body("Plate").unwrap().body;
        assert!(body.validity().is_empty(), "{face:?}: {:?}", body.validity());
        drop(state);
        let after = volume(&mut s);
        // The 20 x 30 mm profile raised 1 mm, and no sliver beside it.
        assert!(rel(after - before, 600.0) < 1e-6, "{face:?}: {before} -> {after}");
        vols.push(after);
    }
    assert!(rel(vols[1], vols[0]) < 1e-9, "{vols:?}");
}

#[test]
fn emboss_on_a_tangent_plane_beside_a_drilled_wall_wraps_round_it_not_raised_flat() {
    // #21195: a wall with a hole through it is still the wall the sketch touches; the emboss
    // must not become a flat block standing off the cylinder on the sketch's plane. #29571: the
    // hole's rims are a quarter turn from the profile, so they do not stop the wrap either.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "operation": "new", "body_name": "Can"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 60, "base": [-30, 0, 20], "axis": "X", "operation": "cut", "targets": ["Can"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Label"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, 15], "p1": [5, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.emboss", json!({"sketch": "Label", "depth": 1}));
    let after = volume(&mut s);
    // The 10 x 10 mm profile wrapped 1 mm out from radius 20: 100 * (21^2 - 20^2) / (2 * 20).
    assert!(rel(after - before, 102.5) < 1e-6, "{before} -> {after}");
    // Inside the wrapped band, and outside it where a flat block's corner would stand.
    assert!(in_body(&s, "Can", round_z(20.5, 0.2, 20.0)));
    assert!(!in_body(&s, "Can", [-4.9, 20.9, 24.9]));
}

#[test]
fn emboss_face_off_the_part_says_how_far() {
    // #392: a point beside the face was refused with "`face` must identify exactly one target
    // body surface", which didn't say the point was off the face.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 10]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.emboss", &json!({"sketch": "Logo", "depth": 1, "face": [20, 15, 11.25]})).unwrap_err().to_string();
    assert!(e.contains("[20, 15, 11.25] lies on no face: the nearest, on `A`, is 1.250 mm away"), "{e}");
    run(&mut s, "solid.box", json!({"length": 10, "width": 30, "height": 10, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B"}));
    let e = s.execute("solid.emboss", &json!({"sketch": "Logo", "depth": 1, "face": [40, 15, 5]})).unwrap_err().to_string();
    assert!(e.contains("lies on faces of 2 bodies (A, B): name one in `targets`"), "{e}");
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 1, "face": [20, 15, 10]}));
}

/// `Plate`, 60 x 60 x 20 in the moved and turned component `Part`, and at the top level `Label`,
/// a sketch on the plate's top where it is shown (x and y along the part's), with a 4 x 5
/// rectangle at (-2, 5)..(2, 10). Also the part's placement.
fn label_on_a_turned_plate() -> (Session, solidcraft_doc::Mat) {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 20, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [30, 5, 2], "axis": [1, 2, 0], "angle": "35 deg"}));
    run(&mut s, "component.capture_position", json!({}));
    let placed = s.doc.component_transform(part["component"].as_u64().unwrap());
    let o = solidcraft_doc::apply_point(&placed, Vec3::new(20., 20., 20.));
    let (x, y) = (solidcraft_doc::apply_vector(&placed, Vec3::X), solidcraft_doc::apply_vector(&placed, Vec3::Y));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [o.x, o.y, o.z], "x_dir": [x.x, x.y, x.z], "y_dir": [y.x, y.y, y.z]}, "name": "Label"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, 5], "p1": [2, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    (s, placed)
}

/// Whether the plate of [`label_on_a_turned_plate`] holds the point `local` of its part, where
/// the part is shown.
fn plate_holds(s: &Session, placed: &solidcraft_doc::Mat, local: [f64; 3]) -> bool {
    let world = s.world_state().unwrap();
    let mesh = world.body("Plate").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
    mesh.contains(solidcraft_doc::apply_point(placed, Vec3::new(local[0], local[1], local[2])))
}

/// An Emboss with no picked face, made at the top level from a sketch on a moved and turned
/// part's face with that part's body as its target, raises or sinks the profile where it is drawn
/// on the face: 4 x 5 x 1 = 20 mm³. It used to meet the body as if the part were not moved, and
/// added a piece of the profile elsewhere (7.7 mm³).
#[test]
fn an_emboss_with_no_face_from_the_top_level_meets_a_moved_parts_body_where_it_is_shown() {
    for (mode, change, probe) in [("emboss", 20.0, [20.0, 27.5, 20.5]), ("deboss", -20.0, [20.0, 27.5, 19.5])] {
        let (mut s, placed) = label_on_a_turned_plate();
        let before = body_volume(&s, "Plate");
        assert_eq!(plate_holds(&s, &placed, probe), mode == "deboss");
        run(&mut s, "solid.emboss", json!({"sketch": "Label", "depth": 1, "mode": mode, "targets": ["Plate"]}));
        let got = body_volume(&s, "Plate") - before;
        assert!((got - change).abs() < 1e-6, "{mode}: {got}");
        assert_eq!(plate_holds(&s, &placed, probe), mode == "emboss", "{mode} where the profile is drawn");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((body_volume(&reopened, "Plate") - before - change).abs() < 1e-6, "{mode} reopened");
        // Moving the part afterwards, 5 mm along its own x, slides the plate under the drawn
        // rectangle. The profile still meets it where the rectangle is drawn, so the probe there
        // keeps its answer, rather than the old result moving away with the part.
        let x = solidcraft_doc::apply_vector(&placed, Vec3::X);
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [5. * x.x, 5. * x.y, 5. * x.z], "space": "world"}));
        let got = body_volume(&s, "Plate") - before;
        assert!((got - change).abs() < 1e-6, "{mode} after the move: {got}");
        assert_eq!(plate_holds(&s, &placed, probe), mode == "emboss", "{mode} where the profile is drawn, after the move");
    }
}

/// `emboss-root-sketch-moved-part-0.62.0.sc` was saved by SolidCraft 0.62.0 from
/// [`label_on_a_turned_plate`] embossed 1 mm into `Plate` (the Emboss `Mark`), when the profile
/// met the plate as if its part were not moved (7.7 mm³ added, away from where it is drawn).
/// Opened now, the rebuild beside the window says the plate came out differently, keeps it as it
/// was saved, and Undo shows it rebuilt: the 20 mm³ where the profile is drawn.
#[test]
fn an_emboss_on_a_moved_part_saved_by_0_62_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/emboss-root-sketch-moved-part-0.62.0.sc");
    let (fresh, placed) = label_on_a_turned_plate();
    let plate = body_volume(&fresh, "Plate");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = body_volume(&opened, "Plate") - plate;
    assert!((saved - 20.0).abs() > 1.0, "shown as 0.62.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("72020.000 mm³ rebuilt"), "{said}");
    assert!((body_volume(&opened, "Plate") - plate - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((body_volume(&opened, "Plate") - plate - 20.0).abs() < 1e-6, "{}", body_volume(&opened, "Plate") - plate);
    assert!(plate_holds(&opened, &placed, [20.0, 27.5, 20.5]));
}

/// Whether `p` is in the material of body `name`.
fn in_body(s: &Session, name: &str, p: [f64; 3]) -> bool {
    let state = s.model.state();
    let mesh = state.body(name).unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
    mesh.contains(cad_values::Vec3::new(p[0], p[1], p[2]))
}

/// The point at `radius` from the Z axis and height `z`, `theta` radians round from +Y towards
/// -X: where the tests probe a mark wrapped round a wall about Z.
fn round_z(radius: f64, theta: f64, z: f64) -> [f64; 3] {
    [-radius * theta.det_sin(), radius * theta.det_cos(), z]
}

/// `Block`, 40 x 30 x 10, and `Logo`, a sketch on its top (x along X, y along Y) with one
/// rectangle from `p0` to `p1`.
fn block_logo(p0: [f64; 2], p1: [f64; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// #20386: an Emboss places its profiles itself, by a shift along the sketch's x and y, on a
/// picked face and without one. The sketch stays where it is.
#[test]
fn emboss_offsets_shift_the_profiles() {
    for face in [true, false] {
        let mut s = block_logo([5., 5.], [15., 15.]);
        let mut p = json!({"sketch": "Logo", "depth": 2, "offset_x": 10, "offset_y": "5 mm"});
        if face {
            p["face"] = json!([20, 15, 10]);
        }
        run(&mut s, "solid.emboss", p);
        assert!(rel(volume(&mut s), 12000.0 + 200.0) < 1e-6, "face {face}: {}", volume(&mut s));
        // The square is raised over x 15..25 and y 10..20, not over 5..15 where it is drawn.
        assert!(in_body(&s, "Block", [20., 15., 11.]), "face {face}");
        assert!(!in_body(&s, "Block", [7., 7., 11.]), "face {face}");
    }
}

/// #20386: the angle turns the profiles counter-clockwise in the sketch, about the middle of
/// their bounds.
#[test]
fn emboss_angle_turns_the_profiles_about_their_middle() {
    // A 20 x 6 bar about (20, 13), turned 30°: its right end swings up to (28.66, 18).
    let mut s = block_logo([10., 10.], [30., 16.]);
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2, "face": [20, 13, 10], "angle": 30}));
    assert!(rel(volume(&mut s), 12000.0 + 240.0) < 1e-6, "{}", volume(&mut s));
    assert!(in_body(&s, "Block", [20., 13., 11.]), "the middle stays");
    assert!(in_body(&s, "Block", [28., 17.5, 11.]), "the right end goes up");
    assert!(!in_body(&s, "Block", [28., 8.5, 11.]), "and not down");
    assert!(!in_body(&s, "Block", [29., 13., 11.]), "it has left where it is drawn");
}

/// #20386: the offsets run along the sketch's x and y whatever the angle, and the turn is about
/// the profiles' own middle wherever the offsets put them.
#[test]
fn emboss_offsets_are_not_turned_with_the_profiles() {
    // The bar turned a quarter about (20, 13) covers x 17..23, y 3..23; 5 along x: x 22..28.
    let mut s = block_logo([10., 10.], [30., 16.]);
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2, "angle": "90 deg", "offset_x": 5}));
    assert!(rel(volume(&mut s), 12000.0 + 240.0) < 1e-6, "{}", volume(&mut s));
    assert!(in_body(&s, "Block", [25., 5., 11.]) && in_body(&s, "Block", [25., 21., 11.]));
    assert!(!in_body(&s, "Block", [19., 5., 11.]), "shifted along x");
    assert!(!in_body(&s, "Block", [20., 26., 11.]), "not along y, as a shift turned with the bar would be");
}

/// #20386: an offset puts lettering where writing it there would: the same solid, counters and
/// all, as the text moved in its sketch gives.
#[test]
fn emboss_offsets_give_what_moving_the_text_in_its_sketch_gives() {
    let lettered = |at: [f64; 2], offsets: Option<[f64; 2]>| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Text"}));
        run(&mut s, "sketch.text", json!({"text": "R8", "at": at, "height": 6}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Text", "depth": 1, "face": [30, 20, 10]});
        if let Some([x, y]) = offsets {
            p["offset_x"] = json!(x);
            p["offset_y"] = json!(y);
        }
        run(&mut s, "solid.emboss", p);
        let m = s.model.state().body("Plate").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure();
        (m.volume, m.centroid)
    };
    let (moved, written) = (lettered([5., 8.], Some([12., 9.])), lettered([17., 17.], None));
    assert!(written.0 > 24000.0 + 1.0, "the lettering is raised: {}", written.0);
    assert!(rel(moved.0, written.0) < 1e-7 && moved.1.dist(written.1) < 1e-6, "moved {moved:?}, written {written:?}");
    // Left where it is drawn, the same lettering leaves the plate's centre of mass elsewhere.
    let drawn = lettered([5., 8.], None);
    assert!(drawn.1.dist(written.1) > 1e-4, "drawn {drawn:?}, written {written:?}");
}

/// #20386: the offsets and the angle are saved only when given, are built again from the file,
/// and follow the parameters they name.
#[test]
fn emboss_placement_is_saved_only_when_given_and_follows_its_parameters() {
    let mut s = block_logo([5., 5.], [15., 15.]);
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2, "name": "Plain"}));
    let plain = serde_json::to_string(&s.doc.find_feature("Plain").unwrap().kind).unwrap();
    assert!(["\"offset_x\"", "\"offset_y\"", "\"angle\""].iter().all(|key| !plain.contains(*key)), "{plain}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "parameters.add", json!({"name": "shift", "expression": "10 mm"}));
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2, "offset_x": "shift", "angle": "45 deg", "name": "Placed"}));
    let placed = serde_json::to_string(&s.doc.find_feature("Placed").unwrap().kind).unwrap();
    assert!(placed.contains("\"offset_x\"") && placed.contains("\"angle\"") && !placed.contains("\"offset_y\""), "{placed}");
    let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
    loaded.refresh();
    assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
    assert_eq!(loaded.doc.find_feature("Placed").unwrap().kind, s.doc.find_feature("Placed").unwrap().kind);
    // The square turned 45° about (10, 10) is a diamond reaching 7.07 each way; 10 along x puts
    // its middle at (20, 10).
    for session in [&s, &loaded] {
        assert!(in_body(session, "Block", [20., 16., 11.]), "the diamond's top");
        assert!(!in_body(session, "Block", [24.5, 14.5, 11.]), "the square's corner is cut off");
    }
    run(&mut loaded, "parameters.change", json!({"name": "shift", "expression": "20 mm"}));
    assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
    assert!(in_body(&loaded, "Block", [30., 16., 11.]) && !in_body(&loaded, "Block", [20., 16., 11.]));
    assert!(rel(volume(&mut loaded), 12000.0 + 200.0) < 1e-6, "{}", volume(&mut loaded));
}

/// #20386: an offset is a length and the angle an angle; the refusal names the input and leaves
/// the design as it was.
#[test]
fn emboss_placement_refuses_a_wrong_unit_by_name() {
    let mut s = block_logo([5., 5.], [15., 15.]);
    let saved = s.doc.to_json();
    for (key, value) in [("offset_x", "30 deg"), ("offset_y", "30 deg"), ("angle", "5 mm")] {
        let mut p = json!({"sketch": "Logo", "depth": 2});
        p[key] = json!(value);
        let e = s.execute("solid.emboss", &p).unwrap_err().to_string();
        assert!(e.contains(&format!("{key}: ")), "{key}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{key}");
    }
}

/// #20957: a placement input that is given but is not a number or an expression is refused by
/// name, with the check off too, rather than read as left out. `null` is the input left out.
#[test]
fn emboss_placement_refuses_a_value_it_cannot_read() {
    let mut s = block_logo([5., 5.], [15., 15.]);
    let saved = s.doc.to_json();
    for (key, value) in [("offset_x", json!(true)), ("offset_y", json!({"mm": 2})), ("angle", json!("")), ("angle", json!([45]))] {
        let mut p = json!({"sketch": "Logo", "depth": 2});
        p[key] = value.clone();
        let e = s.execute("solid.emboss", &p).unwrap_err().to_string();
        assert!(e.contains(&format!("`{key}` must be a number or an expression")), "{key} {value}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{key} {value}");
    }
    run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2, "offset_x": null, "offset_y": null, "angle": null}));
    assert!(rel(volume(&mut s), 12000.0 + 200.0) < 1e-6, "{}", volume(&mut s));
    assert!(in_body(&s, "Block", [10., 10., 11.]), "raised where it is drawn");
}

fn cylinder_badge() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"badge_depth","expression":"1 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius":"10 mm","height":"20 mm","body_name":"Sleeve"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn exact_cylinder_volume(s: &Session) -> f64 {
    s.model.state().body("Sleeve").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume
}

#[test]
fn cylinder_emboss_persists_selection_and_replays_radial_depth() {
    use cad_values::Vec3;
    let mut s = cylinder_badge();
    let before = exact_cylinder_volume(&s);
    run(
        &mut s,
        "solid.emboss",
        json!({"sketch":"Badge","profiles":"all","face":[0,10,7.5],"depth":"badge_depth","targets":["Sleeve"],"name":"Raised Badge"}),
    );
    assert!((exact_cylinder_volume(&s) - before - 21.0).abs() < 0.02);
    let state = s.model.state();
    let body = &state.body("Sleeve").unwrap().body;
    assert_eq!(body.shell_count(), 1);
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
    assert!(mesh.contains(Vec3::new(-10.5 * 0.15_f64.det_sin(), 10.5 * 0.15_f64.det_cos(), 7.5)));
    let feature = s.doc.find_feature("Raised Badge").unwrap();
    assert!(
        matches!(&feature.kind,solidcraft_doc::FeatureKind::Emboss{face:Some(face),..} if face.body=="Sleeve"&&face.at.dist(Vec3::new(0.,10.,7.5))<1e-10)
    );
    let saved = s.doc.to_json();
    let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&saved).unwrap().into(), ..Default::default() };
    loaded.refresh();
    assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
    assert!((exact_cylinder_volume(&loaded) - before - 21.0).abs() < 0.02);
    run(&mut loaded, "parameters.change", json!({"name":"badge_depth","expression":"2 mm"}));
    assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
    assert!((exact_cylinder_volume(&loaded) - before - 44.0).abs() < 0.02);
}

#[test]
fn cylinder_deboss_is_connected_a_circle_wraps_and_a_profile_past_the_wall_fails_atomically() {
    let mut s = cylinder_badge();
    let before = exact_cylinder_volume(&s);
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","face":[0,10,7.5],"depth":1,"mode":"deboss","targets":["Sleeve"]}));
    assert!((exact_cylinder_volume(&s) - before + 19.0).abs() < 0.02);
    assert_eq!(s.model.state().body("Sleeve").unwrap().body.shell_count(), 1);
    // A circle wraps round the wall (#5358): its area times (11² - 10²) / 20.
    let mut round = cylinder_badge();
    run(&mut round, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Circle Badge"}));
    run(&mut round, "sketch.circle.center", json!({"center":[0,7.5],"radius":1}));
    run(&mut round, "sketch.finish", json!({}));
    let v = exact_cylinder_volume(&round);
    run(&mut round, "solid.emboss", json!({"sketch":"Circle Badge","face":[0,10,7.5],"depth":1,"targets":["Sleeve"]}));
    let added = exact_cylinder_volume(&round) - v;
    assert!((added - std::f64::consts::PI * 21. / 20.).abs() < 0.02, "{added}");
    assert_eq!(round.model.state().body("Sleeve").unwrap().body.shell_count(), 1);
    // A profile running past the top endcap is refused, leaving the design as it was.
    let mut bad = cylinder_badge();
    run(&mut bad, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Tall Badge"}));
    run(&mut bad, "sketch.rectangle.two_point", json!({"p0":[-2,15],"p1":[2,25]}));
    run(&mut bad, "sketch.finish", json!({}));
    let saved = bad.doc.to_json();
    let v = exact_cylinder_volume(&bad);
    let error =
        bad.execute("solid.emboss", &json!({"sketch":"Tall Badge","face":[0,10,7.5],"depth":1,"targets":["Sleeve"]})).unwrap_err().to_string();
    assert!(error.contains("past an end face"), "{error}");
    assert_eq!(bad.doc.to_json(), saved);
    assert_eq!(exact_cylinder_volume(&bad), v);
}

#[test]
fn cylinder_emboss_accepts_a_pick_on_either_half_of_the_wall() {
    // #3425: the kernel splits a full cylinder wall into two half-faces; a pick on the half the
    // sketch is not tangent to was refused with "saved selection no longer identifies ...".
    for mode in ["emboss", "deboss"] {
        let mut volumes = Vec::new();
        for pick in [[0., 10., 7.5], [0., -10., 7.5]] {
            let mut s = cylinder_badge();
            let params = json!({"sketch":"Badge","face":pick,"depth":1,"mode":mode,"targets":["Sleeve"],"name":"Badge Wrap"});
            run(&mut s, "solid.emboss", params);
            assert_eq!(s.model.state().body("Sleeve").unwrap().body.shell_count(), 1);
            let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
            loaded.refresh();
            assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
            volumes.push(exact_cylinder_volume(&loaded));
        }
        assert!((volumes[0] - volumes[1]).abs() < 1e-6, "{mode}: {volumes:?}");
    }
}

/// #20386: on a wrap the offset along the sketch's x slides the profile round the wall by that
/// arc length, and the one along its y slides it along the axis.
#[test]
fn cylinder_emboss_offsets_slide_the_wrap_round_and_along_the_wall() {
    let mut s = cylinder_badge();
    let before = exact_cylinder_volume(&s);
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","face":[0,10,7.5],"depth":1,"targets":["Sleeve"],"offset_x":3,"offset_y":5}));
    assert!((exact_cylinder_volume(&s) - before - 21.0).abs() < 0.02, "{}", exact_cylinder_volume(&s) - before);
    assert_eq!(s.model.state().body("Sleeve").unwrap().body.shell_count(), 1);
    // The badge, drawn 2 either side of the tangent line and 5..10 up, covers 1..5 of arc
    // (0.1..0.5 rad towards the sketch's x, which is -X here) and 10..15 up.
    let on_wall = |theta: f64, z: f64| round_z(10.5, theta, z);
    assert!(in_body(&s, "Sleeve", on_wall(0.3, 12.5)));
    assert!(!in_body(&s, "Sleeve", on_wall(0.15, 7.5)), "not at the height it is drawn at");
    assert!(!in_body(&s, "Sleeve", on_wall(-0.15, 12.5)), "nor round where it is drawn");
}

/// #20386: with no face picked, the wall is found from where the offsets put the profiles: a
/// badge drawn above the sleeve and brought down onto its wall wraps.
#[test]
fn cylinder_auto_inference_follows_the_offsets() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"High"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,25],"p1":[2,30]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = exact_cylinder_volume(&s);
    run(&mut s, "solid.emboss", json!({"sketch":"High","depth":1,"offset_y":-20,"name":"Lowered"}));
    let feature = s.doc.find_feature("Lowered").unwrap();
    assert!(matches!(&feature.kind, solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } if face.body == "Sleeve"), "{:?}", feature.kind);
    assert!((exact_cylinder_volume(&s) - before - 21.0).abs() < 0.02, "{}", exact_cylinder_volume(&s) - before);
    assert!(in_body(&s, "Sleeve", [0., 10.5, 7.5]));
}

/// `Half`, the half with y above 0 of a cylinder of radius 20 and height 30, and `Mark`, a 6 x 5
/// rectangle on a plane 10 clear of its wall (x round the wall, y along the axis).
fn half_round_mark() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "body_name": "Half"}));
    run(&mut s, "solid.box", json!({"corner": [-25, -50, -5], "length": 50, "width": 50, "height": 40, "operation": "cut", "targets": ["Half"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 30, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Mark"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 5], "p1": [3, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// #20386, the report's own case: on a partial cylinder wall, where the profile is projected,
/// the offsets move it round and along the wall and the angle turns it.
#[test]
fn emboss_placement_on_a_partial_cylinder_wall() {
    let on_wall = |theta: f64, z: f64| round_z(20.5, theta, z);
    let fine_volume =
        |s: &Session| s.model.state().body("Half").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    let mut s = half_round_mark();
    let before = fine_volume(&s);
    run(&mut s, "solid.emboss", json!({"sketch": "Mark", "face": [0, 20, 15], "depth": 1, "offset_x": 4, "offset_y": 10}));
    // A flat 6 x 5 patch through the 1 mm above the wall: a little over 30.
    let added = fine_volume(&s) - before;
    assert!(added > 29.0 && added < 31.5, "{added}");
    // 4 along the sketch's x is 0.2 rad round a wall of radius 20; 10 along its y is 10 up.
    assert!(in_body(&s, "Half", on_wall(0.2, 17.5)));
    assert!(!in_body(&s, "Half", on_wall(0.0, 7.5)), "it has left where it is drawn");

    // A quarter turn stands the 6 x 5 mark up: 5 round the wall and 6 along it, about (0, 7.5).
    let mut s = half_round_mark();
    run(&mut s, "solid.emboss", json!({"sketch": "Mark", "face": [0, 20, 15], "depth": 1, "angle": 90}));
    let added = fine_volume(&s) - before;
    assert!(added > 29.0 && added < 31.5, "{added}");
    assert!(in_body(&s, "Half", on_wall(0.0, 10.25)), "taller");
    assert!(!in_body(&s, "Half", on_wall(0.14, 7.5)), "and narrower");
}

/// #34336, the report's own case: a D-shaped bar 20 high, its round side of radius 7.25 over a
/// 10 chord, so 2 x 7.25 x asin(5 / 7.25) = 11.035 round. A mark from 5 to 15 up, centred on the
/// tangent line, debosses while narrower than that. Sunk, a wider one, or one moved past a side
/// edge, cuts its cavity where it lies in the bar (#32011); raised, it is refused as running past
/// the side edge with the two widths, not as crossing a seam or an endcap, and leaves the design
/// as it was.
#[test]
fn emboss_past_the_side_edge_of_a_partial_cylinder_wall_says_so() {
    let d_bar = |x0: f64, x1: f64| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "D"}));
        run(&mut s, "sketch.line", json!({"points": [[20, 5], [0, 5], [0, -5], [20, -5]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [20, -5], "end": [20, 5], "through": [22, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "D", "distance": "20"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [22, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Mark"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x0, 5], "p1": [x1, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let deboss = json!({"sketch": "Mark", "face": [22, 0, 10], "mode": "deboss", "depth": "1"});
    for half in [4.0, 5.5] {
        let mut s = d_bar(-half, half);
        let before = volume(&mut s);
        run(&mut s, "solid.emboss", deboss.clone());
        assert!(volume(&mut s) < before, "{half}");
    }
    // The cavity sunk 1 deep: the ring between radii 6.25 and R = 7.25 about x = 14.75 over the
    // profile's angles w / R, 10 high, less what lies outside the bar. Within the wall's angle
    // t0 = asin(5 / R) all of the ring is in the bar, ½ (R² − 6.25²) per radian. Past it the ring is
    // below x = 20, where the bar is |y| ≤ 5: a ray at angle t stays in the bar out to 5 / sin t,
    // over 6.25 up to t1 = asin(0.8), so each side's angles [a, b] past t0, cut at t1, add
    // ½ (25 (cot a − cot b) − 6.25² (b − a)).
    let cut = |x0: f64, x1: f64| {
        let (r, t0, t1) = (7.25_f64, (5.0_f64 / 7.25).det_asin(), 0.8_f64.det_asin());
        let (a, b) = (x0 / r, x1 / r);
        let mut v = 0.5 * (r * r - 6.25 * 6.25) * (b.min(t0) - a.max(-t0));
        for (lo, hi) in [(a, b), (-b, -a)] {
            let (lo, hi) = (lo.max(t0), hi.min(t1));
            if hi > lo {
                v += 0.5 * (25.0 * (1.0 / lo.det_tan() - 1.0 / hi.det_tan()) - 6.25 * 6.25 * (hi - lo));
            }
        }
        10.0 * v
    };
    for (x0, x1, want) in [(-5.6, 5.6, 104.2052), (-6.0, 6.0, 109.4831), (2.0, 10.0, 37.7706)] {
        assert!((cut(x0, x1) - want).abs() < 1e-4, "{x0}..{x1}: {}", cut(x0, x1));
        let mut s = d_bar(x0, x1);
        let before = volume(&mut s);
        run(&mut s, "solid.emboss", deboss.clone());
        assert!((before - volume(&mut s) - want).abs() < 1e-3, "{x0}..{x1}: {}", before - volume(&mut s));
        assert_eq!(s.model.state().bodies.len(), 1, "{x0}..{x1}");
        assert!(s.model.state().bodies[0].body.validity().is_empty(), "{x0}..{x1}");
    }
    let emboss = json!({"sketch": "Mark", "face": [22, 0, 10], "mode": "emboss", "depth": "1"});
    for (x0, x1, fix) in [(-5.6, 5.6, "make the profile narrower"), (-6.0, 6.0, "make the profile narrower"), (2.0, 10.0, "move the profile round")] {
        let mut s = d_bar(x0, x1);
        let saved = s.doc.to_json();
        let before = volume(&mut s);
        let e = s.execute("solid.emboss", &emboss).unwrap_err().to_string();
        let wide = format!("it is {:.2} mm wide round the wall, and the wall 11.03 mm", x1 - x0);
        assert!(e.contains("runs past a side edge") && e.contains(&wide) && e.contains(fix), "{x0}..{x1}: {e}");
        assert!(!e.contains("seam") && !e.contains("end face"), "{x0}..{x1}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{x0}..{x1}");
        assert_eq!(volume(&mut s), before, "{x0}..{x1}");
    }
}

#[test]
fn cylinder_small_chord_pick_is_saved_on_the_exact_surface() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":"0.1mm","height":"0.2mm","body_name":"Tiny"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0.1,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-0.02,0.05],"p1":[0.02,0.1]}));
    run(&mut s, "sketch.finish", json!({}));
    let mesh = s.model.state().bodies.first().unwrap().mesh();
    let pick = mesh
        .triangles
        .iter()
        .filter_map(|tri| mesh.tri(tri))
        .map(|[a, b, c]| (a + b + c) / 3.)
        .find(|p| p.y > 0.08 && p.z > 0.04 && p.z < 0.16)
        .unwrap();
    assert!(((pick.x * pick.x + pick.y * pick.y).sqrt() - 0.1).abs() > 1e-7);
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","profiles":"all","face":[pick.x,pick.y,pick.z],"depth":"0.01mm","targets":["Tiny"]}));
    let solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } = &s.doc.features.last().unwrap().kind else {
        panic!("missing face");
    };
    assert!(((face.at.x * face.at.x + face.at.y * face.at.y).sqrt() - 0.1).abs() < 1e-12);
    assert_eq!(s.model.state().bodies.first().unwrap().body.shell_count(), 1);
}

/// Text wraps round a whole tube, outside and in its bore (#5358): each way it adds or removes
/// the flat text's volume times `|rr² - r²| / 2r` per unit depth, the wrap keeping arc length.
#[test]
fn emboss_text_wraps_round_a_whole_tube_outside_and_in_its_bore() {
    let mut flat = Session::default();
    run(&mut flat, "solid.box", json!({"length": 60, "width": 60, "height": 20, "body_name": "Flat"}));
    let flat_before = volume(&mut flat);
    run(&mut flat, "sketch.create", json!({"plane": {"origin": [20, 20, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Text"}));
    run(&mut flat, "sketch.text", json!({"text": "Emboss", "at": [-10, 10], "height": 6}));
    run(&mut flat, "sketch.finish", json!({}));
    run(&mut flat, "solid.emboss", json!({"sketch": "Text", "depth": 1}));
    let area = volume(&mut flat) - flat_before;
    for (r, mode, rr) in [(20.0_f64, "emboss", 21.0_f64), (20., "deboss", 19.), (16., "emboss", 15.), (16., "deboss", 17.)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "body_name": "Tube"}));
        run(&mut s, "solid.cylinder", json!({"radius": 16, "height": 30, "operation": "cut", "targets": ["Tube"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, r, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Text"}));
        run(&mut s, "sketch.text", json!({"text": "Emboss", "at": [-10, 10], "height": 6}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        run(&mut s, "solid.emboss", json!({"sketch": "Text", "face": [0.0, r, 13.0], "depth": 1, "mode": mode}));
        assert_eq!(s.model.state().body("Tube").unwrap().body.shell_count(), 1);
        let change = (volume(&mut s) - before).abs();
        let want = area * (rr * rr - r * r).abs() / (2. * r);
        assert!((change - want).abs() < 1e-4 * want, "{mode} at {r}: {change} vs {want}");
    }
}

/// Text wraps onto the outside of a half tube, a wall that is not a whole cylinder (#12029):
/// emboss and deboss change the volume as on a whole tube.
#[test]
fn emboss_text_wraps_onto_a_half_tube() {
    let mut flat = Session::default();
    run(&mut flat, "solid.box", json!({"length": 60, "width": 60, "height": 20, "body_name": "Flat"}));
    let flat_before = volume(&mut flat);
    run(&mut flat, "sketch.create", json!({"plane": {"origin": [20, 20, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Text"}));
    run(&mut flat, "sketch.text", json!({"text": "Emboss", "at": [-10, 10], "height": 6}));
    run(&mut flat, "sketch.finish", json!({}));
    run(&mut flat, "solid.emboss", json!({"sketch": "Text", "depth": 1}));
    let area = volume(&mut flat) - flat_before;
    for (mode, rr) in [("emboss", 21.0_f64), ("deboss", 19.)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "body_name": "Tube"}));
        run(&mut s, "solid.cylinder", json!({"radius": 16, "height": 30, "operation": "cut", "targets": ["Tube"]}));
        run(&mut s, "solid.box", json!({"length": 50, "width": 25, "height": 40, "corner": [-25, -25, -5], "operation": "cut", "targets": ["Tube"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Text"}));
        run(&mut s, "sketch.text", json!({"text": "Emboss", "at": [-10, 10], "height": 6}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        run(&mut s, "solid.emboss", json!({"sketch": "Text", "face": [0.0, 20.0, 13.0], "depth": 1, "mode": mode}));
        assert_eq!(s.model.state().body("Tube").unwrap().body.shell_count(), 1);
        // Signed: an emboss adds material and a deboss takes it away.
        let change = volume(&mut s) - before;
        let want = area * (rr * rr - 400.) / 40.;
        assert!((change - want).abs() < 1e-4 * want.abs(), "{mode}: {change} vs {want}");
    }
}

/// #15517: text sketched on the YZ plane moved out to touch a solid cylinder's side, embossed
/// 1 mm onto that side, was refused as "only orthogonal line profiles are supported on
/// cylinders". It wraps round the cylinder now and adds the flat text's area times
/// `(21² - 20²) / (2 x 20)`, the wrap keeping arc length.
#[test]
fn emboss_text_sketched_on_a_plane_touching_a_solid_cylinder_wraps_round_it() {
    let mut flat = Session::default();
    run(&mut flat, "solid.box", json!({"length": 80, "width": 60, "height": 20, "body_name": "Flat"}));
    let flat_before = volume(&mut flat);
    run(&mut flat, "sketch.create", json!({"plane": {"origin": [20, 20, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Text"}));
    run(&mut flat, "sketch.text", json!({"text": "SolidCraft", "at": [-15, 17], "height": 6}));
    run(&mut flat, "sketch.finish", json!({}));
    run(&mut flat, "solid.emboss", json!({"sketch": "Text", "depth": 1}));
    let area = volume(&mut flat) - flat_before;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Cylinder"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 20, "name": "Text"}));
    run(&mut s, "sketch.text", json!({"text": "SolidCraft", "at": [-15, 17], "height": 6}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.emboss", json!({"sketch": "Text", "face": [20, 0, 20], "depth": "1 mm", "mode": "emboss"}));
    assert_eq!(s.model.state().body("Cylinder").unwrap().body.shell_count(), 1);
    let added = volume(&mut s) - before;
    let want = area * (21.0 * 21.0 - 400.0) / 40.0;
    assert!((added - want).abs() < 1e-4 * want, "{added} vs {want}");
}

#[test]
fn emboss_text_wraps_across_a_rounded_edge_onto_the_faces_beside_it() {
    let mut flat = Session::default();
    run(&mut flat, "solid.box", json!({"length": 60, "width": 60, "height": 20, "body_name": "Flat"}));
    let flat_before = volume(&mut flat);
    run(&mut flat, "sketch.create", json!({"plane": {"origin": [20, 20, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Text"}));
    run(&mut flat, "sketch.text", json!({"text": "Emboss", "at": [-14, -3], "height": 6}));
    run(&mut flat, "sketch.finish", json!({}));
    run(&mut flat, "solid.emboss", json!({"sketch": "Text", "depth": 1}));
    let area = volume(&mut flat) - flat_before;
    // A box with one upright edge rounded at radius 8, the text tangent to the round at 45°: it
    // runs off the round onto the box's faces either side.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let on = 32.0 + 8.0 * h;
    let mut change = Vec::new();
    for mode in ["emboss", "deboss"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Part"}));
        run(&mut s, "solid.fillet", json!({"edges": [[40, 40, 10]], "radius": 8}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [on, on, 0], "x_dir": [-h, h, 0], "y_dir": [0, 0, 1]}, "name": "Text"}));
        run(&mut s, "sketch.text", json!({"text": "Emboss", "at": [-14, 7], "height": 6}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        run(&mut s, "solid.emboss", json!({"sketch": "Text", "face": [on, on, 10.0], "depth": 1, "mode": mode}));
        assert_eq!(s.model.state().body("Part").unwrap().body.shell_count(), 1);
        change.push(volume(&mut s) - before);
    }
    // Raised, the part on the round adds (81 − 64) / 16 of its area per mm, sunk (64 − 49) / 16:
    // the two add up to twice the area wherever the letters lie, and differ by an eighth of the
    // part on the round.
    let (raised, sunk) = (change[0], -change[1]);
    assert!((raised + sunk - 2.0 * area).abs() < 1e-4 * area, "{raised} + {sunk} vs {}", 2.0 * area);
    let on_round = (raised - sunk) / 0.125;
    assert!(on_round > 0.1 * area && on_round < 0.9 * area, "{on_round} of {area} on the round");
}

#[test]
fn concave_cylinder_emboss_and_deboss_with_sketch_profile_and_text() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 40, "body_name": "Part"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({
            "axis": [0.0, 1.0, 0.0],
            "base": [30, -5, 40],
            "height": 70,
            "radius": 20,
            "operation": "cut",
            "targets": ["Part"]
        }),
    );
    let concave_vol = volume(&mut s);
    let state = s.model.state();
    let body = &state.body("Part").unwrap().body;
    assert_eq!(body.shell_count(), 1);

    // Pick a point on the concave cylinder surface: at x=30, z=20, y=30
    let concave_face_pt = [30.0, 30.0, 20.0];

    // Sketch a profile on a work plane above the groove
    run(
        &mut s,
        "sketch.create",
        json!({
            "plane": {"origin": [0, 0, 45], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]},
            "name": "Mark"
        }),
    );
    run(&mut s, "sketch.text", json!({"text": "19.1", "at": [22, 25], "height": 6}));
    run(&mut s, "sketch.finish", json!({}));

    // Emboss onto the concave cylindrical face
    run(
        &mut s,
        "solid.emboss",
        json!({
            "sketch": "Mark",
            "face": concave_face_pt,
            "depth": 1,
            "mode": "emboss",
            "name": "Raised"
        }),
    );
    let embossed_vol = volume(&mut s);
    assert!(embossed_vol > concave_vol);
    assert_eq!(s.model.state().body("Part").unwrap().body.shell_count(), 1);

    // Verify replay / serialization
    let saved = s.doc.to_json();
    let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&saved).unwrap().into(), ..Default::default() };
    loaded.refresh();
    assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
    assert!((volume(&mut loaded) - embossed_vol).abs() < 0.05);

    // Deboss with text on the concave surface
    let mut s2 = Session::default();
    run(&mut s2, "solid.box", json!({"length": 60, "width": 60, "height": 40, "body_name": "Part"}));
    run(
        &mut s2,
        "solid.cylinder",
        json!({
            "axis": [0.0, 1.0, 0.0],
            "base": [30, -5, 40],
            "height": 70,
            "radius": 20,
            "operation": "cut",
            "targets": ["Part"]
        }),
    );
    run(
        &mut s2,
        "sketch.create",
        json!({
            "plane": {"origin": [0, 0, 45], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]},
            "name": "TextSketch"
        }),
    );
    run(&mut s2, "sketch.text", json!({"text": "19.1", "at": [22, 25], "height": 6}));
    run(&mut s2, "sketch.finish", json!({}));

    run(
        &mut s2,
        "solid.emboss",
        json!({
            "sketch": "TextSketch",
            "face": concave_face_pt,
            "depth": 0.5,
            "mode": "deboss",
            "name": "Engraved"
        }),
    );
    let debossed_vol = volume(&mut s2);
    assert!(debossed_vol < concave_vol);
    assert_eq!(s2.model.state().body("Part").unwrap().body.shell_count(), 1);
}

#[test]
fn half_cylinder_interior_emboss_text() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"radius": 16, "height": 30, "operation": "cut", "targets": ["Tube"]}));
    run(&mut s, "solid.box", json!({"corner": [-25, -50, -5], "length": 50, "width": 50, "height": 40, "operation": "cut", "targets": ["Tube"]}));

    run(
        &mut s,
        "sketch.create",
        json!({
            "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]},
            "name": "Text"
        }),
    );
    run(&mut s, "sketch.text", json!({"text": "Emboss", "at": [-10, 10], "height": 6}));
    run(&mut s, "sketch.finish", json!({}));

    let before = volume(&mut s);
    let inner_pt = [0.0, 16.0, 15.0];
    run(
        &mut s,
        "solid.emboss",
        json!({
            "sketch": "Text",
            "face": inner_pt,
            "depth": 1,
            "mode": "emboss",
        }),
    );

    let v_wrap = volume(&mut s);
    assert_eq!(s.model.state().body("Tube").unwrap().body.shell_count(), 1);
    // The same text raised 1 on a flat face: the wrapped text adds about as much (a little less,
    // its cap lying on a smaller radius than its base).
    let mut flat = Session::default();
    run(&mut flat, "solid.box", json!({"length": 60, "width": 60, "height": 20, "body_name": "Flat"}));
    let flat_before = volume(&mut flat);
    run(&mut flat, "sketch.create", json!({"plane": {"origin": [20, 20, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Text"}));
    run(&mut flat, "sketch.text", json!({"text": "Emboss", "at": [-10, 10], "height": 6}));
    run(&mut flat, "sketch.finish", json!({}));
    run(&mut flat, "solid.emboss", json!({"sketch": "Text", "depth": 1}));
    let flat_added = volume(&mut flat) - flat_before;
    let added = v_wrap - before;
    assert!(added > 0.85 * flat_added && added < 1.02 * flat_added, "wrapped {added}, flat {flat_added}");

    // Also test deboss
    let mut s2 = Session::default();
    run(&mut s2, "solid.cylinder", json!({"radius": 20, "height": 30, "body_name": "Tube"}));
    run(&mut s2, "solid.cylinder", json!({"radius": 16, "height": 30, "operation": "cut", "targets": ["Tube"]}));
    run(&mut s2, "solid.box", json!({"corner": [-25, -50, -5], "length": 50, "width": 50, "height": 40, "operation": "cut", "targets": ["Tube"]}));

    run(
        &mut s2,
        "sketch.create",
        json!({
            "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]},
            "name": "Text"
        }),
    );
    run(&mut s2, "sketch.text", json!({"text": "Emboss", "at": [-10, 10], "height": 6}));
    run(&mut s2, "sketch.finish", json!({}));

    run(
        &mut s2,
        "solid.emboss",
        json!({
            "sketch": "Text",
            "face": inner_pt,
            "depth": 1,
            "mode": "deboss",
        }),
    );
    let v_deboss = volume(&mut s2);
    assert!(v_deboss > 0.0);
    assert!(v_deboss < v_wrap);
}

#[test]
fn target_planar_face_with_adjacent_fillets_is_not_hijacked() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 40]]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 40], [20, 40]]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 40], [0, 20]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Profile", "distance": 40, "body_name": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 20, -40], [0, 20, -20]], "radius": 2, "targets": ["Part"]}));

    let v_before = volume(&mut s);

    run(
        &mut s,
        "sketch.create",
        json!({
            "plane": {
                "origin": [10, 20, -30],
                "x_dir": [0, 1, 0],
                "y_dir": [std::f64::consts::FRAC_1_SQRT_2, 0.0, -std::f64::consts::FRAC_1_SQRT_2]
            },
            "name": "Badge"
        }),
    );
    run(&mut s, "sketch.text", json!({"text": "19.1 mm", "at": [-10, -2], "height": 4}));
    run(&mut s, "sketch.finish", json!({}));

    let target_pt = [10.0, 20.0, -30.0];
    run(
        &mut s,
        "solid.emboss",
        json!({
            "sketch": "Badge",
            "face": target_pt,
            "depth": 0.4,
            "mode": "deboss",
            "targets": ["Part"]
        }),
    );

    let v_after = volume(&mut s);
    assert!(v_after < v_before, "deboss must remove volume: {v_after} vs {v_before}");
    // The text's area times the depth, as the same text debossed on a flat face removes: the
    // cut stays on the planar face and none of it lands on the fillets beside it.
    let diff = v_before - v_after;
    assert!((diff - 9.2267).abs() < 0.01, "deboss volume difference unexpected: {diff}");
}

#[test]
fn cylinder_cross_component_emboss_keeps_source_owner_and_placements() {
    for (pick_offset, auto) in [(0., false), (80., false), (0., true), (80., true)] {
        let run = |s: &mut Session, id: &str, p: Value| run(s, id, auto_emboss_params(p, auto && matches!(id, "solid.emboss" | "timeline.redefine")));
        let mut s = Session::default();
        let a = run(&mut s, "component.create", json!({"name":"Source","grounded":false}))["component"].as_u64().unwrap();
        run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}));
        let source_feature = s.model.state().bodies.first().unwrap().feature;
        let source_names = solidcraft_doc::naming::face_names(s.model.state().body("Sleeve").unwrap());
        let before = exact_cylinder_volume(&s);
        run(&mut s, "occurrence.move", json!({"occurrence":"Source:1","axis":[0,0,1],"angle":"90 deg","translate":[50,0,0]}));
        let second = run(&mut s, "occurrence.copy", json!({"component":a,"translate":[80,0,0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":"root"}));
        let author = run(&mut s, "component.create", json!({"name":"Author"}))["component"].as_u64().unwrap();
        run(&mut s, "occurrence.move", json!({"occurrence":"Author:1","axis":[1,0,0],"angle":"90 deg","translate":[-100,40,30]}));
        let author_second = run(&mut s, "occurrence.copy", json!({"component":author,"translate":[0,100,0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":author,"occurrence":author_second}));
        run(&mut s, "parameters.add", json!({"name":"badge_depth","expression":"1mm"}));
        run(&mut s, "sketch.create", json!({"plane":{"origin":[40.+pick_offset,0,0],"x_dir":[0,-1,0],"y_dir":[0,0,1]},"name":"Badge"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
        run(&mut s, "sketch.finish", json!({}));
        let placements = serde_json::to_value(&s.doc.occurrences).unwrap();
        let target = s
            .world_state()
            .unwrap()
            .bodies
            .iter()
            .find(|b| {
                b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap().contains(cad_values::Vec3::new(40.5 + pick_offset, 0., 7.5))
            })
            .unwrap()
            .name
            .clone();
        run(
            &mut s,
            "solid.emboss",
            json!({"sketch":"Badge","profiles":"all","face":[40.+pick_offset,0,7.5],"depth":"badge_depth","targets":[target.clone()]}),
        );
        let solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } = &s.doc.features.last().unwrap().kind else {
            panic!("missing selection");
        };
        assert_eq!(face.path, if pick_offset == 0. { s.doc.first_path(a) } else { vec![second] });
        assert_eq!(face.author_path, vec![author_second]);
        let state = s.model.state();
        let body = state.body("Sleeve").unwrap();
        assert_eq!(body.feature, source_feature);
        assert_eq!(s.doc.body_component("Sleeve", body.feature), a);
        assert_eq!(serde_json::to_value(&s.doc.occurrences).unwrap(), placements);
        let selected = s.doc.features.last().unwrap().face_names.first().unwrap();
        assert!(!selected.is_empty() && source_names.contains(selected), "{selected:?} not in {source_names:?}");
        assert!((exact_cylinder_volume(&s) - before - 21.).abs() < 0.02);
        let world = s.world_state().unwrap();
        for x in [39.5, 119.5] {
            assert!(
                world.bodies.iter().any(|b| b
                    .body
                    .mesh(&solidcraft_kernel::MeshTolerance::chord(0.001))
                    .unwrap()
                    .contains(cad_values::Vec3::new(x, 0., 7.5)))
            );
        }
        let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
        loaded.refresh();
        assert!(loaded.model.results.iter().all(|r| r.error.is_none()), "{:?}", loaded.model.results);
        run(&mut loaded, "parameters.change", json!({"name":"badge_depth","expression":"2mm"}));
        assert!((exact_cylinder_volume(&loaded) - before - 44.).abs() < 0.02);
        assert_eq!(loaded.doc.body_component("Sleeve", loaded.model.state().body("Sleeve").unwrap().feature), a);
        assert_eq!(serde_json::to_value(&loaded.doc.occurrences).unwrap(), placements);
        let feature = loaded.doc.features.last().unwrap().clone();
        run(&mut loaded, "component.activate", json!({"component":"root"}));
        run(
            &mut loaded,
            "timeline.redefine",
            json!({"feature":feature.id,"command":"solid.emboss","params":{"sketch":"Badge","profiles":"all","face":[40.+pick_offset,0,7.5],"depth":"badge_depth","targets":[target.clone()]}}),
        );
        assert_eq!(loaded.doc.feature(feature.id).unwrap().kind, feature.kind);
        assert_eq!(loaded.doc.feature(feature.id).unwrap().face_names, feature.face_names);
        run(
            &mut loaded,
            "timeline.redefine",
            json!({"feature":feature.id,"command":"solid.emboss","params":{"sketch":"Badge","profiles":"all","face":[40.+pick_offset,0,7.5],"depth":"3mm","targets":[target]}}),
        );
        assert!((exact_cylinder_volume(&loaded) - before - 69.).abs() < 0.02);
        let mut broken = loaded.doc.as_ref().clone();
        let id = broken.features.last().unwrap().id;
        let solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } = &mut broken.feature_mut(id).unwrap().kind else {
            panic!("missing selection");
        };
        face.path = vec![u64::MAX];
        let mut invalid = Session { doc: broken.into(), ..Default::default() };
        invalid.refresh();
        assert!(invalid.model.results.iter().find(|r| r.id == id).unwrap().error.as_ref().unwrap().contains("placement"));
        assert!((exact_cylinder_volume(&invalid) - before).abs() < 0.02);
    }
}

#[test]
fn cylinder_active_second_source_occurrence_authors_shared_geometry() {
    check_active_second_source(false);
    check_active_second_source(true);
}
fn check_active_second_source(auto: bool) {
    let run = |s: &mut Session, id: &str, p: Value| run(s, id, auto_emboss_params(p, auto && id == "solid.emboss"));
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name":"Source"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}));
    let before = exact_cylinder_volume(&s);
    let second = run(&mut s, "occurrence.copy", json!({"component":component,"translate":[80,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":component,"occurrence":second}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[80,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","profiles":"all","face":[80,10,7.5],"depth":1}));
    assert!((exact_cylinder_volume(&s) - before - 21.).abs() < 0.02);
    let solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } = &s.doc.features.last().unwrap().kind else {
        panic!("missing selection");
    };
    assert_eq!(face.path, vec![second]);
    assert_eq!(face.author_path, vec![second]);
    let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
    loaded.refresh();
    assert!(loaded.model.results.iter().all(|r| r.error.is_none()), "{:?}", loaded.model.results);
    assert!((exact_cylinder_volume(&loaded) - before - 21.).abs() < 0.02);
}

#[test]
fn cylinder_pending_leaf_or_ancestor_positions_require_capture_atomically() {
    for (ancestor, auto) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut s = Session::default();
        let parent = run(&mut s, "component.create", json!({"name":"Parent","grounded":false}))["occurrence"].as_u64().unwrap();
        let leaf = run(&mut s, "component.create", json!({"name":"Source"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}));
        run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "occurrence.move", json!({"occurrence":if ancestor {parent}else{leaf},"translate":[5,0,0],"capture":false}));
        let before = s.doc.to_json();
        let pending = s.pending_moves.clone();
        let volume = exact_cylinder_volume(&s);
        let error = s
            .execute("solid.emboss", &auto_emboss_params(json!({"sketch":"Badge","profiles":"all","face":[5,10,7.5],"depth":1}), auto))
            .unwrap_err()
            .to_string();
        assert!(error.contains("Capture Position"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.pending_moves, pending);
        assert_eq!(exact_cylinder_volume(&s), volume);
    }
}

#[test]
fn cylinder_pending_third_component_profile_requires_capture_atomically() {
    check_pending_third_profile(false);
    check_pending_third_profile(true);
}
fn check_pending_third_profile(auto: bool) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}));
    let profile_occurrence = run(&mut s, "component.create", json!({"name":"ProfileOwner","grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "component.create", json!({"name":"Author"}));
    run(&mut s, "occurrence.move", json!({"occurrence":profile_occurrence,"translate":[5,0,0],"capture":false}));
    let before = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let volume = exact_cylinder_volume(&s);
    let error = s
        .execute(
            "solid.emboss",
            &auto_emboss_params(json!({"sketch":"Badge","profiles":"all","face":[0,10,7.5],"depth":1,"targets":["Sleeve"]}), auto),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("Capture Position"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.pending_moves, pending);
    assert_eq!(exact_cylinder_volume(&s), volume);
}

#[test]
fn cylinder_body_offset_keeps_exact_profile_and_anchor_frames() {
    check_body_offset(false);
    check_body_offset(true);
}
fn check_body_offset(auto: bool) {
    let run = |s: &mut Session, id: &str, p: Value| run(s, id, auto_emboss_params(p, auto && id == "solid.emboss"));
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}));
    let before = exact_cylinder_volume(&s);
    let holder = run(&mut s, "component.create", json!({"name":"Holder","grounded":false}))["component"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":"Holder:1","translate":[0,50,0]}));
    std::sync::Arc::make_mut(&mut s.doc).body_components.insert("Sleeve".into(), holder);
    std::sync::Arc::make_mut(&mut s.doc)
        .body_offsets
        .insert("Sleeve".into(), [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., -50., 0., 1.]]);
    s.refresh();
    assert!(s.doc.body_offsets.contains_key("Sleeve"));
    let offset = s.doc.body_offsets["Sleeve"];
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","profiles":"all","face":[0,10,7.5],"depth":1,"targets":["Sleeve"]}));
    assert!((exact_cylinder_volume(&s) - before - 21.).abs() < 0.02);
    assert_eq!(s.doc.body_offsets["Sleeve"], offset);
    assert_eq!(s.doc.body_component("Sleeve", s.model.state().body("Sleeve").unwrap().feature), holder);
    assert!(
        s.world_state()
            .unwrap()
            .body("Sleeve")
            .unwrap()
            .body
            .mesh(&solidcraft_kernel::MeshTolerance::chord(0.001))
            .unwrap()
            .contains(cad_values::Vec3::new(0., 10.5, 7.5))
    );
}

#[test]
fn replace_face_align_remove() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.replace_face", json!({"faces": [[5, 5, 10]], "target": {"origin": [0, 0, 15], "normal": [0, 0, 1]}}));
    assert!(rel(volume(&mut s), 1500.0) < 1e-6);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "B"}));
    // B's top face onto A's top face: B turns over onto the plane of A's top, staying where it
    // is across it (#21331).
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_face": [55, 5, 10], "to_face": [5, 5, 10]}));
    let m = measure(&mut s);
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "B").unwrap().clone();
    let (lo, hi) = (b["bbox"]["min"].clone(), b["bbox"]["max"].clone());
    for (got, want) in [(&lo[0], 50.0), (&lo[2], 10.0), (&hi[0], 60.0), (&hi[2], 20.0)] {
        assert!((got.as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "{b}");
    }
    // Points only: a plain move.
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from": [0, 0, 10], "to": [0, 0, 30]}));
    let m = measure(&mut s);
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "B").unwrap().clone();
    assert!((b["bbox"]["min"][2].as_f64().unwrap_or(0.0) - 30.0).abs() < 1e-6, "{b}");
    run(&mut s, "solid.remove", json!({"bodies": ["B"]}));
    assert_eq!(measure(&mut s)["body_count"], 1);
}

/// A picked point that lies on no face is said to lie on no face, in a millimetre and an inch
/// design. Before, it was refused as "not supported yet: replacing a face that is not planar",
/// which blamed a face the pick never found. A point on a curved face still says that.
#[test]
fn replace_face_says_a_point_on_no_face_is_on_no_face() {
    let mut wrong = Vec::new();
    for inch in [false, true] {
        let mut s = Session::default();
        if inch {
            run(&mut s, "document.units", json!({"units": "in"}));
        }
        run(&mut s, "solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "10 mm", "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"radius": "3 mm", "height": "10 mm", "base": [30, 0, 0], "axis": "Z", "body_name": "C"}));
        let before = s.doc.to_json();
        for (point, want) in [
            // Inside the box, 5 mm from every face; far off the box; on the cylinder's curved side.
            ([5, 5, 5], "no face of `A` at [5, 5, 5]"),
            ([50, 5, 10], "no face of `A` at [50, 5, 10]"),
            ([33, 0, 5], "not planar"),
        ] {
            let body = if want == "not planar" { "C" } else { "A" };
            let said = s
                .execute("solid.replace_face", &json!({"faces": [point], "target": {"origin": [0, 0, 15], "normal": [0, 0, 1]}, "body": body}))
                .map_or_else(|e| e.to_string(), |_| "accepted".to_string());
            if !said.contains(want) {
                wrong.push(format!("{point:?} (inch: {inch}): {said}"));
            }
            assert_eq!(s.doc.to_json(), before, "a refusal leaves the design as it was");
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same refusal holds where the pick lies equally far from the faces of two bodies (which the
/// face lookup reports as a tie, not as a face): boxes 10 mm wide at x 0 and x 30, a pick between
/// them at x 20, 10 mm from each, with no `body` named. And the point is said as the caller gave
/// it: a box in a component moved 100 along x, picked at [105, 5, 5], off every face, is read in the
/// component's frame as [5, 5, 5], but the refusal names [105, 5, 5].
#[test]
fn replace_face_no_face_covers_a_tie_between_bodies_and_names_the_callers_point() {
    let mut wrong = Vec::new();
    let target = json!({"origin": [0, 0, 15], "normal": [0, 0, 1]});
    for inch in [false, true] {
        let mut s = Session::default();
        if inch {
            run(&mut s, "document.units", json!({"units": "in"}));
        }
        run(&mut s, "solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "10 mm", "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [30, 0, 0], "length": "10 mm", "width": "10 mm", "height": "10 mm", "body_name": "B"}));
        let before = s.doc.to_json();
        let said = s
            .execute("solid.replace_face", &json!({"faces": [[20, 5, 5]], "target": target.clone()}))
            .map_or_else(|e| e.to_string(), |_| "accepted".to_string());
        if !said.contains("no face of a body at [20, 5, 5]") {
            wrong.push(format!("tie (inch: {inch}): {said}"));
        }
        assert_eq!(s.doc.to_json(), before, "a refusal leaves the design as it was");

        let mut s = Session::default();
        if inch {
            run(&mut s, "document.units", json!({"units": "in"}));
        }
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "10 mm", "body_name": "A"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
        let before = s.doc.to_json();
        let said = s
            .execute("solid.replace_face", &json!({"faces": [[105, 5, 5]], "target": target.clone()}))
            .map_or_else(|e| e.to_string(), |_| "accepted".to_string());
        if !said.contains("no face of a body at [105, 5, 5]") {
            wrong.push(format!("placed (inch: {inch}): {said}"));
        }
        assert_eq!(s.doc.to_json(), before, "a refusal leaves the design as it was");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Replace Face with a target plane at an angle (roadmap item DM-1.4): the top of a
/// 10 × 10 × 15 box goes onto the plane x + z = 15 (z falls from 15 to 5 across the box), so the
/// volume is 10 · ∫₀¹⁰ (15 − x) dx = 1000, whichever way the target's normal points. Tilted the
/// other way (z − x = 15, z rises from 15 to 25) it is 2000. The box keeps its six faces.
#[test]
fn replace_face_puts_a_flat_face_onto_a_tilted_plane() {
    for (normal, want) in [([1, 0, 1], 1000.0), ([-1, 0, -1], 1000.0), ([-1, 0, 1], 2000.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 15, "body_name": "A"}));
        run(&mut s, "solid.replace_face", json!({"faces": [[5, 5, 15]], "target": {"origin": [0, 0, 15], "normal": normal}}));
        let v = volume(&mut s);
        assert!(rel(v, want) < 1e-9, "normal {normal:?}: volume {v}, want {want}");
        let m = measure(&mut s);
        assert_eq!(m["bodies"][0]["faces"], 6, "normal {normal:?}: {m}");
    }
    // Too steep: z = 15 − 3x reaches the bottom at x = 5, so the far side face would vanish. Stage 1
    // of the roadmap refuses a vanishing face, and the box stays as it was.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 15, "body_name": "A"}));
    let r = s.execute("solid.replace_face", &json!({"faces": [[5, 5, 15]], "target": {"origin": [0, 0, 15], "normal": [3, 0, 1]}}));
    let refused = r.as_ref().err().map(ToString::to_string).or_else(|| s.model.results.last().and_then(|r| r.error.clone()));
    assert!(refused.is_some(), "a face that would vanish is refused");
    assert!(rel(volume(&mut s), 1500.0) < 1e-9);
}

/// Align onto a cylinder's side is refused as a face that is not planar: a face's normal comes
/// from its exact plane, and a curved face has none. The display mesh's first triangle gave it
/// one, so the plate turned to that facet and stood half inside the rod. A mesh body has no exact
/// faces: its facet's own triangles still give the normal, as before.
#[test]
fn align_refuses_a_curved_face_and_still_takes_a_mesh_bodys_facet() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [60, 0, 0], "operation": "new_body", "body_name": "Rod"}));
    let features = s.doc.features.len();
    let e = s
        .execute("solid.align", &json!({"bodies": ["Plate"], "from_face": [10, 10, 5], "to_face": [70, 0, 15]}))
        .expect_err("a cylinder's side is not planar")
        .to_string();
    assert!(e.contains("`to_face` must be on a planar face"), "{e}");
    assert_eq!(s.doc.features.len(), features, "nothing is added");

    let dir = std::env::temp_dir().join(format!("solidcraft-align-mesh-facet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [100, 0, 0], "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    run(&mut s, "component.activate", json!({"component": "root"}));
    // The plate's underside onto the mesh cube's top facet: the plate sits on the cube, as on a
    // B-rep face.
    run(&mut s, "solid.align", json!({"bodies": ["Plate"], "from_face": [10, 10, 0], "to_face": [110, 10, 20]}));
    let m = measure(&mut s);
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Plate").unwrap().clone();
    let (lo, hi) = (b["bbox"]["min"].clone(), b["bbox"]["max"].clone());
    for (got, want) in [(&lo[0], 100.0), (&lo[2], 20.0), (&hi[0], 120.0), (&hi[2], 25.0)] {
        assert!((got.as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "{b}");
    }
}

#[test]
fn align_can_keep_the_offset_to_chosen_axes() {
    let aligned = |axes: Option<Value>| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [50, 20, 30], "length": 10, "width": 10, "height": 10, "body_name": "B"}));
        let mut p = json!({"bodies": ["A"], "from": [0, 0, 0], "to": [50, 20, 30]});
        if let Some(axes) = axes {
            p["axes"] = axes;
        }
        run(&mut s, "solid.align", p);
        s
    };
    let min = |s: &mut Session| {
        let m = measure(s);
        let a = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "A").unwrap().clone();
        let g = |i: usize| a["bbox"]["min"][i].as_f64().unwrap_or(f64::NAN);
        [g(0), g(1), g(2)]
    };
    let close = |got: [f64; 3], want: [f64; 3]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    assert!(close(min(&mut aligned(Some(json!([false, false, true])))), [0.0, 0.0, 30.0]));
    assert!(close(min(&mut aligned(Some(json!([true, false, false])))), [50.0, 0.0, 0.0]));
    assert!(close(min(&mut aligned(Some(json!([false, true, false])))), [0.0, 20.0, 0.0]));
    assert!(close(min(&mut aligned(Some(json!([true, true, true])))), [50.0, 20.0, 30.0]));
    assert!(close(min(&mut aligned(None)), [50.0, 20.0, 30.0]));

    // Refusal cases
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    for axes in [json!([false, false, false]), json!([true, false]), json!([true, false, "yes"])] {
        assert!(s.execute("solid.align", &json!({"bodies": ["A"], "from": [0, 0, 0], "to": [1, 2, 3], "axes": axes})).is_err(), "{axes}");
    }
    // Face/plane alignment cannot take an axis mask.
    assert!(
        s.execute("solid.align", &json!({"bodies": ["A"], "from_face": [5, 5, 10], "to_face": [5, 5, 20], "axes": [true, false, false]})).is_err()
    );

    // Normalisation: all axes true normalises to None in the saved feature
    let made = run(&mut s, "solid.align", json!({"bodies": ["A"], "from": [0, 0, 0], "to": [1, 2, 3], "axes": [true, true, true]}));
    let id = made["feature"].as_u64().expect("the feature id");
    let f = s.doc.feature(id).expect("the saved feature");
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Align { axes: None, .. }));
}

/// The z range and the x minimum of body `name`.
fn z_x(s: &mut Session, name: &str) -> (f64, f64, f64) {
    let m = measure(s);
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap().clone();
    let g = |k: &str, i: usize| b["bbox"][k][i].as_f64().unwrap_or(f64::NAN);
    (g("min", 2), g("max", 2), g("min", 0))
}

/// Align onto planes and the origin: a face goes flush onto an origin plane (turning to meet it),
/// onto an offset plane, a vertex onto the origin point, and a plane the bodies are aligned to
/// is followed when it moves.
#[test]
fn align_takes_planes_and_the_origin() {
    let boxed = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 20], "body_name": "C"}));
        s
    };
    // The bottom face onto XY: it already faces down, so it only drops; nothing slides across.
    let mut s = boxed();
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from_face": [55, 5, 20], "to_plane": "XY"}));
    let (lo, hi, x) = z_x(&mut s, "C");
    assert!(lo.abs() < 1e-6 && (hi - 10.0).abs() < 1e-6 && (x - 50.0).abs() < 1e-6, "{lo} {hi} {x}");
    // The top face onto XY: the body turns over (the face now faces down) and sits on the plane.
    let mut s = boxed();
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from_face": [55, 5, 30], "to_plane": "XY"}));
    let (lo, hi, _) = z_x(&mut s, "C");
    assert!(lo.abs() < 1e-6 && (hi - 10.0).abs() < 1e-6, "{lo} {hi}");
    assert!(measure(&mut s)["bodies"][0]["bbox"]["max"][2].as_f64().is_some());
    // A vertex onto the origin point.
    let mut s = boxed();
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from": {"snap": "vertex", "at": [50, 0, 20]}, "to": "origin"}));
    let (lo, _, x) = z_x(&mut s, "C");
    assert!(lo.abs() < 1e-6 && x.abs() < 1e-6, "{lo} {x}");
    // Onto an offset plane, and the bodies follow it when its distance changes.
    let mut s = boxed();
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "30 mm"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "lift", "name": "Shelf"}));
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from_face": [55, 5, 20], "to_plane": "Shelf"}));
    assert!((z_x(&mut s, "C").0 - 30.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "lift", "expression": "45 mm"}));
    assert!((z_x(&mut s, "C").0 - 45.0).abs() < 1e-6, "the bodies follow the plane");
    // A plane as the source: the bodies move with it onto a point.
    let mut s = boxed();
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from_plane": "XY", "to": [0, 0, 7]}));
    assert!((z_x(&mut s, "C").0 - 27.0).abs() < 1e-6);
    // One side is a plane or a point, not both; an unknown plane is refused.
    assert!(s.execute("solid.align", &json!({"bodies": ["C"], "from_plane": "XY", "from": [0, 0, 0], "to": [0, 0, 7]})).is_err());
    assert!(s.execute("solid.align", &json!({"bodies": ["C"], "from": [0, 0, 0], "to_plane": "Nowhere"})).is_err());
}

/// The bounding box of body `name`: min and max.
fn bounds(s: &mut Session, name: &str) -> ([f64; 3], [f64; 3]) {
    let m = measure(s);
    let b = m["bodies"].as_array().and_then(|bs| bs.iter().find(|b| b["name"] == name)).cloned().unwrap_or_else(|| panic!("no body {name}: {m}"));
    let g = |k: &str, i: usize| b["bbox"][k][i].as_f64().unwrap_or(f64::NAN);
    ([g("min", 0), g("min", 1), g("min", 2)], [g("max", 0), g("max", 1), g("max", 2)])
}

fn assert_bounds(s: &mut Session, name: &str, lo: [f64; 3], hi: [f64; 3]) {
    let (a, b) = bounds(s, name);
    let near = |x: [f64; 3], y: [f64; 3]| x.iter().zip(y).all(|(p, q)| (p - q).abs() < 1e-6);
    assert!(near(a, lo) && near(b, hi), "{name}: {a:?}..{b:?}, want {lo:?}..{hi:?}");
}

/// Align by frames (#6257): a body's face centre lands on a sketch circle's centre and follows it
/// when the parameter that places the circle changes; a turn about the target's z, a sketch point
/// as the target with a flip, and a frame on the body that follows the body's own edits.
#[test]
fn align_by_frames_follows_its_target() {
    // B is 10 x 20 x 10 at (50, 0, 20); sketch S on XY has a circle at (X, 5) and a point at (20, X).
    let target = || {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "X", "expression": "0 mm"}));
        run(&mut s, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": "H", "corner": [50, 0, 20], "body_name": "B"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.circle.center", json!({"center": ["X", 5], "radius": 3, "id": "ring"}));
        run(&mut s, "sketch.point", json!({"point": [20, "X"], "id": "p"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 30], [10, 30]], "ids": ["edge"]}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let bottom = json!({"face": [55, 10, 20]});
    let ring = json!({"sketch": "S", "curve": "ring"});
    // The bottom face (z down) onto the circle (z up): no turn, B sits on XY centred on it.
    let mut s = target();
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_frame": bottom, "to_frame": ring}));
    assert_bounds(&mut s, "B", [-5., -5., 0.], [5., 15., 10.]);
    // The circle moves: B follows it, and still does in the saved design.
    run(&mut s, "parameters.change", json!({"name": "X", "expression": "30 mm"}));
    assert_bounds(&mut s, "B", [25., -5., 0.], [35., 15., 10.]);
    let mut r = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_bounds(&mut r, "B", [25., -5., 0.], [35., 15., 10.]);
    // A quarter turn about the circle's z through its centre.
    let mut s = target();
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_frame": bottom, "to_frame": ring, "angle": 90}));
    assert_bounds(&mut s, "B", [-10., 0., 0.], [10., 10., 10.]);
    // The top face onto the sketch point, flipped (z along z): B hangs under XY. The frame on B
    // follows B's own height.
    let mut s = target();
    run(
        &mut s,
        "solid.align",
        json!({"bodies": ["B"], "from_frame": {"face": [55, 10, 30]}, "to_frame": {"sketch": "S", "point": "p"}, "flip": true}),
    );
    assert_bounds(&mut s, "B", [15., -10., -10.], [25., 10., 0.]);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "15 mm"}));
    assert_bounds(&mut s, "B", [15., -10., -15.], [25., 10., 0.]);
    // A face pick with an angle about the target face's normal, on a body that stays (one on B
    // would move away with it); a sketch frame onto a fixed point.
    let mut s = target();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 40, 0], "body_name": "T"}));
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from": [50, 0, 20], "to_face": [5, 45, 10], "angle": 0}));
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_frame": {"sketch": "S", "point": "p"}, "to": [20, 0, 5]}));
    // Refused: a side given twice, an angle with no target direction, a frame on the bodies that
    // move, unknown or wrong sketch geometry, ids out of range, a degenerate frame.
    let mut s = target();
    for bad in [
        json!({"from": [0, 0, 0], "from_frame": bottom, "to_frame": ring}),
        json!({"from_frame": bottom, "to_frame": ring, "to_plane": "XY"}),
        json!({"from_frame": bottom, "to": [0, 0, 0], "angle": 30}),
        json!({"from_frame": bottom, "to_frame": ring, "angle": "3 mm"}),
        json!({"from_frame": bottom, "to_frame": {"face": [55, 10, 30]}}),
        json!({"from_frame": bottom, "to_frame": {"sketch": "Nope", "point": "p"}}),
        json!({"from_frame": bottom, "to_frame": {"sketch": "S", "point": "zz"}}),
        json!({"from_frame": bottom, "to_frame": {"sketch": "S", "curve": "edge"}}),
        json!({"from_frame": bottom, "to_frame": {"sketch": "S", "point": "p", "curve": "ring"}}),
        json!({"from_frame": bottom, "to_frame": {"sketch": "S", "point": ""}}),
        json!({"from_frame": bottom, "to_frame": {"sketch": "S", "point": "q".repeat(300)}}),
        json!({"from_frame": bottom, "to_frame": {"frame": {"origin": [0, 0, 0], "z": [0, 0, 0]}}}),
        json!({"from_frame": {"face": "no such face"}, "to_frame": ring}),
    ] {
        let mut p = bad.clone();
        p["bodies"] = json!(["B"]);
        assert!(s.execute("solid.align", &p).is_err(), "{bad}");
    }
    // One frame does not move bodies of two components.
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "P"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    assert!(s.execute("solid.align", &json!({"bodies": ["B", "P"], "from_frame": bottom, "to_frame": ring})).is_err());
    assert!(!s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Align { .. })), "nothing refused was added");
    // A design file whose frame no longer resolves (here a degenerate one) fails the feature
    // with a message; it never panics.
    let mut s = target();
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_frame": bottom, "to_frame": ring}));
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    fn spoil(v: &mut Value) {
        match v {
            Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("align") => {
                o.insert(
                    "to_frame".into(),
                    json!({"type": "origin", "origin": {"occurrence": 0, "snap": {"type": "frame", "origin": [0, 0, 0], "z": [0, 0, 0]}}}),
                );
            }
            Value::Object(o) => o.values_mut().for_each(spoil),
            Value::Array(a) => a.iter_mut().for_each(spoil),
            _ => {}
        }
    }
    spoil(&mut v);
    let mut r = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
    measure(&mut r);
    assert!(r.model.results.iter().any(|x| x.error.as_deref().is_some_and(|e| e.contains("degenerate"))), "the Align reports its frame");
}

/// A groove of 120 turns coiled round a plain cylinder is cut (#32635). The groove meets the
/// cylinder in hundreds of short curves, and following them was stopped by a bound on the steps
/// of all of them together, fixed for a few dozen.
///
/// The volume cut is known without building anything. The section is a circle of radius 1.5 whose
/// centre is on the cylinder's wall (radius 8), carried round the axis by a screw motion, which
/// sweeps 2π times the section's first moment about the axis for each turn, whatever the pitch.
/// Inside the cylinder is the half of the circle nearer the axis: area π 1.5² / 2 = 3.534292, its
/// centroid 4 × 1.5 / (3π) = 0.636620 inside the wall, so 2π × 3.534292 × (8 − 0.636620) =
/// 163.5157 mm³ a turn, 19621.8855 for 120 turns.
///
/// The coil starts at y = 0, where the cylinder ends, and runs into it at 5 mm a turn, so the
/// half of the section on the far side of its centre is outside the cylinder until the turn has
/// carried it in: a point a above the centre for the first 2π a / 5 of the turn. That is
/// (2π / 5) × the moment of r × a over that quarter circle, (2π / 5) × (8 × 1.5³ / 3 − 1.5⁴ / 8) =
/// 10.5145 mm³ not cut. The other end is 200 mm inside the cylinder. Expected: 19611.3710 mm³;
/// the build takes 19611.3705.
#[test]
fn a_coil_of_120_turns_is_cut_from_a_cylinder() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 800, "axis": "y", "base": [0, -800, 0]}));
    let whole = volume(&mut s);
    run(
        &mut s,
        "solid.coil",
        json!({"axis": {"axis": "Y", "type": "world"}, "pitch": "5 mm", "diameter": "16 mm", "reversed": true, "operation": "cut",
            "revolutions": "120", "section_size": "3 mm", "targets": ["Body1"]}),
    );
    let cut = whole - volume(&mut s);
    assert!(rel(cut, 19611.3710) < 1e-5, "{cut}");
}

/// The edge of a square spring's inner wall takes a round after Offset Face moved that wall
/// (#38101). The round ends beside a corner of the moved wall's extended surface, where the
/// following of its middle stepped past the corner and stopped, and the round was refused.
///
/// The volume cut is known without building anything: (1 - pi/4) r^2 of the square corner, for
/// the walls meet at a right angle all along the edge, times the edge's length, a helix of
/// radius 4 and pitch 2, of 12.6060 mm in half a turn: 0.1082 mm3. The round's section lies a little
/// further out than the edge, under r of 4, so the exact volume is under 5% more.
#[test]
fn a_springs_moved_wall_takes_a_round_on_its_edge() {
    use std::f64::consts::{PI, TAU};
    for (turns, edge) in [(0.5, [1.588592, 3.671019, 0.87]), (1.0, [-3.236068, 2.351141, 1.3])] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.coil",
            json!({"diameter": 10, "pitch": 2, "revolutions": turns, "section": "square", "section_size": 1, "body_name": "Spring"}),
        );
        let middle = PI * turns;
        run(
            &mut s,
            "solid.offset_face",
            json!({"faces": [[4.5 * middle.det_cos(), 4.5 * middle.det_sin(), turns]], "body": "Spring", "distance": 0.5}),
        );
        let whole = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 0.2}));
        let cut = whole - volume(&mut s);
        let edge = turns * ((TAU * 4.0) * (TAU * 4.0) + 4.0).sqrt();
        let want = (1.0 - PI / 4.0) * 0.2 * 0.2 * edge;
        assert!(rel(cut, want) < 0.05, "{turns} turns: {cut} for {want}");
    }
}

#[test]
fn coil_and_loft_to_a_point() {
    use std::f64::consts::{PI, TAU};
    let mut s = Session::default();
    run(&mut s, "solid.coil", json!({"diameter": 40, "revolutions": 2, "pitch": 8, "section_size": 4}));
    assert!(rel(volume(&mut s), PI * 4.0 * TAU * 20.0 * 2.0) < 1e-3, "{}", volume(&mut s));
    // Height and revolutions give the pitch; a square section outside the diameter.
    let mut s = Session::default();
    run(
        &mut s,
        "solid.coil",
        json!({"diameter": 40, "revolutions": 1.5, "height": 15, "section": "square", "section_size": 2, "section_position": "outside", "axis": "X"}),
    );
    assert!(rel(volume(&mut s), 4.0 * TAU * 21.0 * 1.5) < 1e-3, "{}", volume(&mut s));
    // Pitch 1 under a 4 mm circle (radius 2, centred at radius 20): three discs 1 apart in every
    // half-plane. Two adjacent lenses, each 2R² acos(d/2R) − (d/2)√(4R² − d²) = 8 acos(¼) − ½√15, and
    // the outer pair's lens lies inside the middle disc. Pappus over the turns: 2π · 20 · (3·4π − 2·lens).
    let mut s = Session::default();
    run(&mut s, "solid.coil", json!({"diameter": 40, "pitch": 1, "revolutions": 3, "section_size": 4}));
    let want = std::f64::consts::TAU * 20.0 * (12.0 * std::f64::consts::PI - 16.0 * 0.25f64.det_acos() + 15f64.sqrt());
    assert!(rel(volume(&mut s), want) < 1e-9, "{}", volume(&mut s));
    assert!(s.execute("solid.coil", &json!({"diameter": 40, "section_size": 4, "pitch": 8})).is_err(), "two of three");
    // Pyramid: a square lofted to a point.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Base"}, {"sketch": "Top", "point": "apex"}]}));
    assert!(rel(volume(&mut s), 400.0 * 30.0 / 3.0) < 1e-6);
    assert!(s.execute("solid.loft", &json!({"sections": [{"sketch": "Base"}, {"sketch": "Top", "point": "nope"}]})).is_err());
    // #24862: the apex named by the id of a point a coincident constraint merged into another
    // (`c1.center` into `l1.end`), as the sketch commands read it. The same pyramid.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Top"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, 0], [0, 0]], "construction": true, "connect": false}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2, "construction": true, "connect": false}));
    let r = run(&mut s, "sketch.constraint.coincident", json!({"a": "c1.center", "b": "l1.end"}));
    assert_eq!(r["point"], "l1.end", "{r}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Base"}, {"sketch": "Top", "point": "c1.center"}]}));
    assert!(rel(volume(&mut s), 400.0 * 30.0 / 3.0) < 1e-6, "{}", volume(&mut s));
}

/// #12195: a loft that closes at a sketch point takes a `tip`. The 20 mm square to the point 30
/// above its centre: pointed (the default) is the pyramid, 400 x 30 / 3 = 4000; tangent is a
/// dome whose section at height z is the square scaled by sqrt(1 - (z / 30)^2), so
/// 400 x 30 x 2/3 = 8000, and the same with the point off the centre. Only a tangent tip is
/// saved. A tip that is neither, a tip on a profile section, and a tangent tip with guide rails
/// are refused and leave the design as it was.
#[test]
fn a_loft_to_a_point_takes_a_tangent_tip() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
    run(&mut s, "sketch.point", json!({"point": [6, -4], "id": "aside"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [0, -30]], "ids": ["edge"]}));
    run(&mut s, "sketch.finish", json!({}));
    let loft = |tip: Value, point: &str, name: &str| {
        let mut top = json!({"sketch": "Top", "point": point});
        if !tip.is_null() {
            top["tip"] = tip;
        }
        json!({"sections": [{"sketch": "Base"}, top], "operation": "new", "body_name": name})
    };
    run(&mut s, "solid.loft", loft(Value::Null, "apex", "Pyramid"));
    run(&mut s, "solid.loft", loft(json!("pointed"), "apex", "Pointed"));
    run(&mut s, "solid.loft", loft(json!("Tangent"), "apex", "Dome"));
    run(&mut s, "solid.loft", loft(json!("tangent"), "aside", "Leaning"));
    assert!(rel(body_volume(&s, "Pyramid"), 4000.0) < 1e-9, "{}", body_volume(&s, "Pyramid"));
    assert!(rel(body_volume(&s, "Pointed"), 4000.0) < 1e-9, "{}", body_volume(&s, "Pointed"));
    assert!(rel(body_volume(&s, "Dome"), 8000.0) < 1e-7, "{}", body_volume(&s, "Dome"));
    assert!(rel(body_volume(&s, "Leaning"), 8000.0) < 1e-7, "{}", body_volume(&s, "Leaning"));
    // What each loft saves for its point section's tip: nothing when pointed, `tangent` otherwise.
    let saved: Vec<Value> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Loft { sections, .. } => sections.last().map(|sec| serde_json::to_value(sec).unwrap()["tip"].clone()),
            _ => None,
        })
        .collect();
    assert_eq!(saved, [Value::Null, Value::Null, json!("tangent"), json!("tangent")]);
    let before = s.doc.to_json();
    for bad in [
        loft(json!("round"), "apex", "X"),
        loft(json!(1), "apex", "X"),
        json!({"sections": [{"sketch": "Base", "tip": "tangent"}, {"sketch": "Top", "point": "apex"}]}),
    ] {
        assert!(s.execute("solid.loft", &bad).unwrap_err().to_string().contains("tip"), "{bad}");
    }
    let mut railed = loft(json!("tangent"), "apex", "X");
    railed["rails"] = json!([{"sketch": "Rail", "curves": ["edge"]}]);
    let refusal = s.execute("solid.loft", &railed).unwrap_err().to_string();
    assert!(refusal.contains("not supported yet: a tangent `tip`"), "{refusal}");
    assert_eq!(s.doc.to_json(), before);
}

/// #15860: a loft of three or more sections may start or end at a sketch point. Sections that all
/// lie on one cone or pyramid with that point as its apex loft into that solid exactly: each wall
/// runs through its piece of every section, placed along the loft by the distance between the
/// sections' centres, so on a generator through the apex the rows are evenly spread along it
/// and the skinned wall is the straight generator. A circle of radius 15 at z = 0 and of 10 at
/// z = 10 on to the point at z = 30 are the cone of radius 15 and height 30: π · 15² · 30 / 3.
/// A 20 mm square at z = 0 and a 10 mm one at z = 10 on to the point at z = 20 are the pyramid
/// 400 · 20 / 3. The point first gives the same solids. Sections not on one cone (a circle to a
/// rounded rectangle to a point) build one closed valid solid, inside the box of its sections and
/// point. A point in the middle and two points are refused, and leave the design as it was.
/// Guide rails through every section on to the point give the cone along its side line, and a
/// larger hull bowed out past it.
#[test]
fn a_loft_of_three_or_more_sections_closes_at_a_point() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    let plane = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    for (name, z, r) in [("C0", 0.0, 15.0), ("C10", 10.0, 10.0)] {
        run(&mut s, "sketch.create", json!({"plane": plane(z), "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, z, h) in [("S0", 0.0, 10.0), ("S10", 10.0, 5.0)] {
        run(&mut s, "sketch.create", json!({"plane": plane(z), "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-h, -h], "p1": [h, h]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, z) in [("P20", 20.0), ("P30", 30.0)] {
        run(&mut s, "sketch.create", json!({"plane": plane(z), "name": name}));
        run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"plane": plane(15.0), "name": "Slot"}));
    run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-12, -5], "p1": [12, 5], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let loft = |sections: Value, name: &str| json!({"sections": sections, "operation": "new", "body_name": name});
    let apex = |sketch: &str| json!({"sketch": sketch, "point": "apex"});
    let sec = |sketch: &str| json!({"sketch": sketch});
    run(&mut s, "solid.loft", loft(json!([sec("C0"), sec("C10"), apex("P30")]), "Cone"));
    run(&mut s, "solid.loft", loft(json!([apex("P30"), sec("C10"), sec("C0")]), "ConeFromTip"));
    run(&mut s, "solid.loft", loft(json!([sec("S0"), sec("S10"), apex("P20")]), "Pyramid"));
    run(&mut s, "solid.loft", loft(json!([apex("P20"), sec("S10"), sec("S0")]), "PyramidFromTip"));
    let cone = PI * 225.0 * 30.0 / 3.0;
    let pyramid = 400.0 * 20.0 / 3.0;
    for (body, want) in [("Cone", cone), ("ConeFromTip", cone), ("Pyramid", pyramid), ("PyramidFromTip", pyramid)] {
        let got = body_volume(&s, body);
        assert!(rel(got, want) < 1e-6, "{body}: {got}, want {want}");
    }
    // a circle, a rounded slot and a point: one closed valid solid inside their box
    run(&mut s, "solid.loft", loft(json!([sec("C0"), sec("Slot"), apex("P30")]), "Hull"));
    {
        let st = s.model.state();
        let hull = &st.body("Hull").unwrap().body;
        assert!(hull.validity().is_empty(), "{:?}", hull.validity());
        let m = solidcraft_kernel::measure(hull).unwrap();
        // under the cylinder of radius 15 and height 30 round the sections and the point
        assert!(m.volume > 0.0 && m.volume < PI * 225.0 * 30.0, "{}", m.volume);
    }
    let before = s.doc.to_json();
    for (bad, why) in [
        (loft(json!([sec("C0"), apex("P20"), sec("C10")]), "X"), "first or last"),
        (loft(json!([apex("P20"), sec("C10"), apex("P30")]), "X"), "first or last"),
    ] {
        let refusal = s.execute("solid.loft", &bad).unwrap_err().to_string();
        assert!(refusal.contains(why), "{bad}: {refusal}");
        // a refused loft leaves the design as it was (#34991 review)
        assert_eq!(s.doc.to_json(), before, "{bad}");
    }
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[15, 0], [0, -30]], "ids": ["edge"]}));
    run(&mut s, "sketch.finish", json!({}));
    // (#15860, the boat hull) guide rails through every section on to the point: a rail along
    // the cone's own side line gives the cone; a rail bowed out past it (through r = 10 at
    // z = 10 as the section is, but r = 7 at z = 20 against the cone's 5) a larger hull that
    // still closes at the point
    let mut railed = loft(json!([sec("C0"), sec("C10"), apex("P30")]), "Railed");
    railed["rails"] = json!([{"sketch": "Rail", "curves": ["edge"]}]);
    run(&mut s, "solid.loft", railed);
    let got = body_volume(&s, "Railed");
    assert!(rel(got, cone) < 1e-4, "a rail along the cone's side: {got}, want {cone}");
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Bowed"}));
    run(&mut s, "sketch.line", json!({"points": [[15, 0], [10, -10], [7, -20], [0, -30]], "ids": ["k1", "k2", "k3"]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut bowed = loft(json!([sec("C0"), sec("C10"), apex("P30")]), "Bowed");
    bowed["rails"] = json!([{"sketch": "Bowed", "curves": ["k1", "k2", "k3"]}]);
    run(&mut s, "solid.loft", bowed);
    let st = s.model.state();
    let hull = &st.body("Bowed").unwrap().body;
    assert!(hull.validity().is_empty(), "{:?}", hull.validity());
    let m = solidcraft_kernel::measure(hull).unwrap();
    assert!(m.volume > cone * 1.02 && m.volume < PI * 225.0 * 30.0, "a bowed rail: {} against the cone's {cone}", m.volume);
    assert_ne!(before, s.doc.to_json(), "the rail sketches were added");
}

/// #34991 review: a loft to a point whose point is not past its last section is refused, with
/// its reason, and leaves the design as it was. Circles of radius 15 at z = 0 and 10 at z = 20
/// on to a point at z = 10 (between them) or at z = -10 (behind the base) would run the walls
/// from the last circle back through the first to reach the point, folding through themselves;
/// both are refused, with the point first too. The same circles on to the point at z = 30 build
/// one valid solid, so the refusal is the point's place, not the sections.
#[test]
fn a_loft_to_a_point_not_past_its_last_section_is_refused() {
    let mut s = Session::default();
    let plane = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    for (name, z, r) in [("C0", 0.0, 15.0), ("C20", 20.0, 10.0)] {
        run(&mut s, "sketch.create", json!({"plane": plane(z), "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, z) in [("Between", 10.0), ("Behind", -10.0), ("Past", 30.0)] {
        run(&mut s, "sketch.create", json!({"plane": plane(z), "name": name}));
        run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let loft = |sections: Value| json!({"sections": sections, "operation": "new", "body_name": "Tip"});
    let apex = |sketch: &str| json!({"sketch": sketch, "point": "apex"});
    let sec = |sketch: &str| json!({"sketch": sketch});
    let before = s.doc.to_json();
    for point in ["Between", "Behind"] {
        for bad in [loft(json!([sec("C0"), sec("C20"), apex(point)])), loft(json!([apex(point), sec("C20"), sec("C0")]))] {
            let refusal = s.execute("solid.loft", &bad).unwrap_err().to_string();
            assert!(refusal.contains("past the last section"), "{bad}: {refusal}");
            assert_eq!(s.doc.to_json(), before, "{bad}");
        }
    }
    run(&mut s, "solid.loft", loft(json!([sec("C0"), sec("C20"), apex("Past")])));
    let st = s.model.state();
    let tip = &st.body("Tip").unwrap().body;
    assert!(tip.validity().is_empty(), "{:?}", tip.validity());
}

/// #34991 review: `loft-point-three-sections-0.69.0.sc`, saved by the 0.69.0 release, holds the
/// issue's loft (#15860): a circle of radius 15 at z = 0, one of 10 at z = 20 and a point at
/// z = 30, which 0.69.0 refused ("not supported yet: a point section in a loft of more than
/// two"), so the file has no result for it. Opened, it builds one closed valid solid of two
/// faces, its base the disc of radius 15 and one wall through the circle of radius 10 at z = 20
/// on to the point, from z = 0 to z = 30, and each circle is the solid's section at its height
/// (a point just inside it is in, one just outside out). The three sections are not on one cone
/// (the one through the two circles has its apex at z = 60), so the volume has no closed form;
/// it lies between the frustum through the two circles plus the cone from the upper circle to
/// the point, π · 20 / 3 · (15² + 10² + 15 · 10) + π · 10² · 10 / 3 (the wall bows out past
/// those straight pieces), and the cylinder of radius 15 and height 30. The probes and the
/// checks of faces, extent and sections follow @bherbruck's version of this test.
#[test]
fn a_loft_to_a_point_saved_by_0_69_0_builds_on_open() {
    use std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-point-three-sections-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    s.settle_recheck(true);
    let st = s.model.state();
    let tip = &st.body("Tip").expect("the loft built on open").body;
    assert!(tip.validity().is_empty(), "{:?}", tip.validity());
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Tip"]}));
    let b = &measured["bodies"][0];
    assert_eq!(
        (b["closed"].as_bool(), b["kernel"]["faces"].as_u64(), b["face_types"]["plane"].as_u64()),
        (Some(true), Some(2), Some(1)),
        "{measured}"
    );
    assert!(
        b["bbox"]["min"][2].as_f64().is_some_and(|z| z.abs() < 1e-9) && b["bbox"]["max"][2].as_f64().is_some_and(|z| (z - 30.0).abs() < 1e-9),
        "from the base to the point: {measured}"
    );
    let probes = json!([[14.99, 0, 1e-3], [15.01, 0, 1e-3], [0, 9.99, 20], [0, 10.01, 20], [0, 0, 29.99], [0, 0, 30.01]]);
    let got = run(&mut s, "inspect.classify_points", json!({"body": "Tip", "points": probes}));
    let classes: Vec<&str> = got["results"].as_array().into_iter().flatten().filter_map(|r| r["class"].as_str()).collect();
    assert_eq!(classes, ["inside", "outside", "inside", "outside", "inside", "outside"], "{got}");
    let st = s.model.state();
    let tip = &st.body("Tip").expect("the loft built on open").body;
    let m = solidcraft_kernel::measure(tip).unwrap();
    let low = PI * 20.0 / 3.0 * (225.0 + 100.0 + 150.0) + PI * 100.0 * 10.0 / 3.0;
    let high = PI * 225.0 * 30.0;
    assert!(m.volume > low && m.volume < high, "{} not in ({low}, {high})", m.volume);
}

/// #34991 review: a loft of three or more sections to a point makes each drawn curve of its
/// sections one wall, as a loft between two sections does (#17014). A closed fit spline through
/// five points (five spans) and a circle on to a point has the walls of the spline-to-circle
/// loft and one cap, its base, where each span made a wall of its own before (six faces). And
/// the base may face the point or away from it: the 20 mm square, the 10 mm square and the point
/// at z = 20 drawn on planes facing down are the pyramid 400 · 20 / 3, as on planes facing up.
#[test]
fn a_loft_to_a_point_through_sections_makes_one_wall_per_drawn_curve() {
    let mut s = Session::default();
    let plane = |z: f64, y: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, y, 0]});
    run(&mut s, "sketch.create", json!({"plane": plane(0.0, 1.0), "name": "Spline"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points": [[0, 12], [-11.41, 3.71], [-7.05, -9.71], [7.05, -9.71], [11.41, 3.71]], "periodic": true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": plane(10.0, 1.0), "name": "Circle"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 6}));
    run(&mut s, "sketch.finish", json!({}));
    for (name, z, y) in [("Tip", 30.0, 1.0), ("Down20", 20.0, -1.0)] {
        run(&mut s, "sketch.create", json!({"plane": plane(z, y), "name": name}));
        run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for (name, z, h) in [("Down0", 0.0, 10.0), ("Down10", 10.0, 5.0)] {
        run(&mut s, "sketch.create", json!({"plane": plane(z, -1.0), "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-h, -h], "p1": [h, h]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sec = |sketch: &str| json!({"sketch": sketch});
    let apex = |sketch: &str| json!({"sketch": sketch, "point": "apex"});
    let loft = |sections: Value, name: &str| json!({"sections": sections, "operation": "new", "body_name": name});
    run(&mut s, "solid.loft", loft(json!([sec("Spline"), sec("Circle")]), "Between"));
    run(&mut s, "solid.loft", loft(json!([sec("Spline"), sec("Circle"), apex("Tip")]), "ToPoint"));
    run(&mut s, "solid.loft", loft(json!([sec("Down0"), sec("Down10"), apex("Down20")]), "PyramidDown"));
    let st = s.model.state();
    let faces = |name: &str| st.body(name).unwrap().body.face_count();
    let to_point = &st.body("ToPoint").unwrap().body;
    assert!(to_point.validity().is_empty(), "{:?}", to_point.validity());
    // the plain loft's walls and its two caps; the loft to the point's walls and its base
    let (walls, plain) = (faces("ToPoint") - 1, faces("Between") - 2);
    // each section is one drawn curve, so each loft has one wall (#34991 review)
    assert_eq!(plain, 1, "walls of the plain loft");
    assert_eq!(walls, 1, "walls of the loft to the point; five would be one per span of the spline");
    let pyramid = &st.body("PyramidDown").unwrap().body;
    assert!(pyramid.validity().is_empty(), "{:?}", pyramid.validity());
    let got = solidcraft_kernel::measure(pyramid).unwrap().volume;
    assert!(rel(got, 400.0 * 20.0 / 3.0) < 1e-6, "{got}");
    // a guide rail keeps that: the rail from the spline's point (0, 12) through the circle's
    // (0, 6) at z = 10 to the point, on the plane x = 0 (#34991 review)
    let yz = json!({"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": yz, "name": "Rail"}));
    run(&mut s, "sketch.line", json!({"points": [[12, 0], [6, 10], [0, 30]], "ids": ["r1", "r2"]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut railed = loft(json!([sec("Spline"), sec("Circle"), apex("Tip")]), "Railed");
    railed["rails"] = json!([{"sketch": "Rail", "curves": ["r1", "r2"]}]);
    run(&mut s, "solid.loft", railed);
    let st = s.model.state();
    let faces = |name: &str| st.body(name).unwrap().body.face_count();
    let hull = &st.body("Railed").unwrap().body;
    assert!(hull.validity().is_empty(), "{:?}", hull.validity());
    assert_eq!(faces("Railed") - 1, 1, "walls of the railed loft to the point: one per drawn curve, not per span");
}

/// #21216: a flat face of a body is a loft section, as it is Extrude's profile. The 20 mm square
/// top of `Low` (z = 10) to the 10 mm square bottom of `High` (z = 30): a frustum of square
/// sections, h/3 · (A₁ + A₂ + √(A₁A₂)) = 20/3 · (400 + 100 + 200). The section follows its face:
/// `Low` 14 high leaves 16 between them, 16/3 · 700.
/// #32220: a loft redefined to end at a point of a sketch made after it is refused for the order,
/// in the words a profile section from that sketch is, and not as a point the sketch lacks (the
/// point is there; the sketch is not built yet where the loft stands). A point the sketch does
/// lack is still named, and the same redefine with the sketch made before the loft builds.
#[test]
fn a_loft_redefined_to_a_point_of_a_later_sketch_says_the_sketch_must_come_earlier() {
    let build = |apex_first: bool| {
        let mut s = Session::default();
        let apex = |s: &mut Session| {
            run(s, "sketch.create", json!({"name": "S3", "plane": "XY", "offset": 50}));
            run(s, "sketch.point", json!({"point": [0, 0], "id": "p1"}));
            run(s, "sketch.finish", json!({}));
        };
        run(&mut s, "sketch.create", json!({"name": "S1", "plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"name": "S2", "plane": "XY", "offset": 30}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        if apex_first {
            apex(&mut s);
        }
        run(&mut s, "solid.loft", json!({"name": "L1", "sections": [{"sketch": "S1"}, {"sketch": "S2"}]}));
        if !apex_first {
            apex(&mut s);
        }
        s
    };
    let redefine = |s: &mut Session, point: &str| {
        let to = json!({"name": "L1", "sections": [{"sketch": "S1"}, {"sketch": "S3", "point": point, "tip": "tangent"}]});
        s.execute("timeline.redefine", &json!({"feature": "L1", "command": "solid.loft", "params": to}))
    };
    let mut later = build(false);
    let before = later.doc.to_json();
    let e = redefine(&mut later, "p1").err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("unknown sketch `S3` (it must come earlier in the timeline)"), "{e}");
    assert!(!e.contains("no point"), "{e}");
    assert_eq!(later.doc.to_json(), before, "the refusal leaves the design as it was");

    let mut earlier = build(true);
    let e = redefine(&mut earlier, "nope").err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("no point `nope` in the section's sketch"), "{e}");
    redefine(&mut earlier, "p1").unwrap();
}

#[test]
fn a_flat_body_face_is_a_loft_section_and_the_loft_follows_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [-10, -10, 0], "body_name": "Low", "name": "LowBox"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 30], "body_name": "High"}));
    let before = s.doc.to_json();
    run(&mut s, "solid.loft", json!({"sections": [{"face": [0, 0, 10]}, {"face": [1, 2, 30], "body": "High"}], "body_name": "Neck"}));
    assert!(s.active_sketch.is_none(), "the face sections' sketches are not left open");
    let frustum = |h: f64| h / 3.0 * 700.0;
    assert!(rel(body_volume(&s, "Neck"), frustum(20.0)) < 1e-9, "{}", body_volume(&s, "Neck"));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(rel(body_volume(&reopened, "Neck"), frustum(20.0)) < 1e-9);
    run(&mut s, "timeline.edit", json!({"feature": "LowBox", "set": {"height": "14"}}));
    assert!(rel(body_volume(&s, "Neck"), frustum(16.0)) < 1e-9, "the section stayed where the face was: {}", body_volume(&s, "Neck"));
    // A face section joins as a sketch section does; named targets join both boxes.
    let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
    run(&mut s, "solid.loft", json!({"sections": [{"face": [0, 0, 10]}, {"face": [0, 0, 30]}], "operation": "join", "targets": ["Low", "High"]}));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(rel(volume(&mut s), 4000.0 + 1000.0 + frustum(20.0)) < 1e-9, "{}", volume(&mut s));
    // No face there, a point as near one body as the other, a curved face, a face given with a
    // sketch: refused, the design unchanged.
    let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 5, "base": [40, 0, 0]}));
    let before = s.doc.to_json();
    for (sections, why) in [
        (json!([{"face": [0, 0, 10]}, {"face": [0, 0, 100]}]), "no body face"),
        (json!([{"face": [0, 0, 10]}, {"face": [0, 0, 20]}]), "name one with the section's `body`"),
        (json!([{"face": [0, 0, 10]}, {"face": [43, 0, 2]}]), "planar"),
        (json!([{"face": [0, 0, 10], "sketch": "Sketch1"}, {"face": [0, 0, 30]}]), "not both"),
        (json!([{"face": "top"}, {"face": [0, 0, 30]}]), "point"),
    ] {
        let e = s.execute("solid.loft", &json!({"sections": sections})).unwrap_err().to_string();
        assert!(e.contains(why), "{sections}: {e}");
        assert_eq!(s.doc.to_json(), before, "{sections}");
    }
}

/// #17066: a loft between two bodies, from the top of a Ø50 x 10 cylinder (z = 10) to the bottom
/// of a Ø20 one standing 10 above it (z = 20), took sketches only and spanned the whole lower
/// body. With the two round faces as its sections it is the frustum between them,
/// π · 10 / 3 · (25² + 25 · 10 + 10²), as a new body or joined to the lower cylinder (π · 25² · 10
/// more), the upper body left as it was.
#[test]
fn a_loft_between_round_faces_of_two_bodies_is_the_frustum_between_them() {
    use std::f64::consts::PI;
    let frustum = PI * 10.0 / 3.0 * (625.0 + 250.0 + 100.0);
    for (operation, body, want) in [("new", "Neck", frustum), ("join", "Low", PI * 625.0 * 10.0 + frustum)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 10, "body_name": "Low"}));
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "base": [0, 0, 20], "body_name": "High"}));
        let mut loft = json!({"sections": [{"face": [0, 0, 10], "body": "Low"}, {"face": [0, 0, 20], "body": "High"}], "operation": operation});
        if operation == "new" {
            loft["body_name"] = json!("Neck");
        } else {
            loft["targets"] = json!(["Low"]);
        }
        run(&mut s, "solid.loft", loft);
        assert!(rel(body_volume(&s, body), want) < 1e-9, "{operation}: {}", body_volume(&s, body));
        assert!(rel(body_volume(&s, "High"), PI * 100.0 * 10.0) < 1e-9, "{operation}: {}", body_volume(&s, "High"));
    }
}

/// A coil cut wider than its pitch: the design's tube (radius 7 to 12, 10 long) less a coil whose
/// section is 1.7 wide at radius 6 and 0.6 wide at radius 8, at pitch 1.6, 8 turns. The groove's
/// width at radius r in the wall is 5 − 0.55 r, so the removed volume is (2π/1.6) · 10 · ∫₇⁸ (5 − 0.55 r) r dr.
#[test]
fn a_coil_cut_wider_than_its_pitch_removes_the_union_of_its_turns_in_the_app() {
    use std::f64::consts::{PI, TAU};
    const DESIGN: &str = r#"{"format":"solidcraft/55","name":"sc-coil-section-wider-than-pitch","units":"mm","params":[],"features":[{"id":1,"name":"Sketch1","suppressed":false,"type":"sketch","plane":{"type":"custom","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}},"sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},{"id":"p1","pos":[0,7],"fixed":false},{"id":"p2","pos":[10,7],"fixed":false},{"id":"p3","pos":[10,12],"fixed":false},{"id":"p4","pos":[0,12],"fixed":false}],"curves":[{"id":"l1","type":"line","a":1,"b":2,"construction":false},{"id":"l2","type":"line","a":2,"b":3,"construction":false},{"id":"l3","type":"line","a":3,"b":4,"construction":false},{"id":"l4","type":"line","a":4,"b":1,"construction":false}],"constraints":[],"counters":{"l":4,"a":0,"c":0,"p":5}}},{"id":2,"name":"Revolve1","suppressed":false,"type":"revolve","sketch":1,"profiles":{"type":"all"},"axis":{"type":"sketch_axis","axis":"x"},"angle":"360 deg","operation":"new_body","convention":"sketch_normal"},{"id":3,"name":"Sketch2","suppressed":false,"type":"sketch","plane":{"type":"custom","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}},"sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},{"id":"p1","pos":[-1.3,8],"fixed":false},{"id":"p2","pos":[-0.7,8],"fixed":false},{"id":"p3","pos":[-0.15,6],"fixed":false},{"id":"p4","pos":[-1.85,6],"fixed":false}],"curves":[{"id":"l1","type":"line","a":1,"b":2,"construction":false},{"id":"l2","type":"line","a":2,"b":3,"construction":false},{"id":"l3","type":"line","a":3,"b":4,"construction":false},{"id":"l4","type":"line","a":4,"b":1,"construction":false}],"constraints":[],"counters":{"l":4,"a":0,"c":0,"p":5}}},{"id":4,"name":"Coil1","suppressed":false,"type":"coil","base":[-1,0,0],"axis":[1,0,0],"sketch":3,"profiles":{"type":"all"},"pitch":"1.6","turns":"8","operation":"cut"}],"next_id":5}"#;
    let mut s = Session { doc: solidcraft_doc::Document::from_json(DESIGN).unwrap().into(), ..Default::default() };
    s.refresh();
    assert!(s.model.results.iter().all(|f| f.error.is_none()), "{:?}", s.model.results);
    let want = PI * (144.0 - 49.0) * 10.0 - (TAU / 1.6) * 10.0 * (2.5 * (64.0 - 49.0) - (0.55 / 3.0) * (512.0 - 343.0));
    assert!(rel(volume(&mut s), want) < 1e-9, "{}", volume(&mut s));
}

/// #20736: `height_measure: overall` sets the coil's height end to end. The section reaches past
/// the centre line at both ends by its size along the axis: the section's size with axial ends, its
/// size times the cosine of the pitch angle with square ends. The issue's own example, a round 2 mm
/// section, 20 across, pitch 7, overall 42, touches planes 42 apart; square sections give exact corners.
#[test]
fn a_coils_overall_height_is_its_height_end_to_end() {
    let span = |p: Value| {
        let mut s = Session::default();
        let mut p = p;
        p["body_name"] = json!("Coil");
        run(&mut s, "solid.coil", p);
        let (lo, hi, _) = z_x(&mut s, "Coil");
        hi - lo
    };
    let round = json!({"diameter": 20, "height": 42, "pitch": 7, "section_size": 2, "height_measure": "overall"});
    assert!((span(round) - 42.0).abs() < 0.02, "the issue's coil");
    let square = |end: &str, measure: &str, size: f64| {
        span(json!({"diameter": 20, "height": 30, "pitch": 9, "section": "square", "section_size": size,
            "section_position": "outside", "end_cut": end, "height_measure": measure}))
    };
    assert!((square("axial", "overall", 3.0) - 30.0).abs() < 1e-6);
    assert!((square("square", "overall", 3.0) - 30.0).abs() < 1e-6);
    // Square ends reach less far than the section's size: the centre line alone falls short by less.
    let over = square("square", "center_line", 3.0) - 30.0;
    let c = std::f64::consts::PI * 23.0;
    assert!((over - 3.0 * c / (c * c + 81.0).sqrt()).abs() < 1e-6, "{over}");
    assert!((square("axial", "centre_line", 3.0) - 33.0).abs() < 1e-6, "the default measures the centre line");
    // It follows a parameter, as a height does.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "50 mm"}));
    run(
        &mut s,
        "solid.coil",
        json!({"diameter": 20, "height": "H", "pitch": 7, "section": "square", "section_size": 2, "height_measure": "overall", "body_name": "Coil"}),
    );
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "60 mm"}));
    let (lo, hi, _) = z_x(&mut s, "Coil");
    assert!((hi - lo - 60.0).abs() < 1e-6, "{}", hi - lo);
    // Refused where it can't apply.
    let mut s = Session::default();
    for p in [
        json!({"diameter": 20, "revolutions": 3, "pitch": 7, "section_size": 2, "height_measure": "overall"}),
        json!({"diameter": 20, "revolutions": 3, "height": 30, "section_size": 2, "end_cut": "square", "height_measure": "overall"}),
        json!({"diameter": 20, "height": 30, "pitch": 7, "section_size": 2, "height_measure": "tip"}),
    ] {
        assert!(s.execute("solid.coil", &p).is_err(), "{p}");
    }
}

/// #31021: how the coil was sized is kept with it — the Size by mode, the height as typed and what
/// the height measures — so editing reopens it as it was made. A coil sized by revolutions and
/// pitch, the original way, keeps none of it.
#[test]
fn a_coil_keeps_how_it_was_sized() {
    let sizing_of = |s: &mut Session, p: Value| {
        let mut p = p;
        p["body_name"] = json!("Coil");
        run(s, "solid.coil", p);
        let id = s.doc.features.last().unwrap().id;
        match &s.doc.feature(id).unwrap().kind {
            solidcraft_doc::FeatureKind::Coil { sizing, .. } => sizing.clone(),
            _ => panic!("not a coil"),
        }
    };
    // Height and pitch: the mode, the height as typed — a parameter keeps its parameter — and the
    // measure. It survives a save and reopen.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "50 mm"}));
    let sizing = sizing_of(&mut s, json!({"diameter": 20, "height": "H", "pitch": 7, "section_size": 2, "height_measure": "overall"})).unwrap();
    assert_eq!(sizing.size_by.as_deref(), Some("height_pitch"));
    assert_eq!(sizing.height.as_ref().map(ToString::to_string).as_deref(), Some("H"));
    assert_eq!(sizing.height_measure.as_deref(), Some("overall"));
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let id = reopened.features.last().unwrap().id;
    let kept = match &reopened.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Coil { sizing, .. } => sizing,
        _ => panic!("not a coil"),
    };
    assert_eq!(kept.as_ref(), Some(&sizing));
    // Height and revolutions: the mode and the height as typed, no measure.
    let mut s = Session::default();
    let sizing = sizing_of(&mut s, json!({"diameter": 20, "height": "30", "revolutions": 4, "section_size": 2})).unwrap();
    assert_eq!(sizing.size_by.as_deref(), Some("height_revolutions"));
    assert_eq!(sizing.height.as_ref().map(ToString::to_string).as_deref(), Some("30"));
    assert_eq!(sizing.height_measure, None);
    // Revolutions and pitch: the original way, nothing kept.
    let mut s = Session::default();
    assert!(sizing_of(&mut s, json!({"diameter": 20, "revolutions": 4, "pitch": 7, "section_size": 2})).is_none());
}

/// A bare height means the design's units as it was typed (#31021 review): it is kept with that
/// unit written in, so an edit's field — which reads a bare number as millimetres — sends it back
/// unchanged instead of re-deriving the turns from a height ten times too small in a cm design.
#[test]
fn a_bare_coil_height_keeps_the_design_unit_it_was_typed_in() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "cm"}));
    run(&mut s, "solid.coil", json!({"diameter": 2, "height": "3", "pitch": "0.5", "section_size": "0.2", "body_name": "Coil"}));
    let id = s.doc.features.last().unwrap().id;
    let sizing = match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Coil { sizing, .. } => sizing.clone(),
        _ => panic!("not a coil"),
    };
    assert_eq!(sizing.as_ref().and_then(|c| c.size_by.as_deref()), Some("height_pitch"));
    assert_eq!(sizing.as_ref().and_then(|c| c.height.as_ref()).map(ToString::to_string).as_deref(), Some("3 cm"));
    // The turns the height and pitch derive keep those units, not a millimetre reading's.
    let turns = match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Coil { turns, .. } => turns.to_string(),
        _ => panic!("not a coil"),
    };
    assert_eq!(turns, "(3 cm) / (0.5 cm)");
}

/// A Coil's sizing record keeps the height as typed (#31021); renaming the parameter it reads
/// renames it there too, as it does in the coil's own inputs.
#[test]
fn renaming_a_coil_sizing_heights_parameter_follows() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "30 mm"}));
    run(&mut s, "solid.coil", json!({"diameter": 20, "height": "H", "pitch": 5, "section_size": 2, "body_name": "Coil"}));
    run(&mut s, "parameters.rename", json!({"name": "H", "new_name": "Reach"}));
    let id = s.doc.features.last().unwrap().id;
    let sizing = match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Coil { sizing, .. } => sizing.clone(),
        _ => panic!("not a coil"),
    };
    assert_eq!(sizing.as_ref().and_then(|c| c.height.as_ref()).map(ToString::to_string).as_deref(), Some("Reach"));
}

/// Square to the wire, a triangle section reaches its height (side × √3/2) across the diameter,
/// so its centre runs round a circle that much narrower (inside) or wider (outside), and the
/// pitch angle there sets how far its ends reach along the axis: the coil still spans `height`
/// end to end. A side of 3 at d 20, pitch 9, overall 30.
#[test]
fn a_triangle_coils_overall_height_with_square_ends_is_its_height_end_to_end() {
    for position in ["inside", "outside"] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.coil",
            json!({"diameter": 20, "height": 30, "pitch": 9, "section": "triangle", "section_size": 3, "section_position": position,
                "end_cut": "square", "height_measure": "overall", "body_name": "Coil"}),
        );
        let (lo, hi, _) = z_x(&mut s, "Coil");
        assert!((hi - lo - 30.0).abs() < 1e-6, "{position}: {}", hi - lo);
    }
}

/// With the revolutions, the pitch and the height all given, a height that can't be read was
/// dropped, and the coil built from the other two.
#[test]
fn a_coil_height_that_cannot_be_read_is_refused_beside_revolutions_and_pitch() {
    let mut s = Session::default();
    for height in ["2 500 mm", "abc"] {
        let p = json!({"diameter": 40, "revolutions": 2, "pitch": 5, "height": height, "section_size": 2});
        let e = s.execute("solid.coil", &p).unwrap_err().to_string();
        assert!(e.contains("height: "), "{height}: {e}");
        assert!(s.doc.features.is_empty(), "{height}");
    }
    run(&mut s, "solid.coil", json!({"diameter": 40, "revolutions": 2, "pitch": 5, "height": 10, "section_size": 2}));
}

/// A coil's numbers that are not numbers in range, or not expressions, are refused naming them:
/// not taken as left out, which said "give two of …" for a pitch or built the coil from 0° for a
/// start angle. Blank text is still left out.
#[test]
fn a_coil_value_that_is_no_expression_is_refused_naming_it() {
    let mut s = Session::default();
    let coil = || json!({"diameter": 40, "revolutions": 2, "pitch": 8, "section_size": 4});
    for (key, value) in [
        ("revolutions", json!(1e10)),
        ("turns", json!(1e10)),
        ("pitch", json!(1e300)),
        ("height", json!(-2e9)),
        ("start_angle", json!(1e10)),
        ("start_angle", json!(true)),
    ] {
        let mut p = coil();
        if key == "turns" {
            p.as_object_mut().unwrap().remove("revolutions");
        }
        if key == "height" {
            p.as_object_mut().unwrap().remove("pitch");
        }
        p[key] = value;
        let e = s.execute("solid.coil", &p).unwrap_err().to_string();
        assert!(e.contains(&format!("`{key}`")) && !e.contains("give two of"), "{p}: {e}");
        assert!(s.doc.features.is_empty(), "{p}");
    }
    let mut p = coil();
    p["height"] = json!("  ");
    p["start_angle"] = json!("");
    run(&mut s, "solid.coil", p);
}

/// A coil's axis given as a saved edge reference finds the edge by its name, wherever the point
/// beside the name is. A point past what a design file holds (1e9 either way) was taken, saved
/// into the coil, and the design then did not open again: "damaged design: the number 10000000000
/// is out of range". It is refused naming the point, and the design is unchanged.
#[test]
fn a_saved_edge_reference_with_a_point_beyond_the_file_is_refused_not_saved() {
    let mut s = Session::default();
    let base = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Base", "body_name": "Block"}));
    let name = format!("F{}:-x|F{}:-y", base["feature"], base["feature"]);
    let coil = |at: Value| {
        json!({"axis": {"type": "placed_edge", "body": "Block", "path": [], "at": at, "name": name},
            "diameter": 20, "pitch": 6, "revolutions": 2, "section_size": 2, "body_name": "Spring", "name": "Wind"})
    };
    let saved = s.doc.to_json();
    for (at, said) in
        [(json!([1e10, 0, 5]), "`at[0]` is 1e10"), (json!([0, -1e300, 5]), "`at[1]` is -1e300"), (json!([0, 0, 10000000000_u64]), "`at[2]` is 1e10")]
    {
        let e = s.execute("solid.coil", &coil(at.clone())).unwrap_err().to_string();
        assert!(e.contains("`axis`") && e.contains(said) && e.contains("1e9"), "{at}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{at}: the refused coil changed the design");
    }
    run(&mut s, "solid.coil", coil(json!([0, 0, 5])));
    assert!(solidcraft_doc::Document::from_json(&s.doc.to_json()).is_ok(), "a coil on a saved edge opens again");
}

/// A coil of pitch 0 (every turn on the first), or of fewer turns than the screw sweep takes, is
/// refused saying which, not as the sweep's "invalid argument".
#[test]
fn a_coil_of_no_pitch_or_too_few_turns_is_refused_saying_so() {
    let mut s = Session::default();
    for (p, want) in [
        (json!({"diameter": 40, "revolutions": 3, "pitch": 0, "section_size": 4}), "pitch must be more than 0.000001 mm"),
        (json!({"diameter": 40, "revolutions": 2, "height": 0, "section_size": 4}), "pitch must be more than 0.000001 mm"),
        (json!({"diameter": 40, "revolutions": 3, "pitch": 1e-9, "section_size": 4, "end_cut": "square"}), "pitch must be more than"),
        (json!({"diameter": 40, "revolutions": 1e-4, "pitch": 8, "section_size": 4}), "at least 0.001 turns"),
    ] {
        let e = s.execute("solid.coil", &p).unwrap_err().to_string();
        assert!(e.contains(want) && !e.contains("invalid argument"), "{p}: {e}");
    }
    assert!(s.doc.features.is_empty());
    run(&mut s, "solid.coil", json!({"diameter": 40, "revolutions": 0.001, "pitch": 8, "section_size": 4}));
}

/// A refused coil names the value at fault: a height of nothing (not a revolutions count the
/// user never gave), the revolutions or the size it was given, and the revolutions it could not
/// sweep. The same inputs are refused and the same inputs build.
#[test]
fn a_refused_coil_names_the_value_at_fault() {
    let mut s = Session::default();
    let base = json!({"diameter": 40, "section_size": 4});
    let with = |extra: Value| {
        let mut p = base.clone();
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    for (extra, want) in [
        (json!({"height": 0, "pitch": 5}), "the coil's height must be more than 0 mm (`height` is 0 mm)"),
        (json!({"height": -20, "pitch": 5}), "the coil's height must be more than 0 mm (`height` is -20 mm)"),
        (
            json!({"height": 20, "pitch": -5}),
            "`height` (20 mm) and `pitch` (-5 mm) must have the same sign: their quotient is the revolutions, here -4",
        ),
        (
            json!({"height": 3, "pitch": 5, "height_measure": "overall"}),
            "the coil's overall height must be more than its section size (the overall height less the section size, the height its turns climb, is -1 mm)",
        ),
        (json!({"revolutions": 0, "pitch": 5}), "the coil's revolutions must be more than 0 (they were 0)"),
        (json!({"revolutions": 1501, "pitch": 5}), "a coil makes at most 1500 revolutions (it was given 1501)"),
        (json!({"diameter": 0, "revolutions": 3, "pitch": 5}), "the coil diameter must be more than 0 mm (it was given 0 mm)"),
        (json!({"section_size": 0, "revolutions": 3, "pitch": 5}), "the coil section size must be more than 0 mm (it was given 0 mm)"),
        (
            json!({"diameter": 20, "section_size": 2, "revolutions": 900, "pitch": 5}),
            "a coil of 900 revolutions is more than the sweep can build at this size",
        ),
    ] {
        let p = with(extra);
        let e = s.execute("solid.coil", &p).unwrap_err().to_string();
        assert!(e.contains(want), "{p}: {e}");
        assert!(!e.contains("diameter, section size and revolutions must be positive") && !e.contains("helix: turns must be in"), "{p}: {e}");
    }
    assert!(s.doc.features.is_empty());
    // A height and a pitch that point the same way are still a coil.
    run(&mut s, "solid.coil", with(json!({"height": -20, "pitch": -5})));
}

/// A coil refused for its height says the lengths it was given in millimetres, also in an inch
/// design (20 in is 508 mm), and with square ends it names the section's extent along the axis, which
/// the overall height is measured by there, not the section size.
#[test]
fn a_refused_coil_names_its_lengths_in_millimetres_and_the_extent_square_ends_use() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    let e = s.execute("solid.coil", &json!({"diameter": 4, "section_size": 0.4, "height": 20, "pitch": -5})).unwrap_err().to_string();
    assert!(e.contains("`height` (508 mm) and `pitch` (-127 mm) must have the same sign"), "{e}");
    let mut mm = Session::default();
    let square = json!({"diameter": 40, "section_size": 4, "height": 1, "pitch": 120, "height_measure": "overall", "end_cut": "square"});
    let e = mm.execute("solid.coil", &square).unwrap_err().to_string();
    assert!(e.contains("more than the section's extent along the axis") && !e.contains("more than its section size"), "{e}");
    let mut axial = square.clone();
    if let Some(o) = axial.as_object_mut() {
        o.remove("end_cut");
    }
    let e = mm.execute("solid.coil", &axial).unwrap_err().to_string();
    assert!(e.contains("more than its section size"), "{e}");
}

/// Revolutions, height and pitch all given: the height must be their product. It used to be
/// dropped, so a coil asked to be 30 mm tall came out 20 mm.
#[test]
fn a_coil_given_all_three_of_turns_height_and_pitch_must_agree() {
    let mut s = Session::default();
    let coil = |height: &str| json!({"diameter": 20, "revolutions": 4, "pitch": 5, "height": height, "section_size": 2});
    let e = s.execute("solid.coil", &coil("30")).unwrap_err().to_string();
    assert!(e.contains("20 mm") && e.contains("30 mm") && e.contains("height"), "{e}");
    assert!(s.doc.features.is_empty());
    run(&mut s, "solid.coil", coil("20"));
    run(&mut s, "solid.coil", coil("20 mm"));
    // `height_measure` is read in any letter case, as `overall_height` reads it: the centre-line
    // measure in capitals is still the one the check applies to.
    let mut shouted = coil("30");
    shouted["height_measure"] = json!("CENTER_LINE");
    let e = s.execute("solid.coil", &shouted).unwrap_err().to_string();
    assert!(e.contains("20 mm") && e.contains("30 mm"), "{e}");
}

/// In a design of centimetres a bare number is centimetres, as the feature builds it: pitch 5 is
/// 5 cm, so 4 turns are 200 mm and a height of "200 mm" agrees, where "20 mm" does not.
#[test]
fn a_coil_given_all_three_reads_bare_lengths_in_the_design_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "cm"}));
    let coil = |height: &str| json!({"diameter": 20, "revolutions": 4, "pitch": 5, "height": height, "section_size": 2});
    run(&mut s, "solid.coil", coil("200 mm"));
    let e = s.execute("solid.coil", &coil("20 mm")).unwrap_err().to_string();
    assert!(e.contains("200 mm") && e.contains("20 mm"), "{e}");
    assert_eq!(s.doc.features.len(), 1, "only the agreeing coil was made");
}

/// A 3 mm shelled basin (100 x 60 x 30, open top) with a fall lofted from its whole outline
/// 10 up down to a drain pad (`pad`: corners, 1 up), in either section order. The loft's top
/// edges lie on the outer walls; the cut used to fail for one order of the sections (an
/// `Option::unwrap()` panic inside the kernel, or "shell not oriented and closed").
fn basin_fall(pad: [f64; 4], reverse: bool, op: &str) -> (Session, std::result::Result<Value, String>) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "corner": [0, 0, 0]}));
    run(&mut s, "solid.shell", json!({"faces": [[50, 30, 30]], "thickness": 3}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Rim"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pad"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [pad[0], pad[1]], "p1": [pad[2], pad[3]]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut secs = vec![json!({"sketch": "Rim"}), json!({"sketch": "Pad"})];
    if reverse {
        secs.reverse();
    }
    let r = s.execute("solid.loft", &json!({"sections": secs, "operation": op})).map_err(|e| e.to_string());
    (s, r)
}

#[test]
fn loft_cut_through_a_shelled_basin_in_either_order() {
    // What is left after the cut: the basin less the loft's part of the floor and walls
    // (integrated over the height), the same for a pad in any corner.
    let want = 41582.028;
    for pad in [[80.0, 40.0, 90.0, 50.0], [10.0, 40.0, 20.0, 50.0], [10.0, 10.0, 20.0, 20.0], [80.0, 10.0, 90.0, 20.0]] {
        for reverse in [false, true] {
            let (mut s, r) = basin_fall(pad, reverse, "cut");
            assert!(r.is_ok(), "{pad:?} reverse {reverse}: {r:?}");
            let v = volume(&mut s);
            assert!((v - want).abs() < 1.0, "{pad:?} reverse {reverse}: {v} vs {want}");
            // The loft's top section is the basin's whole outline at z = 10, so the cut leaves the
            // walls above it touching the rest only along their outer rim: two bodies, as a cut's
            // pieces are (18480 mm³ of walls from z = 10 to 30, and the floor part below).
            let m = measure(&mut s);
            assert_eq!(m["body_count"], 2, "{m}");
            let upper =
                m["bodies"].as_array().unwrap().iter().find(|b| b["bbox"]["min"][2].as_f64().is_some_and(|z| (z - 10.0).abs() < 1e-9)).unwrap();
            assert!((upper["volume_mm3"].as_f64().unwrap() - 18480.0).abs() < 1e-6, "{upper}");
        }
    }
    // As a new body and joined: a valid solid of positive volume either way.
    for op in ["new", "join"] {
        let mut vols = Vec::new();
        for reverse in [false, true] {
            let (mut s, r) = basin_fall([80.0, 40.0, 90.0, 50.0], reverse, op);
            assert!(r.is_ok(), "{op} reverse {reverse}: {r:?}");
            vols.push(volume(&mut s));
        }
        assert!(vols[0] > 42948.0 && rel(vols[0], vols[1]) < 1e-6, "{op}: {vols:?}");
    }
}

#[test]
fn cylinder_auto_inference_saves_a_profile_anchor_and_replays_both_depth_signs() {
    use cad_values::Vec3;
    for mode in ["emboss", "deboss"] {
        let mut s = cylinder_badge();
        let before = exact_cylinder_volume(&s);
        let initial = s.doc.to_json();
        run(&mut s, "solid.emboss", json!({"sketch":"Badge","profiles":"all","depth":"badge_depth","mode":mode,"name":"Auto Badge"}));
        let feature = s.doc.find_feature("Auto Badge").unwrap().clone();
        let solidcraft_doc::FeatureKind::Emboss { face: Some(face), targets, .. } = &feature.kind else {
            panic!("missing inferred association");
        };
        assert_eq!(targets, &["Sleeve"]);
        assert_eq!(face.body, "Sleeve");
        assert!(face.at.z > 0. && face.at.z < 20.);
        assert!((face.at.x.det_hypot(face.at.y) - 10.).abs() < 1e-10);
        assert!(!feature.face_names.first().unwrap().is_empty());
        let expected = if mode == "emboss" { 21. } else { -19. };
        assert!((exact_cylinder_volume(&s) - before - expected).abs() < 0.02);
        let state = s.model.state();
        let body = &state.body("Sleeve").unwrap().body;
        assert_eq!(body.shell_count(), 1);
        assert_eq!(
            body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap().contains(Vec3::new(
                0.,
                if mode == "emboss" { 10.5 } else { 9.5 },
                7.5
            )),
            mode == "emboss"
        );
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), initial);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.find_feature("Auto Badge").unwrap().kind, feature.kind);
        let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
        loaded.refresh();
        assert!(loaded.model.results.iter().all(|r| r.error.is_none()), "{:?}", loaded.model.results);
        run(
            &mut loaded,
            "timeline.redefine",
            json!({"feature":feature.id,"command":"solid.emboss","params":{"sketch":"Badge","profiles":"all","depth":"badge_depth","mode":mode}}),
        );
        assert_eq!(loaded.doc.feature(feature.id).unwrap().kind, feature.kind);
        assert_eq!(loaded.doc.feature(feature.id).unwrap().face_names, feature.face_names);
        run(&mut loaded, "parameters.change", json!({"name":"badge_depth","expression":"2mm"}));
        assert!((exact_cylinder_volume(&loaded) - before - if mode == "emboss" { 44. } else { -36. }).abs() < 0.02);
    }
}

#[test]
fn cylinder_auto_inference_ignores_remote_finite_tangent_walls_in_each_body_order() {
    for remote_first in [false, true] {
        let mut s = Session::default();
        for (name, z) in if remote_first { [("Remote", 100.), ("Sleeve", 0.)] } else { [("Sleeve", 0.), ("Remote", 100.)] } {
            run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"base":[0,0,z],"body_name":name}));
        }
        run(&mut s, "solid.cylinder", json!({"radius":8,"height":10,"base":[0,0,120],"body_name":"Remote Step"}));
        run(&mut s, "solid.combine", json!({"target":"Remote","tools":["Remote Step"],"operation":"join"}));
        run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = exact_cylinder_volume(&s);
        let remote = s.model.state().body("Remote").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
        run(&mut s, "solid.emboss", json!({"sketch":"Badge","depth":1}));
        assert!((exact_cylinder_volume(&s) - before - 21.).abs() < 0.02);
        assert_eq!(
            s.model.state().body("Remote").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume,
            remote
        );
    }
}

#[test]
fn cylinder_auto_inference_retains_selected_holes_and_nested_islands() {
    use cad_values::Vec3;
    for mode in ["emboss", "deboss"] {
        let mut s = cylinder_badge();
        run(&mut s, "sketch.edit", json!({"sketch":"Badge"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-1,6],"p1":[1,9]}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-0.5,6.5],"p1":[0.5,8.5]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = exact_cylinder_volume(&s);
        run(&mut s, "solid.emboss", json!({"sketch":"Badge","profiles":[{"point":[1.5,7.5]},{"point":[0,7.5]}],"depth":1,"mode":mode}));
        let depth = if mode == "emboss" { 1. } else { -1. };
        let expected = 16. * (depth + depth * depth / 20.);
        assert!((exact_cylinder_volume(&s) - before - expected).abs() < 0.02);
        let st = s.model.state();
        let body = &st.body("Sleeve").unwrap().body;
        assert_eq!(body.shell_count(), 1);
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
        for (s, raised) in [(0., true), (0.75, false), (1.5, true)] {
            let theta = s / 10.0_f64;
            let radius = if mode == "emboss" { 10.5 } else { 9.5 };
            assert_eq!(
                mesh.contains(Vec3::new(-radius * theta.det_sin(), radius * theta.det_cos(), 7.5)),
                if mode == "emboss" { raised } else { !raised }
            );
        }
    }
}

#[test]
fn cylinder_auto_inference_refuses_ambiguity_and_seam_crossing_atomically_and_wraps_curves() {
    let mut s = cylinder_badge();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Coincident"}));
    let before = s.doc.to_json();
    let error = s.execute("solid.emboss", &json!({"sketch":"Badge","depth":1})).unwrap_err().to_string();
    assert!(error.contains("multiple tangent cylinders"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","depth":1,"targets":["Sleeve"]}));
    assert!(matches!(&s.doc.features.last().unwrap().kind,solidcraft_doc::FeatureKind::Emboss{face:Some(face),..} if face.body=="Sleeve"));
    // A circle (#5358) and a 40 mm wide rectangle across the wall face's seam
    // (tangency-labs/solidcore#3409) wrap round the wall: their area times (11² - 10²) / 20.
    // A rectangle longer than the whole turn (2π·10) still can't wrap.
    for (shape, area) in [("circle", std::f64::consts::PI), ("across the seam", 200.), ("longer than the turn", 0.)] {
        let mut s = cylinder_badge();
        run(&mut s, "sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Unsupported"}));
        match shape {
            "circle" => run(&mut s, "sketch.circle.center", json!({"center":[0,7.5],"radius":1})),
            "across the seam" => run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-20,5],"p1":[20,10]})),
            _ => run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-35,5],"p1":[35,10]})),
        };
        run(&mut s, "sketch.finish", json!({}));
        let before = s.doc.to_json();
        let volume = exact_cylinder_volume(&s);
        if area > 0. {
            run(&mut s, "solid.emboss", json!({"sketch":"Unsupported","depth":1}));
            let want = area * 21. / 20.;
            assert!((exact_cylinder_volume(&s) - volume - want).abs() < 0.02, "{shape}: {}", exact_cylinder_volume(&s) - volume);
            continue;
        }
        let error = s.execute("solid.emboss", &json!({"sketch":"Unsupported","depth":1})).unwrap_err().to_string();
        assert!(error.contains("seam"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(exact_cylinder_volume(&s), volume);
    }
}

/// The design from #396: a loft from a Ø12 circle on a 40 × 30 × 20 box's top to a hexagon 15 up.
fn loft_on_box(op: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "body_name": "Box"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "A"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 35, "name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": "A", "name": "L0"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 12}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "B", "name": "L1"}));
    run(&mut s, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 4, "sides": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "L0"}, {"sketch": "L1"}], "operation": op}));
    s
}

#[test]
fn loft_joined_onto_a_box_exports_one_connected_mesh() {
    // #396: one body, but its two shells only touched, and the STL came out in two pieces.
    let mut apart = loft_on_box("new_body");
    let m = measure(&mut apart);
    assert_eq!(m["body_count"], 2);
    let loft = m["bodies"][1]["volume_mm3"].as_f64().unwrap();
    let mut s = loft_on_box("join");
    let m = measure(&mut s);
    assert_eq!(m["body_count"], 1);
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1);
    let v = volume(&mut s);
    assert!(rel(v, 24000.0 + loft) < 1e-5, "{v} vs {}", 24000.0 + loft);
    // The exported mesh, its vertices merged, is one connected piece.
    let mesh = s.model.state().body("Box").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let (positions, triangles) = solidcraft_io::weld(&mesh.positions, &mesh.triangles, 1e-4);
    let mut piece: Vec<usize> = (0..positions.len()).collect();
    let root = |piece: &mut Vec<usize>, mut i: usize| {
        while piece[i] != i {
            i = piece[i];
        }
        i
    };
    for t in &triangles {
        let r0 = root(&mut piece, t[0] as usize);
        for k in [1, 2] {
            let rk = root(&mut piece, t[k] as usize);
            piece[rk] = r0;
        }
    }
    let pieces: std::collections::BTreeSet<usize> = triangles.iter().map(|t| root(&mut piece, t[0] as usize)).collect();
    assert_eq!(pieces.len(), 1);
}

fn loft_between_blocks() -> (Session, Value) {
    let mut s = Session::default();
    for (name, z) in [("Lower", -5), ("Upper", 15)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [0, 0, z], "body_name": name}));
    }
    for (name, z) in [("Start", -2), ("End", 18)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    (s, json!({"sections": [{"sketch": "Start"}, {"sketch": "End"}], "operation": "join"}))
}

fn assert_loft_leaves_upper_block(s: &Session) {
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2, "a hidden body must not be consumed by Join (#1988)");
    for (name, expected) in [("Lower", 1148.0), ("Upper", 500.0)] {
        let body = &st.body(name).unwrap().body;
        let got = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((got - expected).abs() < 1e-6, "{name}: {got} vs {expected}");
        assert!(body.validity().is_empty());
    }
}

#[test]
fn loft_join_keeps_hidden_bodies_and_persists_its_targets() {
    let (mut s, params) = loft_between_blocks();
    run(&mut s, "browser.visibility", json!({"items": ["Upper"], "visible": false}));
    run(&mut s, "solid.loft", params);
    assert_loft_leaves_upper_block(&s);
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - 1000.0).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    assert_loft_leaves_upper_block(&s);
    // Visibility is only consulted when the feature is made, never when it is rebuilt.
    run(&mut s, "browser.visibility", json!({"items": ["Upper"], "visible": true}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert_loft_leaves_upper_block(&reopened);
}

#[test]
fn loft_join_with_only_hidden_targets_is_refused_atomically() {
    for hide in [json!({"items": ["Lower", "Upper"], "visible": false}), json!({"tree_folders": ["c0/bodies"], "visible": false})] {
        let (mut s, params) = loft_between_blocks();
        run(&mut s, "browser.visibility", hide);
        let before = s.doc.to_json();
        let err = s.execute("solid.loft", &params).unwrap_err().to_string();
        assert!(err.contains("no visible body to join"), "{err}");
        assert_eq!(s.doc.to_json(), before);
        assert!((volume(&mut s) - 1000.0).abs() < 1e-6);
    }
}

#[test]
fn loft_join_honours_explicit_hidden_targets_and_participants() {
    for (key, targets) in [("targets", json!(["Lower", "Upper"])), ("participants", json!(["Lower", "Upper"])), ("participants", json!(["*"]))] {
        let (mut s, mut params) = loft_between_blocks();
        run(&mut s, "browser.visibility", json!({"items": ["Upper"], "visible": false}));
        params[key] = targets;
        run(&mut s, "solid.loft", params);
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!((volume(&mut s) - 1540.0).abs() < 1e-6);
    }
    let (mut s, params) = loft_between_blocks();
    run(&mut s, "solid.loft", params);
    assert_eq!(s.model.state().bodies.len(), 1, "all-visible Join keeps its automatic scope");
    assert!((volume(&mut s) - 1540.0).abs() < 1e-6);
}

#[test]
fn loft_new_body_still_works_when_every_body_is_hidden() {
    let (mut s, mut params) = loft_between_blocks();
    run(&mut s, "browser.visibility", json!({"tree_folders": ["c0/bodies"], "visible": false}));
    params["operation"] = json!("new_body");
    run(&mut s, "solid.loft", params);
    assert_eq!(s.model.state().bodies.len(), 3);
    assert!((volume(&mut s) - 1720.0).abs() < 1e-6);
}

#[test]
fn loft_join_visibility_does_not_expand_its_component_scope() {
    let (mut s, params) = loft_between_blocks();
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Lower", "Upper"], "component": part["component"]}));
    run(&mut s, "browser.visibility", json!({"items": ["Upper"], "visible": false}));
    run(&mut s, "solid.loft", params);
    assert_eq!(s.model.state().bodies.len(), 3, "a plain-plane loft in the empty root still creates its own body");
    assert!((volume(&mut s) - 1720.0).abs() < 1e-6);
}

#[test]
fn loft_join_does_not_fall_back_from_a_hidden_sketch_face_body() {
    let (mut s, mut params) = loft_between_blocks();
    run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 0]}, "project_edges": false, "name": "OnLower"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    params["sections"][0]["sketch"] = json!("OnLower");
    run(&mut s, "browser.visibility", json!({"items": ["Lower"], "visible": false}));
    let before = s.doc.to_json();
    let err = s.execute("solid.loft", &params).unwrap_err().to_string();
    assert!(err.contains("no visible body to join"), "{err}");
    assert_eq!(s.doc.to_json(), before);
}

/// #14476: a 10 mm cube `Stock` in component Part, a shown 10 mm cube `Block` beside it at the top
/// level, and, with the top level active, a sketch on Stock's top face drawn by `draw` (world
/// points in, sketch points out); then Stock (`hide` "body") or Part's placement is hidden. With
/// `hide` "own", Stock is a top-level body too, and hidden.
fn sketch_on_a_hidden_face(hide: &str, draw: impl FnOnce(&mut Session, &dyn Fn(f64, f64) -> [f64; 2])) -> Session {
    let mut s = Session::default();
    let part = if hide == "own" { Value::Null } else { run(&mut s, "component.create", json!({"name": "Part"})) };
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Stock"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [10, 0, 0], "operation": "new", "body_name": "Block"}));
    sketch_on_face(&mut s, cad_values::Vec3::new(5.0, 5.0, 10.0), |s, _, plane| {
        let at = |x: f64, y: f64| {
            let p = plane.to_local(cad_values::Vec3::new(x, y, 10.0));
            [p.x, p.y]
        };
        draw(s, &at);
    });
    if hide == "body" || hide == "own" {
        run(&mut s, "browser.visibility", json!({"items": ["Stock"], "visible": false}));
    } else {
        run(&mut s, "browser.visibility", json!({"paths": [[part["occurrence"]]], "visible": false}));
    }
    s
}

/// The Join `cmd` names no body and is refused, leaving the design and both cubes as they were.
fn assert_join_refused(s: &mut Session, cmd: &str, params: Value) {
    let before = s.doc.to_json();
    let result = s.execute(cmd, &params);
    assert!(result.is_err(), "{cmd}: the join was made, Stock {:.1} mm3", body_volume(s, "Stock"));
    let err = result.unwrap_err().to_string();
    assert!(err.contains("no visible body to join") && err.contains("`Stock`"), "{cmd}: {err}");
    assert_eq!(s.doc.to_json(), before, "{cmd}");
    assert!((body_volume(s, "Stock") - 1000.0).abs() < 1e-6, "{cmd}");
    assert!((body_volume(s, "Block") - 1000.0).abs() < 1e-6, "{cmd}");
}

fn rectangle_over_both_cubes(s: &mut Session, at: &dyn Fn(f64, f64) -> [f64; 2]) {
    run(s, "sketch.rectangle.two_point", json!({"p0": at(2.0, 2.0), "p1": at(13.0, 8.0)}));
}

/// #14476, the reported case: an extrude Join that names no body, from a sketch on the face of a
/// part whose placement is hidden, leaves that part's body alone, as Loft does.
#[test]
fn extrude_join_refuses_a_sketch_face_body_whose_placement_is_hidden() {
    let mut s = sketch_on_a_hidden_face("placement", rectangle_over_both_cubes);
    assert_join_refused(&mut s, "solid.extrude", json!({"distance": 3, "operation": "join"}));
}

#[test]
fn extrude_join_refuses_a_hidden_sketch_face_body() {
    let mut s = sketch_on_a_hidden_face("body", rectangle_over_both_cubes);
    assert_join_refused(&mut s, "solid.extrude", json!({"distance": 3, "operation": "join"}));
}

/// Auto never joins or cuts the hidden body under the sketch, up from its face or down into it,
/// whether that body is in a hidden part, hidden in a shown part, or hidden at the top level: it
/// makes a new body and leaves both cubes as they were.
#[test]
fn extrude_auto_from_a_hidden_bodys_face_makes_a_new_body() {
    for hide in ["body", "placement", "own"] {
        for distance in [3, -3] {
            let mut s = sketch_on_a_hidden_face(hide, |s, at| {
                run(s, "sketch.rectangle.two_point", json!({"p0": at(2.0, 2.0), "p1": at(8.0, 8.0)}));
            });
            let bodies = s.model.state().bodies.len();
            run(&mut s, "solid.extrude", json!({"distance": distance, "operation": "auto"}));
            let case = format!("{hide} {distance}");
            assert!((body_volume(&s, "Stock") - 1000.0).abs() < 1e-6, "{case}: Stock {:.1}", body_volume(&s, "Stock"));
            assert!((body_volume(&s, "Block") - 1000.0).abs() < 1e-6, "{case}: Block {:.1}", body_volume(&s, "Block"));
            assert_eq!(s.model.state().bodies.len(), bodies + 1, "{case}");
        }
    }
}

/// Down from a hidden body's face into the shown cube, Auto cuts only the shown cube.
#[test]
fn extrude_auto_cut_from_a_hidden_bodys_face_leaves_it_alone() {
    for hide in ["body", "placement", "own"] {
        let mut s = sketch_on_a_hidden_face(hide, |s, at| {
            run(s, "sketch.rectangle.two_point", json!({"p0": at(8.0, 2.0), "p1": at(16.0, 8.0)}));
        });
        let feature = run(&mut s, "solid.extrude", json!({"distance": -3, "operation": "auto"}))["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(feature).unwrap().participants, ["Block"], "{hide}");
        assert!((body_volume(&s, "Stock") - 1000.0).abs() < 1e-6, "{hide}: Stock {:.1}", body_volume(&s, "Stock"));
        assert!(body_volume(&s, "Block") < 1000.0 - 1.0, "{hide}: Block {:.1}", body_volume(&s, "Block"));
    }
}

/// With `all_bodies_touched` (the window's All), the Auto Cut down from a hidden body's face cuts
/// that body too: the probe still goes by the shown cube, but All takes hidden bodies. All stays
/// inside the part the sketch is on (T-6296), so the top level's Block, which the rectangle also
/// covers, is left alone.
#[test]
fn extrude_auto_cut_at_all_from_a_hidden_bodys_face_cuts_it_too() {
    let mut s = sketch_on_a_hidden_face("body", |s, at| {
        run(s, "sketch.rectangle.two_point", json!({"p0": at(8.0, 2.0), "p1": at(16.0, 8.0)}));
    });
    let feature = run(&mut s, "solid.extrude", json!({"distance": -3, "operation": "auto", "all_bodies_touched": true}))["feature"].as_u64().unwrap();
    let f = s.doc.feature(feature).unwrap();
    assert!(matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { operation: solidcraft_doc::Operation::Cut, .. }), "{:?}", f.kind);
    assert!(body_volume(&s, "Stock") < 1000.0 - 1.0, "Stock {:.1}", body_volume(&s, "Stock"));
    assert!((body_volume(&s, "Block") - 1000.0).abs() < 1e-6, "Block {:.1}", body_volume(&s, "Block"));
}

#[test]
fn extrude_join_refuses_a_hidden_top_level_sketch_face_body() {
    let mut s = sketch_on_a_hidden_face("own", rectangle_over_both_cubes);
    assert_join_refused(&mut s, "solid.extrude", json!({"distance": 3, "operation": "join"}));
}

/// A Join that names its target keeps it, hidden face or not.
#[test]
fn extrude_join_from_a_hidden_bodys_face_into_a_named_target() {
    let mut s = sketch_on_a_hidden_face("body", rectangle_over_both_cubes);
    run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "join", "targets": ["Block"]}));
    assert!((body_volume(&s, "Stock") - 1000.0).abs() < 1e-6, "Stock {:.1}", body_volume(&s, "Stock"));
    assert!(body_volume(&s, "Block") > 1000.0 + 1.0, "Block {:.1}", body_volume(&s, "Block"));
}

/// Auto with explicit participants keeps them: the Join goes into the named shown cube.
#[test]
fn extrude_auto_from_a_hidden_bodys_face_keeps_named_participants() {
    let mut s = sketch_on_a_hidden_face("body", rectangle_over_both_cubes);
    run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "auto", "participants": ["Block"]}));
    assert!((body_volume(&s, "Stock") - 1000.0).abs() < 1e-6, "Stock {:.1}", body_volume(&s, "Stock"));
    assert!(body_volume(&s, "Block") > 1000.0 + 1.0, "Block {:.1}", body_volume(&s, "Block"));
}

#[test]
fn revolve_join_refuses_a_sketch_face_body_whose_placement_is_hidden() {
    let mut axis = String::new();
    let mut s = sketch_on_a_hidden_face("placement", |s, at| {
        axis = run(s, "sketch.line", json!({"points": [at(3.0, 5.0), at(7.0, 5.0)]}))["curves"][0].as_str().unwrap().to_string();
        run(s, "sketch.rectangle.two_point", json!({"p0": at(3.0, 5.0), "p1": at(7.0, 6.0)}));
    });
    assert_join_refused(&mut s, "solid.revolve", json!({"axis": axis, "operation": "join"}));
}

#[test]
fn sweep_join_refuses_a_sketch_face_body_whose_placement_is_hidden() {
    let mut s = sketch_on_a_hidden_face("placement", |s, at| {
        run(s, "sketch.circle.center", json!({"center": at(5.0, 5.0), "radius": 2}));
    });
    let sketch = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let path = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points": [[5, 5, 10], [5, 5, 15]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    assert_join_refused(&mut s, "solid.sweep", json!({"sketch": sketch, "path_sketch": path, "path": [wire], "operation": "join"}));
}

/// A cone that takes only a 1 mm chamfer off a cylinder's top edge leaves nearly all of the
/// cylinder inside it; the intersection is still the chamfered cylinder (#443).
#[test]
fn loft_intersect_that_trims_one_edge_changes_the_body() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 35}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Body"}));
    for (name, offset, radius) in [("A", -1, 45), ("B", 11, 33)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": offset, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "A"}, {"sketch": "B"}], "operation": "intersect"}));
    // r 35 up to z = 9, then a frustum to r 34 at z = 10.
    let want = std::f64::consts::PI * (35.0 * 35.0 * 9.0 + (35.0 * 35.0 + 35.0 * 34.0 + 34.0 * 34.0) / 3.0);
    let got = volume(&mut s);
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
    let m = measure(&mut s);
    assert_eq!(m["bodies"][0]["face_types"]["cone"], 1, "{m}");
}

/// #623: a moulded front frame (rounded block, recess, through opening, four pockets from the back, two joined ribs,
/// one joined Ø7 boss) and a Ø3.2 x 8 blind bore into the boss. Reduced from the issue's script; on 0.7.0 the bore
/// fails on every run with "lumps: cannot mesh a complete shell boundary" (the original failed on about half).
const RECIPE_623: &str = r#"{"commands":[{"command":"component.activate","params":{"component":"root"}},{"command":"sketch.create","params":{"plane":{"origin":[466.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Outline Sketch"}},{"command":"sketch.line","params":{"points":[[9.0,17.35],[231.0,17.35]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[231.0,25.5],"start":[231.0,17.35],"end":[239.15,25.5]}},{"command":"sketch.line","params":{"points":[[239.15,25.5],[239.15,500.0]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[231.0,500.0],"start":[239.15,500.0],"end":[231.0,508.15]}},{"command":"sketch.line","params":{"points":[[231.0,508.15],[9.0,508.15]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[9.0,500.0],"start":[9.0,508.15],"end":[0.8500000000000001,500.0]}},{"command":"sketch.line","params":{"points":[[0.8500000000000001,500.0],[0.8500000000000001,25.5]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[9.0,25.5],"start":[0.8500000000000001,25.5],"end":[9.0,17.35]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Outline Sketch","distance":30.0,"operation":"new","direction":"positive","name":"PL01 Outline","body_name":"PL01 Front Frame"}},{"command":"sketch.create","params":{"plane":{"origin":[496.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Recess Sketch"}},{"command":"sketch.line","params":{"points":[[10.0,22.5],[230.0,22.5]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[230.0,26.5],"start":[230.0,22.5],"end":[234.0,26.5]}},{"command":"sketch.line","params":{"points":[[234.0,26.5],[234.0,499.0]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[230.0,499.0],"start":[234.0,499.0],"end":[230.0,503.0]}},{"command":"sketch.line","params":{"points":[[230.0,503.0],[10.0,503.0]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[10.0,499.0],"start":[10.0,503.0],"end":[6.0,499.0]}},{"command":"sketch.line","params":{"points":[[6.0,499.0],[6.0,26.5]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[10.0,26.5],"start":[6.0,26.5],"end":[10.0,22.5]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Recess Sketch","distance":12.0,"operation":"cut","direction":"negative","name":"PL01 Recess","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[484.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Opening Sketch"}},{"command":"sketch.line","params":{"points":[[20.5,36.0],[219.5,36.0]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[219.5,38.0],"start":[219.5,36.0],"end":[221.5,38.0]}},{"command":"sketch.line","params":{"points":[[221.5,38.0],[221.5,488.5]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[219.5,488.5],"start":[221.5,488.5],"end":[219.5,490.5]}},{"command":"sketch.line","params":{"points":[[219.5,490.5],[20.5,490.5]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[20.5,488.5],"start":[20.5,490.5],"end":[18.5,488.5]}},{"command":"sketch.line","params":{"points":[[18.5,488.5],[18.5,38.0]],"closed":false}},{"command":"sketch.arc.center_point","params":{"center":[20.5,38.0],"start":[18.5,38.0],"end":[20.5,36.0]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Opening Sketch","distance":18.0,"operation":"cut","direction":"negative","name":"PL01 Opening","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[466.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Hollow 1 Sketch"}},{"command":"sketch.rectangle.two_point","params":{"p0":[3.35,28.85],"p1":[16.0,496.65]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Hollow 1 Sketch","distance":15.5,"operation":"cut","direction":"positive","name":"PL01 Hollow 1","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[466.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Hollow 2 Sketch"}},{"command":"sketch.rectangle.two_point","params":{"p0":[224.0,28.85],"p1":[236.65,496.65]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Hollow 2 Sketch","distance":15.5,"operation":"cut","direction":"positive","name":"PL01 Hollow 2","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[466.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Hollow 3 Sketch"}},{"command":"sketch.rectangle.two_point","params":{"p0":[12.35,19.85],"p1":[227.65,33.5]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Hollow 3 Sketch","distance":15.5,"operation":"cut","direction":"positive","name":"PL01 Hollow 3","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[466.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Hollow 4 Sketch"}},{"command":"sketch.rectangle.two_point","params":{"p0":[12.35,493.0],"p1":[227.65,505.65]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Hollow 4 Sketch","distance":15.5,"operation":"cut","direction":"positive","name":"PL01 Hollow 4","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[471.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Rib 1 Sketch"}},{"command":"sketch.rectangle.two_point","params":{"p0":[16.0,69.0],"p1":[224.0,73.0]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Rib 1 Sketch","distance":12.0,"operation":"join","direction":"positive","name":"PL01 Rib 1","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[471.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Rib 6 Sketch"}},{"command":"sketch.rectangle.two_point","params":{"p0":[16.0,470.0],"p1":[224.0,474.0]}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Rib 6 Sketch","distance":12.0,"operation":"join","direction":"positive","name":"PL01 Rib 6","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[481.5,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"PL01 Boss 4 Sketch"}},{"command":"sketch.circle.center","params":{"center":[227.5,492.0],"radius":3.5}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"PL01 Boss 4 Sketch","distance":24.5,"operation":"join","direction":"negative","name":"PL01 Boss 4","targets":["PL01 Front Frame"]}},{"command":"sketch.create","params":{"plane":{"origin":[457.0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"B"}},{"command":"sketch.circle.center","params":{"center":[227.5,492.0],"radius":1.6}},{"command":"sketch.finish","params":{}},{"command":"solid.extrude","params":{"sketch":"B","distance":8.0,"operation":"cut","direction":"positive","name":"B","targets":["PL01 Front Frame"]}}]}"#;

#[test]
fn blind_bore_into_a_joined_boss_meshes() {
    let recipe: Value = serde_json::from_str(RECIPE_623).unwrap();
    let mut s = Session::default();
    for c in recipe["commands"].as_array().unwrap() {
        run(&mut s, c["command"].as_str().unwrap(), c["params"].clone());
    }
    let m = measure(&mut s);
    assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{m}");
}

#[test]
fn cutting_a_text_removes_each_letter_whether_its_letters_stand_apart_or_touch() {
    // Letters apart (cut at once by all of them), and two touching blocks (cut one after the other).
    for (text, touching) in [("SOLIDCRAFT", false), ("", true)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,40]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":10}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        if touching {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[20,20]}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[20,12],"p1":[30,18]}));
        } else {
            run(&mut s, "sketch.text", json!({"text":text,"at":[5,12],"height":14}));
        }
        let state = s.world_state().unwrap();
        let ss = state.sketch(s.active_sketch.unwrap()).unwrap();
        // The profiles cut: the letters, not their counters (the inside of an O, whose outline
        // is a hole of its letter).
        let sorted = |ids: &[String]| {
            let mut ids = ids.to_vec();
            ids.sort();
            ids
        };
        let counter = |p: &solidcraft_sketch::Profile| ss.profiles.iter().any(|q| q.hole_curves.iter().any(|h| sorted(h) == sorted(&p.outer_curves)));
        let area: f64 = ss.profiles.iter().filter(|p| !counter(p)).map(|p| p.area).sum();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":2,"operation":"cut"}));
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - (200.0 * 40.0 * 10.0 - 2.0 * area)).abs() < 1e-3 * area, "{text:?}: {volume} for {area} mm² cut 2 mm deep");
        assert_eq!(s.world_state().unwrap().bodies.len(), 1);
    }
}

/// The area, perimeter and Steiner coefficient C of `regions`: offset outward by e, convex
/// corners rounded and reflex ones trimmed where the offsets cross, a region's area is
/// A + P e + C e² while the offset meets nothing, C being half each loop's turning (π for an
/// outer loop, −π for a hole) less tan(t/2) − t/2 at each reflex corner of turn t.
fn steiner(regions: &[&cad_values::Region2]) -> (f64, f64, f64) {
    let (mut a, mut p, mut c) = (0.0, 0.0, 0.0);
    for r in regions {
        a += r.area();
        // Each loop with the material on its left.
        let outer = (r.outer.ccw(), std::f64::consts::PI);
        let holes = r.holes.iter().map(|h| (h.ccw().reversed(), -std::f64::consts::PI));
        for (l, half_turning) in std::iter::once(outer).chain(holes) {
            p += l.segs.iter().map(|s| s.length()).sum::<f64>();
            c += half_turning;
            for (s, n) in l.joints() {
                let (u, v) = (s.end_tangent(), n.start_tangent());
                let t = -u.cross(v).det_atan2(u.dot(v));
                if t > 0.0 {
                    c -= (t / 2.0).det_tan() - t / 2.0;
                }
            }
        }
    }
    (a, p, c)
}

/// The text's letters (its profiles less their counters, a counter being a profile too).
fn letters(s: &Session) -> Vec<cad_values::Region2> {
    let state = s.world_state().unwrap();
    let ss = state.sketch(s.active_sketch.unwrap()).unwrap();
    let sorted = |ids: &[String]| {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    };
    let counter = |p: &solidcraft_sketch::Profile| ss.profiles.iter().any(|q| q.hole_curves.iter().any(|h| sorted(h) == sorted(&p.outer_curves)));
    ss.profiles.iter().filter(|p| !counter(p)).map(|p| p.region.clone()).collect()
}

/// A text joined onto a block with a taper: its letters are spline and conic outlines whose
/// sides slope, standing on the block's face or hanging over its edge. An outward taper grows
/// every letter, the t too (SMLib drafted it inward: its loop's normal, summed from the cross
/// products of its chords, pointed down). Each letter's section at height z is its outline
/// offset by e = z tan a, by the Round rule of area A + P e + C e² while the offset trims
/// nothing (Steiner, [`steiner`]), so the letter is A h + P k h²/2 + C k² h³/3 (k = tan a). That
/// holds exactly for the t at 3° and for s, l and o at 3° and 15°, each extruded alone (SMLib
/// measures them to 1e-9 of it). The concave joins of r, n, g and e are tighter than e already
/// at 3°, their swallowtails trimmed, the t's arms meet the trim by 15°, and the letters grow
/// into each other on the block: the whole word is checked for what holds exactly, one closed
/// body with the block, every letter's section half-way up holding the straight letter.
#[test]
fn a_tapered_text_joins_a_block_on_its_face_or_hanging_over_its_edge() {
    let h = 2.0;
    for (text, degs) in [("t", &[3.0f64][..]), ("s", &[3.0, 15.0]), ("l", &[3.0, 15.0]), ("o", &[3.0, 15.0])] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.text", json!({"text":text,"at":[5,12],"height":8}));
        let regions = letters(&s);
        let (a, p, c) = steiner(&regions.iter().collect::<Vec<_>>());
        run(&mut s, "sketch.finish", json!({}));
        for &deg in degs {
            let k = deg.to_radians().det_tan();
            let exact = a * h + p * k * h * h / 2.0 + c * k * k * h.det_powi(3) / 3.0;
            let mut t = s.scratch();
            run(&mut t, "solid.extrude", json!({"distance":h,"taper":format!("{deg} deg"),"corner":"round"}));
            let v = volume(&mut t);
            assert!((v - exact).abs() < 1e-6 * exact, "{text:?} {deg}°: {v}, {exact} by its outline");
        }
    }
    for (at, hanging) in [([5.0, 12.0], false), ([150.0, 12.0], true)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[200,40]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":-10}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.text", json!({"text":"tres long","at":at,"height":8}));
        let regions = letters(&s);
        run(&mut s, "sketch.finish", json!({}));
        for deg in [3.0, 15.0] {
            for corner in [None, Some("round")] {
                let mut t = s.scratch();
                let mut params = json!({"distance":h,"operation":"join","taper":format!("{deg} deg")});
                if let Some(corner) = corner {
                    params["corner"] = json!(corner);
                }
                run(&mut t, "solid.extrude", params);
                let m = measure(&mut t);
                let what = format!("hanging {hanging}, {deg}° {corner:?}");
                assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{what}: {m}");
                assert_eq!(m["bodies"][0]["closed"], true, "{what}: {m}");
                // Half-way up each letter is its outline grown by h/2 tan a: every point of the
                // straight letter's outline lies inside.
                let state = t.model.state();
                let mesh = state.bodies[0].body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap();
                for r in &regions {
                    for seg in std::iter::once(&r.outer).chain(&r.holes).flat_map(|l| &l.segs) {
                        for i in 0..8 {
                            let q = seg.point_at(f64::from(i) / 8.0);
                            assert!(
                                mesh.contains(cad_values::Vec3::new(q.x, q.y, h / 2.0)),
                                "{what}: ({}, {}) outside the letter half-way up",
                                q.x,
                                q.y
                            );
                        }
                    }
                }
            }
        }
    }
}

/// A tapered pocket cut 5 mm down from a block's top face, from a 282 × 176 rounded rectangle whose
/// 2 mm corners are smaller than the 2.89 mm the 30° taper widens it by (#4825). Run on out of the
/// block with its slope, the tool narrowed there and closed its corner arcs: "the taper closes
/// the profile", though the pocket only grows. It runs on less, then starts on the face.
#[test]
fn a_tapered_cut_that_widens_cuts_from_small_corners() {
    let (w, h, r, depth) = (282.0, 176.0, 2.0, 5.0);
    for deg in [20.0f64, 30.0, 45.0] {
        let k = deg.to_radians().det_tan();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-159,-106],"p1":[159,106]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":20,"body_name":"Block"}));
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":20}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0":[-w / 2.0,-h / 2.0],"p1":[w / 2.0,h / 2.0],"radius":r}));
        run(&mut s, "sketch.finish", json!({}));
        let cut = json!({"distance":depth,"direction":"negative","taper":format!("{deg} deg"),"operation":"cut","targets":["Block"]});
        run(&mut s, "solid.extrude", cut);
        // The pocket: a rounded rectangle grown by k·t at depth t.
        let (l, c) = (depth, 4.0 - std::f64::consts::PI);
        let pocket =
            w * h * l + k * (w + h) * l * l + 4.0 / 3.0 * k * k * l.det_powi(3) - c * (r * r * l + r * k * l * l + k * k * l.det_powi(3) / 3.0);
        let v = volume(&mut s);
        assert!((v - (318.0 * 212.0 * 20.0 - pocket)).abs() < 1e-3 * pocket, "{deg}°: {v}, a {pocket} mm³ pocket");
        assert_eq!(s.world_state().unwrap().bodies.len(), 1);
    }
}

/// A tapered foot extruded 3 mm down from a part's bottom face and joined (#1534). Run on into
/// the part with their slope, sides that narrow the foot away from the face widened it past the
/// face: a box got a lip round its walls (0.16 mm wide, and nothing said), a cylinder's join found
/// no result, and sides that widen the foot met the face's edge there. A foot on the whole face is
/// sewn on along it; one drawn just inside the face's edge starts on it. Either way: the part plus
/// the frustum, and nothing beside the part's walls.
#[test]
fn a_tapered_foot_under_a_part_joins_as_drawn() {
    // (round, the foot's half width: the whole face, or just inside its edge)
    for (round, half) in [(false, 15.0), (true, 15.0), (false, 14.9)] {
        for taper in [-20.0f64, 20.0] {
            let t = taper.to_radians().det_tan();
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane":"XY"}));
            if round {
                run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":15}));
            } else {
                run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-15,-15],"p1":[15,15]}));
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance":10,"body_name":"B"}));
            let taper_deg = format!("{taper} deg");
            if half < 15.0 {
                run(&mut s, "sketch.create", json!({"plane":"XY"}));
                run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-half,-half],"p1":[half,half]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"distance":3,"direction":"negative","operation":"join","taper":taper_deg}));
            } else {
                let foot = json!({"face":[5,1,0],"face_body":"B","distance":3,"direction":"positive","operation":"join","taper":taper_deg});
                run(&mut s, "solid.extrude", foot);
            }
            let (part, frustum) = if round {
                let r = 15.0 + 3.0 * t;
                (std::f64::consts::PI * 225.0 * 10.0, std::f64::consts::PI * (225.0 + 15.0 * r + r * r))
            } else {
                let side = 2.0 * half + 6.0 * t;
                (9000.0, 4.0 * half * half + 2.0 * half * side + side * side)
            };
            let v = volume(&mut s);
            // The cylinder is measured on its mesh; a foot that starts on the face stands straight
            // for a hair first.
            let tol = if round || half < 15.0 { 2e-4 } else { 1e-9 } * (part + frustum);
            assert!((v - (part + frustum)).abs() < tol, "round {round}, half {half}, taper {taper}: {v} for {}", part + frustum);
            assert_eq!(s.world_state().unwrap().bodies.len(), 1);
            let state = s.model.state();
            let mesh = state.body("B").unwrap().mesh();
            // Beside the part, above the foot's start: nothing.
            let out = |x: f64, y: f64| if round { x.det_hypot(y) } else { x.abs().max(y.abs()) } > 15.0 + 1e-6;
            let beside = mesh.positions.iter().filter(|p| p.z > 1e-6 && out(p.x, p.y)).count();
            assert_eq!(beside, 0, "round {round}, half {half}, taper {taper}: {:?}", mesh.bounds());
        }
    }
}

/// A drafted extrude that starts above its sketch plane. The start offset moves the profile
/// along the sketch normal and the walls are drafted from there, so the section at the start
/// plane is the profile itself and the solid is the frustum over it, moved along the normal by
/// the offset. Controls that build today: the same extrude with the taper and no offset, and
/// with the offset and no taper. A taper with a symmetric offset, and one on a thin wall with
/// two sides, are still refused, by name (two-sided and symmetric tapers build:
/// `a_symmetric_taper_drafts_both_halves_from_the_start`).
#[test]
fn a_drafted_extrude_starts_at_an_offset() {
    use solidcraft_kernel::{FaceSurface, face_surface, measure as measure_body};
    // A 30 x 20 profile, 12 mm long, drafted 6 deg, started 4 mm along the normal.
    let (w, d, h, off) = (30.0, 20.0, 12.0, 4.0);
    let part = |p: Value| -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[w,d]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", p);
        s
    };
    // The straight prism, and the frustum over the profile: every edge moves out by z*tan a
    // over the start, so A(z) = (w + 2 z t)(d + 2 z t) and
    // V = integral of A over 0..h = w*d*h + (w + d)*t*h^2 + 4/3*t^2*h^3 (exact: A is quadratic).
    let prism = w * d * h;
    let frustum = |t: f64| w * d * h + (w + d) * t * h * h + 4.0 / 3.0 * t * t * h * h * h;
    // The two caps plus four trapezoid walls, each (base + top)/2 by the slant height h/cos a.
    let area_of = |a: f64| {
        let t = a.det_tan();
        w * d + (w + 2.0 * h * t) * (d + 2.0 * h * t) + 2.0 * h / a.det_cos() * ((w + h * t) + (d + h * t))
    };

    // Control: the taper alone, from the sketch plane.
    let want = frustum(6f64.to_radians().det_tan());
    let mut s = part(json!({"distance":h,"taper":"6 deg","body_name":"B"}));
    let v = volume(&mut s);
    assert!(rel(v, want) < 1e-9, "taper alone: {v} mm3 for {want}");

    // Control: the offset alone, no taper: the prism, moved along the normal.
    let mut s = part(json!({"distance":h,"start_offset":off,"body_name":"B"}));
    let v = volume(&mut s);
    assert!(rel(v, prism) < 1e-9, "offset alone: {v} mm3 for {prism}");
    let st = s.model.state();
    let m = measure_body(&st.body("B").unwrap().body).unwrap();
    assert!((m.bbox.min.z - off).abs() < 1e-9 && (m.bbox.max.z - (off + h)).abs() < 1e-9, "offset alone: {:?}", m.bbox);

    // Both: the frustum over the profile, standing on the offset plane, either way along the
    // normal and drafted either outward or inward.
    for deg in [6.0f64, -6.0] {
        for (dir, sign) in [("positive", 1.0f64), ("negative", -1.0)] {
            let (ang, t) = (deg.to_radians(), deg.to_radians().det_tan());
            let (v_want, a_want) = (frustum(t), area_of(ang));
            let at = format!("{deg} deg {dir}");
            let mut s = part(json!({"distance":h,"direction":dir,"start_offset":off,"taper":format!("{deg} deg"),"body_name":"B"}));
            let v = volume(&mut s);
            assert!(rel(v, v_want) < 1e-9, "{at}: {v} mm3 for {v_want}");
            let st = s.model.state();
            let b = &st.body("B").unwrap().body;
            let m = measure_body(b).unwrap();
            assert_eq!(st.bodies.len(), 1, "{at}: one body");
            assert_eq!(m.shells, 1, "{at}: one lump");
            assert_eq!(m.merged.faces, 6, "{at}: four walls and two caps");
            // The area pins both caps: the profile at the offset plane, the drafted section at
            // the far end. (The volume alone cannot: it is measured on a tessellation.)
            assert!(rel(m.area, a_want) < 1e-9, "{at}: {} mm2 for {a_want}", m.area);
            // The solid lies between the offset plane and the far end, and the widening (or
            // narrowing) is all on the far side of the profile.
            let (lo, far) = if sign > 0.0 { (off, off + h) } else { (off - h, off) };
            assert!((m.bbox.min.z - lo).abs() < 1e-9 && (m.bbox.max.z - (lo + h)).abs() < 1e-9, "{at}: {:?}", m.bbox);
            let (x0, x1) = (0f64.min(-h * t), w.max(w + h * t));
            let (y0, y1) = (0f64.min(-h * t), d.max(d + h * t));
            assert!((m.bbox.min.x - x0).abs() < 1e-9 && (m.bbox.max.x - x1).abs() < 1e-9, "{at}: {:?} for x {x0}..{x1}", m.bbox);
            assert!((m.bbox.min.y - y0).abs() < 1e-9 && (m.bbox.max.y - y1).abs() < 1e-9, "{at}: {:?} for y {y0}..{y1}", m.bbox);
            // Every face names an exact surface: four planes leaning by the taper and two flat
            // caps, one of them the profile's plane at the offset. A tessellated stand-in
            // measures nearly the same volume and names no surface at all.
            let (mut walls, mut caps) = (0, 0);
            for i in 0..b.face_count() {
                match face_surface(b, i) {
                    Some(FaceSurface::Plane { normal, point }) if normal.z.abs() > 1.0 - 1e-9 => {
                        caps += 1;
                        assert!((point.z - lo).abs() < 1e-9 || (point.z - far).abs() < 1e-9, "{at}: a cap at z = {}", point.z);
                    }
                    Some(FaceSurface::Plane { normal, .. }) => {
                        walls += 1;
                        assert!((normal.z + sign * ang.det_sin()).abs() < 1e-9, "{at}: a wall leaning {}, not {}", normal.z, -sign * ang.det_sin());
                    }
                    other => panic!("{at}: face {i} is {other:?}"),
                }
            }
            assert_eq!((walls, caps), (4, 2), "{at}");
        }
    }

    // The extents that are still to come are refused, and say which they are.
    for (p, why) in [
        (json!({"distance":h,"direction":"symmetric","start_offset":off,"symmetric_offset":true,"taper":"6 deg"}), "a taper with symmetric offset"),
        (json!({"distance":h,"distance2":5,"thin":true,"thickness":1,"taper":"6 deg"}), "a taper on a thin extrude with two sides or symmetric"),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[w,d]}));
        run(&mut s, "sketch.finish", json!({}));
        let e = s.execute("solid.extrude", &p).unwrap_err().to_string();
        assert!(e.contains(&format!("not supported yet: {why}")), "{p}: {e}");
    }
}

/// The solid a drafted extrude of the `w` x `d` rectangle at (0, 0)..(w, d) on XY makes: one body
/// of one lump. Its volume, area, height range and faces: `walls` planes leaning by the tapers
/// and two flat caps, at `z0` and `z1`, none on the plane the halves meet on.
fn drafted_solid(s: &mut Session, (w, d): (f64, f64), (z0, z1): (f64, f64), walls: usize) -> (f64, f64) {
    use solidcraft_kernel::{FaceSurface, face_surface, measure as measure_body};
    let v = volume(s);
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "one body");
    let b = &st.body("B").unwrap().body;
    let m = measure_body(b).unwrap();
    assert_eq!(m.shells, 1, "one lump");
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert!((m.bbox.min.z - z0).abs() < 1e-9 && (m.bbox.max.z - z1).abs() < 1e-9, "{:?} for z {z0}..{z1}", m.bbox);
    let (mut planes, mut caps) = (0, 0);
    for i in 0..b.face_count() {
        match face_surface(b, i) {
            Some(FaceSurface::Plane { normal, point }) if normal.z.abs() > 1.0 - 1e-9 => {
                caps += 1;
                assert!((point.z - z0).abs() < 1e-9 || (point.z - z1).abs() < 1e-9, "a cap at z = {}", point.z);
            }
            Some(FaceSurface::Plane { .. }) => planes += 1,
            other => panic!("face {i} is {other:?}"),
        }
    }
    assert_eq!((planes, caps), (walls, 2), "{w} x {d}");
    (v, m.area)
}

/// A rectangle `w` x `d` drafted so each side moves out by `s * t` at the signed height `s` along
/// the first side's way (`t` = tan of the taper): A(s) = (w + 2 s t)(d + 2 s t), so over `s0..s1`
/// V = w d (s1 - s0) + (w + d) t (s1^2 - s0^2) + 4/3 t^2 (s1^3 - s0^3) (exact: A is quadratic).
/// The frustum of height h is `drafted_volume(w, d, 0, h, t)`.
fn drafted_volume(w: f64, d: f64, s0: f64, s1: f64, t: f64) -> f64 {
    w * d * (s1 - s0) + (w + d) * t * (s1 * s1 - s0 * s0) + 4.0 / 3.0 * t * t * (s1.det_powi(3) - s0.det_powi(3))
}

/// Area of the walls of that rectangle's frustum of height `h` drafted `a` radians: four
/// trapezoids, each (base + top)/2 by the slant height h / cos a.
fn drafted_walls(w: f64, d: f64, h: f64, a: f64) -> f64 {
    let t = a.det_tan();
    2.0 * h / a.det_cos() * ((w + h * t) + (d + h * t))
}

/// A symmetric extrude with a taper (#22419): each half is drafted by the taper from the start
/// plane outward, so the solid is two frusta over the profile, back to back. 24 mm total at
/// 6 deg: V = 2 * frustum_12(tan 6), and the area is the two far caps (w + 2*12 t)(d + 2*12 t)
/// plus both halves' walls. The halves meet on the profile at z = 0, which is no face.
#[test]
fn a_symmetric_taper_drafts_both_halves_from_the_start() {
    let (w, d, h) = (30.0, 20.0, 12.0);
    let a = 6f64.to_radians();
    let t = a.det_tan();
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[w,d]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":2.0 * h,"direction":"symmetric","taper":"6 deg","body_name":"B"}));
    let (v, area) = drafted_solid(&mut s, (w, d), (-h, h), 8);
    let v_want = 2.0 * drafted_volume(w, d, 0.0, h, t);
    let far = (w + 2.0 * h * t) * (d + 2.0 * h * t);
    let a_want = 2.0 * (far + drafted_walls(w, d, h, a));
    assert!(rel(v, v_want) < 1e-9, "{v} mm3 for {v_want}");
    assert!(rel(area, a_want) < 1e-9, "{area} mm2 for {a_want}");
}

/// Two Sides with a taper on each (#22419): the first side 12 mm up drafted 6 deg, the second
/// 5 mm down drafted `taper2`, each from the start plane, so V = frustum_12(tan 6) +
/// frustum_5(tan t2). Without `taper2` the second side takes the first's taper, as a symmetric
/// extrude's halves do. With `taper2` = 0 the second side is the straight prism, w d 5. With
/// `taper2` = -6 deg the second side's walls continue the first's
/// through the profile: one drafted solid over s in -5..12, whose walls are one plane each.
#[test]
fn a_two_sided_taper_drafts_each_side_by_its_own_taper() {
    let (w, d) = (30.0, 20.0);
    let tan = |deg: f64| deg.to_radians().det_tan();
    // (taper2, wall faces, the volume: side 1 over 0..12 at 6 deg, side 2 over 0..5 at its taper)
    let f = |s0: f64, s1: f64, deg: f64| drafted_volume(w, d, s0, s1, tan(deg));
    for (taper2, walls, v_want) in [
        (Some("-3 deg"), 8, f(0.0, 12.0, 6.0) + f(0.0, 5.0, -3.0)),
        (None, 8, f(0.0, 12.0, 6.0) + f(0.0, 5.0, 6.0)),
        // An undrafted second side is the straight prism over the profile: w d 5.
        (Some("0 deg"), 8, f(0.0, 12.0, 6.0) + w * d * 5.0),
        // One plane through the profile: the section at s along the first side is grown by
        // s tan 6, for s from -5 to 12.
        (Some("-6 deg"), 4, f(-5.0, 12.0, 6.0)),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[w,d]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"distance":12,"distance2":5,"taper":"6 deg","body_name":"B"});
        if let Some(t2) = taper2 {
            p["taper2"] = json!(t2);
        }
        run(&mut s, "solid.extrude", p);
        let (v, _) = drafted_solid(&mut s, (w, d), (-5.0, 12.0), walls);
        assert!(rel(v, v_want) < 1e-9, "taper2 {taper2:?}: {v} mm3 for {v_want}");
    }
}

/// A two-sided drafted cut inside a block (#22419) takes out exactly the two frusta: the block,
/// 50 x 40 x 40 from (-10, -10, -20), less frustum_12(tan 6) + frustum_5(tan -3) over the
/// 30 x 20 profile, which stays inside it (it grows at most 12 tan 6 = 1.3 mm).
#[test]
fn a_two_sided_drafted_cut_removes_both_frusta() {
    let (w, d) = (30.0, 20.0);
    let tan = |deg: f64| deg.to_radians().det_tan();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":50,"width":40,"height":40,"corner":[-10,-10,-20],"body_name":"Block"}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[w,d]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":12,"distance2":5,"taper":"6 deg","taper2":"-3 deg","operation":"cut","targets":["Block"]}));
    let removed = drafted_volume(w, d, 0.0, 12.0, tan(6.0)) + drafted_volume(w, d, 0.0, 5.0, tan(-3.0));
    let want = 50.0 * 40.0 * 40.0 - removed;
    let v = volume(&mut s);
    assert!(rel(v, want) < 1e-9, "{v} mm3 for {want}");
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// A taper renames no cap (#22419): a symmetric extrude started 8 mm up, 10 mm in total (both
/// caps above the sketch plane, at 3 and 13 along its normal), a two-sided one, 12 up and 5 down,
/// and that one with an undrafted second side (`taper2` 0) give their caps the names the
/// straight extrude gives them. The symmetric one again on a sketch whose normal is -Z (x along
/// X, y along -Y), where its caps lie at z = -3 and -13: two caps named alike are numbered by
/// where they lie, whichever way the sketch faces.
#[test]
fn a_taper_on_two_sides_keeps_the_straight_cap_names() {
    let (w, d) = (30.0, 20.0);
    let xy = json!("XY");
    let down = json!({"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,-1,0]});
    for (plane, p, y, (z0, z1)) in [
        (&xy, json!({"distance":10,"direction":"symmetric","start_offset":8}), d / 2.0, (3.0, 13.0)),
        (&xy, json!({"distance":12,"distance2":5}), d / 2.0, (-5.0, 12.0)),
        (&xy, json!({"distance":12,"distance2":5,"taper2":"0 deg"}), d / 2.0, (-5.0, 12.0)),
        (&down, json!({"distance":10,"direction":"symmetric","start_offset":8}), -d / 2.0, (-3.0, -13.0)),
    ] {
        let caps = |taper: Option<&str>| {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane":plane}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[w,d]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut p = p.clone();
            if let Some(t) = taper {
                p["taper"] = json!(t);
            }
            run(&mut s, "solid.extrude", p);
            let pts = [cad_values::Vec3::new(w / 2.0, y, z0), cad_values::Vec3::new(w / 2.0, y, z1)];
            solidcraft_doc::naming::face_names_at(&s.model.state(), &pts)
        };
        let straight = caps(None);
        assert!(straight.iter().all(|n| !n.is_empty()), "{plane} {p}: {straight:?}");
        let tapered = caps(Some("6 deg"));
        assert_eq!(tapered, straight, "{plane} {p}: tapered {tapered:?}, straight {straight:?}");
    }
}

/// `taper2` is the second side's: without `distance2` the command refuses it, by name.
#[test]
fn a_second_taper_needs_a_second_side() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[30,20]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.extrude", &json!({"distance":12,"taper":"6 deg","taper2":"3 deg"})).unwrap_err().to_string();
    assert!(e.contains("`taper2` goes with `distance2`"), "{e}");
}

/// A second side that runs Through All or To Object (#18691) takes no taper yet: a taper on the
/// first side (which the second would take) or one of its own is refused, by name, and the
/// design keeps no half-built feature.
#[test]
fn a_taper_with_the_second_side_through_all_or_to_object_is_refused() {
    for second in [json!({"through_all2":true}), json!({"to2":[0,0,-20]})] {
        for tapers in [json!({"taper":"6 deg"}), json!({"taper":"6 deg","taper2":"3 deg"}), json!({"taper":"0 deg","taper2":"3 deg"})] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":40,"width":40,"height":40,"corner":[-20,-20,-20],"body_name":"Box"}));
            run(&mut s, "sketch.create", json!({"plane":"XY","name":"Hole"}));
            run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":5}));
            run(&mut s, "sketch.finish", json!({}));
            let before = s.doc.to_json();
            let mut p = json!({"sketch":"Hole","distance":"5 mm","operation":"cut","targets":["Box"]});
            p.as_object_mut().unwrap().extend(second.as_object().unwrap().clone());
            p.as_object_mut().unwrap().extend(tapers.as_object().unwrap().clone());
            let e = s.execute("solid.extrude", &p).unwrap_err().to_string();
            assert!(e.contains("a taper with the second side Through All or To Object"), "{second} {tapers}: {e}");
            assert_eq!(s.doc.to_json(), before, "{second} {tapers}: the design is unchanged");
        }
    }
}

/// A drafted pocket that starts above its sketch plane, cut into a body three booleans deep:
/// its rim lies on a face bounded by an intersection curve, not by straight lines. The tool
/// lies wholly in material, so the cut removes exactly the frustum over its profile.
#[test]
fn a_drafted_offset_cut_into_a_body_with_history() {
    use solidcraft_kernel::{FaceSurface, face_surface, measure as measure_body};
    let (w, d, h, off) = (30.0, 20.0, 12.0, 18.0);
    let (ang, t) = (6f64.to_radians(), 6f64.to_radians().det_tan());
    let frustum = w * d * h + (w + d) * t * h * h + 4.0 / 3.0 * t * t * h * h * h;
    let unnamed = |b: &solidcraft_kernel::Body| (0..b.face_count()).filter(|i| face_surface(b, *i).is_none()).count();

    let mut s = Session::default();
    // A 60 x 40 x 30 block, a round boss joined through its far side and out of its top, and a
    // round pocket cut in the top: the top face is bounded by the boss's intersection curve.
    run(&mut s, "solid.box", json!({"length":60,"width":40,"height":30,"corner":[0,0,0],"body_name":"P"}));
    run(&mut s, "solid.cylinder", json!({"radius":8,"height":46,"base":[58,20,-8],"operation":"join"}));
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":12,"base":[10,34,20],"operation":"cut"}));
    let before = volume(&mut s);
    {
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1, "the block, the boss and the pocket are one body");
        assert_eq!(unnamed(&st.body("P").unwrap().body), 0, "faces without a surface before the cut");
    }

    // The pocket: drafted 6 deg outward, starting 18 mm up the normal and out through the top.
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[35,25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":h,"start_offset":off,"taper":"6 deg","operation":"cut"}));
    let after = volume(&mut s);
    let removed = before - after;
    assert!((removed - frustum).abs() < 1e-6 * frustum, "{removed} mm3 removed for the frustum's {frustum}");

    let st = s.model.state();
    let b = &st.body("P").unwrap().body;
    let m = measure_body(b).unwrap();
    assert_eq!(st.bodies.len(), 1, "one body");
    assert_eq!(m.shells, 1, "one lump: the pocket is open at the top");
    assert_eq!(unnamed(b), 0, "faces without a surface after the cut");
    // Four drafted walls, and the pocket's floor at the offset: the only leaning planes of the
    // body (the block's own faces are level or upright), and the only face in the plane the cut
    // starts on. A cut keeps the tool's sides facing into the pocket, so a wall drafted outward
    // by a leans by +sin a, the other way round from the same extrude as a new body.
    let (mut walls, mut floor) = (0, 0);
    for i in 0..b.face_count() {
        let Some(FaceSurface::Plane { normal, point }) = face_surface(b, i) else { continue };
        if (normal.z - ang.det_sin()).abs() < 1e-9 {
            walls += 1;
        } else if normal.z > 1.0 - 1e-9 && (point.z - off).abs() < 1e-9 {
            floor += 1;
        } else {
            assert!(normal.z.abs() < 1e-9 || normal.z.abs() > 1.0 - 1e-9, "a plane leaning {}, neither the block's nor the pocket's", normal.z);
        }
    }
    assert_eq!((walls, floor), (4, 1), "four drafted walls, and the pocket's floor at z = {off}");
}

/// A rounded part as drawn in the app: a rectangle and a quarter circle tangent to its top
/// line, extruded together. The arc (about (62.17, -21), radius 21) ends square at the front
/// face and in a knife-edge tip where it runs into the back face.
fn knife_edge_part() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0.0, 0.0], "p1": [41.5, -21.0]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "text_at": [36.5, -8.5], "value": "21 mm"}));
    run(&mut s, "sketch.line", json!({"infer": true, "points": ["p2", [61.5, -21.0]]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l5"], "text_at": [54.5, -26.5], "value": "21"}));
    run(&mut s, "sketch.circle.center", json!({"center": "l5.end", "radius": 21.0}));
    run(&mut s, "sketch.line", json!({"infer": true, "points": ["p3", [62.166666666666664, 0.0]]}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "c1", "b": "l6"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"direction": "positive", "distance": "10 mm", "operation": "new", "profiles": [0, 1], "sketch": 1}));
    s
}

#[cfg(feature = "solidcore")]
/// The volume of the session's bodies through the display plan (the measure's mesh cuts across
/// the concave arc). It holds to about 1e-3 of what a blend removes here; the bounds below are
/// about twice what each test reads.
fn planned(s: &Session) -> f64 {
    s.model
        .state()
        .bodies
        .iter()
        .map(|b| {
            solidcraft_kernel::evaluate::plan_mesh(&b.body.mesh_plan(&solidcraft_kernel::MeshTolerance::chord(2e-4)).unwrap())
                .unwrap()
                .measure()
                .volume
        })
        .sum()
}

/// The middle of the part's arc.
const KNIFE_ARC_MID: [f64; 2] = [62.166666666666664 - 21.0 * std::f64::consts::FRAC_1_SQRT_2, -21.0 + 21.0 * std::f64::consts::FRAC_1_SQRT_2];

/// Simpson's rule over the round's corner (2 × 2 less a quarter disc) at distance ρ = 21 + x
/// from the arc's axis, times `length(ρ)`.
fn round_along(length: impl Fn(f64) -> f64) -> f64 {
    let (r, n) = (2.0f64, 2000);
    let h = r / n as f64;
    (0..=n)
        .map(|i| {
            let x = i as f64 * h;
            let w = if i == 0 || i == n { 1.0 } else { [2.0, 4.0][i % 2] };
            w * (r - (r * r - (r - x) * (r - x)).max(0.0).sqrt()) * length(21.0 + x)
        })
        .sum::<f64>()
        * h
        / 3.0
}

#[cfg(feature = "solidcore")]
/// Its edges are stored the other way round from their curves, which once chained the arc
/// with the front edge across their corner. Rounding the arc at the bottom and the top removes
/// the round's section along it, cut off at the tip by the back face's plane: ρ asin(21 / ρ).
#[test]
fn fillet_an_arc_that_runs_into_a_knife_edge_tip() {
    let mut s = knife_edge_part();
    let before = planned(&s);
    let [x, y] = KNIFE_ARC_MID;
    run(&mut s, "solid.fillet", json!({"edges": [[x, y, 0.0]], "radius": 2}));
    run(&mut s, "solid.fillet", json!({"edges": [[x, y, 10.0]], "radius": 2}));
    let removed = round_along(|rho| rho * (21.0 / rho).det_asin());
    let after = planned(&s);
    assert!(rel(before - after, 2.0 * removed) < 2e-3, "removed {} vs {}", before - after, 2.0 * removed);
}

#[cfg(feature = "solidcore")]
/// The part's front corner (the front face into the arc) rounded with 2 first, then the bottom
/// run (front edge, the corner round's arc, the arc) with 2 as well: a round on a round of the
/// same radius. Along the front edge a straight round; at the corner the ball turns about one
/// point, a piece of sphere (θ r³ / 6 over the corner's θ); along the arc the torus section from
/// the corner round to the tip.
#[test]
fn fillet_a_run_over_a_corner_rounded_with_the_same_radius() {
    let mut s = knife_edge_part();
    run(&mut s, "solid.fillet", json!({"edges": [[41.1667, -21.0, 5.0]], "radius": 2}));
    let before = planned(&s);
    let [x, y] = KNIFE_ARC_MID;
    // The corner round: about (62.17 - √(23² - 2²), -19), its arc's middle 2 from there.
    let cx = 62.166666666666664 - (23.0f64 * 23.0 - 4.0).sqrt();
    let joint = 2.0f64.det_atan2((23.0f64 * 23.0 - 4.0).sqrt());
    let theta = std::f64::consts::FRAC_PI_2 - joint;
    let corner_mid = [cx + 2.0 * (theta / 2.0).det_sin(), -19.0 - 2.0 * (theta / 2.0).det_cos()];
    run(&mut s, "solid.fillet", json!({"edges": [[x, y, 0.0], [corner_mid[0], corner_mid[1], 0.0], [20.0, -21.0, 0.0]], "radius": 2}));
    let removed = (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * cx + theta * 8.0 / 6.0 + round_along(|rho| rho * ((21.0 / rho).det_asin() - joint));
    let after = planned(&s);
    assert!(rel(before - after, removed) < 1e-3, "removed {} vs {removed}", before - after);
}

#[cfg(feature = "solidcore")]
/// Straight edges of the part ending at its arc wall: the long front edge at the top (the wall
/// cuts the round off at x = 62.17 − √(21² − d²), d from the front face) and the back edge at
/// the top, which runs into the knife-edge tip (x = 62.17 − √(21² − (21 − d)²), d from the back
/// face).
#[test]
fn fillet_straight_edges_that_end_at_the_arc_wall() {
    let cx = 62.166666666666664;
    for (edge, cut) in [([20.0, -21.0, 10.0], 0.0), ([30.0, 0.0, 10.0], 21.0)] {
        let mut s = knife_edge_part();
        let before = planned(&s);
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 2}));
        let removed = round_along(|rho| {
            let d = rho - 21.0;
            cx - (441.0 - (cut - d) * (cut - d)).sqrt()
        });
        let after = planned(&s);
        assert!(rel(before - after, removed) < 3e-3, "{edge:?}: removed {} vs {removed}", before - after);
    }
}

#[cfg(feature = "solidcore")]
/// Rounds of the edges at the arc's top front corner, two or all three together (r 2): they meet
/// in creases (with all three, a piece of sphere fills the corner). Each set takes off its rounds
/// alone, less what each alone takes in a box about the corner, plus what they take there
/// together: the CSG grid of the kernel's `rounds_meeting_at_a_corner_of_an_arc_wall`
/// (curvecorner_tests.rs, 0.02 mm cells), within its accuracy.
#[test]
fn fillet_edges_meeting_at_the_front_corner_of_the_arc() {
    // In the box about the corner: what the long edge's, the arc's and the upright's rounds take
    // alone, and what two or all three take together.
    let corner = [2.719176, 3.015864, 1.863];
    let together = [(vec![0, 2], 3.886936), (vec![0, 1], 4.971256), (vec![1, 2], 4.19864), (vec![0, 1, 2], 6.3332)];
    let [x, y] = KNIFE_ARC_MID;
    let (long, arc, upright) = ([20.0, -21.0, 10.0], [x, y, 10.0], [41.1667, -21.0, 5.0]);
    let off = |edges: Vec<[f64; 3]>| {
        let mut s = knife_edge_part();
        let before = planned(&s);
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 2}));
        before - planned(&s)
    };
    let edges = [long, arc, upright];
    let alone = edges.map(|e| off(vec![e]));
    for (which, both) in together {
        let want = which.iter().map(|i| alone[*i] - corner[*i]).sum::<f64>() + both;
        let got = off(which.iter().map(|i| edges[*i]).collect());
        assert!((got - want).abs() < 0.03, "{which:?}: removed {got} vs {want}");
    }
}

#[cfg(feature = "solidcore")]
/// The long top front edge rounded, then the small front-left upright as a fillet of its own
/// (as in the app). The upright's tangent chain (the Fillet default, since 84bd2daad) runs on
/// through the first round's end, the quarter circle on the left face, to the top-left edge, so
/// the second fillet rounds the upright and the top-left edge: it takes off what the three edges
/// take together.
#[test]
fn fillet_the_long_edge_then_the_small_left_edge() {
    let mut s = knife_edge_part();
    let before = planned(&s);
    run(&mut s, "solid.fillet", json!({"edges": [[20.0, -21.0, 10.0]], "radius": 2}));
    run(&mut s, "solid.fillet", json!({"edges": [[0.0, -21.0, 5.0]], "radius": 2}));
    let one_by_one = before - planned(&s);
    let mut s = knife_edge_part();
    run(&mut s, "solid.fillet", json!({"edges": [[20.0, -21.0, 10.0], [0.0, -21.0, 5.0], [0.0, -10.0, 10.0]], "radius": 2}));
    let together = before - planned(&s);
    // Within the display meshes' accuracy (the two are built of different faces).
    assert!(rel(one_by_one, together) < 2e-4, "one by one {one_by_one} vs together {together}");
}

#[cfg(feature = "solidcore")]
/// The long top front edge and the front-left vertical edge rounded together (r 2): the long
/// round ends at the arc wall, the two meet at the top-left corner (the top-left edge sharp).
/// Each removes its own round (the long one cut off by the wall), less what both would take at
/// the corner: in its 2 mm cube, what lies outside both quarter circles, ∫ (2 − √(4 − t²))² dt
/// over 0..2 = 16 − 8/3 − 4π.
#[test]
fn fillet_two_edges_meeting_at_a_corner_one_running_into_the_arc_wall() {
    let mut s = knife_edge_part();
    let before = planned(&s);
    run(&mut s, "solid.fillet", json!({"edges": [[20.0, -21.0, 10.0], [0.0, -21.0, 5.0]], "radius": 2}));
    let long = round_along(|rho| 62.166666666666664 - (441.0 - (rho - 21.0) * (rho - 21.0)).sqrt());
    let upright = (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 10.0;
    let removed = long + upright - (16.0 - 8.0 / 3.0 - 4.0 * std::f64::consts::PI);
    let after = planned(&s);
    assert!(rel(before - after, removed) < 1e-3, "removed {} vs {removed}", before - after);
}

/// A line of text cut into a block (#391): the boolean came out empty on it after two minutes
/// of retries, at 3.5 mm deep. Two walls of a letter met the block's face 2e-7 mm apart, which
/// truck read as two vertices, and the result's shell did not close. The cut works at any
/// depth now, and takes out the same section at each (the text runs off the block's end, so a
/// little less than the letters).
#[test]
fn a_line_of_text_cuts_into_a_block_at_any_depth() {
    let mut removed = Vec::new();
    let mut area = 0.0;
    for depth in [1.0, 3.5] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[105,26]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":-40}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.text", json!({"text":"textvraiment tres long","at":[3,9],"height":7.81}));
        let state = s.world_state().unwrap();
        let ss = state.sketch(s.active_sketch.unwrap()).unwrap();
        // The letters' area, counters left out (a letter's hole is its own profile too).
        let sorted = |ids: &[String]| {
            let mut ids = ids.to_vec();
            ids.sort();
            ids
        };
        let counter = |p: &solidcraft_sketch::Profile| ss.profiles.iter().any(|q| q.hole_curves.iter().any(|h| sorted(h) == sorted(&p.outer_curves)));
        area = ss.profiles.iter().filter(|p| !counter(p)).map(|p| p.area).sum();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":-depth,"operation":"cut"}));
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        removed.push((105.0 * 26.0 * 40.0 - volume) / depth);
        assert_eq!(s.world_state().unwrap().bodies.len(), 1);
    }
    let (shallow, deep) = (removed[0], removed[1]);
    assert!((deep - shallow).abs() < 1e-3 * shallow, "{shallow} mm² taken out at 1 mm, {deep} mm² at 3.5 mm");
    assert!(shallow > 0.85 * area && shallow < area, "{shallow} mm² taken out, the letters are {area} mm²");
}

/// A design saved before tapered sides were built through `taper_loop` (#1014), by the build
/// before it: two tapered bosses apart from each other (now joined in one boolean), a fillet on
/// a sloping side edge of one and on the top edge of the other, both saved by edge name. The
/// sloping edge is still the edge its name names. The top edge was saved as an edge of piece `#1`
/// of the cone's side, which is one face now: no edge is that edge any more, so that fillet fails
/// and asks for its edge to be picked again (never the nearest edge of the whole face), and the
/// rest of the part comes out as before.
#[test]
fn a_fillet_saved_on_a_piece_of_a_tapered_side_that_is_whole_now_asks_for_its_edge_again() {
    let text = include_str!("../../../../tests/taper/before-1014/two_tapered_bosses_filleted.json");
    let mut s = Session::new(solidcraft_doc::Document::from_json(text).unwrap());
    let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for name in ["Extrude2", "Fillet1"] {
        let id = s.doc.find_feature(name).unwrap().id;
        let r = s.model.result(id).unwrap();
        assert!(r.error.is_none() && r.warning.is_none(), "{name}: {:?} {:?}", r.error, r.warning);
    }
    let fillet = s.doc.find_feature("Fillet2").unwrap().id;
    let error = s.model.result(fillet).unwrap().error.clone().unwrap();
    assert_eq!(solidcraft_doc::reselect_parts(&error), Some(("Fillet2", "F4:side:c1#1|F4:top#[F4:side:c1]")), "{error}");
    // In closed form: the 80 × 40 × 20 block, the 20 × 20 boss 10 high tapered 5° in (a frustum,
    // top 20 − 20 tan 5° square: 3660.251034), the Ø16 boss tapered alike (a cone frustum, top
    // radius 8 − 10 tan 5°: 1798.751833); less the R1 round along a sloping corner (the corner's
    // section, r²(cot φ/2 − (π − φ)/2) at its dihedral angle φ = 90.435°, times its length
    // between z = 20 and 30: 2.124401). The R0.5 round all round the cone's top (1.928463) is
    // the failed fillet's.
    assert!((volume - 69456.878467).abs() < 1e-3, "{volume}");
    assert_eq!(s.world_state().unwrap().bodies.len(), 1);
}

/// #1360: a ring drawn round a hole, its inner circle on the hole's wall, cut into a chamfered
/// disc. The ring's hole lies over the part's hole all the way down the cut, so the tool takes
/// it in (a disc instead of a ring cuts the same): its wall no longer lies on the hole's wall,
/// which the boolean couldn't intersect. Over a hole whose floor the cut reaches, the ring's hole
/// stays: the material under the floor is not cut (the cut may still fail there, as before).
#[test]
fn a_ring_cut_round_a_hole_takes_in_the_hole_it_is_drawn_round() {
    let ring = |hole: Value| {
        let mut s = Session::default();
        for (c, p) in [
            ("sketch.create", json!({"plane":"XY"})),
            ("sketch.circle.center", json!({"center":[0,0],"radius":40})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance":10})),
            ("solid.hole", hole),
            ("solid.chamfer", json!({"edges":[[40,0,10]],"distance":1})),
            ("sketch.create", json!({"plane":{"face":[0,0,10]}})),
            ("sketch.circle.center", json!({"center":[20,0],"radius":3})),
            ("sketch.circle.center", json!({"center":[20,0],"radius":6})),
            ("sketch.finish", json!({})),
        ] {
            run(&mut s, c, p);
        }
        let before = volume(&mut s);
        // Profile 2: the ring between the hole's wall and the larger circle.
        let r = s.execute("solid.extrude", &json!({"direction":"negative","distance":"3","operation":"cut","profiles":[2]}));
        let clean = r.as_ref().ok().and_then(|v| v["feature"].as_u64()).and_then(|id| s.model.result(id)).is_some_and(|f| f.error.is_none());
        (r.is_ok(), before - volume(&mut s), clean)
    };
    let taken = std::f64::consts::PI * (36.0 - 9.0) * 3.0;
    let (ok, through, clean) = ring(json!({"position":[20,0,10],"diameter":6}));
    assert!(ok && clean && rel(through, taken) < 1e-3, "{through} vs {taken}");
    // A blind hole 1 deep: under its floor the ring's hole is material, and nothing of it goes.
    let (ok, blind, _) = ring(json!({"position":[20,0,10],"diameter":6,"depth":1}));
    assert!(if ok { rel(blind, taken) < 1e-3 } else { blind.abs() < 1e-6 }, "{ok} {blind} vs {taken}");
}

/// #1360: an annulus cut 3 mm into a chamfered disc, its inner circle on a hole's wall. The
/// boolean can't intersect the two walls lying on each other; its last resort (the tool moved by
/// a micron) left a face a hair wide that meshes as its whole plane at a fine step, and the part
/// came back 21000 mm³ larger than before, a square plane across it. A cut may fail there, but it
/// never gives back more than it was given.
#[test]
fn a_cut_flush_with_a_hole_never_grows_the_part() {
    let mut s = Session::default();
    for (c, p) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.circle.center", json!({"center":[0,0],"radius":40})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance":10})),
        ("solid.hole", json!({"position":[20,0,10],"diameter":6})),
        ("solid.chamfer", json!({"edges":[[40,0,10]],"distance":1})),
        ("sketch.create", json!({"plane":{"face":[0,0,10]}})),
        ("sketch.circle.center", json!({"center":[20,0],"radius":3})),
        ("sketch.circle.center", json!({"center":[20,0],"radius":6})),
        ("sketch.finish", json!({})),
    ] {
        run(&mut s, c, p);
    }
    let before = volume(&mut s);
    // Profile 2: the annulus between the hole's wall and the larger circle.
    let r = s.execute("solid.extrude", &json!({"direction":"negative","distance":"3","operation":"cut","profiles":[2]}));
    let after = volume(&mut s);
    let ring = std::f64::consts::PI * (36.0 - 9.0) * 3.0;
    match r {
        Ok(_) => assert!(rel(before - after, ring) < 1e-2, "{before} -> {after}, want {ring} taken"),
        Err(_) => assert!(rel(after, before) < 1e-9, "{before} -> {after} after a failed cut"),
    }
}

/// A line of text cut into a face: the letters' curves (the font's quadratics) are read
/// exactly, and the cut is decided in 2D in one boolean, at any depth and where the text runs
/// off the face. The B-rep boolean failed on many letters at once ("no result" at 3.5 mm, and
/// off the edge), else took one letter at a time on an ever larger body (tens of seconds).
#[test]
fn a_line_of_text_is_cut_in_one_exact_boolean() {
    let cut = |at: [f64; 2], depth: f64| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[105,26]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":40}));
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane":{"face":[50,13,40]}}));
        run(&mut s, "sketch.text", json!({"text":"textvraiment tres long","at":at,"height":7.81}));
        run(&mut s, "sketch.finish", json!({}));
        let id = run(&mut s, "solid.extrude", json!({"distance":-depth,"operation":"cut"}))["feature"].as_u64().unwrap();
        let r = s.model.result(id).unwrap();
        assert!(r.error.is_none(), "{at:?} {depth}: {r:?}");
        before - volume(&mut s)
    };
    // Straight walls: the material taken grows with the depth, the letters' area each mm.
    let (one, deep) = (cut([3.0, 9.0], 1.0), cut([3.0, 9.0], 3.5));
    assert!(rel(deep, 3.5 * one) < 1e-3, "{one} {deep}");
    // Off the face's edge, the part of the text still over it.
    let off = cut([-6.0, 20.0], 1.0);
    assert!(off > 0.0 && off < one, "{off} {one}");
}

/// A line of text cut right through a part, and one joined on in relief, are decided in 2D in
/// one boolean too. Through, each letter's counter (inside an "e" or an "a") comes out as a
/// piece of its own. In relief the letters are joined to the part all at once: one by one, each
/// joined to a part grown by the ones before, it took minutes.
#[test]
fn a_line_of_text_cut_through_or_joined_in_relief_is_one_boolean() {
    let text = |op: &str, distance: f64| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[105,26]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":40}));
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane":{"face":[50,13,40]}}));
        run(&mut s, "sketch.text", json!({"text":"textvraiment tres long","at":[3,9],"height":6.5}));
        run(&mut s, "sketch.finish", json!({}));
        let id = run(&mut s, "solid.extrude", json!({"distance":distance,"operation":op}))["feature"].as_u64().unwrap();
        let r = s.model.result(id).unwrap();
        assert!(r.error.is_none(), "{op}: {r:?}");
        (before, volume(&mut s), s.model.state().bodies.len())
    };
    let (before, through, pieces) = text("cut", -40.0);
    let (_, one, _) = text("cut", -1.0);
    // Through: the letters' area all the way down, with the counters left as pieces.
    assert!(pieces > 1, "{pieces}");
    assert!(rel(before - through, 40.0 * (before - one)) < 2e-3, "{} vs {}", before - through, 40.0 * (before - one));
    // In relief 2 high: twice what a 1 mm cut takes.
    let (_, relief, pieces) = text("join", 2.0);
    assert_eq!(pieces, 1);
    assert!(rel(relief - before, 2.0 * (before - one)) < 2e-3, "{} vs {}", relief - before, 2.0 * (before - one));
}

/// The same line of text cut again, deeper: the new walls lie on the letters' walls. The 2D route
/// takes it as one exact boolean: a point a hair from a segment's end is that end, a sliver of a
/// letter's curve shorter than the tolerance is dropped, and a piece of a letter so short that the
/// engraved walls read it as an arc while the tool has the curve itself is one edge. Before, the
/// sewing found a degenerate edge, then the faces did not close, and the cut went to the B-rep
/// boolean's retries (90 s).
#[test]
fn a_line_of_text_cut_again_deeper_is_one_exact_boolean() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[105,26]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":40}));
    let cut = |s: &mut Session, depth: f64| {
        let before = volume(s);
        run(s, "sketch.create", json!({"plane":"XY","offset":40}));
        run(s, "sketch.text", json!({"text":"textvraiment tres long","at":[3,9],"height":6.5}));
        run(s, "sketch.finish", json!({}));
        let id = run(s, "solid.extrude", json!({"distance":-depth,"operation":"cut"}))["feature"].as_u64().unwrap();
        let r = s.model.result(id).unwrap();
        assert!(r.error.is_none(), "{depth}: {r:?}");
        before - volume(s)
    };
    let first = cut(&mut s, 1.0);
    // Cut again 2 mm deep: one more millimetre of the letters.
    let again = cut(&mut s, 2.0);
    assert!(rel(again, first) < 1e-3, "{first} {again}");
}

/// Text cut through a large plate (2 m) is decided in 2D in one exact boolean, as it is in a
/// small one. The 2D route's tolerances grow with the part: a font's curve that is merely near a
/// circle was read as an arc ending a micron off the next curve, so the letter's outline did not
/// close, and where the curves of a 3 come close the arrangement left a sliver that closed up to
/// nothing. The cut went to the B-rep boolean instead, which took tens of seconds and moved the
/// tool to find a result at all.
#[test]
fn text_cut_through_a_large_plate_is_one_exact_boolean() {
    let taken = |w: f64, h: f64, at: [f64; 2]| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":w,"width":h,"height":1.5,"corner":[0,0,0]}));
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":1.5}));
        run(&mut s, "sketch.text", json!({"text":"PART-23","at":at,"height":7}));
        run(&mut s, "sketch.finish", json!({}));
        let id = run(&mut s, "solid.extrude", json!({"distance":-2,"operation":"cut"}))["feature"].as_u64().unwrap();
        let r = s.model.result(id).unwrap();
        assert!(r.error.is_none(), "{w} x {h}: {r:?}");
        before - volume(&mut s)
    };
    let (small, large) = (taken(200.0, 120.0, [60.0, 40.0]), taken(2000.0, 1200.0, [860.0, 125.0]));
    // The letters right through the plate, their counters left as pieces of their own: the same
    // material in either plate (measured on meshes, which are coarser on the larger one).
    assert!(small > 10.0 && rel(large, small) < 5e-2, "{small} {large}");
}

/// A loft between two sections in one plane is refused (it used to build a flat body of zero
/// volume and report success).
#[test]
fn loft_through_coplanar_sections_is_refused() {
    let mut s = Session::default();
    for name in ["A", "B"] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let e = s.execute("solid.loft", &json!({"sections": [{"sketch": "A"}, {"sketch": "B"}]})).unwrap_err().to_string();
    assert!(e.contains("same plane"), "{e}");
    assert!(s.model.state().bodies.is_empty());
}

#[test]
fn duplicate_and_excess_profile_picks_are_refused_quickly() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bottom"}));
    run(&mut s, "sketch.circle.center", json!({"center": [2.5, 2.5], "radius": 2.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "name": "Top"}));
    run(&mut s, "sketch.circle.center", json!({"center": [2.5, 2.5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    let started = std::time::Instant::now();
    let many = vec![0; 10_000];
    let e = s.execute("solid.extrude", &json!({"sketch": "Bottom", "distance": 5, "profiles": many})).unwrap_err().to_string();
    assert!(e.contains("profile 0 is listed twice"), "{e}");
    let loft = json!({"sections": [{"sketch": "Bottom", "profiles": many}, {"sketch": "Top"}]});
    let e = s.execute("solid.loft", &loft).unwrap_err().to_string();
    assert!(e.contains("profile 0 is listed twice"), "{e}");
    // More profiles than the sketch has, or one it doesn't have.
    let e = s.execute("solid.extrude", &json!({"sketch": "Bottom", "distance": 5, "profiles": [0, 1]})).unwrap_err().to_string();
    assert!(e.contains("2 profiles are listed, but Bottom has 1"), "{e}");
    let e = s.execute("solid.extrude", &json!({"sketch": "Bottom", "distance": 5, "profiles": [3]})).unwrap_err().to_string();
    assert!(e.contains("there is no profile 3 in Bottom"), "{e}");
    let points = json!([{"point": [1, 1]}, {"point": [2, 2]}]);
    let e = s.execute("solid.extrude", &json!({"sketch": "Bottom", "distance": 5, "profiles": points})).unwrap_err().to_string();
    assert!(e.contains("2 profile points are given, but Bottom has 1"), "{e}");
    assert!(started.elapsed().as_secs_f64() < 5.0, "refusing took {:?}", started.elapsed());
    assert!(s.world_state().unwrap().bodies.is_empty(), "nothing was built");
    // One pick of the profile still builds.
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Bottom", "profiles": [0]}, {"sketch": "Top"}]}));
}

#[test]
fn coil_from_a_sketch_profile_sweeps_its_plane() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
    // A 1 x 1 mm square, 10..11 mm from the Z axis, on a plane through the axis.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": 8}));
    // Pappus for a screw sweep: V = 2 pi n A r_centroid.
    assert!(rel(volume(&mut s), 2.0 * PI * 3.0 * 1.0 * 10.5) < 1e-3, "{}", volume(&mut s));
    let m = measure(&mut s);
    let b = &m["bodies"][0]["bbox"];
    assert!((b["min"][2].as_f64().unwrap_or(f64::NAN) + 0.5).abs() < 1e-6, "{m}");
    assert!((b["max"][2].as_f64().unwrap_or(f64::NAN) - 24.5).abs() < 1e-6, "{m}");
}

/// Refs #4393: a modelled shaft thread must leave the head and its round exact.
#[test]
fn modelled_shaft_thread_keeps_the_filleted_head_curved() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter":10,"height":20}));
    run(&mut s, "solid.cylinder", json!({"diameter":24,"height":6,"base":[0,0,20],"operation":"join"}));
    run(&mut s, "solid.fillet", json!({"edges":[[12,0,26]],"radius":2}));
    run(&mut s, "solid.thread", json!({"face":[5,0,2],"designation":"M10","length":12,"modeled":true}));
    let m = measure(&mut s);
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    assert_eq!(b["closed"], true, "{b}");
    // Three cylindrical faces: the head wall, the untouched shaft above the
    // thread, and the thread's cylindrical crests. The R2 head round is one torus.
    assert_eq!(b["face_types"]["cylinder"], 3, "{b}");
    // inspect.measure groups toroidal faces under "other"; model.faces exposes
    // their exact surface type (as in the existing round tests).
    let faces = run(&mut s, "model.faces", json!({"body":"Body1"}));
    let mut face_types = std::collections::BTreeMap::new();
    for face in faces["faces"].as_array().unwrap() {
        *face_types.entry(face["surface_type"].as_str().unwrap()).or_insert(0) += 1;
    }
    assert_eq!(face_types.get("torus"), Some(&1), "{faces}");
    // Ten merged faces (also measured with the released CLI): those four,
    // four planes (head top, underside, shaft end, and thread end), and the
    // two helical groove flanks. Splitting any of them must fail this check.
    assert_eq!(b["faces"], 10, "{b}");
    use std::f64::consts::PI;
    // Pappus: the removed corner has area (1 - pi/4) r² and its centroid
    // revolves at radius 12 - r(10 - 3pi)/(3(4 - pi)), with r = 2 mm.
    let r = 2.0;
    let round_ring = (1.0 - PI / 4.0) * r * r * 2.0 * PI * (12.0 - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    let unthreaded = PI * (5.0 * 5.0 * 20.0 + 12.0 * 12.0 * 6.0) - round_ring;
    // ISO metric M10 coarse pitch is 1.5 mm; its external minor diameter
    // is d - 1.226869 P, using metric::K_MINOR_EXTERNAL's profile value.
    let minor_radius = (10.0 - 1.226869 * 1.5) / 2.0;
    let thread_band = PI * (5.0 * 5.0 - minor_radius * minor_radius) * 12.0;
    let v = b["volume_mm3"].as_f64().unwrap();
    assert!(v >= unthreaded - thread_band, "thread removed more than its radial band: {b}");
    assert!(v < unthreaded, "thread must remove material from the rounded part: {b}");
}

#[test]
fn coil_from_a_sketch_cuts_a_thread_groove() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Shaft"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Groove"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [18, 1], "p1": [19, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.coil", json!({"sketch": "Groove", "revolutions": 3, "pitch": 8, "operation": "cut", "targets": ["Shaft"]}));
    let removed = before - volume(&mut s);
    assert!(rel(removed, 2.0 * PI * 3.0 * 1.0 * 18.5) < 1e-3, "{removed}");
    assert_eq!(measure(&mut s)["body_count"], 1);
}

/// The flat faces of a d 20, pitch 7 coil of 3.25 turns about Z: each face's normal and the
/// helix's unit tangent at the end it caps (#20737).
// Refs #1411: replay the reported command through the engine, with a target
// large enough to contain the whole coil (the original target was not shared).
#[test]
fn reported_coil_intersect_completes_with_a_target_and_refuses_without_one() {
    let params = json!({"diameter":"40 mm", "operation":"intersect", "pitch":"8 mm",
        "revolutions":"4", "section_size":"3 mm"});
    let mut empty = Session::default();
    let error = empty.execute("solid.coil", &params).unwrap_err().to_string();
    assert!(error.contains("there is no body to cut or intersect"), "{error}");
    assert!(empty.model.state().bodies.is_empty());

    // Intersecting and cutting the same coil from the same cylinder split it: the two
    // volumes are both positive and add up to the cylinder's, pi * 25^2 * 40 mm³.
    let mut parts = Vec::new();
    for operation in ["intersect", "cut"] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":25, "height":40}));
        let mut coil = params.clone();
        coil["operation"] = json!(operation);
        run(&mut s, "solid.coil", coil);
        let result = measure(&mut s);
        assert_eq!(result["body_count"], 1, "{operation}: {result}");
        let v = result["total"]["volume_mm3"].as_f64().unwrap();
        assert!(v > 0.0, "{operation}: {result}");
        parts.push(v);
    }
    let cylinder = std::f64::consts::PI * 25.0 * 25.0 * 40.0;
    let sum: f64 = parts.iter().sum();
    assert!((sum - cylinder).abs() < 1e-6 * cylinder, "{parts:?} add up to {sum}, expected {cylinder}");
}

fn coil_ends(end_cut: Option<&str>, clockwise: bool) -> (Session, Vec<(cad_values::Vec3, cad_values::Vec3)>) {
    use cad_values::Vec3;
    use std::f64::consts::TAU;
    let mut s = Session::default();
    let mut p = json!({"diameter": 20, "revolutions": 3.25, "pitch": 7, "section_size": 2, "clockwise": clockwise});
    if let Some(cut) = end_cut {
        p["end_cut"] = json!(cut);
    }
    run(&mut s, "solid.coil", p);
    let turn = if clockwise { -1.0 } else { 1.0 };
    let at = |a: f64| Vec3::new(10.0 * a.det_cos(), turn * 10.0 * a.det_sin(), 7.0 * a / TAU);
    let tangent = |a: f64| Vec3::new(-10.0 * a.det_sin(), turn * 10.0 * a.det_cos(), 7.0 / TAU).normalized().unwrap_or(Vec3::ZERO);
    let faces = s.model.state().bodies[0].body.faces(1e-4).unwrap();
    let ends: Vec<_> = faces
        .iter()
        .filter_map(|f| f.plane_normal.map(|n| (f.centroid, n)))
        .map(|(c, n)| {
            let a = [0.0, 3.25 * TAU].into_iter().min_by(|a, b| (at(*a) - c).len().total_cmp(&(at(*b) - c).len())).unwrap_or(0.0);
            assert!((at(a) - c).len() < 1e-2, "an end face off the helix's end: {c:?}");
            (n, tangent(a))
        })
        .collect();
    assert_eq!(ends.len(), 2, "{faces:?}");
    (s, ends)
}

#[test]
fn a_coil_cut_square_ends_its_wire_square_to_the_helix() {
    use std::f64::consts::{PI, TAU};
    for clockwise in [false, true] {
        let (mut s, ends) = coil_ends(Some("square"), clockwise);
        for (n, t) in ends {
            assert!(n.dot(t).abs() > 1.0 - 1e-6, "clockwise {clockwise}: normal {n:?}, tangent {t:?}");
        }
        // A wire of round section 2 as long as the helix.
        let length = 3.25 * (TAU * 10.0).det_hypot(7.0);
        assert!(rel(volume(&mut s), PI * length) < 1e-3, "{}", volume(&mut s));
    }
}

#[test]
fn a_coil_keeps_its_ends_through_the_axis_by_default() {
    use cad_values::Vec3;
    for end_cut in [None, Some("axial")] {
        let (s, ends) = coil_ends(end_cut, false);
        let faces = s.model.state().bodies[0].body.faces(1e-4).unwrap();
        for ((n, _), f) in ends.iter().zip(faces.iter().filter(|f| f.plane_normal.is_some())) {
            let radial = Vec3::new(f.centroid.x, f.centroid.y, 0.0).normalized().unwrap_or(Vec3::ZERO);
            assert!(n.dot(Vec3::Z).abs() < 1e-9 && n.dot(radial).abs() < 1e-6, "{end_cut:?}: normal {n:?} at {:?}", f.centroid);
        }
    }
}

#[test]
fn a_square_ended_coil_refuses_turns_that_overlap() {
    // Square to the wire, a side-2 square section spans more than 2 mm along the axis.
    let coil = |pitch: f64| json!({"diameter": 20, "revolutions": 3, "pitch": pitch, "section": "square", "section_size": 2, "end_cut": "square"});
    let mut s = Session::default();
    let e = s.execute("solid.coil", &coil(2.0005)).unwrap_err().to_string();
    assert!(e.contains("runs into itself"), "{e}");
    run(&mut s, "solid.coil", coil(2.002));
}

fn clockwise_coil_bbox(clockwise: bool, reversed: bool) -> Value {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 0.25, "pitch": 8, "clockwise": clockwise, "reversed": reversed}));
    measure(&mut s)["bodies"][0]["bbox"].clone()
}

#[test]
fn a_sketch_coil_clockwise_is_the_mirror_image() {
    let right = clockwise_coil_bbox(false, false);
    let left = clockwise_coil_bbox(true, false);
    let at = |v: &Value, k: &str, i: usize| v[k][i].as_f64().unwrap_or(f64::NAN);
    assert!((at(&right, "min", 0) + at(&left, "max", 0)).abs() < 1e-6, "{right} {left}");
    assert!((at(&right, "max", 0) + at(&left, "min", 0)).abs() < 1e-6, "{right} {left}");
    for i in 1..3 {
        assert!((at(&right, "min", i) - at(&left, "min", i)).abs() < 1e-6, "{right} {left}");
        assert!((at(&right, "max", i) - at(&left, "max", i)).abs() < 1e-6, "{right} {left}");
    }
}

/// Reversed keeps the coil's hand: the reversed quarter turn from a profile on +Y is the forward
/// one turned half a turn about Y (x and z negated, y kept), a rotation and not a mirror. A
/// mirror in XY (z negated alone) would change the hand.
#[test]
fn coil_reverse_keeps_the_hand_and_grows_the_other_way() {
    let at = |v: &Value, k: &str, i: usize| v[k][i].as_f64().unwrap_or(f64::NAN);
    for clockwise in [false, true] {
        let forward = clockwise_coil_bbox(clockwise, false);
        let backward = clockwise_coil_bbox(clockwise, true);
        for i in [0, 2] {
            assert!((at(&forward, "min", i) + at(&backward, "max", i)).abs() < 1e-5, "axis {i}: {forward} {backward}");
            assert!((at(&forward, "max", i) + at(&backward, "min", i)).abs() < 1e-5, "axis {i}: {forward} {backward}");
        }
        for key in ["min", "max"] {
            assert!((at(&forward, key, 1) - at(&backward, key, 1)).abs() < 1e-5, "{forward} {backward}");
        }
        assert!(at(&forward, "max", 0) - at(&forward, "min", 0) > 1.0, "the quarter turn spans x, so x tells the hand: {forward}");
    }
}

#[test]
fn coil_reverse_changes_propagation_independently_of_clockwise() {
    for sketch in [false, true] {
        for clockwise in [false, true] {
            for reversed in [false, true] {
                let mut s = Session::default();
                let mut params = json!({"axis":"Z","revolutions":1,"pitch":8,"clockwise":clockwise,"reversed":reversed});
                if sketch {
                    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"Section"}));
                    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,-0.5],"p1":[11,0.5]}));
                    run(&mut s, "sketch.finish", json!({}));
                    params["sketch"] = json!("Section");
                } else {
                    params["diameter"] = json!(20);
                    params["section_size"] = json!(1);
                }
                run(&mut s, "solid.coil", params);
                let bbox = measure(&mut s)["bodies"][0]["bbox"].clone();
                let expected = if reversed { [-8.5, 0.5] } else { [-0.5, 8.5] };
                for (key, want) in ["min", "max"].into_iter().zip(expected) {
                    assert!(
                        (bbox[key][2].as_f64().unwrap() - want).abs() < 1e-5,
                        "sketch={sketch}, clockwise={clockwise}, reversed={reversed}: {bbox}"
                    );
                }
            }
        }
    }
}

#[test]
fn coil_accepts_the_same_axis_reference_forms_as_revolve() {
    for (axis, kind) in [
        (json!({"type":"world","axis":"Z"}), "world"),
        (json!({"origin":[30,0,0],"dir":[0,0,1]}), "line"),
        (json!({"sketch":"Centerline","curve":"l1"}), "sketch_line"),
        (json!({"face":[34,0,3]}), "model"),
        (json!({"edge":[34,0,0]}), "model"),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":6,"base":[30,0,0],"body_name":"Stock"}));
        run(&mut s, "sketch.create", json!({"plane":"XZ","name":"Centerline"}));
        run(&mut s, "sketch.line", json!({"points":[[30,0],[30,10]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.coil", json!({"axis":axis,"diameter":20,"section_size":1,"revolutions":1,"pitch":8,"name":"Spring"}));
        let saved = serde_json::to_value(&s.doc.find_feature("Spring").unwrap().kind).unwrap();
        assert_eq!(saved["axis_ref"]["type"], kind);
    }
}

/// Two moved components: A's box is placed where B's box is drawn, so B's unplaced edge passes
/// through the world point picked on A's placed edge. The Coil names its pick in the world, where
/// it finds it, so it winds about A's edge, not B's placed edge far away.
#[test]
fn a_coil_edge_pick_is_named_where_the_moved_edge_is() {
    let mut s = Session::default();
    for (name, base, shift) in [("A", 0, 50), ("B", 50, 100)] {
        let c = run(&mut s, "component.create", json!({"name":name,"grounded":false}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":name}));
        if base != 0 {
            run(&mut s, "solid.move", json!({"bodies":[name],"translate":[base,0,0]}));
        }
        run(&mut s, "component.activate", json!({"component":"root"}));
        let occurrence = s.doc.occurrence_of(c).unwrap().id;
        run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[shift,0,0]}));
    }
    let bbox = |s: &mut Session, name: &str| {
        let m = measure(s);
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}")).clone();
        let read = |key: &str, i: usize| body["bbox"][key][i].as_f64().unwrap();
        ([read("min", 0), read("min", 1)], [read("max", 0), read("max", 1)])
    };
    let (a_min, _) = bbox(&mut s, "A");
    let (b_min, _) = bbox(&mut s, "B");
    // B's unplaced box is where A's placed box is: the pick is on both, B's placed box is 100 away.
    assert!((b_min[0] - a_min[0] - 100.0).abs() < 1e-6, "{a_min:?} {b_min:?}");
    run(
        &mut s,
        "solid.coil",
        json!({"axis":{"edge":[a_min[0], a_min[1], 1]},"diameter":6,"section_size":0.5,"revolutions":1,"pitch":4,"body_name":"Winding"}),
    );
    let (min, max) = bbox(&mut s, "Winding");
    let centre = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
    assert!((centre[0] - a_min[0]).abs() < 0.5 && (centre[1] - a_min[1]).abs() < 0.5, "the Coil winds about A's edge: {centre:?}, {a_min:?}");

    // A second placement of A has the same edge names: the pick on it finds that placement's edge.
    let a = s.doc.find_component("A").unwrap();
    let copy = run(&mut s, "occurrence.copy", json!({"component":a,"translate":[30,0,0]}))["occurrence"].as_u64().unwrap();
    let second = [a_min[0] + 30.0, a_min[1]];
    run(
        &mut s,
        "solid.coil",
        json!({"axis":{"edge":[second[0], second[1], 1]},"diameter":6,"section_size":0.5,"revolutions":1,"pitch":4,"body_name":"Second"}),
    );
    let (min, max) = bbox(&mut s, "Second");
    let centre = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
    assert!((centre[0] - second[0]).abs() < 0.5 && (centre[1] - second[1]).abs() < 0.5, "the Coil winds about A's second placement: {centre:?}");

    // Moved off the picked point, the second placement keeps its Coil: the pick names its placement.
    run(&mut s, "occurrence.move", json!({"occurrence":copy,"translate":[12,0,0]}));
    let (min, max) = bbox(&mut s, "Second");
    let centre = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
    assert!((centre[0] - second[0] - 12.0).abs() < 0.5 && (centre[1] - second[1]).abs() < 0.5, "the Coil follows the moved placement: {centre:?}");
}

#[test]
fn a_coil_follows_its_named_axis_after_redefinition_and_save() {
    use solidcraft_doc::FeatureKind;
    let mut s = Session::default();
    let axis = |x| json!({"a":{"point":[x,0,0]},"b":{"point":[x,0,10]},"name":"Spin"});
    run(&mut s, "construct.axis.two_points", axis(30));
    run(&mut s, "solid.coil", json!({"axis":"Spin","diameter":20,"section_size":1,"revolutions":1,"pitch":8,"reversed":true,"name":"Spring"}));
    let bounds = |s: &mut Session| measure(s)["bodies"][0]["bbox"].clone();
    let before = bounds(&mut s);
    run(&mut s, "timeline.redefine", json!({"feature":"Spin","command":"construct.axis.two_points","params":axis(40)}));
    let after = bounds(&mut s);
    for key in ["min", "max"] {
        assert!((after[key][0].as_f64().unwrap() - before[key][0].as_f64().unwrap() - 10.0).abs() < 1e-5);
    }
    run(&mut s, "timeline.rename", json!({"feature":"Spin","name":"RenamedSpin"}));
    let value = serde_json::to_value(&s.doc).unwrap();
    let loaded: solidcraft_doc::Document = serde_json::from_value(value).unwrap();
    match &loaded.find_feature("Spring").unwrap().kind {
        FeatureKind::Coil { axis_ref, reversed, .. } => {
            assert!(
                matches!(axis_ref, Some(solidcraft_doc::AxisRef::Construction { feature }) if *feature == loaded.find_feature("RenamedSpin").unwrap().id)
            );
            assert!(*reversed);
        }
        other => panic!("expected coil: {other:?}"),
    }
    assert!(s.execute("solid.coil", &json!({"axis":"Missing","diameter":20,"section_size":1,"revolutions":1,"pitch":8})).is_err());
}

#[test]
fn a_sketch_coil_refuses_profiles_it_cannot_sweep() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Holed"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -2], "p1": [14, 2]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [11, -1], "p1": [13, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.coil", &json!({"sketch": "Holed", "revolutions": 3, "pitch": 8})).unwrap_err().to_string();
    assert!(e.contains("without holes"), "{e}");

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Two"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [12, -0.5], "p1": [13, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.coil", &json!({"sketch": "Two", "revolutions": 3, "pitch": 8})).unwrap_err().to_string();
    assert!(e.contains("one closed profile"), "{e}");

    // A rectangle 1 wide (area 1) at radius 10 to 11, three turns. At pitch 0.5 every half-plane holds
    // the union of three copies 0.5 apart, 2 long; at pitch 1 they meet flank to flank, 3 long. Pappus
    // at the centroid's radius 10.5: volume = 2π · 10.5 · length.
    for (pitch, length) in [(0.5, 2.0), (1.0, 3.0)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": pitch}));
        let want = std::f64::consts::TAU * 10.5 * length;
        assert!(rel(volume(&mut s), want) < 1e-9, "pitch {pitch}: {}", volume(&mut s));
    }
}

#[test]
fn a_sketch_coil_refuses_contradictory_parameters() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    for (k, v) in [
        ("diameter", json!(40)),
        ("section_size", json!(2)),
        ("section", json!("square")),
        ("section_position", json!("outside")),
        ("start_angle", json!(0)),
        ("end_cut", json!("square")),
    ] {
        let mut p = json!({"sketch": "Section", "revolutions": 3, "pitch": 8});
        p[k] = v;
        let e = s.execute("solid.coil", &p).unwrap_err().to_string();
        assert!(e.contains("does not apply with `sketch`"), "{k}: {e}");
    }
    let e = s
        .execute("solid.coil", &json!({"profiles": "all", "diameter": 40, "revolutions": 3, "pitch": 8, "section_size": 2}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("`profiles` needs `sketch`"), "{e}");
    let e = s.execute("solid.coil", &json!({"sketch": "Nope", "revolutions": 3, "pitch": 8})).unwrap_err().to_string();
    assert!(e.contains("no sketch `Nope`"), "{e}");
}

/// A circle on XY, across the default Z axis (XY's normal is Z). The screw motion carries the
/// disk up the axis as it turns, so each slice square to the axis is the disk turned: a twisted
/// extrusion, which 0.50 built. By Cavalieri its volume is the disk's area times the height:
/// π·2²·(pitch·revolutions) = 4π·24 = 96π.
#[test]
fn coil_profile_plane_across_the_axis_is_a_twisted_extrusion() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "diameter": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Flat section", "pitch": 8, "revolutions": 3, "body_name": "FlatCoil"}));
    let m = measure(&mut s);
    assert_eq!(m["bodies"][0]["closed"], json!(true), "{m}");
    let vol = volume(&mut s);
    assert!(rel(vol, PI * 4.0 * 24.0) < 1e-3, "{vol}");
}

/// The same circle on XZ, which contains the Z axis. Centroid 20 mm from the axis,
/// area π·2² = 4π, n = 3: V = 2·π·n·A·r = 2·π·3·4π·20 = 480 π².
#[test]
fn coil_profile_plane_on_xz_keeps_the_closed_form_volume() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "diameter": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": 8}));
    assert!(rel(volume(&mut s), 2.0 * PI * 3.0 * (PI * 4.0) * 20.0) < 1e-3, "{}", volume(&mut s));
}

/// XZ offset 5 mm is parallel to Z (normal +Y) but 5 mm off the axis, as 0.50 built it. Per
/// radian a point moves k × r + (pitch / 2π) k; across the plane (along +Y) that is x, the
/// distance along the plane from the line nearest the axis. The swept volume is then
/// 2π·n·A·x̄ = 2π·3·4π·20 = 480π², the same as the circle on XZ itself.
#[test]
fn coil_profile_plane_parallel_to_the_axis_off_it_builds() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 5, "name": "Section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "diameter": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": 8}));
    let vol = volume(&mut s);
    assert!(rel(vol, 2.0 * PI * 3.0 * (PI * 4.0) * 20.0) < 1e-3, "{vol}");
    // A 1 mm radius circle 10 mm along XZ offset 3, 5 turns at pitch 4: 2π·5·π·10 = 100π²
    // (986.96 mm³), as 0.50 built it and as the same circle on XZ itself builds. This is #23300's
    // replay, refused by 0.51.1 ("the coil's profile must be on a plane through its axis").
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 3, "name": "Section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 5, "pitch": 4}));
    let vol = volume(&mut s);
    assert!(rel(vol, 100.0 * PI * PI) < 1e-3, "{vol}");
}

/// The same offset plane with the circle centred on the line nearest the axis: its speed across
/// the plane, x, runs from −2 to 2 over the profile, so the sweep would pass back over itself.
#[test]
fn coil_profile_that_would_sweep_over_itself_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": 5, "name": "Section"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 4}));
    run(&mut s, "sketch.finish", json!({}));
    let built = s.execute("solid.coil", &json!({"sketch": "Section", "revolutions": 3, "pitch": 8}));
    let err = built.as_ref().err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("would sweep over itself"), "{err}");
    assert!(s.model.state().bodies.is_empty(), "a refused coil left a body");
}

/// XY contains the X axis. A 1×1 mm square, sketch x −0.5..0.5 along the axis and sketch y 10..11
/// radial: r_centroid = 10.5, A = 1, n = 3, V = 2·π·n·A·r = 2·π·3·1·10.5.
#[test]
fn coil_profile_plane_on_xy_about_axis_x_is_a_coil() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-0.5, 10], "p1": [0.5, 11]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": 8, "axis": "X"}));
    assert!(rel(volume(&mut s), 2.0 * PI * 3.0 * 1.0 * 10.5) < 1e-3, "{}", volume(&mut s));
}

/// The thread-groove square, drawn on XY across the shaft axis. Its farthest corner is
/// √(19² + 2²) ≈ 19.1 mm from the axis, inside the 20 mm shaft, so the twisted extrusion lies
/// in the shaft and the cut removes its whole volume: area 1 mm² times height 8·3 = 24 mm³.
#[test]
fn coil_profile_plane_across_the_axis_cuts_a_twisted_groove() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Shaft"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Groove"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [18, 1], "p1": [19, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.coil", json!({"sketch": "Groove", "revolutions": 3, "pitch": 8, "operation": "cut", "targets": ["Shaft"]}));
    let after = volume(&mut s);
    assert!(((before - after) - 24.0).abs() < 1e-3 * 24.0, "removed {} of 24 (before {before}, after {after})", before - after);
}

/// A coil whose profile plane contained the axis, then redefined onto XY across it. The rebuild
/// keeps building, as a twisted extrusion of the 1×1 mm square: area 1 times height 8·3 = 24.
#[test]
fn coil_profile_plane_redefined_onto_xy_rebuilds_as_a_twisted_extrusion() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": 8}));
    // Same square as the valid YZ coil: V = 2 π n A r_centroid, A = 1, r = 10.5, n = 3.
    assert!(rel(volume(&mut s), 2.0 * PI * 3.0 * 1.0 * 10.5) < 1e-3, "the coil on YZ should build: {}", volume(&mut s));
    run(&mut s, "sketch.redefine", json!({"sketch": "Section", "plane": "XY"}));
    let feature_errs: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(feature_errs.is_empty(), "{feature_errs:?}");
    let vol = volume(&mut s);
    assert!(rel(vol, 24.0) < 1e-3, "{vol}");
}

/// Helical flutes cut from sectors sketched on a shaft's end face, a design that built in 0.50
/// and failed on open in 0.51.1. A Ø10 × 100 shaft; the end face split into eight 45° sectors;
/// four alternate sectors cut as coils of 2 turns at pitch 50, each the shaft's full height.
/// Each cut is a twisted extrusion of its sector, removing π·5²/8·100; four leave half the shaft,
/// in four flutes of π·5²/8·100 = 981.748 each, as 0.50 built them.
#[test]
fn coil_cuts_from_end_face_sectors_make_helical_flutes() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 100, "body_name": "Shaft"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sectors"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    for i in 0..8 {
        let a = PI / 4.0 * f64::from(i);
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [5.0 * a.det_cos(), 5.0 * a.det_sin()]]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    for i in [0, 2, 4, 6] {
        let a = PI / 4.0 * (f64::from(i) + 0.5);
        run(
            &mut s,
            "solid.coil",
            json!({"sketch": "Sectors", "profiles": [{"point": [3.0 * a.det_cos(), 3.0 * a.det_sin()]}], "turns": 2, "pitch": 50, "operation": "cut"}),
        );
    }
    let feature_errs: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(feature_errs.is_empty(), "{feature_errs:?}");
    let flute = PI * 25.0 / 8.0 * 100.0;
    assert!(rel(volume(&mut s), 4.0 * flute) < 1e-3, "{}", volume(&mut s));
    assert_eq!(s.model.state().bodies.len(), 4, "four flutes");
    // The break showed when such a design was opened: the saved design rebuilds the same.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let reopen_errs: Vec<String> = reopened.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(reopen_errs.is_empty(), "{reopen_errs:?}");
    assert!(rel(volume(&mut reopened), 4.0 * flute) < 1e-3, "{}", volume(&mut reopened));
    assert_eq!(reopened.model.state().bodies.len(), 4, "four flutes after reopening");
}

/// A quarter disk on the top of a Ø10 × 100 shaft, with the axis picked from its rim
/// (#23298). Across the axis this is a twisted extrusion, not an invalid axial section.
/// Four turns at pitch 8 directed into the shaft remove area π·25/4 times height 32 = 200π.
#[test]
fn coil_quarter_disk_on_the_top_end_with_a_picked_rim_cuts_and_reopens() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 100, "body_name": "Shaft"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 100, "name": "Quarter"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [5, 0], "end": [0, 5]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 5], [0, 0], [5, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.coil",
        json!({
            "sketch": "Quarter", "profiles": [0], "exact_regions": true,
            "axis": {"edge": [-5, 0, 100]}, "base": [0, 0, 100], "reversed": true,
            "pitch": "8 mm", "revolutions": "4", "operation": "cut", "targets": ["Shaft"]
        }),
    );
    // Rebuilding must execute the feature successfully; stale preview geometry is not success.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&mut s, &mut reopened] {
        let errors: Vec<String> = session.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(session.model.state().bodies.len(), 1);
        // Reference values, derived by hand: the shaft is a cylinder of radius 5 and height 100
        // (2500 pi mm3), and the cut removes 200 pi mm3.
        const SHAFT: f64 = 7853.981633974483;
        const REMOVED: f64 = 628.3185307179587;
        let removed = SHAFT - volume(session);
        assert!(rel(removed, REMOVED) < 1e-3, "removed {removed}, expected {REMOVED}");
    }
}

/// A shaft of radius `radius` (a parameter `r`) and height 40 standing on the origin, and the
/// volume a Coil cut takes out of it: 3 turns of pitch 8 with a section of `section_size` 2 on
/// the shaft's wall, from `start` (axis and base, with or without a diameter).
fn shaft_groove(radius: &str, start: Value, section: &str) -> (Session, f64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": radius}));
    run(&mut s, "solid.cylinder", json!({"radius": "r", "height": 40, "body_name": "Shaft"}));
    let before = volume(&mut s);
    let mut p =
        json!({"revolutions": 3, "pitch": 8, "section_size": 2, "section": section, "operation": "cut", "targets": ["Shaft"], "name": "Groove"});
    p.as_object_mut().unwrap().extend(start.as_object().unwrap().clone());
    run(&mut s, "solid.coil", p);
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let removed = before - volume(&mut s);
    (s, removed)
}

/// Coil from an end face: the shaft's flat top gives the base (its centre), the axis (its
/// outward normal, reversed to grow down into the shaft) and the diameter (its round edge). It
/// cuts exactly what the same coil typed out in full cuts, and follows the shaft's radius.
#[test]
fn a_coil_cut_from_a_shafts_top_face_grooves_its_wall() {
    let typed = |d: f64| json!({"base": [0, 0, 40], "axis": [0, 0, -1], "diameter": d});
    let from_face = json!({"axis": {"face": [5, 5, 40]}, "reversed": true});
    let (mut s, removed) = shaft_groove("20 mm", from_face, "circular");
    let (_, expected) = shaft_groove("20 mm", typed(40.0), "circular");
    assert!(removed > 0.0 && rel(removed, expected) < 1e-6, "{removed} vs {expected}");
    assert_eq!(measure(&mut s)["body_count"], 1);
    let saved = serde_json::to_value(&s.doc.find_feature("Groove").unwrap().kind).unwrap();
    assert_eq!(saved["axis_ref"]["type"], "model", "{saved}");
    assert!(saved.get("diameter").is_none(), "the diameter follows the face: {saved}");
    // A wider shaft: the coil follows its top face's circle out to the new wall.
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "25 mm"}));
    let (_, wider) = shaft_groove("25 mm", typed(50.0), "circular");
    let full = std::f64::consts::PI * 25.0 * 25.0 * 40.0;
    assert!(rel(full - volume(&mut s), wider) < 1e-6, "{} vs {wider}", full - volume(&mut s));
    // The saved design rebuilds the same.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(rel(full - volume(&mut reopened), wider) < 1e-6);
}

/// A triangle section from the same end face cuts a thread-like V groove: the same as the typed
/// coil, and less than the square groove it fits in.
#[test]
fn a_triangle_coil_from_an_end_face_cuts_a_thread_like_groove() {
    let from_face = json!({"axis": {"face": [5, 5, 40]}, "reversed": true});
    let (_, v) = shaft_groove("20 mm", from_face.clone(), "triangle");
    let (_, expected) = shaft_groove("20 mm", json!({"base": [0, 0, 40], "axis": [0, 0, -1], "diameter": 40}), "triangle");
    let (_, square) = shaft_groove("20 mm", from_face, "square");
    assert!(v > 0.0 && rel(v, expected) < 1e-6, "{v} vs {expected}");
    assert!(v < square, "{v} {square}");
}

/// The triangle's volume as a new body, worked out by Pappus: a screw motion sweeps the section
/// as a revolve does, `n` turns about the axis at the radius of its centroid. An equilateral
/// triangle of side `a` pointing at the axis, centred across its depth `h = a √3 / 2` on the
/// circle of radius `R`, has its centroid at `R + h / 6` and area `√3 / 4 a²`.
#[test]
fn a_triangle_coil_sweeps_its_area_about_the_axis() {
    use std::f64::consts::PI;
    let (a, big_r, n) = (2.0f64, 20.0, 3.0);
    let h = a * 3f64.sqrt() / 2.0;
    for (position, centre) in [("center", big_r), ("inside", big_r - h / 2.0), ("outside", big_r + h / 2.0)] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.coil",
            json!({"diameter": 2.0 * big_r, "revolutions": n, "pitch": 8, "section": "triangle", "section_size": a, "section_position": position}),
        );
        let expected = n * 2.0 * PI * (centre + h / 6.0) * 3f64.sqrt() / 4.0 * a * a;
        assert!(rel(volume(&mut s), expected) < 1e-3, "{position}: {} vs {expected}", volume(&mut s));
    }
}

/// A spring joined on a block's flat top: the face's centre is its base and its outward normal
/// its axis, so it stands up off the face; a face without a round edge needs the diameter typed.
#[test]
fn a_coil_joined_on_a_flat_face_stands_on_its_centre() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    let refused =
        s.execute("solid.coil", &json!({"axis": {"face": [5, 5, 10]}, "revolutions": 2, "pitch": 6, "section_size": 2, "operation": "join"}));
    assert!(refused.unwrap_err().to_string().contains("diameter"), "a square face has no diameter to give");
    run(
        &mut s,
        "solid.coil",
        json!({"axis": {"face": [5, 5, 10]}, "diameter": 16, "revolutions": 2, "pitch": 6, "section_size": 2, "operation": "join", "targets": ["Block"]}),
    );
    let m = measure(&mut s);
    assert_eq!(m["body_count"], 1, "{m}");
    let at = |k: &str, i: usize| m["bodies"][0]["bbox"][k][i].as_f64().unwrap_or(f64::NAN);
    // Up off the top by the two turns and the section's half above the centre line.
    assert!((at("max", 2) - (10.0 + 12.0 + 1.0)).abs() < 1e-3, "{m}");
    assert!((at("min", 2)).abs() < 1e-6 && (at("max", 0) - 40.0).abs() < 1e-6, "the block is unchanged below: {m}");
    // Its turns stand around the face's centre (20, 15): a point just past the wire's start, which
    // lies in the plane y = 15 through the axis (start angle 0, from the axis toward +x).
    assert!(in_body(&s, "Block", [20.0 + 8.0, 15.3, 10.5]), "the spring starts on the face's centre line");
}

#[test]
fn a_loaded_coil_cannot_be_both_primitive_and_from_a_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": 8}));
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let coil = v["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "coil").unwrap();
    coil["diameter"] = json!("40");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
    let err = reopened.model.results.iter().find_map(|r| r.error.clone()).unwrap_or_default();
    assert!(err.contains("cannot also set"), "{err}");
}

#[test]
fn a_loaded_sketch_coil_cannot_also_set_the_primitive_section() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Section", "revolutions": 3, "pitch": 8}));
    for (field, value) in [("section", json!("square")), ("position", json!(1)), ("start_angle", json!("45 deg")), ("end_cut", json!("square"))] {
        let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let coil = v["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "coil").unwrap();
        coil[field] = value;
        let reopened = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
        let err = reopened.model.results.iter().find_map(|r| r.error.clone()).unwrap_or_default();
        assert!(err.contains("cannot also set"), "{field}: {err}");
    }
}

#[test]
fn a_sketch_coil_never_panics_on_hostile_parameters() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    // A valid profile coil, so that each hostile value reaches the parameter it attacks.
    let with = |k: &str, v: Value| {
        let mut p = json!({"sketch": "Section", "revolutions": 3, "pitch": 8});
        p[k] = v;
        p
    };
    for hostile in [json!(true), json!(-1), json!(1e308), json!("nope"), json!([]), json!([0, 0, 0]), json!({"type": "indices"})] {
        for k in ["sketch", "profiles", "pitch", "revolutions"] {
            let result = s.execute("solid.coil", &with(k, hostile.clone()));
            assert!(!matches!(result, Err(crate::EngineError::Internal(..))), "{k} {hostile} panicked: {result:?}");
        }
    }
    // Profile selections reach the parser and the evaluator: no index, shape or point may panic.
    for profiles in [
        json!([]),
        json!([0]),
        json!([999]),
        json!([-1]),
        json!(1e308),
        json!("nope"),
        json!({"type": "indices"}),
        json!([{"point": [1]}]),
        json!([[]]),
        json!([{"curves": 7}]),
    ] {
        let result = s.execute("solid.coil", &with("profiles", profiles.clone()));
        assert!(!matches!(result, Err(crate::EngineError::Internal(..))), "profiles {profiles} panicked: {result:?}");
    }
}

fn placed_bounds(s: &Session, name: &str) -> solidcraft_geom::Aabb3 {
    s.world_state().unwrap().body(name).unwrap_or_else(|| panic!("no {name}")).mesh().bounds()
}

fn about(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// Frees every grounded placement (a design's first part starts grounded), so a move can take it.
fn unground_all(s: &mut Session) {
    let grounded: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).collect();
    for occurrence in grounded {
        run(s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    }
}

/// A part placed twice, the copy turned a quarter about X and set at x = 100: `Blade` at
/// x 0…20, y 0…8, z 0…30 and its copy at x 100…120, y −30…0, z 0…8.
fn twice_placed_blade(s: &mut Session) -> (String, String) {
    let made = run(s, "component.create", json!({"name": "Blade"}));
    run(s, "solid.box", json!({"length": 20, "width": 8, "height": 30, "body_name": "Blade"}));
    run(s, "component.activate", json!({"component": 0}));
    let copy = run(s, "occurrence.copy", json!({"occurrence": made["occurrence"]}));
    run(s, "occurrence.move", json!({"occurrence": copy["occurrence"], "axis": [1, 0, 0], "angle": "90 deg"}));
    run(s, "occurrence.move", json!({"occurrence": copy["occurrence"], "translate": [100, 0, 0], "space": "world"}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    unground_all(s);
    (names[0].clone(), names[1].clone())
}

fn shifted(a: solidcraft_geom::Aabb3, b: solidcraft_geom::Aabb3, by: [f64; 3]) -> bool {
    [
        (a.min.x, b.min.x, by[0]),
        (a.max.x, b.max.x, by[0]),
        (a.min.y, b.min.y, by[1]),
        (a.max.y, b.max.y, by[1]),
        (a.min.z, b.min.z, by[2]),
        (a.max.z, b.max.z, by[2]),
    ]
    .iter()
    .all(|(was, now, d)| about(was + d, *now))
}

/// #4768: every placement of a part placed twice, moved together, goes exactly the way asked,
/// however each placement is turned: the shared part was moved once per placement listed, each
/// turning the move its own way, so the turned copy went down Z instead of along Y. One undo
/// step puts both back.
#[test]
fn placements_of_one_part_moved_together_each_go_the_way_asked() {
    let mut s = Session::default();
    let (a, b) = twice_placed_blade(&mut s);
    let (a0, b0) = (placed_bounds(&s, &a), placed_bounds(&s, &b));
    let undo = s.undo.len();
    let r = run(&mut s, "solid.move", json!({"bodies": [a.clone(), b.clone()], "translate": ["240 mm", "-100 mm", "0 mm"]}));
    assert_eq!(r["placements"].as_array().map(Vec::len), Some(2), "{r}");
    assert!(shifted(a0, placed_bounds(&s, &a), [240.0, -100.0, 0.0]), "{a}: {:?}", placed_bounds(&s, &a));
    assert!(shifted(b0, placed_bounds(&s, &b), [240.0, -100.0, 0.0]), "{b}: {:?}", placed_bounds(&s, &b));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    run(&mut s, "edit.undo", json!({}));
    assert!(shifted(a0, placed_bounds(&s, &a), [0.0; 3]) && shifted(b0, placed_bounds(&s, &b), [0.0; 3]), "undone");
    // A quarter turn about Z moves each placement about the world origin, as Move turns a body.
    run(&mut s, "solid.move", json!({"bodies": [a.clone(), b.clone()], "axis": [0, 0, 1], "angle": 90}));
    let turned = placed_bounds(&s, &a);
    assert!(about(turned.min.x, -8.0) && about(turned.max.x, 0.0) && about(turned.min.y, 0.0) && about(turned.max.y, 20.0), "{turned:?}");
    let turned = placed_bounds(&s, &b);
    assert!(about(turned.min.x, 0.0) && about(turned.max.x, 30.0) && about(turned.min.y, 100.0) && about(turned.max.y, 120.0), "{turned:?}");
}

/// A Move of placements only has no body Move to carry or leave constructions with, so it says
/// so rather than dropping `carry` without a word (#20139 review).
#[test]
fn placements_moved_alone_refuse_carry() {
    let mut s = Session::default();
    let (a, b) = twice_placed_blade(&mut s);
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "Pole"}));
    let document = s.doc.to_json();
    let error = s.execute("solid.move", &json!({"bodies": [a, b], "translate": [10, 0, 0], "carry": ["Pole"]})).unwrap_err();
    assert!(error.to_string().contains("`carry` needs a body to move"), "{error}");
    assert_eq!(s.doc.to_json(), document);
}

/// `id` with `p` is refused for listing `body` twice, and the design and its undo steps stay.
fn refused_for_listing_twice(s: &mut Session, id: &str, p: Value, body: &str) {
    let (before, undo) = (s.doc.to_json(), s.undo.len());
    let e = match s.execute(id, &p) {
        Ok(r) => panic!("{id} {p} was taken: {r}"),
        Err(e) => e.to_string(),
    };
    assert!(e.contains(&format!("body `{body}` was listed more than once")), "{id} {p}: {e}");
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, undo), "{id} {p}");
}

/// #41338: Move and Scale acted on a body once for each time it was listed: a 20 mm cube scaled by
/// 2 held 512,000 mm³ instead of 64,000, one moved by 100 went 200, and a copy was made twice in
/// the same place.
#[test]
fn move_and_scale_refuse_a_body_listed_twice() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "operation": "new", "body_name": "Post"}));
    for (id, p) in [
        ("solid.scale", json!({"bodies": ["Cube", "Cube"], "factor": 2})),
        ("solid.scale", json!({"bodies": ["Cube", "Post", "Cube"], "factor": 2})),
        ("solid.move", json!({"bodies": ["Cube", "Cube"], "translate": [0, 100, 0]})),
        ("solid.move", json!({"bodies": ["Post", "Cube", "Cube"], "axis": [0, 0, 1], "angle": 90})),
        ("solid.move", json!({"bodies": ["Cube", "Cube"], "translate": [0, 100, 0], "copy": true})),
    ] {
        refused_for_listing_twice(&mut s, id, p, "Cube");
    }
    run(&mut s, "solid.scale", json!({"bodies": ["Cube", "Post"], "factor": 2}));
    assert!((body_volume(&s, "Cube") - 64_000.0).abs() < 1e-6 && (body_volume(&s, "Post") - 1_000.0).abs() < 1e-6);
    run(&mut s, "solid.move", json!({"bodies": ["Cube", "Post"], "translate": [0, 100, 0]}));
    let cube = placed_bounds(&s, "Cube");
    assert!(about(cube.min.y, 100.0) && about(cube.max.y, 140.0), "{cube:?}");
}

/// The same for an edit that sets the list, by `timeline.edit` and by Edit Feature.
#[test]
fn an_edit_that_lists_a_body_twice_is_refused() {
    let sheet = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 100], "p1": [10, 110]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "Outline", "body_name": "Cube"}));
    };
    for (id, p) in [
        ("solid.move", json!({"bodies": ["Cube"], "translate": [0, 100, 0]})),
        ("solid.move", json!({"bodies": ["Cube"], "translate": [0, 100, 0], "copy": true})),
        ("solid.scale", json!({"bodies": ["Cube"], "factor": 2})),
        ("solid.align", json!({"bodies": ["Cube"], "from": [0, 0, 0], "to": [0, 0, 30]})),
        ("solid.pattern.rectangular", json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40})),
        ("solid.mirror", json!({"bodies": ["Cube"], "plane": "YZ"})),
        ("surface.thicken", json!({"bodies": ["Cube"], "thickness": 2})),
    ] {
        let mut s = Session::default();
        if id == "surface.thicken" {
            sheet(&mut s);
        } else {
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [10, 0, 0], "body_name": "Cube"}));
        }
        let feature = run(&mut s, id, p.clone())["feature"].clone();
        refused_for_listing_twice(&mut s, "timeline.edit", json!({"feature": feature, "set": {"bodies": ["Cube", "Cube"]}}), "Cube");
        // Its list given as it is, with nothing twice in it, is still taken.
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"bodies": ["Cube"]}}));
        if matches!(id, "solid.move" | "solid.scale") {
            let mut twice = p;
            twice["bodies"] = json!(["Cube", "Cube"]);
            refused_for_listing_twice(&mut s, "timeline.redefine", json!({"feature": feature, "command": id, "params": twice}), "Cube");
        }
    }
}

/// A part placed twice is one body with two names, and picking both is not listing it twice: a
/// move takes each placement along, a copy copies each, and Scale scales the shared body once.
#[test]
fn a_body_picked_at_two_placements_is_not_listed_twice() {
    let mut s = Session::default();
    let (a, b) = twice_placed_blade(&mut s);
    let (a0, b0) = (placed_bounds(&s, &a), placed_bounds(&s, &b));
    run(&mut s, "solid.move", json!({"bodies": [a.clone(), b.clone()], "translate": [240, -100, 0]}));
    assert!(shifted(a0, placed_bounds(&s, &a), [240.0, -100.0, 0.0]) && shifted(b0, placed_bounds(&s, &b), [240.0, -100.0, 0.0]));
    run(&mut s, "edit.undo", json!({}));

    // 20 × 8 × 30 is 4,800 mm³: by 2 it is 38,400, and by 2 for each placement it was 307,200.
    run(&mut s, "solid.scale", json!({"bodies": [a.clone(), b.clone()], "factor": 2, "origin": [0, 0, 0]}));
    assert!((body_volume(&s, "Blade") - 38_400.0).abs() < 1e-6, "{}", body_volume(&s, "Blade"));
    let scaled = placed_bounds(&s, &a);
    assert!(about(scaled.max.x, 40.0) && about(scaled.max.y, 16.0) && about(scaled.max.z, 60.0), "{scaled:?}");
    run(&mut s, "edit.undo", json!({}));
    // One placement's name, given without a list.
    run(&mut s, "solid.scale", json!({"bodies": b.clone(), "factor": 2, "origin": [0, 0, 0]}));
    assert!((body_volume(&s, "Blade") - 38_400.0).abs() < 1e-6, "{}", body_volume(&s, "Blade"));
    run(&mut s, "edit.undo", json!({}));

    let made = run(&mut s, "solid.move", json!({"bodies": [a.clone(), b.clone()], "translate": [0, 300, 0], "copy": true}));
    assert_eq!(made["created_bodies"].as_array().map(Vec::len), Some(2), "{made}");
    run(&mut s, "edit.undo", json!({}));

    // One of the two names given again is.
    for (id, p) in [
        ("solid.move", json!({"translate": [240, -100, 0]})),
        ("solid.move", json!({"translate": [0, 300, 0], "copy": true})),
        ("solid.scale", json!({"factor": 2})),
    ] {
        let mut p = p;
        p["bodies"] = json!([a.clone(), b.clone(), b.clone()]);
        let before = s.doc.to_json();
        let e = s.execute(id, &p).unwrap_err().to_string();
        assert!(e.contains("was listed more than once"), "{id} {p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{id} {p}");
    }
}

/// Two placements turned alike are copied by one Move, which holds the body's name twice, also when
/// they stand in one place, where nothing but their names tells them apart. The Move can be edited:
/// another value, or the list sent back as picked or as saved. A placement picked twice is refused.
#[test]
fn a_move_that_copies_two_placements_of_one_body_can_be_edited() {
    for apart in [100, 0] {
        let mut s = Session::default();
        let made = run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Cube"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.copy", json!({"occurrence": made["occurrence"], "translate": [apart, 0, 0]}));
        let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        for picked in &names {
            let p = json!({"bodies": [names[0].clone(), names[1].clone(), picked.clone()], "translate": [0, 50, 0], "copy": true});
            refused_for_listing_twice(&mut s, "solid.move", p, picked);
        }
        let copied = run(&mut s, "solid.move", json!({"bodies": names.clone(), "translate": [0, 50, 0], "copy": true}));
        assert_eq!(copied["created_bodies"].as_array().map(Vec::len), Some(2), "{apart}: {copied}");
        let kind = &s.doc.feature(copied["feature"].as_u64().unwrap()).unwrap().kind;
        let solidcraft_doc::FeatureKind::Move { bodies, .. } = kind else { panic!("{kind:?}") };
        assert_eq!(solidcraft_doc::plain::<String, _>(bodies), ["Cube", "Cube"]);

        let copies_at = |s: &Session, y: f64| {
            let all = s.world_state().unwrap().bodies.iter().map(|b| b.mesh().bounds()).filter(|b| about(b.min.y, y)).count();
            assert_eq!(all, 2, "{apart}: both copies at y {y}, and nothing else");
        };
        copies_at(&s, 50.0);
        run(&mut s, "timeline.edit", json!({"feature": copied["feature"], "set": {"translate": ["0 mm", "70 mm", "0 mm"]}}));
        copies_at(&s, 70.0);
        for (list, y) in [(json!(names.clone()), 90.0), (json!(["Cube", "Cube"]), 60.0)] {
            let params = json!({"bodies": list, "translate": [0, y, 0], "copy": true});
            run(&mut s, "timeline.redefine", json!({"feature": copied["feature"], "command": "solid.move", "params": params}));
            copies_at(&s, y);
        }
    }
}

/// A copy of a part with loose bodies beside it checks those bodies too.
#[test]
fn a_part_copied_with_a_body_listed_twice_is_refused() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "operation": "new", "body_name": "Post"}));
    let copy = |bodies: Value| json!({"occurrences": [[made["occurrence"].clone()]], "bodies": bodies, "translate": [0, 50, 0], "copy": true});
    refused_for_listing_twice(&mut s, "solid.move", copy(json!(["Post", "Post"])), "Post");
    let moved = run(&mut s, "solid.move", copy(json!(["Post"])));
    assert_eq!(moved["created_bodies"].as_array().map(Vec::len), Some(1), "{moved}");
}

/// `body-listed-twice-0.72.1.sc`, saved by 0.72.1: a 20 mm cube `Body1` with
/// `solid.scale {"bodies": ["Body1", "Body1"], "factor": 2}` and a 10 mm cube `Body2` at y 100
/// with `solid.move {"bodies": ["Body2", "Body2"], "translate": [0, 30, 0]}`. It keeps its shape,
/// rebuilt too, and its features can still be edited; only a list newly given is checked.
#[test]
fn a_design_saved_with_a_body_listed_twice_keeps_its_shape() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/body-listed-twice-0.72.1.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let side = |s: &Session| body_volume(s, "Body1").det_cbrt();
    let y = |s: &Session| placed_bounds(s, "Body2").min.y;
    let as_saved = |s: &Session, what: &str| {
        assert!((side(s) - 80.0).abs() < 1e-6 && about(y(s), 160.0), "{what}: {} mm, y {}", side(s), y(s));
    };
    as_saved(&s, "opened");
    s.settle_recheck(true);
    run(&mut s, "timeline.compute_all", json!({}));
    as_saved(&s, "rebuilt");

    run(&mut s, "timeline.edit", json!({"feature": "Scale1", "set": {"factor": "3"}}));
    assert!((side(&s) - 180.0).abs() < 1e-6, "{}", side(&s));
    run(&mut s, "timeline.edit", json!({"feature": "Move1", "set": {"translate": ["0 mm", "10 mm", "0 mm"]}}));
    assert!(about(y(&s), 120.0), "{}", y(&s));
    // Edit Feature sends every value back, the list too.
    let params = json!({"bodies": ["Body2", "Body2"], "translate": ["0 mm", "20 mm", "0 mm"]});
    run(&mut s, "timeline.redefine", json!({"feature": "Move1", "command": "solid.move", "params": params}));
    assert!(about(y(&s), 140.0), "{}", y(&s));

    run(&mut s, "timeline.edit", json!({"feature": "Move1", "set": {"bodies": ["Body2"]}}));
    assert!(about(y(&s), 120.0), "{}", y(&s));
    refused_for_listing_twice(&mut s, "timeline.edit", json!({"feature": "Move1", "set": {"bodies": ["Body2", "Body2"]}}), "Body2");
}

/// The same part inserted from a STEP assembly, where a rigid group holds the placements in the
/// imported component: the move goes to the placement of the whole import, once.
#[test]
fn an_imported_assembly_with_a_repeated_part_moves_as_one() {
    let dir = std::env::temp_dir().join(format!("solidcraft-4768-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rep.step").to_string_lossy().to_string();
    let mut src = Session::default();
    twice_placed_blade(&mut src);
    run(&mut src, "file.export", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    unground_all(&mut s);
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    let before: Vec<_> = names.iter().map(|n| placed_bounds(&s, n)).collect();
    let r = run(&mut s, "solid.move", json!({"bodies": names, "translate": [240, -100, 0]}));
    assert_eq!(r["placements"].as_array().map(Vec::len), Some(1), "the import's placement, once: {r}");
    for (n, b) in names.iter().zip(before) {
        assert!(shifted(b, placed_bounds(&s, n), [240.0, -100.0, 0.0]), "{n}: {:?}", placed_bounds(&s, n));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #13382: a design saved by a version whose STEP reader numbered the file's bodies otherwise
/// opens with each body where it was and with its own shape. Here the older reader left the
/// file's first body out, so every stored name and tree index after it is one lower. The names
/// went by index: each body took the next one's name, and that name put it in the next part's
/// component.
#[test]
fn an_import_saved_by_an_older_step_reader_opens_with_its_bodies_in_place() {
    use solidcraft_doc::FeatureKind;
    use solidcraft_doc::kernel::StepNode;
    let dir = std::env::temp_dir().join(format!("solidcraft-13382-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("parts.step").to_string_lossy().to_string();
    let mut src = Session::default();
    // Three parts of different sizes, each in its own component and placed apart.
    for (k, (name, size)) in [("Small", [10, 10, 10]), ("Long", [40, 6, 6]), ("Tall", [8, 8, 30])].into_iter().enumerate() {
        let made = run(&mut src, "component.create", json!({"name": name}));
        run(&mut src, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "body_name": name}));
        run(&mut src, "component.activate", json!({"component": 0}));
        // The first part is grounded where it is made.
        if k > 0 {
            run(&mut src, "occurrence.move", json!({"occurrence": made["occurrence"], "translate": [100 * k, 0, 0], "space": "world"}));
        }
    }
    run(&mut src, "file.export", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    let before: Vec<_> = names.iter().map(|n| placed_bounds(&s, n)).collect();

    // The design as the older reader saved it: no body 0, the others numbered from 0.
    let mut doc = (*s.doc).clone();
    let f = doc.features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
    let first = f.body_names.remove(0);
    fn renumber(nodes: &mut [StepNode]) {
        for n in nodes {
            n.bodies = n.bodies.iter().filter(|b| **b != 0).map(|b| b - 1).collect();
            renumber(&mut n.children);
        }
    }
    if let FeatureKind::Import { components, skip, .. } = &mut f.kind {
        renumber(components);
        assert!(skip.is_empty(), "no part is placed twice: {skip:?}");
    }

    let opened = Session::opened(doc, None);
    let now: Vec<String> = opened.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(now.len(), 3, "the body the older reader left out is built too: {now:?}");
    for (n, b) in names.iter().zip(&before) {
        if *n == first {
            continue;
        }
        let got = placed_bounds(&opened, n);
        assert!(shifted(*b, got, [0.0; 3]), "{n} opened at {got:?}, was at {b:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #16857: a solid of an inserted STEP file that this reader leaves out takes no other body's
/// name. The file holds three solids in one product; opened by a reader that can't read the
/// middle one, the bodies were paired with the stored names by their place among the bodies
/// read, so the last solid took the middle one's name, the Move after the import failed on the
/// last name, and saving kept only two names. Bodies are matched by the solid they were read
/// from: the last solid keeps its name and its move, and the middle solid's name keeps its
/// slot, so it comes back on that solid once the solid reads again. Checked for a design that
/// stored each body's STEP item and for one saved before items were stored (0.30.1), which is
/// matched by the solids' order in the file.
#[test]
fn a_solid_left_out_on_opening_keeps_its_name_and_gives_it_to_no_other_body() {
    use solidcraft_doc::FeatureKind;
    use solidcraft_doc::kernel::StepNode;
    let dir = std::env::temp_dir().join(format!("solidcraft-16857-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("abc.step").to_string_lossy().to_string();
    let mut src = Session::default();
    for (name, x, height) in [("Alpha", -5, 10), ("Bravo", 15, 20), ("Charlie", 35, 30)] {
        run(&mut src, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": [x, -5, 0], "body_name": name}));
    }
    run(&mut src, "file.export", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    // The same file with Bravo's solid unreadable: its shell is an entity the file doesn't have.
    let solid = text.find("MANIFOLD_SOLID_BREP('Bravo',#").expect("Bravo is a solid of its own in the file");
    let shell = solid + "MANIFOLD_SOLID_BREP('Bravo',".len();
    let end = shell + text[shell..].find(')').unwrap();
    let broken = format!("{}#999999{}", &text[..shell], &text[end..]);

    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Alpha", "Bravo", "Charlie"]);
    run(&mut s, "solid.move", json!({"bodies": ["Charlie"], "translate": [0, 0, 20]}));
    let charlie = placed_bounds(&s, "Charlie");
    assert!(about(charlie.min.x, 35.0) && about(charlie.min.z, 20.0) && about(charlie.max.z, 50.0), "{charlie:?}");
    let alpha = placed_bounds(&s, "Alpha");

    fn strip_items(nodes: &mut [StepNode]) {
        for n in nodes {
            n.items.clear();
            n.left_out.clear();
            strip_items(&mut n.children);
        }
    }
    for saved_before_items in [false, true] {
        let mut doc = (*s.doc).clone();
        let f = doc.features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
        if let FeatureKind::Import { step, components, .. } = &mut f.kind {
            assert!(components.iter().all(|n| n.items.len() == n.bodies.len()), "the insert stores each body's item: {components:?}");
            if saved_before_items {
                strip_items(components);
            }
            *step = broken.as_str().into();
        }
        let opened = Session::opened(doc, None);
        let what = if saved_before_items { "saved before items" } else { "with items" };
        let now: Vec<String> = opened.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(now, ["Alpha", "Charlie"], "{what}");
        let errors: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{what}: the Move finds Charlie: {errors:?}");
        assert!(shifted(alpha, placed_bounds(&opened, "Alpha"), [0.0; 3]), "{what}");
        let got = placed_bounds(&opened, "Charlie");
        assert!(shifted(charlie, got, [0.0; 3]), "{what}: Charlie opened at {got:?}, was at {charlie:?}");
        // Bravo's name stays in the feature, after the bodies the file gives now.
        let f = opened.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
        assert_eq!(f.body_names, ["Alpha", "Charlie", "Bravo"], "{what}");

        // Saved as it is and read by a reader that reads Bravo again: each solid has its name.
        let mut again = (*opened.doc).clone();
        let f = again.features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Import { .. })).unwrap();
        if let FeatureKind::Import { step, .. } = &mut f.kind {
            *step = text.as_str().into();
        }
        let back = Session::opened(again, None);
        let now: Vec<String> = back.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(now, ["Alpha", "Bravo", "Charlie"], "{what}");
        let bravo = placed_bounds(&back, "Bravo");
        assert!(about(bravo.min.x, 15.0) && about(bravo.max.z, 20.0), "{what}: {bravo:?}");
        assert!(shifted(charlie, placed_bounds(&back, "Charlie"), [0.0; 3]), "{what}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 20 × 30 × 8 plate made in its own component and stood up by its placement (turned
/// `angle` degrees about X), the way an imported part set upright is: in the world it lies
/// flat at `x0`..`x0 + 20`, y 0..30, z 0..8. The design is active again afterwards.
fn placed_plate(s: &mut Session, name: &str, x0: f64, angle: f64) {
    let made = run(s, "component.create", json!({"name": name, "grounded": false}));
    // Turned +90° about X a point goes (x, y, z) → (x, −z, y); turned −90°, (x, z, −y).
    let corner = if angle > 0.0 { json!([x0, 0, -30]) } else { json!([x0, -8, 0]) };
    let (width, height) = (8, 30);
    run(s, "solid.box", json!({"length": 20, "width": width, "height": height, "corner": corner, "body_name": name}));
    run(s, "occurrence.move", json!({"occurrence": made["occurrence"], "axis": [1, 0, 0], "angle": format!("{angle} deg")}));
    run(s, "component.activate", json!({"component": 0}));
    let b = world_bounds(s, name);
    for (got, want) in [(b.min.x, x0), (b.max.x, x0 + 20.0), (b.min.y, 0.0), (b.max.y, 30.0), (b.min.z, 0.0), (b.max.z, 8.0)] {
        assert!((got - want).abs() < 1e-6, "{name} placed at {b:?}");
    }
}

fn world_bounds(s: &Session, name: &str) -> solidcraft_geom::Aabb3 {
    s.world_state().unwrap().body(name).unwrap_or_else(|| panic!("no {name}")).mesh().bounds()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// Move's vector, axis and pivot are where the view shows them, whatever frame the moved
/// body's component has: a plate stood up by its placement and moved up goes up.
#[test]
fn a_move_goes_the_way_it_is_shown_on_a_placed_component() {
    let mut s = Session::default();
    placed_plate(&mut s, "Plate", 0.0, 90.0);
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 10]}));
    let b = world_bounds(&s, "Plate");
    assert!(near(b.min.z, 10.0) && near(b.max.z, 18.0) && near(b.min.y, 0.0) && near(b.max.y, 30.0), "moved up: {b:?}");
    // A quarter turn about the world's Z through the origin: (x, y) → (−y, x).
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [0, 0, 1], "angle": 90}));
    let b = world_bounds(&s, "Plate");
    assert!(near(b.min.x, -30.0) && near(b.max.x, 0.0) && near(b.min.y, 0.0) && near(b.max.y, 20.0) && near(b.min.z, 10.0), "turned: {b:?}");
}

/// Align between two parts placed in different frames: both ends are taken where they are
/// shown, so the plate lands on the other one rather than at right angles to it.
#[test]
fn align_takes_both_ends_where_they_are_shown_across_placed_components() {
    let mut s = Session::default();
    placed_plate(&mut s, "A", 0.0, 90.0);
    placed_plate(&mut s, "B", 50.0, -90.0);
    // Corner to corner: a plain move.
    run(&mut s, "solid.align", json!({"bodies": ["A"], "from": [0, 0, 8], "to": [50, 0, 8]}));
    let a = world_bounds(&s, "A");
    assert!(near(a.min.x, 50.0) && near(a.max.x, 70.0) && near(a.min.z, 0.0) && near(a.max.z, 8.0), "{a:?}");
    // Snapped corners, then the top face onto B's top face: A turns over and sits on B.
    run(&mut s, "solid.align", json!({"bodies": ["A"], "from": {"snap": "vertex", "at": [50, 0, 8]}, "to": {"snap": "vertex", "at": [70, 30, 8]}}));
    let a = world_bounds(&s, "A");
    assert!(near(a.min.x, 70.0) && near(a.min.y, 30.0) && near(a.max.z, 8.0), "snapped: {a:?}");
    run(&mut s, "solid.align", json!({"bodies": ["A"], "from_face": [80, 45, 8], "to_face": [60, 15, 8]}));
    let a = world_bounds(&s, "A");
    assert!(near(a.min.z, 8.0) && near(a.max.z, 16.0), "on B's top, not across it: {a:?}");
    assert!(near(0.5 * (a.min.x + a.max.x), 80.0) && near(0.5 * (a.min.y + a.max.y), 45.0), "where it was across B's top: {a:?}");
}

#[test]
fn align_axes_are_world_axes_on_a_placed_component() {
    let mut s = Session::default();
    placed_plate(&mut s, "Plate", 0.0, 90.0);
    let before = world_bounds(&s, "Plate");
    run(&mut s, "solid.align", json!({"bodies": ["Plate"], "from": [0, 0, 0], "to": [50, 20, 30], "axes": [false, true, false]}));
    let after = world_bounds(&s, "Plate");
    // World Y is masked in; X and Z stay where they were. A local-boolean mask would move
    // along the component's local Y (world Z) instead.
    assert!(near(after.min.x, before.min.x) && near(after.max.x, before.max.x), "x: {after:?}");
    assert!(near(after.min.y, before.min.y + 20.0) && near(after.max.y, before.max.y + 20.0), "y: {after:?}");
    assert!(near(after.min.z, before.min.z) && near(after.max.z, before.max.z), "z: {after:?}");
}

/// A post of radius 25 and height 60, and rectangles on `plane`, embossed 1 mm onto its wall,
/// picked at (0, -25, 30).
fn post_marks(plane: Value, rects: &[[[f64; 2]; 2]]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 60, "body_name": "Post"}));
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "Marks"}));
    for [p0, p1] in rects {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The integral of √(r² - x²) from 0 to x.
fn under_circle(r: f64, x: f64) -> f64 {
    0.5 * (x * (r * r - x * x).sqrt() + r * r * (x / r).det_asin())
}

/// #37064: a plane square to the axis has no direction along the wall, so two rectangles apart
/// along the sketch's y were laid on top of each other. That is refused, with or without an
/// offset. Profiles level in y keep their places round the wall, and a plane along the axis keeps
/// both coordinates.
#[test]
fn an_emboss_from_across_the_axis_never_stacks_profiles_at_one_height() {
    let across = json!({"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let upright = json!({"origin": [0, -25, 30], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    let apart = [[[-4.0, 5.0], [4.0, 11.0]], [[-4.0, -15.0], [4.0, -5.0]]];
    let params = json!({"sketch": "Marks", "depth": 1, "face": [0, -25, 30]});
    let post = std::f64::consts::PI * 625.0 * 60.0;

    let mut s = post_marks(across.clone(), &apart);
    for offset in [0, 9] {
        let mut p = params.clone();
        p["offset_y"] = json!(offset);
        let error = s.execute("solid.emboss", &p).unwrap_err().to_string();
        assert!(error.contains("would all land at one height"), "{error}");
    }
    assert!((volume(&mut s) - post).abs() < 1e-3);

    // Wrapped, each 8 wide rectangle spans 8 / 25 rad between r 25 and r 26, 6 and 10 tall:
    // (0.32 / 2) (26² - 25²) (6 + 10) = 130.56.
    for offset in [0, 9] {
        let mut s = post_marks(upright.clone(), &apart);
        let mut p = params.clone();
        p["offset_y"] = json!(offset);
        run(&mut s, "solid.emboss", p);
        assert!((volume(&mut s) - post - 130.56).abs() < 1e-3, "{}", volume(&mut s) - post);
    }

    // Across the axis, a rectangle is a flat prism 8 wide, square to the wall at its middle:
    // the ring under it has the section 2 ∫₀⁴ (√(26² - x²) - √(25² - x²)) dx, and it is 6 tall.
    let patch = 6.0 * 2.0 * (under_circle(26.0, 4.0) - under_circle(25.0, 4.0));
    let level = [[[-9.0, 5.0], [-1.0, 11.0]], [[1.0, 5.0], [9.0, 11.0]]];
    for (rects, count) in [(&level[..], 2.0), (&apart[..1], 1.0)] {
        let mut s = post_marks(across.clone(), rects);
        run(&mut s, "solid.emboss", params.clone());
        assert!((volume(&mut s) - post - count * patch).abs() < 1e-3, "{}", volume(&mut s) - post);
    }
}

/// #37064: `emboss-across-axis-stacked-0.69.0.sc`, saved by SolidCraft 0.69.0, holds the two
/// rectangles above stacked at z = 30: the taller, 10, covers the other, so it added 10 / 6 of one
/// 6 tall patch. It opens as saved, the rebuild refuses the step and keeps the body, and Undo
/// shows the plain post.
#[test]
fn a_stacked_emboss_saved_by_0_69_0_is_kept_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/emboss-across-axis-stacked-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let post = std::f64::consts::PI * 625.0 * 60.0;
    let saved = post + 10.0 * 2.0 * (under_circle(26.0, 4.0) - under_circle(25.0, 4.0));
    assert!((volume(&mut s) - saved).abs() < 1e-3, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-3, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - post).abs() < 1e-3, "rebuilt: {}", volume(&mut s));
    assert!(s.model.results.iter().any(|r| r.error.as_deref().is_some_and(|e| e.contains("would all land at one height"))), "{:?}", s.model.results);
}

/// #10940: an Emboss or Deboss whose tool misses the body was recorded as a success that changed
/// nothing, with no warning. It now says that it changed nothing; one that works says nothing.
#[test]
fn an_emboss_that_changes_nothing_says_so() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "T1", "thickness": "0.8 mm", "k_factor": "0.5", "bend_radius": "0.8 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let before = volume(&mut s);
    // A sketch 5 mm below the sheet: a deboss goes down, away from the sheet, and misses it.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 0.6, "mode": "deboss"}));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("deboss changed nothing"), "{reply}");
    assert!(reply["changed_bodies"].as_array().is_some_and(Vec::is_empty), "{reply}");
    assert!(rel(volume(&mut s), before) < 1e-9);
}

/// The XY prism is entirely inside r=100, z=-150..150: union adds no material.
#[test]
fn an_emboss_enclosed_by_a_cylinder_warns_without_refusing() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 100, "height": 300, "base": [0, 0, -150]}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -7], [20, -7], [20, 7], [-20, 7]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = run(&mut s, "solid.emboss", json!({"sketch": "Sketch1", "depth": "1 mm"}));
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("emboss changed nothing")), "{reply}");
    let expected = std::f64::consts::PI * 100.0 * 100.0 * 300.0;
    assert!(rel(volume(&mut s), expected) < 1e-9);
}

#[test]
fn an_emboss_plane_crossing_the_cylinder_axis_still_builds_on_a_target_face() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 100, "height": 300, "base": [0, 0, -150]}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -7], [20, -7], [20, 7], [-20, 7]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    let reply = run(&mut s, "solid.emboss", json!({"sketch": "Sketch1", "depth": "1 mm", "face": [100, 0, 0]}));
    assert!(reply["warning"].is_null(), "{reply}");
    assert!(volume(&mut s) > before);
}

#[test]
fn an_emboss_plane_crossing_the_cylinder_axis_names_the_size_when_too_wide() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 100, "height": 300, "base": [0, 0, -150]}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    // Half-width 200 exceeds the radius: the profile cannot land on this wall.
    run(&mut s, "sketch.line", json!({"points": [[-200, -7], [200, -7], [200, 7], [-200, 7]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let error = s.execute("solid.emboss", &json!({"sketch": "Sketch1", "depth": "1 mm", "face": [100, 0, 0]})).unwrap_err().to_string();
    assert!(error.contains("Either scale the face up or the sketch down"), "{error}");
    assert!(!error.contains("sketch plane must face the selected wall"), "{error}");
}

#[test]
fn an_emboss_plane_square_to_the_cylinder_axis_names_the_orientation_when_off_the_wall_height() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 100, "height": 300, "base": [0, 0, -150]}));
    // All points map to z=200, outside the wall's -150..150 height range.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 200], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -7], [20, -7], [20, 7], [-20, 7]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let error = s.execute("solid.emboss", &json!({"sketch": "Sketch1", "depth": "1 mm", "face": [100, 0, 0]})).unwrap_err().to_string();
    assert!(error.contains("sketch plane must face the selected wall") && error.contains("parallel to the axis"), "{error}");
    assert!(!error.contains("scale"), "{error}");
}

#[test]
fn an_emboss_that_works_has_no_warning() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 10]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    for mode in ["emboss", "deboss"] {
        let reply = run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 2, "mode": mode}));
        assert!(reply["warning"].is_null(), "{mode}: {reply}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// A Deboss run to the plate's thickness or past it leaves nothing under its profile: a hole, not a
/// recess. It still builds, with the exact volume of the hole, and says so by the body's name; one
/// that stops short says nothing. A raised Emboss never does. Picking the face takes the same road.
#[test]
fn a_deboss_that_goes_right_through_the_body_says_so() {
    for face in [false, true] {
        for (depth, through) in [(0.5, false), (1.99, false), (2.0, true), (5.0, true), (1000.0, true)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 2, "body_name": "Plate"}));
            run(&mut s, "sketch.create", json!({"plane": {"face": [20, 20, 2]}, "name": "Logo"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [20, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = json!({"sketch": "Logo", "depth": depth, "mode": "deboss"});
            if face {
                params["face"] = json!([20, 20, 2]);
            }
            let reply = run(&mut s, "solid.emboss", params);
            let warning = reply["warning"].as_str().unwrap_or_default();
            let what = format!("face={face} depth={depth}: {reply}");
            if through {
                assert!(warning.contains("the deboss cuts through `Plate`"), "{what}");
            } else {
                assert!(reply["warning"].is_null(), "{what}");
            }
            assert!(rel(volume(&mut s), 3200.0 - 100.0 * f64::min(depth, 2.0)) < 1e-9, "{what}");
            run(&mut s, "edit.undo", json!({}));
            assert!(rel(volume(&mut s), 3200.0) < 1e-12, "{what}");
        }
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 2, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 20, 2]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 5}));
    assert!(reply["warning"].is_null(), "{reply}");

    // Two profiles, two tools: the floors are looked for on both.
    for face in [false, true] {
        for (depth, through) in [(0.5, false), (5.0, true)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 2, "body_name": "Plate"}));
            run(&mut s, "sketch.create", json!({"plane": {"face": [20, 20, 2]}, "name": "Logo"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25, 25], "p1": [35, 35]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = json!({"sketch": "Logo", "depth": depth, "mode": "deboss"});
            if face {
                params["face"] = json!([20, 20, 2]);
            }
            let reply = run(&mut s, "solid.emboss", params);
            assert_eq!(reply["warning"].as_str().is_some_and(|w| w.contains("cuts through `Plate`")), through, "face={face} depth={depth}: {reply}");
            assert!(rel(volume(&mut s), 3200.0 - 200.0 * f64::min(depth, 2.0)) < 1e-9, "face={face} depth={depth}");
        }
    }

    // Round a tube's 2 mm wall the floor follows the face, and is found there too. A depth that
    // reaches the inner wall is refused, so no case here goes through.
    for depth in [1.0, 1.9] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 18}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Ring", "distance": 30, "body_name": "Tube"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Logo"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, 10], "p1": [4, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        let reply = run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": depth, "mode": "deboss", "face": [0, -20, 15]}));
        assert!(reply["warning"].is_null(), "depth={depth}: {reply}");
    }
}

/// A profile projected onto a ball, a cone or a torus meets the face more than once, front and back,
/// and the nearest piece alone is sunk. The recess it leaves is no opening, at any depth (#42753); through the
/// wall of a hollow ball it is one, and says so.
#[test]
fn a_deboss_on_a_face_the_profile_meets_more_than_once_says_it_goes_through_only_when_it_does() {
    let ball = json!({"diameter": 50, "body_name": "Part"});
    let cone = json!({"diameter": 60, "top_diameter": 30, "height": 40, "body_name": "Part"});
    let torus = json!({"major": 35, "minor": 12, "body_name": "Part"});
    for (command, params, hollow, at, depth, through) in [
        ("solid.sphere", &ball, false, [25.0, 0.0, 0.0], 0.5, false),
        ("solid.sphere", &ball, false, [25.0, 0.0, 0.0], 2.0, false),
        ("solid.cone", &cone, false, [22.5, 0.0, 20.0], 2.0, false),
        ("solid.torus", &torus, false, [47.0, 0.0, 0.0], 2.0, false),
        ("solid.sphere", &ball, true, [25.0, 0.0, 0.0], 2.0, false),
        ("solid.sphere", &ball, true, [25.0, 0.0, 0.0], 6.0, true),
    ] {
        for profiles in [1, 2] {
            let mut s = Session::default();
            run(&mut s, command, params.clone());
            if hollow {
                run(&mut s, "solid.sphere", json!({"diameter": 42, "operation": "cut"}));
            }
            run(&mut s, "construct.plane.tangent", json!({"face": {"face": at}, "name": "Touching"}));
            run(&mut s, "sketch.create", json!({"plane": "Touching", "name": "Logo"}));
            for k in 0..profiles {
                let x = 5.0 * k as f64;
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x - 2.0, -2], "p1": [x + 1.0, 2]}));
            }
            run(&mut s, "sketch.finish", json!({}));
            let before = volume(&mut s);
            let reply = run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": depth, "mode": "deboss", "face": at}));
            let what = format!("{command} hollow={hollow} depth={depth} profiles={profiles}: {reply}");
            assert_eq!(reply["warning"].as_str().is_some_and(|w| w.contains("the deboss cuts through `Part`")), through, "{what}");
            assert!(through || reply["warning"].is_null(), "{what}");
            // 12 mm2 a profile, straight down through the 4 mm wall or to the floor, to a tenth.
            let sunk = before - volume(&mut s);
            assert!(rel(sunk, 12.0 * f64::from(profiles) * f64::min(depth, 4.0)) < 0.1, "{sunk} mm3, {what}");
        }
    }
}

/// #23375, #34357: an Emboss whose raised piece stands apart from the body it joins (the Emboss
/// window sends the shown body A when B, under the profile, is hidden) would leave A in two
/// pieces, so it is refused, saying so; A is unchanged. A Deboss there keeps its own "changed
/// nothing" warning.
#[test]
fn an_emboss_apart_from_its_body_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 0, 0], "operation": "new", "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Logo"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [45, 5], "p1": [55, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.emboss", &json!({"sketch": "Logo", "depth": 1, "mode": "emboss", "targets": ["A"]})).unwrap_err().to_string();
    assert!(e.contains("the raised profile doesn't touch `A` and would leave it in 2 separate pieces"), "{e}");
    assert!(rel(body_volume(&s, "A"), 8000.0) < 1e-9 && rel(body_volume(&s, "B"), 8000.0) < 1e-9);
    let reply = run(&mut s, "solid.emboss", json!({"sketch": "Logo", "depth": 1, "mode": "deboss", "targets": ["A"]}));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("deboss changed nothing") && !warning.contains("separate pieces"), "{reply}");

    // A bar over the gap between A and B merges them, so the join leaves as many pieces as it
    // found: the square beyond B, clear of both, is still refused.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Bridge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, 5], "p1": [45, 15]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [70, 5], "p1": [80, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.emboss", &json!({"sketch": "Bridge", "depth": 1, "mode": "emboss", "targets": ["A", "B"]})).unwrap_err().to_string();
    assert!(e.contains("doesn't touch") && e.contains("2 separate pieces"), "{e}");
    assert!(rel(body_volume(&s, "A"), 8000.0) < 1e-9 && rel(body_volume(&s, "B"), 8000.0) < 1e-9);
}

/// #23673: a Rib and a raised Cell Grid join as an Emboss does, with no operation to pick, so one
/// drawn beside the 20 mm box A leaves A in pieces and says so, without the New Body hint neither
/// window has. Drawn on A, each makes one piece and says nothing. A Thicken, which picks its
/// operation, keeps its warning and hint.
#[test]
fn a_rib_or_raised_cell_grid_apart_from_its_body_says_it_left_pieces() {
    let apart = |n: usize| format!("the joined piece doesn't touch `A`, so `A` is now in {n} separate pieces");
    let on_box = |plane: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "A"}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "S"}));
        s
    };
    let pieces = |s: &Session| s.model.state().body("A").map_or(0, |b| b.body.lumps().map_or(0, |l| l.len()));
    for (from, want) in [([40, 0], Some(2)), ([20, 10], None)] {
        let mut s = on_box(json!("XY"));
        run(&mut s, "sketch.line", json!({"points": [from, [from[0] + 20, from[1]]], "ids": ["r1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let reply = run(&mut s, "solid.rib", json!({"sketch": "S", "curves": ["r1"], "thickness": 2, "depth": 5}));
        let warning = reply["warning"].as_str().unwrap_or_default();
        match want {
            Some(n) => {
                assert!(warning.contains(&apart(n)) && !warning.contains("New Body"), "rib from {from:?}: {reply}");
                assert_eq!(s.model.results.last().and_then(|r| r.warning.as_deref()), reply["warning"].as_str());
            }
            None => assert!(!warning.contains("separate pieces"), "rib from {from:?}: {reply}"),
        }
        assert_eq!(pieces(&s), want.unwrap_or(1), "rib from {from:?}");
    }
    for (plane, x0, apart_from_a) in [(json!("XY"), 40, true), (json!({"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), 0, false)] {
        let mut s = on_box(plane);
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x0, 0], "p1": [x0 + 20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        let grid = json!({"sketch": "S", "size": 4, "web": 1, "depth": 3, "mode": "raised", "targets": ["A"]});
        let reply = run(&mut s, "solid.cell_grid", grid);
        let warning = reply["warning"].as_str().unwrap_or_default();
        let n = pieces(&s);
        if apart_from_a {
            assert!(n > 2 && warning.contains(&apart(n)) && !warning.contains("New Body"), "grid at x {x0}: {n} pieces, {reply}");
        } else {
            assert!(n == 1 && !warning.contains("separate pieces"), "grid at x {x0}: {n} pieces, {reply}");
        }
    }
    // A Mirror rebuilds a Rib at its copy: a Rib on A mirrored across x = 40 lands apart from A,
    // and says so without the hint. (A Mirror refuses a Cell Grid.)
    let mut s = on_box(json!("XY"));
    run(&mut s, "sketch.line", json!({"points": [[20, 10], [30, 10]], "ids": ["r1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "S", "curves": ["r1"], "thickness": 2, "depth": 5, "name": "Rib"}));
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Rib"], "plane": {"origin": [40, 0, 0], "normal": [1, 0, 0]}}));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(pieces(&s) == 2 && warning.contains(&apart(2)) && !warning.contains("New Body"), "mirrored rib: {reply}");

    let mut s = on_box(json!("XY"));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [60, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "Sheet"}));
    let reply = run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": 2, "operation": "join", "targets": ["A"]}));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains(&apart(2)) && warning.contains("(New Body makes it a body of its own)"), "{reply}");
}

/// #13704: a bent surface (a floor, a quarter-cylinder bend of radius R = 2 and a wall, each
/// 10 long, 8 wide) thickened towards the bend's axis by the radius or more. The bend's offset
/// is then no face: the floor's and the wall's offsets meet behind the bend, and the bend's two
/// open ends close on that meeting. It was refused, naming the radius. The section is the two
/// 10 long strips `t` wide, which overlap in a square of side t - R behind the bend, and the
/// quarter disc of radius R about the bend's axis: 8 (20 t - (t - 2)^2 + pi) mm³. Under the
/// radius it builds as before: by 1, the two strips and the quarter ring between the radii 1
/// and 2, 8 (20 + 3 pi / 4) mm³.
#[test]
fn a_surface_thickened_past_its_bends_radius_fills_behind_the_bend() {
    let bent = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[-10, 0], [0, 0]], "ids": ["a"]}));
        let half = std::f64::consts::FRAC_1_SQRT_2 * 2.0;
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [half, 2.0 - half], "end": [2, 2], "id": "b"}));
        run(&mut s, "sketch.line", json!({"points": [[2, 2], [2, 12]], "ids": ["c"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["a", "b", "c"], "distance": 8, "body_name": "Sheet"}));
        s
    };
    for t in [2.0_f64, 3.0] {
        let mut s = bent();
        run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": -t, "body_name": "Slab"}));
        let v = 8.0 * (20.0 * t - (t - 2.0) * (t - 2.0) + std::f64::consts::PI);
        assert!((body_volume(&s, "Slab") - v).abs() < 1e-6, "by {t}: {} against {v}", body_volume(&s, "Slab"));
    }
    let mut s = bent();
    run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": -1, "body_name": "Slab"}));
    let v = 8.0 * (20.0 + 0.75 * std::f64::consts::PI);
    assert!((body_volume(&s, "Slab") - v).abs() < 1e-6, "{}", body_volume(&s, "Slab"));
}

/// #36364: a Surface Loft between two fit-point splines of one wave, y = 3 sin(2πx/19) over
/// x = 0…100, through 61 points at z = 0 and 25 at z = 20, thickens. Both splines pass through
/// x = 100/3, a third of the way along each to 4.5e-7 of its length: near enough for the loft to
/// give them one knot there, too far apart for its wall to stay C1 across it, so the sheet is
/// split there, and the face before it does not hold the first section's middle. (The issue's 201
/// and 151 points have several such places.) The faces face the wave's direction crossed with
/// +z, its right. Thickened by 1 there, a sheet of area A with sections that turn by θ (left
/// positive) is A + 20 θ / 2: both sections start rising at about 45° and end rising less, so they turn right
/// by less than a quarter turn, and the volume is under A by less than 5π.
#[test]
fn a_surface_loft_between_splines_of_many_points_thickens() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let mut sections = Vec::new();
    for (plane, name, n) in [("XY", "Low", 60), ("Upper", "High", 24)] {
        let points: Vec<[f64; 2]> = (0..=n)
            .map(|i| {
                let x = 100.0 * f64::from(i) / f64::from(n);
                [x, 3.0 * cad_geom::det::sin(2.0 * std::f64::consts::PI * x / 19.0)]
            })
            .collect();
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        let made = run(&mut s, "sketch.spline.fit_point", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
        sections.push(json!({"sketch": name, "curves": [made["created"]["curves"][0]]}));
    }
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Wave"}));
    let wave = s.model.state().body("Wave").unwrap().body.clone();
    // One face would thicken whatever its side, and test nothing here. If lofts come to be split
    // less for a good reason, drop this: the kernel's `loft_sheet_…_one_way` tests hold the sides.
    assert!(wave.face_count() > 1, "the loft is no longer split into several faces");
    let area = solidcraft_kernel::measure(&wave).unwrap().area;
    run(&mut s, "surface.thicken", json!({"bodies": ["Wave"], "thickness": 1, "body_name": "Slab"}));
    let over = body_volume(&s, "Slab") - area;
    assert!(over < 0.0 && over > -5.0 * std::f64::consts::PI, "{over} over an area of {area}");
}

/// #6612: an explicitly fixed face extrusion stays on its fixed plane even when the converted
/// mesh also supports dynamic attachments. A 20 x 20 x 10 block with a bore of
/// radius 3, through STL and Convert Mesh, joined 5 up from its top face.
#[test]
fn a_converted_meshs_face_extrudes_on_a_fixed_plane_when_asked() {
    let dir = std::env::temp_dir().join(format!("solidcraft-6612-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("Block.stl");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [10, 10, -5], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let [name] = names.as_slice() else { panic!("{names:?}") };
    run(&mut s, "mesh.convert", json!({"body": name}));
    let before = body_volume(&s, name);
    let top = json!({"face": [2, 2, 10], "distance": 5, "operation": "join"});
    let mut fixed = top.clone();
    fixed["fixed"] = json!(true);
    run(&mut s, "solid.extrude", fixed);
    assert!(
        s.doc
            .features
            .iter()
            .any(|feature| matches!(&feature.kind, solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Custom { .. }, .. }))
    );
    let area = 400.0 - std::f64::consts::PI * 9.0;
    let grown = body_volume(&s, name) - before;
    assert!((grown - area * 5.0).abs() < 1e-3 * area * 5.0, "the join added {grown}, not {}", area * 5.0);
    let not_a_bool =
        s.execute("solid.extrude", &json!({"face": [2, 2, 15], "distance": 5, "fixed": "yes"})).expect_err("fixed is a boolean").to_string();
    assert!(not_a_bool.contains("`fixed` must be true or false"), "{not_a_bool}");
}

/// #6612: a Join that names no body joins the picked face's body, as an extrude from a face
/// does, and stores it as the target.
#[test]
fn a_converted_meshs_face_revolved_on_a_fixed_plane_joins_that_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-6612-revolve-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("Block.stl");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let [name] = names.as_slice() else { panic!("{names:?}") };
    run(&mut s, "mesh.convert", json!({"body": name}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Other"}));
    run(
        &mut s,
        "solid.revolve",
        json!({"face": [10, 10, 10], "fixed": true, "axis": {"origin": [0, 0, 10], "dir": [1, 0, 0]}, "angle": "90 deg", "operation": "join"}),
    );
    let Some(solidcraft_doc::Feature { kind: solidcraft_doc::FeatureKind::Revolve { targets, .. }, .. }) = s.doc.features.last() else {
        panic!("a revolve")
    };
    let targets: Vec<&str> = targets.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(targets, [name.as_str()], "the join keeps to the picked face's body");
}

/// A 40 x 10 stadium (two lines, two tangent arcs) extruded 10 mm. The top rim runs on smoothly
/// through the points where a line meets an arc, so picking one of those points names the rim,
/// not an ambiguous corner (#12215).
fn stadium_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.line", json!({"points":[[5.0,0.0],[35.0,0.0]],"closed":false}));
    run(&mut s, "sketch.arc.center_point", json!({"center":[35.0,5.0],"start":[35.0,0.0],"end":[35.0,10.0]}));
    run(&mut s, "sketch.line", json!({"points":[[35.0,10.0],[5.0,10.0]],"closed":false}));
    run(&mut s, "sketch.arc.center_point", json!({"center":[5.0,5.0],"start":[5.0,10.0],"end":[5.0,0.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10.0}));
    s
}

/// Refs #11112: the four inner corners of a shelled, outside-filleted box
/// accept the reported 11 mm chamfer and add material rather than removing it.
#[test]
fn large_inner_box_chamfers_add_four_triangular_prisms() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center":[0,0],"corner":[20,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"20","operation":"new_body"}));
    run(&mut s, "solid.shell", json!({"faces":[[0,0,20]],"thickness":"2"}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,20,0],[0,-20,0],[20,0,0],[-20,0,0]],"radius":"3"}));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges":[[18,18,11],[18,-18,11],[-18,-18,11],[-18,18,11]],"distance":"11"}));
    let measured = measure(&mut s);
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    // Each corner fills a right triangle with 11 mm legs along the 18 mm
    // inner height. The four triangles are disjoint (22 < 36 mm inside).
    let added = 4.0 * 0.5 * 11.0 * 11.0 * (20.0 - 2.0);
    let after = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((after - before - added).abs() < 0.01, "before {before}, after {after}, expected addition {added}");
}

#[test]
fn chamfer_picked_where_a_line_meets_a_tangent_arc_takes_the_whole_rim() {
    let mut s = stadium_block();
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[35.0, 0.0, 10.0]], "distance": 0.2}));
    let rim = 2.0 * 30.0 + 2.0 * std::f64::consts::PI * 5.0;
    let removed = before - volume(&mut s);
    let want = 0.5 * 0.2 * 0.2 * rim;
    assert!((removed - want).abs() < 0.02 * want, "removed {removed} vs {want}");
}

/// A box corner is not a tangent join: a pick there still says several edges meet (#5173).
#[test]
fn chamfer_picked_at_a_box_corner_is_still_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0.0,0.0],"p1":[20.0,10.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10.0}));
    let err = s.execute("solid.chamfer", &json!({"edges": [[20.0, 0.0, 10.0]], "distance": 0.2})).unwrap_err().to_string();
    assert!(err.contains("edges meet"), "{err}");
}

/// A two-sided chamfer refused for a bad size names that size: a second distance of 0, or a first
/// distance of 0 beside a good angle, is not "the angle within 0°…180°". An angle out of range
/// says the range. The 10 mm cube is left as it was.
#[test]
fn a_two_sided_chamfer_refusal_names_the_size_that_is_wrong() {
    let cases = [
        (json!({"distance": 2, "distance2": 0}), "the chamfer's second distance must be positive"),
        (json!({"distance": 2, "distance2": -1}), "the chamfer's second distance must be positive"),
        (json!({"distance": 0, "angle": "45 deg"}), "chamfer size must be positive"),
        (json!({"distance": 0, "distance2": 2}), "chamfer size must be positive"),
        (json!({"distance": 2, "angle": "0 deg"}), "the chamfer angle must be more than 0° and less than 180°"),
        (json!({"distance": 2, "angle": "-10 deg"}), "the chamfer angle must be more than 0° and less than 180°"),
        (json!({"distance": 2, "angle": "180 deg"}), "the chamfer angle must be more than 0° and less than 180°"),
    ];
    for (sizes, said) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        let mut params = json!({"edges": [[10, 5, 10]]});
        for (k, v) in sizes.as_object().into_iter().flatten() {
            params[k] = v.clone();
        }
        let err = s.execute("solid.chamfer", &params).unwrap_err().to_string();
        assert!(err.contains(said), "{sizes}: {err}");
        assert!(!err.contains("0°…180°"), "{sizes}: {err}");
        assert!((body_volume(&s, "Cube") - 1000.0).abs() < 1e-9, "{sizes}: {}", body_volume(&s, "Cube"));
    }
}

/// A corner setback whose `distance` is given but cannot be read (a number past 1e9, `true`, a
/// list) was refused as needing a `distance`, as if it were missing. It says what is wrong with
/// the one given, as every other length does. A setback with no distance still says it needs one.
#[test]
fn a_corner_setback_distance_that_is_given_is_not_called_missing() {
    let cases = [
        (json!({"vertex": [0, 0, 0], "distance": 1e10}), "a setback's `distance` must be a number between -1e9 and 1e9"),
        (json!({"vertex": [0, 0, 0], "distance": true}), "a setback's `distance` must be a number or an expression"),
        (json!({"vertex": [0, 0, 0], "distance": [1]}), "a setback's `distance` must be a number or an expression"),
        (json!({"vertex": [0, 0, 0]}), "each setback needs `distance`: a length"),
        (json!({"vertex": [0, 0, 0], "distance": null}), "each setback needs `distance`: a length"),
    ];
    for (setback, said) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        let params = json!({"edges": [[5, 0, 0], [0, 5, 0], [0, 0, 5]], "radius": 1, "setbacks": [setback]});
        let err = s.execute("solid.fillet", &params).unwrap_err().to_string();
        assert!(err.contains(said), "{setback}: {err}");
        assert!((body_volume(&s, "Cube") - 1000.0).abs() < 1e-9, "{setback}: {}", body_volume(&s, "Cube"));
    }
}

/// A fillet or chamfer size the kernel does not take because it is too big or too small (it takes
/// 0.000001 mm up to 1000000 mm) is refused with that range. It was refused as "must be positive"
/// (or "positive and finite"), which a size of 2000000 or 0.0000001 is. A size that is not
/// positive says so, as before. The 10 mm cube is left as it was.
#[test]
fn a_blend_size_outside_the_kernels_range_says_the_range() {
    let range = "must be between 0.000001 mm and 1000000 mm";
    let cases = [
        ("solid.fillet", json!({"radius": 2000000}), range),
        ("solid.fillet", json!({"radius": 0.0000001}), range),
        ("solid.fillet", json!({"radius": 0}), "must be positive and finite"),
        ("solid.fillet", json!({"type": "chord", "radius": 2000000}), range),
        ("solid.fillet", json!({"type": "two_distance", "distance": 2, "distance2": 2000000}), range),
        ("solid.fillet", json!({"radius": 2, "edge_radii": [2000000], "tangent_chain": false}), range),
        ("solid.chamfer", json!({"distance": 2000000}), range),
        ("solid.chamfer", json!({"distance": 0.0000001}), range),
        ("solid.chamfer", json!({"distance": 0}), "chamfer size must be positive"),
        ("solid.chamfer", json!({"distance": 2, "distance2": 2000000}), range),
        ("solid.chamfer", json!({"distance": 2000000, "angle": "45 deg"}), range),
    ];
    for (command, sizes, said) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        let mut params = json!({"edges": [[10, 5, 10]]});
        for (k, v) in sizes.as_object().into_iter().flatten() {
            params[k] = v.clone();
        }
        let err = s.execute(command, &params).unwrap_err().to_string();
        assert!(err.contains(said), "{command} {sizes}: {err}");
        if said == range {
            assert!(!err.contains("positive"), "{command} {sizes}: {err}");
        }
        assert!((body_volume(&s, "Cube") - 1000.0).abs() < 1e-9, "{command} {sizes}: {}", body_volume(&s, "Cube"));
    }
}

/// #12906: a pick as near to two edges that do not meet there was refused as a point "where 2
/// edges meet". Here the two long top edges of a window through a wall 3 mm thick, picked from
/// the middle of the wall 5 mm below them: 1.5 mm across and 5 mm up to each, √27.25 = 5.220 mm.
/// The refusal says how far the edges are, and a pick on the window's corner still says that
/// edges meet there.
#[test]
fn a_pick_equally_near_two_edges_that_do_not_meet_there_says_how_far_they_are() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 3, "height": 180}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 5, "height": 150, "corner": [35, -1, 15], "operation": "cut"}));
    for (cmd, size) in [("solid.chamfer", "distance"), ("solid.fillet", "radius")] {
        let err = s.execute(cmd, &json!({"edges": [[50, 1.5, 160]], size: 1})).unwrap_err().to_string();
        assert!(!err.contains("edges meet"), "{cmd}: {err}");
        assert!(err.contains("[50, 1.5, 160] is equally near 2 edges, 5.220 mm from each: give a point on one of them"), "{cmd}: {err}");
        let err = s.execute(cmd, &json!({"edges": [[35, 0, 165]], size: 1})).unwrap_err().to_string();
        assert!(err.contains("edges meet"), "{cmd}: {err}");
    }
}

/// #31961: an edge picked a little off the body, within the reach the command takes a pick from
/// (5% of the body's size, 1.5 mm for a 20 × 20 × 10 box), builds. The rebuild trusted the saved
/// edge name only for a pick within 1% of the body's box (0.3 mm), so a pick 0.35 to 1.4 mm out
/// was accepted and then failed, asking for the edge to be picked again. A pick farther out than
/// the reach is still refused when given.
#[test]
fn an_edge_picked_a_little_off_the_body_rounds_that_edge() {
    // The top front edge: 20 long, a round of radius 1 takes 20 (1 - π/4); a chamfer of 1, 10.
    for (cmd, size, removed) in [("solid.fillet", "radius", 20.0 * (1.0 - std::f64::consts::FRAC_PI_4)), ("solid.chamfer", "distance", 10.0)] {
        for d in [0.0, 0.3, 0.35, 0.5, 1.0, 1.4] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "center": [0, 0, 5]}));
            let reply = s.execute(cmd, &json!({"edges": [[0, -10.0 - d, 10]], size: 1})).unwrap();
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{cmd} {d}: {reply} {:?}", s.model.results);
            let v = volume(&mut s);
            assert!((v - (4000.0 - removed)).abs() < 1e-6, "{cmd} {d}: {v}");
            // The saved design builds the same.
            let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert!(cold.model.results.iter().all(|r| r.error.is_none()), "{cmd} {d}: {:?}", cold.model.results);
            assert!((volume(&mut cold) - v).abs() < 1e-9, "{cmd} {d}");
        }
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "center": [0, 0, 5]}));
        let err = s.execute(cmd, &json!({"edges": [[0, -11.6, 10]], size: 1})).unwrap_err().to_string();
        assert!(err.contains("no edge at [0, -11.6, 10]: the nearest edge is 1.600 mm away"), "{cmd}: {err}");
    }
}

/// #24659: a pick where a seam splits a rim in two is on one edge (the pieces are one edge to
/// the user), however coarsely the body's size lets its edges be drawn. A ball (radius 12.5,
/// revolved, its seam in the +X half of the XZ plane) with a 10 mm slot down from z = 15: the
/// slot's rim at x = +5 is split where the seam crosses it, at its top, (5, 0, 12.5 + √131.25).
/// A 2 m bar joined to the ball makes each half of that rim one chord of the coarse polylines,
/// whose end chords turn 103° apart, so the pick was refused as a point where 2 edges meet.
#[test]
fn a_pick_where_a_seam_splits_a_rim_is_on_that_rim_on_a_large_body() {
    let joint = [5.0, 0.0, 12.5 + 131.25f64.sqrt()];
    for bar in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 25]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [12.5, 12.5], "end": [0, 25]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Ball"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [5, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 15, "operation": "cut"}));
        if bar {
            run(&mut s, "solid.box", json!({"length": 1995, "width": 4, "height": 4, "corner": [-2000, -2, 0], "operation": "join"}));
        }
        let pieces = s.model.state().body("Ball").map(|b| b.whole_edge(edge_at(&s, "Ball", joint)));
        assert_eq!(pieces.map(|p| p.len()), Some(2), "the seam splits the rim in two");
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": [joint], "distance": 0.5}));
        assert!(volume(&mut s) < before, "bar {bar}: the rim is chamfered");
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - before).abs() < 1e-9 * before, "bar {bar}: undo takes the chamfer back");
        run(&mut s, "solid.fillet", json!({"edges": [joint], "radius": 0.5}));
        assert!(volume(&mut s) < before, "bar {bar}: the rim is rounded");
    }
}

/// The index of an edge of `body` that ends at `at`.
fn edge_at(s: &Session, body: &str, at: [f64; 3]) -> usize {
    let st = s.model.state();
    let m = st.body(body).map(|b| b.mesh()).expect("the body");
    m.edges
        .iter()
        .position(|e| {
            [e.first(), e.last()].into_iter().flatten().any(|p| (p.x - at[0]).abs().max((p.y - at[1]).abs()).max((p.z - at[2]).abs()) < 1e-6)
        })
        .expect("an edge ends there")
}

/// #9969: a cut whose tool lies clear of the body reported "operation complete" and changed
/// nothing, with no warning. It now says it removed no material; a cut that works says nothing.
#[test]
fn a_cut_that_removes_nothing_says_so() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let before = volume(&mut s);
    // A square drawn 100 mm beside the box: its prism never meets the body.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 100], "p1": [110, 110]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = run(&mut s, "solid.extrude", json!({"direction": "negative", "distance": 5, "operation": "cut"}));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("the cut removes no material"), "{reply}");
    assert!((volume(&mut s) - before).abs() < 1e-9 * before);
    // The same cut over the box takes material and says nothing.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = run(&mut s, "solid.extrude", json!({"direction": "negative", "distance": 5, "operation": "cut"}));
    assert!(reply["warning"].is_null(), "{reply}");
    assert!(volume(&mut s) < before - 400.0);
}

/// #9969 through sheet metal: a cut the flat pattern takes, drawn clear of the sheet, changes
/// nothing and says so; the same cut over the sheet takes material and says nothing.
#[test]
fn a_sheet_metal_cut_that_removes_nothing_says_so() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let before = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Away"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 200], "p1": [210, 210]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = run(&mut s, "solid.extrude", json!({"sketch": "Away", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("the cut removes no material"), "{reply}");
    assert!((volume(&mut s) - before).abs() < 1e-9 * before);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Over"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = run(&mut s, "solid.extrude", json!({"sketch": "Over", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    assert!(!reply["warning"].as_str().unwrap_or_default().contains("removes no material"), "{reply}");
    assert!(volume(&mut s) < before - 50.0);
}

/// Align by a frame picked on a part in the second copy of a sub-assembly placed twice (#11426):
/// the frame is the part's own, so the move is the one a pick on the first copy gives, and every
/// copy shows it. Header (Pin, a 10 mm cube, and Peg, a 2 mm cube at x = 20) sits in Board, placed
/// at the origin and at +100 mm X.
#[test]
fn align_by_a_frame_picked_on_another_copy_moves_the_part_in_its_own_coordinates() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Board", "parent": "root"}));
    run(&mut s, "component.create", json!({"name": "Header", "parent": "Board"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [20, 0, 0], "body_name": "Peg"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": "Board", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let header = s.doc.find_component("Header").and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id).unwrap();
    // Peg's bottom onto Pin's top, picked on the second copy: Peg sits on Pin in both copies.
    let top = json!({"occurrence": header, "path": [second, header], "face": [105, 5, 10]});
    run(&mut s, "solid.align", json!({"bodies": ["Peg"], "from_frame": {"face": [21, 1, 0]}, "to_frame": top}));
    assert_bounds(&mut s, "Peg", [4., 4., 10.], [6., 6., 12.]);
    assert_bounds(&mut s, "Peg (Board:2/Header:1)", [104., 4., 10.], [106., 6., 12.]);
}

/// A coil cut from a sketch follows that sketch when its points move, and the body it cuts when
/// that changes upstream: its cached result is not taken back while either differs.
#[test]
fn a_sketch_coil_cut_follows_its_profile_and_target() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Shaft", "name": "ShaftFeature"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Groove"}));
    // A 1 x 1 mm square, 18..19 mm from the axis.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [18, 1], "p1": [19, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    run(&mut s, "solid.coil", json!({"sketch": "Groove", "revolutions": 3, "pitch": 8, "operation": "cut", "targets": ["Shaft"]}));
    let removed = before - volume(&mut s);
    assert!(rel(removed, 2.0 * PI * 3.0 * 18.5) < 1e-3, "{removed}");
    // Widen the square inward to 17..19 mm: twice the area, centroid at 18 mm.
    run(&mut s, "sketch.edit", json!({"sketch": "Groove"}));
    run(&mut s, "sketch.move_point", json!({"point": "p1", "to": [17, 1]}));
    run(&mut s, "sketch.move_point", json!({"point": "p4", "to": [17, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    let removed = before - volume(&mut s);
    assert!(rel(removed, 2.0 * PI * 3.0 * 2.0 * 18.0) < 1e-3, "the groove kept the old profile: {removed}");
    // A thinner shaft upstream (radius 18): the groove now cuts only 17..18 mm of it.
    run(&mut s, "timeline.edit", json!({"feature": "ShaftFeature", "set": {"radius": "18"}}));
    let removed = PI * 18.0 * 18.0 * 40.0 - volume(&mut s);
    assert!(rel(removed, 2.0 * PI * 3.0 * 17.5) < 1e-3, "the groove kept the old shaft: {removed}");
}

/// On a body in a placed component, an origin (as a list or as x/y/z keys) and a matrix are read
/// in world coordinates and land the plate in the same place.
#[test]
fn move_origin_and_matrix_use_world_coordinates_for_placed_bodies() {
    use cad_values::Vec3;
    for transform in [
        json!({"origin": ["110 mm", "15 mm", 0], "angle": "90 deg", "translate": ["0 mm", "0 mm", "7 mm"]}),
        json!({"matrix": [0,-1,0,125, 1,0,0,-95, 0,0,1,7]}),
        json!({"origin": {"x": "110 mm", "y": 15, "z": 0}, "angle": "90 deg", "translate": {"x": 0, "y": 0, "z": "7 mm"}}),
    ] {
        let mut s = Session::default();
        placed_plate(&mut s, "Plate", 100.0, 90.0);
        let mut p = transform;
        p["bodies"] = json!(["Plate"]);
        run(&mut s, "solid.move", p);
        let b = world_bounds(&s, "Plate");
        assert!(b.min.dist(Vec3::new(95.0, 5.0, 7.0)) < 1e-6 && b.max.dist(Vec3::new(125.0, 25.0, 15.0)) < 1e-6, "{b:?}");
    }
}

/// A matrix turn of bodies in two differently placed components turns each about the world
/// origin, in one undo step.
#[test]
fn a_matrix_turn_maps_each_translated_component_about_the_world_origin() {
    use cad_values::Vec3;
    let mut s = Session::default();
    for (name, x) in [("A", 100), ("B", 200)] {
        let component = run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": name}));
        run(&mut s, "occurrence.move", json!({"occurrence": component["occurrence"], "translate": [x, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let undo = s.undo.len();
    run(&mut s, "solid.move", json!({"bodies": ["A", "B"], "matrix": [0,-1,0,0, 1,0,0,0, 0,0,1,0]}));
    for (name, y) in [("A", 100.0), ("B", 200.0)] {
        let bounds = world_bounds(&s, name);
        assert!(bounds.min.dist(Vec3::new(-10.0, y, 0.0)) < 1e-6 && bounds.max.dist(Vec3::new(0.0, y + 10.0, 10.0)) < 1e-6, "{name}: {bounds:?}");
    }
    assert_eq!(s.undo.len(), undo + 1);
}

/// A turn with no `origin` on a body in a placed component keeps its old default, the
/// component's own origin, with or without an axis; `origin: [0, 0, 0]` asks for the world
/// origin instead. The component here is only shifted 100 mm along X.
#[test]
fn a_turn_with_no_pivot_keeps_the_components_origin_in_a_placed_component() {
    use cad_values::Vec3;
    let about_component = (Vec3::new(90.0, 0.0, 0.0), Vec3::new(100.0, 10.0, 10.0));
    let about_world = (Vec3::new(-10.0, 100.0, 0.0), Vec3::new(0.0, 110.0, 10.0));
    for (extra, (min, max)) in [
        (json!({}), about_component),
        (json!({"axis": [0, 0, 1]}), about_component),
        (json!({"origin": [0, 0, 0]}), about_world),
        (json!({"origin": [0, 0, 0], "axis": [0, 0, 1]}), about_world),
    ] {
        let mut s = Session::default();
        let component = run(&mut s, "component.create", json!({"name": "Offset", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        run(&mut s, "occurrence.move", json!({"occurrence": component["occurrence"], "translate": [100, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let mut turn = extra.clone();
        turn["bodies"] = json!(["Cube"]);
        turn["angle"] = json!("90 deg");
        run(&mut s, "solid.move", turn);
        let bounds = world_bounds(&s, "Cube");
        assert!(bounds.min.dist(min) < 1e-6 && bounds.max.dist(max) < 1e-6, "{extra}: {bounds:?}");
    }
}

/// A turn with no `axis` on a body in a turned component keeps its old default, the
/// component's own Z: the plate stood up by +90° about X has its Z along world −Y.
#[test]
fn a_turn_with_no_axis_keeps_the_components_z_in_a_turned_component() {
    use cad_values::Vec3;
    let mut s = Session::default();
    placed_plate(&mut s, "Plate", 0.0, 90.0);
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "angle": "90 deg"}));
    // A quarter turn about −Y through the origin: (x, z) → (−z, x). About world Z it would
    // lie at x −30..0, y 0..20 instead.
    let b = world_bounds(&s, "Plate");
    assert!(b.min.dist(Vec3::new(-8.0, 0.0, 0.0)) < 1e-6 && b.max.dist(Vec3::new(0.0, 30.0, 20.0)) < 1e-6, "{b:?}");
}

/// An origin or a matrix moves each repeated placement of one part alike, in one undo step.
#[test]
fn move_origin_and_matrix_apply_to_each_repeated_placement() {
    use cad_values::Vec3;
    for transform in [json!({"origin": ["50 mm", 0, 0], "angle": "90 deg"}), json!({"matrix": [0,-1,0,50, 1,0,0,-50, 0,0,1,0]})] {
        let mut s = Session::default();
        let (a, b) = twice_placed_blade(&mut s);
        let mut p = transform;
        p["bodies"] = json!([a, b]);
        let undo = s.undo.len();
        let result = run(&mut s, "solid.move", p);
        assert_eq!(result["placements"].as_array().unwrap().len(), 2);
        let a = placed_bounds(&s, &a);
        let b = placed_bounds(&s, &b);
        assert!(a.min.dist(Vec3::new(42.0, -50.0, 0.0)) < 1e-6 && a.max.dist(Vec3::new(50.0, -30.0, 30.0)) < 1e-6, "{a:?}");
        assert!(b.min.dist(Vec3::new(50.0, 50.0, 0.0)) < 1e-6 && b.max.dist(Vec3::new(80.0, 70.0, 8.0)) < 1e-6, "{b:?}");
        assert_eq!(s.undo.len(), undo + 1);
    }
}

/// A ball of radius 12.5 resting on the origin, revolved from a half disc sketched upright on
/// the XZ plane, with a 10 wide slot cut from its top down to z = 15 right through it (walls at
/// x = ±5). The ball's seam ends on the top of the x = +5 wall's arc, so that arc is two edges in
/// the record and its mirror one (#16122).
fn slotted_ball() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "Sketch1", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 25]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [12.5, 12.5], "end": [0, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"name": "Sketch2", "plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [5, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch2", "distance": 15, "operation": "cut"}));
    s
}

#[cfg(feature = "solidcore")]
/// The record edge passing nearest `p`, sampled along its exact curve.
fn record_edge_near(body: &solidcraft_kernel::Body, p: cad_values::Vec3) -> usize {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let off = |e: &solidcraft_kernel::api::record::brep::Edge| {
        let c = solidcraft_kernel::record_curve(e.parameters()).unwrap();
        let [t0, t1] = e.interval;
        (0..=256).filter_map(|k| c.point(t0 + (t1 - t0) * k as f64 / 256.0)).map(|q| q.dist(p)).fold(f64::INFINITY, f64::min)
    };
    let (i, d) = body.record().edges.iter().map(off).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    assert!(d < 0.05, "no edge passes near {p:?} (nearest {i} at {d})");
    i
}

#[cfg(feature = "solidcore")]
/// The reporter's two picks on the slotted ball: one half of the seam-split x = +5 arc and the
/// middle of the whole x = -5 arc. The half is one edge with its other half, the mirror arc
/// alone; rounding either arc from one pick removes the same material.
#[test]
fn a_slot_arc_split_by_a_balls_seam_selects_and_rounds_like_its_mirror() {
    use cad_values::Vec3;
    let half_pick = Vec3::new(5.0, -7.16004021723299, 21.435908825062725);
    let mirror_pick = Vec3::new(-5.0, 0.0, 23.956439237387144);
    let s = slotted_ball();
    let state = s.model.state();
    let ball = state.body("Ball").unwrap();
    let half = record_edge_near(&ball.body, half_pick);
    let other_half = record_edge_near(&ball.body, Vec3::new(5.0, 7.16004021723299, 21.435908825062725));
    assert_ne!(half, other_half, "the seam splits the x = +5 arc in the record");
    let mut both = vec![half, other_half];
    both.sort_unstable();
    assert_eq!(ball.whole_edge(half), both);
    assert_eq!(ball.whole_edge(other_half), both);
    let mirror = record_edge_near(&ball.body, mirror_pick);
    assert_eq!(ball.whole_edge(mirror), vec![mirror]);
    // The rounds guard the leaving direction `whole_edge` now shares with the blend chain walk
    // and the round running on across the seam vertex (#13752), not the grouping above.
    let before = body_volume(&s, "Ball");
    let removed = |pick: Vec3| {
        let mut s = slotted_ball();
        run(&mut s, "solid.fillet", json!({"edges": [[pick.x, pick.y, pick.z]], "radius": 2}));
        let body = s.model.state().body("Ball").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        before - body_volume(&s, "Ball")
    };
    let (plus, minus) = (removed(half_pick), removed(mirror_pick));
    assert!((plus - 89.8218).abs() < 1e-2, "rounding the split arc removes {plus}");
    assert!((plus - minus).abs() < 1e-3, "the split arc's round removes {plus}, its mirror's {minus}");
}

/// A cut To a point on the curved wall of the body it cuts (#11923): the wall runs along the
/// extrusion, so the cut can never reach it, and the point stands for the plane through it, as a
/// point in space does. A 12 mm square on the top of a cylinder (r 20, 25 tall) cut To a point on
/// the wall half way down takes a 12 x 12 x 12.5 slot.
#[test]
fn a_cut_to_a_point_on_a_wall_along_the_cut_stops_at_that_height() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0.0,0.0],"radius":20.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":25.0}));
    let before = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":25.0}));
    run(&mut s, "sketch.rectangle.center", json!({"center":[0.0,0.0],"corner":[6.0,6.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"direction":"negative","distance":"12.5 mm","operation":"cut","profiles":[0],"to":[14.14,14.14,12.5]}));
    let removed = before - volume(&mut s);
    assert!((removed - 12.0 * 12.0 * 12.5).abs() < 1e-3 * 1800.0, "removed {removed} vs 1800");
}

/// A cut To a point on a side wall of a box, from a profile flush with that wall (#7330): the
/// wall runs along the cut and only touches the profile's outline, so the point stands for the
/// plane through it, as it does for a profile inside the wall. The end face of a 10 x 6 x 40 box
/// cut To a point on its side wall 5 up takes a 10 x 6 x 5 slice; a 10 x 4 strip on that face,
/// flush with the end walls and short of the long ones, takes a 10 x 4 x 5 slot.
#[test]
fn a_cut_to_a_point_on_a_wall_flush_with_the_profile_stops_at_that_height() {
    let block = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":10,"width":6,"height":40,"body_name":"B"}));
        s
    };
    let mut s = block();
    run(&mut s, "solid.extrude", json!({"face":[5,3,0],"to":[10,3,5],"operation":"cut"}));
    let removed = 2400.0 - body_volume(&s, "B");
    assert!((removed - 300.0).abs() < 1e-3, "the end face removed {removed} vs 300");
    let mut s = block();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Strip"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0.0,1.0],"p1":[10.0,5.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Strip","to":[10,3,5],"operation":"cut"}));
    let removed = 2400.0 - body_volume(&s, "B");
    assert!((removed - 200.0).abs() < 1e-3, "the strip removed {removed} vs 200");
}

/// The same for a round wall flush with the profile (#7330), where the wall's samples and the
/// outline's only meet within their tolerances: the end face of a cylinder (r 5, 40 tall) cut To
/// a point on its side 5 up takes a disc 5 thick, and a ring (r 5 to 8) round a post of r 5 under
/// a plate at z 10, extruded To a point on the post at z 2, ends at z 2 instead of at the plate.
#[test]
fn a_cut_to_a_point_on_a_round_wall_flush_with_the_profile_stops_at_that_height() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base":[0,0,0],"axis":[0,0,1],"radius":5,"height":40,"body_name":"B"}));
    let before = body_volume(&s, "B");
    run(&mut s, "solid.extrude", json!({"face":[0,0,0],"to":[5,0,5],"operation":"cut"}));
    let removed = before - body_volume(&s, "B");
    let disc = std::f64::consts::PI * 25.0 * 5.0;
    assert!((removed - disc).abs() < 1e-3 * disc, "the end face removed {removed} vs {disc}");
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base":[0,0,0],"axis":[0,0,1],"radius":5,"height":40,"body_name":"Post"}));
    run(&mut s, "solid.box", json!({"corner":[-10,-10,10],"length":20,"width":20,"height":2,"body_name":"Plate"}));
    run(&mut s, "solid.combine", json!({"target":"Post","tools":["Plate"],"operation":"join"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0.0,0.0],"radius":8.0}));
    run(&mut s, "sketch.circle.center", json!({"center":[0.0,0.0],"radius":5.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Ring","to":[5,0,2],"body_name":"W"}));
    let v = body_volume(&s, "W");
    let ring = std::f64::consts::PI * (64.0 - 25.0) * 2.0;
    assert!((v - ring).abs() < 1e-3 * ring, "the ring made {v}: ended at z 2 is {ring}, trimmed to the body is {}", ring * 5.0);
}

/// A wall that crosses the profile still meets it when it passes through two of its corners or
/// runs along its outline for part of the way (#7330). A 10 x 10 post under a plate at z 10: a
/// diamond with two corners on the post's wall at x 10, extruded To a point on that wall at z 2,
/// is trimmed to the body (its half outside the post from z 0 to the plate, 9 x 10) and does
/// not end at z 2 (18 x 2); so is an L along that wall from y 6 to 10 and across the post from
/// y 2 to 6 (24 x 10, not 36 x 2).
#[test]
fn a_wall_through_two_corners_or_partly_along_the_profile_still_crosses_it() {
    let extruded = |outline: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":10,"width":10,"height":40,"body_name":"Post"}));
        run(&mut s, "solid.box", json!({"corner":[-10,-10,10],"length":30,"width":30,"height":2,"body_name":"Plate"}));
        run(&mut s, "solid.combine", json!({"target":"Post","tools":["Plate"],"operation":"join"}));
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"P"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"P","to":[10,5,2],"body_name":"W"}));
        body_volume(&s, "W")
    };
    let diamond = extruded(json!([[10, 2], [13, 5], [10, 8], [7, 5]]));
    assert!((diamond - 90.0).abs() < 1e-3, "the diamond made {diamond}: trimmed to the body is 90, ended at z 2 is 36");
    let ell = extruded(json!([[7, 2], [13, 2], [13, 10], [10, 10], [10, 6], [7, 6]]));
    assert!((ell - 240.0).abs() < 1e-3, "the L made {ell}: trimmed to the body is 240, ended at z 2 is 72");
}

/// #11923 keeps main's trim where the wall crosses the profile, even a profile too narrow to hold
/// a vertex of the wall's mesh: a 0.05 mm slot from x 18 to 22 at y 3 crosses a post (r 20, axis
/// Z) under a plate at z 10. Extruded To a point on the post's wall at z 2, the tool is trimmed
/// to the body, the piece outside the post from z 0 to the plate, not ended at z 2.
#[test]
fn a_narrow_profile_across_a_wall_along_the_extrusion_keeps_the_trim_to_the_body() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base":[0,0,0],"axis":[0,0,1],"radius":20,"height":40,"body_name":"Post"}));
    run(&mut s, "solid.box", json!({"corner":[-30,-30,10],"length":60,"width":60,"height":2,"body_name":"Plate"}));
    run(&mut s, "solid.combine", json!({"target":"Post","tools":["Plate"],"operation":"join"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[18.0,2.975],"p1":[22.0,3.025]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Slot","to":[20,0,2],"body_name":"W"}));
    let outside = (22.0 - (20.0f64 * 20.0 - 9.0).sqrt()) * 0.05;
    let v = body_volume(&s, "W");
    assert!(
        (v - outside * 10.0).abs() < 0.02 * outside * 10.0,
        "volume {v}: trimmed to the body is {}, ended at z 2 is {}",
        outside * 10.0,
        0.2 * 2.0
    );
}

/// The same trim for a slot thinner than the margin the wall must keep from the outline to count
/// as inside (#7330): a 0.01 mm slot from x 18 to 22 at y 3 across the post (r 20, axis Z) under
/// the plate at z 10, extruded To a point on the post's wall at z 2, is still trimmed to the body,
/// the piece outside the post from z 0 to the plate, not ended at z 2.
#[test]
fn a_profile_thinner_than_the_outline_margin_across_a_wall_keeps_the_trim_to_the_body() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base":[0,0,0],"axis":[0,0,1],"radius":20,"height":40,"body_name":"Post"}));
    run(&mut s, "solid.box", json!({"corner":[-30,-30,10],"length":60,"width":60,"height":2,"body_name":"Plate"}));
    run(&mut s, "solid.combine", json!({"target":"Post","tools":["Plate"],"operation":"join"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[18.0,2.995],"p1":[22.0,3.005]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Slot","to":[20,0,2],"body_name":"W"}));
    let outside = (22.0 - (20.0f64 * 20.0 - 9.0).sqrt()) * 0.01;
    let v = body_volume(&s, "W");
    assert!(
        (v - outside * 10.0).abs() < 0.02 * outside * 10.0,
        "volume {v}: trimmed to the body is {}, ended at z 2 is {}",
        outside * 10.0,
        0.04 * 2.0
    );
}

/// #19532: a dome on a box top adds two thirds of its base times its height, and it is kept when
/// the design is saved and read back.
#[test]
fn a_dome_on_a_box_top_adds_two_thirds_of_its_base_times_its_height_and_survives_a_save() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Stock"}));
    run(&mut s, "solid.dome", json!({"face":[5,5,10],"height":5,"name":"Cap"}));
    let want = 1000.0 + 2.0 / 3.0 * 100.0 * 5.0;
    assert!((body_volume(&s, "Stock") - want).abs() < 1e-3, "{}", body_volume(&s, "Stock"));
    assert!(s.model.results.iter().all(|f| f.error.is_none()), "{:?}", s.model.results);
    let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
    loaded.refresh();
    assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{:?}", loaded.model.results);
    assert!((body_volume(&loaded, "Stock") - want).abs() < 1e-3, "{}", body_volume(&loaded, "Stock"));
}

/// `dome-lens-cut-in-half-0.69.0.sc`, saved by the 0.69.0 release CLI: a lens of two arcs of half
/// chord `c` and rise `s`, its tips rounded `f`, 2 high, with a dome of `h` on it, then everything
/// at x > 0 cut away. The outline's arcs and rounds are pieces with different end weights, which
/// 0.69.0 joined into a slightly wrong curve (#35633), so it saved 57.1096 mm³ with nothing said.
///
/// The outline's area `a`: each arc has radius `r = (c² + s²) / 2s` about a point `d = r - s` off
/// the chord, and each round's centre is `x = √((r - f)² - d²)` along it, `p = asin(x / (r - f))`
/// off the arc's middle, so `a = 2 (r² p - x d + f² (π/2 - p))`. With the dome, two thirds of
/// `a h`, that is `a (2 + 2h/3)`, and the cut leaves half of it by symmetry.
///
/// The design opens as saved, and the rebuild that follows shows the right one. No note says so:
/// the saved lens's edges have a tolerance of 0.058 mm, which times its area of 88 mm² allows more
/// than the 0.19 mm³ between the two, so the open takes them for the same shape.
#[test]
fn a_dome_on_a_rounded_lens_saved_by_0_69_0_gets_its_volume_and_keeps_the_cut_after_it() {
    let (c, s, f, h) = (4.8493239593574735_f64, 1.8356183921335658_f64, 0.64_f64, 4.139_f64);
    let r = (c * c + s * s) / (2.0 * s);
    let d = r - s;
    let x = ((r - f) * (r - f) - d * d).sqrt();
    let p = (x / (r - f)).det_asin();
    let a = 2.0 * (r * r * p - x * d + f * f * (std::f64::consts::FRAC_PI_2 - p));
    let want = 0.5 * a * (2.0 + 2.0 * h / 3.0);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/dome-lens-cut-in-half-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = 57.10958015106798;
    assert!(rel(volume(&mut opened), saved) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    let errors: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "the dome and the cut after it build: {errors:?}");
    let now = volume(&mut opened);
    assert!(rel(now, want) < 1e-9, "rebuilt: {now} vs {want}");
    let bodies = &opened.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].body.validity().is_empty());
}

/// #19532: the dome's face is the box top whatever the box's height is, so changing the height
/// parameter rebuilds the dome on the new top.
#[test]
fn a_dome_follows_its_face_when_the_box_height_parameter_changes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"box_h","expression":"10 mm"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":"box_h","body_name":"Stock"}));
    run(&mut s, "solid.dome", json!({"face":[5,5,10],"height":5}));
    run(&mut s, "parameters.change", json!({"name":"box_h","expression":"20 mm"}));
    assert!(s.model.results.iter().all(|f| f.error.is_none()), "{:?}", s.model.results);
    let want = 10.0 * 10.0 * 20.0 + 2.0 / 3.0 * 100.0 * 5.0;
    assert!((body_volume(&s, "Stock") - want).abs() < 1e-3, "{}", body_volume(&s, "Stock"));
}

/// #19532: every refusal of a dome comes back as the command's error, and the design stays as it
/// was.
#[test]
fn every_dome_refusal_is_a_command_error_and_changes_nothing() {
    let box_cases = [
        (json!({"face":[5,5,10],"height":0}), "the height must be positive"),
        (json!({"face":[5,5,10],"height":-2}), "the height must be positive"),
        (json!({"face":[5,5,10],"height":5,"shape":"spherical"}), "a spherical dome needs a circular face"),
        (json!({"face":[5,5,10],"height":5,"reverse":true}), "not supported yet"),
        (json!({"face":[5,5,10],"height":5,"shape":"cone"}), "unknown shape `cone`"),
        (json!({"height":5}), "`face` must be a point"),
    ];
    for (params, message) in box_cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Stock"}));
        let e = s.execute("solid.dome", &params);
        assert!(e.as_ref().is_err_and(|e| e.to_string().contains(message)), "{params}: {e:?}");
        assert!((body_volume(&s, "Stock") - 1000.0).abs() < 1e-6, "{params}");
    }
    let mut ball = Session::default();
    run(&mut ball, "solid.sphere", json!({"radius":5,"center":[0,0,0],"operation":"new","body_name":"Ball"}));
    let e = ball.execute("solid.dome", &json!({"face":[0,0,5],"height":2}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("the face is not planar")), "{e:?}");
    assert!(ball.model.results.iter().all(|f| f.error.is_none()), "{:?}", ball.model.results);
}

/// #25861: doming one face of a cylinder or box leaves every other flat face attachable for
/// `body.print_face` and `sketch.create`, and keeps a print face set before the dome alive.
#[test]
fn a_dome_keeps_other_flat_faces_attachable_for_print_face_and_sketch() {
    // 1. Cylinder domed on its bottom: top face accepts both print_face and an attached sketch.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"name":"Foot","body_name":"Foot","base":[0,0,0],"diameter":26,"height":14,"operation":"new_body"}));
    run(&mut s, "solid.dome", json!({"name":"Dome","body":"Foot","face":[0,0,0],"height":3}));
    run(&mut s, "body.print_face", json!({"body":"Foot","point":[8,5,14]}));
    run(&mut s, "sketch.create", json!({"name":"Top","plane":{"face":[8,5,14]}}));
    run(&mut s, "sketch.finish", json!({}));

    // 2. Print face set on the top face BEFORE doming the bottom stays live (not lost).
    let mut pre = Session::default();
    run(&mut pre, "solid.cylinder", json!({"name":"Foot","body_name":"Foot","base":[0,0,0],"diameter":26,"height":14,"operation":"new_body"}));
    run(&mut pre, "body.print_face", json!({"body":"Foot","point":[8,5,14]}));
    run(&mut pre, "solid.dome", json!({"name":"Dome","body":"Foot","face":[0,0,0],"height":3}));
    let pf = run(&mut pre, "body.print_faces", json!({"bodies":["Foot"]}));
    assert_eq!(pf["bodies"][0]["status"], "set", "{pf}");
    assert_eq!(pf["all_set"], true, "{pf}");

    // 3. Print face set on the domed face itself BEFORE doming becomes lost cleanly.
    let mut on_domed = Session::default();
    run(&mut on_domed, "solid.cylinder", json!({"name":"Foot","body_name":"Foot","base":[0,0,0],"diameter":26,"height":14,"operation":"new_body"}));
    run(&mut on_domed, "body.print_face", json!({"body":"Foot","point":[0,0,0]}));
    run(&mut on_domed, "solid.dome", json!({"name":"Dome","body":"Foot","face":[0,0,0],"height":3}));
    let pf_lost = run(&mut on_domed, "body.print_faces", json!({"bodies":["Foot"]}));
    assert_eq!(pf_lost["bodies"][0]["status"], "lost", "{pf_lost}");

    // 4. Box domed on its bottom: both the top face and a side face accept print_face and sketch.
    let mut bx = Session::default();
    run(&mut bx, "solid.box", json!({"name":"Box","body_name":"Box","length":40,"width":30,"height":20,"operation":"new_body"}));
    run(&mut bx, "solid.dome", json!({"name":"Dome","body":"Box","face":[20,15,0],"height":4}));
    run(&mut bx, "body.print_face", json!({"body":"Box","point":[20,15,20]}));
    run(&mut bx, "body.print_face", json!({"body":"Box","point":[20,0,10]}));
    run(&mut bx, "sketch.create", json!({"name":"Side","plane":{"face":[20,0,10]}}));
    run(&mut bx, "sketch.finish", json!({}));
}

/// A 3° draft on a pocket wall whose vertical corners carry 4 mm rounds drafts the wall with the
/// rounds following, or refuses and says what to do; never a bare kernel status. With sharp
/// corners it builds; with the rounds it is "SMLib failed (status 1001)" today
/// ([T-97](https://tickets.solidcraft.io/t/97), #17592).
#[test]
fn a_draft_on_a_pocket_wall_beside_rounds_never_fails_with_a_bare_status() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 90, "width": 70, "height": 50, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 36, "corner": [20, 20, 14], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 20, 35], [70, 20, 35], [70, 50, 35], [20, 50, 35]], "radius": 4}));
    let draft = json!({"faces": [[45, 20, 35]], "angle": "3 deg", "neutral": {"origin": [0, 0, 14], "normal": [0, 0, 1]}});
    match s.execute("solid.draft", &draft) {
        Ok(_) => {
            let state = s.model.state();
            let b = &state.body("Block").unwrap().body;
            assert!(b.validity().is_empty(), "{:?}", b.validity());
        }
        Err(e) => assert!(!e.to_string().contains("status 1001"), "{e}"),
    }
}

/// #22809 (#18541): the side of an extruded closed spline outline drafted 3° about the bottom,
/// pulled up, narrows toward the top: the section at height z is the outline moved inward by
/// d = z tan 3°. The signed area inside a smooth closed curve moved inward by d is
/// A(d) = A0 - L d + pi d^2 for any such curve (Green's theorem on C + d N with C' = T, N' = -k T
/// and a total turning of 2 pi), and here d stays below the outline's least radius of curvature,
/// so it is the section's area: V = A0 H - L tan 3° H^2 / 2 + pi tan^2 3° H^3 / 3, with A0 and L
/// read off the undrafted extrusion (V0 = A0 H, its area 2 A0 + L H). The issue's outline gives
/// 36140.077 mm³. Still the three faces. It was refused: "a drafted face is neither a plane nor
/// a cone or cylinder".
#[test]
fn a_spline_sides_draft_narrows_each_section_by_its_inward_offset() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    let outline = [[30.0, 0.0], [20.0, 15.0], [0.0, 20.0], [-20.0, 15.0], [-30.0, 0.0], [-20.0, -15.0], [0.0, -20.0], [20.0, -15.0]];
    run(&mut s, "sketch.spline.fit_point", json!({"points": outline, "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    let h = 20.0_f64;
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": h, "operation": "new", "body_name": "Part"}));
    let before = solidcraft_kernel::measure(&s.model.state().body("Part").unwrap().body).unwrap();
    let a0 = before.volume / h;
    let l = (before.area - 2.0 * a0) / h;
    let t = 3.0_f64.to_radians().det_tan();
    let expected = a0 * h - l * t * h * h / 2.0 + std::f64::consts::PI * t * t * h * h * h / 3.0;
    assert!((expected - 36140.077).abs() < 1e-3, "{expected}");
    run(&mut s, "solid.draft", json!({"faces": [[30, 0, 10]], "angle": "3 deg", "neutral": "XY", "body": "Part"}));
    let after = solidcraft_kernel::measure(&s.model.state().body("Part").unwrap().body).unwrap();
    assert!((after.volume - expected).abs() <= 1e-6 * expected, "{} vs {expected}", after.volume);
    assert_eq!((after.shells, after.merged.faces), (1, 3));
}

/// #26774: the issue's plate, a closed spline outline extruded 1, with two R0.24 x 0.48 bosses on
/// its top whose sides come within 1e-5 of each other; its side drafted 3° about XY, leaning in.
/// The plate is the closed form of the test above at h = 1, A0 and L read off the undrafted
/// extrusion, and the bosses stand as they were (2 pi r^2 hb). The issue's numbers give
/// 160507.272948 mm³. It was refused: the body built failed its check.
#[test]
fn a_spline_plates_side_drafts_under_two_bosses_that_nearly_touch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    let outline = [[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [0.0, -110.0], [329.0, -65.7]];
    run(&mut s, "sketch.spline.fit_point", json!({"points": outline, "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    let h = 1.0_f64;
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": h, "operation": "new", "body_name": "Part"}));
    let before = solidcraft_kernel::measure(&s.model.state().body("Part").unwrap().body).unwrap();
    let a0 = before.volume / h;
    let l = (before.area - 2.0 * a0) / h;
    let (r, hb) = (0.24_f64, 0.48_f64);
    for y in [-0.240005, 0.240005] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": r, "height": hb, "base": [300.0, y, 1.0], "axis": "Z", "operation": "join", "targets": ["Part"]}),
        );
    }
    let t = 3.0_f64.to_radians().det_tan();
    let expected = a0 * h - l * t * h * h / 2.0 + std::f64::consts::PI * t * t * h * h * h / 3.0 + 2.0 * std::f64::consts::PI * r * r * hb;
    assert!((expected - 160507.272948).abs() < 1e-5, "{expected}");
    run(&mut s, "solid.draft", json!({"faces": [[0.0, -110.0, 0.5]], "angle": "3 deg", "neutral": "XY"}));
    let got = body_volume(&s, "Part");
    assert!((got - expected).abs() <= 1e-9 * expected, "{got} vs {expected}");
}

/// #22803: a cylinder R 20 x 60 whose top edge is rounded 2, its side drafted 3° about its circle
/// on XY, leaning in. The round follows the drafted side, as if the side had been drafted first
/// and the edge rounded after. With t = tan 3°, q = sqrt(1 + t^2): the round's centre circle is
/// at z = 58, rho_c = 20 - 58 t - 2 q; it meets the side at z_s = 58 + 2 t / q, radius
/// rho_s = 20 - t z_s; the frustum below z_s is pi z_s (400 + 20 rho_s + rho_s^2) / 3 and the cap
/// above it pi times the integral of (rho_c + sqrt(4 - u^2))^2 for u from 2 t / q to 2. It was
/// refused: how far the round extends to meet the drafted side "has no certified bound".
#[test]
fn a_cylinders_side_drafts_under_its_rounded_top_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, -20, 60]], "radius": 2}));
    run(&mut s, "solid.draft", json!({"faces": [[0, -20, 30]], "angle": "3 deg", "neutral": "XY"}));
    let t = 3.0_f64.to_radians().det_tan();
    let q = (1.0 + t * t).sqrt();
    let rho_c = 20.0 - 58.0 * t - 2.0 * q;
    let (z_s, a) = (58.0 + 2.0 * t / q, 2.0 * t / q);
    let rho_s = 20.0 - t * z_s;
    let frustum = std::f64::consts::PI * z_s * (400.0 + 20.0 * rho_s + rho_s * rho_s) / 3.0;
    let f = |u: f64| rho_c * rho_c * u + rho_c * (u * (4.0 - u * u).sqrt() + 4.0 * (u / 2.0).det_asin()) + 4.0 * u - u * u * u / 3.0;
    let want = frustum + std::f64::consts::PI * (f(2.0) - f(a));
    assert!((want - 64086.644031).abs() < 1e-5, "closed form {want}");
    let got = body_volume(&s, "Part");
    assert!((got - want).abs() < 1e-9 * want, "{got} {want}");
}

/// Body `name` is one sound shell with these face, edge and vertex counts and these kinds of
/// surface, pieces of one surface counted once.
fn assert_sound_shell(s: &Session, name: &str, counts: [usize; 3], kinds: &[(&str, usize)]) {
    let state = s.model.state();
    let b = &state.body(name).unwrap().body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let m = solidcraft_kernel::measure(b).unwrap();
    assert_eq!(m.shells, 1);
    assert_eq!([m.merged.faces, m.merged.edges, m.merged.vertices], counts);
    let got: Vec<(&str, usize)> = m.merged.face_types.iter().map(|(kind, n)| (kind.as_str(), *n)).collect();
    assert_eq!(got, kinds);
}

/// #18805, item S1767 of the public stress corpus: a cylinder R 1.5 x 4 with two touching 0.36
/// square bosses on its top near the rim, one 0.36 high and one 0.36002, its side drafted 3°
/// about XY, leaning in. The top's radius comes in to r = 1.5 - 4 tan 3° = 1.2904, under both
/// bosses (x from 1.02 to 1.38), and they stand as they were: V = pi 4 (1.5^2 + 1.5 r + r^2) / 3 +
/// 0.36^2 (0.36 + 0.36002). Faces: the side, bottom and top, the bosses' four walls (the ones
/// in line are one face), two tops and the step between them, and one underside past the rim.
/// Edges: the bottom circle, the seam, the rim in 3 (cut by the two crossings and the seam), the
/// bosses' foot in 6 (its two sides that cross the rim in 2 each), 4 upright, 6 round the tops
/// and 4 round the step. Vertices: 2 on the seam, the 2 crossings, 4 on the foot and 8 above. It
/// was refused: "the body built is not a manifold solid, as its input was".
#[test]
fn a_cylinders_side_drafts_under_two_touching_bosses_of_different_heights() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 1.5, "height": 4, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}));
    for (y, height) in [(-0.18, 0.36), (0.18, 0.36002)] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 0.36, "width": 0.36, "height": height, "corner": [1.02, y, 4], "operation": "join", "targets": ["Part"]}),
        );
    }
    run(&mut s, "solid.draft", json!({"faces": [[-1.5, 0, 2]], "angle": "3 deg", "neutral": "XY", "body": "Part"}));
    let r = 1.5 - 4.0 * 3.0_f64.to_radians().det_tan();
    let want = std::f64::consts::PI * 4.0 * (1.5 * 1.5 + 1.5 * r + r * r) / 3.0 + 0.36 * 0.36 * (0.36 + 0.36002);
    assert!((want - 24.600272254413).abs() < 1e-11, "closed form {want}");
    let got = body_volume(&s, "Part");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
    assert_sound_shell(&s, "Part", [11, 25, 16], &[("cone", 1), ("plane", 10)]);
}

/// #18805, item S8075 of the public stress corpus: a cylinder R 600 x 2400 with three blind holes
/// R 60 x 480 in its top at (-480, -180), (-480, 0) and (-480, 180), its side drafted 3° about
/// XY, leaning in. The side's radius r(z) = 600 - z tan 3° is 499.4 at the holes' floors and
/// 474.2 at the top, so it cuts every hole open over its whole depth: V is the frustum less the
/// integral over z from 1920 to 2400 of the overlap of the disc r(z) with each hole's disc (the
/// lens of two circles d apart), by Gauss's 5 points on 10 slices (50 and 400 slices give the
/// same double). Faces: the side, bottom and top, and each hole's wall and floor. Edges: the
/// bottom circle, the seam, the rim in 4 (three gaps and the seam) and 5 per hole (its wall
/// against the top, the floor and twice the side, and the floor against the side). Vertices: 2 on
/// the seam and 4 per hole. A hole's wall no longer closes on itself, so its two pieces count as
/// one face without a seam. It was refused: "its offset's loops cross".
#[test]
fn a_cylinders_side_drafts_through_three_blind_holes_and_opens_them() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 600, "height": 2400, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}));
    for y in [-180, 0, 180] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 60, "height": 480, "base": [-480, y, 1920], "axis": "Z", "operation": "cut", "targets": ["Part"]}),
        );
    }
    run(&mut s, "solid.draft", json!({"faces": [[600, 0, 1200]], "angle": "3 deg", "neutral": "XY", "body": "Part"}));
    let t = 3.0_f64.to_radians().det_tan();
    let lens = |r: f64, d: f64| {
        let kite = ((r + 60.0 - d) * (d + r - 60.0) * (d - r + 60.0) * (d + r + 60.0)).sqrt() / 2.0;
        let side = r * r * ((d * d + r * r - 3600.0) / (2.0 * d * r)).det_acos();
        side + 3600.0 * ((d * d + 3600.0 - r * r) / (120.0 * d)).det_acos() - kite
    };
    let removed = |z: f64| lens(600.0 - z * t, 480.0) + 2.0 * lens(600.0 - z * t, 480.0_f64.det_hypot(180.0));
    let half = 24.0;
    let holes: f64 = (0..10)
        .map(|i| {
            let mid = 1920.0 + half * f64::from(2 * i + 1);
            let pair = |x: f64| removed(mid - half * x) + removed(mid + half * x);
            let (inner, outer) = (pair(0.538_469_310_105_683_1), pair(0.906_179_845_938_664));
            half * (0.568_888_888_888_888_9 * removed(mid) + 0.478_628_670_499_366_5 * inner + 0.236_926_885_056_189_1 * outer)
        })
        .sum();
    let r = 600.0 - 2400.0 * t;
    let want = std::f64::consts::PI * 2400.0 * (360_000.0 + 600.0 * r + r * r) / 3.0 - holes;
    assert!((want - 2_179_581_419.176_456).abs() < 1e-4, "quadrature {want}");
    let got = body_volume(&s, "Part");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
    assert_sound_shell(&s, "Part", [9, 21, 14], &[("cone", 1), ("cylinder", 3), ("plane", 5)]);
}

/// #22807: drafting an Ø20 x 100 mm cylinder by 6° about XY closes the cone to a point at
/// z = 10 / tan(6°) ≈ 95.14 mm < 100 mm. The refusal explains that the cone would close within
/// the face instead of saying "not supported yet: SMLib draft for this geometry", and leaves the
/// body unchanged.
#[test]
fn a_cylinder_drafted_until_it_closes_is_refused_with_the_reason() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 100, "body_name": "Pin"}));
    let shape = |s: &Session| {
        let state = s.model.state();
        let b = &state.body("Pin").unwrap().body;
        [b.shell_count(), b.face_count(), b.edge_count(), b.vertex_count()]
    };
    let (before, volume) = (shape(&s), body_volume(&s, "Pin"));
    let draft = json!({"faces": [[10, 0, 50]], "angle": "6 deg", "neutral": "XY", "body": "Pin"});
    let e = s.execute("solid.draft", &draft).unwrap_err().to_string();
    assert!(e.contains("a drafted cone would close within the face"), "{e}");
    assert!(!e.contains("not supported yet"), "{e}");
    assert!(!e.contains("for this geometry"), "{e}");
    assert_eq!(shape(&s), before);
    assert_eq!(body_volume(&s, "Pin"), volume);
}

#[test]
fn draft_invalid_neutral_errors_name_neutral() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    for neutral in [json!(null), json!(1.5), json!("MissingPlane"), json!("Box1"), json!({"origin": [0, 0, 0]})] {
        let err = s.execute("solid.draft", &json!({"faces": [[0, 10, 10]], "angle": 3, "neutral": neutral})).unwrap_err().to_string();
        assert!(err.contains("`neutral`"), "neutral={neutral}: {err}");
        assert!(!err.contains("`plane`"), "neutral={neutral}: {err}");
    }
}

/// A draft angle of 0, however it is written, tilts nothing: it is refused naming the angles a
/// draft takes, as 90° is, instead of SMLib's "invalid argument for SMLib". The smallest angle
/// either side of 0 still drafts the 20 mm block's side wall.
#[test]
fn a_draft_angle_of_zero_is_refused_naming_the_angles_a_draft_takes() {
    for angle in [json!(0), json!("0 deg"), json!("-0 deg"), json!("5 deg - 5 deg"), json!("90 deg")] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        let err = s.execute("solid.draft", &json!({"faces": [[0, 10, 10]], "angle": angle, "neutral": "XY"})).unwrap_err().to_string();
        assert!(err.contains("draft angle must be between −90° and 90°, and not 0°"), "angle={angle}: {err}");
        assert!(!err.contains("SMLib"), "angle={angle}: {err}");
        assert!((body_volume(&s, "Block") - 8000.0).abs() < 1e-9, "angle={angle}: {}", body_volume(&s, "Block"));
    }
    for angle in ["0.0001 deg", "-0.0001 deg"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.draft", json!({"faces": [[0, 10, 10]], "angle": angle, "neutral": "XY"}));
        // The wall at x 0 leans 1.7e-6 mm per mm over its 20 mm: 0.007 mm3 in or out.
        assert!((body_volume(&s, "Block") - 8000.0).abs() > 1e-3, "angle={angle}: {}", body_volume(&s, "Block"));
    }
}

/// #36557: the 30° tangents touch the cylinder at z = 15, 5√3 mm either side of centre.
/// At z = 0 they are 10√3 mm either side. The section is a trapezoid of area 225√3
/// plus the circular segment above it (120° sector less the triangle of area 25√3).
#[test]
fn tangent_draft_fills_both_undercuts_of_a_horizontal_cylinder() {
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    run(&mut s, "parameters.add", json!({"name":"slope","expression":"30 deg"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 10], "axis": "X", "body_name": "Roll"}));
    run(&mut s, "solid.draft", json!({"faces": [[10, 10, 10]], "angle": "slope", "neutral": "XY", "tangent": true}));
    let want = 20.0 * (200.0 * 3.0_f64.sqrt() + 100.0 * std::f64::consts::PI / 3.0);
    let got = body_volume(&s, "Roll");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");

    // At zero the lower half becomes a rectangle, the upper half stays a semicircle.
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut again, "parameters.change", json!({"name":"slope","expression":"0 deg"}));
    let want = 20.0 * (200.0 + 50.0 * std::f64::consts::PI);
    let got = body_volume(&again, "Roll");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// At 0° the reflect line is the equator. Pulling down from XY leaves the lower hemisphere
/// and fills the space above it to a cylinder one radius tall.
#[test]
fn tangent_draft_accepts_zero_and_a_pull_opposite_the_plane_normal() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, -10], "body_name": "Ball"}));
    run(&mut s, "solid.draft", json!({"faces": [[0, 10, -10]], "angle": 0, "neutral": "XY", "pull": [0, 0, -1], "tangent": true}));
    let want = 5000.0 * std::f64::consts::PI / 3.0;
    let got = body_volume(&s, "Ball");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// The mid-plane cuts the ring in half. Both flanks add a tangent triangle less
/// a sector. The centroid of the symmetric section still travels 2π times the major radius.
#[test]
fn tangent_draft_keeps_the_other_side_of_a_ring() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.torus", json!({"major": 20, "minor": 5, "body_name": "Ring"}));
    run(&mut s, "solid.draft", json!({"faces": [[0, 25, 0]], "angle": "30 deg", "neutral": "XY", "tangent": true}));
    let want = 40.0 * PI * 25.0 * (PI + 1.0 / 3.0_f64.sqrt() - PI / 6.0);
    let got = body_volume(&s, "Ring");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

#[test]
fn tangent_draft_rejects_an_axial_cylinder_without_tilting_it() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Roll"}));
    let before = s.doc.to_json();
    let result = s.execute("solid.draft", &json!({"faces": [[0,10,10]], "angle": "5 deg", "neutral": "XY", "tangent": true}));
    let error = result.unwrap_err().to_string();
    assert!(error.contains("across the cylinder"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn tangent_draft_refuses_bad_angles_and_pull_directions_before_adding_a_feature() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 10], "body_name": "Ball"}));
    let before = (s.doc.features.len(), body_volume(&s, "Ball"));
    for (key, value) in [("angle", json!("-1 deg")), ("angle", json!(90)), ("pull", json!([0, 0, 0])), ("pull", json!([1, 0, 1]))] {
        let mut p = json!({"faces": [[0, 10, 10]], "angle": 5, "neutral": "XY", "tangent": true});
        p[key] = value;
        let error = s.execute("solid.draft", &p).unwrap_err().to_string();
        assert!(error.contains(&format!("`{key}`")), "{p}: {error}");
        assert_eq!((s.doc.features.len(), body_volume(&s, "Ball")), before);
    }
}

/// #1126: the short flat wall of a teardrop outline drafted past the angle where its bottom edge
/// closes ends in a point where its two sides meet, as the report expects. The outline is a circle
/// of radius 20 and its two tangents from (0, 40), cut by the wall at y = 40 - h, h = 5 sqrt(3)
/// (the wall 10 wide); the prism is 36 high and the wall is drafted 15 deg about its top, so with
/// t = tan 15 deg = 2 - sqrt(3) the bottom edge closes at the depth h / t < 36. The outline's area
/// is the 240 deg sector, 800 pi / 3, and the tangents' kite, 400 sqrt(3), less the triangle beyond
/// the wall, h^2 / sqrt(3) = 25 sqrt(3). At the depth d the draft adds (h^2 - (h - d t)^2) / sqrt(3)
/// down to d = h / t and the whole triangle below it: (h^2 / sqrt(3)) (36 - h / (3 t)) =
/// 900 sqrt(3) - 125 / t in all. Still 6 faces, 12 edges and 8 vertices: the sides meet along a new
/// edge on x = 0, y = 40 where the wall's bottom edge was. It was refused as an edge that vanishes.
#[test]
fn a_draft_past_where_a_short_walls_sides_meet_ends_the_wall_in_a_point() {
    let r3 = 3.0_f64.sqrt();
    let (wall, tangent) = (40.0 - 5.0 * r3, 10.0 * r3);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Teardrop"}));
    run(&mut s, "sketch.line", json!({"points": [[tangent, 10.0], [5.0, wall], [-5.0, wall], [-tangent, 10.0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-tangent, 10.0], "through": [0, -20], "end": [tangent, 10.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Teardrop", "distance": 36, "operation": "new", "body_name": "Drop"}));
    let outline = 375.0 * r3 + 800.0 * std::f64::consts::PI / 3.0;
    assert!((body_volume(&s, "Drop") - 36.0 * outline).abs() < 1e-6 * 36.0 * outline, "{}", body_volume(&s, "Drop"));
    let draft = json!({"body": "Drop", "faces": [[0, wall, 18]], "angle": "15 deg", "neutral": {"origin": [0, 0, 36], "normal": [0, 0, 1]}, "pull": [0, 0, 1]});
    run(&mut s, "solid.draft", draft);
    let drafted = 36.0 * outline + 900.0 * r3 - 125.0 / (2.0 - r3);
    assert!((body_volume(&s, "Drop") - drafted).abs() < 1e-6 * drafted, "{} against {drafted}", body_volume(&s, "Drop"));
    let state = s.model.state();
    let b = &state.body("Drop").unwrap().body;
    assert_eq!([b.shell_count(), b.face_count(), b.edge_count(), b.vertex_count()], [1, 6, 12, 8]);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// #30176: a block's four sides drafted in about the bottom at atan 0.8 (38.6598... deg) lean in
/// 0.8 per unit of height. On a 40 × 40 × 25 block they meet in one point at the top, so the
/// top closes to nothing and the block becomes a pyramid, 40² × 25 / 3 = 13333.333333333 with
/// 5 faces, 8 edges and 5 vertices. Each edge of the top is cut by both its neighbours only at
/// the apex, so none was mated: the top kept its old loop, and the sides' edges that closed
/// at the apex were refused as edges that vanish. On a 60 × 40 block the sides meet in a ridge
/// 20 long instead (the top's long edges mate, its short ones close): 40 × 20 × 25 / 2
/// (the prism under the ridge) + 40² × 25 / 3 (the two half pyramids) = 23333.333333333,
/// which built before.
#[test]
fn a_draft_whose_sides_meet_in_a_point_at_the_top_makes_a_pyramid() {
    let angle = format!("{} deg", cad_geom::det::atan(0.8).to_degrees());
    for (length, want, counts) in
        [(40.0, 40.0 * 40.0 * 25.0 / 3.0, [1, 5, 8, 5]), (60.0, 40.0 * 20.0 * 25.0 / 2.0 + 40.0 * 40.0 * 25.0 / 3.0, [1, 5, 9, 6])]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": length, "width": 40, "height": 25, "corner": [0, 0, 0], "body_name": "Block"}));
        let sides = [[0.0, 20.0, 12.5], [length, 20.0, 12.5], [length / 2.0, 0.0, 12.5], [length / 2.0, 40.0, 12.5]];
        let draft =
            json!({"body": "Block", "faces": sides, "angle": angle, "neutral": {"origin": [0, 0, 0], "normal": [0, 0, 1]}, "pull": [0, 0, 1]});
        s.execute("solid.draft", &draft).unwrap_or_else(|e| panic!("{length} long: {e}"));
        let v = body_volume(&s, "Block");
        assert!((v - want).abs() < 1e-9 * want, "{length} long: {v} against {want}");
        let state = s.model.state();
        let b = &state.body("Block").unwrap().body;
        assert_eq!([b.shell_count(), b.face_count(), b.edge_count(), b.vertex_count()], counts, "{length} long");
        assert!(b.validity().is_empty(), "{length} long: {:?}", b.validity());
    }
}

/// #25712: drafting walls extruded from a slot sketch whose semicircular arc ends sit ~1e-11 mm
/// off their circles (ordinary sketch-solver rounding) must succeed instead of failing
/// `AnalyticSupport::build`.
#[test]
fn draft_accepts_slot_walls_from_near_semicircular_sketch_arcs() {
    let mut s = Session::default();
    run(
        &mut s,
        "timeline.add",
        json!({
            "feature": {
                "id": 1,
                "name": "Slot",
                "type": "sketch",
                "plane": {"name": "XY", "type": "origin"},
                "sketch": {
                    "curves": [
                        {"a": 1, "b": 2, "id": "l1", "type": "line"},
                        {"a": 2, "b": 3, "c": 5, "id": "a1", "type": "arc"},
                        {"a": 3, "b": 4, "id": "l2", "type": "line"},
                        {"a": 4, "b": 1, "c": 6, "id": "a2", "type": "arc"}
                    ],
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0, 0]},
                        {"id": "p1", "pos": [5, -10]},
                        {"id": "p2", "pos": [5, 10]},
                        {"id": "p3", "pos": [-4.999999999993383, 9.99999999998583]},
                        {"id": "p4", "pos": [-4.999999999988708, -10.00000000002003]},
                        {"id": "a1.center", "pos": [0, 10]},
                        {"id": "a2.center", "pos": [0, -10]}
                    ],
                    "constraints": [],
                    "counters": {"a": 2, "k": 0, "l": 2, "p": 4}
                }
            }
        }),
    );
    run(
        &mut s,
        "timeline.add",
        json!({
            "feature": {
                "id": 2,
                "name": "Pad",
                "type": "extrude",
                "sketch": 1,
                "operation": "new_body",
                "profiles": {"type": "all"},
                "extent": {"convention": "total_distance", "direction": "symmetric", "distance": "8"},
                "body_names": ["Pad"]
            }
        }),
    );
    run(
        &mut s,
        "solid.draft",
        json!({
            "faces": [[5, 0, 0], [-5, 0, 0], [0, 15, 0], [0, -15, 0]],
            "angle": "1 deg",
            "neutral": {"origin": [0, 0, -4], "normal": [0, 0, 1]}
        }),
    );
    let (h, r, l, t) = (8.0_f64, 5.0_f64, 20.0_f64, 1.0_f64.to_radians().det_tan());
    let want = 2.0 * l * h * (r - 0.5 * h * t) + std::f64::consts::PI * h * (r * r - r * h * t + h * h * t * t / 3.0);
    let vol = body_volume(&s, "Pad");
    assert!((vol - want).abs() < 1e-3, "got {vol}, want {want}");
    let state = s.model.state();
    let b = &state.body("Pad").unwrap().body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// #7794: every side wall of an extruded outline of four conic arcs joined tangent drafted
/// 5 deg about the mid-height plane (each wall a B-spline net beside the next, tangent to it
/// along their shared edge, as the outline of a text glyph is). The conics run between the
/// midpoints of a square's sides, 10 from its centre, with the square's corners as apexes and
/// rho 1/2, so each is a parabola: the region between its chord and arc is 2/3 of the triangle
/// of the chord and the apex, 50, and the outline's area 200 + 4 (100 / 3) = 1000 / 3.
/// A wall section at height z lies at the distance d = -t (z - 1.5) from the outline, t =
/// tan 5 deg, and the offset of a smooth closed outline (every join tangent, total turn 2 pi)
/// by d has the area A0 + P d + pi d^2. The volume is the integral of that over the height:
/// the first-order term cancels on the neutral plane, leaving 3 A0 + pi t^2 3^3 / 12.
#[test]
fn a_draft_on_every_wall_of_a_tangent_conic_outline_changes_the_volume_by_its_second_order_term() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Glyph"}));
    let arcs = [([10, 0], [10, 10], [0, 10]), ([0, 10], [-10, 10], [-10, 0]), ([-10, 0], [-10, -10], [0, -10]), ([0, -10], [10, -10], [10, 0])];
    for (start, apex, end) in arcs {
        run(&mut s, "sketch.conic", json!({"start": start, "apex": apex, "end": end, "rho": 0.5, "connect": false}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Glyph", "distance": 3, "operation": "new", "body_name": "Glyph"}));
    let area = 1000.0 / 3.0;
    assert!((body_volume(&s, "Glyph") - 3.0 * area).abs() < 1e-5 * 3.0 * area, "{}", body_volume(&s, "Glyph"));
    let faces = json!([[7.5, 7.5, 1.5], [-7.5, 7.5, 1.5], [-7.5, -7.5, 1.5], [7.5, -7.5, 1.5]]);
    run(&mut s, "solid.draft", json!({"body": "Glyph", "faces": faces, "angle": "5 deg", "neutral": {"origin": [0, 0, 1.5], "normal": [0, 0, 1]}}));
    let t = 5.0_f64.to_radians().det_tan();
    let want = 3.0 * area + std::f64::consts::PI * t * t * 27.0 / 12.0;
    let vol = body_volume(&s, "Glyph");
    assert!((vol - want).abs() < 5e-3, "got {vol}, want {want}");
    let state = s.model.state();
    let b = &state.body("Glyph").unwrap().body;
    assert_eq!([b.shell_count(), b.face_count()], [1, 6]);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// #7794: two drafted B-spline walls that cross at sharp corners, as the tip of a glyph's tail:
/// the parabolas from (-10, 0) to (10, 0) with apexes (0, 10) and (0, -10), extruded 3 and
/// drafted 5 deg about mid height. The two turn pi between them and the two corners pi/2
/// each. A section at height z is the outline offset by d = -t (z - 1.5), t = tan 5 deg, whose
/// area is A0 + P d + c d^2: a smooth piece of total turn phi adds phi d^2 / 2 and a corner of
/// turn a adds d^2 tan(a / 2), so c = pi/2 + 2 tan(pi/4). The first-order term cancels over the
/// height, and the volume is 3 A0 + 9/4 c t^2 to fourth order in t, with A0 = 2 (2/3) 100.
#[test]
fn a_draft_on_two_conic_walls_crossing_at_corners_changes_the_volume_by_its_second_order_term() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lens"}));
    for (start, apex, end) in [([-10, 0], [0, 10], [10, 0]), ([10, 0], [0, -10], [-10, 0])] {
        run(&mut s, "sketch.conic", json!({"start": start, "apex": apex, "end": end, "rho": 0.5, "connect": false}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Lens", "distance": 3, "operation": "new", "body_name": "Lens"}));
    let area = 400.0 / 3.0;
    assert!((body_volume(&s, "Lens") - 3.0 * area).abs() < 1e-5 * 3.0 * area, "{}", body_volume(&s, "Lens"));
    let faces = json!([[0, 5, 1.5], [0, -5, 1.5]]);
    run(&mut s, "solid.draft", json!({"body": "Lens", "faces": faces, "angle": "5 deg", "neutral": {"origin": [0, 0, 1.5], "normal": [0, 0, 1]}}));
    let t = 5.0_f64.to_radians().det_tan();
    let want = 3.0 * area + 2.25 * (0.5 * std::f64::consts::PI + 2.0) * t * t;
    let vol = body_volume(&s, "Lens");
    assert!((vol - want).abs() < 5e-3, "got {vol}, want {want}");
    let state = s.model.state();
    let b = &state.body("Lens").unwrap().body;
    assert_eq!([b.shell_count(), b.face_count()], [1, 4]);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// #26102: a bracket with a base, end wall, triangular gusset, and R 4 root rounds where the
/// gusset meets the base and wall must draft 1.5° about `XY` (both with only the base root
/// round and with both root rounds, matching the exact `#26102` script).
#[test]
fn draft_gusset_bracket_with_root_rounds_builds_all_cases() {
    let build = |with_wall_round: bool| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "mm"}));
        run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 10, "center": [0, 0, 5], "body_name": "Bracket", "name": "Base"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 80, "height": 80, "center": [-55, 0, 50], "operation": "join", "targets": ["Bracket"], "name": "Wall"}),
        );
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "GussetSk"}));
        run(&mut s, "sketch.line", json!({"points": [[-50, -10], [20, -10], [-50, -80], [-50, -10]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 8, "direction": "symmetric", "operation": "join", "targets": ["Bracket"], "name": "Gusset"}));
        let edges = if with_wall_round { json!([[-15, 4, 10], [-50, 4, 45]]) } else { json!([[-15, 4, 10]]) };
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 4, "name": "Roots"}));
        let mut faces = vec![
            json!([60.0, -35.311288741492746, 4.688711258507252]),
            json!([-60.0, 15.207972893961475, 24.79202710603852]),
            json!([-50.0, -25.311949558383805, 70.67579561603945]),
            json!([-48.15573727407082, -40.0, 4.906054257389988]),
            json!([-48.15573727407083, 40.0, 4.906054257389988]),
            json!([-42.91834193541149, 3.999999999999999, 68.56021930587399]),
            json!([-29.497474683058325, -3.9999999999999996, 30.50252531694167]),
        ];
        if with_wall_round {
            faces.insert(0, json!([-48.12767324411501, 4.612817311351938, 12.758350058057346]));
        }
        run(
            &mut s,
            "solid.draft",
            json!({
                "faces": faces,
                "angle": "1.5 deg",
                "neutral": "XY",
                "pull": [0, 0, 1],
                "body": "Bracket"
            }),
        );
        let state = s.model.state();
        let body = &state.body("Bracket").unwrap().body;
        assert!(body.validity().is_empty(), "with_wall_round={with_wall_round}: {:?}", body.validity());
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Bracket"]}));
        let b = &m["bodies"][0];
        assert_eq!(b["closed"], json!(true));
        (b["faces"].as_u64().unwrap(), b["volume_mm3"].as_f64().unwrap())
    };

    let (faces_base, vol_base) = build(false);
    assert_eq!(faces_base, 12, "base-root-only face count");
    assert!(vol_base > 157_000.0 && vol_base < 158_000.0, "base-root-only volume {vol_base}");

    let (faces_both, vol_both) = build(true);
    assert_eq!(faces_both, 13, "both-root-rounds face count");
    assert!((vol_both - 157_677.486_297).abs() < 1e-4, "both-root-rounds volume {vol_both}");
}

#[test]
fn fillet_between_drafted_plane_and_drafted_cylinder() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 50, "height": 16, "base": [0, -8, 0], "axis": "Y", "body_name": "Part"}));
    run(
        &mut s,
        "timeline.add",
        json!({
            "feature": {
                "id": 10,
                "name": "WebSketch",
                "type": "sketch",
                "plane": {"name": "XZ", "type": "origin"},
                "sketch": {
                    "curves": [
                        {"id": "l1", "type": "line", "a": 1, "b": 2},
                        {"id": "l2", "type": "line", "a": 2, "b": 3},
                        {"id": "l3", "type": "line", "a": 3, "b": 4},
                        {"id": "l4", "type": "line", "a": 4, "b": 1}
                    ],
                    "points": [
                        {"fixed": true, "id": "origin", "pos": [0, 0]},
                        {"id": "p1", "pos": [0, -30]},
                        {"id": "p2", "pos": [30, -30]},
                        {"id": "p3", "pos": [10, -100]},
                        {"id": "p4", "pos": [0, -100]}
                    ],
                    "constraints": [],
                    "counters": {"a": 0, "k": 0, "l": 4, "p": 4}
                }
            }
        }),
    );
    run(
        &mut s,
        "timeline.add",
        json!({
            "feature": {
                "id": 11,
                "name": "Web",
                "type": "extrude",
                "sketch": 10,
                "operation": "join",
                "targets": ["Part"],
                "profiles": {"type": "all"},
                "extent": {"convention": "total_distance", "direction": "symmetric", "distance": "3.2"}
            }
        }),
    );
    run(
        &mut s,
        "solid.draft",
        json!({
            "faces": [[35.14, 1.92, 35.57], [26.02, 0.04, 43.93]],
            "angle": "1.5 deg",
            "neutral": {"origin": [0, -8, 0], "normal": [0, 1, 0]}
        }),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[26.45, 0, 42.43]], "radius": 5}));
    let state = s.model.state();
    let b = &state.body("Part").unwrap().body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

#[test]
fn draft_boss_merging_into_curved_pocket_wall_builds_exact_volume() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [-20, -20, 0], "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 15, "base": [0, 0, 0], "axis": "Z", "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [8, 0, 5], "axis": "Z", "operation": "join", "targets": ["Part"]}));
    run(
        &mut s,
        "solid.draft",
        json!({
            "faces": [[20, 0, 10], [-20, 0, 10], [0, 20, 10], [0, -20, 10], [-10, 0, 10], [5, 0, 10]],
            "angle": "1.5 deg",
            "neutral": "XY",
            "pull": [0, 0, 1]
        }),
    );
    // Exact integral of block frustum - pocket frustum + intersection of R(z) = 10 + z tan(1.5°)
    // and r(z) = 3 - z tan(1.5°) at distance 8 over z ∈ [5, 15].
    let want = 26_493.286_092_146_118;
    let vol = body_volume(&s, "Part");
    assert!((vol - want).abs() < 1e-3, "got {vol}, want {want}");
    let state = s.model.state();
    let b = &state.body("Part").unwrap().body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

#[test]
fn draft_on_extruded_hollow_rectangle_keeps_the_open_section() {
    // Refs #5643: sketch a hollow rectangle, extrude, then draft an outside wall 45°.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [50, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [48, 48]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": 1, "distance": 40}));
    run(&mut s, "solid.extrude", json!({"sketch": 2, "distance": 40, "operation": "cut"}));
    run(
        &mut s,
        "solid.draft",
        json!({
            "faces": [[50, 25, 20]], "angle": "45 deg",
            "neutral": {"origin": [0, 0, 40], "normal": [0, 0, 1]}
        }),
    );
    // The unchanged opening is 46 × 46 × 40. The wall moves outward by
    // 40 mm at the bottom, adding a triangular prism of 40 × 40 / 2 × 50.
    let want = (50.0 * 50.0 - 46.0 * 46.0) * 40.0 + 40.0 * 40.0 / 2.0 * 50.0;
    let volume = body_volume(&s, "Body1");
    assert!((volume - want).abs() < 1e-3, "got {volume}, want {want}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Body1").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
}

#[test]
fn issue_33018_draft_cutting_shallowly_into_hole_on_shifted_block() {
    // Refs #33018: 60000 x 40000 x 25000 block with a through-hole of radius 5000,
    // end face drafted inward by atan(0.2) so at the top it cuts shallowly into the hole.
    // Closed-form volume: block (6e13) - draft wedge (2.5e12) - hole (625e9 * pi),
    // with the <= 0.02 mm grazing overlap contributing under 0.1 mm^3.
    let want = 57_500_000_000_000.0 - 625_000_000_000.0 * std::f64::consts::PI;
    let cases = [
        ([100_000.0, -200_000.0, 50_000.0], 0.01),
        ([100_000.0, -200_000.0, 50_000.0], 0.001),
        ([100_000.0, -200_000.0, 50_000.0], 0.005),
        ([100_000.0, -200_000.0, 50_000.0], 0.02),
        ([0.0, -200_000.0, 0.0], 0.01),
    ];
    for (corner, cut) in cases {
        let [x0, y0, z0] = corner;
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({
                "length": 60000,
                "width": 40000,
                "height": 25000,
                "corner": corner,
                "operation": "new",
                "name": "A",
                "body_name": "A"
            }),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({
                "radius": 5000,
                "height": 25000,
                "base": [x0 + 50_000.0 + cut, y0 + 20_000.0, z0],
                "axis": [0, 0, 1],
                "operation": "cut",
                "name": "H",
                "targets": ["A"]
            }),
        );
        run(
            &mut s,
            "solid.draft",
            json!({
                "faces": [[x0 + 60_000.0, y0 + 20_000.0, z0 + 12_500.0]],
                "angle": "11.309932474020215 deg",
                "neutral": {"origin": corner, "normal": [0, 0, 1]},
                "pull": [0, 0, 1],
                "body": "A"
            }),
        );
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "corner={corner:?} cut={cut}: {:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "corner={corner:?} cut={cut}");
        let body = &state.body("A").unwrap().body;
        assert_eq!(body.shell_count(), 1, "corner={corner:?} cut={cut}");
        assert!(body.validity().is_empty(), "corner={corner:?} cut={cut}: {:?}", body.validity());
        let volume = body_volume(&s, "A");
        assert!((volume - want).abs() < 1.0, "corner={corner:?} cut={cut}: got {volume}, want {want} (diff {})", volume - want);
    }
}

// ---- Emboss and deboss on any body whose target face is a cylinder or plane patch ----

/// A cylinder r = 10, h = 20 named `Sleeve` with `n` 1 x 1 pockets (5 faces each) cut 3 mm into its top.
fn crowded_cylinder(n: usize) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Sleeve"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pockets"}));
    for i in 0..n {
        let (x, y) = (-4.5 + 3.0 * (i % 4) as f64, -3.0 + 3.0 * (i / 4) as f64);
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, y], "p1": [x + 1.0, y + 1.0]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 3, "direction": "negative", "operation": "cut"}));
    s
}

fn badge_sketch(s: &mut Session, name: &str, rects: &[([f64; 2], [f64; 2])]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": name}));
    for (p0, p1) in rects {
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    }
    run(s, "sketch.finish", json!({}));
}

/// Emboss (or deboss) `Badge` on the wall at +Y of `Sleeve`, check the volume change against the
/// wrapped area times (rr^2 - r^2) / 2r, then undo, redo and a save and reload.
fn check_wrapped_badge(mut s: Session, area: f64) {
    let before = exact_cylinder_volume(&s);
    for (mode, rr) in [("emboss", 11.0_f64), ("deboss", 9.0)] {
        let want = area * (rr * rr - 100.0).abs() / 20.0;
        let sign = if mode == "emboss" { 1.0 } else { -1.0 };
        run(
            &mut s,
            "solid.emboss",
            json!({"sketch": "Badge", "profiles": "all", "face": [0, 10, 7.5], "depth": 1, "mode": mode, "targets": ["Sleeve"]}),
        );
        let now = exact_cylinder_volume(&s);
        assert!((now - before - sign * want).abs() < 0.02, "{mode}: {} vs {}", now - before, sign * want);
        assert_eq!(s.model.state().body("Sleeve").unwrap().body.shell_count(), 1);
        assert!(s.model.state().body("Sleeve").unwrap().body.validity().is_empty());
        let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Default::default() };
        loaded.refresh();
        assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{mode}: {:?}", loaded.model.results);
        assert!((exact_cylinder_volume(&loaded) - now).abs() < 1e-6, "{mode}: reload");
        run(&mut s, "edit.undo", json!({}));
        assert!((exact_cylinder_volume(&s) - before).abs() < 1e-6, "{mode}: undo");
        run(&mut s, "edit.redo", json!({}));
        assert!((exact_cylinder_volume(&s) - now).abs() < 1e-6, "{mode}: redo");
        run(&mut s, "edit.undo", json!({}));
    }
}

#[test]
fn emboss_and_deboss_wrap_onto_a_cylinder_of_fifty_or_more_faces() {
    let mut s = crowded_cylinder(12);
    assert!(s.model.state().body("Sleeve").unwrap().body.face_count() >= 50);
    badge_sketch(&mut s, "Badge", &[([-2.0, 5.0], [2.0, 10.0])]);
    check_wrapped_badge(s, 20.0);
}

#[test]
fn emboss_and_deboss_merge_profiles_that_touch() {
    // Two 2 x 5 rectangles sharing an edge are one 4 x 5 badge.
    let mut s = cylinder_badge();
    badge_sketch(&mut s, "Pair", &[([-2.0, 5.0], [0.0, 10.0]), ([0.0, 5.0], [2.0, 10.0])]);
    for (mode, rr) in [("emboss", 11.0_f64), ("deboss", 9.0)] {
        let mut t = s.scratch();
        let before = exact_cylinder_volume(&t);
        run(
            &mut t,
            "solid.emboss",
            json!({"sketch": "Pair", "profiles": "all", "face": [0, 10, 7.5], "depth": 1, "mode": mode, "targets": ["Sleeve"]}),
        );
        let want = 20.0 * (rr * rr - 100.0).abs() / 20.0;
        assert!(((exact_cylinder_volume(&t) - before).abs() - want).abs() < 0.02, "{mode}: {}", exact_cylinder_volume(&t) - before);
        assert_eq!(t.model.state().body("Sleeve").unwrap().body.shell_count(), 1);
        let mut loaded = Session { doc: solidcraft_doc::Document::from_json(&t.doc.to_json()).unwrap().into(), ..Default::default() };
        loaded.refresh();
        assert!(loaded.model.results.iter().all(|f| f.error.is_none()), "{mode}: {:?}", loaded.model.results);
    }
    // A line splitting one rectangle in two touches too.
    let mut crowded = crowded_cylinder(12);
    badge_sketch(&mut crowded, "Badge", &[([-2.0, 5.0], [0.0, 10.0]), ([0.0, 5.0], [2.0, 10.0])]);
    check_wrapped_badge(crowded, 20.0);
}

#[test]
fn emboss_and_deboss_onto_a_plane_of_a_crowded_body_merge_touching_profiles() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pockets"}));
    for i in 0..12 {
        let (x, y) = (3.0 + 8.0 * (i % 4) as f64, 3.0 + 8.0 * (i / 4) as f64);
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, y], "p1": [x + 1.0, y + 1.0]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 3, "direction": "negative", "operation": "cut"}));
    assert!(s.model.state().body("Plate").unwrap().body.face_count() >= 50);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pair"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5.5, 14], "p1": [7.5, 18]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [7.5, 14], "p1": [9.5, 18]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = volume(&mut s);
    for (mode, sign) in [("emboss", 1.0), ("deboss", -1.0)] {
        run(&mut s, "solid.emboss", json!({"sketch": "Pair", "profiles": "all", "face": [6, 15, 10], "depth": 1, "mode": mode}));
        // 4 x 4 mm touching pair, 1 mm: 16 mm3.
        let v = volume(&mut s);
        assert!((v - before - sign * 16.0).abs() < 1e-4, "{mode}: {}", v - before);
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - before).abs() < 1e-6, "{mode}: undo");
    }
}

#[test]
fn emboss_and_deboss_wrap_onto_a_cylinder_with_a_flat_a_step_or_a_stepped_bore() {
    // Three bodies: a flat cut on the far side, a smaller cylinder joined on top, and
    // a sleeve whose bore steps twice. The wall under the badge is whole in each.
    let mut flat = Session::default();
    run(&mut flat, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Sleeve"}));
    run(&mut flat, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Flat"}));
    run(&mut flat, "sketch.rectangle.two_point", json!({"p0": [8, -12], "p1": [12, 12]}));
    run(&mut flat, "sketch.finish", json!({}));
    run(&mut flat, "solid.extrude", json!({"distance": 30, "operation": "cut"}));
    badge_sketch(&mut flat, "Badge", &[([-2.0, 5.0], [2.0, 10.0])]);
    check_wrapped_badge(flat, 20.0);

    let mut step = cylinder_badge();
    run(&mut step, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Step"}));
    run(&mut step, "sketch.circle.center", json!({"center": [0, 0], "radius": 9}));
    run(&mut step, "sketch.finish", json!({}));
    run(&mut step, "solid.extrude", json!({"distance": 5, "operation": "join"}));
    check_wrapped_badge(step, 20.0);

    let mut bore = Session::default();
    run(&mut bore, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Sleeve"}));
    run(&mut bore, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Bore"}));
    run(&mut bore, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut bore, "sketch.finish", json!({}));
    run(&mut bore, "solid.extrude", json!({"distance": 6, "direction": "negative", "operation": "cut"}));
    run(&mut bore, "sketch.create", json!({"plane": {"origin": [0, 0, 14], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Bore2"}));
    run(&mut bore, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut bore, "sketch.finish", json!({}));
    run(&mut bore, "solid.extrude", json!({"distance": 6, "direction": "negative", "operation": "cut"}));
    badge_sketch(&mut bore, "Badge", &[([-2.0, 5.0], [2.0, 10.0])]);
    check_wrapped_badge(bore, 20.0);
}

/// The plate and the block of the Align picks below (#21331): Plate (z -5..0) with a hole d8
/// through it at (14.5, -1), Block (z 0..10) with a hole d10 through it at (35, 30).
fn drilled_plate_and_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -10, -5], "length": 30, "width": 20, "height": 5, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [14.5, -1, 0], "diameter": 8, "targets": ["Plate"]}));
    run(&mut s, "solid.box", json!({"corner": [25, 20, 0], "length": 60, "width": 40, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [35, 30, 10], "diameter": 10, "targets": ["Block"]}));
    s
}

/// The block's hole rim onto the plate's: each circle faces out of its body's top.
fn rims(flip: bool) -> Value {
    let (from, to) = (json!({"snap": "circle_center", "at": [40, 30, 10]}), json!({"snap": "circle_center", "at": [18.5, -1, 0]}));
    json!({"bodies": ["Block"], "from": from, "to": to, "flip": flip})
}

/// A circle picks a direction, its axis out of its body: two rims meet face to face, and `flip`
/// sets the block flush below the plate instead (#21331).
#[test]
fn align_circle_centres_meet_and_flip() {
    for (flip, lo, hi) in [(false, [-35.5, -11., 0.], [24.5, 29., 10.]), (true, [4.5, -11., -10.], [64.5, 29., 0.])] {
        let mut s = drilled_plate_and_block();
        run(&mut s, "solid.align", rims(flip));
        assert_bounds(&mut s, "Block", lo, hi);
    }
}

/// Two bare points face no way: without `flip` they are a plain move, as before; `flip` is
/// refused with what to pick instead of doing nothing (#21331).
#[test]
fn align_bare_points_refuse_a_flip() {
    let mut s = drilled_plate_and_block();
    let p = json!({"bodies": ["Block"], "from": [35, 30, 10], "to": [14.5, -1, 0]});
    let mut flipped = p.clone();
    flipped["flip"] = json!(true);
    let e = s.execute("solid.align", &flipped);
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains(super::FLIP_NEEDS)), "{e:?}");
    run(&mut s, "solid.align", p);
    assert_bounds(&mut s, "Block", [4.5, -11., -10.], [64.5, 29., 0.]);
}

/// A face and a circle mate as two faces do; a side that faces no way (a vertex) keeps the
/// bodies' turn, and `flip` turns them half round about an axis square to the other side's way (#21331).
#[test]
fn align_faces_and_circles_mix() {
    let aligned = |p: Value| {
        let mut s = drilled_plate_and_block();
        run(&mut s, "solid.align", p);
        s
    };
    let circle = json!({"snap": "circle_center", "at": [40, 30, 10]});
    let mut s = aligned(json!({"bodies": ["Block"], "from": circle, "to_face": [14.5, 5, 0]}));
    assert_bounds(&mut s, "Block", [-15., 20., 0.], [45., 60., 10.]);
    let plate_rim = json!({"snap": "circle_center", "at": [18.5, -1, 0]});
    let mut s = aligned(json!({"bodies": ["Block"], "from": {"snap": "face_center", "at": [50, 20, 5]}, "to": plate_rim}));
    assert_bounds(&mut s, "Block", [-15.5, -6., 0.], [44.5, 4., 40.]);
    let corner = json!({"snap": "vertex", "at": [25, 20, 0]});
    let mut s = aligned(json!({"bodies": ["Block"], "from": corner, "to": plate_rim}));
    assert_bounds(&mut s, "Block", [14.5, -1., 0.], [74.5, 39., 10.]);
    let mut s = aligned(json!({"bodies": ["Block"], "from": corner, "to": plate_rim, "flip": true}));
    assert_bounds(&mut s, "Block", [-45.5, -1., -10.], [14.5, 39., 0.]);
}

/// `{snap: circle_center}` finds a bore drilled by Hole from a pick on its rim, at its centre
/// and on its wall (the nearer rim), and faces out of the plate there (#21331).
#[test]
fn align_snaps_to_the_centre_of_a_drilled_bore() {
    for (at, z) in [([18.5, -1., 0.], 0.), ([14.5, -1., 0.], 0.), ([14.5, 3., 0.], 0.), ([18.5, -1., -1.], 0.), ([18.5, -1., -4.], -5.)] {
        let mut s = drilled_plate_and_block();
        run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        let to = json!({"snap": "circle_center", "at": at});
        run(&mut s, "solid.align", json!({"bodies": ["Cube"], "from": {"snap": "vertex", "at": [100, 0, 0]}, "to": to, "flip": true}));
        assert_bounds(&mut s, "Cube", [4.5, -1., z - 10.], [14.5, 9., z]);
    }
}

/// `timeline.edit` of a circle-centre Align (#21331): `flip` turns the block over; a new `from`
/// faces as its own pick does (the block's bottom rim faces down, so the block meets the plate
/// without turning), never as the old one did; two bare points move plainly and refuse a flip.
#[test]
fn align_edits_take_the_ways_of_their_new_picks() {
    let mut s = drilled_plate_and_block();
    let id = run(&mut s, "solid.align", rims(false))["feature"].clone();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"flip": true}}));
    assert_bounds(&mut s, "Block", [4.5, -11., -10.], [64.5, 29., 0.]);
    let bottom = json!({"snap": "circle_center", "at": [40, 30, 0]});
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"from": bottom, "flip": false}}));
    assert_bounds(&mut s, "Block", [4.5, -11., 0.], [64.5, 29., 10.]);
    let points = json!({"from": [35, 30, 10], "to": [14.5, -1, 0], "flip": true});
    let e = s.execute("timeline.edit", &json!({"feature": id, "set": points}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("flip needs")), "{e:?}");
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"from": [35, 30, 10], "to": [14.5, -1, 0], "flip": false}}));
    assert_bounds(&mut s, "Block", [4.5, -11., -10.], [64.5, 29., 0.]);
}

/// A design saved with an Align of two bare points (no stored ways) reopens as it was, flip
/// true or false: a plain move, as it always evaluated (#21331).
#[test]
fn a_saved_align_of_two_points_reopens_unchanged() {
    fn align_of(v: &mut Value) -> Option<&mut serde_json::Map<String, Value>> {
        if matches!(v, Value::Object(o) if o.contains_key("bodies") && o.contains_key("from") && o.contains_key("to")) {
            return v.as_object_mut();
        }
        match v {
            Value::Object(o) => o.values_mut().find_map(align_of),
            Value::Array(a) => a.iter_mut().find_map(align_of),
            _ => None,
        }
    }
    let mut s = drilled_plate_and_block();
    run(&mut s, "solid.align", json!({"bodies": ["Block"], "from": [35, 30, 10], "to": [14.5, -1, 0]}));
    for flip in [false, true] {
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let align = align_of(&mut saved).expect("the Align");
        assert!(!align.contains_key("from_normal") && !align.contains_key("to_normal"), "{align:?}");
        align.insert("flip".into(), json!(flip));
        let mut reopened = Session { doc: solidcraft_doc::format::read(&saved.to_string()).unwrap().into(), ..Default::default() };
        reopened.refresh();
        assert_bounds(&mut reopened, "Block", [4.5, -11., -10.], [64.5, 29., 0.]);
    }
}

/// Box C, 10 a side at (50, 0, 20), and the plane Tilt: XY turned by the parameter `tilt` about
/// X (#21331).
fn box_and_tilted_plane(tilt: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 20], "body_name": "C"}));
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": tilt}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "tilt", "name": "Tilt"}));
    s
}

/// Box C lies where it lies in `fresh`, and has not turned (it is still 10 a side along x, y and z).
fn assert_moved_as(s: &mut Session, fresh: &mut Session, turned: bool) {
    let (lo, hi) = bounds(fresh, "C");
    assert_bounds(s, "C", lo, hi);
    let square = (0..3).all(|i| (hi[i] - lo[i] - 10.0).abs() < 1e-6);
    assert!(turned || square, "C turned: {lo:?}..{hi:?}");
}

/// The bottom centre of box C, a bare point, onto a plane: the box moves along the plane's normal
/// and does not turn, also when `timeline.edit` sets a tilted plane; with `flip` it turns over
/// half round, against the plane it is set on now, as a new Align onto that plane does (#21331).
#[test]
fn align_a_point_onto_an_edited_plane_moves_without_turning() {
    for flip in [false, true] {
        let mut s = box_and_tilted_plane("30 deg");
        let id = run(&mut s, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "XY", "flip": flip}))["feature"].clone();
        let (lo, hi) = if flip { ([50., 0., -10.], [60., 10., 0.]) } else { ([50., 0., 0.], [60., 10., 10.]) };
        assert_bounds(&mut s, "C", lo, hi);
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"to_plane": {"type": "construction", "name": "Tilt"}}}));
        let mut fresh = box_and_tilted_plane("30 deg");
        run(&mut fresh, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt", "flip": flip}));
        assert_moved_as(&mut s, &mut fresh, flip);
    }
}

/// A bare point aligned onto a plane that is tilted later, earlier in the timeline: the box still
/// only moves along the plane's normal, as a new Align onto the tilted plane does (#21331).
#[test]
fn align_a_point_onto_a_plane_tilted_later_moves_without_turning() {
    let mut s = box_and_tilted_plane("0 deg");
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt"}));
    assert_bounds(&mut s, "C", [50., 0., 0.], [60., 10., 10.]);
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "30 deg"}));
    let mut fresh = box_and_tilted_plane("30 deg");
    run(&mut fresh, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt"}));
    assert_moved_as(&mut s, &mut fresh, false);
}

/// The ways the Align of `s` stores for its two sides.
fn align_ways(s: &Session) -> (Option<[f64; 3]>, Option<[f64; 3]>) {
    let way = |n: &Option<solidcraft_doc::Dir>| n.map(|d| d.0.into());
    let ways = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Align { from_normal, to_normal, .. } => Some((way(from_normal), way(to_normal))),
        _ => None,
    });
    ways.expect("an Align")
}

fn assert_way(got: Option<[f64; 3]>, want: [f64; 3]) {
    assert!(got.is_some_and(|n| n.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12)), "{got:?}, want {want:?}");
}

/// The plate and the block, the block's top front edge chamfered 2 (its face at y 20…22, z 8…10).
fn chamfered_block() -> Session {
    let mut s = drilled_plate_and_block();
    run(&mut s, "solid.chamfer", json!({"edges": [[50, 20, 10]], "distance": 2}));
    s
}

/// A face pick faces along its face's exact outward normal (#21331): the block's top beside its
/// hole, the plate's top (kept as the plane the block comes onto), the chamfer's tilted face, also
/// when `timeline.edit` picks it.
#[test]
fn align_face_picks_store_their_exact_normals() {
    let tilted = [0.0, -std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2];
    let up = [0.0, 0.0, 1.0];
    let mut s = chamfered_block();
    let id = run(&mut s, "solid.align", json!({"bodies": ["Block"], "from_face": [50, 50, 10], "to_face": [14.5, 5, 0]}))["feature"].clone();
    let (from, to) = align_ways(&s);
    assert_way(from, up);
    assert_eq!(to, None, "the target face is held as its plane");
    let plane = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Align { to_plane: Some(solidcraft_doc::PlaneRef::Custom { plane }), .. } => Some(*plane),
        _ => None,
    });
    assert_way(plane.map(|p| p.normal().into()), up);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"from_face": [50, 21, 9]}}));
    assert_way(align_ways(&s).0, tilted);
    let mut s = chamfered_block();
    run(&mut s, "solid.align", json!({"bodies": ["Block"], "from_face": [50, 21, 9], "to_face": [14.5, 5, 0]}));
    assert_way(align_ways(&s).0, tilted);
}

/// A face pick or a face centre snap on a face that is not planar (the wall of the block's hole)
/// is refused with what it needs, instead of facing a way the display mesh made up (#21331).
#[test]
fn align_refuses_a_curved_face() {
    let mut s = drilled_plate_and_block();
    let e = s.execute("solid.align", &json!({"bodies": ["Block"], "from_face": [40, 30, 5], "to_face": [14.5, 5, 0]}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("`from_face` must be on a planar face")), "{e:?}");
    let centre = json!({"snap": "face_center", "at": [40, 30, 5]});
    let e = s.execute("solid.align", &json!({"bodies": ["Block"], "from": centre, "to_face": [14.5, 5, 0]}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("face_center snaps to the centre of a planar face")), "{e:?}");
}

/// A bare point flipped onto a plane that is tilted later: the box turns half round about an axis
/// square to the plane's new normal, as a new Align onto the tilted plane does, not from the way
/// the plane faced when the Align was made (#21331).
#[test]
fn align_a_flipped_point_onto_a_plane_tilted_later_turns_against_its_new_normal() {
    let mut s = box_and_tilted_plane("0 deg");
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt", "flip": true}));
    assert_bounds(&mut s, "C", [50., 0., -10.], [60., 10., 0.]);
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "30 deg"}));
    let mut fresh = box_and_tilted_plane("30 deg");
    run(&mut fresh, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt", "flip": true}));
    assert_moved_as(&mut s, &mut fresh, true);
}

/// A bare point flipped onto a plane, the plane tilted, then the flip taken off in the timeline:
/// a plain move along the plane's normal, no turn (#21331).
#[test]
fn align_a_point_unflipped_after_its_plane_tilts_only_moves() {
    let mut s = box_and_tilted_plane("0 deg");
    let id = run(&mut s, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt", "flip": true}))["feature"].clone();
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "30 deg"}));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"flip": false}}));
    let mut fresh = box_and_tilted_plane("30 deg");
    run(&mut fresh, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt"}));
    assert_moved_as(&mut s, &mut fresh, false);
}

/// A session opened from the saved design `json`, evaluated.
fn reopen(json: &str) -> Session {
    let mut s = Session { doc: solidcraft_doc::format::read(json).unwrap().into(), ..Default::default() };
    s.refresh();
    s
}

/// Box C flipped by a bare point onto the plane, saved by a build before this change: its Align
/// stores no ways, and the format is 89, the last before format 90 took this change in. Saved
/// as format 89 with no `format_pending`, whatever changes are pending in this build.
fn legacy_flipped_point_onto_a_plane() -> Session {
    let mut s = box_and_tilted_plane("0 deg");
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt", "flip": true}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let align = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "align").expect("the Align");
    for k in ["from_normal", "to_normal", "flip_moves_only"] {
        align.as_object_mut().unwrap().remove(k);
    }
    saved["format"] = json!(solidcraft_doc::format::format_string(89));
    saved.as_object_mut().unwrap().remove("format_pending");
    reopen(&saved.to_string())
}

/// The Align of `s`: its id and whether it is saved with `flip_moves_only`.
fn align_moves_only(s: &Session) -> (u64, bool) {
    let id = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Align { .. })).expect("an Align").id;
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let align = saved["features"].as_array().unwrap().iter().find(|f| f["type"] == "align").expect("the saved Align");
    (id, align["flip_moves_only"] == json!(true))
}

/// A design saved before flip turned a bare point against a plane reopens as it evaluated then:
/// a plain move (#21331).
#[test]
fn a_saved_flipped_point_onto_a_plane_reopens_as_a_plain_move() {
    let mut reopened = legacy_flipped_point_onto_a_plane();
    assert_bounds(&mut reopened, "C", [50., 0., 0.], [60., 10., 10.]);
}

/// Saved and reopened, a new flipped point onto a plane still turns, its format already holding
/// this change; an older design's Align keeps `flip_moves_only` and its plain move, until
/// `timeline.edit` sets its flip, which clears the flag and turns the box (#21331).
#[test]
fn saved_and_reopened_aligns_onto_a_plane_keep_their_flip() {
    let mut s = box_and_tilted_plane("0 deg");
    run(&mut s, "solid.align", json!({"bodies": ["C"], "from": [55, 5, 20], "to_plane": "Tilt", "flip": true}));
    let mut again = reopen(&s.doc.to_json());
    assert!(!align_moves_only(&again).1);
    assert_bounds(&mut again, "C", [50., 0., -10.], [60., 10., 0.]);
    let old = legacy_flipped_point_onto_a_plane();
    let mut old = reopen(&old.doc.to_json());
    let (id, moves_only) = align_moves_only(&old);
    assert!(moves_only);
    assert_bounds(&mut old, "C", [50., 0., 0.], [60., 10., 10.]);
    run(&mut old, "timeline.edit", json!({"feature": id, "set": {"flip": true}}));
    assert!(!align_moves_only(&old).1);
    assert_bounds(&mut old, "C", [50., 0., -10.], [60., 10., 0.]);
}

/// A face pick on a mesh body is refused as needing a face of a solid body (#21331).
#[test]
fn align_refuses_a_face_of_a_mesh_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-align-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("a mesh body");
    let e = s.execute("solid.align", &json!({"bodies": [mesh], "from_face": [10, 10, 20], "to_plane": "XY"}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("`from_face` must be on a planar face of a solid body")), "{e:?}");
    // A facet of the mesh that moves is no target; a pick off a B-rep face is not taken for a facet.
    let e = s.execute("solid.align", &json!({"bodies": [mesh], "from": [0, 0, 0], "to_face": [10, 10, 20]}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("`to_face` is on a body that moves")), "{e:?}");
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [100, 0, 0], "body_name": "Plate"}));
    let e = s.execute("solid.align", &json!({"bodies": [mesh], "from": [0, 0, 0], "to_face": [110, 10, 5.15]}));
    assert!(e.as_ref().is_err_and(|e| e.to_string().contains("`to_face` must be on a planar face of a solid body")), "{e:?}");
}

/// Boxes `A` (10 x 10 x 10 at the origin) and `B` (the same at (50, 0, 0)), and `Pin`, a
/// cylinder of radius 5 and height 10 standing at (-30, 5, 0).
fn blocks_and_pin() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "B"}));
    run(&mut s, "solid.cylinder", json!({"base": [-30, 5, 0], "radius": 5, "height": 10, "operation": "new", "body_name": "Pin"}));
    s
}

fn align_error(s: &mut Session, p: Value) -> String {
    match s.execute("solid.align", &p) {
        Ok(r) => panic!("{p} was taken: {r}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn align_frame_match_keeps_the_key_and_saved_local_choices() {
    // At the target, X follows +Y. The long side runs from y=10 to y=20,
    // the short side from x=30 to x=26. The older normal-only match keeps X.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"}));
    let mut p = json!({"bodies":["Tab"], "flip":true, "from_frame":{"occurrence":0,"frame":{"origin":[0,0,0],"x":[1,0,0],"z":[0,0,1]}},
                       "to_frame":{"occurrence":0,"frame":{"origin":[30,10,5],"x":[0,1,0],"z":[0,0,1]}}});
    let mut plain = s.scratch();
    run(&mut plain, "solid.align", p.clone());
    assert_bounds(&mut plain, "Tab", [30., 10., 5.], [40., 14., 7.]);
    p["match_axes"] = json!([true, true, true, true, true, true]);
    let mut full = s.scratch();
    run(&mut full, "solid.align", p.clone());
    assert_bounds(&mut full, "Tab", [26., 10., 5.], [30., 20., 7.]);
    // The old reader must reject a frame constraint instead of quietly
    // rebuilding the above tab as a normal-only alignment.
    let saved: Value = serde_json::from_str(&full.doc.to_json()).unwrap();
    let axes = &saved["features"][1]["axes"];
    assert_eq!(axes["match_axes"], p["match_axes"]);
    assert!(serde_json::from_value::<Vec<solidcraft_doc::Dir>>(axes.clone()).is_err());
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&full.doc.to_json()).unwrap());
    assert_bounds(&mut reopened, "Tab", [26., 10., 5.], [30., 20., 7.]);

    // Source X along +Y. X travel alone changes just world Y.
    p["from_frame"]["frame"]["x"] = json!([0, 1, 0]);
    p["to_frame"]["frame"]["x"] = json!([-1, 0, 0]);
    p["match_axes"] = json!([true, false, false, false, false, false]);
    let mut slide = s.scratch();
    run(&mut slide, "solid.align", p.clone());
    assert_bounds(&mut slide, "Tab", [0., 10., 0.], [10., 14., 2.]);
    p["match_axes"] = json!([false, false, false, false, false, true]);
    let mut turn = s.scratch();
    run(&mut turn, "solid.align", p.clone());
    assert_bounds(&mut turn, "Tab", [-4., 0., 0.], [0., 10., 2.]);
    // Put local U along world Z, then turn on U alone. This is the same
    // quarter turn as above even though the two frame normals now lie in XY.
    p["from_frame"]["frame"] = json!({"origin":[0,0,0],"x":[0,0,1],"z":[1,0,0]});
    p["to_frame"]["frame"] = json!({"origin":[30,10,5],"x":[0,0,1],"z":[0,1,0]});
    p["match_axes"] = json!([false, false, false, true, false, false]);
    let mut rolled = s.scratch();
    run(&mut rolled, "solid.align", p.clone());
    assert_bounds(&mut rolled, "Tab", [-4., 0., 0.], [0., 10., 2.]);
    let schema = schemars::schema_for!(crate::schema::align::AlignParams);
    assert_eq!(schema.as_value()["properties"]["match_axes"]["type"], "array");
    for bad in [json!([false, false, false, false, false, false]), json!([true]), json!("x"), Value::Null] {
        p["match_axes"] = bad;
        assert!(s.execute("solid.align", &p).is_err());
    }
    assert_bounds(&mut s, "Tab", [0., 0., 0.], [10., 4., 2.]);
}

#[test]
fn align_frame_match_recomputes_a_linked_turn_and_rejects_parallel_axes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"run","expression":"10 mm"}));
    run(&mut s, "sketch.create", json!({"name":"Guide","plane":"XY"}));
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],["run","10 mm - run"]],"ids":["direction"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"}));
    run(&mut s, "solid.box", json!({"length":6,"width":12,"height":2,"corner":[17,-4,0],"body_name":"Pad"}));
    let p = json!({"bodies":["Tab"],
        "from_frame":{"occurrence":0,"face":[5,2,2],"x":[1,0,0]},
        "to_frame":{"occurrence":0,"face":[20,2,2],"x":{"reference":{"type":"sketch_line","sketch":sketch,"curve":"direction"}}},
        "match_axes":[true,true,true,true,true,true]});
    let top = solidcraft_doc::joints::face_name_at(&s.doc, &s.model.state(), 0, Vec3::new(20., 2., 2.), false).unwrap();
    for bad in [
        json!({"occurrence":0,"frame":{"origin":[20,2,2],"x":[0,0,1],"z":[0,0,1]}}),
        json!({"occurrence":0,"face":[20,2,2],"x":[0,0,1]}),
        json!({"occurrence":0,"face":[20,2,2],"x":top}),
        json!({"occurrence":0,"face":[20,2,2],"x":{"face":[20,2,0]}}),
    ] {
        let mut attempt = p.clone();
        attempt["to_frame"] = bad;
        let error = s.execute("solid.align", &attempt).unwrap_err().to_string();
        assert!(error.contains("direction"), "{error}");
        assert_bounds(&mut s, "Tab", [0., 0., 0.], [10., 4., 2.]);
    }
    run(&mut s, "solid.align", p);
    assert_bounds(&mut s, "Tab", [15., 0., 2.], [25., 4., 4.]);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut reopened, "parameters.change", json!({"name":"run","expression":"0 mm"}));
    assert_bounds(&mut reopened, "Tab", [18., -3., 2.], [22., 7., 4.]);
}

/// The start of the move is on the bodies that move: a face or snap picked on another body is
/// refused, naming it; a typed point is a coordinate, wherever it lies.
#[test]
fn align_refuses_a_start_on_a_body_that_stays() {
    let mut s = blocks_and_pin();
    for from in [json!({"from_face": [5, 5, 10]}), json!({"from": {"snap": "vertex", "at": [0.2, 0, 0]}})] {
        let mut p = json!({"bodies": ["B"], "to": [0, 0, 100]});
        p.as_object_mut().into_iter().for_each(|o| o.extend(from.as_object().cloned().unwrap_or_default()));
        let e = align_error(&mut s, p);
        assert!(e.contains("`A`") && e.contains("not moved"), "{from}: {e}");
    }
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from": [10, 10, 10], "to": [0, 0, 100]}));
}

/// A face or snap target on the bodies that move is refused as a frame on them is; a typed point
/// is a coordinate, wherever it lies.
#[test]
fn align_refuses_a_target_on_a_body_that_moves() {
    let mut s = blocks_and_pin();
    for to in [json!({"to_face": [55, 5, 10]}), json!({"to": {"snap": "face_center", "at": [55, 5, 10]}})] {
        let mut p = json!({"bodies": ["B"], "from_face": [55, 5, 0]});
        p.as_object_mut().into_iter().for_each(|o| o.extend(to.as_object().cloned().unwrap_or_default()));
        let e = align_error(&mut s, p);
        assert!(e.contains("is on a body that moves") && e.contains("use `to_frame` for a sketch"), "{to}: {e}");
    }
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from": [50, 0, 0], "to": [50, 0, 5]}));
    assert_bounds(&mut s, "B", [50., 0., 5.], [60., 10., 15.]);
    // A snap where B touches a body that stays is on that body.
    run(&mut s, "solid.box", json!({"corner": [50, 0, 15], "length": 10, "width": 10, "height": 10, "body_name": "C"}));
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from": [50, 0, 5], "to": {"snap": "vertex", "at": [60, 10, 15]}}));
    assert_bounds(&mut s, "B", [60., 10., 15.], [70., 20., 25.]);
}

/// Box `B` (10 x 10 x 10) standing on box `C` (20 x 10 x 10 at the origin), `B` made first.
fn block_on_slab() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 10, "width": 10, "height": 10, "body_name": "B"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "C"}));
    s
}

/// A target picked where the moved `B` touches `C` is `C`'s top, facing up, though `B` comes
/// first: `B`'s top is laid on it, `B` turned over and standing on `C`.
#[test]
fn align_takes_a_target_face_on_a_body_that_stays_where_a_moved_one_touches_it() {
    let mut s = block_on_slab();
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_face": [5, 5, 20], "to_face": [5, 5, 10]}));
    assert_bounds(&mut s, "B", [0., 0., 10.], [10., 10., 20.]);
}

/// A face centre target there is the centre of `C`'s top.
#[test]
fn align_snaps_a_target_face_centre_on_a_body_that_stays_where_a_moved_one_touches_it() {
    let mut s = block_on_slab();
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_face": [5, 5, 20], "to": {"snap": "face_center", "at": [5, 5, 10]}}));
    assert_bounds(&mut s, "B", [5., 0., 10.], [15., 10., 20.]);
}

/// A start picked where the moved `B` touches `A`, which stays and comes first, is `B`'s bottom,
/// facing down: `B` already lies in the plane of `D`'s top the way up it was, so it stays (picked
/// as its top it would turn over).
#[test]
fn align_takes_a_start_face_on_a_moved_body_where_one_that_stays_touches_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 10, "width": 10, "height": 10, "body_name": "B"}));
    run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "D"}));
    run(&mut s, "solid.align", json!({"bodies": ["B"], "from_face": [5, 5, 10], "to_face": [55, 5, 10]}));
    assert_bounds(&mut s, "B", [0., 0., 10.], [10., 10., 20.]);
}

/// A body listed twice is refused, not moved twice.
#[test]
fn align_refuses_a_body_listed_twice() {
    let mut s = blocks_and_pin();
    let e = align_error(&mut s, json!({"bodies": ["B", "B"], "from": [50, 0, 0], "to": [0, 0, 100]}));
    assert!(e.contains("`B`") && e.contains("twice"), "{e}");
}

/// A face side is a planar face: a pick on a round face is refused.
#[test]
fn align_refuses_a_round_face() {
    let mut s = blocks_and_pin();
    let e = align_error(&mut s, json!({"bodies": ["Pin"], "from_face": [-25, 5, 5], "to_face": [5, 5, 10]}));
    assert!(e.contains("`from_face`") && e.contains("planar"), "{e}");
    let e = align_error(&mut s, json!({"bodies": ["B"], "from_face": [55, 5, 0], "to_face": [-25, 5, 5]}));
    assert!(e.contains("`to_face`") && e.contains("planar"), "{e}");
}

/// An unknown snap kind and a point too far out are refused, saying what is wanted.
#[test]
fn align_refuses_an_unknown_snap_and_a_point_too_far_out() {
    let mut s = blocks_and_pin();
    let e = align_error(&mut s, json!({"bodies": ["B"], "from": {"snap": "corner", "at": [50, 0, 0]}, "to": [0, 0, 0]}));
    assert!(e.contains("`from.snap` must be vertex, edge_mid, face_center, circle_center"), "{e}");
    for (p, key) in [
        (json!({"bodies": ["B"], "from": [50, 0, 0], "to": [1e300, 0, 0]}), "`to`"),
        (json!({"bodies": ["B"], "from": {"snap": "vertex", "at": [0, -1e12, 0]}, "to": [0, 0, 0]}), "`from`"),
    ] {
        let e = align_error(&mut s, p);
        assert!(e.contains(key) && e.contains("within 1e9 mm"), "{e}");
    }
}

/// A target face stands for its plane (#21331): face to face turns the cube to meet the slab's top
/// and moves it only along the slab's normal, keeping where it is across it, whatever point on the
/// slab was picked; so does a vertex onto a face (no turn). A re-pick of `to_face` in
/// `timeline.edit` reads the same, and a re-pick of a point there lands on it.
#[test]
fn align_onto_a_face_moves_only_along_its_normal() {
    let setup = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 10, "body_name": "Slab"}));
        run(&mut s, "solid.box", json!({"corner": [60, 20, 40], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        s
    };
    for to in [[5.0, 5.0, 10.0], [90.0, 80.0, 10.0]] {
        let mut s = setup();
        run(&mut s, "solid.align", json!({"bodies": ["Cube"], "from_face": [65, 25, 40], "to_face": to}));
        assert_bounds(&mut s, "Cube", [60., 20., 10.], [70., 30., 20.]);
    }
    let mut s = setup();
    run(&mut s, "solid.align", json!({"bodies": ["Cube"], "from": [70, 30, 50], "to_face": [5, 5, 0]}));
    assert_bounds(&mut s, "Cube", [60., 20., -10.], [70., 30., 0.]);
    let mut s = setup();
    let id = run(&mut s, "solid.align", json!({"bodies": ["Cube"], "from_face": [65, 25, 40], "to": [5, 5, 10]}))["feature"].clone();
    assert_bounds(&mut s, "Cube", [0., 0., 10.], [10., 10., 20.]);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"to_face": [90, 80, 10]}}));
    assert_bounds(&mut s, "Cube", [60., 20., 10.], [70., 30., 20.]);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"to": [5, 5, 10]}}));
    assert_bounds(&mut s, "Cube", [0., 0., 10.], [10., 10., 20.]);
}

/// `timeline.inspect` prints an Align's `from` and `to` as points, with the ways and the plane
/// its picks gave. Sent back with `timeline.edit`, the points are the picks it has, not new bare
/// points, which face no way: the bodies stay where they are.
#[test]
fn an_align_sent_back_as_printed_keeps_the_ways_its_picks_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "B"}));
    // B's top face onto A's: B turns over and moves up onto the face's plane.
    let id = run(&mut s, "solid.align", json!({"bodies": ["B"], "from_face": [55, 5, 10], "to_face": [5, 5, 10]}))["feature"].clone();
    let made = |s: &mut Session| run(s, "timeline.inspect", json!({"feature": id}))["definition"].clone();
    let def = made(&mut s);
    for set in [def.clone(), json!({"from": def["from"], "to": def["to"]}), json!({"from": def["from"]}), json!({"to": def["to"]})] {
        run(&mut s, "timeline.edit", json!({"feature": id, "set": set}));
        assert_eq!(made(&mut s), def, "{set}");
        assert_bounds(&mut s, "B", [50., 0., 10.], [60., 10., 20.]);
    }
    // The whole definition with another `from`: a bare point there, onto the face `to` keeps.
    let mut set = def.clone();
    set["from"] = json!([50, 0, 5]);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": set}));
    assert_eq!(made(&mut s)["to_plane"], def["to_plane"]);
    assert_bounds(&mut s, "B", [50., 0., 5.], [60., 10., 15.]);
    // Other points are new picks, and bare ones.
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"from": [50, 0, 0], "to": [0, 0, 30]}}));
    assert_bounds(&mut s, "B", [0., 0., 30.], [10., 10., 40.]);
}

/// A face onto a bare point stores the point's way as the opposite of the face's. The printed
/// definition with one side changed gives both sides, so it is not refused as giving only one.
#[test]
fn a_printed_align_with_one_side_changed_counts_both_sides_as_given() {
    for (picks, side) in [
        (json!({"from_face": [55, 5, 10], "to": [0, 0, 30]}), "from"),
        (json!({"from_face": [55, 5, 10], "to": [0, 0, 30]}), "to"),
        (json!({"from": [50, 0, 0], "to_face": [5, 5, 10]}), "from"),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "B"}));
        let mut align = picks.clone();
        align["bodies"] = json!(["B"]);
        let id = run(&mut s, "solid.align", align)["feature"].clone();
        let mut set = run(&mut s, "timeline.inspect", json!({"feature": id}))["definition"].clone();
        let was = set.clone();
        set[side] = json!([50, 5, 5]);
        run(&mut s, "timeline.edit", json!({"feature": id, "set": set}));
        let now = run(&mut s, "timeline.inspect", json!({"feature": id}))["definition"].clone();
        assert_eq!(now[side], json!([50.0, 5.0, 5.0]), "{picks} {side}");
        let kept = if side == "from" { "to" } else { "from" };
        for key in [kept.to_string(), format!("{kept}_normal"), format!("{kept}_plane")] {
            assert_eq!(now[&key], was[&key], "{picks} {side}: {key}");
        }
    }
}

/// An Align of an older design, sent back as it is printed, keeps its reading of `flip`.
#[test]
fn an_older_align_sent_back_as_printed_stays_as_it_was_read() {
    let old = legacy_flipped_point_onto_a_plane();
    let mut old = reopen(&old.doc.to_json());
    let (id, _) = align_moves_only(&old);
    let def = run(&mut old, "timeline.inspect", json!({"feature": id}))["definition"].clone();
    run(&mut old, "timeline.edit", json!({"feature": id, "set": def}));
    assert!(align_moves_only(&old).1);
    assert_bounds(&mut old, "C", [50., 0., 0.], [60., 10., 10.]);
}

/// A start that faces no way (a vertex) onto a face stores no way taken from that face: a later
/// re-pick of a face pointing elsewhere moves the cube straight onto it, without turning, as a
/// new Align with those picks does (#21331).
#[test]
fn a_vertex_onto_a_face_re_picked_onto_another_face_does_not_turn() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 10, "body_name": "Slab"}));
    run(&mut s, "solid.box", json!({"corner": [60, 20, 40], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    let id = run(&mut s, "solid.align", json!({"bodies": ["Cube"], "from": [70, 30, 50], "to_face": [5, 5, 10]}))["feature"].clone();
    assert_bounds(&mut s, "Cube", [60., 20., 0.], [70., 30., 10.]);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"to_face": [100, 50, 5]}}));
    assert_bounds(&mut s, "Cube", [90., 20., 40.], [100., 30., 50.]);
}

/// `coaxial` (Gabe, round 3): two circles line up on the target's axis, the bodies turning the
/// least way and keeping their place along it (`flip` turns them over about the start); refused
/// without two round sides.
#[test]
fn align_coaxial_keeps_the_place_along_the_axis() {
    let mut s = drilled_plate_and_block();
    let mut p = rims(false);
    p["coaxial"] = json!(true);
    run(&mut s, "solid.align", p);
    assert_bounds(&mut s, "Block", [4.5, -11., 0.], [64.5, 29., 10.]);
    let mut s = drilled_plate_and_block();
    let mut p = rims(true);
    p["coaxial"] = json!(true);
    run(&mut s, "solid.align", p);
    let b = s.model.state().body("Block").unwrap().mesh().bounds();
    assert!((b.min.z - 10.0).abs() < 1e-6 && (b.max.z - 20.0).abs() < 1e-6, "turned over about the start: {b:?}");
    let circle = json!({"snap": "circle_center", "at": [40, 30, 10]});
    for p in [
        json!({"bodies": ["Block"], "from": circle, "to_face": [14.5, 5, 0], "coaxial": true}),
        json!({"bodies": ["Block"], "from": [35, 30, 10], "to": {"snap": "circle_center", "at": [18.5, -1, 0]}, "coaxial": true}),
    ] {
        let mut s = drilled_plate_and_block();
        let e = s.execute("solid.align", &p);
        assert!(e.as_ref().is_err_and(|e| e.to_string().contains(super::COAXIAL_NEEDS)), "{p}: {e:?}");
    }
}

/// A sleeve r = 10, h = 20 with a flat cut at a slant: the plane x = 1 + 0.4 z removes the +X side,
/// so the wall under the badge (at +Y) is bounded by two ellipse arcs where the plane meets the
/// cylinder, which unroll to cosine curves.
fn slanted_flat_sleeve() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Sleeve"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Slant"}));
    run(&mut s, "sketch.line", json!({"points": [[0.6, 1], [9.4, -21], [14, -21], [14, 1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "direction": "symmetric", "operation": "cut"}));
    s
}

#[test]
fn emboss_and_deboss_wrap_onto_a_cylinder_bounded_by_a_slanted_flat() {
    // The badge is 4 x 5 on the wall: deboss changes the volume by exactly 4 * 5 * (10^2 - 9^2) / 20,
    // area times the mean depth (r + rr) / 2 over r; emboss likewise with 11.
    let mut s = slanted_flat_sleeve();
    assert!(s.model.state().body("Sleeve").unwrap().body.face_count() >= 5);
    badge_sketch(&mut s, "Badge", &[([-2.0, 5.0], [2.0, 10.0])]);
    check_wrapped_badge(s, 20.0);
}

#[test]
fn a_badge_across_a_slanted_flats_edge_is_refused_with_its_reason_and_leaves_the_design() {
    // The cut's edge runs at 60 degrees round at z = 10 (cos = 0.5), through this badge.
    let mut s = slanted_flat_sleeve();
    let theta = 66.0_f64.to_radians();
    let (c, n) = (theta.det_cos(), theta.det_sin());
    run(&mut s, "sketch.create", json!({"plane": {"origin": [10.0 * c, 10.0 * n, 0], "x_dir": [-n, c, 0], "y_dir": [0, 0, 1]}, "name": "Across"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, 8], "p1": [2, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let saved = s.doc.to_json();
    let before = exact_cylinder_volume(&s);
    let e = s
        .execute("solid.emboss", &json!({"sketch": "Across", "face": [10.0 * c, 10.0 * n, 10], "depth": 1, "mode": "deboss", "targets": ["Sleeve"]}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("edge") || e.contains("boundary"), "{e}");
    assert!(!e.contains("tangent to one cylindrical wall"), "{e}");
    assert_eq!(s.doc.to_json(), saved);
    assert_eq!(exact_cylinder_volume(&s), before);
}

#[test]
fn a_deboss_that_would_break_through_a_thin_wall_is_refused_and_leaves_the_design() {
    // A flat on the far side makes the body more than a plain sleeve; its wall is 0.5 mm, so a 1 mm
    // deboss would cut through into the bore.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Sleeve"}));
    run(&mut s, "solid.cylinder", json!({"radius": 9.5, "height": 20, "operation": "cut", "targets": ["Sleeve"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, -1], "p1": [-8, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 30, "operation": "cut"}));
    badge_sketch(&mut s, "Badge", &[([-2.0, 5.0], [2.0, 10.0])]);
    let saved = s.doc.to_json();
    let before = exact_cylinder_volume(&s);
    let e = s
        .execute("solid.emboss", &json!({"sketch": "Badge", "face": [0, 10, 7.5], "depth": 1, "mode": "deboss", "targets": ["Sleeve"]}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("another face"), "{e}");
    assert_eq!(s.doc.to_json(), saved);
    assert_eq!(exact_cylinder_volume(&s), before);
    // 0.25 mm stays inside the wall: 20 * (10^2 - 9.75^2) / 20.
    run(&mut s, "solid.emboss", json!({"sketch": "Badge", "face": [0, 10, 7.5], "depth": 0.25, "mode": "deboss", "targets": ["Sleeve"]}));
    assert!((before - exact_cylinder_volume(&s) - (100.0 - 9.75 * 9.75)).abs() < 0.02);
}

#[test]
fn emboss_and_deboss_wrap_onto_a_tube_with_slots_cut_across_its_end() {
    // A partial wall: a 2 mm slot through the full width of the top end cuts the cylinder wall
    // in two pieces; the badge lies on the part that is whole.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Sleeve"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 20, "operation": "cut", "targets": ["Sleeve"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, -1], "p1": [12, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "direction": "negative", "operation": "cut"}));
    badge_sketch(&mut s, "Badge", &[([-2.0, 5.0], [2.0, 10.0])]);
    // The slot lies along X at the top (z 10 to 20): the wall at +Y is cut by it only above the badge.
    check_wrapped_badge(s, 20.0);
}

/// A chamfer as large as the depth of a round pocket debossed into a cylinder wall.
/// At distance = depth the chamfer's top rail runs along the rim, and where the wall is
/// circumferential it meets the rim tangentially. A chamfer of distance just under the
/// depth builds; this limiting case was refused (radius 22) or built a body whose volume
/// fell (radius 10), though a concave chamfer only adds material.
///
/// Oracle: a flat pocket of radius rho gets the chamfer ring of cross-section d^2/2 with
/// its centroid d/3 inside the rim, V = 2 pi (rho - d/3) d^2/2 = pi (rho d^2 - d^3/3).
/// Wrapping onto radius R scales lengths by r/R with r in [R - d, R] and tilts the radial
/// walls by at most rho/R across the outline, so the wrapped ring differs from the flat
/// one by at most (rho + d)/R + (rho/R)^2 of it.
#[test]
fn wrapped_round_pocket_takes_a_chamfer_as_deep_as_the_pocket() {
    let (rho, depth) = (1.0_f64, 0.2_f64);
    // Every case runs; the failures are collected and reported together.
    let mut failures = Vec::new();
    for radius in [10.0_f64, 22.0] {
        for distance in [depth, 0.999 * depth] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius": radius, "height": 20, "body_name": "Sleeve"}));
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, radius, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Badge"}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 7], "radius": rho}));
            run(&mut s, "sketch.finish", json!({}));
            run(
                &mut s,
                "solid.emboss",
                json!({"sketch": "Badge", "profiles": "all", "face": [0, radius, 7.0], "depth": depth, "mode": "deboss", "targets": ["Sleeve"]}),
            );
            let before = exact_cylinder_volume(&s);
            // A point on the floor edge: sketch (rho, 7) wrapped onto the floor radius.
            let edge = round_z(radius - depth, rho / radius, 7.0);
            let case = format!("R {radius}, distance {distance}");
            if let Err(e) = s.execute("solid.chamfer", &json!({"edges": [edge], "distance": distance, "tangent_chain": true, "body": "Sleeve"})) {
                failures.push(format!("{case}: refused: {e}"));
                continue;
            }
            let validity = s.model.state().body("Sleeve").unwrap().body.validity();
            if !validity.is_empty() {
                failures.push(format!("{case}: invalid body: {validity:?}"));
            }
            let added = exact_cylinder_volume(&s) - before;
            let flat = std::f64::consts::PI * (rho * distance * distance - distance.det_powi(3) / 3.0);
            let bound = (rho + distance) / radius + (rho / radius).det_powi(2);
            if (added - flat).abs() > bound * flat {
                failures.push(format!("{case}: added {added}, flat ring {flat}, bound {bound}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A 20 mm square at z = 0 (lines `s1` to `s4`, `s1` along y = −10 from x = −10 to 10) and a
/// circle `c` of radius 10 at z = 20: the sections of the loft shape control tests (#16528).
fn square_and_circle() -> Session {
    square_drawn_and_circle(&SQUARE)
}

/// The square's lines as drawn anticlockwise: id, start, end.
const SQUARE: [(&str, [f64; 2], [f64; 2]); 4] = [
    ("s1", [-10.0, -10.0], [10.0, -10.0]),
    ("s2", [10.0, -10.0], [10.0, 10.0]),
    ("s3", [10.0, 10.0], [-10.0, 10.0]),
    ("s4", [-10.0, 10.0], [-10.0, -10.0]),
];

/// The same square drawn clockwise.
const SQUARE_CLOCKWISE: [(&str, [f64; 2], [f64; 2]); 4] = [
    ("s1", [-10.0, -10.0], [-10.0, 10.0]),
    ("s2", [-10.0, 10.0], [10.0, 10.0]),
    ("s3", [10.0, 10.0], [10.0, -10.0]),
    ("s4", [10.0, -10.0], [-10.0, -10.0]),
];

/// [`square_and_circle`] with the square's `lines` drawn as given (id, start, end; closing).
fn square_drawn_and_circle(lines: &[(&str, [f64; 2], [f64; 2]); 4]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    let points: Vec<[f64; 2]> = lines.iter().map(|(_, a, _)| *a).collect();
    let ids: Vec<&str> = lines.iter().map(|(id, ..)| *id).collect();
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "ids": ids}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Circle"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The parameters of the loft `cmd` (`solid.loft` or `surface.loft`) from the square to the
/// circle, with `extra`.
fn square_to_circle_params(cmd: &str, extra: Value) -> Value {
    let mut p = if cmd == "surface.loft" {
        json!({"sections": [{"sketch": "Square", "curves": ["s1", "s2", "s3", "s4"]}, {"sketch": "Circle", "curves": ["c"]}], "body_name": "Loft"})
    } else {
        json!({"sections": [{"sketch": "Square"}, {"sketch": "Circle"}], "operation": "new", "body_name": "Loft"})
    };
    for (k, v) in extra.as_object().unwrap() {
        p[k.as_str()] = v.clone();
    }
    p
}

#[cfg(feature = "solidcore")]
/// The loft `cmd` from the square to the circle with `extra`, on a copy of `s`: its volume (a
/// solid's) or area (a sheet's), its face count and what is wrong with it (of a sheet, which
/// encloses nothing: the faces that do not mesh).
fn square_to_circle(s: &Session, cmd: &str, extra: Value) -> Result<(f64, usize, Vec<String>), String> {
    let mut copy = s.scratch();
    copy.execute(cmd, &square_to_circle_params(cmd, extra)).map_err(|e| e.to_string())?;
    let st = copy.model.state();
    let body = &st.body("Loft").unwrap().body;
    let m = solidcraft_kernel::measure(body).unwrap();
    if cmd == "surface.loft" {
        let wrong = (body.unmeshed_faces() > 0).then(|| format!("{} face(s) don't mesh", body.unmeshed_faces()));
        return Ok((m.area, body.face_count(), wrong.into_iter().collect()));
    }
    Ok((m.volume, body.face_count(), body.validity()))
}

#[cfg(feature = "solidcore")]
/// With no connector and no end angle given, or given empty, Loft and Surface Loft build the
/// square-to-circle loft exactly as without the keys; one connector that pairs the middle of
/// `s1` with the circle 45 degrees on turns the walls into a valid body of another size (#16528).
#[test]
fn a_loft_connector_turns_the_square_to_circle_walls_and_none_change_nothing() {
    let s = square_and_circle();
    let turned = json!({"connectors": [[{"curve": "s1", "at": 0.5}, {"curve": "c", "at": 0.875}]]});
    for cmd in ["solid.loft", "surface.loft"] {
        let plain = square_to_circle(&s, cmd, json!({})).unwrap();
        let empty = square_to_circle(&s, cmd, json!({"connectors": [], "leave": [null, null]})).unwrap();
        assert_eq!((plain.0.to_bits(), plain.1), (empty.0.to_bits(), empty.1), "{cmd}");
        let twisted = square_to_circle(&s, cmd, turned.clone()).unwrap();
        assert!(twisted.2.is_empty(), "{cmd}: {:?}", twisted.2);
        assert!((twisted.0 - plain.0).abs() > 1e-3 * plain.0, "{cmd}: {} vs {}", twisted.0, plain.0);
    }
}

#[cfg(feature = "solidcore")]
/// One of the four ruled patches of an oloid (#30146): R = 30, circle 1 about (-R/2, 0, 0) in the
/// XZ plane, circle 2 about (R/2, 0, 0) in the XY plane. The patch is ruled between the arc of
/// circle 1 from t = 60 to 180 degrees and the arc of circle 2 from s = 0 to 120 degrees; its
/// rulings pair t and s with cos t = cos s / (1 + cos s). At both ends the ruling is tangent to
/// one of the arcs (at t = 60 to circle 1, at s = 120 to circle 2), so each end corner of the
/// patch has its two directions parallel. The loft is asked with no connectors and with seven
/// connectors on exact rulings (s every 15 degrees); both must give one valid sheet.
#[test]
fn an_oloid_patch_ruled_between_two_arcs_with_tangent_end_rulings_builds() {
    let r = 30.0_f64;
    let deg = std::f64::consts::PI / 180.0;
    let on = |a: f64| [r * (a * deg).det_cos(), r * (a * deg).det_sin()];
    let t_of = |s: f64| {
        let c = (s * deg).det_cos();
        (c / (1.0 + c)).det_acos() / deg
    };
    let connectors: Vec<Value> = (1..8)
        .map(|i| {
            let s = 15.0 * f64::from(i);
            json!([{"curve": "a1", "at": (t_of(s) - 60.0) / 120.0}, {"curve": "a1", "at": s / 120.0}])
        })
        .collect();
    let mut refused = Vec::new();
    for given in [json!([]), Value::Array(connectors)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [-r / 2.0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "C1"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": on(60.0), "end": on(180.0)}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [r / 2.0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "C2"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": on(0.0), "end": on(120.0)}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sections": [{"sketch": "C1", "curves": ["a1"]}, {"sketch": "C2", "curves": ["a1"]}], "body_name": "Patch"});
        if given.as_array().is_some_and(|c| !c.is_empty()) {
            p["connectors"] = given.clone();
        }
        if let Err(e) = s.execute("surface.loft", &p) {
            refused.push(format!("{} connectors: {e}", given.as_array().map_or(0, Vec::len)));
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

/// Saved by the 0.69.0 CLI with --allow-errors after Surface Loft failed with FlatCorner
/// (#30146). With no connectors the two 120-degree arcs are paired at equal angles from
/// their starts. This gives one face, unlike the multiple faces of the connected loft below.
/// In units of R, A(s) = (cos(t) - 1/2, 0, sin(t)), B(s) = (cos(s) + 1/2, sin(s), 0),
/// t = s + pi/3. For P = (1-u)A + uB, integrating |(B-A) x dP/ds| over 0 <= u <= 1,
/// 0 <= s <= 2pi/3 gives 2745.06 mm² at R = 30 mm (midpoint rule, 500 by 500).
#[cfg(feature = "solidcore")]
#[test]
fn opening_the_oloid_patch_refused_by_0_69_0_builds_one_sheet() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/oloid-patch-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    for result in &s.model.results {
        assert!(result.error.is_none(), "{:?}", result.error);
    }
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let patch = state.body("Patch").unwrap();
    assert!(patch.is_surface() && !patch.is_closed_sheet());
    assert_eq!(patch.body.face_count(), 1);
    assert_eq!(patch.body.unmeshed_faces(), 0);
    let area = solidcraft_kernel::measure(&patch.body).unwrap().area;
    let expected = 2745.06;
    assert!((area - expected).abs() < 1e-3 * expected, "area {area} vs {expected}");
}

/// Blocks turned in the plane, and a bar across each from outside its near side to its far side, all
/// corners typed with 4 decimals, so the bar's end stops within 0.0001 of the far side (#39048). The
/// first is the report's, 10 x 6 x 5 with a 2 mm bar. In the second, 39 x 37 x 5 with a 15 mm bar,
/// the 740 mm³ piece past the bar was left out of the cut without a word. Every result is the closed
/// form, to the rounding of the corners, or refused as having lost a piece.
#[test]
fn a_bar_across_a_block_with_rounded_corners_loses_no_piece() {
    let report = (
        json!([[0.0, 0.0], [8.6603, 5.0], [5.6603, 10.1962], [-3.0, 5.1962]]),
        json!([[3.9641, 1.134], [5.6962, 2.134], [2.1962, 8.1962], [0.4641, 7.1962]]),
        [240.0, 60.0],
    );
    let wide = (
        json!([[0.0, 0.0], [38.4075, 6.7723], [31.9825, 43.2102], [-6.425, 36.4379]]),
        json!([[20.0435, 1.5033], [34.8156, 4.1081], [28.0433, 42.5156], [13.2712, 39.9109]]),
        [4440.0, 2775.0],
    );
    for (block, bar, wants) in [report, wide] {
        for (operation, want) in ["cut", "intersect"].into_iter().zip(wants) {
            let mut s = Session::default();
            for (name, z, points, height) in [("Block", 0, &block, 5), ("Bar", -1, &bar, 7)] {
                run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
                run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": name, "distance": height, "operation": "new", "body_name": name}));
            }
            match s.execute("solid.combine", &json!({"target": "Block", "tools": ["Bar"], "operation": operation})) {
                Ok(_) => {
                    let got: f64 = measure(&mut s)["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum();
                    assert!((got - want).abs() < 0.05, "{operation}: {got}, want {want}");
                }
                Err(e) => assert!(e.to_string().contains("lost a whole piece"), "{operation}: {e}"),
            }
        }
    }
}

/// `bar-across-a-block-lost-a-piece-1ec9d702dd.sc` holds the wide block's cut of the test above as main
/// built it at that commit, 3700 mm³ and the piece past the bar gone. It opens as saved and says that
/// the cut no longer builds.
#[test]
fn a_cut_saved_without_its_piece_opens_as_saved_and_says_so() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bar-across-a-block-lost-a-piece-1ec9d702dd.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| -> f64 { measure(s)["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum() };
    assert!((volume(&mut s) - 3700.01).abs() < 0.01, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("no longer builds"), "{said}");
    assert!((volume(&mut s) - 3700.01).abs() < 0.01, "kept as saved: {}", volume(&mut s));
}

/// The oloid's patch above, and the solid its four mirror images make, cut by planes through the
/// corners where the patch's two directions are parallel (#37321): x = 0, which passes through
/// both and halves patch and solid by symmetry, and slanted ones through one corner. The pieces
/// add up to the whole.
#[cfg(feature = "solidcore")]
#[test]
fn an_oloid_is_cut_through_its_flat_corners() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/oloid-patch-0.69.0.sc");
    let h = 30.0 * 0.75_f64.sqrt();
    let planes = [
        json!({"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}),
        json!({"origin": [0, 0, h], "x_dir": [0.6, 0.8, 0], "y_dir": [0, 0, 1]}),
        json!({"origin": [0, 0, h], "x_dir": [0.8, 0.6, 0], "y_dir": [0.36, -0.48, 0.8]}),
        json!({"origin": [0, h, 0], "x_dir": [0.6, 0.8, 0], "y_dir": [0, 0, 1]}),
        json!({"origin": [0, h, 0], "x_dir": [0.8, -0.6, 0], "y_dir": [0.36, 0.48, 0.8]}),
    ];
    let mut failed = Vec::new();
    for solid in [false, true] {
        for (i, plane) in planes.iter().enumerate() {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            if solid {
                run(&mut s, "solid.mirror", json!({"bodies": ["Patch"], "plane": "XZ", "body_names": ["Q"]}));
                run(&mut s, "solid.mirror", json!({"bodies": ["Patch", "Q"], "plane": "XY", "body_names": ["R", "S"]}));
                run(&mut s, "surface.stitch", json!({"bodies": ["Patch", "Q", "R", "S"], "body_name": "Oloid"}));
            }
            let size = |s: &Session| -> Vec<f64> {
                let of = |m: solidcraft_kernel::BodyMeasure| if solid { m.volume } else { m.area };
                s.model.state().bodies.iter().map(|b| of(solidcraft_kernel::measure(&b.body).unwrap())).collect()
            };
            let whole: f64 = size(&s).iter().sum();
            let body = if solid { "Oloid" } else { "Patch" };
            if let Err(e) = s.execute("solid.split_body", &json!({"body": body, "plane": plane})) {
                failed.push(format!("{body}, plane {i}: {e}"));
                continue;
            }
            let pieces = size(&s);
            assert_eq!(pieces.len(), 2, "{body}, plane {i}");
            let sum: f64 = pieces.iter().sum();
            assert!((sum - whole).abs() < 1e-6 * whole, "{body}, plane {i}: {pieces:?} of {whole}");
            if i == 0 {
                assert!((pieces[0] - pieces[1]).abs() < 1e-6 * whole, "{body}: {pieces:?}");
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// `oloid-patch-cut-misplaced-0.70.0.sc` was saved by SolidCraft 0.70.0: one patch of that oloid
/// split by a slanted plane through its corner (0, 0, 25.98), into pieces of 599.697 and
/// 2145.366 mm², cut in the wrong place without a message. The same plane 0.03 mm to either side
/// cut off 1002.493 and 990.677 mm² there, and the true piece, 996.561 mm², lies between them. The
/// design opens as saved, says that it came out differently, and Undo shows the pieces cut right.
#[test]
fn an_oloid_patch_cut_in_the_wrong_place_by_0_70_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/oloid-patch-cut-misplaced-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let areas = |s: &mut Session| {
        let mut a: Vec<f64> = measure(s)["bodies"].as_array().unwrap().iter().map(|b| b["area_mm2"].as_f64().unwrap()).collect();
        a.sort_by(f64::total_cmp);
        a
    };
    let near = |got: &[f64], want: [f64; 2]| got.len() == 2 && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3);
    let saved = [599.6970120582038, 2145.365815303646];
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(near(&areas(&mut s), saved), "{:?}", areas(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(near(&areas(&mut s), saved), "kept as saved: {:?}", areas(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = areas(&mut s);
    assert!(near(&rebuilt, [996.561, 1748.501]), "{rebuilt:?}");
    // what the patch has, by the test above
    assert!((rebuilt.iter().sum::<f64>() - saved.iter().sum::<f64>()).abs() < 1e-3, "{rebuilt:?}");
}

/// A 60 x 30 x 10 block with a 6 mm slot at 45 degrees cut through it from front to back, open at
/// the top, and its top front edge rounded 1 mm: on both pieces the slot leaves, and on either
/// alone. The slot's straight side runs on smoothly into its round end just below the top, so the
/// round's contact line leaves the front face there and comes back past the slot; the round ends at
/// the slot (the plain Fillet's side of #37597, where Offset Face's round runs on past the gap).
/// Each is what cutting the slot from the rounded block leaves, on the pieces picked.
#[test]
fn a_top_edge_a_slanted_slot_cuts_in_two_is_rounded_on_either_side() {
    let part = |before: &[[f64; 3]], after: &[[f64; 3]]| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
        if !before.is_empty() {
            run(&mut s, "solid.fillet", json!({"edges": before, "radius": 1}));
        }
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 40, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "H"}));
        run(&mut s, "sketch.slot.center_to_center", json!({"p0": [28.586, 7.586], "p1": [31.414, 10.414], "width": 6}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": 50, "operation": "cut", "targets": ["P"]}));
        if !after.is_empty() {
            run(&mut s, "solid.fillet", json!({"edges": after, "radius": 1}));
        }
        volume(&mut s)
    };
    let (left, right) = ([2.0, 0.0, 10.0], [58.0, 0.0, 10.0]);
    let sharp = part(&[], &[]);
    let both = part(&[[30.0, 0.0, 10.0]], &[]);
    let got = part(&[], &[left, right]);
    assert!((got - both).abs() < 1e-5, "{got}, not {both}");
    // either piece alone takes off its own share of what both do
    let (l, r) = (part(&[], &[left]), part(&[], &[right]));
    assert!(l < sharp - 1.0 && r < sharp - 1.0, "{l} {r} of {sharp}");
    assert!((sharp - l + (sharp - r) - (sharp - both)).abs() < 1e-5, "{l} and {r}, not {both} of {sharp}");
}

/// Two designs beside #37597, as the release that built them saved them. In
/// `top-edge-round-beside-slanted-slot-0.70.0.sc` a Fillet rounds both pieces of the edge in the test
/// above. In `rounded-top-moved-into-bore-0.69.0.sc` Offset Face moves the top of a 60 x 30 x 20
/// block, rounded 1 mm at its front edge, 9 mm down into a 3 mm bore (0.70.0 refused that). Both
/// open as saved, rebuild to the same solid without a message, and no feature fails.
#[test]
fn rounds_across_a_gap_saved_by_0_69_0_and_0_70_0_open_and_rebuild_the_same() {
    for (file, want) in
        [("top-edge-round-beside-slanted-slot-0.70.0.sc", 16966.16852592457), ("rounded-top-moved-into-bore-0.69.0.sc", 19032.851266244743)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!((volume(&mut s) - want).abs() < 1e-4, "{file} opens at {}", volume(&mut s));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{file}: {said}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: a feature fails");
        assert!((volume(&mut s) - want).abs() < 1e-4, "{file} rebuilds to {}", volume(&mut s));
    }
}

/// The whole oloid of #30146 (R = 30): its patch lofted between the two arcs with connectors on
/// exact rulings, mirrored across XZ and XY, and the four stitched. The result is one closed
/// solid with the oloid's volume, 3.0524184684 R^3 (Dirnböck and Stachel), and area, 4 pi R^2.
/// The loft pairs the arcs linearly between connectors, so its rulings there are near the exact
/// ones; with a connector every 5 degrees of s (and two more where t runs fast, near s = 120)
/// the volume and area are within 0.1 % of the oloid's.
#[cfg(feature = "solidcore")]
#[test]
fn an_oloid_lofted_mirrored_and_stitched_is_one_closed_solid_of_its_volume() {
    let r = 30.0_f64;
    let deg = std::f64::consts::PI / 180.0;
    let on = |a: f64| [r * (a * deg).det_cos(), r * (a * deg).det_sin()];
    let t_of = |s: f64| {
        let c = (s * deg).det_cos();
        (c / (1.0 + c)).det_acos() / deg
    };
    let mut at: Vec<f64> = (1..24).map(|i| 5.0 * f64::from(i)).collect();
    at.extend([117.5, 119.0]);
    let connectors: Vec<Value> =
        at.iter().map(|&s| json!([{"curve": "a1", "at": (t_of(s) - 60.0) / 120.0}, {"curve": "a1", "at": s / 120.0}])).collect();
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-r / 2.0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "C1"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": on(60.0), "end": on(180.0)}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [r / 2.0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "C2"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": on(0.0), "end": on(120.0)}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "surface.loft",
        json!({"sections": [{"sketch": "C1", "curves": ["a1"]}, {"sketch": "C2", "curves": ["a1"]}], "connectors": connectors, "body_name": "P"}),
    );
    run(&mut s, "solid.mirror", json!({"bodies": ["P"], "plane": "XZ", "body_names": ["Q"]}));
    run(&mut s, "solid.mirror", json!({"bodies": ["P", "Q"], "plane": "XY", "body_names": ["R", "S"]}));
    run(&mut s, "surface.stitch", json!({"bodies": ["P", "Q", "R", "S"], "body_name": "Oloid"}));
    let m = solidcraft_kernel::measure(&s.model.state().body("Oloid").unwrap().body).unwrap();
    assert_eq!(m.shells, 1);
    let volume = 3.052_418_468_4 * r * r * r;
    let area = 4.0 * std::f64::consts::PI * r * r;
    assert!((m.volume - volume).abs() < 1e-3 * volume, "volume {} vs {volume}", m.volume);
    assert!((m.area - area).abs() < 1e-3 * area, "area {} vs {area}", m.area);
}

#[cfg(feature = "solidcore")]
/// An end angle of 20 degrees at the square turns the walls outwards where they leave it: a
/// valid solid that holds more than the plain loft (#16528).
#[test]
fn a_loft_end_angle_turns_the_walls_out_of_the_square() {
    let s = square_and_circle();
    let plain = square_to_circle(&s, "solid.loft", json!({})).unwrap();
    let leaning = square_to_circle(&s, "solid.loft", json!({"leave": [{"angle": 20}, null]})).unwrap();
    assert!(leaning.2.is_empty(), "{:?}", leaning.2);
    assert!(leaning.0 > plain.0 * (1.0 + 1e-3), "{} vs {}", leaning.0, plain.0);
}

/// A disc of radius 10 extruded 10 up as "Stock", and a circle of radius 5 drawn 20 above its
/// top (#20545): a loft from the top face to the small circle meets the cylinder's wall along
/// the top rim.
fn stock_and_small_circle() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "operation": "new", "body_name": "Stock"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "name": "Small"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    // The top's outline drawn again, for a loft from a sketch instead of the face.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Top"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The loft from Stock's top face to the small circle, joined into Stock, with `extra` (whose
/// `sections` replace those).
fn neck_params(extra: Value) -> Value {
    let mut p = json!({"sections": [{"face": [0, 0, 10], "body": "Stock"}, {"sketch": "Small"}], "operation": "join", "name": "Neck"});
    for (k, v) in extra.as_object().unwrap() {
        p[k.as_str()] = v.clone();
    }
    p
}

/// The seam on Stock's top rim, measured with `inspect.continuity` on the exact faces: its order
/// and its worst normal angle (degrees), curvature jump (1/mm) and jump of the curvature's change
/// (1/mm²).
fn rim_seam(s: &mut Session) -> (String, f64, f64, f64) {
    let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let v = run(s, "inspect.continuity", json!({"body": "Stock", "edges": [[h, h, 10.0]], "samples": 65}));
    let e = v["bodies"][0]["edges"].as_array().and_then(|a| a.first()).cloned().unwrap_or_default();
    let at = |k: &str| e[k]["value"].as_f64().unwrap_or(f64::NAN);
    (e["order"].as_str().unwrap_or_default().to_string(), at("normal_angle_deg"), at("curvature_jump_per_mm"), at("curvature_change_jump_per_mm2"))
}

/// Loft's end continuity (#20545), measured across the rim where the loft leaves the extruded
/// cylinder with `inspect.continuity` at its default tolerances (1°, 0.01 /mm, 0.001 /mm²). g0
/// passes through the rim with a crease: the straight cone from radius 10 to 5 over 20 turns the
/// normal by atan(5 / 20) = 14.04°. g1 leaves square to the face, tangent to the wall; g2 also
/// has the wall's zero curvature up the rim (along the rim both run through the same circle);
/// g3 also the wall's zero change of it. The order the analysis finds is the one asked: each
/// asked measure lies four orders of magnitude under its tolerance (what is left is the
/// analysis's own foot-point precision on the cylinder, not the loft), and the next one above it.
#[test]
fn a_loft_meets_the_extrusion_below_its_face_with_the_continuity_asked() {
    let crease = (5.0_f64 / 20.0).det_atan().to_degrees();
    let mut seen = Vec::new();
    for g in ["g0", "g1", "g2", "g3"] {
        let mut s = stock_and_small_circle();
        run(&mut s, "solid.loft", neck_params(json!({"continuity": [g, "g0"]})));
        let validity = s.model.state().body("Stock").unwrap().body.validity();
        assert!(validity.is_empty(), "{g}: {validity:?}");
        let (order, angle, bend, change) = rim_seam(&mut s);
        seen.push((g, order, angle, bend, change));
    }
    for (g, order, angle, bend, change) in &seen {
        eprintln!("{g}: order {order}, normal angle {angle:.3e} deg, curvature jump {bend:.3e} /mm, its change {change:.3e} /mm2");
    }
    for (g, order, angle, bend, change) in &seen {
        assert_eq!(order, g, "{seen:?}");
        let k = g[1..].parse::<u8>().unwrap();
        if k == 0 {
            assert!((angle - crease).abs() < 1e-6, "{g}: {angle} vs {crease}");
        } else {
            assert!(*angle < 1e-4, "{g}: {angle}");
        }
        if k >= 2 {
            assert!(*bend < 1e-6, "{g}: {bend}");
        }
        if k >= 3 {
            assert!(*change < 1e-7, "{g}: {change}");
        }
    }
}

/// A loft end above g0 follows the walls beside the face its sketch is on (#20545), also when an
/// edit leans those walls after the sketch, which stays as it was.
#[test]
fn a_loft_end_follows_the_walls_beside_its_face_after_an_edit() {
    let built = |lean: &str| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "lean", "expression": lean}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "operation": "new", "body_name": "Stock"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10]}, "project_edges": false, "name": "Mouth"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "name": "Small"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 9}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 20, "taper": "lean", "operation": "intersect", "targets": ["Stock"]}));
        run(
            &mut s,
            "solid.loft",
            json!({"sections": [{"sketch": "Mouth"}, {"sketch": "Small"}], "continuity": ["g1", "g0"], "operation": "new", "body_name": "Neck"}),
        );
        s
    };
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Neck").unwrap().body).unwrap().volume;
    let mut s = built("5 deg");
    let before = volume(&s);
    run(&mut s, "parameters.change", json!({"name": "lean", "expression": "15 deg"}));
    let fresh = volume(&built("15 deg"));
    assert!((before - fresh).abs() > 1.0, "the walls' lean changes the loft: {before} and {fresh}");
    assert!((volume(&s) - fresh).abs() < 1e-9 * fresh, "{} after the edit, {fresh} built so", volume(&s));
}

/// Without `continuity`, or with both ends g0, the loft is the one it always was, bit for bit; the
/// field is saved only above g0, and a design keeps it through saving and reopening and through a
/// redefine that names none (#20545).
#[test]
fn a_loft_s_continuity_defaults_to_g0_and_is_kept() {
    let from_top = json!([{"sketch": "Top"}, {"sketch": "Small"}]);
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Stock").unwrap().body).unwrap().volume;
    let mut plain = stock_and_small_circle();
    run(&mut plain, "solid.loft", neck_params(json!({"sections": from_top.clone()})));
    let mut g0 = stock_and_small_circle();
    run(&mut g0, "solid.loft", neck_params(json!({"sections": from_top.clone(), "continuity": ["g0", "g0"]})));
    assert_eq!(volume(&plain).to_bits(), volume(&g0).to_bits());
    assert!(!g0.doc.to_json().contains("\"continuity\""), "g0 is not saved");
    let mut s = stock_and_small_circle();
    run(&mut s, "solid.loft", neck_params(json!({"sections": from_top.clone(), "continuity": ["g2", "g0"]})));
    let tangent = volume(&s);
    assert!(tangent > volume(&plain) * 1.01, "square ends hold more than the cone: {tangent} vs {}", volume(&plain));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(volume(&reopened).to_bits(), tangent.to_bits());
    let mut again = neck_params(json!({"sections": from_top.clone()}));
    again.as_object_mut().unwrap().remove("name");
    run(&mut s, "timeline.redefine", json!({"feature": "Neck", "command": "solid.loft", "params": again}));
    assert_eq!(volume(&s).to_bits(), tangent.to_bits(), "a redefine without continuity keeps g2");
    assert_eq!(rim_seam(&mut s).0, "g2");
}

/// To [`stock_and_small_circle`], `Rail` on XZ: the arc `bow` from Stock's top rim at
/// (10, 0, 10) to the small circle at (5, 0, 30), leaving the rim straight up (its centre at
/// (C, 0, 10) with C = 10 − R, and through (5, 0, 30): (R − 5)² + 20² = R², so R = 42.5), and
/// the straight `slant` between the same two points, which leaves the rim leaning in by
/// atan(5 / 20). Returns the arc's radius at height z: C + √(R² − (z − 10)²).
fn rail_from_the_rim(s: &mut Session) -> fn(f64) -> f64 {
    const R: f64 = 42.5;
    const C: f64 = 10.0 - R;
    fn at(z: f64) -> f64 {
        C + (R * R - (z - 10.0) * (z - 10.0)).sqrt()
    }
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Rail"}));
    // The XZ sketch's y runs down world Z.
    run(s, "sketch.arc.three_point", json!({"start": [10, -10], "end": [5, -30], "through": [at(20.0), -20], "id": "bow"}));
    run(s, "sketch.line", json!({"points": [[10, -10], [5, -30]], "ids": ["slant"]}));
    run(s, "sketch.finish", json!({}));
    at
}

/// Two arches 100 wide, each a fit-point spline closed by a line: through (30, -50) at z = 0 and
/// mirrored, through (70, -50), at z = 2; and a loft of them along a 3D spline from the one's
/// point to the other's, its middle point at (`middle`, -50, 1).
fn arches_lofted_along_a_rail(s: &mut Session, middle: f64) {
    for (name, offset, x) in [("S0", "0", 30), ("S1", "2", 70)] {
        run(s, "sketch.create", json!({"plane": "XY", "offset": offset, "name": name}));
        run(s, "sketch.spline.fit_point", json!({"points": [[0, 0], [x, -50], [100, 0]]}));
        run(s, "sketch.line", json!({"points": [[100, 0], [0, 0]]}));
        run(s, "sketch.finish", json!({}));
    }
    run(s, "sketch.create3d", json!({"name": "Rail0"}));
    run(s, "sketch.spline3d", json!({"points": [[30, -50, 0], [middle, -50, 1], [70, -50, 2]]}));
    run(s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "S0"}, {"sketch": "S1"}]);
    run(s, "solid.loft", json!({"sections": sections, "rails": [{"sketch": "Rail0", "curves": ["w1"]}]}));
}

/// #38029: the arches' middles move sideways, so the loft's direction leans far from z, and
/// stations turned about it were tipped through each other (z up to 4.21, or a body without a
/// volume). Each stays in its plane z = 2f now: the arches' plain blend there, sized by k and
/// turned by the move that takes its guided point, seen from its middle (the centroid of its
/// outline by length), onto the rail's point at that height. The volume is 2 · ∫₀¹ k(f)² A(f) df,
/// A the blend's area; Simpson's rule, with the sections natural cubics and the rail the
/// centripetal Catmull–Rom spline through its points, gives 6236.7 (rail through x = 55) and
/// 8569.8 (x = 80). The skin through the stations is held to 0.5 %.
#[test]
fn a_loft_along_a_curved_rail_keeps_its_stations_between_parallel_sections() {
    for (middle, expected) in [(55.0, 6236.7), (80.0, 8569.8)] {
        let mut s = Session::default();
        arches_lofted_along_a_rail(&mut s, middle);
        let m = measure(&mut s);
        let bbox = &m["bodies"][0]["bbox"];
        let z = |end: &str| bbox[end][2].as_f64().unwrap_or(f64::NAN);
        assert!(z("min").abs() < 0.05 && (z("max") - 2.0).abs() < 0.05, "{middle}: {bbox}");
        let v = volume(&mut s);
        assert!(rel(v, expected) < 5e-3, "{middle}: {v}");
        let state = s.model.state();
        let body = &state.bodies[0].body;
        assert!(body.validity().is_empty(), "{middle}: {:?}", body.validity());
    }
}

/// Along the straight rail from the one point to the other the stations, tipped, still run on in
/// order from the first section to the last, so the loft is as before. Its stations, the plain
/// blends turned about the line of the arches' middles, enclose 6074.2 by the divergence theorem.
#[test]
fn a_loft_along_a_straight_rail_between_shifted_sections_is_unchanged() {
    let mut s = Session::default();
    arches_lofted_along_a_rail(&mut s, 50.0);
    let v = volume(&mut s);
    assert!(rel(v, 6074.2) < 2e-3, "{v}");
}

/// #38029: a line at z = 0 and the same line moved by -10 in x at z = 4, lofted as a surface along
/// an arc between their ends. The sheet stays between the two, as before; with its stations turned
/// about z it reached down to z = -1.13. The line at each height, sized and turned about its middle
/// so that its end is on the arc, sweeps 125.845 mm² (the cross product of its two tangents,
/// integrated).
#[test]
fn an_open_surface_loft_along_a_curved_rail_stays_between_its_sections() {
    let mut s = Session::default();
    for (name, z, x) in [("Low", 0, 0.0), ("High", 4, -10.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.line", json!({"points": [[x - 10.0, -5.2997], [x + 10.0, 5.2997]], "ids": ["l"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create3d", json!({"name": "Rail"}));
    run(&mut s, "sketch.arc3d", json!({"start": [10, 5.2997, 0], "through": [5.0076, 2.3, 2.019], "end": [0, 5.2997, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "Low", "curves": ["l"]}, {"sketch": "High", "curves": ["l"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "rails": [{"sketch": "Rail", "curves": ["w1"]}], "body_name": "Sheet"}));
    let m = measure(&mut s);
    let bbox = &m["bodies"][0]["bbox"];
    let z = |end: &str| bbox[end][2].as_f64().unwrap_or(f64::NAN);
    assert!(z("min").abs() < 0.05 && (z("max") - 4.0).abs() < 0.05, "{bbox}");
    let state = s.model.state();
    let area = solidcraft_kernel::measure(&state.body("Sheet").unwrap().body).unwrap().area;
    assert!(rel(area, 125.845) < 2e-3, "{area}");
}

/// `loft-rail-tipped-stations-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI from the
/// rail through x = 55 above, its stations tipped through each other (6009.88 mm³, up to
/// z = 4.21). Opened now, the rebuild says the body came out differently and keeps it as saved;
/// Undo shows it rebuilt, as built here.
#[test]
fn a_rail_loft_with_tipped_stations_saved_by_0_70_0_says_it_came_out_differently() {
    let saved = 6009.876770251342;
    let mut fresh = Session::default();
    arches_lofted_along_a_rail(&mut fresh, 55.0);
    let now = volume(&mut fresh);
    assert!(rel(now, 6236.7) < 5e-3, "{now}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-rail-tipped-stations-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.70.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(rel(volume(&mut opened), now) < 1e-9, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// A loft along a guide rail whose end is above g0 (#7830): the end leaves its section square,
/// meeting the extrusion below with the continuity asked across the rim (measured as in
/// [`a_loft_meets_the_extrusion_below_its_face_with_the_continuity_asked`]), and the loft still
/// follows the rail. Along `bow`, which itself leaves the rim straight up, g1 asks nothing the
/// rail does not: the loft is the solid of revolution of the arc, Stock's π·10²·10 plus
/// π ∫ r(z)² dz over z from 10 to 30. With u = z − 10 and r = C + √(R² − u²) that integral is
/// 20 C² + 2 C ∫√(R² − u²) du + ∫(R² − u²) du, where ∫₀²⁰ √(R² − u²) du = 10 · 37.5 +
/// (R²/2) asin(20/R) and ∫₀²⁰ (R² − u²) du = 20 R² − 20³/3 (the sketch hands the rail on as
/// chords within 0.01 mm, hence 2e-3, as in the rail tests). Halfway up the loft's wall is on
/// the rail: 0.05 mm inside it is in the body, 0.05 mm outside it is not. Along `slant`, which
/// leaves the rim leaning in, each order still holds across the rim, and the solid is valid;
/// at g0 it creases there by atan(5 / 20), as the rail does.
#[test]
fn a_loft_along_a_rail_meets_the_extrusion_below_with_the_continuity_asked() {
    use solidcraft_kernel::PointClass;
    use std::f64::consts::PI;
    const R: f64 = 42.5;
    const C: f64 = 10.0 - R;
    let from_top = json!([{"sketch": "Top"}, {"sketch": "Small"}]);
    let neck = |rail: &str, g: &str| {
        neck_params(json!({"sections": from_top.clone(), "rails": [{"sketch": "Rail", "curves": [rail]}], "continuity": [g, "g0"]}))
    };
    let root = 10.0 * 37.5 + R * R / 2.0 * (20.0 / R).det_asin();
    let revolved = 20.0 * C * C + 2.0 * C * root + 20.0 * R * R - 8000.0 / 3.0;
    let expected = PI * 100.0 * 10.0 + PI * revolved;
    let crease = (5.0_f64 / 20.0).det_atan().to_degrees();
    for rail in ["bow", "slant"] {
        for g in ["g0", "g1", "g2", "g3"] {
            let mut s = stock_and_small_circle();
            let at = rail_from_the_rim(&mut s);
            run(&mut s, "solid.loft", neck(rail, g));
            let r = at(20.0);
            let points = [Vec3::new(r - 0.05, 0.0, 20.0), Vec3::new(r + 0.05, 0.0, 20.0)];
            let (volume, classes) = {
                let state = s.model.state();
                let stock = &state.body("Stock").unwrap().body;
                let validity = stock.validity();
                assert!(validity.is_empty(), "{rail} {g}: {validity:?}");
                (solidcraft_kernel::measure(stock).unwrap().volume, stock.classify_points(&points).unwrap())
            };
            let (order, angle, bend, change) = rim_seam(&mut s);
            eprintln!(
                "{rail} {g}: volume {volume}, order {order}, normal angle {angle:.3e} deg, curvature jump {bend:.3e} /mm, its change {change:.3e} /mm2"
            );
            let k = g[1..].parse::<u8>().unwrap();
            // At g0 the loft only follows the rail, which leaves the rim straight up (`bow`,
            // tangent to the wall but for the chords) or leaning in by the crease (`slant`).
            if k > 0 || rail == "slant" {
                assert_eq!(order, g, "{rail}: {order} {angle} {bend} {change}");
            }
            if k == 0 && rail == "slant" {
                assert!((angle - crease).abs() < 1e-3, "{g}: {angle} vs {crease}");
            }
            if k >= 1 {
                assert!(angle < 1e-4, "{rail} {g}: {angle}");
            }
            if k >= 2 {
                assert!(bend < 1e-6, "{rail} {g}: {bend}");
            }
            if k >= 3 {
                assert!(change < 1e-7, "{rail} {g}: {change}");
            }
            if rail == "bow" && k <= 1 {
                assert!((volume - expected).abs() < 2e-3 * expected, "{g}: volume {volume} vs {expected}");
                assert_eq!(classes, [PointClass::Inside, PointClass::Outside], "{g}");
            }
        }
    }
}

/// Three rails round the loft of [`a_loft_along_a_rail_meets_the_extrusion_below_with_the_continuity_asked`]
/// (#7830): in each of three sketches standing on the Z axis at 0°, 120° and 240°, the arc `bow`
/// of [`rail_from_the_rim`] (leaving the rim straight up, radius R = 42.5) or the straight
/// `slant`. solidcore's railed skin along three or more rails takes the ends too: each order
/// holds across the rim (the slants, which leave the rim leaning in, turn to square within
/// the rails' certified tolerance of it), and along the bows a g1 loft is the arcs' solid of revolution,
/// 1000π + π(20C² + 2C(375 + (R²/2) asin(20/R)) + 20R² − 8000/3) with C = 10 − R, within the
/// 2e-3 the rails' chords allow.
#[test]
fn a_loft_along_three_rails_meets_the_extrusion_below_with_the_continuity_asked() {
    use std::f64::consts::PI;
    const R: f64 = 42.5;
    const C: f64 = 10.0 - R;
    let at = |z: f64| C + (R * R - (z - 10.0) * (z - 10.0)).sqrt();
    let root = 10.0 * 37.5 + R * R / 2.0 * (20.0 / R).det_asin();
    let expected = PI * 100.0 * 10.0 + PI * (20.0 * C * C + 2.0 * C * root + 20.0 * R * R - 8000.0 / 3.0);
    let from_top = json!([{"sketch": "Top"}, {"sketch": "Small"}]);
    for rail in ["bow", "slant"] {
        for g in ["g1", "g2", "g3"] {
            let mut s = stock_and_small_circle();
            let mut rails = Vec::new();
            for (i, turn) in [0.0_f64, 120.0, 240.0].into_iter().enumerate() {
                let name = format!("Rail{i}");
                let (sin, cos) = turn.to_radians().det_sin_cos();
                // The sketch's x runs out from the axis at `turn`, its y up world Z.
                run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, 0], "x_dir": [cos, sin, 0], "y_dir": [0, 0, 1]}}));
                if rail == "bow" {
                    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 10], "end": [5, 30], "through": [at(20.0), 20], "id": "r"}));
                } else {
                    run(&mut s, "sketch.line", json!({"points": [[10, 10], [5, 30]], "ids": ["r"]}));
                }
                run(&mut s, "sketch.finish", json!({}));
                rails.push(json!({"sketch": name, "curves": ["r"]}));
            }
            run(&mut s, "solid.loft", neck_params(json!({"sections": from_top.clone(), "rails": rails, "continuity": [g, "g0"]})));
            let volume = {
                let state = s.model.state();
                let stock = &state.body("Stock").unwrap().body;
                let validity = stock.validity();
                assert!(validity.is_empty(), "{rail} {g}: {validity:?}");
                solidcraft_kernel::measure(stock).unwrap().volume
            };
            let (order, angle, bend, change) = rim_seam(&mut s);
            eprintln!(
                "3 x {rail} {g}: volume {volume}, order {order}, normal angle {angle:.3e} deg, curvature jump {bend:.3e} /mm, its change {change:.3e} /mm2"
            );
            assert_eq!(order, g, "{rail}: {order} {angle} {bend} {change}");
            let k = g[1..].parse::<u8>().unwrap();
            assert!(angle < 1e-4, "{rail} {g}: {angle}");
            if k >= 2 {
                assert!(bend < 1e-6, "{rail} {g}: {bend}");
            }
            if k >= 3 {
                // Three orders under the analysis's 0.001 /mm²: along the slants the change of
                // curvature beside the rim reaches 1e3 /mm² (the walls turn from square to the
                // rails within the certified tolerance), and the analysis's foot points read
                // it to about 1e-10 of that.
                assert!(change < 1e-6, "{rail} {g}: {change}");
            }
            if rail == "bow" && k == 1 {
                assert!((volume - expected).abs() < 2e-3 * expected, "volume {volume} vs {expected}");
            }
        }
    }
}

/// The loft of [`a_loft_along_three_rails_meets_the_extrusion_below_with_the_continuity_asked`]
/// along three rails that are not alike: the arc at 0° bulges out to 14 halfway up, the two at
/// 120° and 240° to 9. Each order holds across the rim, and halfway up the wall is on every
/// rail: 0.05 mm inside it is in the body, 0.05 mm outside it is not. Rails and sections are the
/// same seen in the plane y = 0, so the body is too, and its centroid lies in that plane, on the
/// bulging rail's side.
#[test]
fn a_loft_along_three_unlike_rails_keeps_to_them_with_the_continuity_asked() {
    use solidcraft_kernel::PointClass;
    let rails_at = [(0.0_f64, 14.0), (120.0, 9.0), (240.0, 9.0)];
    let from_top = json!([{"sketch": "Top"}, {"sketch": "Small"}]);
    for g in ["g1", "g2", "g3"] {
        let mut s = stock_and_small_circle();
        let mut rails = Vec::new();
        let mut points = Vec::new();
        for (i, (turn, out)) in rails_at.into_iter().enumerate() {
            let name = format!("Rail{i}");
            let (sin, cos) = turn.to_radians().det_sin_cos();
            run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, 0], "x_dir": [cos, sin, 0], "y_dir": [0, 0, 1]}}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [10, 10], "end": [5, 30], "through": [out, 20], "id": "r"}));
            run(&mut s, "sketch.finish", json!({}));
            rails.push(json!({"sketch": name, "curves": ["r"]}));
            for r in [out - 0.05, out + 0.05] {
                points.push(Vec3::new(r * cos, r * sin, 20.0));
            }
        }
        run(&mut s, "solid.loft", neck_params(json!({"sections": from_top.clone(), "rails": rails, "continuity": [g, "g0"]})));
        let (centroid, classes) = {
            let state = s.model.state();
            let stock = &state.body("Stock").unwrap().body;
            let validity = stock.validity();
            assert!(validity.is_empty(), "{g}: {validity:?}");
            (solidcraft_kernel::measure(stock).unwrap().centroid, stock.classify_points(&points).unwrap())
        };
        let (order, angle, bend, change) = rim_seam(&mut s);
        eprintln!("unlike rails {g}: centroid {centroid:?}, order {order}, {angle:.3e} deg, {bend:.3e} /mm, {change:.3e} /mm2");
        assert_eq!(order, g, "{order} {angle} {bend} {change}");
        assert_eq!(classes, [PointClass::Inside, PointClass::Outside].repeat(3), "{g}");
        assert!(centroid.y.abs() < 1e-3 && centroid.x > 0.1, "{g}: {centroid:?}");
    }
}

/// A loft end above g0 on a body's face follows the faces beside it (#20545). Straight walls
/// square to the face (a disc's cylinder, an ellipse's splines extruded along the face's
/// normal) take g1 to g3 as the face's extrusion does. Walls drafted at one angle (a disc and a
/// block extruded with a taper: a cone, and four planes meeting at sharp corners) take g1 to g3
/// along the face's outline drafted alike, and the seam on the rim is measured: the order the
/// analysis finds is the one asked, with each asked measure four orders of magnitude under
/// its tolerance, as on square walls. A block whose top edge is rounded is refused above g0,
/// naming the end, and the design is left as it was; g0 still builds. A section drawn in a
/// sketch is never checked.
#[test]
fn a_loft_end_above_g0_on_a_face_follows_square_and_drafted_walls() {
    let stock = |profile: &dyn Fn(&mut Session), extrude: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        profile(&mut s);
        run(&mut s, "sketch.finish", json!({}));
        let mut e = json!({"sketch": "Base", "distance": 10, "operation": "new", "body_name": "Stock"});
        for (k, v) in extrude.as_object().unwrap() {
            e[k.as_str()] = v.clone();
        }
        run(&mut s, "solid.extrude", e);
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "name": "Small"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let disc = |s: &mut Session| {
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    };
    let ellipse = |s: &mut Session| {
        run(s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 6}));
    };
    let block = |s: &mut Session| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    };
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Stock").unwrap().body).unwrap().volume;
    for (what, profile) in [("disc", &disc as &dyn Fn(&mut Session)), ("ellipse", &ellipse)] {
        for g in ["g1", "g2", "g3"] {
            let mut s = stock(profile, json!({}));
            let before = volume(&s);
            run(&mut s, "solid.loft", neck_params(json!({"continuity": [g, "g0"]})));
            assert!(volume(&s) > before, "{what}, {g}: the neck is joined on");
        }
    }
    // Drafted walls: the rim point the seam is measured at, on the top face's edge (a positive
    // taper grows the profile away from the start).
    let grown = 10.0 * (1.0 + 5.0_f64.to_radians().det_tan());
    let shrunk = 10.0 * (1.0 - 5.0_f64.to_radians().det_tan());
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let mut seen = Vec::new();
    // (the last entry lofts to the face, so its last end follows the walls)
    for (what, profile, taper, rim, last) in [
        ("disc out", &disc as &dyn Fn(&mut Session), "5 deg", [grown * h, grown * h, 10.0], false),
        ("disc in", &disc, "-5 deg", [shrunk * h, shrunk * h, 10.0], false),
        ("block in", &block, "-5 deg", [shrunk, 0.0, 10.0], false),
        ("disc in, last end", &disc, "-5 deg", [shrunk * h, shrunk * h, 10.0], true),
    ] {
        for g in ["g1", "g2", "g3"] {
            let mut s = stock(profile, json!({"taper": taper}));
            let before = volume(&s);
            let params = if last {
                json!({"sections": [{"sketch": "Small"}, {"face": [0, 0, 10], "body": "Stock"}], "continuity": ["g0", g]})
            } else {
                json!({"continuity": [g, "g0"]})
            };
            run(&mut s, "solid.loft", neck_params(params));
            assert!(volume(&s) > before, "{what}, {g}: the neck is joined on");
            let validity = s.model.state().body("Stock").unwrap().body.validity();
            assert!(validity.is_empty(), "{what}, {g}: {validity:?}");
            let v = run(&mut s, "inspect.continuity", json!({"body": "Stock", "edges": [rim], "samples": 65}));
            let e = v["bodies"][0]["edges"].as_array().and_then(|a| a.first()).cloned().unwrap_or_default();
            let at = |k: &str| e[k]["value"].as_f64().unwrap_or(f64::NAN);
            let order = e["order"].as_str().unwrap_or_default().to_string();
            seen.push((what, g, order, at("normal_angle_deg"), at("curvature_jump_per_mm"), at("curvature_change_jump_per_mm2")));
        }
    }
    for (what, g, order, angle, bend, change) in &seen {
        eprintln!("{what} {g}: order {order}, normal angle {angle:.3e} deg, curvature jump {bend:.3e} /mm, its change {change:.3e} /mm2");
    }
    for (what, g, order, angle, bend, change) in &seen {
        assert_eq!(order, g, "{what}: {seen:?}");
        let k = g[1..].parse::<u8>().unwrap();
        assert!(*angle < 1e-4, "{what} {g}: {angle}");
        if k >= 2 {
            assert!(*bend < 1e-6, "{what} {g}: {bend}");
        }
        if k >= 3 {
            assert!(*change < 1e-7, "{what} {g}: {change}");
        }
    }
    let mut rounded = stock(&block, json!({}));
    run(&mut rounded, "solid.fillet", json!({"edges": [[10, 0, 10]], "radius": 2, "body": "Stock"}));
    let before = rounded.doc.to_json();
    for (ends, which) in [(["g1", "g0"], "first"), (["g0", "g2"], "last")] {
        let sections = if which == "first" {
            json!([{"face": [0, 0, 10], "body": "Stock"}, {"sketch": "Small"}])
        } else {
            json!([{"sketch": "Small"}, {"face": [0, 0, 10], "body": "Stock"}])
        };
        let e = rounded.execute("solid.loft", &neck_params(json!({"sections": sections, "continuity": ends}))).unwrap_err().to_string();
        assert!(e.contains(&format!("the loft's {which} section is a face whose neighbouring faces are not straight or drafted walls")), "{e}");
        assert_eq!(rounded.doc.to_json(), before, "{e}");
    }
    run(&mut rounded, "solid.loft", neck_params(json!({"continuity": ["g0", "g0"]})));
    // The same outline drawn in a sketch above the tapered stock is not a face: it is lofted from.
    let mut s = stock(&disc, json!({"taper": "5 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Top"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 9}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.loft",
        neck_params(
            json!({"sections": [{"sketch": "Top"}, {"sketch": "Small"}], "continuity": ["g2", "g0"], "operation": "new", "body_name": "Neck"}),
        ),
    );
}

/// What a loft's continuity is refused with: a word past g3 or not two of them, and beside an end
/// angle, connectors or guide rails, which it does not take yet; the design is left as it was.
#[test]
fn a_loft_s_continuity_is_refused_where_it_does_not_apply() {
    let mut s = stock_and_small_circle();
    let before = s.doc.to_json();
    for extra in [
        json!({"continuity": ["g4", "g0"]}),
        json!({"continuity": ["g1"]}),
        json!({"continuity": "g1"}),
        json!({"continuity": ["fast", "g0"]}),
        json!({"continuity": ["g1", "g0"], "leave": [{"angle": 10}, null]}),
    ] {
        let e = s.execute("solid.loft", &neck_params(extra.clone())).unwrap_err().to_string();
        assert!(!e.is_empty(), "{extra}");
        assert_eq!(s.doc.to_json(), before, "{extra}: {e}");
    }
}

/// A loft with an end above g0 (#20545) shows no angle or strength arrows at either end: they
/// measure against the loft without a continuity, which it then is not, as Surface Loft's.
#[test]
fn a_loft_with_an_end_above_g0_takes_no_end_arrows() {
    let s = square_and_circle();
    let plain = s.loft_handles("solid.loft", &square_to_circle_params("solid.loft", json!({}))).unwrap();
    assert!(plain.ends.iter().all(|e| e.angle_refused.is_none() && e.strength_refused.is_none()), "{:?}", plain.ends);
    for continuity in [json!(["g1", "g0"]), json!(["g0", "g3"])] {
        let h = s.loft_handles("solid.loft", &square_to_circle_params("solid.loft", json!({"continuity": continuity}))).unwrap();
        assert_eq!(h.ends.len(), 2);
        assert!(h.ends.iter().all(|e| e.angle_refused.is_some() && e.strength_refused.is_some()), "{continuity}: {:?}", h.ends);
    }
}

/// Two open zig-zag 3D sketch polylines, A through (0,0,0), (10,0,2), (20,0,0), (30,0,2),
/// (40,0,0) and B the same at y = 20 (#34055), lofted as a surface with and without one
/// connector.
fn zig_zag_surface_loft(connectors: Value) -> Result<Session, String> {
    let mut s = Session::default();
    for (name, y) in [("A", 0.0), ("B", 20.0)] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, y, 0], [10, y, 2], [20, y, 0], [30, y, 2], [40, y, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let curves = json!(["w1", "w2", "w3", "w4"]);
    let p = json!({"sections": [{"sketch": "A", "curves": curves}, {"sketch": "B", "curves": curves}], "connectors": connectors, "body_name": "L"});
    s.execute("surface.loft", &p).map_err(|e| e.to_string())?;
    Ok(s)
}

/// Whether the body `name` has an edge from `a` to `b` (either way round).
fn has_edge(s: &Session, name: &str, a: [f64; 3], b: [f64; 3]) -> bool {
    let st = s.model.state();
    let body = st.bodies.iter().find(|m| m.name == name).unwrap();
    let near = |p: Vec3, q: [f64; 3]| (p.x - q[0]).det_hypot(p.y - q[1]).det_hypot(p.z - q[2]) < 1e-6;
    body.body.edge_ends(1e-3).unwrap().iter().any(|[p, q]| (near(*p, a) && near(*q, b)) || (near(*p, b) && near(*q, a)))
}

/// A connector on sections drawn in 3D sketches pairs their points as on planar sections
/// (#34055): joining A's second vertex (the end of `w1`) to B's third (the end of `w2`), the
/// surface has an edge from (10,0,2) to (20,20,0), and no longer the straight one from (10,0,2)
/// to (10,20,2) that the loft without connectors pairs them with. Before it, A's one curve is
/// halved at (5,0,1) to meet B's two; after it, B's last curve is halved at (35,20,1) to meet
/// A's three (solidcore's 3D section match), so (5,0,1) runs to (10,20,2) and (40,0,0) to
/// (40,20,0).
#[test]
fn a_connector_pairs_3d_sketch_sections_of_a_surface_loft() {
    let plain = zig_zag_surface_loft(json!([])).unwrap();
    assert!(has_edge(&plain, "L", [10.0, 0.0, 2.0], [10.0, 20.0, 2.0]));
    assert!(!has_edge(&plain, "L", [10.0, 0.0, 2.0], [20.0, 20.0, 0.0]));
    let joined = zig_zag_surface_loft(json!([[{"curve": "w1", "at": 1}, {"curve": "w2", "at": 1}]])).unwrap();
    assert!(has_edge(&joined, "L", [10.0, 0.0, 2.0], [20.0, 20.0, 0.0]));
    assert!(has_edge(&joined, "L", [5.0, 0.0, 1.0], [10.0, 20.0, 2.0]));
    assert!(has_edge(&joined, "L", [30.0, 0.0, 2.0], [35.0, 20.0, 1.0]));
    assert!(has_edge(&joined, "L", [40.0, 0.0, 0.0], [40.0, 20.0, 0.0]));
    assert!(!has_edge(&joined, "L", [10.0, 0.0, 2.0], [10.0, 20.0, 2.0]));
    // A connector inside curves: half way along A's `w2`, (15,0,1), to half way along B's `w3`,
    // (25,20,1). Both sections run straight through those points, so the walls either side meet
    // smoothly there and the match shows at the corners. Before them A has two runs (`w1` and
    // half of `w2`) and B three: A's longer, `w1` (√104 against √26), is halved at (5,0,1), so
    // (5,0,1) runs to (10,20,2) and A's corner (10,0,2) to B's (20,20,0). After them A has three
    // (half of `w2`, `w3`, `w4`) and B two (half of `w3`, `w4`): B's longer, `w4`, is halved at
    // (35,20,1), so A's corner (20,0,0) runs to B's (30,20,2) and (30,0,2) to (35,20,1).
    let inside = zig_zag_surface_loft(json!([[{"curve": "w2", "at": 0.5}, {"curve": "w3", "at": 0.5}]])).unwrap();
    assert!(has_edge(&inside, "L", [5.0, 0.0, 1.0], [10.0, 20.0, 2.0]));
    assert!(has_edge(&inside, "L", [10.0, 0.0, 2.0], [20.0, 20.0, 0.0]));
    assert!(has_edge(&inside, "L", [20.0, 0.0, 0.0], [30.0, 20.0, 2.0]));
    assert!(has_edge(&inside, "L", [30.0, 0.0, 2.0], [35.0, 20.0, 1.0]));
    assert!(!has_edge(&inside, "L", [20.0, 0.0, 0.0], [20.0, 20.0, 0.0]));
}

/// A connector between a planar sketch section and one drawn in a 3D sketch (#34055): the zig-zag
/// A drawn on the XZ plane instead (its sketch's x runs along the world's x and its y against z,
/// so its corners are the same points) and B in a 3D sketch, in either order. The corners are those of
/// the two 3D sketches, so the pairs are too: joining A's (10,0,2) to B's (20,20,0) gives that
/// edge, (5,0,1)–(10,20,2) before it and (30,0,2)–(35,20,1) after it, and takes away the plain
/// loft's (10,0,2)–(10,20,2).
#[test]
fn a_connector_pairs_a_planar_section_with_a_3d_sketch_section() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "A"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, -2], [20, 0], [30, -2], [40, 0]], "ids": ["w1", "w2", "w3", "w4"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "B"}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 20, 0], [10, 20, 2], [20, 20, 0], [30, 20, 2], [40, 20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let curves = json!(["w1", "w2", "w3", "w4"]);
    let (a, b) = (json!({"sketch": "A", "curves": curves}), json!({"sketch": "B", "curves": curves}));
    let (on_a, on_b) = (json!({"curve": "w1", "at": 1}), json!({"curve": "w2", "at": 1}));
    run(&mut s, "surface.loft", json!({"sections": [a, b], "body_name": "Plain"}));
    assert!(has_edge(&s, "Plain", [10.0, 0.0, 2.0], [10.0, 20.0, 2.0]));
    assert!(!has_edge(&s, "Plain", [10.0, 0.0, 2.0], [20.0, 20.0, 0.0]));
    run(&mut s, "surface.loft", json!({"sections": [a, b], "connectors": [[on_a, on_b]], "body_name": "Joined"}));
    run(&mut s, "surface.loft", json!({"sections": [b, a], "connectors": [[on_b, on_a]], "body_name": "Turned"}));
    for name in ["Joined", "Turned"] {
        assert!(has_edge(&s, name, [10.0, 0.0, 2.0], [20.0, 20.0, 0.0]), "{name}");
        assert!(has_edge(&s, name, [5.0, 0.0, 1.0], [10.0, 20.0, 2.0]), "{name}");
        assert!(has_edge(&s, name, [30.0, 0.0, 2.0], [35.0, 20.0, 1.0]), "{name}");
        assert!(!has_edge(&s, name, [10.0, 0.0, 2.0], [10.0, 20.0, 2.0]), "{name}");
    }
}

/// A connector never turns the walls over (#34055). A is the zigzag (0,0,0), (10,0,2), (20,0,0),
/// (30,0,2) and B the same at y = 20 or -20, joined at their second points. A is drawn on a plane,
/// in a 3D sketch, or as two lines on the plane with a 3D line after them. With the connector as
/// without, each wall faces the same side, a Thicken goes the same way, and so does the wall once
/// it is stitched to a loft from A the other way. Each section is drawn from either end as well
/// (`back`: A, B), and the match may turn B round. From the planar A the walls face up, its
/// direction crossed with its sketch's normal, whichever side B is on and way it runs; drawn from
/// its other end, they face down.
#[test]
fn a_connector_keeps_the_side_the_walls_face() {
    let made = |first: &str, y: f64, back: [bool; 2], connectors: Value| {
        let mut s = Session::default();
        let turned = |mut points: Vec<Value>, back: bool| {
            if back {
                points.reverse();
            }
            points
        };
        let at_y =
            |y: f64, back: bool| json!({"points": turned(vec![json!([0, y, 0]), json!([10, y, 2]), json!([20, y, 0]), json!([30, y, 2])], back)});
        for (name, y) in [("B", y), ("C", -y)] {
            run(&mut s, "sketch.create3d", json!({"name": name}));
            run(&mut s, "sketch.line3d", at_y(y, back[1]));
            run(&mut s, "sketch.finish", json!({}));
        }
        let mut curves = vec![json!("w1"), json!("w2"), json!("w3")];
        if first == "3D" {
            run(&mut s, "sketch.create3d", json!({"name": "A"}));
            run(&mut s, "sketch.line3d", at_y(0.0, back[0]));
        } else {
            let mixed = first == "mixed";
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "A"}));
            let points = turned(vec![json!([0, 0]), json!([10, -2]), json!([20, 0]), json!([30, -2])], back[0]);
            let ids = ["w1", "w2", "w3"];
            let lines = if mixed { 2 } else { 3 };
            run(&mut s, "sketch.line", json!({"points": points[..=lines], "ids": ids[..lines]}));
            if mixed {
                run(&mut s, "sketch.options", json!({"sketch_3d": true}));
                curves[2] = run(&mut s, "sketch.line3d", json!({"points": [[20, 0, 0], [30, 0, 2]]}))["curves"][0].clone();
            }
        }
        run(&mut s, "sketch.finish", json!({}));
        let on_a = json!({"sketch": "A", "curves": curves});
        let to = |name: &str| json!([on_a, {"sketch": name, "curves": ["w1", "w2", "w3"]}]);
        run(&mut s, "surface.loft", json!({"sections": to("B"), "connectors": connectors, "body_name": "Wall"}));
        let normals = |s: &mut Session| -> Vec<[f64; 3]> {
            let at = run(s, "inspect.classify_points", json!({"body": "Wall", "points": [[5, y / 2.0, 1], [15, y / 2.0, 1], [25, y / 2.0, 1]]}));
            let results = at["results"].as_array().unwrap();
            assert!(results.iter().all(|r| r["class"] == "on"), "{first} to y = {y}: {at}");
            results.iter().map(|r| serde_json::from_value(r["normal"].clone()).unwrap()).collect()
        };
        let sheet = normals(&mut s);
        run(&mut s, "surface.thicken", json!({"bodies": ["Wall"], "thickness": 1, "body_name": "Thick"}));
        let thick = solidcraft_kernel::measure(&s.world_state().unwrap().body("Thick").unwrap().body).unwrap().bbox;
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "surface.loft", json!({"sections": to("C"), "body_name": "Other"}));
        run(&mut s, "surface.stitch", json!({"bodies": ["Wall", "Other"]}));
        let sewn = normals(&mut s);
        (sheet, [thick.min.z, thick.max.z], sewn)
    };
    // The second point of a section, (10, _, 2), on the curve that ends there.
    let on = |back: bool| json!({"curve": if back { "w2" } else { "w1" }, "at": 1});
    for first in ["planar", "3D", "mixed"] {
        for y in [20.0, -20.0] {
            for back in [[false, false], [false, true], [true, false], [true, true]] {
                // The mixed A is drawn one way only: its 3D line comes last.
                if first == "mixed" && back[0] {
                    continue;
                }
                let label = format!("{first} to y = {y}, from the other end {back:?}");
                let (sheet, thick, sewn) = made(first, y, back, json!([]));
                let joined = made(first, y, back, json!([[on(back[0]), on(back[1])]]));
                let same = |a: &[[f64; 3]], b: &[[f64; 3]]| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
                assert!(same(&sheet, &joined.0), "{label}: {sheet:?} without, {:?} with", joined.0);
                assert!(thick.iter().zip(joined.1).all(|(a, b)| (a - b).abs() < 1e-6), "{label}, thickened: {thick:?}, {:?}", joined.1);
                assert!(same(&sewn, &joined.2), "{label}, stitched: {sewn:?} without, {:?} with", joined.2);
                if first == "planar" {
                    // Each wall is a plane rising 2 over 10: its normal's z is 5 / sqrt(26).
                    let up = if back[0] { -5.0 } else { 5.0 } / 26f64.sqrt();
                    assert!(sheet.iter().all(|n| (n[2] - up).abs() < 1e-9), "{label}: {sheet:?}");
                }
            }
        }
    }
}

/// A connector part way along a 3D arc (#34055): A is the quarter circle of radius 20 about the
/// origin in y = 0, from (20,0,0) to (0,0,20), and B the two lines (20,20,0), (15,20,15),
/// (0,20,20). An arc's parameter is its angle, so the point at a third of A is at 30°, (20 cos
/// 30°, 0, 20 sin 30°) = (10√3, 0, 10). Joined to B's corner, the end of `w1`, the surface has the
/// edge from there to (15,20,15). Without the connector the arc is halved to meet B's two lines,
/// so the corner's edge comes from the arc's middle at 45°, (10√2, 0, 10√2).
#[test]
fn a_connector_part_way_along_a_3d_arc_is_at_its_angle() {
    let mut s = Session::default();
    let h = 200f64.sqrt();
    run(&mut s, "sketch.create3d", json!({"name": "A"}));
    let arc = run(&mut s, "sketch.arc3d", json!({"start": [20, 0, 0], "through": [h, 0, h], "end": [0, 0, 20]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "B"}));
    run(&mut s, "sketch.line3d", json!({"points": [[20, 20, 0], [15, 20, 15], [0, 20, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "A", "curves": [arc]}, {"sketch": "B", "curves": ["w1", "w2"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Plain"}));
    let third = [10.0 * 3f64.sqrt(), 0.0, 10.0];
    let corner = [15.0, 20.0, 15.0];
    assert!(has_edge(&s, "Plain", [h, 0.0, h], corner));
    let connectors = json!([[{"curve": arc, "at": 1.0 / 3.0}, {"curve": "w1", "at": 1}]]);
    run(&mut s, "surface.loft", json!({"sections": sections, "connectors": connectors, "body_name": "Joined"}));
    assert!(has_edge(&s, "Joined", third, corner));
    assert!(!has_edge(&s, "Joined", [h, 0.0, h], corner));
}

/// A connector on a curve drawn on the sketch's plane, in a section that leaves the plane
/// further on (#34055): A is the lines `p1`, (0,0,0) to (10,0,2), and `p2`, on to (20,0,0), drawn
/// on the XZ plane, and a 3D line drawn in the same sketch on to (30,5,6); B is the same points at y + 20 in a
/// 3D sketch. Joining the end of `p1` to B's third vertex halves `p1` at (5,0,1) and B's last line
/// at (25,22.5,3). Joining the middle of `p2`, (15,0,1), to that vertex halves only B's last line.
/// The 3D line takes a connector too.
#[test]
fn a_connector_on_a_planar_curve_of_a_section_that_leaves_its_plane() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "A"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, -2], [20, 0]], "ids": ["p1", "p2"]}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let on = run(&mut s, "sketch.line3d", json!({"points": [[20, 0, 0], [30, 5, 6]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "B"}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 20, 0], [10, 20, 2], [20, 20, 0], [30, 25, 6]]}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "A", "curves": ["p1", "p2", on]}, {"sketch": "B", "curves": ["w1", "w2", "w3"]}]);
    for (name, curve, at) in [("End", "p1", 1.0), ("Middle", "p2", 0.5)] {
        let connectors = json!([[{"curve": curve, "at": at}, {"curve": "w2", "at": 1}]]);
        run(&mut s, "surface.loft", json!({"sections": sections, "connectors": connectors, "body_name": name}));
    }
    assert!(has_edge(&s, "End", [10.0, 0.0, 2.0], [20.0, 20.0, 0.0]));
    assert!(has_edge(&s, "End", [5.0, 0.0, 1.0], [10.0, 20.0, 2.0]));
    assert!(has_edge(&s, "End", [20.0, 0.0, 0.0], [25.0, 22.5, 3.0]));
    assert!(has_edge(&s, "Middle", [15.0, 0.0, 1.0], [20.0, 20.0, 0.0]));
    assert!(has_edge(&s, "Middle", [10.0, 0.0, 2.0], [10.0, 20.0, 2.0]));
    assert!(has_edge(&s, "Middle", [20.0, 0.0, 0.0], [25.0, 22.5, 3.0]));
    // On the 3D line itself: its middle, (25,2.5,3), joined to the same vertex.
    let connectors = json!([[{"curve": on, "at": 0.5}, {"curve": "w2", "at": 1}]]);
    run(&mut s, "surface.loft", json!({"sections": sections, "connectors": connectors, "body_name": "Wire"}));
    assert!(has_edge(&s, "Wire", [25.0, 2.5, 3.0], [20.0, 20.0, 0.0]));
    assert!(!has_edge(&s, "Wire", [20.0, 0.0, 0.0], [20.0, 20.0, 0.0]));
}

/// A connector on a curve of a section that crosses itself exactly there is on that curve
/// (#36244). A is the lines `w1` to `w4` through (0,0), (30,0), (30,20), (15,20) and (15,-20): `w4`
/// crosses `w1` at (15,0), the middle of both. B is a section like it that does not cross. The
/// loft pairs the middles of A's `w4` and B's already, so a connector between them changes
/// nothing. It used to be taken on `w1`, and the walls came out 506 mm2 larger.
///
/// `loft-connector-crossing-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI, which made
/// 3625.757921 mm2 of it. Opened now it keeps that shape, rebuilt too, until a
/// connector or a section of it is changed.
#[test]
fn a_connector_where_a_section_crosses_itself_is_on_the_curve_it_names() {
    let area = |s: &mut Session, name: &str| run(s, "inspect.measure", json!({"bodies": [name]}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    let curves = json!(["w1", "w2", "w3", "w4"]);
    let sections = json!([{"sketch": "A", "curves": curves}, {"sketch": "B", "curves": curves}]);
    let connectors = json!([[{"curve": "w4", "at": 0.5}, {"curve": "w4", "at": 0.5}]]);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-connector-crossing-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 3625.7579206161267;
    assert!((area(&mut s, "L") - saved).abs() < 1e-6 * saved, "opened: {}", area(&mut s, "L"));
    s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((area(&mut s, "L") - saved).abs() < 1e-6 * saved, "rebuilt: {}", area(&mut s, "L"));
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Plain"}));
    let plain = area(&mut s, "Plain");
    assert!(saved - plain > 500.0, "0.69.0 took the point on `w1`: {plain}");
    run(&mut s, "surface.loft", json!({"sections": sections, "connectors": connectors, "body_name": "Joined"}));
    assert!((area(&mut s, "Joined") - plain).abs() < 1e-6 * plain, "{} vs {plain}", area(&mut s, "Joined"));
    // An edit that says nothing of the connectors, or gives the same ones, keeps the saved shape.
    let mut edit = |more: Value| {
        let mut params = json!({"sections": sections, "body_name": "L"});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params}));
        area(&mut s, "L")
    };
    for same in [json!({}), json!({"connectors": connectors})] {
        let kept = edit(same.clone());
        assert!((kept - saved).abs() < 1e-6 * saved, "{same}: {kept} vs {saved}");
    }
    // The window's dots, asked for by the parameters of an edit of it, are the saved loft's too.
    let params = json!({"sections": sections, "connectors": connectors, "body_name": "L"});
    let stored = serde_json::to_value(s.loft_handles_of_at("Loft", None).unwrap()).unwrap();
    let edited = serde_json::to_value(s.loft_handles_editing(Some("Loft"), "surface.loft", &params, None).unwrap()).unwrap();
    assert_eq!(edited["connectors"], stored["connectors"]);
    assert_ne!(serde_json::to_value(s.loft_handles("surface.loft", &params).unwrap()).unwrap()["connectors"], stored["connectors"]);
    // `timeline.edit` with the same connectors, given without the mark, keeps the shape as well.
    let given = json!([{"points": connectors[0]}]);
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"connectors": given}}));
    assert!((area(&mut s, "L") - saved).abs() < 1e-6 * saved, "timeline.edit: {}", area(&mut s, "L"));
    // Taken away and given anew, it is on its curve.
    let mut edit = |more: Value| {
        let mut params = json!({"sections": sections, "body_name": "L"});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(&mut s, "timeline.redefine", json!({"feature": "Loft", "command": "surface.loft", "params": params}));
    };
    edit(json!({"connectors": []}));
    edit(json!({"connectors": connectors}));
    assert!((area(&mut s, "L") - plain).abs() < 1e-6 * plain, "edited: {} vs {plain}", area(&mut s, "L"));

    // The same sections drawn in 3D sketches, and a planar one beside a 3D one.
    for (name, y, x) in [("A3", 0.0, 15.0), ("B3", 20.0, 60.0)] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, y, 0], [30, y, 0], [30, y, 20], [x, y, 20], [x, y, -20]]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    // (B is on the other side of A than B3: the same loft, mirrored)
    for (name, first) in [("Space", "A3"), ("Mixed", "A")] {
        let sections = json!([{"sketch": first, "curves": curves}, {"sketch": "B3", "curves": curves}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "connectors": connectors, "body_name": name}));
        assert!((area(&mut s, name) - plain).abs() < 1e-6 * plain, "{name}: {} vs {plain}", area(&mut s, name));
    }
}

/// `timeline.edit` that gives a saved loft other sections, and says nothing of its connectors, puts
/// the connectors on the curves they name, as the same loft made new has them (#36244): the
/// sections of the loft saved by 0.69.0, swapped, went on being joined at the wrong point.
#[test]
fn a_saved_loft_given_other_sections_takes_its_connectors_on_their_curves() {
    let area = |s: &mut Session, name: &str| run(s, "inspect.measure", json!({"bodies": [name]}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    let curves = json!(["w1", "w2", "w3", "w4"]);
    let swapped = json!([{"sketch": "B", "curves": curves}, {"sketch": "A", "curves": curves}]);
    let connectors = json!([[{"curve": "w4", "at": 0.5}, {"curve": "w4", "at": 0.5}]]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-connector-crossing-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "surface.loft", json!({"sections": swapped, "connectors": connectors, "body_name": "New"}));
    let new = area(&mut s, "New");
    // (an edit takes the sections as the document holds them)
    let loft = s.doc.features.iter().find(|f| f.name == "Loft").unwrap();
    let solidcraft_doc::FeatureKind::SurfaceLoft { sections, .. } = &loft.kind else { panic!("{:?}", loft.kind) };
    let other: Vec<_> = sections.iter().rev().cloned().collect();
    run(&mut s, "timeline.edit", json!({"feature": "Loft", "set": {"sections": other}}));
    let edited = area(&mut s, "L");
    assert!((edited - new).abs() < 1e-6 * new, "edited: {edited}, made new: {new}");
}

/// A connector on a planar curve that crosses itself is at the fraction it names, not at the other
/// pass through the same point (#36244). A's spline has six spans of equal share and passes (0,0) at
/// 1/6 and 5/6; B's does not cross itself. What to expect comes from the same sections drawn in 3D
/// sketches, where a point is taken by its span and fraction alone, and from the loft without it.
#[test]
fn a_connector_on_a_planar_curve_that_crosses_itself_is_at_its_fraction() {
    let mut s = Session::default();
    let a = [[-20, -10], [0, 0], [12, 14], [0, 22], [-12, 14], [0, 0], [20, -10]];
    let b = [[-20, -10], [-10, 0], [0, 6], [6, 10], [12, 6], [20, 0], [30, -10]];
    let mut sections = Vec::new();
    for space in [false, true] {
        let mut pair = Vec::new();
        for (name, y, points) in [("A", 0, a), ("B", 30, b)] {
            let name = format!("{name}{space}");
            let made = if space {
                run(&mut s, "sketch.create3d", json!({"name": name}));
                run(&mut s, "sketch.spline3d", json!({"points": points.map(|[x, z]| [x, y, z])}))
            } else {
                run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
                run(&mut s, "sketch.spline.fit_point", json!({"points": points}))
            };
            run(&mut s, "sketch.finish", json!({}));
            pair.push(json!({"sketch": name, "curves": made["curves"]}));
        }
        sections.push(pair);
    }
    let mut area = |pair: &[Value], at: Option<f64>| {
        let connectors: Vec<Value> =
            at.iter().map(|at| json!([{"curve": pair[0]["curves"][0], "at": at}, {"curve": pair[1]["curves"][0], "at": at}])).collect();
        run(&mut s, "surface.loft", json!({"sections": pair, "connectors": connectors, "body_name": "L"}));
        let made = s.doc.features.last().unwrap().name.clone();
        let area = run(&mut s, "inspect.measure", json!({"bodies": ["L"]}))["bodies"][0]["area_mm2"].as_f64().unwrap();
        run(&mut s, "timeline.delete", json!({"feature": made}));
        area
    };
    let plain = area(&sections[0], None);
    for at in [1.0 / 6.0, 5.0 / 6.0] {
        let (planar, space) = (area(&sections[0], Some(at)), area(&sections[1], Some(at)));
        // (taken at the other pass, it comes out 7% larger)
        assert!((planar - plain).abs() < 0.02 * plain, "at {at}: {planar}, {plain} without a connector");
        assert!((planar - space).abs() < 0.02 * plain, "at {at}: {planar}, {space} in 3D sketches");
    }
}

/// Curves of a section meet up to 0.001 mm apart, and a connector on either side of such a gap is
/// taken like one where they meet exactly, whatever the curve after the gap is, whichever way round
/// the section's curves are listed. A is the line (0,0,0) to (10,0,2), then a line, an arc or a
/// spline from (10,gap,2) to (20,0,0), then the line to (30,5,6); B is three lines 20 to 25 mm
/// away. Closing the gap moves no point more than 0.001 mm, so the area moves by less than that
/// times the sections' 70 mm. Where the gap cannot be closed (two arcs of 350 degrees, whose far
/// sides would move eleven times the gap), the refusal says what to do.
#[test]
fn connectors_are_taken_beside_a_small_gap_between_a_3d_sections_curves() {
    let sections = |s: &mut Session, name: &str, curves: &[(&str, Value)]| {
        run(s, "sketch.create3d", json!({"name": name}));
        for (id, p) in curves {
            run(s, id, p.clone());
        }
        run(s, "sketch.finish", json!({}));
    };
    let area = |kind: &str, gap: f64, at: f64, turned: bool| {
        let mut s = Session::default();
        let middle = match kind {
            "line" => ("sketch.line3d", json!({"points": [[10, gap, 2], [20, 0, 0]]})),
            "arc" => ("sketch.arc3d", json!({"start": [10, gap, 2], "through": [16, 1, 4], "end": [20, 0, 0]})),
            _ => ("sketch.spline3d", json!({"points": [[10, gap, 2], [14, 1, 3], [20, 0, 0]]})),
        };
        let a =
            [("sketch.line3d", json!({"points": [[0, 0, 0], [10, 0, 2]]})), middle, ("sketch.line3d", json!({"points": [[20, 0, 0], [30, 5, 6]]}))];
        sections(&mut s, "A", &a);
        sections(&mut s, "B", &[("sketch.line3d", json!({"points": [[0, 20, 0], [10, 20, 2], [20, 20, 0], [30, 25, 6]]}))]);
        let curves = if turned { json!(["w3", "w2", "w1"]) } else { json!(["w1", "w2", "w3"]) };
        let p = json!({
            "sections": [{"sketch": "A", "curves": curves}, {"sketch": "B", "curves": ["w1", "w2", "w3"]}],
            "connectors": [[{"curve": "w2", "at": at}, {"curve": "w2", "at": at}]],
            "body_name": "L"
        });
        let made = s.execute("surface.loft", &p).unwrap_or_else(|e| panic!("{kind}, gap {gap}, at {at}, turned {turned}: {e}"));
        assert!(made["warning"].is_null(), "{made}");
        run(&mut s, "inspect.measure", json!({"bodies": ["L"]}))["bodies"][0]["area_mm2"].as_f64().unwrap()
    };
    for kind in ["line", "arc", "spline"] {
        for at in [0.0, 0.5] {
            let met = area(kind, 0.0, at, false);
            for (gap, turned) in [(0.0, true), (0.00001, false), (0.0003, false), (0.0009, false), (0.0009, true)] {
                let apart = area(kind, gap, at, turned);
                assert!((apart - met).abs() < 0.07, "{kind}, gap {gap}, at {at}, turned {turned}: {apart} vs {met}");
            }
        }
    }

    let mut s = Session::default();
    let (sin, cos) = 5f64.to_radians().det_sin_cos();
    let round = |x: f64, z: f64| json!({"start": [x + 5.0 * cos, 5.0 * sin, z], "through": [x - 5.0, 0, z], "end": [x + 5.0 * cos, -5.0 * sin, z]});
    let second = json!({"start": [5.0 * cos, -5.0 * sin, 0.0009], "through": [10.0 * cos + 5.0, -10.0 * sin, 0.0009], "end": [5.0 * cos, -15.0 * sin, 0.0009]});
    sections(&mut s, "A", &[("sketch.arc3d", round(0.0, 0.0)), ("sketch.arc3d", second)]);
    sections(&mut s, "B", &[("sketch.line3d", json!({"points": [[0, 0, 20], [10, 0, 22], [20, 0, 20]]}))]);
    let p = json!({
        "sections": [{"sketch": "A", "curves": ["w1", "w2"]}, {"sketch": "B", "curves": ["w1", "w2"]}],
        "connectors": [[{"curve": "w1", "at": 0.5}, {"curve": "w1", "at": 0.5}]]
    });
    let refused = s.execute("surface.loft", &p).unwrap_err().to_string();
    assert!(refused.contains("connectors need it: move or remove a connector"), "{refused}");
}

/// What connectors on 3D sketch sections are refused with, as on planar sections: a curve the
/// section does not have, not one point a section, and two connectors that come along the
/// sections in opposite orders (the walls would cross).
#[test]
fn connectors_on_3d_sketch_sections_are_refused_where_they_do_not_pair() {
    let refused = |r: Result<Session, String>| match r {
        Err(e) => e,
        Ok(_) => panic!("the loft built"),
    };
    let lost = refused(zig_zag_surface_loft(json!([[{"curve": "w9", "at": 1}, {"curve": "w2", "at": 1}]])));
    assert!(lost.contains("w9"), "{lost}");
    let one = refused(zig_zag_surface_loft(json!([[{"curve": "w1", "at": 1}]])));
    assert!(one.contains("one on each section"), "{one}");
    let crossing = refused(zig_zag_surface_loft(json!([
        [{"curve": "w1", "at": 1}, {"curve": "w3", "at": 1}],
        [{"curve": "w3", "at": 1}, {"curve": "w1", "at": 1}]
    ])));
    assert!(crossing.contains("cross"), "{crossing}");
}

#[cfg(feature = "solidcore")]
/// The handles of a surface loft through 3D sketch sections (#34055): the zig-zags A and B with
/// the connector from A's (10,0,2) (the end of `w1`) to B's (20,20,0) (the end of `w2`). Each
/// outline is the section's five corners, each a piece of length √104 (10 along, 2 up or down),
/// so the corners lie at 0, √104, 2√104, ... along it; a corner where two curves meet is the
/// start of the curve that follows and, as `before`, the end of the one before. The loft shows
/// the stored connector and the vertex pairs of solidcore's 3D section match, as its walls run
/// (see the test above), between the sections' starts and ends, which always pair: (5,0,1) (the middle of A's `w1`, halved to meet B's two
/// curves) to B's (10,20,2), A's (20,0,0) to B's (30,20,2), A's (30,0,2) to (35,20,1) (the middle
/// of B's `w4`): four. Each end's foot is the middle of its section's first curve, and its end
/// takes no angle or strength there yet. A new connector through the middle of A's `w3`, half way
/// from (20,0,0) to (30,0,2), is half way from (30,20,2) to (35,20,1) on B: a quarter of `w4`.
#[test]
fn a_surface_loft_through_3d_sketch_sections_shows_its_connectors() {
    let joined = json!([[{"curve": "w1", "at": 1}, {"curve": "w2", "at": 1}]]);
    let mut s = zig_zag_surface_loft(joined.clone()).unwrap();
    let curves = json!(["w1", "w2", "w3", "w4"]);
    let params = json!({"sections": [{"sketch": "A", "curves": curves}, {"sketch": "B", "curves": curves}], "connectors": joined, "body_name": "M"});
    let h = run(&mut s, "surface.loft.handles", json!({"params": params}));
    assert_eq!(h["problems"], json!([]), "{h}");
    let l = 104f64.sqrt();
    let close = |a: &Value, b: [f64; 3]| (0..3).all(|i| (a[i].as_f64().unwrap() - b[i]).abs() < 1e-9);
    let sections = h["sections"].as_array().unwrap();
    assert_eq!(sections.len(), 2);
    let a = sections[0]["outline"].as_array().unwrap();
    assert_eq!(a.len(), 5, "{h}");
    assert!(close(&a[1]["at"], [10.0, 0.0, 2.0]));
    assert_eq!((a[1]["curve"].as_str(), a[1]["fraction"].as_f64()), (Some("w2"), Some(0.0)), "{}", a[1]);
    assert_eq!(a[1]["before"], json!({"curve": "w1", "fraction": 1.0}), "{}", a[1]);
    assert!(a[0]["before"].is_null() && a[0]["curve"] == "w1", "{}", a[0]);
    for (k, want) in sections[0]["lengths"].as_array().unwrap().iter().zip([0.0, l, 2.0 * l, 3.0 * l, 4.0 * l]) {
        assert!((k.as_f64().unwrap() - want).abs() < 1e-9, "{h}");
    }
    assert_eq!(sections[0]["closed"], json!(false));
    // Each connector's points: on A, on B.
    let connectors = h["connectors"].as_array().unwrap();
    let ends: Vec<([f64; 3], [f64; 3])> = vec![
        ([5.0, 0.0, 1.0], [10.0, 20.0, 2.0]),
        ([10.0, 0.0, 2.0], [20.0, 20.0, 0.0]),
        ([20.0, 0.0, 0.0], [30.0, 20.0, 2.0]),
        ([30.0, 0.0, 2.0], [35.0, 20.0, 1.0]),
    ];
    assert_eq!(connectors.len(), ends.len(), "{h}");
    for (c, (pa, pb)) in connectors.iter().zip(&ends) {
        assert!(close(&c["points"][0]["at"], *pa) && close(&c["points"][1]["at"], *pb), "{c}");
    }
    let stored = &connectors[1];
    assert_eq!(stored["stored"], json!(0), "{stored}");
    assert_eq!((stored["points"][1]["curve"].as_str(), stored["points"][1]["fraction"].as_f64()), (Some("w3"), Some(0.0)), "{stored}");
    let places: Vec<f64> = stored["places"].as_array().unwrap().iter().map(|p| p.as_f64().unwrap()).collect();
    assert!((places[0] - l).abs() < 1e-9 && (places[1] - 2.0 * l).abs() < 1e-9, "{stored}");
    let halved = &connectors[0];
    assert!(halved["stored"].is_null(), "{halved}");
    assert_eq!((halved["points"][0]["curve"].as_str(), halved["points"][0]["fraction"].as_f64()), (Some("w1"), Some(0.5)), "{halved}");
    assert!((halved["places"][0].as_f64().unwrap() - 0.5 * l).abs() < 1e-9, "{halved}");
    let ends = h["ends"].as_array().unwrap();
    assert_eq!(ends.len(), 2, "{h}");
    for (e, y) in ends.iter().zip([0.0, 20.0]) {
        assert!(close(&e["foot"]["at"], [5.0, y, 1.0]) && e["foot"]["curve"] == "w1", "{e}");
        assert!(e["angle_refused"].as_str().unwrap().contains("not supported yet"), "{e}");
        assert!(e["strength_refused"].is_string() && e["leaving"].is_null(), "{e}");
    }
    let asked = run(&mut s, "surface.loft.handles", json!({"params": params, "at": {"section": 0, "curve": "w3", "fraction": 0.5}}));
    assert_eq!(asked["problems"], json!([]), "{asked}");
    let (on_a, on_b) = (&asked["proposed"]["points"][0], &asked["proposed"]["points"][1]);
    assert!(close(&on_a["at"], [25.0, 0.0, 1.0]) && close(&on_b["at"], [32.5, 20.0, 1.5]), "{asked}");
    assert!(on_a["curve"] == "w3" && on_b["curve"] == "w4", "{asked}");
    assert!((on_a["fraction"].as_f64().unwrap() - 0.5).abs() < 1e-9 && (on_b["fraction"].as_f64().unwrap() - 0.25).abs() < 1e-9, "{asked}");
    let missing = run(&mut s, "surface.loft.handles", json!({"params": params, "at": {"section": 0, "curve": "w9", "fraction": 0.5}}));
    assert!(missing["proposed"].is_null() && missing["problems"][0].as_str().unwrap().contains("w9"), "{missing}");
}

#[cfg(feature = "solidcore")]
/// The first connector of a surface loft through 3D sketch sections, made from what the loft shows
/// without any (#34055). The zig-zags A and B have four lines each, so the loft pairs their three
/// inner corners, and shows those: x = 10, 20 and 30. Stored as the dialog stores a dragged dot
/// (each point's curve and fraction, B's moved half way along its `w3`, to (25,20,1)), the first
/// is a connector the loft builds with; so is one asked for through a point, half way along `w1`
/// on both.
#[test]
fn the_first_connector_of_a_surface_loft_through_3d_sketch_sections() {
    let mut s = zig_zag_surface_loft(json!([])).unwrap();
    let curves = json!(["w1", "w2", "w3", "w4"]);
    let sections = json!([{"sketch": "A", "curves": curves}, {"sketch": "B", "curves": curves}]);
    let params = json!({"sections": sections, "body_name": "N"});
    let h = run(&mut s, "surface.loft.handles", json!({"params": params, "at": {"section": 1, "curve": "w1", "fraction": 0.5}}));
    assert_eq!(h["problems"], json!([]), "{h}");
    let shown = h["connectors"].as_array().unwrap();
    assert_eq!(shown.len(), 3, "{h}");
    for (c, x) in shown.iter().zip([10.0, 20.0, 30.0]) {
        assert!(c["stored"].is_null(), "{c}");
        for p in c["points"].as_array().unwrap() {
            assert!((p["at"][0].as_f64().unwrap() - x).abs() < 1e-9, "{c}");
        }
    }
    let kept = |c: &Value, k: usize| json!({"curve": c["points"][k]["curve"], "at": c["points"][k]["fraction"]});
    let dragged = json!([[kept(&shown[0], 0), {"curve": "w3", "at": 0.5}]]);
    let asked = json!([[kept(&h["proposed"], 0), kept(&h["proposed"], 1)]]);
    assert_eq!(asked, json!([[{"curve": "w1", "at": 0.5}, {"curve": "w1", "at": 0.5}]]), "{h}");
    for (name, connectors) in [("Dragged", dragged), ("Asked", asked)] {
        let params = json!({"sections": sections, "connectors": connectors, "body_name": name});
        let h = run(&mut s, "surface.loft.handles", json!({"params": params}));
        assert_eq!(h["problems"], json!([]), "{h}");
        assert_eq!(h["connectors"].as_array().unwrap().iter().filter(|c| c["stored"] == json!(0)).count(), 1, "{h}");
        run(&mut s, "surface.loft", params);
    }
}

#[cfg(feature = "solidcore")]
/// The handles place every outline point on its own curve, by where it was made (#34055). A is a
/// quarter circle of radius 20 about the origin in y = 0, from (20,0,0) to (0,0,20), then a line
/// drawn towards it, from (-10,0,20) to (0,0,20): the section runs against that line, so it meets
/// the arc at the line's fraction 1 and ends at its 0. An arc's parameter is its angle, so an
/// outline point at angle t is at the fraction t / 90°. B is one spline through four points, three
/// spans of an equal share each, so its fit points are at 0, 1/3, 2/3 and 1 whatever their
/// spacing. A connector from a third of the arc, (10√3, 0, 10), to B's second fit point shows
/// there, by the same names.
#[test]
fn a_surface_loft_through_a_3d_arc_and_a_spline_labels_each_point_on_its_curve() {
    let mut s = Session::default();
    let h = 200f64.sqrt();
    run(&mut s, "sketch.create3d", json!({"name": "A"}));
    let arc = run(&mut s, "sketch.arc3d", json!({"start": [20, 0, 0], "through": [h, 0, h], "end": [0, 0, 20]}))["curves"][0].clone();
    let line = run(&mut s, "sketch.line3d", json!({"points": [[-10, 0, 20], [0, 0, 20]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let fit = [[20.0, 20.0, 0.0], [17.0, 20.0, 10.0], [2.0, 20.0, 18.0], [-10.0, 20.0, 20.0]];
    run(&mut s, "sketch.create3d", json!({"name": "B"}));
    let spline = run(&mut s, "sketch.spline3d", json!({"points": fit}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let connectors = json!([[{"curve": arc, "at": 1.0 / 3.0}, {"curve": spline, "at": 1.0 / 3.0}]]);
    let params = json!({"sections": [{"sketch": "A", "curves": [arc, line]}, {"sketch": "B", "curves": [spline]}], "connectors": connectors, "body_name": "L"});
    let h = run(&mut s, "surface.loft.handles", json!({"params": params}));
    assert_eq!(h["problems"], json!([]), "{h}");
    let at = |p: &Value| [0, 1, 2].map(|i| p["at"][i].as_f64().unwrap());
    let near = |p: &Value, q: [f64; 3]| at(p).iter().zip(q).all(|(a, b)| (a - b).abs() < 1e-9);
    let outline = h["sections"][0]["outline"].as_array().unwrap();
    assert!(outline.len() > 4, "{h}");
    let (joint, end) = (&outline[outline.len() - 2], &outline[outline.len() - 1]);
    for p in &outline[..outline.len() - 2] {
        let [x, _, z] = at(p);
        assert_eq!(p["curve"], arc, "{p}");
        assert!((p["fraction"].as_f64().unwrap() - z.det_atan2(x) / std::f64::consts::FRAC_PI_2).abs() < 1e-6, "{p}");
    }
    assert!(near(joint, [0.0, 0.0, 20.0]) && joint["curve"] == line && joint["fraction"] == json!(1.0), "{joint}");
    assert_eq!(joint["before"], json!({"curve": arc, "fraction": 1.0}), "{joint}");
    assert!(near(end, [-10.0, 0.0, 20.0]) && end["curve"] == line && end["fraction"] == json!(0.0), "{end}");
    let outline = h["sections"][1]["outline"].as_array().unwrap();
    for (k, q) in fit.iter().enumerate() {
        let p = outline.iter().find(|p| near(p, *q)).unwrap();
        assert!(p["curve"] == spline && (p["fraction"].as_f64().unwrap() - k as f64 / 3.0).abs() < 1e-12, "{p}");
    }
    let stored = h["connectors"].as_array().unwrap().iter().find(|c| c["stored"] == json!(0)).unwrap();
    for (p, (curve, q)) in stored["points"].as_array().unwrap().iter().zip([(&arc, [10.0 * 3f64.sqrt(), 0.0, 10.0]), (&spline, fit[1])]) {
        assert!(near(p, q) && p["curve"] == *curve && (p["fraction"].as_f64().unwrap() - 1.0 / 3.0).abs() < 1e-9, "{p}");
    }
}

#[cfg(feature = "solidcore")]
/// A connector can be asked for on 3D sections where one is a spline and the other lines, before
/// and after one is stored (#34055): the spline is several pieces and still one run. A is the line
/// (0,0,0) to (14,0,4), then a spline through (22,0,9) to (30,0,-3); B is the lines (0,20,0),
/// (15,20,4), (30,20,0). Both lie in planes, so the same sections in planar sketches give what to
/// expect: the same points on the lines, and on the spline and the line it pairs with points less
/// than 1 mm away (a 3D spline through the same points has its fractions elsewhere along it). What
/// is asked for is stored, and the loft builds with it.
#[test]
fn a_connector_is_offered_on_3d_sections_of_a_spline_and_lines() {
    let mut s = Session::default();
    let (line, spline) = ([[0, 0], [14, 4]], [[14, 4], [22, 9], [30, -3]]);
    let polyline = [[0, 0], [15, 4], [30, 0]];
    let raised = |points: &[[i32; 2]], y: i32| json!({"points": points.iter().map(|p| [p[0], y, p[1]]).collect::<Vec<_>>()});
    let made = |v: Value| v["curves"].as_array().unwrap().clone();
    let mut sections = Vec::new();
    for space in [true, false] {
        let mut pair = Vec::new();
        for (name, y) in [("A", 0), ("B", 20)] {
            let name = format!("{name}{space}");
            let mut curves = Vec::new();
            if space {
                run(&mut s, "sketch.create3d", json!({"name": name}));
            } else {
                run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
            }
            let mut draw = |curve: &str, points: &[[i32; 2]]| {
                let id = if space { format!("sketch.{curve}3d") } else { format!("sketch.{curve}") };
                let p = if space { raised(points, y) } else { json!({"points": points}) };
                curves.extend(made(run(&mut s, &id, p)));
            };
            if y == 0 {
                draw("line", &line);
                draw(if space { "spline" } else { "spline.fit_point" }, &spline);
            } else {
                draw("line", &polyline);
            }
            run(&mut s, "sketch.finish", json!({}));
            pair.push(json!({"sketch": name, "curves": curves}));
        }
        sections.push(pair);
    }
    let points = |c: &Value| -> Vec<[f64; 3]> {
        c.as_array().unwrap_or_else(|| panic!("nothing offered: {c}")).iter().map(|p| std::array::from_fn(|i| p["at"][i].as_f64().unwrap())).collect()
    };
    for (section, curve, fraction, near) in [(0, 0, 0.5, 1e-6), (0, 1, 0.3, 1.0), (1, 0, 0.6, 1e-6), (1, 1, 0.5, 1.0)] {
        let mut offered = Vec::new();
        for pair in &sections {
            let stored = json!([[{"curve": pair[0]["curves"][1], "at": 0.7}, {"curve": pair[1]["curves"][1], "at": 0.75}]]);
            for connectors in [json!([]), stored] {
                let mut params = json!({"sections": pair, "connectors": connectors, "body_name": "Asked"});
                let at = json!({"section": section, "curve": pair[section]["curves"][curve], "fraction": fraction});
                let h = run(&mut s, "surface.loft.handles", json!({"params": params, "at": at}));
                assert_eq!(h["problems"], json!([]), "{h}");
                offered.push(points(&h["proposed"]["points"]));
                let new: Vec<Value> =
                    h["proposed"]["points"].as_array().unwrap().iter().map(|p| json!({"curve": p["curve"], "at": p["fraction"]})).collect();
                params["connectors"].as_array_mut().unwrap().push(json!(new));
                run(&mut s, "surface.loft", params);
            }
        }
        for k in 0..2 {
            for (p, q) in offered[k].iter().flatten().zip(offered[k + 2].iter().flatten()) {
                assert!((p - q).abs() < near, "asked at {fraction} of curve {curve} of section {section}: {:?} vs {:?}", offered[k], offered[k + 2]);
            }
        }
    }
}

#[cfg(feature = "solidcore")]
/// Every pair a surface loft shows by itself can be stored as it is shown, also where two curves
/// of a section meet with a small gap (#34055). A's curves meet 0.0005 mm apart, first at the
/// start of a line, then of an arc.
#[test]
fn every_pair_a_3d_surface_loft_shows_can_be_stored_beside_a_small_gap() {
    for curved in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create3d", json!({"name": "A"}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [10, 0, 2]]}));
        if curved {
            run(&mut s, "sketch.arc3d", json!({"start": [10, 0.0005, 2], "through": [16, 1, 4], "end": [20, 0, 0]}));
        } else {
            run(&mut s, "sketch.line3d", json!({"points": [[10, 0.0005, 2], [20, 0, 0]]}));
        }
        run(&mut s, "sketch.line3d", json!({"points": [[20, 0, 0], [30, 5, 6]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create3d", json!({"name": "B"}));
        run(&mut s, "sketch.line3d", json!({"points": [[0, 20, 0], [10, 20, 2], [20, 20, 0], [30, 25, 6]]}));
        run(&mut s, "sketch.finish", json!({}));
        let curves = json!(["w1", "w2", "w3"]);
        let sections = json!([{"sketch": "A", "curves": curves}, {"sketch": "B", "curves": curves}]);
        let h = run(&mut s, "surface.loft.handles", json!({"params": {"sections": sections, "body_name": "L"}}));
        let shown = h["connectors"].as_array().unwrap();
        assert_eq!(shown.len(), 2, "{h}");
        for c in shown {
            let stored: Vec<Value> = c["points"].as_array().unwrap().iter().map(|p| json!({"curve": p["curve"], "at": p["fraction"]})).collect();
            run(&mut s, "surface.loft", json!({"sections": sections, "connectors": [stored], "body_name": "L"}));
        }
    }
}

#[cfg(feature = "solidcore")]
/// A planar surface loft without connectors shows the pairs it makes too (#34055). A is the lines
/// (0,0), (10,5), (20,0), (30,5) at z = 0 and B (0,0), (15,5), (30,0) at z = 20: B's second line is
/// halved, at (22.5,2.5), so the pairs are (10,5) with (15,5) and (20,0) with (22.5,2.5).
#[test]
fn a_planar_surface_loft_without_connectors_shows_its_pairs() {
    let mut s = Session::default();
    let mut sections = Vec::new();
    for (name, z, points) in [("A", 0, json!([[0, 0], [10, 5], [20, 0], [30, 5]])), ("B", 20, json!([[0, 0], [15, 5], [30, 0]]))] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        let curves = run(&mut s, "sketch.line", json!({"points": points}))["curves"].clone();
        run(&mut s, "sketch.finish", json!({}));
        sections.push(json!({"sketch": name, "curves": curves}));
    }
    let h = run(&mut s, "surface.loft.handles", json!({"params": {"sections": sections, "body_name": "L"}}));
    let shown = h["connectors"].as_array().unwrap();
    let wanted = [[[10.0, 5.0, 0.0], [15.0, 5.0, 20.0]], [[20.0, 0.0, 0.0], [22.5, 2.5, 20.0]]];
    assert_eq!(shown.len(), wanted.len(), "{h}");
    for (c, want) in shown.iter().zip(wanted) {
        assert!(c["stored"].is_null(), "{c}");
        for (p, q) in c["points"].as_array().unwrap().iter().zip(want) {
            assert!((0..3).all(|i| (p["at"][i].as_f64().unwrap() - q[i]).abs() < 1e-9), "{c}, wanted {want:?}");
        }
    }
}

#[cfg(feature = "solidcore")]
/// A surface loft without connectors that builds is not warned about connectors (#34055). Through
/// closed 3D sections, which take none yet, the handles are refused, as before, and the dialog
/// shows nothing. Through open ones past the exact loft's 4096 pieces a section (nine 500-point
/// splines, 4491 spans), which the loft blends instead, they are the two outlines, with no
/// problem and no pairs.
#[test]
fn a_3d_surface_loft_without_connectors_reports_no_connector_problem() {
    let mut s = Session::default();
    let mut ids: Vec<Value> = Vec::new();
    for (name, z) in [("Lo", 0.0), ("Hi", 30.0)] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        let ring = json!({"points": [[0.0, 0.0, z], [20.0, 0.0, z + 4.0], [20.0, 20.0, z], [0.0, 20.0, z + 4.0], [0.0, 0.0, z]]});
        ids.push(run(&mut s, "sketch.line3d", ring)["curves"].clone());
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = json!([{"sketch": "Lo", "curves": ids[0]}, {"sketch": "Hi", "curves": ids[1]}]);
    let params = json!({"sections": sections, "body_name": "Closed"});
    run(&mut s, "surface.loft", params.clone());
    let refused = s.execute("surface.loft.handles", &json!({"params": params})).unwrap_err().to_string();
    assert!(refused.contains("connectors and end arrows on a surface loft through 3D sketch curves"), "{refused}");

    let mut ids: Vec<Vec<Value>> = Vec::new();
    for (name, z) in [("LongLo", 0.0), ("LongHi", 30.0)] {
        run(&mut s, "sketch.create3d", json!({"name": name}));
        let mut section = Vec::new();
        for k in 0..9u32 {
            let pts: Vec<[f64; 3]> = (0..500u32).map(|i| k * 499 + i).map(|g| [f64::from(g), f64::from(g % 2), z]).collect();
            section.push(run(&mut s, "sketch.spline3d", json!({"points": pts}))["curves"][0].clone());
        }
        run(&mut s, "sketch.finish", json!({}));
        ids.push(section);
    }
    let params = json!({"sections": [{"sketch": "LongLo", "curves": ids[0]}, {"sketch": "LongHi", "curves": ids[1]}], "body_name": "Long"});
    let h = run(&mut s, "surface.loft.handles", json!({"params": params}));
    assert_eq!((&h["problems"], &h["connectors"]), (&json!([]), &json!([])));
    assert_eq!(h["sections"].as_array().unwrap().len(), 2);
}

/// The handles of the square-to-circle loft, worked out from the command's parameters as a
/// dialog's preview has them: the four corners of the square, each paired by the loft with a
/// point of the circle, every point on its section and its curve (#16528).
#[test]
fn the_square_to_circle_loft_shows_four_connectors_on_both_sections() {
    let s = square_and_circle();
    let h = s.loft_handles("solid.loft", &square_to_circle_params("solid.loft", json!({}))).unwrap();
    assert_eq!(h.connectors.len(), 4, "{h:?}");
    for c in &h.connectors {
        assert_eq!(c.stored, None);
        let [square, circle] = c.points.as_slice() else { panic!("one point a section: {c:?}") };
        let [x, y, z] = square.at;
        assert!(z.abs() < 1e-9 && (x.abs().max(y.abs()) - 10.0).abs() < 1e-6, "{square:?}");
        assert!(square.curve.as_deref().is_some_and(|id| id.starts_with('s')), "{square:?}");
        let [x, y, z] = circle.at;
        assert!((z - 20.0).abs() < 1e-9 && ((x * x + y * y).sqrt() - 10.0).abs() < 1e-6, "{circle:?}");
        assert_eq!(circle.curve.as_deref(), Some("c"));
    }
    assert_eq!(h.sections.len(), 2);
    // At each end the kernel's frame: unit directions, the loft leaving into it (up from the
    // square, down from the circle), the outward normal in the section's plane.
    assert_eq!(h.ends.len(), 2);
    let unit = |v: Option<[f64; 3]>| v.is_some_and(|[x, y, z]| ((x * x + y * y + z * z).sqrt() - 1.0).abs() < 1e-9);
    for (end, up) in h.ends.iter().zip([1.0, -1.0]) {
        assert!(unit(end.leaving) && unit(end.outward) && unit(end.normal) && unit(end.tangent), "{end:?}");
        assert!(end.leaving.is_some_and(|l| l[2] * up > 0.0), "{end:?}");
        assert!(end.outward.is_some_and(|o| o[2].abs() < 1e-9), "{end:?}");
        assert!(end.speed.is_some_and(|s| s > 0.0), "{end:?}");
    }
    assert!(h.ends[0].foot.at[2].abs() < 1e-9 && (h.ends[1].foot.at[2] - 20.0).abs() < 1e-9, "{:?}", h.ends);
    // Each corner is a joint of two lines: its point as the start of one and, in `before`, as the
    // end of the other, each at the fraction of that line's parameter in the direction it was
    // drawn, whichever way round the square was drawn.
    for lines in [&SQUARE, &SQUARE_CLOCKWISE] {
        let s = square_drawn_and_circle(lines);
        let h = s.loft_handles("solid.loft", &square_to_circle_params("solid.loft", json!({}))).unwrap();
        let drawn = |curve: &str, f: f64| {
            let (_, a, b) = lines.iter().find(|(id, ..)| *id == curve).unwrap();
            [a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1])]
        };
        assert_eq!(h.connectors.len(), 4, "{h:?}");
        for c in &h.connectors {
            let square = &c.points[0];
            let before = square.before.as_ref().unwrap_or_else(|| panic!("a corner joins two lines: {square:?}"));
            assert_ne!(square.curve.as_deref(), Some(before.curve.as_str()), "{square:?}");
            for at in [drawn(square.curve.as_deref().unwrap(), square.fraction), drawn(&before.curve, before.fraction)] {
                assert!((at[0] - square.at[0]).abs() < 1e-9 && (at[1] - square.at[1]).abs() < 1e-9, "{lines:?}: {square:?}");
            }
        }
        let corners = h.sections[0].outline.iter().filter(|p| p.before.is_some()).count();
        assert_eq!(corners, 5, "four corners, the first again where the outline closes: {:?}", h.sections[0]);
    }
}

/// Through a smooth closed spline between the square and the circle (a three-section loft),
/// `solid.loft.handles` shows the square's four corners, each with a point on all three
/// sections and on a curve of each, and no problem (#16528).
#[test]
fn a_loft_through_a_closed_spline_shows_the_square_corners_on_every_section() {
    let mut s = square_and_circle();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Spline"}));
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points": [[0, 12], [-11.41, 3.71], [-7.05, -9.71], [7.05, -9.71], [11.41, 3.71]], "periodic": true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    let params = json!({"sections": [{"sketch": "Square"}, {"sketch": "Spline"}, {"sketch": "Circle"}], "operation": "new", "body_name": "Loft"});
    let h = run(&mut s, "solid.loft.handles", json!({"params": params}));
    let connectors = h["connectors"].as_array().unwrap();
    assert_eq!(connectors.len(), 4, "{h}");
    for c in connectors {
        let points = c["points"].as_array().unwrap();
        assert_eq!(points.len(), 3, "{c}");
        for (p, z) in points.iter().zip([0.0, 10.0, 20.0]) {
            assert!((p["at"][2].as_f64().unwrap() - z).abs() < 1e-9 && p["curve"].is_string(), "{c}");
        }
    }
    assert_eq!(h["problems"], json!([]), "{h}");
}

/// A redefine that swaps a loft's sections and names no connectors is refused with a sentence:
/// the stored points name the curves of each section by its place, so they are never put on the
/// other sections (#16528).
#[test]
fn a_redefine_that_swaps_the_sections_refuses_to_reapply_the_connectors() {
    let mut s = square_and_circle();
    let turned = json!({"connectors": [[{"curve": "s1", "at": 0.5}, {"curve": "c", "at": 0.875}]], "name": "Turned"});
    run(&mut s, "solid.loft", square_to_circle_params("solid.loft", turned));
    let swapped = json!({"sections": [{"sketch": "Circle"}, {"sketch": "Square"}], "operation": "new", "body_name": "Loft"});
    let e = s.execute("timeline.redefine", &json!({"feature": "Turned", "command": "solid.loft", "params": swapped})).unwrap_err().to_string();
    assert!(e.contains("give `connectors` for the new sections"), "{e}");
    match &s.doc.find_feature("Turned").unwrap().kind {
        solidcraft_doc::FeatureKind::Loft { connectors, .. } => assert_eq!(connectors.len(), 1),
        other => panic!("not a loft: {other:?}"),
    }
}

#[cfg(feature = "solidcore")]
/// The square-to-circle loft given last section first, with its connector's points and its
/// one-sided end angle given in that order, is the same body as the loft given first section
/// first: the loft is built in one order either way (#16528).
#[test]
fn a_loft_given_last_section_first_builds_the_same_shaped_body() {
    let s = square_and_circle();
    let first_first = json!({"connectors": [[{"curve": "s1", "at": 0.5}, {"curve": "c", "at": 0.875}]], "leave": [{"angle": 15}, null]});
    let a = square_to_circle(&s, "solid.loft", first_first).unwrap();
    let mut copy = s.scratch();
    let last_first = json!({
        "sections": [{"sketch": "Circle"}, {"sketch": "Square"}], "operation": "new", "body_name": "Loft",
        "connectors": [[{"curve": "c", "at": 0.875}, {"curve": "s1", "at": 0.5}]], "leave": [null, {"angle": 15}]
    });
    run(&mut copy, "solid.loft", last_first);
    let st = copy.model.state();
    let body = &st.body("Loft").unwrap().body;
    let volume = solidcraft_kernel::measure(body).unwrap().volume;
    assert!(a.2.is_empty() && body.validity().is_empty(), "{:?} {:?}", a.2, body.validity());
    assert!((volume - a.0).abs() <= 1e-9 * a.0, "{volume} vs {}", a.0);
    assert_eq!(body.face_count(), a.1);
}

fn dome_with_a_mark_sketch(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
    run(s, "sketch.spline.control_point", json!({"points": [[24, 0], [24, 18], [12, 28], [0, 28]]}));
    run(s, "sketch.line", json!({"points": [[0, 28], [0, 0], [24, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.revolve", json!({"sketch": "Profile", "axis": "y", "operation": "new", "body_name": "Dome"}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, -60, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Mark"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-3, 6], "p1": [3, 10]}));
    run(s, "sketch.finish", json!({}));
}

#[test]
fn emboss_takes_a_point_exactly_on_a_revolved_dome_high_up() {
    // Points on the dome's profile (the control-point spline of `dome_with_a_mark_sketch`) at
    // t = 0.2, 0.5, 0.65 and 0.85, worked out by hand: (radius, height), so no curve is evaluated here.
    for (r, z) in [(22.656, 9.824), (16.5, 20.75), (12.0855, 24.41075), (5.3595, 27.33175)] {
        // A fresh dome each time. The kernel may still refuse to offset this dome afterwards, which
        // is not the pick's business; no refusal may be the pick's own (`face` lies on no face, no
        // target face). The kernel's words may name a surface, so "face" alone is not looked for.
        let mut s = Session::default();
        dome_with_a_mark_sketch(&mut s);
        let e = s.execute("solid.emboss", &json!({"sketch": "Mark", "depth": 1, "face": [-r, 0, z], "targets": ["Dome"]}));
        let e = e.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(!e.contains("`face`") && !e.contains("no target face"), "point [{}, 0, {z}]: {e}", -r);
    }
}

/// #23361's own dome (control points [20,0], [20,20], [10,30], [0,30], turned about its axis) and
/// point [10.07125, 0, 26.325], on the curved face at 0 degrees, 26 mm above the base: the pick
/// is the curved face, not the base it was measured to before.
#[test]
fn emboss_picks_the_issues_dome_point_on_its_curved_face() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[20, 0], [20, 20], [10, 30], [0, 30]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 30], [0, 0], [20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "y", "operation": "new", "body_name": "Dome"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -60, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Mark"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 6], "p1": [3, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let state = s.world_state().unwrap();
    let dome = &state.bodies.iter().find(|b| b.name == "Dome").unwrap().body;
    // The base disc under a point on it, the curved face beside the base's rim.
    let base = dome.nearest_face(Vec3::new(5.0, 3.0, 0.0)).unwrap().1;
    let curved = dome.nearest_face(Vec3::new(20.0, 0.0, 0.5)).unwrap().1;
    assert_ne!(base, curved);
    let at = Vec3::new(10.07125, 0.0, 26.325);
    let (body, face) = super::emboss_face_at(&state.bodies, &["Dome".to_string()], at, at, "solid.emboss").unwrap();
    assert_eq!((body.name.as_str(), face), ("Dome", curved), "the point picks the curved face, not the base ({base})");
    // The command takes the pick. The kernel may still refuse the offset afterwards (solidcore#3719);
    // no refusal may be the pick's own.
    let e = s.execute("solid.emboss", &json!({"sketch": "Mark", "depth": 1, "face": [10.07125, 0, 26.325], "targets": ["Dome"]}));
    let e = e.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(!e.contains("`face`") && !e.contains("no target face"), "{e}");
}

/// A viewport pick lies on a displayed triangle, up to one chord off a curved face. The centroid
/// of the dome's curved-face triangle farthest from its surface still picks that face.
#[test]
fn emboss_takes_a_viewport_pick_on_a_displayed_triangle_of_a_dome() {
    let mut s = Session::default();
    dome_with_a_mark_sketch(&mut s);
    let state = s.world_state().unwrap();
    let dome = &state.bodies.iter().find(|b| b.name == "Dome").unwrap().body;
    let curved = dome.nearest_face(Vec3::new(24.0, 0.0, 0.5)).unwrap().1;
    let mesh = dome.mesh(&solidcraft_kernel::display_tolerance(dome.size())).unwrap();
    let (sag, at) = mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .filter(|(_, f)| **f as usize == curved)
        .map(|(t, _)| {
            let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
            let centroid = (a + b + c) / 3.0;
            (dome.nearest_face(centroid).unwrap().0, centroid)
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .unwrap();
    assert!(sag > 0.0, "the centroid lies off the curved surface");
    let (_, face) = super::emboss_face_at(&state.bodies, &["Dome".to_string()], at, at, "solid.emboss")
        .unwrap_or_else(|e| panic!("the centroid {sag} mm off the surface: {e}"));
    assert_eq!(face, curved);
    let e = s.execute("solid.emboss", &json!({"sketch": "Mark", "depth": 1, "face": [at.x, at.y, at.z], "targets": ["Dome"]}));
    let e = e.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(!e.contains("`face`") && !e.contains("no target face"), "the centroid {sag} mm off the surface: {e}");
}

/// A mesh body has no faces, so a point on it picks none: said so, with no triangle measured.
#[test]
fn emboss_refuses_a_face_point_on_a_mesh_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-emboss-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cube.stl");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 6, "width": 6, "height": 6, "corner": [60, 0, 0], "body_name": "Cube"}));
    run(&mut part, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = Session::default();
    dome_with_a_mark_sketch(&mut s);
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let mesh: Vec<String> = s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
    assert_eq!(mesh.len(), 1, "the cube is a mesh body");
    let e = s.execute("solid.emboss", &json!({"sketch": "Mark", "depth": 1, "face": [63, 3, 6], "targets": [mesh[0]]}));
    let e = e.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("lies on no face of the target bodies"), "{e}");
}

// #28212: `snap_point`'s `edge_mid` samples a body's edges only while the box that holds them is
// no farther from the point than the nearest edge found so far. The midpoint it snaps to is the
// one the full scan found, bit for bit, at every point.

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
    let (after, counts) = sampled(|| edge_mid(st, at, &|_| true));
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
    let (sa, ca) = ax.det_sin_cos();
    let (sz, cz) = az.det_sin_cos();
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

#[cfg(feature = "solidcore")]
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
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 12, "height": 6, "corner": [0, 0, 0], "body_name": "Plate", "name": "Shape A"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [10, 6, 6], "axis": "Z", "body_name": "Pin", "name": "Shape B"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    for i in 1..=copies {
        run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [40 * (i % 6), 40 * (i / 6), 0]}));
    }
    s
}

/// Every point the edges of `st` are sampled at.
fn sampled_points(st: &ModelState) -> Vec<Vec3> {
    st.bodies.iter().filter_map(|b| edges_of(&b.body)).flatten().flat_map(|e| e.points).collect()
}

/// A point within `reach` of a random one of `points`.
fn near_one_of(points: &[Vec3], rng: &mut Rng, reach: f64) -> Vec3 {
    let p = points.get(rng.index(points.len())).copied().unwrap();
    p + rng.point(-reach, reach)
}

#[cfg(feature = "solidcore")]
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
                1 => near_one_of(&points, &mut rng, 1e-6),
                2 => near_one_of(&points, &mut rng, 0.5),
                _ => near_one_of(&points, &mut rng, 6.0),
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

#[cfg(feature = "solidcore")]
#[test]
fn far_placed_copies_are_neither_sampled_nor_moved() {
    let st = state(grid(60));
    // Beside the corner of copy 23, inside no other copy's reach (30 apart, each within 12 of its
    // corner).
    let [x, y, z] = grid_corner(23);
    let at = Vec3::new(x + 0.3, y + 0.2, z + 0.1);
    let (snapped, counts) = sampled(|| edge_mid(&st, at, &|_| true));
    assert!(counts.0 <= 3, "{counts:?}: only the copies within reach are sampled");
    let pending = st.bodies.iter().filter(|b| b.body.has_pending_lazy_record()).count();
    assert!(pending >= 57, "{pending} copies left unmoved");
    assert!(!st.bodies[23].body.has_pending_lazy_record(), "the copy by the point is sampled");
    // The full scan moves every copy; the snap is the same before and after.
    assert_eq!(bits(snapped), bits(edge_mid_before(&st, at)));
    assert!(st.bodies.iter().all(|b| !b.body.has_pending_lazy_record()));
    same_as_before(&st, at);
}

#[cfg(feature = "solidcore")]
#[test]
fn edge_mid_samples_a_tenth_of_the_bodies_or_fewer() {
    let st = state(grid(200));
    let mut rng = Rng(0x2821_2003);
    let (mut after, mut before) = (0, 0);
    for k in 0..20_usize {
        // Not copy 0: every copy not moved yet may stay where the part is, by copy 0.
        let [x, y, z] = grid_corner(1 + rng.index(199));
        let at = Vec3::new(x + rng.within(-1.0, 1.0), y + rng.within(-1.0, 1.0), z + rng.within(-1.0, 1.0));
        let (_, counts) = sampled(|| edge_mid(&st, at, &|_| true));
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
        let at = if k.is_multiple_of(2) { rng.point(-20.0, 260.0) } else { near_one_of(&points, &mut rng, 2.0) };
        let (snapped, counts) = same_as_before(&world, at);
        assert!(snapped.is_some());
        assert!(counts.0 <= world.bodies.len());
    }
}

#[cfg(feature = "solidcore")]
#[test]
#[ignore = "bench: prints the bodies and edges edge_mid samples, before and after #28212"]
fn bench_edge_mid_sampled_bodies() {
    let mut rows = Vec::new();
    let mut row = |name: &str, st: &ModelState, at: Vec3| {
        let (_, after) = sampled(|| edge_mid(st, at, &|_| true));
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

// Refs #8842: the annular end of a revolved tube must accept a sketch.
#[test]
fn revolved_tube_end_accepts_an_exact_face_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,-20],"p1":[15,0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":1,"axis":"Z"}));
    let attached = run(&mut s, "sketch.create", json!({"plane":{"face":[12,0,20]}}));
    assert_eq!(attached["attachment"], "exact_face");
    run(&mut s, "sketch.finish", json!({}));
    // Annulus radii 15 and 10, height 20: pi * (225 - 100) * 20.
    let expected = 2500.0 * std::f64::consts::PI;
    assert!((volume(&mut s) - expected).abs() < 1e-5);
}

// Refs #8890: reference distances can put a larger shallow hole over a bore.
#[test]
fn referenced_shallow_hole_can_enlarge_an_existing_bore() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-25,-35],"p1":[25,35]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":1,"distance":"15"}));
    run(&mut s, "solid.hole", json!({"position":[0,0,15],"diameter":"10","depth":"15"}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "depth":"5", "diameter":"22", "position":[23,0,15], "type":"simple",
            "references":[{"distance":"25","edge":[25,0,15]},
                          {"distance":"35","edge":[0,-35,15]}]
        }),
    );
    // Stock 50*70*15, radius 5 for the lower 10, radius 11 for the upper 5.
    let expected = 52500.0 - (25.0 * 10.0 + 121.0 * 5.0) * std::f64::consts::PI;
    assert!((volume(&mut s) - expected).abs() < 1e-5);
}

/// #29619: a feature made from a face can be redefined: the new sketch of the face goes before
/// the feature that reads it.
#[test]
fn redefining_a_sweep_or_extrude_of_a_face_keeps_its_sketch_before_it() {
    for (command, params) in [
        ("solid.extrude", json!({"face": [5, 5, 5], "face_body": "Base", "distance": 3, "operation": "new"})),
        ("solid.sweep", json!({"face": [5, 5, 5], "face_body": "Base", "path_sketch": "Sketch1", "path": ["l1"], "operation": "new"})),
    ] {
        let mut s = Session::default();
        let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        run("solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Base"}));
        run("sketch.create", json!({"plane": "XZ"}));
        run("sketch.line", json!({"points": [[5, 5], [5, 25]]}));
        run("sketch.finish", json!({}));
        let made = run(command, params.clone())["feature"].as_u64().unwrap();
        run("timeline.redefine", json!({"feature": made, "command": command, "params": params}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command}");
    }
}

/// #29866: a block whose underside is 0.00002 mm or 0.0001 mm below a cone's apex leaves the
/// cone's tip, a cone of that height with a base radius 0.15 / 0.2 of it: volume
/// `pi/3 r^2 h`, 4.712e-15 and 5.890e-13 mm³. The body is measured at that volume instead
/// of refused as having none, as the 0.001 mm tip (5.890e-10 mm³) already was.
#[test]
fn the_tip_a_block_leaves_of_a_cone_is_measured() {
    for h in [0.000_02_f64, 0.000_1, 0.001] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cone",
            json!({"radius": 0.15, "top_radius": 0.0, "height": 0.2, "base": [0.3, 0.2, 0.0], "axis": [0, 0, 1], "body_name": "A"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"length": 0.6, "width": 0.4, "height": 0.25, "corner": [0.0, 0.0, 0.2 - h], "operation": "intersect", "targets": ["A"]}),
        );
        let r = 0.15 * h / 0.2;
        let exact = std::f64::consts::PI / 3.0 * r * r * h;
        let measured = measure(&mut s);
        let got = measured["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        assert!((got - exact).abs() <= 1e-6 * exact, "tip {h}: {got} against {exact}: {measured}");
    }
}

/// The post 10 × 10 × 50 of the next tests where a kernel builds its 20° draft: the four walls
/// meet in a point `h = 5 / tan 20°` = 13.737 above the base, long before the top, so the body is
/// the pyramid of volume `10 · 10 · h / 3` = 457.913 and nothing stands above its tip.
fn is_the_pyramid_of_the_drafted_post(post: &ModelBody) {
    let h = 5.0 / 20f64.to_radians().det_tan();
    let m = solidcraft_kernel::measure(&post.body).unwrap();
    assert!((m.volume - 100.0 * h / 3.0).abs() < 1e-6, "{} against {}", m.volume, 100.0 * h / 3.0);
    assert!((m.bbox.min.z.abs() < 1e-6) && (m.bbox.max.z - h).abs() < 1e-6, "{:?}", m.bbox);
    assert!(post.body.validity().is_empty(), "{:?}", post.body.validity());
}

/// Whether the draft `Taper` built at 20°, the pyramid checked, rather than being refused.
fn taper_built_the_pyramid(s: &Session, post: &str) -> bool {
    let id = s.doc.features.iter().find(|f| f.name == "Taper").map(|f| f.id).expect("the draft");
    let built = s.model.result(id).expect("the draft's result").error.is_none();
    if built {
        is_the_pyramid_of_the_drafted_post(s.model.state().body(post).unwrap());
    }
    built
}

/// A draft the kernel refuses at a face says which: the four walls of a post 10 × 10 × 50
/// drafted 20° about its bottom meet before the top, and the kernel names the -X wall, whose
/// edge closes to nothing. The error lists it (body, face, name, the feature that made it, its
/// kind and why) and keeps the kernel call's failure code; nothing changes. A kernel that builds
/// the draft makes the pyramid the walls close to.
#[test]
fn a_draft_refused_at_a_face_lists_the_face_and_keeps_its_code() {
    use solidcraft_doc::{RefusedHead, RefusedKind, RefusedWhy};
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"}));
    let (features, volume) = (s.doc.features.len(), body_volume(&s, "Post"));
    let draft = json!({"faces": [[10, 5, 25], [0, 5, 25], [5, 10, 25], [5, 0, 25]], "angle": "20 deg", "neutral": "XY", "body": "Post"});
    let e = match s.execute("solid.draft", &draft) {
        Ok(_) => return is_the_pyramid_of_the_drafted_post(s.model.state().body("Post").unwrap()),
        Err(e) => e,
    };
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    assert_eq!(refused.body, "Post");
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!(group.why, RefusedWhy::EdgeVanishes);
    let [face] = group.faces.as_slice() else { panic!("{refused:?}") };
    assert_eq!((face.name.as_str(), face.feature.as_deref(), face.kind), ("F1:-x", Some("Box1"), RefusedKind::Wall));
    let RefusedHead::Draft { degrees } = refused.head else { panic!("{:?}", refused.head) };
    assert!((degrees - 20.0).abs() < 1e-9, "{degrees}");
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.body("Post").unwrap());
    assert_eq!(names.get(face.face).map(String::as_str), Some("F1:-x"), "the face index is the record's");
    assert!(e.error_code().is_some_and(|c| c.class == "refusal"), "{:?}", e.error_code());
    assert_eq!((s.doc.features.len(), body_volume(&s, "Post")), (features, volume), "nothing changes");
}

/// The same refusal reached by redefining a built draft (`timeline.redefine`, the marker at the
/// end, as a script or an agent edits it): the post drafted 5° builds, and redefined to 20° the
/// error lists the -X wall with its code, as the draft's own command does (the redefine runs the
/// constructor in the draft's place, which refuses it there); the 5° draft stays.
#[test]
fn a_draft_redefined_to_a_refused_angle_lists_the_face() {
    use solidcraft_doc::RefusedWhy;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"}));
    let faces = json!([[10, 5, 25], [0, 5, 25], [5, 10, 25], [5, 0, 25]]);
    run(&mut s, "solid.draft", json!({"faces": faces, "angle": "5 deg", "neutral": "XY", "body": "Post", "name": "Taper"}));
    let (features, volume) = (s.doc.features.len(), body_volume(&s, "Post"));
    let redefine =
        json!({"feature": "Taper", "command": "solid.draft", "params": {"faces": faces, "angle": "20 deg", "neutral": "XY", "body": "Post"}});
    let e = match s.execute("timeline.redefine", &redefine) {
        Ok(_) => return is_the_pyramid_of_the_drafted_post(s.model.state().body("Post").unwrap()),
        Err(e) => e,
    };
    let refused = e.refused_faces().unwrap_or_else(|| panic!("no faces listed: {e}"));
    let [group] = refused.groups.as_slice() else { panic!("{refused:?}") };
    assert_eq!(group.why, RefusedWhy::EdgeVanishes);
    let [face] = group.faces.as_slice() else { panic!("{refused:?}") };
    assert_eq!((face.name.as_str(), face.feature.as_deref()), ("F1:-x", Some("Box1")));
    assert!(e.error_code().is_some_and(|c| c.class == "refusal"), "{:?}", e.error_code());
    assert_eq!((s.doc.features.len(), body_volume(&s, "Post")), (features, volume), "the 5° draft stays");
}

/// #29568 with a refusal that names its faces: with "Certify geometry" off, the live preview's
/// fast pass refuses the post's 20° draft with its list and marks it unretried (a draft's refusal
/// is not one the proofs can't change); the certified pass refuses it again, settled, with the
/// same list and code.
#[test]
fn a_fast_preview_draft_refusal_keeps_its_faces_and_is_retried_certified() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        assert!(!s.doc.certify_geometry);
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"}));
        let draft = json!({"faces": [[10, 5, 25], [0, 5, 25], [5, 10, 25], [5, 0, 25]], "angle": "20 deg", "neutral": "XY", "body": "Post"});
        let cmds = vec![("solid.draft".to_string(), draft)];
        let fast = match s.preview_world_evaluated(&cmds) {
            Ok((_, made)) => return is_the_pyramid_of_the_drafted_post(made.0.state().body("Post").unwrap()),
            Err(fast) => fast,
        };
        assert!(fast.is_unretried(), "{fast}");
        let listed = fast.refused_faces().cloned().unwrap_or_else(|| panic!("no faces listed: {fast}"));
        let mut certified = s.scratch();
        certified.model.set_preview_certified(true);
        let Err(again) = certified.preview_world_evaluated(&cmds) else { panic!("the certified preview refuses it too") };
        assert!(!again.is_unretried(), "{again}");
        assert_eq!(again.refused_faces(), Some(&listed), "the same faces, listed again");
        assert_eq!(again.error_code(), fast.error_code());
    });
}

/// A refused face is listed by the feature that made it under that feature's name now: the post's
/// draft, refused once its angle parameter goes to 20°, lists the -X wall under Box1, and after
/// Box1 is renamed Base, under Base (a rename that changes no error's words still evaluates again
/// where a list names the renamed feature).
#[test]
fn a_refused_face_is_listed_under_the_new_name_of_the_feature_that_made_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "5 deg"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"}));
    let faces = json!([[10, 5, 25], [0, 5, 25], [5, 10, 25], [5, 0, 25]]);
    run(&mut s, "solid.draft", json!({"faces": faces, "angle": "A", "neutral": "XY", "body": "Post", "name": "Taper"}));
    let _ = s.execute("parameters.change", &json!({"name": "A", "expression": "20 deg"}));
    if taper_built_the_pyramid(&s, "Post") {
        return;
    }
    let made_by = |s: &Session| {
        let id = s.doc.features.iter().find(|f| f.name == "Taper").map(|f| f.id).expect("the draft");
        let listed = s.model.result(id).and_then(|r| r.refused_faces.clone()).unwrap_or_else(|| panic!("the 20° draft lists no face"));
        listed.groups.iter().flat_map(|g| &g.faces).map(|f| f.feature.clone()).collect::<Vec<_>>()
    };
    let before = made_by(&s);
    assert!(!before.is_empty() && before.iter().all(|f| f.as_deref() == Some("Box1")), "{before:?}");
    run(&mut s, "timeline.rename", json!({"feature": "Box1", "name": "Base"}));
    let after = made_by(&s);
    assert!(!after.is_empty() && after.iter().all(|f| f.as_deref() == Some("Base")), "{after:?}");
}

/// A saved design keeps a refused face's list: the model cache leaves a failure that lists faces
/// out, so opening runs that feature again (as it does a repair's), and the post's 20° draft
/// lists the -X wall again, with the same error, where a saved failure would have come back bare.
#[test]
fn a_reopened_design_lists_the_faces_its_refused_draft_refused() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "5 deg"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"}));
    let faces = json!([[10, 5, 25], [0, 5, 25], [5, 10, 25], [5, 0, 25]]);
    run(&mut s, "solid.draft", json!({"faces": faces, "angle": "A", "neutral": "XY", "body": "Post", "name": "Taper"}));
    let _ = s.execute("parameters.change", &json!({"name": "A", "expression": "20 deg"}));
    if taper_built_the_pyramid(&s, "Post") {
        return;
    }
    let id = s.doc.features.iter().find(|f| f.name == "Taper").map(|f| f.id).expect("the draft");
    let before = s.model.result(id).cloned().expect("the draft's result");
    let listed = before.refused_faces.clone().unwrap_or_else(|| panic!("the 20° draft lists no face: {:?}", before.error));
    assert!(!before.failure_saved(), "a failure that lists faces is not kept as a failure");
    let saved = s.model.saved(&s.doc).expect("the design keeps a model cache");
    let opened = solidcraft_doc::Model::adopt(&s.doc, &saved).expect("the model cache is adopted");
    let after = opened.result(id).expect("the draft's result on opening");
    assert_eq!(after.error, before.error, "the same error");
    assert_eq!(after.refused_faces.as_deref(), Some(listed.as_ref()), "the same faces, listed again");
}

/// A refused face's list names the body its faces are on under that body's name now: the post's
/// draft, refused at 20°, lists its face on Post, and after Post is renamed Column, on Column (the
/// draft's error doesn't quote the body, so the rename evaluates again for the list).
#[test]
fn a_refused_face_is_listed_on_the_new_name_of_its_body() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "5 deg"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "body_name": "Post"}));
    let faces = json!([[10, 5, 25], [0, 5, 25], [5, 10, 25], [5, 0, 25]]);
    run(&mut s, "solid.draft", json!({"faces": faces, "angle": "A", "neutral": "XY", "body": "Post", "name": "Taper"}));
    let _ = s.execute("parameters.change", &json!({"name": "A", "expression": "20 deg"}));
    if taper_built_the_pyramid(&s, "Post") {
        return;
    }
    let on = |s: &Session| {
        let id = s.doc.features.iter().find(|f| f.name == "Taper").map(|f| f.id).expect("the draft");
        s.model.result(id).and_then(|r| r.refused_faces.as_ref().map(|l| l.body.clone())).unwrap_or_else(|| panic!("the 20° draft lists no face"))
    };
    assert_eq!(on(&s), "Post");
    run(&mut s, "body.rename", json!({"body": "Post", "name": "Column"}));
    assert_eq!(on(&s), "Column");
}

/// A wedge whose top face slopes across the axis of a Ø4.2 x 15 hole at the origin, the hole
/// naming the wedge alone, and `Block`, another body, inside the wedge beside the entry point:
/// from y = -1 out and up to 0.5 mm over the entry face's plane.
fn a_hole_beside_a_body_inside_its_part() -> Session {
    let mut s = Session::default();
    let wedge = json!({"corner": [-20, -20, -20], "length": 40, "width": 40, "height": 30, "top_x_min": 0, "top_x_max": 40, "top_z_min": 0, "top_z_max": 10, "body_name": "Wedge"});
    run(&mut s, "solid.wedge", wedge);
    run(&mut s, "solid.box", json!({"corner": [-5, -5, -1], "length": 10, "width": 4, "height": 1.5, "operation": "new", "body_name": "Block"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [0, 0, 0], "direction": [0, 0, -1], "diameter": 4.2, "depth": 15, "targets": ["Wedge"], "name": "Hole"}),
    );
    s
}

/// Opens `fixture`, saved with its model from [`a_hole_beside_a_body_inside_its_part`] by a build
/// whose run-on read every body: it left the block's material over the entry face out of the
/// hole's tools, though the hole doesn't cut the block, so the wedge kept 1.446 mm³ of its own
/// there (the 2.1 mm disc past y = -1, 0.5 mm high). This version drills it: the design is shown
/// as saved at first, the rebuild beside the window says the wedge came out differently and keeps
/// it as saved, and Undo shows it rebuilt.
fn opens_a_hole_saved_while_its_run_on_read_every_body(fixture: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let wedge = body_volume(&a_hole_beside_a_body_inside_its_part(), "Wedge");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = body_volume(&opened, "Wedge");
    assert!((1.0..2.0).contains(&(saved - wedge)), "shown as saved at first: {} mm³ more than rebuilt", saved - wedge);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Wedge came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((body_volume(&opened, "Wedge") - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((body_volume(&opened, "Wedge") - wedge).abs() < 1e-6, "{}", body_volume(&opened, "Wedge") - wedge);
}

/// #31891: `hole-run-on-every-body-0.62.0.sc`, written by the 0.62.0 release CLI. That release
/// numbered its kernel results otherwise, so its features are evaluated again whatever their
/// fingerprints.
#[test]
fn a_hole_saved_by_0_62_0_while_its_run_on_read_every_body_says_it_came_out_differently() {
    opens_a_hole_saved_while_its_run_on_read_every_body("hole-run-on-every-body-0.62.0.sc");
}

/// #31891: `hole-run-on-every-body-before-31891.sc`, saved by a build of main from just before the
/// change, which numbers its kernel results as this version does: only the salt in the hole's
/// fingerprint has it evaluated again.
#[test]
fn a_hole_saved_while_its_run_on_read_every_body_says_it_came_out_differently() {
    opens_a_hole_saved_while_its_run_on_read_every_body("hole-run-on-every-body-before-31891.sc");
}

/// Opens `fixture`, saved with its model by a build of main from just before #32517, where a face
/// standing in a closed cavity of `Base` was read as facing into the material: the design is shown
/// as saved at first (`Base` of volume `saved`), the rebuild beside the window says `Base` came out
/// differently and keeps it as saved, and Undo shows it rebuilt (`rebuilt`).
fn opens_a_plate_in_a_closed_cavity_saved_before_32517(fixture: &str, saved: f64, rebuilt: f64) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let is = |s: &Session, want: f64| (body_volume(s, "Base") - want).abs() < 1e-6 * want;
    assert!(is(&opened, saved), "shown as it was saved at first: {}", body_volume(&opened, "Base"));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Base came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(is(&opened, saved), "kept as saved: {}", body_volume(&opened, "Base"));
    run(&mut opened, "edit.undo", json!({}));
    assert!(is(&opened, rebuilt), "rebuilt: {}", body_volume(&opened, "Base"));
}

/// #32517: one Tab and Slot over two pairs of plates, `Wall` standing on a 10 mm pedestal in the
/// closed cavity of `Base`: `Wall` got no tab. Rebuilt, its 9.2 x 3.2 slot goes through.
#[test]
fn a_tab_slot_saved_before_it_read_a_face_in_a_closed_cavity_says_it_came_out_differently() {
    opens_a_plate_in_a_closed_cavity_saved_before_32517("tab-slot-in-closed-cavity-before-32517.sc", 93_000.0, 93_000.0 - 9.2 * 3.2 * 10.0);
}

/// #32517: an end plate with a Mating Surface on a 30 mm pedestal in the closed cavity of `Base`:
/// nothing was found behind the plate. Rebuilt, its two holes of 18 mm go through.
#[test]
fn an_end_plate_saved_before_it_read_a_face_in_a_closed_cavity_says_it_came_out_differently() {
    let holes = 2.0 * std::f64::consts::PI * 81.0 * 30.0;
    opens_a_plate_in_a_closed_cavity_saved_before_32517("end-plate-mating-in-closed-cavity-before-32517.sc", 3_096_000.0, 3_096_000.0 - holes);
}

/// Boundary Fill of two overlapping boxes (40 and 20 long, 30 × 20) in a part moved 100 mm along
/// x. The cells are picked where the boxes are shown: B alone is 30 × 30 × 20 = 18000 mm³, the
/// overlap 6000 and T alone 6000, with the root or the part active, and after reopening.
#[test]
fn boundary_fill_reads_the_tools_of_a_moved_part_where_they_are_shown() {
    for part_active in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "B"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 20, "corner": [30, 0, 0], "body_name": "T"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
        if part_active {
            run(&mut s, "component.activate", json!({"component": "Part"}));
        }
        run(
            &mut s,
            "solid.boundary_fill",
            json!({"tools": ["B", "T"], "cells": [[135, 15, 10], [110, 15, 10], [145, 15, 10]], "remove_tools": true}),
        );
        let check = |s: &Session| {
            let state = s.world_state().unwrap();
            let mut got: Vec<(f64, f64, f64)> = state
                .bodies
                .iter()
                .map(|b| {
                    let bb = b.body.exact_bounds().unwrap();
                    (bb.min.x, bb.max.x, solidcraft_kernel::measure(&b.body).unwrap().volume)
                })
                .collect();
            got.sort_by(|a, b| a.0.total_cmp(&b.0));
            let want = [(100.0, 130.0, 18000.0), (130.0, 140.0, 6000.0), (140.0, 150.0, 6000.0)];
            assert_eq!(got.len(), want.len(), "{part_active}: {got:?}");
            for (g, w) in got.iter().zip(want) {
                assert!((g.0 - w.0).abs() < 1e-6 && (g.1 - w.1).abs() < 1e-6 && (g.2 - w.2).abs() < 1e-3, "{part_active}: {got:?}");
            }
        };
        check(&s);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
        // The part moves again: the fill goes with its tools.
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [0, 50, 0]}));
        assert!((volume(&mut s) - 30000.0).abs() < 1e-3, "{part_active}: {}", volume(&mut s));
        let state = s.world_state().unwrap();
        for b in &state.bodies {
            assert!((b.body.exact_bounds().unwrap().min.y - 50.0).abs() < 1e-6, "{part_active}: {}", b.name);
        }
    }
}

/// A plane tool is a place in the world: with the part moved 100 mm along x, a construction plane
/// of the root at x = 110 cuts the box's 10 mm end off, a cell of 10 × 30 × 20 = 6000 mm³.
#[test]
fn boundary_fill_plane_cuts_the_tool_of_a_moved_part_where_it_is_shown() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "B"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 110, "name": "Cut"}));
    run(&mut s, "solid.boundary_fill", json!({"tools": ["B"], "planes": ["Cut"], "cells": [[105, 15, 10]], "remove_tools": true}));
    assert!((volume(&mut s) - 6000.0).abs() < 1e-3, "{}", volume(&mut s));
    let state = s.world_state().unwrap();
    let bounds = state.bodies[0].body.exact_bounds().unwrap();
    assert!((bounds.min.x - 100.0).abs() < 1e-6 && (bounds.max.x - 110.0).abs() < 1e-6, "{bounds:?}");
}

/// Tools in two places: B in a part moved 100 mm along x, T in the root at x 130…150. The overlap
/// is 10 × 30 × 20 = 6000 mm³ and cuts a 200 × 30 × 20 root block (from x = 0) down to 114000,
/// whichever tool is listed first.
#[test]
fn boundary_fill_cuts_with_tools_placed_apart() {
    for tools in [json!(["B", "T"]), json!(["T", "B"])] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "B"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 20, "corner": [130, 0, 0], "operation": "new_body", "body_name": "T"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 200, "width": 30, "height": 20, "corner": [0, 0, 0], "operation": "new_body", "body_name": "Block"}),
        );
        run(&mut s, "solid.boundary_fill", json!({"tools": tools, "cells": [[135, 15, 10]], "operation": "cut"}));
        let state = s.world_state().unwrap();
        // The cut takes the slab out of the block's middle, so the block is in two pieces.
        let block: f64 =
            state.bodies.iter().filter(|b| b.name.starts_with("Block")).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
        assert!((block - 114000.0).abs() < 1e-3, "{tools}: {block}");
    }
}

/// The one tool given as a name, not a list, then Edit Feature on the fill that removed it: the
/// cell is still picked where the box is shown, 100 mm along x, and fills its 24000 mm³.
#[test]
fn boundary_fill_edit_reads_the_cell_of_a_removed_tool() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "B"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
    let params = json!({"tools": "B", "cells": [[110, 15, 10]], "remove_tools": true});
    let made = run(&mut s, "solid.boundary_fill", params.clone());
    assert!((volume(&mut s) - 24000.0).abs() < 1e-3, "{}", volume(&mut s));
    run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.boundary_fill", "params": params}));
    assert!((volume(&mut s) - 24000.0).abs() < 1e-3, "{}", volume(&mut s));
}

/// #21347: emboss on a face that reaches a pole, and on other freeform faces.
mod dome_emboss {
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use serde_json::json;
    use solidcraft_kernel::PointClass;

    use super::{run, volume};
    use crate::Session;

    fn dome() -> Session {
        dome_of(json!({"points": [[20, 0], [20, 20], [10, 30], [0, 30]]}))
    }

    /// The solid turned from a control point spline of `spline`, closed along the axis.
    fn dome_of(spline: serde_json::Value) -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
        run(&mut s, "sketch.spline.control_point", spline);
        run(&mut s, "sketch.line", json!({"points": [[0, 30], [0, 0], [20, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "y", "operation": "new", "body_name": "Dome"}));
        s
    }

    /// The dome's surface where its profile is at `t`, turned `turn` radians about the axis: the
    /// profile's cubic Bezier, exactly.
    fn on_dome(t: f64, turn: f64) -> Vec3 {
        let (a, b) = (1.0 - t, t);
        let w = [a * a * a, 3.0 * a * a * b, 3.0 * a * b * b, b * b * b];
        let (r, z) =
            [[20.0, 0.0], [20.0, 20.0], [10.0, 30.0], [0.0, 30.0]].iter().zip(w).fold((0.0, 0.0), |(r, z), (p, w)| (r + w * p[0], z + w * p[1]));
        Vec3::new(r * turn.det_cos(), r * turn.det_sin(), z)
    }

    /// The point of `body`'s faces nearest `near`.
    fn nearest_on(s: &Session, body: &str, near: Vec3) -> Vec3 {
        let b = s.model.state().body(body).unwrap().body.clone();
        let faces: Vec<usize> = (0..b.face_count()).collect();
        solidcraft_kernel::point_closest(near, &b, solidcraft_kernel::Members::Faces(&faces)).unwrap().unwrap().to
    }

    /// Rectangles between each pair of `corners` on the plane `plane`, embossed 1 mm onto the face
    /// of `body` picked at `at`: what they add to the volume, or the refusal.
    fn emboss_mark(s: &mut Session, plane: serde_json::Value, corners: &[[f64; 2]], body: &str, at: Vec3) -> Result<f64, String> {
        let before = volume(s);
        run(s, "sketch.create", json!({"plane": plane, "name": "Mark"}));
        for c in corners.chunks(2) {
            run(s, "sketch.rectangle.two_point", json!({"p0": c[0], "p1": c[1]}));
        }
        run(s, "sketch.finish", json!({}));
        s.execute("solid.emboss", &json!({"sketch": "Mark", "depth": 1, "face": [at.x, at.y, at.z], "targets": body})).map_err(|e| e.to_string())?;
        Ok(volume(s) - before)
    }

    /// #21347: a dome whose revolved face reaches its axis takes an emboss far from the pole, on the
    /// side picked.
    #[test]
    fn an_emboss_on_a_dome_reaching_its_axis_is_built() {
        let mut s = dome();
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -60, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Mark"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.emboss",
            json!({"sketch": "Mark", "depth": 1, "face": [14.634538880876073, 13.56013895018432, 0.7603539285228216], "targets": "Dome"}),
        );
        let added = volume(&mut s) - before;
        assert!((added - 24.5941).abs() < 1e-3, "{added}");
        // The dome's radius at z = 10 is 19.05: half the raise out on the picked side, none on the other.
        let points = [Vec3::new(0.0, 19.55, 10.0), Vec3::new(0.0, -19.55, 10.0)];
        let classes = s.model.state().body("Dome").unwrap().body.classify_points(&points).unwrap();
        assert_eq!(classes, [PointClass::Inside, PointClass::Outside]);
    }

    /// An emboss that takes the slab cropped under its profiles names the offset family in its saved
    /// tag, as one that offsets the whole face does (#34218): the slab is an offset of the face's
    /// pieces, so a build whose offset makes another evaluates the emboss again. The dome's face
    /// reaches its pole, where it cannot be offset whole, so an emboss that builds on it took the
    /// cropped slab.
    #[test]
    fn an_emboss_with_a_cropped_slab_names_the_offset_family() {
        let mut s = dome();
        let side = json!({"origin": [0, -60, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
        let at = nearest_on(&s, "Dome", Vec3::new(0.0, -20.0, 10.0));
        let added = emboss_mark(&mut s, side, &[[-3.0, 8.0], [3.0, 12.0]], "Dome", at).unwrap();
        assert!(added > 0.0, "{added}");
        let tag = s.model.results.last().and_then(|r| r.result_tag()).unwrap_or_default();
        assert!(tag.iter().any(|(family, _)| *family == "offset"), "{tag:?}");
    }

    /// Over the pole, the dome's emboss is refused by name.
    #[test]
    fn an_emboss_over_a_dome_s_pole_is_refused_by_name() {
        let mut s = dome();
        let top = json!({"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let refused = emboss_mark(&mut s, top, &[[-3.0, -2.0], [3.0, 2.0]], "Dome", on_dome(1.0, 0.0)).unwrap_err();
        assert!(refused.contains("the profiles cover a pole of the selected face"), "{refused}");
    }

    /// A mark whose box's edge runs through the pole: the pole is a vertex of the piece under it,
    /// so it is refused by name.
    #[test]
    fn a_mark_whose_box_edge_runs_through_the_pole_is_refused_by_name() {
        let top = json!({"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let refused = emboss_mark(&mut dome(), top, &[[1.2, -2.0], [6.0, 2.0]], "Dome", on_dome(0.05, 2.5)).unwrap_err();
        assert!(refused.contains("the profiles cover a pole of the selected face"), "{refused}");
    }

    /// Marks either side of the pole, clear of it, are built: each takes what it takes alone.
    #[test]
    fn marks_either_side_of_a_dome_s_pole_are_built() {
        let top = || json!({"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let at = on_dome(0.05, 2.5);
        let one = emboss_mark(&mut dome(), top(), &[[-12.0, -2.0], [-6.0, 2.0]], "Dome", at).unwrap();
        let both = emboss_mark(&mut dome(), top(), &[[-12.0, -2.0], [-6.0, 2.0], [6.0, -2.0], [12.0, 2.0]], "Dome", at).unwrap();
        assert!((one - 29.2067).abs() < 1e-3, "{one}");
        assert!((both - 2.0 * one).abs() < 1e-3, "{one} {both}");
    }

    /// A loft between two spline rings has a freeform side: the emboss on it is cut down to the part
    /// under the profile, and adds what it added when the whole side was offset.
    #[test]
    fn an_emboss_on_a_lofted_side_is_built() {
        let mut s = loft();
        let top = json!({"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let at = nearest_on(&s, "Loft", Vec3::new(0.0, 0.0, 40.0));
        let added = emboss_mark(&mut s, top, &[[-3.0, -2.0], [3.0, 2.0]], "Loft", at).unwrap();
        assert!((added - 24.0676).abs() < 1e-3, "{added}");
    }

    /// Two marks whose boxes overlap are cut as one outline: the side is picked for the two
    /// together, and the far side stays as it was. A slot under the overlap splits the far side so
    /// that each far piece lies under one box only.
    #[test]
    fn two_close_marks_on_a_lofted_side_leave_the_far_side_alone() {
        let slotted = || {
            let mut s = loft();
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Slot"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2.5, -30], "p1": [-0.5, 30]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 35, "operation": "cut", "targets": "Loft"}));
            s
        };
        let top = || json!({"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let at = nearest_on(&slotted(), "Loft", Vec3::new(0.0, 0.0, 40.0));
        let (a, b) = ([[-8.0, -2.0], [-2.0, 2.0]], [[-1.0, -2.0], [1.0, 2.0]]);
        let one_a = emboss_mark(&mut slotted(), top(), &a, "Loft", at).unwrap();
        let one_b = emboss_mark(&mut slotted(), top(), &b, "Loft", at).unwrap();
        let mut s = slotted();
        // The side slopes, so the point nearest from below lies some 1.5 toward -x: 2.5 lands clear of the slot.
        let far = [-5.0, 2.5].map(|x| nearest_on(&s, "Loft", Vec3::new(x, 0.0, -40.0)));
        let both = emboss_mark(&mut s, top(), &[a[0], a[1], b[0], b[1]], "Loft", at).unwrap();
        assert!((both - (one_a + one_b)).abs() < 1e-3, "{both} {one_a} {one_b}");
        let state = s.model.state();
        let body = &state.body("Loft").unwrap().body;
        for p in far {
            let classes = body.classify_points(&[Vec3::new(p.x, p.y, p.z - 0.5), Vec3::new(p.x, p.y, p.z + 0.5)]).unwrap();
            assert_eq!(classes, [PointClass::Outside, PointClass::Inside], "{p:?}");
        }
    }

    /// Two marks whose boxes (widened by the slab's thickness, 1.2) touch only at a corner cannot
    /// be cut out as one outline, so the whole side is offset: they add what each adds alone.
    #[test]
    fn marks_whose_boxes_touch_at_a_corner_on_a_lofted_side_are_built() {
        let top = || json!({"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let at = nearest_on(&loft(), "Loft", Vec3::new(0.0, 0.0, 40.0));
        let (a, b) = ([[-7.2, -5.2], [-1.2, -1.2]], [[1.2, 1.2], [7.2, 5.2]]);
        let both = emboss_mark(&mut loft(), top(), &[a[0], a[1], b[0], b[1]], "Loft", at).unwrap();
        // Two 6 x 4 marks raised 1 on the leaning side: each one's own volume, added.
        assert!((both - 48.517105).abs() < 1e-3, "{both}");
        let one_a = emboss_mark(&mut loft(), top(), &a, "Loft", at).unwrap();
        let one_b = emboss_mark(&mut loft(), top(), &b, "Loft", at).unwrap();
        assert!((both - (one_a + one_b)).abs() < 1e-3, "{both} {one_a} {one_b}");
    }

    /// The dome's radius at height `z`, found by classifying points out from its axis.
    fn radius_at(s: &Session, z: f64) -> f64 {
        let body = s.model.state().body("Dome").unwrap().body.clone();
        let (mut inside, mut outside) = (0.0, 40.0);
        for _ in 0..24 {
            let mid = (inside + outside) / 2.0;
            let class = body.classify_points(&[Vec3::new(0.0, mid, z)]).unwrap()[0];
            if class == PointClass::Outside { outside = mid } else { inside = mid }
        }
        (inside + outside) / 2.0
    }

    /// The issue's mark on a dome turned from `spline`, on the side picked: what it adds, raising
    /// that side only.
    fn marked_dome(spline: serde_json::Value) -> f64 {
        let mut s = dome_of(spline);
        let at = nearest_on(&s, "Dome", Vec3::new(3.0, 30.0, 10.0));
        // Half the raise out from the face at the mark's centre (x 0, height 10), along the face
        // normal there, and the same place on the far side.
        let slope = (radius_at(&s, 10.1) - radius_at(&s, 9.9)) / 0.2;
        let step = 0.5 / (1.0 + slope * slope).sqrt();
        let (r, up) = (radius_at(&s, 10.0) + step, 10.0 - step * slope);
        let side = at.y.signum();
        let points = [Vec3::new(0.0, side * r, up), Vec3::new(0.0, -side * r, up)];
        let classes = |s: &Session| s.model.state().body("Dome").unwrap().body.classify_points(&points).unwrap();
        assert_eq!(classes(&s), [PointClass::Outside; 2]);
        let front = json!({"origin": [0, -60, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
        let added = emboss_mark(&mut s, front, &[[-3.0, 8.0], [3.0, 12.0]], "Dome", at).unwrap();
        assert_eq!(classes(&s), [PointClass::Inside, PointClass::Outside]);
        added
    }

    /// #21347: the same on a degree 5 dome.
    #[test]
    fn a_degree_5_dome_takes_an_emboss_off_its_pole() {
        let added = marked_dome(json!({"points": [[20, 0], [20, 12], [18, 22], [12, 28], [5, 30], [0, 30]], "degree": 5}));
        // The 6 x 4 mark raised 1: 24 mm3 on a flat face, a little more where the dome curves away.
        assert!((added - 24.0).abs() < 1.0, "{added}");
    }

    /// #21347: the same on a dome that meets its axis at a slant, in a tip.
    #[test]
    fn a_pointed_dome_takes_an_emboss_off_its_tip() {
        let added = marked_dome(json!({"points": [[20, 0], [20, 20], [10, 25], [0, 30]]}));
        // The 6 x 4 mark raised 1: 24 mm3 on a flat face, a little more where the dome curves away.
        assert!((added - 24.0).abs() < 1.0, "{added}");
    }

    /// A loft between two spline rings: its side is freeform.
    fn loft() -> Session {
        let mut s = Session::default();
        let ring = |r: f64| {
            (0..8).map(|i| f64::from(i) * std::f64::consts::FRAC_PI_4).map(|t| [r * t.det_cos(), 0.75 * r * t.det_sin()]).collect::<Vec<_>>()
        };
        for (name, x, r) in [("Low", -30, 20.0), ("High", 30, 15.0)] {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": name}));
            run(&mut s, "sketch.spline.fit_point", json!({"points": ring(r), "periodic": true}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "body_name": "Loft", "operation": "new"}));
        s
    }

    /// A circle swept along a spline has a freeform wall: the emboss on it is built (offsetting the
    /// whole wall ran past an hour).
    #[test]
    fn an_emboss_on_a_swept_wall_is_built() {
        let mut s = Session::default();
        let profile = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
        run(&mut s, "sketch.finish", json!({}));
        let path =
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}))["sketch"].as_u64().unwrap();
        let wire = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [0, 20], [15, 35], [40, 40]]}))["curves"][0]
            .as_str()
            .unwrap()
            .to_string();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.sweep", json!({"sketch": profile, "path_sketch": path, "path": [wire], "operation": "new", "body_name": "Pipe"}));
        let front = json!({"origin": [0, -40, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
        let at = nearest_on(&s, "Pipe", Vec3::new(0.0, -40.0, 7.0));
        let added = emboss_mark(&mut s, front, &[[-1.5, 5.0], [1.5, 9.0]], "Pipe", at).unwrap();
        assert!((added - 12.402).abs() < 1e-3, "{added}");
    }
}

/// A rib's curves are one chain however each was drawn and whatever order they are listed in: a
/// spline drawn from either end, listed before or after the line it joins, and three lines
/// listed out of order all make the same wall.
#[test]
fn a_rib_reads_its_chain_however_its_curves_were_drawn_and_listed() {
    // A floor and a wall 10 wide (1360 mm³), and a rib `curves` of the XZ sketch `R`, 2 thick,
    // whose curves all lie on the line from (2, 22) up the wall to (22, 2) on the floor.
    let rib = |draw: &[(&str, Value)], curves: &[usize], extra: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XZ","name":"L"}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[40,0],[40,-2],[2,-2],[2,-30],[0,-30]],"closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"L","distance":10,"direction":"symmetric"}));
        run(&mut s, "sketch.create", json!({"plane":"XZ","name":"R"}));
        let drawn: Vec<Value> = draw.iter().map(|(command, p)| run(&mut s, command, p.clone())["curves"][0].clone()).collect();
        run(&mut s, "sketch.finish", json!({}));
        let ids: Vec<&Value> = curves.iter().map(|&i| &drawn[i]).collect();
        let mut params = json!({"sketch":"R","curves":ids,"thickness":2});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "solid.rib", params);
        let body = s.model.state().body("Body1").unwrap().body.clone();
        solidcraft_kernel::measure(&body).unwrap().volume
    };
    let line = |a: [f64; 2], b: [f64; 2]| ("sketch.line", json!({"points":[a, b]}));
    let spline = |p: [[f64; 2]; 3]| ("sketch.spline.fit_point", json!({ "points": p }));
    let lower = line([2., -22.], [12., -12.]);
    let out = spline([[12., -12.], [17., -7.], [22., -2.]]);
    let back = spline([[22., -2.], [17., -7.], [12., -12.]]);
    // The triangle between the rib, the wall and the floor is 200 mm²: 400 mm³ of rib.
    let along = json!({});
    // Along the sketch normal, the same curve as one line is the reference.
    let across = json!({"direction":"normal","depth":3});
    let one_line = rib(&[line([2., -22.], [22., -2.])], &[0], across.clone());
    for upper in [out, back] {
        let draw = [lower.clone(), upper];
        for curves in [[0, 1], [1, 0]] {
            let v = rib(&draw, &curves, along.clone());
            assert!((v - 1760.).abs() < 1e-3, "{draw:?} {curves:?}: {v}");
            let v = rib(&draw, &curves, across.clone());
            assert!((v - one_line).abs() < 1e-3, "{draw:?} {curves:?} across: {v} vs {one_line}");
        }
    }
    let three = [line([2., -22.], [8., -16.]), line([8., -16.], [14., -10.]), line([22., -2.], [14., -10.])];
    for curves in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [2, 1, 0]] {
        let v = rib(&three, &curves, along.clone());
        assert!((v - 1760.).abs() < 1e-3, "{curves:?}: {v}");
    }
}

/// Keep circle start points on a loft between two circles of radius 5, 10 apart, the upper sketch
/// turned a quarter turn about z (its x along world y), so its circle is drawn from +y where the
/// lower one is drawn from +x. Off (the default, and lofts saved before the option): the upper
/// circle starts in line with the lower one, the walls do not twist, and the loft is the
/// cylinder, 10 π 5² = 250π. On: each circle keeps its start, the point at angle θ below is ruled
/// to θ + 90° above, R √((1-t)² + t²) from the axis at height fraction t, so the volume is
/// 10 π R² ∫₀¹ ((1-t)² + t²) dt = 500π/3. The choice is saved only when on, and a redefine that
/// does not name it keeps it. Every call here passes the strict parameter check.
#[test]
fn a_loft_between_turned_circles_keeps_their_start_points_when_asked() {
    use std::f64::consts::PI;
    let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Low"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [0, 1, 0], "y_dir": [-1, 0, 0]}, "name": "High"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "Low"}, {"sketch": "High"}]);
    run(&mut s, "solid.loft", json!({"sections": sections, "name": "Lined"}));
    assert!(rel(volume(&mut s), 250.0 * PI) < 1e-6, "lined up: {}", volume(&mut s));
    let lined = s.doc.find_feature("Lined").map(|f| serde_json::to_value(&f.kind).unwrap()).unwrap();
    assert!(lined.get("keep_circle_starts").is_none(), "off is not saved: {lined}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.loft", json!({"sections": sections, "keep_circle_starts": true, "name": "Twisted"}));
    assert!(rel(volume(&mut s), 500.0 * PI / 3.0) < 1e-6, "kept starts: {}", volume(&mut s));
    run(&mut s, "timeline.redefine", json!({"feature": "Twisted", "command": "solid.loft", "params": {"sections": sections}}));
    assert!(rel(volume(&mut s), 500.0 * PI / 3.0) < 1e-6, "a redefine keeps the choice: {}", volume(&mut s));
    assert!(s.execute("solid.loft", &json!({"sections": sections, "keep_circle_starts": "yes"})).is_err());
}

/// Where the choice above does not go with the loft, the loft is built as without it: along 1 to 4
/// straight guide rails the two circles of radius 5 make the cylinder, 250π. Circles drawn half a
/// turn apart cannot be ruled start to start, every line would go through one point: the refusal
/// names the choice, as the connector it stands for is not one the user drew.
#[test]
fn a_loft_that_cannot_keep_its_circles_starts_builds_without_or_names_the_choice() {
    use std::f64::consts::PI;
    let circles = |x_dir: [i32; 3], y_dir: [i32; 3]| {
        let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
        for (name, z, x_dir, y_dir) in [("Low", 0, [1, 0, 0], [0, 1, 0]), ("High", 10, x_dir, y_dir)] {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": x_dir, "y_dir": y_dir}, "name": name}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
            run(&mut s, "sketch.finish", json!({}));
        }
        s
    };
    let sections = json!([{"sketch": "Low"}, {"sketch": "High"}]);
    let mut s = circles([0, 1, 0], [-1, 0, 0]);
    for (name, x_dir) in [("RX", [1, 0, 0]), ("RY", [0, 1, 0])] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": x_dir, "y_dir": [0, 0, 1]}, "name": name}));
        run(&mut s, "sketch.line", json!({"points": [[5, 0], [5, 10]], "ids": ["out"]}));
        run(&mut s, "sketch.line", json!({"points": [[-5, 0], [-5, 10]], "ids": ["back"]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let rails = [("RX", "out"), ("RX", "back"), ("RY", "out"), ("RY", "back")].map(|(sketch, line)| json!({"sketch": sketch, "curves": [line]}));
    for count in 1..=rails.len() {
        run(&mut s, "solid.loft", json!({"sections": sections, "rails": rails[..count], "keep_circle_starts": true}));
        assert!(rel(volume(&mut s), 250.0 * PI) < 1e-4, "{count} rails: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
    }

    let mut s = circles([-1, 0, 0], [0, -1, 0]);
    let refused = s.execute("solid.loft", &json!({"sections": sections, "keep_circle_starts": true})).unwrap_err().to_string();
    assert!(refused.ends_with("or switch off Keep circle start points"), "{refused}");
    run(&mut s, "solid.loft", json!({"sections": sections}));
    assert!(rel(volume(&mut s), 250.0 * PI) < 1e-6, "{}", volume(&mut s));
}

/// The choice above takes the start of the section's own circle, not of another one its size that
/// touches it: of two circles of radius 5 side by side, the first drawn starts where they touch,
/// half a turn from the second's start. Either lofts to one drawn the same way above, 250π.
#[test]
fn a_loft_keeping_circle_starts_takes_its_own_circle_beside_another() {
    let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
    for (name, z, centers) in [("Low", 0, vec![[-10, 0], [0, 0]]), ("High", 10, vec![[0, 0]])] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        for center in centers {
            run(&mut s, "sketch.circle.center", json!({"center": center, "radius": 5}));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    for profile in [0, 1] {
        let sections = json!([{"sketch": "Low", "profiles": [profile]}, {"sketch": "High"}]);
        run(&mut s, "solid.loft", json!({"sections": sections, "keep_circle_starts": true}));
        assert!(rel(volume(&mut s), 250.0 * std::f64::consts::PI) < 1e-6, "profile {profile}: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
    }
}

/// #34691: a triangle whose sides are 40, 70 and 30 lies flat. The extrude is warned, as the
/// sliver it makes is only what the solver's tolerance leaves, at any size and however the profile
/// is chosen; a real triangle (40, 69, 30) and a plain rectangle give no such warning.
#[test]
fn extruding_a_profile_with_no_area_warns() {
    let extrude_with = |sides: [f64; 3], profiles: Option<Value>| {
        // The triangle is drawn near its size.
        let k = sides[0] / 40.0;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "sk0"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [38.0 * k, 2.0 * k], [k, 28.0 * k]], "closed": true, "ids": ["c0", "c1", "c2"]}));
        for (id, v) in ["c0", "c1", "c2"].into_iter().zip(sides) {
            run(&mut s, "sketch.dimension", json!({"entities": [id], "type": "length", "value": format!("{v} mm")}));
        }
        run(&mut s, "sketch.solve", json!({}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "sk0", "distance": 10.0, "operation": "new", "body_name": "A"});
        if let Some(profiles) = profiles {
            p["profiles"] = profiles;
        }
        run(&mut s, "solid.extrude", p)
    };
    let extrude = |side: f64| extrude_with([40.0, side, 30.0], None);
    let flat = extrude(70.0);
    let warning = flat["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("next to no area"), "{flat}");
    let real = extrude(69.0);
    assert!(real["warning"].as_str().is_none_or(|w| !w.contains("next to no area")), "{real}");
    // Choosing every profile by hand does not hide it; a thin strip is no flat profile.
    // The app's own Extrude dialog sends the picked profile by its number.
    for profiles in [json!("all"), json!([0])] {
        let by_hand = extrude_with([40.0, 70.0, 30.0], Some(profiles));
        assert!(by_hand["warning"].as_str().is_some_and(|w| w.contains("next to no area")), "{by_hand}");
    }
    // Smaller flat triangles leave a wider sliver for their size.
    for sides in [[20.0, 35.0, 15.0], [4.0, 7.0, 3.0]] {
        let small = extrude_with(sides, None);
        assert!(small["warning"].as_str().is_some_and(|w| w.contains("next to no area")), "{sides:?}: {small}");
    }
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "sk0"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1000, 0.01]}));
    run(&mut s, "sketch.finish", json!({}));
    let strip = run(&mut s, "solid.extrude", json!({"sketch": "sk0", "distance": 10.0, "operation": "new", "profiles": "all"}));
    assert!(strip["warning"].as_str().is_none_or(|w| !w.contains("next to no area")), "{strip}");
}

/// #33607: `shell-half-sphere-0.67.1.sc` was saved by pre-fix 0.67.1 from `shell/1972` (a 10 mm
/// sphere split at z = 0, one half shelled 2 mm open on its flat face: total volume
/// `2/3 * pi * (10^3 - 8^3) + 2/3 * pi * 10^3`). That shell goes through `intersect_two_planes`
/// on antiparallel separated planes; the pending result versions force a rebuild on open, and the
/// rebuilt bodies stay valid with the exact analytic volume and unchanged against the saved model.
#[test]
fn a_shelled_half_sphere_saved_by_0_67_1_rebuilds_cleanly() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-half-sphere-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let want_hollow = 2.0 / 3.0 * std::f64::consts::PI * (1000.0 - 512.0);
    let want_solid = 2.0 / 3.0 * std::f64::consts::PI * 1000.0;
    let want_total = want_hollow + want_solid;
    assert!((volume(&mut opened) - want_total).abs() < 1e-6 * want_total, "saved volume: {}", volume(&mut opened));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "rebuilt half-sphere shell should match saved result unchanged, got: {said:?}");
    let st = opened.model.state();
    assert_eq!(st.bodies.len(), 2, "expected 2 hemispheres");
    let mut vols: Vec<f64> = st
        .bodies
        .iter()
        .map(|b| {
            assert!(b.body.validity().is_empty(), "{}: {:?}", b.name, b.body.validity());
            solidcraft_kernel::measure(&b.body).unwrap().volume
        })
        .collect();
    vols.sort_by(f64::total_cmp);
    assert!((vols[0] - want_hollow).abs() < 1e-6 * want_hollow, "hollow: {} vs {want_hollow}", vols[0]);
    assert!((vols[1] - want_solid).abs() < 1e-6 * want_solid, "solid: {} vs {want_solid}", vols[1]);
}

/// #36815 review: a pattern saved without `blend_copies_together` chamfers its copies one by
/// one, so each face keeps the name by its place (`F4:face:<k>`) that later steps picked it by.
/// The fixture: a 34 x 34 x 10 mm block, a pocket of radius 4 and depth 4.88 at x = 8.664 with a
/// 0.322 mm chamfer on its rim, both 4 times around Z, then Offset Face by 0.05 on the chamfer
/// of the copy at (0, -8.664). Saved by the 0.69.0 release, with the field taken out of the
/// pattern before the Offset Face was added, as an older release left it.
///
/// Heights: a chamfer from radius 4 at z = 9.678 to radius 4.322 at z = 10 has its area's centre
/// `0.322 (4 + 2 * 4.322) / (3 * 8.322)` above its foot, at z = 9.84108. Offset 0.05 into the
/// pocket it is the cone `r = 4 + z - 9.678 - 0.05 √2`, from z = 9.748711 to radius 4.251289 at
/// the top: centre z = 9.87563, and its wall's z = (5.12 + 9.748711) / 2 = 7.43436 where the
/// others' is (5.12 + 9.678) / 2 = 7.399. The top face is the square less three holes of radius
/// 4.322 and the one of radius 4.251289 at y = -8.664: its area's centre is at y = -0.017874.
#[test]
fn a_pattern_of_chamfers_saved_without_joint_blends_keeps_its_names_on_their_faces() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-chamfer-by-place-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    s.settle_recheck(true);
    let got = run(&mut s, "model.faces", json!({"body": "Block"}));
    let faces = got["faces"].as_array().expect("the block's faces");
    let (a, low, high, wall, cut_wall) = (8.664, 9.84108, 9.87563, 7.399, 7.43436);
    let expected: [(&str, [f64; 3]); 18] = [
        ("F1:+x", [17.0, 0.0, 5.0]),
        ("F1:-x", [-17.0, 0.0, 5.0]),
        ("F1:+y", [0.0, 17.0, 5.0]),
        ("F1:-y", [0.0, -17.0, 5.0]),
        ("F1:+z", [0.0, -0.017874, 10.0]),
        ("F1:-z", [0.0, 0.0, 0.0]),
        // The original, at +X.
        ("F2:bottom", [a, 0.0, 5.12]),
        ("F2:side", [a, 0.0, wall]),
        ("F3:blend(F1:+z|F2:side)", [a, 0.0, low]),
        // The copies at +Y, -X and -Y.
        ("F2:bottom@F4.1", [0.0, a, 5.12]),
        ("F2:side@F4.1", [0.0, a, wall]),
        ("F4:face:7", [0.0, a, low]),
        ("F2:bottom@F4.2", [-a, 0.0, 5.12]),
        ("F2:side@F4.2", [-a, 0.0, wall]),
        ("F4:face:3", [-a, 0.0, low]),
        ("F2:bottom@F4.3", [0.0, -a, 5.12]),
        ("F2:side@F4.3", [0.0, -a, cut_wall]),
        ("F4:face:0", [0.0, -a, high]),
    ];
    assert_eq!(faces.len(), expected.len(), "{got}");
    for (name, at) in expected {
        let face = faces.iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("no face `{name}`: {got}"));
        for (k, want) in at.iter().enumerate() {
            let c = face["centroid"][k].as_f64().expect("a centre");
            assert!((c - want).abs() < 1e-3, "`{name}` is at {}, not {at:?}", face["centroid"]);
        }
    }
}

/// #36815 review: a pattern's copies of a round that nearly touch are rounded as one by one. A
/// hexagonal boss (corners 4 from its centre, one towards +X, 6.48 high) stands 13.407 from the Z
/// axis on a 40 x 40 x 10 block, with a 1.02 round on its six foot edges, 8 times around Z. The
/// rounds' outer corners are 4 + 1.02 · 2/√3 = 5.1778 from each centre, and the one at 120°
/// reaches `y = 2√3 + 1.02 = 4.4841` at `x = 13.407 - 5.1778 / 2 = 10.8181`, past the plane at
/// 22.5° between the two bosses (`y = x tan 22.5° = 4.4810`): neighbours' rounds overlap.
///
/// Eight separate bosses would be `16000 + 8 (6.48 · 24√3 + 24 · 1.02² (1 - π/4) +
/// 4√3 · 1.02³ (5/6 - π/4))`: the block, each prism, and each round's section along the six sides
/// with its mitred corners. Where rounds overlap the body can only have less, by no more than the
/// rounds. The exact figure there is the one-by-one blend's, built here from the same design.
#[test]
fn a_pattern_of_rounds_that_nearly_touch_is_the_one_by_one_body() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "10"}));
    run(&mut s, "sketch.polygon.inscribed", json!({"center": [13.407, 0], "radius": 4, "sides": 6, "angle": 0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 6.48, "operation": "join", "name": "Boss"}));
    // The middle of each foot edge: 2√3 from the centre, towards 30°, 90° and so on.
    let h = 3.0_f64.sqrt();
    let edges: Vec<[f64; 3]> =
        [[3.0, h], [0.0, 2.0 * h], [-3.0, h], [-3.0, -h], [0.0, -2.0 * h], [3.0, -h]].iter().map(|[x, y]| [13.407 + x, *y, 10.0]).collect();
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1.02, "tangent_chain": false, "name": "Foot"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Boss", "Foot"], "axis": "Z", "count": 8}));
    let mut old = s.doc.as_ref().clone();
    let pattern = old.features.last().unwrap().id;
    let solidcraft_doc::FeatureKind::Pattern { blend_copies_together, .. } = &mut old.feature_mut(pattern).unwrap().kind else {
        panic!("not a pattern");
    };
    assert!(*blend_copies_together, "a new pattern");
    *blend_copies_together = false;
    let mut one_by_one = Session { doc: old.into(), ..Default::default() };
    one_by_one.refresh();

    // Volume, centre of mass, and the faces each copy has (by the eighth their centres are in).
    let read = |s: &mut Session| {
        let measured = run(s, "inspect.measure", json!({}));
        let body = &measured["bodies"][0];
        assert_eq!(body["closed"].as_bool(), Some(true), "{measured}");
        let com: Vec<f64> = body["center_of_mass"].as_array().expect("a centre").iter().filter_map(Value::as_f64).collect();
        let faces = run(s, "model.faces", json!({"body": "Plate"}));
        let mut per_copy = [0usize; 8];
        for face in faces["faces"].as_array().expect("faces") {
            if face["name"].as_str().is_some_and(|n| n.starts_with("F1:")) {
                continue;
            }
            let (x, y) = (face["centroid"][0].as_f64().expect("x"), face["centroid"][1].as_f64().expect("y"));
            let eighth = (y.det_atan2(x) / (PI / 4.0)).round().rem_euclid(8.0) as usize;
            per_copy[eighth % 8] += 1;
        }
        (body["volume_mm3"].as_f64().expect("a volume"), com, per_copy)
    };
    let (volume, com, per_copy) = read(&mut s);
    let (volume_one, _, per_copy_one) = read(&mut one_by_one);
    assert!((volume - volume_one).abs() <= 1e-7 * volume_one, "{volume} against {volume_one}");
    assert_eq!(per_copy, per_copy_one);
    assert!(com[0].abs() < 1e-6 && com[1].abs() < 1e-6, "eight equal copies are centred: {com:?}");
    let r: f64 = 1.02;
    let round = 24.0 * r * r * (1.0 - PI / 4.0) + 4.0 * h * r * r * r * (5.0 / 6.0 - PI / 4.0);
    let apart = 16_000.0 + 8.0 * (6.48 * 24.0 * h + round);
    assert!(volume < apart + 1e-6 && volume > apart - 8.0 * round, "{volume} against {apart}");
}

/// The design of #36333 with the revolve's axis through `(origin, 0, 0)`: a hexagonal prism 16
/// across its flats and 12 long along X, its corners written to nine decimals as the issue's
/// sketch has them, less a triangle (0, 8), (0, 9.237604307), (0.71453118, 9.237604307) of the
/// XY plane turned a whole turn about X, which cuts its six corners at one end as on a nut.
fn hex_prism_less_cone_ring_design(origin: f64) -> String {
    r#"{"format":"solidcraft/96","name":"prism","units":"mm","params":[],"features":[{"type":"sketch","id":4,"name":"Sketch4","plane":{"type":"origin","name":"YZ"},"sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},{"id":"p1","pos":[-9.237604307,0],"fixed":true},{"id":"p2","pos":[-4.618802153,8.0],"fixed":true},{"id":"p3","pos":[4.618802153,8.0],"fixed":true},{"id":"p4","pos":[9.237604307,0],"fixed":true},{"id":"p5","pos":[4.618802153,-8.0],"fixed":true},{"id":"p6","pos":[-4.618802153,-8.0],"fixed":true}],"curves":[{"id":"k1","construction":false,"type":"line","a":1,"b":2},{"id":"k2","construction":false,"type":"line","a":2,"b":3},{"id":"k3","construction":false,"type":"line","a":3,"b":4},{"id":"k4","construction":false,"type":"line","a":4,"b":5},{"id":"k5","construction":false,"type":"line","a":5,"b":6},{"id":"k6","construction":false,"type":"line","a":6,"b":1}],"constraints":[]},"component":2},{"type":"extrude","id":5,"name":"Extrude5","sketch":4,"profiles":{"type":"points","points":[[0,0.1]]},"extent":{"distance":"12 mm","convention":"total_distance","direction":"positive"},"operation":"new_body","component":2},{"type":"sketch","id":8,"name":"Sketch8","plane":{"type":"origin","name":"XY"},"sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},{"id":"p1","pos":[0,8.0],"fixed":true},{"id":"p2","pos":[0,9.237604307],"fixed":true},{"id":"p3","pos":[0.71453118,9.237604307],"fixed":true}],"curves":[{"id":"k1","construction":false,"type":"line","a":1,"b":2},{"id":"k2","construction":false,"type":"line","a":2,"b":3},{"id":"k3","construction":false,"type":"line","a":3,"b":1}],"constraints":[]},"component":2},{"type":"revolve","id":9,"name":"Revolve9","sketch":8,"profiles":{"type":"points","points":[[0.07145311800000001,8.7425625842]]},"axis":{"type":"line","origin":[ORIGIN,0,0],"dir":[1.0,0,0]},"angle":"360 deg","convention":"sketch_normal","operation":"cut","component":2}],"components":[{"id":2,"name":"prism","parent":0}],"occurrences":[{"id":3,"component":2,"parent":0,"name":"prism:1","grounded":true,"transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]}"#
        .replace("ORIGIN", &format!("{origin:?}"))
}

/// #36333: where the revolve's axis origin lies on the X axis changes no geometry, only the
/// last bits of the ring's frame. The issue's prism has its four slanted flats 2.386e-10 inside
/// the ring's inner rim, the circle of radius 8 on the end face: one touch per flat
/// (docs/booleans.md §6). The cut failed in the merge with the origin at +-25 and +-50 and kept
/// faces that bound no material at +-100. At every origin it is one body, its volume the closed
/// form 2655.983705552185 of `solidcore-ops`'s `hex_prism_less_cone_ring_volume` (the prism's
/// 12 A less the ring's part of it, integrated over the cone's radius), equal to 1e-9 relative.
#[test]
fn a_nut_chamfer_revolved_about_any_origin_on_the_prisms_axis_cuts_the_same_body() {
    let want = 2_655.983_705_552_185;
    for origin in [0.0, 12.0, -12.0, 25.0, -25.0, 50.0, -50.0, 100.0, -100.0] {
        let doc = solidcraft_doc::Document::from_json(&hex_prism_less_cone_ring_design(origin)).unwrap();
        let mut s = Session { doc: doc.into(), ..Default::default() };
        s.refresh();
        let errors: Vec<_> = s.model.results.iter().filter_map(|f| f.error.clone()).collect();
        assert!(errors.is_empty(), "origin {origin}: {errors:?}");
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "origin {origin}: {m}");
        let v = volume(&mut s);
        assert!(rel(v, want) < 1e-9, "origin {origin}: {v} vs {want}");
    }
}

/// The review of #36376: hexagonal prisms far from the origin, their corners typed to three or
/// four decimals so that the slanted flats lie 7e-6 or 8e-6 inside the cone's circle, joined
/// with that cone (the review's script) or chamfered by it. The first version of #36333's fix
/// refused both by a rounding error in the last digit ("Bad Gap: Vertex/Face gap across Edgeuse
/// end larger than tol"). The volumes are integrated from these numbers: the prism's, and over
/// the cone's height the disc's part outside the hexagon, or less the hexagon's outside the disc.
#[test]
fn a_cone_joins_or_cuts_a_hex_prism_a_hair_inside_its_rim_far_from_the_origin() {
    let join = (
        json!([[1020.0, 261.547], [1000.0, 273.094], [980.0, 261.547], [980.0, 238.453], [1000.0, 226.906], [1020.0, 238.453], [1020.0, 261.547]]),
        9.096,
        json!([1000.0, 250.0, 0.0]),
        json!([[0, 0], [20, 0], [23.096_317_477, 3.096_317_48], [0, 3.096_317_48], [0, 0]]),
        "join",
        12_958.145_587_897,
    );
    let cut = (
        json!([
            [1942.0, -1124.0983],
            [1920.0, -1111.3966],
            [1898.0, -1124.0983],
            [1898.0, -1149.5017],
            [1920.0, -1162.2034],
            [1942.0, -1149.5017],
            [1942.0, -1124.0983]
        ]),
        9.567,
        json!([1920.0, -1136.8, 0.0]),
        json!([[22, 0], [28.806_824, 0], [28.806_824, 3.929_921_67], [22, 0]]),
        "cut",
        15_947.796_293_255,
    );
    for (hexagon, height, origin, profile, operation, want) in [join, cut] {
        let mut s = Session::default();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Hexagon"})),
            ("sketch.line", json!({"points": hexagon})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Hexagon", "distance": height, "operation": "new", "body_name": "N"})),
            ("sketch.create", json!({"plane": {"origin": origin, "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"})),
            ("sketch.line", json!({"points": profile})),
            ("sketch.finish", json!({})),
            (
                "solid.revolve",
                json!({"sketch": "Profile", "axis": {"origin": origin, "dir": [0, 0, 1]}, "angle": "360 deg", "operation": operation, "targets": ["N"]}),
            ),
        ] {
            run(&mut s, command, params);
        }
        let v = volume(&mut s);
        assert!(rel(v, want) < 1e-9, "{operation}: {v}");
    }
}

/// A session that keeps failed features (#34504, Allow acceptance of failed features) keeps a new
/// fillet that fails, in its failed state with the body as it was before it, and its reply says
/// why; the design saves and reopens with it failing. Off, the fillet is refused.
#[test]
fn a_session_that_keeps_failed_features_keeps_a_new_fillet_that_fails() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let too_big = json!({"edges": [[20, 0, 20]], "radius": 100, "name": "Round"});
    let before = s.doc.clone();
    assert!(s.execute("solid.fillet", &too_big).is_err());
    assert_eq!(s.doc, before, "off, the fillet is refused");
    s.set_keep_failed_features(true);
    let reply = run(&mut s, "solid.fillet", too_big);
    let id = reply["feature"].as_u64().unwrap();
    let error = reply["error"].as_str().map(str::to_string);
    assert!(error.is_some(), "{reply}");
    assert_eq!(s.model.result(id).and_then(|r| r.error.clone()), error);
    assert_eq!(reply["created_bodies"], json!([]));
    assert_eq!(reply["changed_bodies"], json!([]));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let round = reopened.doc.find_feature("Round").map(|f| f.id);
    assert!(round.and_then(|round| reopened.model.result(round)).is_some_and(|r| r.error.is_some()), "it reopens failing");
}

/// #31189: a triangular tool of the plate's height against its slanted wall, its side along that
/// wall 8e-6 outside the plate's and its other side 9° off, leaving the corner the two share
/// 8e-6 below it. The caps of the two are flush.
///
/// The plate's polygon has the shoelace terms 0, 0, 40, 252, 218.176 and 6.336, so its area is
/// 516.512 / 2 = 258.256. The tool's slanted side rises 1.584 in 10, as the wall does
/// (`y = 0.1584 x`), 8e-6 lower, so what the two share is the triangle under the tool's top,
/// `y = -8e-6`, above the wall and right of `x = -10`: its upright side is
/// `h = 1.584 - 8e-6 = 1.583992`, its level side `h / 0.1584`, and its area
/// `h² / 0.3168 = 7.9199200002`. Times the height, 5: the intersection is 39.599600001 and the
/// cut 1291.28 - 39.599600001 = 1251.680399999. The strip between the two walls, 8e-6 wide, is
/// 4e-4 mm³, so the tolerance here, 1e-4 mm³, tells the two walls apart.
#[test]
fn a_cut_and_an_intersection_with_flush_caps_beside_a_shared_corner_are_exact() {
    let common = 1.583992 * 1.583992 / 0.3168 * 5.0;
    for (operation, want) in [("cut", 258.256 * 5.0 - common), ("intersect", common)] {
        let mut s = Session::default();
        let plate = json!([[-10, -1.584], [0, 0], [4, 4], [4, 14], [-14, 14], [-14, -1.584]]);
        let tool = json!([[-10, -1.584008], [0, -8e-06], [-10, -8e-06]]);
        for (name, points) in [("A", plate), ("B", tool)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false, "connect": false}));
            let params = if name == "A" {
                json!({"sketch": name, "distance": 5, "operation": "new"})
            } else {
                json!({"sketch": name, "distance": 5, "operation": operation, "targets": ["Body1"]})
            };
            run(&mut s, "solid.extrude", params);
        }
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "{operation}: {errors:?}");
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "{operation}: volume {got} against {want}");
    }
}

/// The bodies of #28150: `post` (radius 8, z -3..9) shown, with `bottom_plate` (60 x 60 x 5, z
/// -8..-3) under it and `top_plate` (z 30..35) above it, both hidden. The sketch `Pin`, a circle
/// of radius 3, lies on XY inside `post`.
fn a_post_between_hidden_plates() -> Session {
    let mut s = Session::default();
    for (name, z) in [("bottom_plate", -8), ("top_plate", 30)] {
        run(&mut s, "solid.box", json!({"corner": [-30, -30, z], "length": 60, "width": 60, "height": 5, "body_name": name}));
    }
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 12, "base": [0, 0, -3], "axis": "Z", "operation": "new", "body_name": "post"}));
    run(&mut s, "browser.visibility", json!({"items": ["bottom_plate", "top_plate"], "visible": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pin"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The bodies and whether each is shown.
fn shown_bodies(s: &Session) -> Vec<(String, bool)> {
    s.model.state().bodies.iter().map(|b| (b.name.clone(), s.body_visible(&b.name))).collect()
}

/// #28150: a Join at All takes in hidden bodies too. The shown `post` goes into the hidden
/// `bottom_plate`, which keeps its name: the joined body is shown, so the body worked on does not
/// vanish. Undo hides the plate again.
#[test]
fn a_join_that_takes_a_shown_body_into_a_hidden_one_stays_shown() {
    let mut s = a_post_between_hidden_plates();
    let before = shown_bodies(&s);
    run(&mut s, "solid.extrude", json!({"sketch": "Pin", "distance": 26, "direction": "symmetric", "operation": "join", "all_bodies_touched": true}));
    assert_eq!(shown_bodies(&s), [("bottom_plate".to_string(), true), ("top_plate".to_string(), false)]);
    // The pin (z -13..13) sticks 5 out of the plate and 4 out of the post, which stands on it.
    let pi = std::f64::consts::PI;
    let want = 60.0 * 60.0 * 5.0 + pi * 64.0 * 12.0 + pi * 9.0 * (5.0 + 4.0);
    let got = solidcraft_kernel::measure(&s.model.state().body("bottom_plate").unwrap().body).unwrap().volume;
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(shown_bodies(&s), before);
}

/// A hidden body a Join adds to without taking in a shown one stays hidden (#28150): this pin
/// goes down into `bottom_plate` beside `post`.
#[test]
fn a_join_into_a_hidden_body_alone_leaves_it_hidden() {
    let mut s = a_post_between_hidden_plates();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Apart"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let before = shown_bodies(&s);
    run(&mut s, "solid.extrude", json!({"sketch": "Apart", "distance": -10, "operation": "join", "all_bodies_touched": true}));
    assert_eq!(shown_bodies(&s), before);
}

/// An edit that makes a Join reach a hidden body shows the joined body as a new Join does. One
/// that changes a Join already in that body leaves it as it is: hidden since, it stays hidden,
/// also with the history rolled back to the Join, as the Extrude window edits it (#28150).
#[test]
fn an_edited_join_shows_a_hidden_body_only_when_it_newly_takes_in_a_shown_one() {
    let edit = |s: &mut Session, distance: i64| {
        let params = json!({"sketch": "Pin", "distance": distance, "direction": "symmetric", "operation": "join", "all_bodies_touched": true});
        run(s, "timeline.redefine", json!({"feature": "Ext", "command": "solid.extrude", "params": params}));
    };
    for rolled_back in [false, true] {
        let mut s = a_post_between_hidden_plates();
        // 4 long: inside the post, clear of the plate.
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Pin", "distance": 4, "direction": "symmetric", "operation": "join", "all_bodies_touched": true, "name": "Ext"}),
        );
        let at = s.doc.features.iter().position(|f| f.name == "Ext").unwrap();
        let edited = |s: &mut Session, distance: i64| {
            if rolled_back {
                run(s, "timeline.roll_to", json!({"position": at}));
            }
            edit(s, distance);
            run(s, "timeline.roll_to", json!({}));
        };
        assert!(!s.body_visible("bottom_plate"));
        edited(&mut s, 26);
        assert_eq!(shown_bodies(&s), [("bottom_plate".to_string(), true), ("top_plate".to_string(), false)], "rolled back: {rolled_back}");
        run(&mut s, "browser.visibility", json!({"items": ["bottom_plate"], "visible": false}));
        edited(&mut s, 28);
        assert!(!s.body_visible("bottom_plate"), "hidden since, rolled back: {rolled_back}");
        // 80 long newly takes in the hidden top plate, but no shown body: still hidden.
        edited(&mut s, 80);
        assert_eq!(shown_bodies(&s), [("bottom_plate".to_string(), false)], "newly took in a hidden body, rolled back: {rolled_back}");
    }
}

/// A Combine Join is a Join too (#28150): the shown tool goes into the hidden target, which keeps
/// its name, and the joined body is shown.
#[test]
fn a_combine_join_of_a_shown_tool_into_a_hidden_target_shows_the_result() {
    let mut s = a_post_between_hidden_plates();
    run(&mut s, "solid.combine", json!({"target": "bottom_plate", "tools": ["post"], "operation": "join"}));
    assert_eq!(shown_bodies(&s), [("bottom_plate".to_string(), true), ("top_plate".to_string(), false)]);
}

/// A 60 x 20 x 2 plate with `text` on its top, extruded 1 mm as a body per letter: the text's link.
fn lettered_plate(s: &mut Session, text: &str) -> Value {
    run(s, "solid.box", json!({"length": 60, "width": 20, "height": 2, "body_name": "Plate"}));
    run(s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "Words"}));
    let link = run(s, "sketch.text", json!({"text": text, "at": [3, 5], "height": 6}))["link"].clone();
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Words", "distance": 1, "operation": "new", "name": "Letters"}));
    link
}

fn retext(s: &mut Session, link: &Value, text: &str) {
    run(s, "sketch.edit", json!({"sketch": "Words"}));
    run(s, "sketch.edit_text", json!({"link": link, "text": text}));
    run(s, "sketch.finish", json!({}));
    s.refresh();
}

fn feature_warning(s: &Session, name: &str) -> String {
    let result = s.model.result(s.doc.find_feature(name).unwrap().id).unwrap();
    assert!(result.error.is_none(), "{name}: {:?}", result.error);
    result.warning.clone().unwrap_or_default()
}

/// #33885: a Combine holds the names of the letter bodies a text had. A longer text left its new
/// letters as loose bodies and nothing said so. The Combine that joins the letters names them, in
/// a reopened design too, and stops when the text is short again.
#[test]
fn a_longer_text_names_the_letters_its_combine_leaves_loose() {
    let mut s = Session::default();
    let link = lettered_plate(&mut s, "KLM");
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body2", "Body3"], "operation": "join", "name": "Word"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Body1"], "operation": "join", "name": "Raised"}));
    let quiet = "letters left as separate bodies";
    assert!(!feature_warning(&s, "Word").contains(quiet) && !feature_warning(&s, "Raised").contains(quiet));

    retext(&mut s, &link, "KLMNO");
    let bodies: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies, ["Plate", "Body1 (4)", "Body1 (5)"], "the warning changes no body");
    let said = "letters left as separate bodies: `Body1 (4)`, `Body1 (5)` of the text \"KLMNO\" \
                (extrude the text with the operation Join, and new letters join too)";
    let warning = feature_warning(&s, "Word");
    assert_eq!(warning.matches(said).count(), 1, "{warning}");
    assert!(!feature_warning(&s, "Raised").contains(quiet), "one Combine says it");

    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(feature_warning(&reopened, "Word"), warning);

    // From the model its file kept, saved before the note existed.
    let warned = |model: &solidcraft_doc::Model| model.result(s.doc.find_feature("Word").unwrap().id).unwrap().warning.clone().unwrap_or_default();
    let mut saved = s.model.saved(&s.doc).unwrap();
    let mut without = 0;
    for f in saved.records["features"].as_array_mut().unwrap() {
        if let Some(w) = f["warning"].as_str().filter(|w| w.contains(said)) {
            let older = w.replace(said, "older");
            f["warning"] = json!(older);
            without += 1;
        }
    }
    assert_eq!(without, 1);
    let adopted = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
    assert_eq!(adopted.last_recomputed, 0);
    assert_eq!(warned(&adopted).matches(said).count(), 1, "{}", warned(&adopted));
    // A file with no room for the sketch's state, from before the bodies each feature made were
    // kept: the sketch is evaluated again, and only then is it known which bodies the text made.
    let mut thinned = saved;
    assert_eq!(s.doc.features[1].name, "Words");
    thinned.records["features"][1].as_object_mut().unwrap().remove("state").unwrap();
    for state in thinned.records["states"].as_array_mut().unwrap() {
        state.as_object_mut().unwrap().remove("feature_bodies");
    }
    let adopted = solidcraft_doc::Model::adopt(&s.doc, &thinned).unwrap();
    assert_eq!(warned(&adopted).matches(said).count(), 1, "{}", warned(&adopted));

    retext(&mut s, &link, "WXY");
    assert!(!feature_warning(&s, "Word").contains(quiet), "{}", feature_warning(&s, "Word"));
}

/// The new letters are no surprise once a feature uses them: a later Combine takes the note away
/// from the first, whose own result did not change, and its deletion brings the note back.
#[test]
fn letters_another_feature_uses_are_not_called_loose() {
    let mut s = Session::default();
    let link = lettered_plate(&mut s, "KLM");
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Body1", "Body2", "Body3"], "operation": "join", "name": "Raised"}));
    retext(&mut s, &link, "KLMN");
    let quiet = "letters left as separate bodies";
    assert!(feature_warning(&s, "Raised").contains("separate bodies: `Body1 (4)` of the text \"KLMN\""), "{}", feature_warning(&s, "Raised"));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Body1 (4)"], "operation": "join", "name": "Last"}));
    s.refresh();
    assert!(!feature_warning(&s, "Raised").contains(quiet) && !feature_warning(&s, "Last").contains(quiet));
    // Suppressed or rolled back, it uses nothing: the letter is a loose body again.
    for (off, on) in [
        (
            ("timeline.suppress", json!({"feature": "Last", "suppressed": true})),
            ("timeline.suppress", json!({"feature": "Last", "suppressed": false})),
        ),
        (("timeline.rollback", json!({"position": s.doc.features.len() - 1})), ("timeline.rollback", json!({"position": "end"}))),
    ] {
        run(&mut s, off.0, off.1);
        s.refresh();
        assert!(s.model.state().body("Body1 (4)").is_some());
        assert!(feature_warning(&s, "Raised").contains(quiet), "{}: {}", off.0, feature_warning(&s, "Raised"));
        run(&mut s, on.0, on.1);
        s.refresh();
        assert!(!feature_warning(&s, "Raised").contains(quiet), "{}: {}", on.0, feature_warning(&s, "Raised"));
    }
    run(&mut s, "timeline.delete", json!({"feature": "Last"}));
    s.refresh();
    assert!(feature_warning(&s, "Raised").contains(quiet), "{}", feature_warning(&s, "Raised"));
}

/// A later Join with no targets joins every body it touches and names none of them: a slab over the
/// whole text takes the new letters in, so they are not loose. Suppressed, it leaves them loose.
#[test]
fn letters_a_join_of_all_bodies_takes_in_are_not_called_loose() {
    let mut s = Session::default();
    let link = lettered_plate(&mut s, "KLM");
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body2", "Body3"], "operation": "join", "name": "Word"}));
    retext(&mut s, &link, "KLMNO");
    let quiet = "letters left as separate bodies";
    assert!(feature_warning(&s, "Word").contains(quiet));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "Slab"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slab", "distance": 1, "operation": "join", "name": "Cover"}));
    // As a design that keeps no targets has it: every body takes part.
    let mut doc = (*s.doc).clone();
    let cover = doc.features.iter_mut().find(|f| f.name == "Cover").unwrap();
    let solidcraft_doc::FeatureKind::Extrude { targets, target_features, .. } = &mut cover.kind else { panic!("{:?}", cover.kind) };
    targets.clear();
    target_features.clear();
    let mut s = Session::new(doc);
    let state = s.model.state();
    assert!(state.body("Body1 (4)").is_none() && state.body("Body1 (5)").is_none(), "the slab joined them");
    assert!(!feature_warning(&s, "Word").contains(quiet), "{}", feature_warning(&s, "Word"));
    run(&mut s, "timeline.suppress", json!({"feature": "Cover", "suppressed": true}));
    s.refresh();
    assert!(feature_warning(&s, "Word").contains("`Body1 (4)`, `Body1 (5)`"), "{}", feature_warning(&s, "Word"));
}

/// Letters left apart on purpose and bodies that are no letters are not named, and neither is
/// anything when the Combine follows the Extrude itself or the text is extruded with Join, which
/// is what the note advises: the plate then takes every letter of the longer text.
#[test]
fn combines_that_miss_no_new_letter_say_nothing_about_loose_letters() {
    let quiet = "letters left as separate bodies";
    // The middle letter left out, one letter picked, and every letter by its feature.
    let picks = [
        json!({"target": "Body1", "tools": ["Body3"], "operation": "join", "name": "C"}),
        json!({"target": "Plate", "tools": ["Body1"], "operation": "join", "name": "C"}),
        json!({"target": "Plate", "tools": [], "tool_features": ["Letters"], "operation": "join", "name": "C"}),
    ];
    for pick in picks {
        let mut s = Session::default();
        lettered_plate(&mut s, "KLM");
        run(&mut s, "solid.combine", pick.clone());
        assert!(!feature_warning(&s, "C").contains(quiet), "{pick}: {}", feature_warning(&s, "C"));
    }

    // A round pad drawn beside the text: which body is a letter is not known.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Words"}));
    run(&mut s, "sketch.text", json!({"text": "KL", "at": [0, 0], "height": 6}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Words", "distance": 1, "operation": "new", "name": "Letters"}));
    let made: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(made.len(), 3, "{made:?}");
    run(&mut s, "solid.combine", json!({"target": &made[0], "tools": [&made[1]], "operation": "join", "name": "C"}));
    assert!(!feature_warning(&s, "C").contains(quiet), "{}", feature_warning(&s, "C"));

    let mut s = Session::default();
    let link = lettered_plate(&mut s, "KLM");
    run(&mut s, "timeline.delete", json!({"feature": "Letters"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Words", "distance": 1, "operation": "join", "targets": ["Plate"], "name": "Joined"}));
    retext(&mut s, &link, "KLMNO");
    let bodies: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies, ["Plate"]);
    assert_eq!(feature_warning(&s, "Joined"), "");
}

/// Issue #37609: a chamfer at the foot of a wall 3.55 thick whose top dips to 8.036 in the
/// middle, the wall 7e-5 wider at the top than the plate it stands on. The chamfer is higher
/// than the dip, so its line on the wall leaves the wall and comes back. It was refused ("larger
/// than the faces beside its edges allow") from about 8 mm: the line of the sheet's end past the
/// sheet's corner was taken for a crossing of the sheet.
///
/// With h(y) the wall's height (the arc's), a chamfer c adds (c² - max(c - h, 0)²) / 2 over each
/// y of the plate's width; plate and wall add their boxes. The wall's slant sides, left out here,
/// add at most 7.4e-5 · 12.733 · 3.55 = 3.3e-3 to the wall and 7.4e-5 · c² / 2 = 5e-3 to the
/// chamfer, 1.3e-6 of the whole.
#[test]
fn a_chamfer_at_the_foot_of_a_wall_builds_past_the_dip_of_its_top() {
    let (width, thick, length) = (52.033853178689526_f64, 3.5543585027941282_f64, 24.318358502794126_f64);
    let (half, end, dip) = (26.017_f64, 12.733_f64, 8.036_f64);
    let rise = end - dip;
    let radius = (half * half + rise * rise) / (2.0 * rise);
    let height = |y: f64| dip + radius - (radius * radius - y * y).sqrt();
    // Simpson's rule over the plate's width
    let across = |f: &dyn Fn(f64) -> f64| {
        let steps = 20_000;
        let h = width / f64::from(steps);
        let at = |i: i32| f(-0.5 * width + f64::from(i) * h);
        let inner: f64 = (1..steps).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * at(i)).sum();
        (at(0) + inner + at(steps)) * h / 3.0
    };
    for c in [7.712, 9.158, 9.64, 11.568] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": length, "width": width, "height": 2, "corner": [-thick, -0.5 * width, -2], "body_name": "A"}));
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "T", "offset": -thick}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-half, end], "end": [half, end], "through": [0, dip]}));
        run(&mut s, "sketch.line", json!({"points": [[half, end], [0.5 * width, -1], [-0.5 * width, -1], [-half, end]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "T", "distance": thick, "operation": "join", "targets": ["A"]}));
        run(&mut s, "solid.chamfer", json!({"edges": [[0, 0, 0]], "distance": c}));
        let chamfer = across(&|y| {
            let above = (c - height(y)).max(0.0);
            0.5 * (c * c - above * above)
        });
        let expected = length * width * 2.0 + thick * across(&height) + chamfer;
        let v = body_volume(&s, "A");
        assert!((v - expected).abs() < 1.3e-6 * expected, "chamfer {c}: {v}, expected {expected}");
    }
}

/// A radius and a diameter that disagree: the radius was used and the diameter dropped, so a
/// cylinder asked for with radius 5 and diameter 20 came out 10 mm across.
#[test]
fn a_primitive_given_a_radius_and_a_diameter_that_disagree_is_refused() {
    let mut s = Session::default();
    let cases = [
        ("solid.cylinder", json!({"radius": 5, "diameter": 20, "height": 10})),
        ("solid.sphere", json!({"radius": 5, "diameter": 20})),
        ("solid.cone", json!({"radius": 5, "top_radius": 1, "top_diameter": 8, "height": 10})),
        ("solid.cone", json!({"radius": 5, "diameter": "20 mm", "height": 10})),
    ];
    for (cmd, p) in cases {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("diameter") && e.contains("radius") && (e.contains("10 mm") || e.contains("2 mm")), "{cmd}: {e}");
        assert!(s.doc.features.is_empty(), "{cmd}");
    }
    // The same size said twice, and either alone, still build.
    run(&mut s, "solid.cylinder", json!({"radius": 5, "diameter": 10, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": "5 mm", "diameter": "10 mm", "height": 10}));
    run(&mut s, "solid.sphere", json!({"diameter": 10}));
    run(&mut s, "solid.cone", json!({"radius": 5, "diameter": 10, "top_radius": 1, "top_diameter": 2, "height": 10}));
    // A diameter rounded to everyday precision agrees: radius 5 with 10.0001, and a cone's
    // top 1 with 2.0001, build. One 0.1 % off (10.01) is refused.
    run(&mut s, "solid.cylinder", json!({"radius": 5, "diameter": 10.0001, "height": 10}));
    run(&mut s, "solid.sphere", json!({"radius": 5, "diameter": 9.9999}));
    run(&mut s, "solid.cone", json!({"radius": 5, "diameter": 10.0001, "top_radius": 1, "top_diameter": 2.0001, "height": 10}));
    let e = s.execute("solid.cylinder", &json!({"radius": 5, "diameter": 10.01, "height": 10})).unwrap_err().to_string();
    assert!(e.contains("diameter"), "{e}");
}

/// Regression for #34786 review: a cylinder (r = 4, h = 11.5) split in half along Y and painted
/// red on the seam-crossing half in 0.70.0 saved only one of its two seam pieces
/// (`F1:side#[F3:split:left]#2`). Opening it must colour the whole painted half across the
/// cylinder's own seam (`pi * 4 * 11.5 = 144.513 mm^2`, both seam pieces) and leave the other
/// half across the split lines unpainted.
#[test]
fn a_split_cylinder_painted_in_0_70_0_opens_with_whole_half_coloured() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-cylinder-seam-appearance-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let state = s.model.state();
    let body = state.body("B").expect("body B");
    let colors = s.doc.face_colors(body);
    let red = solidcraft_doc::appearance::Look::custom([255, 0, 0], 1.0);
    let red_faces: Vec<usize> = colors.iter().filter(|(_, look)| look == &red).map(|(i, _)| *i).collect();
    assert_eq!(red_faces.len(), 2, "both seam pieces of the painted half must be red: {colors:?}");
    let face_infos = body.body.faces(0.05).unwrap();
    let red_area: f64 = red_faces.iter().map(|idx| face_infos.iter().find(|f| f.index == *idx).expect("face info").area).sum();
    let half_area = std::f64::consts::PI * 4.0 * 11.5;
    assert!((red_area - half_area).abs() < 1e-3, "expected full painted half area {half_area:.6} mm^2, got {red_area:.6} mm^2");
    assert_eq!(colors.len(), 2, "other half across the split lines must stay unpainted: {colors:?}");
}

/// A split line drawn exactly on the cylinder's seam cuts no new edge: the colour still stays on
/// its own side of it, and painting that side again replaces its colour (#34786).
#[test]
fn a_colour_stays_on_its_side_of_a_split_along_the_seam() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "E"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "E", "distance": 11.5, "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [6, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 6]]}));
    run(&mut s, "sketch.finish", json!({}));
    let on_quarter = [8.0_f64.sqrt(), 8.0_f64.sqrt(), 5.0];
    run(&mut s, "solid.split_face", json!({"faces": [on_quarter], "body": "B", "sketch": "S", "loops": true}));
    for color in ["#00ff00", "#ff0000"] {
        run(&mut s, "appearance.assign", json!({"faces": [on_quarter], "body": "B", "color": color}));
    }
    let state = s.model.state();
    let body = state.body("B").expect("body B");
    let colors = s.doc.face_colors(body);
    let red = solidcraft_doc::appearance::Look::custom([255, 0, 0], 1.0);
    assert!(!colors.is_empty() && colors.iter().all(|(_, look)| look == &red), "only the last colour shows: {colors:?}");
    let faces = body.body.faces(0.05).unwrap();
    let painted: f64 = colors.iter().map(|(i, _)| faces.iter().find(|f| f.index == *i).expect("face info").area).sum();
    let quarter = std::f64::consts::PI * 2.0 * 11.5;
    assert!((painted - quarter).abs() < 1e-3, "expected the painted quarter {quarter:.6} mm^2, got {painted:.6} mm^2");
}

/// Painting one side of an unsplit seam green and then painting the other side of the same seam
/// red makes the whole logical quarter red (last colour wins across the seam, #34786).
#[test]
fn repainting_the_other_side_of_a_seam_replaces_the_whole_quarters_colour() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 6, "height": 11.5, "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5.656854, -5.656854]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5.656854, 5.656854]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_face", json!({"faces": [[6, 0, 5]], "body": "B", "sketch": "S", "loops": true}));
    run(&mut s, "appearance.assign", json!({"faces": [[4.500666, -3.967873, 5]], "body": "B", "color": "#00ff00"}));
    run(&mut s, "appearance.assign", json!({"faces": [[4.500666, 3.967873, 5]], "body": "B", "color": "#ff0000"}));
    let state = s.model.state();
    let body = state.body("B").expect("body B");
    let colors = s.doc.face_colors(body);
    let red = solidcraft_doc::appearance::Look::custom([255, 0, 0], 1.0);
    assert_eq!(colors.len(), 2, "both seam halves must be coloured: {colors:?}");
    assert!(colors.iter().all(|(_, look)| look == &red), "last colour must win across the seam: {colors:?}");
    let faces = body.body.faces(0.05).unwrap();
    let painted: f64 = colors.iter().map(|(i, _)| faces.iter().find(|f| f.index == *i).expect("face info").area).sum();
    let quarter = std::f64::consts::PI * 3.0 * 11.5;
    assert!((painted - quarter).abs() < 1e-3, "expected full painted quarter {quarter:.6} mm^2, got {painted:.6} mm^2");
}

/// The least and the greatest corner of body `B`, on its exact shape.
fn scaled_box(s: &Session) -> [[f64; 3]; 2] {
    let b = s.model.state().body("B").expect("body B").body.exact_bounds().unwrap();
    [b.min, b.max].map(|p| [p.x, p.y, p.z])
}

fn assert_box(s: &Session, min: [f64; 3], max: [f64; 3], what: &str) {
    let got = scaled_box(s);
    let off = got.iter().flatten().zip([min, max].iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(off < 1e-6, "{what}: {got:?}, expected {min:?} to {max:?}");
}

fn box_to_size(length: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "50 mm"}));
    run(&mut s, "solid.box", json!({"length": length, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "B", "name": "Block"}));
    s
}

/// The sizes Scale `name` can be edited as.
fn sizes_shown(s: &Session, name: &str) -> Option<[Option<String>; 3]> {
    crate::cmd::scale_size::saved_sizes(s, s.doc.find_feature(name).expect("the Scale").id)
}

/// Scale takes the size its bodies get along X, Y and Z (#41676). A 40 x 20 x 10 box from the
/// origin, asked to be 100 long and 5 high, runs to (100, 20, 5) and keeps its width exactly. A
/// redefine measures the box from before the Scale, so 60 is 60 and not 60 times 100 / 40.
#[test]
fn scale_reaches_the_size_asked_for() {
    let mut s = box_to_size(json!(40));
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "size": [100, null, "5 mm"], "name": "Sized"}));
    assert_box(&s, [0.0; 3], [100.0, 20.0, 5.0], "made");
    assert_eq!(sizes_shown(&s, "Sized"), Some([Some("100 mm".to_string()), None, Some("5 mm".to_string())]));
    run(&mut s, "timeline.redefine", json!({"feature": "Sized", "command": "solid.scale", "params": {"bodies": ["B"], "size": ["60 mm", 30, null]}}));
    assert_box(&s, [0.0; 3], [60.0, 30.0, 10.0], "redefined");
}

/// A parameter in the size drives it: 50, then 80. The box growing from 40 to 60 before the Scale
/// grows with the factor it has, 80 / 40 = 2, to 120.
#[test]
fn a_parameter_in_a_scales_size_drives_it() {
    let mut s = box_to_size(json!("w - 10"));
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "50 mm"}));
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "size": ["long", null, null]}));
    assert_box(&s, [0.0; 3], [50.0, 20.0, 10.0], "made");
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "80 mm"}));
    assert_box(&s, [0.0; 3], [80.0, 20.0, 10.0], "the size changed");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "70 mm"}));
    assert_box(&s, [0.0; 3], [120.0, 20.0, 10.0], "the box changed");
}

/// Bodies picked together get the size as one: a box to x = 40 and one from 60 to 80 are 80 long
/// together, so 160 doubles both, and `B` runs to 80. A bare number is in the design's unit, and
/// so is a count: 2 in = 50.8 mm.
#[test]
fn a_scales_size_is_that_of_all_its_bodies_in_the_designs_unit() {
    let mut s = box_to_size(json!(40));
    run(&mut s, "solid.box", json!({"length": 20, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "C"}));
    run(&mut s, "solid.scale", json!({"bodies": ["B", "C"], "size": [160, null, null]}));
    assert_box(&s, [0.0; 3], [80.0, 20.0, 10.0], "both");
    let mut s = box_to_size(json!("40 mm"));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "1", "unit": ""}));
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "size": [2, "n * 2", "1 in"]}));
    let [min, max] = scaled_box(&s);
    assert!((max[0] - 50.8).abs() < 1e-6 && (max[1] - 50.8).abs() < 1e-6 && (max[2] - 25.4).abs() < 1e-6, "{min:?} {max:?}");
}

/// In an inch design the 1 of `w + 1` is an inch, as in every other length: with `w` 25.4 mm the box
/// gets 25.4 + 25.4 = 50.8 mm, and with `w` 50.8 mm it gets 76.2 mm. A number that can't be given its
/// unit is refused, and in a millimetre design `w + 1` stays as typed.
#[test]
fn a_number_added_to_a_parameter_in_a_scales_size_is_in_the_designs_unit() {
    let mut s = box_to_size(json!("40 mm"));
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "25.4 mm"}));
    run(&mut s, "document.units", json!({"units": "in"}));
    let e = s.execute("solid.scale", &json!({"bodies": ["B"], "size": ["max(w, 1)", null, null]})).unwrap_err().to_string();
    assert!(e.contains("`size` along X") && e.contains("its unit"), "{e}");
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "size": ["w + 1", null, null], "name": "Sized"}));
    assert_box(&s, [0.0; 3], [50.8, 20.0, 10.0], "made");
    assert_eq!(sizes_shown(&s, "Sized"), Some([Some("w + 1 in".to_string()), None, None]));
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "50.8 mm"}));
    assert_box(&s, [0.0; 3], [76.2, 20.0, 10.0], "the parameter changed");
    let mut s = box_to_size(json!(40));
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "size": ["w + 1", null, null], "name": "Sized"}));
    assert_box(&s, [0.0; 3], [51.0, 20.0, 10.0], "in mm");
    assert_eq!(sizes_shown(&s, "Sized"), Some([Some("w + 1".to_string()), None, None]));
}

/// A Scale is edited as sizes only while asking for them again gives the factors it has. The factor
/// (100 mm) / (40 mm) = 2.5 makes a box of 40 to 100; the box grown to 80 is 200 then, and 100 is no
/// longer its size. The same goes for a number that would now be read in another unit.
#[test]
fn a_scale_whose_factors_give_another_size_now_keeps_its_factors() {
    let mut s = box_to_size(json!("w - 10"));
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "factors": ["(100 mm) / (40 mm)", "1", "1"], "name": "Older"}));
    assert_eq!(sizes_shown(&s, "Older"), Some([Some("100 mm".to_string()), None, None]));
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "90 mm"}));
    assert_box(&s, [0.0; 3], [200.0, 20.0, 10.0], "the box changed");
    assert_eq!(sizes_shown(&s, "Older"), None);
    let mut s = box_to_size(json!("40 mm"));
    run(&mut s, "solid.scale", json!({"bodies": ["B"], "factors": ["(w + 1) / (40 mm)", "1", "1"], "name": "Older"}));
    assert!(sizes_shown(&s, "Older").is_some());
    run(&mut s, "document.units", json!({"units": "in"}));
    let before = scaled_box(&s);
    if let Some(shown) = sizes_shown(&s, "Older") {
        let params = json!({"bodies": ["B"], "size": shown});
        run(&mut s, "timeline.redefine", json!({"feature": "Older", "command": "solid.scale", "params": params}));
    }
    assert_box(&s, before[0], before[1], "edited as it is shown");
}

/// Beside a feature whose body is there, a listed body that is gone is skipped, as with a factor.
#[test]
fn a_scales_size_skips_a_body_that_is_gone_beside_a_feature() {
    let mut s = box_to_size(json!(40));
    let r = run(&mut s, "solid.scale", json!({"bodies": ["Gone"], "body_features": ["Block"], "size": [100, null, null]}));
    assert_box(&s, [0.0; 3], [100.0, 20.0, 10.0], "made");
    assert!(r.to_string().contains("`Gone` is missing"), "{r}");
}

/// What gives no size is refused, naming it, and makes no feature.
#[test]
fn a_scales_size_that_gives_none_is_refused() {
    let mut s = box_to_size(json!(40));
    let features = s.doc.features.len();
    for (size, says) in [
        (json!({"size": [0, null, null]}), "along X must be more than 0"),
        (json!({"size": [null, "-5 mm", null]}), "along Y must be more than 0"),
        (json!({"size": [null, null, "30 deg"]}), "size"),
        (json!({"size": [10, 10]}), "three values"),
        (json!({"size": [10, 10, 10], "factor": 2}), "not two of them"),
        (json!({}), "`size`"),
    ] {
        let mut params = size.clone();
        params["bodies"] = json!(["B"]);
        let e = s.execute("solid.scale", &params).unwrap_err().to_string();
        assert!(e.contains(says), "{size}: {e}");
    }
    assert_eq!(s.doc.features.len(), features);
    // A flat sheet has no height to reach one from.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Flat"}));
    let e = s.execute("solid.scale", &json!({"bodies": ["Flat"], "size": [null, null, 5]})).unwrap_err().to_string();
    assert!(e.contains("flat along Z"), "{e}");
}

/// Two boxes built at one place, each in its own component, and `B` placed 100 mm along X: a pick on
/// each top is one point in the two components' frames.
fn two_boxes_placed_apart(size_b: f64) -> Session {
    boxes_placed_apart(&[("A", 10.0, 0), ("B", size_b, 100)])
}

/// Boxes built at one place, each in its own component, and placed along X.
fn boxes_placed_apart(boxes: &[(&str, f64, i32)]) -> Session {
    let mut s = Session::default();
    for &(name, size, x) in boxes {
        let made = run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": size, "width": size, "height": 10, "body_name": name}));
        run(&mut s, "component.activate", json!({"component": 0}));
        if x != 0 {
            run(&mut s, "occurrence.move", json!({"occurrence": made["occurrence"], "translate": [x, 0, 0], "space": "world"}));
        }
    }
    s
}

/// Faces picked on two parts that have a face at the same place in their own components: each pick
/// is on its own part. Both went to the first part, and the second stayed as it was without a word.
#[test]
fn faces_picked_on_two_parts_built_at_one_place_stay_on_their_own_part() {
    // A box less its four top edges rounded at r, by the slices across the height: at `h` below the
    // top the square is `size - 2 (r - sqrt(r^2 - (r - h)^2))` wide.
    let rounded = |size: f64, r: f64| {
        let gone = r * r * (1.0 - std::f64::consts::PI / 4.0);
        // (the second moment of the corner's square, for the four mitres)
        let twice = r * r * r * (5.0 / 3.0 - std::f64::consts::PI / 2.0);
        size * size * 10.0 - 4.0 * size * gone + 4.0 * twice
    };
    for size_b in [10.0, 14.0] {
        let (a, b) = (json!([5, 5, 10]), json!([100.0 + size_b / 2.0, size_b / 2.0, 10]));
        for faces in [json!([a, b]), json!([b, a])] {
            let mut s = two_boxes_placed_apart(size_b);
            let made = run(&mut s, "solid.fillet", json!({"faces": faces, "radius": 1}));
            let volume = |s: &Session, name: &str| s.model.state().body(name).unwrap().body.volume_at(1e-10).unwrap();
            let check = |s: &Session, r: f64| {
                for (name, size) in [("A", 10.0), ("B", size_b)] {
                    let (got, want) = (volume(s, name), rounded(size, r));
                    assert!((got - want).abs() < 1e-6 * want, "{name}, {size_b}, {faces}: {got} against {want}");
                }
            };
            check(&s, 1.0);
            // They stay there in an edit of the radius, in one that sends the saved points again
            // (in the parts' own frames), and in one from the window, which sends the picks.
            run(&mut s, "timeline.edit", json!({"feature": made["feature"], "set": {"radius": 1.5}}));
            check(&s, 1.5);
            let half = |p: &Value| if p == &a { json!([5, 5, 10]) } else { json!([size_b / 2.0, size_b / 2.0, 10]) };
            let saved: Vec<Value> = faces.as_array().unwrap().iter().map(half).collect();
            run(&mut s, "timeline.edit", json!({"feature": made["feature"], "set": {"faces": saved, "radius": 1.8}}));
            check(&s, 1.8);
            run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.fillet", "params": {"faces": faces, "radius": 2}}));
            check(&s, 2.0);
            // One body at a time: refused, and it names both.
            let mut s = two_boxes_placed_apart(size_b);
            let e = s.execute("solid.shell", &json!({"faces": faces, "thickness": 1})).unwrap_err().to_string();
            let names_both = |e: &str| e.contains("more than one body (A and B)") || e.contains("more than one body (B and A)");
            assert!(names_both(&e), "{e}");
            for (id, p) in [
                ("solid.offset_face", json!({"faces": faces, "distance": 1})),
                ("solid.draft", json!({"faces": faces, "angle": "5 deg", "neutral": "XY"})),
                ("face.delete", json!({"faces": faces})),
            ] {
                let e = s.execute(id, &p).unwrap_err().to_string();
                assert!(names_both(&e), "{id}: {e}");
            }
        }
    }
}

/// The same where the larger box is made first and picked second, outside the smaller one's top:
/// the larger one has a face at both picks, so neither order of the parts may let it through.
#[test]
fn faces_picked_on_two_parts_are_refused_for_one_body_whichever_part_was_made_first() {
    for boxes in [[("B", 14.0, 100), ("A", 10.0, 0)], [("A", 10.0, 0), ("B", 14.0, 100)]] {
        for faces in [json!([[5, 5, 10], [112, 12, 10]]), json!([[112, 12, 10], [5, 5, 10]])] {
            let mut s = boxes_placed_apart(&boxes);
            for (id, p) in [("solid.shell", json!({"faces": faces, "thickness": 1})), ("solid.offset_face", json!({"faces": faces, "distance": 1}))] {
                let e = s.execute(id, &p).unwrap_err().to_string();
                assert!(e.contains("more than one body (A and B)") || e.contains("more than one body (B and A)"), "{id}, {boxes:?}, {faces}: {e}");
            }
        }
    }
}

/// A face given by name among picked ones is no pick: each saved name is its own part's, in the
/// order they were given.
#[test]
fn a_face_given_by_name_among_picks_on_other_parts_keeps_its_place() {
    let mut s = boxes_placed_apart(&[("A", 10.0, 0), ("B", 10.0, 100), ("C", 10.0, 200)]);
    let top = |s: &Session, body: &str| {
        let st = s.model.state();
        let b = st.body(body).unwrap();
        let at = Vec3::new(5.0, 5.0, 10.0);
        b.picked_face_name(b.body.face_at_point(at).unwrap().unwrap(), at).unwrap()
    };
    let want = ["A", "B", "C"].map(|b| top(&s, b));
    let made = run(&mut s, "solid.fillet", json!({"faces": [want[0], [105, 5, 10], [205, 5, 10]], "radius": 1}));
    let id = made["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(id).unwrap().face_names, want);
}
