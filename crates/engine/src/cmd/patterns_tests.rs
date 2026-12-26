use cad_geom::det::DetMath;
use solidcraft_geom::{MeshGeom, Vec3Geom};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// #31189: a valve key's plate has four arms whose walls run into fillets cut into facets, its
/// corners rounded to binary32 as a converted mesh's are, and half of one arm is raised by an
/// extrusion joined to it. A circular pattern puts three copies on the other arms, whose corners
/// lie up to 5.3e-6 off the plate's. An arm's straight side then crosses the first facet of the
/// fillet beside it, 90°/`facets`/2 off it, up to 3.6e-5 from the corner the two share, and that
/// crossing was made a second corner: refused ("a merged vertex needs tolerance …", "another
/// entity is already related", "not a closed solid", by the number of facets).
///
/// The plate lies below z = 0 and the raised halves above it, disjoint, so the volume is the
/// plate's polygon area × 8 plus four times the raised polygon's × 12. The corners taken for one
/// lie within the 2e-5 two tolerances reach, along at most 4 × 27 mm of outline 12 high: under
/// 0.026 mm³ of 8800, 3e-6 of it.
#[test]
fn circular_pattern_of_a_raised_half_arm_on_a_faceted_plate() {
    fn area(points: &[[f64; 2]]) -> f64 {
        points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs() / 2.0
    }
    let round = |v: f64| v as f32 as f64;
    let center = [113.0, 17.3];
    for facets in [3, 5, 6, 8] {
        // One side of the arm along +x: a fillet of radius 3 off the hub (radius 14), the
        // straight wall 4 off the axis, and a flare at the tip.
        let start = (14.0f64 * 14.0 - 7.0 * 7.0).sqrt();
        let mut side: Vec<[f64; 2]> = (0..=facets)
            .map(|i| {
                let angle = PI + PI / 2.0 * i as f64 / facets as f64;
                [start + 3.0 + 3.0 * angle.det_cos(), 7.0 + 3.0 * angle.det_sin()]
            })
            .collect();
        side.extend([[23.0, 4.0], [24.5, 7.0]]);
        let arm: Vec<_> = side.iter().map(|p| [p[0], -p[1]]).chain(side.iter().rev().copied()).collect();
        let plate: Vec<[f64; 2]> = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]]
            .iter()
            .flat_map(|[c, s]| arm.iter().map(move |p| [round(center[0] + p[0] * c - p[1] * s), round(center[1] + p[0] * s + p[1] * c)]))
            .collect();
        let upper = &plate[side.len()..arm.len()];
        let cut = round(center[1] + 2.5);
        let mut raised = vec![[upper[0][0], cut]];
        raised.extend_from_slice(upper);
        raised.push([upper[upper.len() - 1][0], cut]);
        let expected = area(&plate) * 8.0 + 4.0 * area(&raised) * 12.0;

        let mut s = Session::default();
        for (command, params) in [
            ("sketch.create", json!({"plane":"XY","name":"Key"})),
            ("sketch.line", json!({"points":plate,"closed":true,"infer":false,"connect":false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch":"Key","distance":-8,"body_name":"Plate"})),
            ("sketch.create", json!({"plane":"XY","name":"HalfArm"})),
            ("sketch.line", json!({"points":raised,"closed":true,"infer":false,"connect":false})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch":"HalfArm","distance":12,"operation":"join","targets":["Plate"],"name":"Raised"})),
            ("solid.pattern.circular", json!({"features":["Raised"],"axis":{"origin":[center[0],center[1],0],"dir":[0,0,1]},"count":4,"angle":360})),
        ] {
            run(&mut s, command, params);
        }
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "{facets} facets: {errors:?}");
        assert_eq!(s.model.state().bodies.len(), 1, "{facets} facets: all four halves join the plate");
        let v = volume(&mut s);
        assert!(rel(v, expected) < 3e-6, "{facets} facets: volume {v} against {expected}");
    }
}

/// A body mirrored as a new body is made of what the body is: the copy takes its physical
/// material and appearance. Before, the copy came out with neither.
#[test]
fn a_mirrored_copy_keeps_the_material_and_appearance_of_its_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#d01c1c"}));
    let r = run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
    let copy = r["created_bodies"][0].as_str().unwrap().to_string();
    assert_ne!(copy, "Block");
    assert_eq!(s.doc.resolved_body_material(&copy), Some("Steel"));
    assert_eq!(s.doc.body_material(&copy), "Steel");
    let look = s.doc.appearances.bodies.get("Block");
    assert!(look.is_some());
    assert_eq!(s.doc.appearances.bodies.get(&copy), look);
}

/// A Mirror of two bodies still mirrors one when the feature that makes the other is suppressed,
/// as a pattern of them does, and says which body it left out. Before, the whole Mirror failed
/// with "unknown body". Each copy keeps its name while the other is left out, after a save and
/// reopen, and once the feature is back. With every body's feature suppressed nothing is mirrored.
#[test]
fn a_mirror_of_bodies_leaves_out_a_body_whose_feature_is_suppressed() {
    fn copies(s: &Session, mirror: u64) -> Vec<(String, i64)> {
        let mut found: Vec<_> = s
            .model
            .state()
            .bodies
            .iter()
            .filter(|b| b.feature == mirror)
            .map(|b| (b.name.clone(), b.body.exact_bounds().map_or(i64::MIN, |bounds| bounds.center().y.round() as i64)))
            .collect();
        found.sort();
        found
    }
    let both = [("A (2)".to_string(), 2), ("B (2)".to_string(), 22)];
    for (suppressed, body, kept) in [("BoxA", "A", &both[1..]), ("BoxB", "B", &both[..1])] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "name": "BoxA", "body_name": "A"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 4, "width": 4, "height": 4, "corner": [0, 20, 0], "operation": "new_body", "name": "BoxB", "body_name": "B"}),
        );
        let id = run(&mut s, "solid.mirror", json!({"bodies": ["A", "B"], "plane": "YZ", "name": "Mirror"}))["feature"].as_u64().unwrap();
        assert_eq!(copies(&s, id), both);
        run(&mut s, "timeline.suppress", json!({"feature": suppressed, "suppressed": true}));
        let result = s.model.result(id).unwrap();
        assert!(result.error.is_none(), "{suppressed}: {:?}", result.error);
        let note = format!("`{body}` is left out: the feature that makes it is suppressed");
        assert_eq!(result.warning.as_deref(), Some(note.as_str()));
        assert_eq!(copies(&s, id), kept, "{suppressed} suppressed");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(copies(&reopened, id), kept, "{suppressed} suppressed, reopened");
        run(&mut s, "timeline.suppress", json!({"feature": suppressed, "suppressed": false}));
        assert_eq!(copies(&s, id), both, "{suppressed} back");
        for feature in ["BoxA", "BoxB"] {
            run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
        }
        let error = s.model.result(id).unwrap().error.clone().unwrap_or_default();
        assert!(error.contains("unknown body `A`"), "{error}");
    }
}

/// A Mirror that joins each copy to its body still refuses when the feature that makes one of the
/// bodies is suppressed: its pieces are named in the order they come out, so a piece of the other
/// body would take the name stored for one of the body left out, and a feature that picked that
/// piece would land on another body. Each body here is mirrored across YZ away from itself, so it
/// leaves a second lump. And a Mirror of separate copies that left a body out is built again when
/// that body's suppressed feature is deleted, instead of being served as it was.
#[test]
fn a_joined_mirror_refuses_a_suppressed_source_and_a_deleted_one_is_built_again() {
    fn names(s: &Session) -> Vec<String> {
        let mut names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        names.sort();
        names
    }
    let start = |combine: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [10, 0, 0], "name": "BoxA", "body_name": "A"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 4, "width": 4, "height": 4, "corner": [10, 20, 0], "operation": "new_body", "name": "BoxB", "body_name": "B"}),
        );
        let id = run(&mut s, "solid.mirror", json!({"bodies": ["A", "B"], "plane": "YZ", "combine": combine, "name": "Mirror"}))["feature"]
            .as_u64()
            .unwrap();
        (s, id)
    };

    let (mut s, id) = start(true);
    let before = names(&s);
    assert_eq!(before.len(), 4, "{before:?}");
    run(&mut s, "timeline.suppress", json!({"feature": "BoxA", "suppressed": true}));
    let error = s.model.result(id).unwrap().error.clone().unwrap_or_default();
    assert!(error.contains("unknown body `A`"), "{error}");
    run(&mut s, "timeline.suppress", json!({"feature": "BoxA", "suppressed": false}));
    assert_eq!(names(&s), before);

    let (mut s, id) = start(false);
    run(&mut s, "timeline.suppress", json!({"feature": "BoxA", "suppressed": true}));
    assert!(s.model.result(id).unwrap().warning.is_some());
    run(&mut s, "timeline.delete", json!({"feature": "BoxA"}));
    let result = s.model.result(id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("unknown body `A`")), "{result:?}");
    assert!(result.warning.is_none(), "{:?}", result.warning);
}

/// Face paint follows the copied face identity, including another mirror and a rebuild.
#[test]
fn mirrored_bodies_keep_face_appearances_after_rebuild_and_reopen() {
    fn check(s: &Session, body: &str, point: [f64; 3], color: [u8; 3], opacity: f64) {
        let state = s.model.state();
        let body = state.body(body).unwrap();
        let face = solidcraft_doc::appearance::face_index_at(body, cad_values::Vec3::from(point)).unwrap();
        let colors = s.doc.authored_face_colors(body);
        let look = colors.iter().find(|(index, _)| *index == face).map(|(_, look)| look);
        assert_eq!(look.map(|l| (l.color, l.opacity)), Some((color, opacity)), "{} at {point:?}", body.name);
    }

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"height", "expression":"10 mm"}));
    for (name, x, color, opacity) in [("Red", 0, "#ff0000", 1.0), ("Blue", 20, "#0000ff", 0.6)] {
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":"height","corner":[x,10,0],"body_name":name}));
        run(&mut s, "appearance.assign", json!({"body":name,"faces":[[x+5,15,10]],"color":color,"opacity":opacity}));
    }
    run(&mut s, "appearance.assign", json!({"body":"Red","faces":[[5,10,5]],"color":"#00ff00"}));
    let before = s.doc.appearances.clone();
    let reply = run(&mut s, "solid.mirror", json!({"bodies":["Blue","Red"],"plane":"XZ"}));
    let blue = reply["created_bodies"][0].as_str().unwrap().to_string();
    let red = reply["created_bodies"][1].as_str().unwrap().to_string();
    check(&s, &blue, [25., -15., 10.], [0, 0, 255], 0.6);
    check(&s, &red, [5., -15., 10.], [255, 0, 0], 1.0);
    check(&s, &red, [5., -10., 5.], [0, 255, 0], 1.0);
    assert_eq!(s.doc.appearances.faces.len(), 6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.appearances, before);
    run(&mut s, "edit.redo", json!({}));
    check(&s, &red, [5., -15., 10.], [255, 0, 0], 1.0);
    let nested = run(&mut s, "solid.mirror", json!({"bodies":[red],"plane":"YZ"}));
    let nested = nested["created_bodies"][0].as_str().unwrap().to_string();
    check(&s, &nested, [-5., -15., 10.], [255, 0, 0], 1.0);
    check(&s, &nested, [-5., -10., 5.], [0, 255, 0], 1.0);
    run(&mut s, "parameters.change", json!({"name":"height","expression":"20 mm"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &reopened] {
        check(session, "Red", [5., 15., 20.], [255, 0, 0], 1.0);
        check(session, "Blue", [25., 15., 20.], [0, 0, 255], 0.6);
        check(session, &red, [5., -15., 20.], [255, 0, 0], 1.0);
        check(session, &blue, [25., -15., 20.], [0, 0, 255], 0.6);
        check(session, &nested, [-5., -15., 20.], [255, 0, 0], 1.0);
        check(session, &nested, [-5., -10., 5.], [0, 255, 0], 1.0);
    }
}

/// An opposite-hand part is the exact mirror image: it keeps the body's material and appearance
/// and the colours given to faces, as a mirrored body does.
#[test]
fn an_opposite_hand_component_keeps_face_appearances() {
    fn look(s: &Session, body: &str, point: [f64; 3]) -> Option<([u8; 3], f64)> {
        let state = s.model.state();
        let body = state.body(body).unwrap();
        let face = solidcraft_doc::appearance::face_index_at(body, cad_values::Vec3::from(point)).unwrap();
        s.doc.authored_face_colors(body).into_iter().find(|(index, _)| *index == face).map(|(_, l)| (l.color, l.opacity))
    }

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"height", "expression":"10 mm"}));
    run(&mut s, "component.create", json!({"name":"Arm"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":"height","corner":[10,0,0],"body_name":"ArmBody"}));
    run(&mut s, "material.assign", json!({"bodies":["ArmBody"],"material":"Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies":["ArmBody"],"color":"#2050cc","opacity":0.5}));
    run(&mut s, "appearance.assign", json!({"body":"ArmBody","faces":[[15,5,10]],"color":"#ff0000","opacity":0.6}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let before = s.doc.appearances.clone();
    run(&mut s, "component.mirror", json!({"components":["Arm"],"plane":"YZ","as":"opposite_hand"}));
    let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "ArmBody").unwrap();
    let top = |s: &Session| {
        let state = s.model.state();
        let bounds = state.body(&copy).unwrap().mesh().bounds();
        [bounds.center().x, bounds.center().y, bounds.max.z]
    };
    assert_eq!(look(&s, &copy, top(&s)), Some(([255, 0, 0], 0.6)));
    assert_eq!(s.doc.appearances.bodies.get(&copy), s.doc.appearances.bodies.get("ArmBody"));
    assert!(s.doc.appearances.bodies.contains_key(&copy));
    assert_eq!(s.doc.body_material(&copy), "Steel");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.appearances, before);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "parameters.change", json!({"name":"height","expression":"20 mm"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &reopened] {
        assert_eq!(look(session, "ArmBody", [15., 5., 20.]), Some(([255, 0, 0], 0.6)));
        assert_eq!(look(session, &copy, top(session)), Some(([255, 0, 0], 0.6)));
    }
    // A later colour of the source still reaches the copy.
    run(&mut s, "appearance.assign", json!({"bodies":["ArmBody"],"color":"#00ff00"}));
    assert_eq!(s.doc.appearances.bodies.get(&copy), s.doc.appearances.bodies.get("ArmBody"));
}

#[test]
fn a_mirrored_curved_face_keeps_its_appearance() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":3,"height":10,"base":[0,10,0],"body_name":"Post"}));
    run(&mut s, "appearance.assign", json!({"body":"Post","faces":[[3,10,5]],"color":"#a030d0","opacity":0.7}));
    let reply = run(&mut s, "solid.mirror", json!({"bodies":["Post"],"plane":"XZ"}));
    let copy = reply["created_bodies"][0].as_str().unwrap();
    let state = s.model.state();
    let body = state.body(copy).unwrap();
    let face = solidcraft_doc::appearance::face_index_at(body, cad_values::Vec3::new(3., -10., 5.)).unwrap();
    let colors = s.doc.authored_face_colors(body);
    assert_eq!(colors.len(), 1);
    assert_eq!(colors[0].0, face);
    assert_eq!((colors[0].1.color, colors[0].1.opacity), ([160, 48, 208], 0.7));
}

#[test]
fn a_mirror_over_the_face_appearance_limit_leaves_the_design_unchanged() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,10,0],"body_name":"Block"}));
    run(&mut s, "appearance.assign", json!({"body":"Block","faces":[[5,15,10]],"color":"#ff0000"}));
    let mut unrelated = s.doc.appearances.faces[0].clone();
    unrelated.body = "Unrelated".into();
    s.doc_mut().appearances.faces.resize(100_000, unrelated);
    let before = s.doc.clone();
    let error = s.execute("solid.mirror", &json!({"bodies":["Block"],"plane":"XZ"})).unwrap_err();
    assert!(error.to_string().contains("too many face appearances"), "{error}");
    assert_eq!(s.doc.appearances, before.appearances);
    assert_eq!(s.doc.features.len(), before.features.len());
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// Whether a mirrored copy meets its body, which the Mirror dialog sets Join or New Body from:
/// apart, mirrored about its own face (touching) and through itself (overlapping), on the exact
/// geometry. A Mirror of features has no answer, and asking makes nothing.
#[test]
fn a_mirror_meets_its_body_when_the_copy_touches_or_overlaps_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let meets = |x: f64| s.mirror_meets(&json!({"bodies": ["Block"], "plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}})).unwrap();
    assert_eq!(meets(30.0), Some(false), "apart");
    assert_eq!(meets(10.0), Some(true), "about its own face");
    assert_eq!(meets(7.0), Some(true), "through itself");
    assert_eq!(meets(-30.0), Some(false), "apart, on the other side");
    // A slanted plane, square to (1, 1, 0): the box reaches x + y = 20 at its far edge.
    let slanted = |x: f64| s.mirror_meets(&json!({"bodies": ["Block"], "plane": {"origin": [x, 0, 0], "normal": [1, 1, 0]}})).unwrap();
    assert_eq!(slanted(20.0), Some(true), "slanted, through its far edge");
    assert_eq!(slanted(25.0), Some(false), "slanted, apart");
    assert_eq!(s.mirror_meets(&json!({"features": ["Box1"], "plane": "YZ"})).unwrap(), None, "a Mirror of features");
    assert_eq!(s.model.state().bodies.len(), 1, "nothing is made");
}

/// #31221: the Mirror dialog's Join or New Body guess reads the plane as the Mirror builds it. In
/// an inch design with `w` at 0.2 in, a plane at z `1 - w` is at 20.32 mm, through a block 25 mm
/// tall: the copy meets it. Read in millimetres it was at -4.08 mm, below the block, apart.
#[test]
fn a_mirror_meets_its_body_about_a_plane_beside_a_parameter_in_the_designs_unit() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    run(&mut s, "solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "25 mm", "body_name": "Block"}));
    let plane = json!({"origin": [0, 0, "1 - w"], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    assert_eq!(s.mirror_meets(&json!({"bodies": ["Block"], "plane": plane})).unwrap(), Some(true));
}

/// The read-only Mirror operation choice must understand the same exact face
/// picks as the command itself, without committing an attachment or adding a copy.
#[test]
fn a_mirror_face_pick_decides_contact_without_editing_the_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0,0,0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30,0,0], "body_name": "Other"}));
    let before = s.doc.to_json();
    for fixed in [false, true] {
        let on_face = json!({"bodies":["Block"],"plane":{"face":[10,5,5],"fixed":fixed}});
        assert_eq!(s.mirror_meets(&on_face).unwrap(), Some(true));
        let apart = json!({"bodies":["Block"],"plane":{"face":[30,5,5],"fixed":fixed}});
        assert_eq!(s.mirror_meets(&apart).unwrap(), Some(false));
    }
    assert!(s.mirror_meets(&json!({"bodies":["Block"],"plane":{"face":[100,100,100]}})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.model.state().bodies.len(), 2);
}

/// #28326: `mirror_meets` compares each placed body at its actual world placement against the
/// mirror plane in world coordinates, even when the active component or a nested child component
/// has been moved.
#[test]
fn mirror_meets_checks_placed_body_against_world_mirror_plane() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [-5, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Leg"}));
    // Move Frame so Leg sits at world x in [95, 105] while its local bounds still straddle x = 0.
    run(&mut s, "occurrence.move", json!({"occurrence": "Frame:1", "translate": [100, 0, 0]}));
    let world_yz = json!({"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    assert_eq!(
        s.mirror_meets(&json!({"bodies": ["Leg"], "plane": world_yz})).unwrap(),
        Some(false),
        "world YZ at x = 0 does not meet Leg at world x in [95, 105]"
    );
    let world_touch = json!({"origin": [95, 0, 0], "normal": [1, 0, 0]});
    assert_eq!(s.mirror_meets(&json!({"bodies": ["Leg"], "plane": world_touch})).unwrap(), Some(true), "world x = 95 touches Leg's left face");
    assert_eq!(
        s.mirror_meets(&json!({"bodies": ["Leg"], "plane": "YZ"})).unwrap(),
        Some(true),
        "Frame's own local YZ (world x = 100) cuts through Leg"
    );

    // Nested moved child inside Frame:1: local x in [-5, 5], moved +50 -> world x in [145, 155].
    run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [95, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Foot"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Sub:1", "translate": [50, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "Frame"}));
    assert_eq!(
        s.mirror_meets(&json!({"bodies": ["Foot"], "plane": world_yz})).unwrap(),
        Some(false),
        "nested moved child at world x in [145, 155] is apart from world YZ"
    );
    assert_eq!(
        s.mirror_meets(&json!({"bodies": ["Foot"], "plane": {"origin": [145, 0, 0], "normal": [1, 0, 0]}})).unwrap(),
        Some(true),
        "nested moved child meets world x = 145"
    );
}

/// A 100 x 50 x 5 plate with a hole at the start of a straight path (10,10) → (90,10).
fn plate_with_hole() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 5, "corner": [0, 0, 0]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [90, 10]], "ids": ["l1"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 2, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Path", "through_all": true, "operation": "cut", "name": "Hole1"}));
    s
}

const PLATE: f64 = 100.0 * 50.0 * 5.0;
const HOLE: f64 = PI * 4.0 * 5.0;

fn feature_pattern_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":120,"width":120,"height":5,"corner":[0,0,0],"name":"Plate"}));
    run(&mut s, "solid.hole", json!({"position":[60,60,5],"diameter":2,"name":"Hole"}));
    s
}

#[test]
fn a_hole_pattern_keeps_each_copied_wall_with_its_sketch_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 60, "height": 8, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 8, "name": "HolePoints"}));
    for x in [20, 50] {
        run(&mut s, "sketch.point", json!({"point": [x, 15]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "HolePoints", "points": ["p1", "p2"], "diameter": 4, "name": "Holes"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Holes"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20}));
    let copy_wall = |s: &mut Session, x: f64| {
        let result = run(s, "model.faces", json!({"body": "Plate"}));
        let face = result["faces"].as_array().unwrap().iter().find(|face| {
            let axis = &face["cylinder"]["origin"];
            axis[0].as_f64().is_some_and(|at| (at - x).abs() < 1e-6) && axis[1].as_f64().is_some_and(|at| (at - 35.0).abs() < 1e-6)
        });
        face.and_then(|face| face["name"].as_str()).map(str::to_string)
    };
    let left = copy_wall(&mut s, 20.0).unwrap();
    let right = copy_wall(&mut s, 50.0).unwrap();
    assert!(left.contains(":point:p1:") && right.contains(":point:p2:"), "{left}, {right}");
    run(&mut s, "sketch.edit", json!({"sketch": "HolePoints"}));
    run(&mut s, "sketch.delete", json!({"entities": ["p1"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(copy_wall(&mut s, 20.0), None);
    assert_eq!(copy_wall(&mut s, 50.0), Some(right));
}

#[test]
fn a_root_pattern_recuts_the_source_component_after_its_plate_grows() {
    for consume_root_body in [false, true] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "L", "expression": "40 mm"}));
        run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "solid.box", json!({"length": "L", "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 20, "corner": [4, 2, -5], "operation": "cut", "name": "First"}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 20, "corner": [12, 12, -5], "operation": "cut", "name": "Pocket"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let features = if consume_root_body {
            // The first copy removes the root's only body. The next copy then acts on the plate.
            run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [56, 4, 1], "body_name": "Small"}));
            vec!["First", "Pocket"]
        } else {
            vec!["Pocket"]
        };
        let pattern = run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}));
        // The first copy takes `Small` away, before the plate grows and after: the pattern says so.
        let removed = if consume_root_body { Some("the copies remove all of `Small`") } else { None };
        let missed = format!("1 of {} cut copies remove no material", features.len());
        assert_eq!(pattern["warning"], removed.map_or(missed.clone(), |r| format!("{missed}; {r}")));

        run(&mut s, "parameters.change", json!({"name": "L", "expression": "70 mm"}));
        let expected = 70.0 * 20.0 * 10.0 - 6.0 * 6.0 * 10.0 - 2.0 * 4.0 * 4.0 * 10.0;
        let measured = volume(&mut s);
        assert!((measured - expected).abs() < 1e-6, "{features:?}: resized plate measures {measured}, expected {expected}");
        let result = s.model.result(pattern["feature"].as_u64().unwrap()).unwrap();
        assert!(result.error.is_none() && result.warning.as_deref() == removed, "{result:?}");
    }
}

/// A Circular Pattern of a feature in a component, made with the top level active about the Z
/// axis, keeps its four copies when the component is moved afterwards, as one made with the
/// component active does. Plate 120 x 120 x 10 centred on Z, a 20 x 10 x 4 pocket at x = 40.
#[test]
fn a_circular_feature_pattern_made_at_the_top_level_keeps_its_copies_when_the_component_moves() {
    for (active_part, copies) in [(true, 4.0), (false, 4.0)] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0], "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 4, "corner": [30, -5, 6], "operation": "cut", "name": "Pocket"}));
        if !active_part {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        run(&mut s, "solid.pattern.circular", json!({"features": ["Pocket"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4}));
        let plate = 120.0 * 120.0 * 10.0;
        let want = plate - copies * 20.0 * 10.0 * 4.0;
        let before = volume(&mut s);
        assert!((before - want).abs() < 1e-6, "active_part {active_part}: before the move {before}, expected {want}");
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
        let after = volume(&mut s);
        assert!((after - want).abs() < 1e-6, "active_part {active_part}: after the move {after}, expected {want}");
    }
}

const PART_PLATE: f64 = 120.0 * 120.0 * 10.0;
const PART_POCKET: f64 = 20.0 * 10.0 * 4.0;

/// Component `name`, left active: a 120 x 120 x 10 plate centred on Z (`Plate`) with a 20 x 10 x 4
/// pocket (`Pocket`) cut at x = 30..50, its top face open.
fn part_with_pocket(s: &mut Session, name: &str) -> u64 {
    let part = run(s, "component.create", json!({"name": name, "grounded": false}))["component"].as_u64().unwrap_or_default();
    run(s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0], "body_name": "Plate"}));
    run(s, "solid.box", json!({"length": 20, "width": 10, "height": 4, "corner": [30, -5, 6], "operation": "cut", "name": "Pocket"}));
    part
}

fn at_top(s: &mut Session) {
    run(s, "component.activate", json!({"component": "root"}));
}

/// A Circular Pattern of `Pocket` made with the top level active, about the world axis `origin`, `dir`.
fn circular_pocket(s: &mut Session, origin: Value, dir: Value, count: u32) -> Value {
    run(s, "solid.pattern.circular", json!({"features": ["Pocket"], "axis": {"origin": origin, "dir": dir}, "count": count}))
}

fn owner_of(s: &Session, reply: &Value) -> u64 {
    s.doc.feature(reply["feature"].as_u64().unwrap_or_default()).map_or(u64::MAX, |f| f.component)
}

/// Where `component` stands as the world shows it.
fn standing(s: &Session, component: u64) -> solidcraft_doc::Mat {
    s.placed_document().component_transform(component)
}

/// The axis through `component`'s own origin, along its Z, in the world: what the dialog sends.
fn world_axis(s: &Session, component: u64) -> (Value, Value) {
    use cad_values::Vec3;
    let m = standing(s, component);
    let o = solidcraft_doc::apply_point(&m, Vec3::new(0.0, 0.0, 0.0));
    let d = solidcraft_doc::apply_vector(&m, Vec3::new(0.0, 0.0, 1.0));
    (json!([o.x, o.y, o.z]), json!([d.x, d.y, d.z]))
}

/// Is there a pocket at (`x`, `y`) of a body of `component`, `x` and `y` in its own frame, as it
/// stands under `m`: material below the floor of the pocket, none above it.
fn pocket_at(s: &Session, component: u64, m: &solidcraft_doc::Mat, x: f64, y: f64) -> bool {
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let st = s.world_state().unwrap_or_else(|e| panic!("{e}"));
    let at = |z: f64| solidcraft_doc::apply_point(m, cad_values::Vec3::new(x, y, z));
    st.bodies
        .iter()
        .filter(|b| b.component == component && !b.envelope)
        .any(|b| b.body.classify_point(at(2.0)).is_ok_and(|c| c == Inside) && b.body.classify_point(at(8.0)).is_ok_and(|c| c == Outside))
}

/// `count` pockets in `component`, one at each place of a ring of `radius` about (`cx`, `cy`) in its
/// own frame starting at `start` degrees, under the placement `m`.
fn assert_ring(s: &Session, component: u64, m: &solidcraft_doc::Mat, (cx, cy, radius, start): (f64, f64, f64, f64), count: usize, label: &str) {
    for k in 0..count {
        let a = (start + 360.0 * k as f64 / count as f64).to_radians();
        let (x, y) = (cx + radius * a.det_cos(), cy + radius * a.det_sin());
        assert!(pocket_at(s, component, m, x, y), "{label}: no pocket for copy {k} at ({x:.1}, {y:.1})");
    }
}

/// The volume of one plate with `count` pockets cut, and a pocket at each place of the ring about the
/// origin of the component as it stands.
fn assert_part_ring(s: &mut Session, component: u64, count: usize, label: &str) {
    let want = PART_PLATE - count as f64 * PART_POCKET;
    let got = volume(s);
    assert!((got - want).abs() < 1e-6, "{label}: volume {got}, expected {want}");
    let m = standing(s, component);
    assert_ring(s, component, &m, (0.0, 0.0, 40.0, 0.0), count, label);
}

/// A top-level Circular Pattern of a cut of component Part, about a typed axis, goes into Part: its
/// copies stand where they were made through a turn and then a move of the component.
#[test]
fn a_top_level_circular_pattern_of_a_component_cut_follows_a_turn_then_a_move() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    assert_eq!(owner_of(&s, &made), part, "the pattern is in the component of its cut");
    assert_part_ring(&mut s, part, 4, "made");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [10, 0, 0], "angle": 90, "axis": [0, 0, 1]}));
    assert_part_ring(&mut s, part, 4, "after the turn");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 30, 0]}));
    assert_part_ring(&mut s, part, 4, "after the move");
}

/// The component stood moved and turned before the pattern was made: the world axis through its
/// origin is the axis of its own frame, and the copies keep it through a further move.
#[test]
fn a_top_level_circular_pattern_made_after_the_component_moved_keeps_its_copies() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0], "angle": 30, "axis": [0, 0, 1]}));
    let (origin, dir) = world_axis(&s, part);
    let made = circular_pocket(&mut s, origin, dir, 4);
    assert_eq!(owner_of(&s, &made), part);
    assert_part_ring(&mut s, part, 4, "made");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [-70, 10, 0]}));
    assert_part_ring(&mut s, part, 4, "after a further move");
}

/// A world axis origin the evaluator accepts (under 1e9) can fall outside that range in the
/// component's frame. The pattern is then made as before, at the top level, rather than refused.
#[test]
fn a_top_level_circular_pattern_whose_axis_origin_leaves_range_in_the_component_stays_at_the_top() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, -50]}));
    let made = circular_pocket(&mut s, json!([0, 0, 999_999_999]), json!([0, 0, 1]), 4);
    assert_eq!(owner_of(&s, &made), 0, "the pattern stays at the top level");
    assert_part_ring(&mut s, part, 4, "made");
}

/// Part inside an Assembly that moves.
#[test]
fn a_top_level_circular_pattern_of_a_nested_component_cut_follows_its_parent() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    assert_eq!(owner_of(&s, &made), part);
    assert_part_ring(&mut s, part, 4, "made");
    run(&mut s, "occurrence.move", json!({"occurrence": "Assembly:1", "translate": [40, 0, 0], "angle": 90, "axis": [0, 0, 1]}));
    assert_part_ring(&mut s, part, 4, "after the parent moved");
}

/// Save, reopen, then move again; and the pattern undone and done again, then moved.
#[test]
fn a_top_level_circular_pattern_of_a_component_cut_survives_a_reopen_and_undo() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    let before = s.doc.to_json();
    circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
    assert_part_ring(&mut reopened, part, 4, "reopened");
    run(&mut reopened, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0], "angle": 45, "axis": [0, 0, 1]}));
    assert_part_ring(&mut reopened, part, 4, "reopened, then moved");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    assert_part_ring(&mut s, part, 4, "redone, then moved");
}

/// Deleting the component takes the pattern with it, and the design saved after reopens without it;
/// deleting only the pattern leaves the pocket.
#[test]
fn deleting_a_component_with_a_top_level_circular_pattern_leaves_nothing_behind() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    let pattern = made["feature"].as_u64().unwrap_or_default();
    let mut alone = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}")));
    run(&mut alone, "timeline.delete", json!({"feature": pattern}));
    run(&mut alone, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    let got = volume(&mut alone);
    assert!((got - (PART_PLATE - PART_POCKET)).abs() < 1e-6, "pattern deleted: {got}");
    run(&mut s, "component.delete", json!({"component": part}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}")));
    assert!(reopened.doc.features.iter().all(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { .. })), "{:?}", reopened.doc.features);
    assert!(reopened.doc.components.iter().all(|c| c.id != part));
}

/// A pasted copy of the component carries the pattern, which keeps its copies when the pasted one moves.
#[test]
fn a_pasted_copy_of_a_component_with_a_top_level_circular_pattern_keeps_its_copies_when_moved() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    run(&mut s, "component.paste_new", json!({"component": part, "translate": [300, 0, 0]}));
    let pasted = s.doc.occurrences.iter().map(|o| o.component).find(|c| *c != part && *c != 0).expect("a pasted component");
    let occurrence = s.doc.occurrence_of(pasted).map(|o| o.id).unwrap_or_default();
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 200, 0], "angle": 60, "axis": [0, 0, 1]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, -200, 0]}));
    let got = volume(&mut s);
    let want = 2.0 * (PART_PLATE - 4.0 * PART_POCKET);
    assert!((got - want).abs() < 1e-6, "both parts keep four pockets: {got}, expected {want}");
    for c in [part, pasted] {
        let m = standing(&s, c);
        assert_ring(&s, c, &m, (0.0, 0.0, 40.0, 0.0), 4, &format!("component {c}"));
    }
}

/// A component placed twice shows the pattern in each placement, as it shows its pocket.
#[test]
fn a_top_level_circular_pattern_of_a_component_placed_twice_shows_in_each_placement() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [300, 0, 0]}));
    circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "translate": [0, 100, 0], "angle": 90, "axis": [0, 0, 1]}));
    let got = volume(&mut s);
    let want = 2.0 * (PART_PLATE - 4.0 * PART_POCKET);
    assert!((got - want).abs() < 1e-6, "each placement has four pockets: {got}, expected {want}");
    let placed: Vec<_> = s.placed_document().occurrences.iter().filter(|o| o.component == part).map(|o| o.transform).collect();
    assert_eq!(placed.len(), 2);
    for (i, m) in placed.iter().enumerate() {
        assert_ring(&s, part, m, (0.0, 0.0, 40.0, 0.0), 4, &format!("placement {i}"));
    }
}

/// Redefining the pattern with only its count changed, the dialog sending the axis in the world,
/// after the component was moved and turned.
#[test]
fn redefining_a_top_level_circular_pattern_of_a_component_cut_with_a_world_axis_keeps_it_in_the_component() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    let pattern = made["feature"].as_u64().unwrap_or_default();
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0], "angle": 90, "axis": [0, 0, 1]}));
    let (origin, dir) = world_axis(&s, part);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": pattern, "command": "solid.pattern.circular", "params": {"features": ["Pocket"], "axis": {"origin": origin, "dir": dir}, "count": 6}}),
    );
    assert_eq!(s.doc.feature(pattern).map(|f| f.component), Some(part));
    assert_part_ring(&mut s, part, 6, "redefined");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [-30, 10, 0]}));
    assert_part_ring(&mut s, part, 6, "redefined, then moved");
}

/// `timeline.edit` of the axis sets what the pattern stores, in its component's frame.
#[test]
fn editing_the_axis_of_a_top_level_circular_pattern_of_a_component_cut_moves_the_ring() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    let pattern = made["feature"].as_u64().unwrap_or_default();
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0], "angle": 90, "axis": [0, 0, 1]}));
    run(&mut s, "timeline.edit", json!({"feature": pattern, "set": {"pattern.origin": [10, 0, 0]}}));
    let m = standing(&s, part);
    let want = PART_PLATE - 4.0 * PART_POCKET;
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-6, "edited: {got}, expected {want}");
    assert_ring(&s, part, &m, (10.0, 0.0, 30.0, 0.0), 4, "edited");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [10, 10, 0]}));
    let m = standing(&s, part);
    assert_ring(&s, part, &m, (10.0, 0.0, 30.0, 0.0), 4, "edited, then moved");
    // The move was the last step, then the edit.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_part_ring(&mut s, part, 4, "move and edit undone");
}

/// An axis origin written with a parameter keeps following it in the component's frame, whether the
/// component stood still or had moved when the pattern was made.
#[test]
fn a_top_level_circular_pattern_with_a_parameter_in_its_axis_origin_follows_it_in_the_component() {
    for moved_first in [false, true] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "cx", "expression": "0 mm"}));
        let part = part_with_pocket(&mut s, "Part");
        at_top(&mut s);
        // Part's origin is at x = 0, or at x = 50 once moved: the axis passes through it, plus cx.
        let origin = if moved_first {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
            json!(["cx + 50 mm", "0 mm", "0 mm"])
        } else {
            json!(["cx", 0, 0])
        };
        let made = circular_pocket(&mut s, origin, json!([0, 0, 1]), 4);
        assert_eq!(owner_of(&s, &made), part, "moved_first {moved_first}");
        assert_part_ring(&mut s, part, 4, "made");
        run(&mut s, "parameters.change", json!({"name": "cx", "expression": "10 mm"}));
        let m = standing(&s, part);
        let want = PART_PLATE - 4.0 * PART_POCKET;
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-6, "moved_first {moved_first}: cx = 10: {got}");
        assert_ring(&s, part, &m, (10.0, 0.0, 30.0, 0.0), 4, &format!("moved_first {moved_first}, cx = 10"));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 25, 0]}));
        let m = standing(&s, part);
        assert_ring(&s, part, &m, (10.0, 0.0, 30.0, 0.0), 4, &format!("moved_first {moved_first}, then moved"));
    }
}

/// The reply and the timeline name the pattern as they do when the component is active.
#[test]
fn a_top_level_circular_pattern_of_a_component_cut_is_named_as_one_made_in_the_component() {
    let made = |top: bool, name: Option<&str>| {
        let mut s = Session::default();
        part_with_pocket(&mut s, "Part");
        if top {
            at_top(&mut s);
        }
        let mut p = json!({"features": ["Pocket"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4});
        if let (Some(name), Some(o)) = (name, p.as_object_mut()) {
            o.insert("name".into(), json!(name));
        }
        let reply = run(&mut s, "solid.pattern.circular", p);
        let listed = s.doc.feature(reply["feature"].as_u64().unwrap_or_default()).map(|f| f.name.clone());
        (reply, listed)
    };
    for name in [None, Some("Spin")] {
        let (inside, inside_listed) = made(false, name);
        let (top, top_listed) = made(true, name);
        assert_eq!(top["name"], inside["name"], "{name:?}");
        assert_eq!(top_listed, inside_listed);
        assert_eq!(top_listed.as_deref(), top["name"].as_str());
        let keys = |v: &Value| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
        assert_eq!(keys(&top), keys(&inside), "{name:?}");
        assert_eq!(top["created_bodies"], inside["created_bodies"]);
    }
    assert_eq!(made(true, Some("Spin")).0["name"], "Spin");
}

/// Cuts that take every body (`*`) reach another component's body: the pattern stays at the top
/// level, as before, and its copies cut the neighbour about the world axis.
#[test]
fn a_top_level_circular_pattern_of_a_cut_through_every_body_stays_at_the_top_level() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Neighbour", "grounded": false}));
    let neighbour = s.active_component;
    run(&mut s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0], "body_name": "Slab"}));
    at_top(&mut s);
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 20, "width": 10, "height": 4, "corner": [30, -5, 6], "operation": "cut", "name": "Pocket", "targets": ["*"]}),
    );
    at_top(&mut s);
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    assert_eq!(owner_of(&s, &made), 0, "stays at the top level");
    let got = volume(&mut s);
    let want = PART_PLATE - 4.0 * PART_POCKET;
    assert!((got - want).abs() < 1e-6, "the neighbour has four pockets: {got}, expected {want}");
    let m = standing(&s, neighbour);
    assert_ring(&s, neighbour, &m, (0.0, 0.0, 40.0, 0.0), 4, "neighbour");
}

fn component_volume(s: &mut Session, component: u64) -> f64 {
    run(s, "component.properties", json!({"component": component}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

/// Part A (plate 120 x 120 x 10 centred, an unnamed cut `Pocket` at (40, 0)) and Part B, a slab
/// that overlaps A in plan under the copy at (-40, 0), patterned from the top level about A's
/// axis. `cut` makes the source: a hole, or an extruded cut from the pocket floor up. With
/// `reference` the axis is a construction axis, which keeps the pattern at the top level as before
/// the fix. Returns the session, A, B, the pattern's component, the volume the cut takes from A and
/// B's volume before the pattern.
fn two_overlapping_parts_patterned(cut: &str, reference: bool) -> (Session, u64, u64, u64, f64, f64) {
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap_or_default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0], "body_name": "Plate"}));
    if cut == "hole" {
        run(&mut s, "solid.hole", json!({"position": [40, 0, 10], "direction": [0, 0, -1], "diameter": 8, "depth": 6, "name": "Pocket"}));
    } else {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 4, "name": "Floor"}));
        run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 4, "id": "c1"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Floor", "distance": 6, "operation": "cut", "name": "Pocket"}));
    }
    let taken = PART_PLATE - component_volume(&mut s, a);
    assert!(taken > 1.0, "the cut takes material: {taken}");
    at_top(&mut s);
    let b = run(&mut s, "component.create", json!({"name": "Slab", "grounded": false}))["component"].as_u64().unwrap_or_default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 60, "height": 10, "corner": [-100, -30, 0], "body_name": "SlabBody"}));
    at_top(&mut s);
    let slab = component_volume(&mut s, b);
    let made = if reference {
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "Axis1"}));
        run(&mut s, "solid.pattern.circular", json!({"features": ["Pocket"], "axis": "Axis1", "count": 4}))
    } else {
        circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4)
    };
    let owner = owner_of(&s, &made);
    (s, a, b, owner, taken, slab)
}

/// The pattern goes into A, A keeps its four cuts through a turn and a move, and B is never cut.
/// Right after creation the volumes are those of the same design with the pattern kept at the top
/// level, as before the fix.
fn unnamed_cut_beside_an_overlapping_part(cut: &str) {
    let (mut before, a, b, owner, ..) = two_overlapping_parts_patterned(cut, true);
    assert_eq!(owner, 0, "the reference pattern stays at the top level");
    let (top_a, top_b) = (component_volume(&mut before, a), component_volume(&mut before, b));
    let (mut s, a, b, owner, taken, slab) = two_overlapping_parts_patterned(cut, false);
    let (va, vb) = (component_volume(&mut s, a), component_volume(&mut s, b));
    eprintln!("{cut}: pattern in component {owner} (Part is {a}); Part {va}, Slab {vb}; at the top level Part {top_a}, Slab {top_b}");
    assert_eq!(owner, a, "the pattern goes into the part holding the cut");
    assert!((va - top_a).abs() < 1e-6 && (vb - top_b).abs() < 1e-6, "{cut}: same as at the top level");
    assert!((va - (PART_PLATE - 4.0 * taken)).abs() < 1e-6, "{cut}: Part {va}");
    assert!((vb - slab).abs() < 1e-6, "{cut}: Slab {vb}, was {slab}");
    let m = standing(&s, a);
    assert_ring(&s, a, &m, (0.0, 0.0, 40.0, 0.0), 4, &format!("{cut}, made"));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [30, 90, 0], "angle": 90, "axis": [0, 0, 1]}));
    let (va, vb) = (component_volume(&mut s, a), component_volume(&mut s, b));
    assert!((va - (PART_PLATE - 4.0 * taken)).abs() < 1e-6, "{cut}: Part after the move {va}");
    assert!((vb - slab).abs() < 1e-6, "{cut}: Slab after the move {vb}, was {slab}");
    let m = standing(&s, a);
    assert_ring(&s, a, &m, (0.0, 0.0, 40.0, 0.0), 4, &format!("{cut}, turned and moved"));
}

/// An unnamed hole patterned from the top level, one copy over another part, goes into its part.
#[test]
fn a_top_level_circular_pattern_of_an_unnamed_hole_over_another_part_goes_into_its_part() {
    unnamed_cut_beside_an_overlapping_part("hole");
}

/// The same for an unnamed extruded cut.
#[test]
fn a_top_level_circular_pattern_of_an_unnamed_extruded_cut_over_another_part_goes_into_its_part() {
    unnamed_cut_beside_an_overlapping_part("extrude");
}

/// Cuts of two components stay at the top level, as before: the copies of each cut its own component.
#[test]
fn a_top_level_circular_pattern_of_cuts_in_two_components_stays_at_the_top_level() {
    let mut s = Session::default();
    let a = part_with_pocket(&mut s, "PartA");
    run(&mut s, "timeline.rename", json!({"feature": "Pocket", "name": "PocketA"}));
    at_top(&mut s);
    let b = part_with_pocket(&mut s, "PartB");
    run(&mut s, "timeline.rename", json!({"feature": "Pocket", "name": "PocketB"}));
    at_top(&mut s);
    let made = run(
        &mut s,
        "solid.pattern.circular",
        json!({"features": ["PocketA", "PocketB"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4}),
    );
    assert_eq!(owner_of(&s, &made), 0, "stays at the top level");
    let got = volume(&mut s);
    let want = 2.0 * (PART_PLATE - 4.0 * PART_POCKET);
    assert!((got - want).abs() < 1e-6, "{got}, expected {want}");
    for c in [a, b] {
        let m = standing(&s, c);
        assert_ring(&s, c, &m, (0.0, 0.0, 40.0, 0.0), 4, &format!("component {c}"));
    }
}

/// A top level that has a body of its own takes the copies of an unnamed cut, as it did: the
/// pattern stays there, and the component's plate keeps its one pocket.
#[test]
fn a_top_level_circular_pattern_beside_a_body_of_the_top_level_stays_at_the_top_level() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [300, 300, 0], "body_name": "Marker"}));
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    assert_eq!(owner_of(&s, &made), 0, "stays at the top level");
    let m = standing(&s, part);
    assert!(pocket_at(&s, part, &m, 40.0, 0.0));
}

/// Component Part with a 120 x 120 x 10 plate and a hole made with `params` (named `Pocket`, so
/// the helpers copy it), at (40, 0) on the top face, 6 mm deep. The volume one hole takes.
fn part_with_hole(s: &mut Session, params: Value) -> (u64, f64) {
    let part = run(s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap_or_default();
    run(s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0], "body_name": "Plate"}));
    run(s, "solid.hole", params);
    let taken = PART_PLATE - volume(s);
    assert!(taken > 1.0, "the hole cuts the plate: {taken}");
    (part, taken)
}

fn assert_hole_ring(s: &mut Session, component: u64, taken: f64, label: &str) {
    let want = PART_PLATE - 4.0 * taken;
    let got = volume(s);
    assert!((got - want).abs() < 1e-6, "{label}: volume {got}, expected {want}");
    let m = standing(s, component);
    assert_ring(s, component, &m, (0.0, 0.0, 40.0, 0.0), 4, label);
}

/// Simple, counterbore and tapped holes patterned at the top level follow the component through a
/// move and a turn.
#[test]
fn a_top_level_circular_pattern_of_a_hole_follows_a_move_and_a_turn() {
    let base = json!({"position": [40, 0, 10], "direction": [0, 0, -1], "depth": 6, "name": "Pocket"});
    let kinds = [
        ("simple", json!({"diameter": 8})),
        ("counterbore", json!({"type": "counterbore", "diameter": 6, "cb_diameter": 12, "cb_depth": 2})),
        ("tapped", json!({"thread": "M8", "thread_depth": 4})),
    ];
    for (label, extra) in kinds {
        let mut params = base.clone();
        if let (Some(o), Some(e)) = (params.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        let mut s = Session::default();
        let (part, taken) = part_with_hole(&mut s, params);
        at_top(&mut s);
        let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
        assert_eq!(owner_of(&s, &made), part, "{label}: the pattern is in the component");
        assert_hole_ring(&mut s, part, taken, &format!("{label}, made"));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0], "angle": 90, "axis": [0, 0, 1]}));
        assert_hole_ring(&mut s, part, taken, &format!("{label}, turned and moved"));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [-20, 10, 0]}));
        assert_hole_ring(&mut s, part, taken, &format!("{label}, moved again"));
    }
}

/// A hole at the points of a sketch, in a component already moved and turned, patterned about its
/// own centre.
#[test]
fn a_top_level_circular_pattern_of_a_sketch_point_hole_in_a_moved_component_keeps_its_copies() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap_or_default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "corner": [-60, -60, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Points"}));
    run(&mut s, "sketch.point", json!({"point": [40, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Points", "points": ["p1"], "diameter": 8, "depth": 6, "name": "Pocket"}));
    let taken = PART_PLATE - volume(&mut s);
    at_top(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0], "angle": 60, "axis": [0, 0, 1]}));
    let (origin, dir) = world_axis(&s, part);
    let made = circular_pocket(&mut s, origin, dir, 4);
    assert_eq!(owner_of(&s, &made), part);
    assert_hole_ring(&mut s, part, taken, "made");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [-30, 5, 0]}));
    assert_hole_ring(&mut s, part, taken, "moved again");
}

/// A hole beside a body of the top level, which takes the copies as before: the pattern stays.
#[test]
fn a_top_level_circular_pattern_of_a_hole_beside_a_body_of_the_top_level_stays_at_the_top_level() {
    let mut s = Session::default();
    part_with_hole(&mut s, json!({"position": [40, 0, 10], "direction": [0, 0, -1], "diameter": 8, "depth": 6, "name": "Pocket"}));
    at_top(&mut s);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [300, 300, 0], "body_name": "Marker"}));
    let made = circular_pocket(&mut s, json!([0, 0, 0]), json!([0, 0, 1]), 4);
    assert_eq!(owner_of(&s, &made), 0, "stays at the top level");
}

/// A component moved with `capture: false` is patterned about its new centre: the copies stay with
/// it, also once the move is captured, and when a later uncaptured move is reverted.
#[test]
fn a_top_level_circular_pattern_in_a_component_moved_without_capture_keeps_its_copies() {
    let mut s = Session::default();
    let part = part_with_pocket(&mut s, "Part");
    at_top(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0], "angle": 30, "axis": [0, 0, 1], "capture": false}));
    let (origin, dir) = world_axis(&s, part);
    let made = circular_pocket(&mut s, origin, dir, 4);
    assert_eq!(owner_of(&s, &made), part);
    assert_part_ring(&mut s, part, 4, "made, uncaptured");
    run(&mut s, "component.capture_position", json!({}));
    assert_part_ring(&mut s, part, 4, "captured");
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [10, 10, 0], "capture": false}));
    assert_part_ring(&mut s, part, 4, "moved again, uncaptured");
    run(&mut s, "component.revert_position", json!({}));
    assert_part_ring(&mut s, part, 4, "reverted");
}

#[test]
fn rectangular_hole_pattern_warns_for_copies_that_miss_and_clears_after_edit() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"corner":[0,0,0],"body_name":"Plate"}));
    run(&mut s, "solid.hole", json!({"position":[10,15,10],"diameter":5,"depth":10,"name":"Hole1"}));
    let before = volume(&mut s);
    let reply = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features":["Hole1"],"dir1":[1,0,0],"count1":2,"spacing1":45,
            "dir2":[0,0,1],"count2":2,"spacing2":5,"name":"Pattern"}),
    );
    let id = reply["feature"].as_u64().unwrap();
    let check = |session: &Session| {
        let result = session.model.result(id).unwrap();
        assert!(result.error.is_none(), "{result:?}");
        assert_eq!(result.warning.as_deref(), Some("3 of 3 cut copies remove no material"));
    };
    check(&s);
    assert_eq!(reply["warning"], "3 of 3 cut copies remove no material");
    // The remaining copy lands in the existing through hole, so the plate stays intact.
    assert!(rel(volume(&mut s), before) < 1e-8);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Pattern","command":"solid.pattern.rectangular","params":{
            "features":["Hole1"],"dir1":[1,0,0],"count1":2,"spacing1":45,
            "dir2":[0,1,0],"count2":2,"spacing2":8}}),
    );
    assert_eq!(s.model.result(id).unwrap().warning.as_deref(), Some("2 of 3 cut copies remove no material"));
    assert!(rel(volume(&mut s), 12000.0 - 2.0 * PI * 2.5_f64.det_powi(2) * 10.0) < 1e-3);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Pattern","command":"solid.pattern.rectangular","params":{
            "features":["Hole1"],"dir1":[1,0,0],"count1":2,"spacing1":15,
            "dir2":[0,1,0],"count2":2,"spacing2":8}}),
    );
    assert!(s.model.result(id).unwrap().warning.is_none());
    assert!(rel(volume(&mut s), 12000.0 - 4.0 * PI * 2.5_f64.det_powi(2) * 10.0) < 1e-3);
}

#[test]
fn rectangular_cut_pattern_counts_only_target_contacts_and_keeps_landing_copies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"corner":[0,0,0],"body_name":"Plate"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"corner":[45,0,0],"operation":"new","body_name":"Neighbor"}));
    run(&mut s, "solid.cylinder", json!({"radius":2,"height":20,"base":[10,15,-5],"operation":"cut","targets":["Plate"],"name":"Cut"}));
    let reply = run(&mut s, "solid.pattern.rectangular", json!({"features":["Cut"],"dir1":[1,0,0],"count1":4,"spacing1":20}));
    assert_eq!(reply["warning"], "2 of 3 cut copies remove no material");
    let state = s.world_state().unwrap();
    let plate = &state.body("Plate").unwrap().body;
    assert_eq!(plate.classify_point(cad_values::Vec3::new(30., 15., 5.)).unwrap(), solidcraft_kernel::PointClass::Outside);
    assert_eq!(
        state.body("Neighbor").unwrap().body.classify_point(cad_values::Vec3::new(50., 15., 5.)).unwrap(),
        solidcraft_kernel::PointClass::Inside
    );
    assert!(rel(volume(&mut s), 24000.0 - 2.0 * PI * 4.0 * 10.0) < 1e-3);
}

#[test]
fn feature_rectangular_center_flip_and_oblique_direction_keep_source_and_recompute() {
    use cad_values::Vec3;
    for flipped in [false, true] {
        let mut s = feature_pattern_plate();
        let before = s.doc.to_json();
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({
                "features":["Hole"],"dir1":[1,0,0],"count1":4,"spacing1":15,
                "dir2":[0.6,0.8,0],"count2":2,"spacing2":20,
                "alignment":"center","alignment2":"center","reversed":flipped,"reversed2":flipped,"name":"Pattern"
            }),
        );
        let sign = if flipped { -1.0 } else { 1.0 };
        let st = s.world_state().unwrap();
        let body = &st.bodies[0].body;
        // Analytic slots: the source, +1, -1, +2. The second direction is independent.
        for i in [0.0, 1.0, -1.0, 2.0] {
            for j in [0.0, 1.0] {
                let p = Vec3::new(60.0 + sign * (15.0 * i + 12.0 * j), 60.0 + sign * 16.0 * j, 2.5);
                assert_eq!(body.classify_point(p).unwrap(), solidcraft_kernel::PointClass::Outside, "hole at {p:?}");
                assert_eq!(body.classify_point(p + Vec3::new(0.0, 2.0, 0.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
            }
        }
        assert!(rel(volume(&mut s), 120.0 * 120.0 * 5.0 - 8.0 * PI * 5.0) < 1e-5);
        let saved = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), saved);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!(rel(volume(&mut reopened), volume(&mut s)) < 1e-8);
        // The copies replay the edited feature rather than freezing its original tool.
        run(&mut reopened, "timeline.redefine", json!({"feature":"Hole","command":"solid.hole","params":{"position":[60,60,5],"diameter":3}}));
        assert!(rel(volume(&mut reopened), 120.0 * 120.0 * 5.0 - 8.0 * PI * 2.25 * 5.0) < 1e-5);
    }
}

#[test]
fn feature_circular_center_flip_uses_partial_arc_endpoints_and_full_circle_spacing() {
    use cad_values::Vec3;
    for total in [90.0_f64, 360.0] {
        for flipped in [false, true] {
            let mut s = feature_pattern_plate();
            run(
                &mut s,
                "solid.pattern.circular",
                json!({
                    "features":["Hole"],"axis":{"origin":[40,60,0],"dir":[0,0,1]},
                    "count":6,"angle":total,"alignment":"center","reversed":flipped
                }),
            );
            let step = total / if total == 360.0 { 6.0 } else { 5.0 };
            let st = s.world_state().unwrap();
            for slot in [0.0, 1.0, -1.0, 2.0, -2.0, 3.0] {
                let a = (step * slot * if flipped { -1.0 } else { 1.0 }).to_radians();
                let p = Vec3::new(40.0 + 20.0 * a.det_cos(), 60.0 + 20.0 * a.det_sin(), 2.5);
                assert_eq!(st.bodies[0].body.classify_point(p).unwrap(), solidcraft_kernel::PointClass::Outside, "hole at {p:?}");
                assert_eq!(
                    st.bodies[0].body.classify_point(p + Vec3::new(2.0 * a.det_cos(), 2.0 * a.det_sin(), 0.0)).unwrap(),
                    solidcraft_kernel::PointClass::Inside
                );
            }
            assert!(rel(volume(&mut s), 120.0 * 120.0 * 5.0 - 6.0 * PI * 5.0) < 1e-5);
            let saved = s.doc.to_json();
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
            assert!(rel(volume(&mut reopened), volume(&mut s)) < 1e-8);
        }
    }
}

/// A pattern made with the timeline rolled back to the start comes before the box it copies and
/// replays the box from its definition. A change of the box's parameter reaches the copies as it
/// reaches the box: the pattern's result was kept (its copies the old length) because nothing
/// before it in the timeline had changed.
#[test]
fn a_pattern_before_the_feature_it_copies_follows_that_features_parameter() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "18 mm"}));
    run(&mut s, "solid.box", json!({"length": "w", "width": 10, "height": 10}));
    run(&mut s, "timeline.rollback", json!({"position": 0}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Box1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    let lengths = |st: &solidcraft_doc::ModelState| {
        st.bodies.iter().map(|b| (b.name.clone(), b.body.outline_bounds())).map(|(n, bb)| (n, bb.max.x - bb.min.x)).collect::<Vec<_>>()
    };
    let fresh = |s: &Session| {
        let mut m = solidcraft_doc::Model::new();
        m.no_cache = true;
        m.evaluate(&s.doc);
        lengths(&m.state())
    };
    for step in [json!({"name": "w", "expression": "21 mm"}), json!({"name": "w", "expression": "25 mm"})] {
        run(&mut s, "parameters.change", step);
        assert_eq!(lengths(&s.model.state()), fresh(&s), "rolled back");
        run(&mut s, "timeline.rollback", json!({}));
        assert_eq!(lengths(&s.model.state()), fresh(&s), "rolled forward");
        run(&mut s, "timeline.rollback", json!({"position": 1}));
    }
    run(&mut s, "timeline.rollback", json!({}));
    let got = lengths(&s.model.state());
    assert!(got.len() == 2 && got.iter().all(|(_, l)| (l - 25.0).abs() < 1e-9), "the box and its copy, 25 mm: {got:?}");
}

#[test]
fn a_form_pattern_requires_its_source_before_the_insertion_marker() {
    let mut s = Session::default();
    run(&mut s, "form.prototype.create", json!({"primitive":"face","segments":[1,1,1],"levels":0}));
    run(&mut s, "form.prototype.commit", json!({"name":"Seed","tolerance":0.05}));
    let pattern = json!({"features":["Seed"],"dir1":[1,0,0],"count1":2,"spacing1":60});
    run(&mut s, "timeline.rollback", json!({"position":0}));
    let before = s.doc.to_json();
    let error = s.execute("solid.pattern.rectangular", &pattern).unwrap_err();
    assert!(error.to_string().contains("put the Form before its pattern"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "timeline.rollback", json!({}));
    let reply = s.execute("solid.pattern.rectangular", &pattern).unwrap();
    let id = reply["feature"].as_u64().unwrap();
    let result = s.model.result(id).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.state.bodies.len(), 2);
}

/// A pattern whose source was deleted copies nothing. A feature made later under the freed name
/// is found by that name, after the pattern in the timeline: the model is what a fresh evaluation
/// makes of the design, where the pattern's empty result had been kept.
#[test]
fn a_pattern_finds_a_later_feature_that_takes_its_deleted_sources_name() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 15, "axis": "Y", "base": [-16, 6, -5]}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Cylinder1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 19}));
    run(&mut s, "timeline.delete", json!({"feature": "Cylinder1"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 19, "base": [-3, -7, -1]}));
    let bodies = |st: &solidcraft_doc::ModelState| st.bodies.iter().map(|b| (b.name.clone(), b.body.outline_bounds().min.x)).collect::<Vec<_>>();
    let mut fresh = solidcraft_doc::Model::new();
    fresh.no_cache = true;
    fresh.evaluate(&s.doc);
    assert_eq!(bodies(&s.model.state()), bodies(&fresh.state()));
}

#[test]
fn feature_pattern_rejects_malformed_alignment_and_flip_atomically() {
    let mut s = feature_pattern_plate();
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for (key, value) in [("alignment", json!("diagonal")), ("alignment2", json!(null)), ("reversed", json!(1)), ("reversed2", json!("true"))] {
        let mut p = json!({"features":["Hole"],"dir1":[1,0,0],"count1":4,"spacing1":10});
        p[key] = value;
        assert!(s.execute("solid.pattern.rectangular", &p).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

#[test]
fn circular_pattern_can_skip_a_closed_cut_profile_crossed_by_an_open_line() {
    let mut s = plate_with_hole();
    let mut params = json!({"features":["Hole1"], "axis":{"origin":[50,10,0],"dir":[0,0,1]}, "count":2});
    let markers = s.pattern_markers("solid.pattern.circular", &params).unwrap();
    assert_eq!(markers.len(), 1);
    assert!(markers[0].positions.iter().any(|p| (p.x - 90.0).abs() < 1e-8 && (p.y - 10.0).abs() < 1e-8));

    let mut unskipped = plate_with_hole();
    run(&mut unskipped, "solid.pattern.circular", params.clone());
    assert!((volume(&mut unskipped) - (PLATE - 2.0 * HOLE)).abs() < 1e-6);

    params["skip_members"] = json!([[2, "Hole1", 0]]);
    run(&mut s, "solid.pattern.circular", params);
    assert!((volume(&mut s) - (PLATE - HOLE)).abs() < 1e-6);
}

#[test]
fn a_skipped_member_of_a_profile_split_by_a_line_names_the_remedy() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center":[0,0],"corner":[40,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10,"name":"Plate"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":10}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-10,-3],"p1":[10,3]}));
    run(&mut s, "sketch.line", json!({"points":[[0,-3],[0,3]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":-3,"operation":"cut","name":"Slot"}));
    let params = json!({"features":["Slot"],"dir1":[0,1,0],"count1":2,"spacing1":"8 mm","skip_members":[[2,"Slot",0]]});
    let error = s.execute("solid.pattern.rectangular", &params).map(|_| ()).unwrap_err().to_string();
    assert!(error.contains("construction lines") && error.contains("`Slot` in copy 2"), "{error}");
    // A copy past the count is a different mistake.
    let params = json!({"features":["Slot"],"dir1":[0,1,0],"count1":2,"spacing1":"8 mm","skip_members":[[5,"Slot",0]]});
    let error = s.execute("solid.pattern.rectangular", &params).map(|_| ()).unwrap_err().to_string();
    assert!(error.contains("not a current copy") && !error.contains("construction lines"), "{error}");
    // A thin extrude has no members either, and no profile to redraw.
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":10}));
    run(&mut s, "sketch.line", json!({"points":[[-30,0],[-20,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":-2,"operation":"cut","thin":true,"thickness":1,"name":"Groove"}));
    let params = json!({"features":["Groove"],"dir1":[0,1,0],"count1":2,"spacing1":"8 mm","skip_members":[[2,"Groove",0]]});
    let error = s.execute("solid.pattern.rectangular", &params).map(|_| ()).unwrap_err().to_string();
    assert!(error.contains("`Groove` in copy 2 has no single members to skip; skip the whole copy"), "{error}");
}

#[test]
fn circular_pattern_leaves_out_one_cut_profile_at_one_angle() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":56, "height":8, "axis":"Z", "body_name":"Plate"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Hole centres"}));
    for x in [26, 44] {
        run(&mut s, "sketch.circle.center", json!({"center":[x, 0], "radius":4}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":8, "operation":"cut", "name":"Hole pair"}));
    let mut params = json!({"features":["Hole pair"], "axis":"Z", "count":3, "angle":"180 deg"});
    let markers = s.pattern_markers("solid.pattern.circular", &params).unwrap();
    assert_eq!(markers.len(), 4);
    let to_omit = markers.iter().find(|m| m.positions.iter().any(|p| p.x.abs() < 1e-8 && (p.y - 44.0).abs() < 1e-8)).unwrap();
    params["skip_members"] = json!([to_omit.member]);
    run(&mut s, "solid.pattern.circular", params);

    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let state = reopened.model.state();
    let plate = &state.body("Plate").unwrap().body;
    let mut centres: Vec<_> = (0..plate.face_count())
        .filter_map(|face| match solidcraft_kernel::face_surface(plate, face) {
            Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. }) if (radius - 4.0).abs() < 1e-8 => {
                Some((origin.x.round() as i64, origin.y.round() as i64))
            }
            _ => None,
        })
        .collect();
    centres.sort_unstable();
    centres.dedup();
    assert_eq!(centres, [(-44, 0), (-26, 0), (0, 26), (26, 0), (44, 0)]);
}

#[test]
fn circular_axis_origin_rejects_invalid_values_atomically() {
    let mut s = plate_with_hole();
    run(&mut s, "parameters.add", json!({"name":"cx","expression":"50 mm"}));
    run(&mut s, "parameters.add", json!({"name":"cy","expression":"25 mm"}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let invalid = [json!([0, 0]), json!([0, 0, 0, 0]), json!(null), json!(false), json!({"x":0,"y":0}), json!([1e9, 0, 0]), json!([0, 1e100, 0])];
    // A circular pattern's origin and an angled plane's both take length expressions (#10852),
    // so both refuse the same values.
    for origin in invalid.iter().chain(&[json!(["nope", 0, 0]), json!(["2 deg", 0, 0])]) {
        let params = json!({"features":["Hole1"],"axis":{"origin":origin,"dir":[0,0,1]},"count":4});
        let error = s.execute("solid.pattern.circular", &params).unwrap_err().to_string();
        assert!(error.contains("axis.origin"), "{origin}: {error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
        let params = json!({"base":"XY","axis":{"origin":origin,"dir":[1,0,0]},"angle":45});
        let error = s.execute("construct.plane.at_angle", &params).unwrap_err().to_string();
        assert!(error.contains("axis.origin"), "{origin}: {error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

/// #10852: a circular pattern about `{origin, dir}` with length expressions in the origin turns
/// about the point they give now, so the copies follow the parameters as the seed does. The
/// expressions are saved, renamed with their parameter, and can be set by `timeline.edit`.
#[test]
fn circular_axis_origin_expressions_follow_their_parameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"cx","expression":"50 mm"}));
    run(&mut s, "parameters.add", json!({"name":"cy","expression":"40 mm"}));
    // A 2 mm cube 20 mm from (cx, cy), turned about the vertical line there.
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":["cx + 20 mm","cy",0],"body_name":"Cube"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies":["Cube"],"axis":{"origin":["cx","cy",0],"dir":[0,0,1]},"count":4}));
    // The x and y extent of the four cubes: 22 mm either side of the axis while it is 20 mm away.
    let span = |s: &Session| {
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 4);
        let mut out = [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY];
        for b in st.bodies.iter().filter_map(|mb| solidcraft_kernel::measure(&mb.body).ok()).map(|m| m.bbox) {
            out = [out[0].min(b.min.x), out[1].max(b.max.x), out[2].min(b.min.y), out[3].max(b.max.y)];
        }
        out
    };
    let about_at = |s: &Session, x: f64, y: f64, half: f64| {
        for (got, want) in span(s).into_iter().zip([x - half, x + half, y - half, y + half]) {
            assert!((got - want).abs() < 1e-6, "{:?} is not {half} mm either side of ({x}, {y})", span(s));
        }
    };
    let about = |s: &Session, x: f64, y: f64| about_at(s, x, y, 22.0);
    // The origin as the pattern saves it.
    let saved_origin = |s: &Session| match s.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { pattern, .. }) => serde_json::to_value(pattern).unwrap_or_default()["origin"].clone(),
        other => panic!("not a pattern: {other:?}"),
    };
    about(&s, 50.0, 40.0);
    assert_eq!(saved_origin(&s), json!(["cx", "cy", 0.0]), "the expressions are saved");
    run(&mut s, "parameters.change", json!({"name":"cx","expression":"60 mm"}));
    about(&s, 60.0, 40.0);
    // Renaming a parameter renames it in the origin, and the pattern still follows it.
    run(&mut s, "parameters.rename", json!({"name":"cy","new_name":"py"}));
    run(&mut s, "parameters.change", json!({"name":"py","expression":"45 mm"}));
    about(&s, 60.0, 45.0);
    assert_eq!(saved_origin(&s), json!(["cx", "py", 0.0]));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}")));
    about(&reopened, 60.0, 45.0);
    // timeline.edit sets the origin as expressions too: 10 mm back, so the cube is 30 mm away.
    let pattern = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    run(&mut s, "timeline.edit", json!({"feature":pattern,"set":{"pattern.origin":["cx - 10 mm","py","0 mm"]}}));
    about_at(&s, 50.0, 45.0, 32.0);
    run(&mut s, "edit.undo", json!({}));
    about(&s, 60.0, 45.0);
    // Plain numbers are saved as numbers, as before.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[70,40,0],"body_name":"Cube"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies":["Cube"],"axis":{"origin":[50,40,0],"dir":[0,0,1]},"count":4}));
    about(&s, 50.0, 40.0);
    assert_eq!(saved_origin(&s), json!([50.0, 40.0, 0.0]));
}

#[test]
fn circular_numeric_axis_origin_preserves_hole_geometry_and_reopens() {
    for origin in [json!([50, 50, 0]), json!({"x":50,"y":50,"z":0})] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,100]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":10}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.circle.center", json!({"center":[50,20],"radius":5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":10,"operation":"cut","name":"Hole"}));
        let before = s.doc.to_json();
        run(&mut s, "solid.pattern.circular", json!({"features":["Hole"],"axis":{"origin":origin,"dir":[0,0,1]},"count":4}));
        let expected = 100.0 * 100.0 * 10.0 - 4.0 * PI * 25.0 * 10.0;
        assert!(rel(volume(&mut s), expected) < 1e-4);
        let saved = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), saved);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert!(rel(volume(&mut reopened), expected) < 1e-4);
    }
    // The documented omission of origin still means zero.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[20,0,0],"body_name":"Cube"}));
    let before = s.doc.to_json();
    run(&mut s, "solid.pattern.circular", json!({"bodies":["Cube"],"axis":{"dir":[0,0,1]},"count":4}));
    let implicit = s.doc.to_json();
    let mut explicit = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
    run(&mut explicit, "solid.pattern.circular", json!({"bodies":["Cube"],"axis":{"origin":[0,0,0],"dir":[0,0,1]},"count":4}));
    assert_eq!(implicit, explicit.doc.to_json());
}

#[test]
fn pattern_on_path_spacing_extent_and_flip() {
    let mut s = plate_with_hole();
    assert!(rel(volume(&mut s), PLATE - HOLE) < 1e-4);
    run(&mut s, "solid.pattern.path", json!({"features": ["Hole1"], "path_sketch": "Path", "path": ["l1"], "count": 5, "spacing": 20}));
    assert!(rel(volume(&mut s), PLATE - 5.0 * HOLE) < 1e-4);
    // The count is a parameter like any other input.
    let n = s.doc.features.last().and_then(|f| f.param_names.first().cloned()).unwrap_or_default();
    run(&mut s, "parameters.change", json!({"name": n, "expression": "3"}));
    assert!(rel(volume(&mut s), PLATE - 3.0 * HOLE) < 1e-4);
    // The hole sits at the path's start. Six copies 20 mm apart run 20 mm past the 80 mm
    // path. Measured from the hole, that copy continues straight (#18476, #22097) to
    // x = 110, off the plate, so five holes remain.
    run(&mut s, "parameters.change", json!({"name": n, "expression": "6"}));
    let err = s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(err.is_empty(), "{err}");
    assert!(rel(volume(&mut s), PLATE - 5.0 * HOLE) < 1e-4);

    // Distance = first to last instance.
    let mut s = plate_with_hole();
    run(&mut s, "solid.pattern.path", json!({"features": ["Hole1"], "path_sketch": "Path", "path": ["l1"], "count": 3, "distance": 80}));
    assert!(rel(volume(&mut s), PLATE - 3.0 * HOLE) < 1e-4);

    // Flipped, the path runs from (90, 10) back toward (10, 10). The hole sits at that
    // end, 80 mm along. The copy is 30 mm past it, at x = −20, off the plate: one hole.
    let mut s = plate_with_hole();
    run(&mut s, "solid.pattern.path", json!({"features": ["Hole1"], "path_sketch": "Path", "path": ["l1"], "count": 2, "spacing": 30, "flip": true}));
    assert!(rel(volume(&mut s), PLATE - HOLE) < 1e-4);
}

/// The box of a 2 x `deep` x `tall` block, centred `rel` from the start (20, 0, 0) of a half circle
/// of radius 20, copied a third of the way round: turned 60 degrees from X toward the circle's
/// other axis. `rel` and the result are (along X, along that other axis, across the circle).
fn a_third_round(rel: [f64; 3], size: [f64; 3]) -> [[f64; 3]; 2] {
    let (sin, cos) = (PI / 3.0).det_sin_cos();
    let centre = [20.0 * cos + rel[0] * cos - rel[1] * sin, 20.0 * sin + rel[0] * sin + rel[1] * cos, rel[2]];
    let size = [size[0] * cos + size[1] * sin, size[0] * sin + size[1] * cos, size[2]];
    [[0, 1, 2].map(|k| centre[k] - size[k] / 2.0), [0, 1, 2].map(|k| centre[k] + size[k] / 2.0)]
}

/// Patterns Body1 once, a third of the half circle `arc` of the 3D sketch Rail, turning with it
/// and measured from its start.
fn pattern_a_third_round(s: &mut Session, arc: Value) {
    let params = json!({"bodies": ["Body1"], "path_sketch": "Rail", "path": [arc], "count": 2, "distance": 20.0 * PI / 3.0, "orientation": "path", "start_fraction": "0"});
    run(s, "solid.pattern.path", params);
}

/// Along a 3D sketch curve the copies stand on the curve and turn with its own tangent, as along
/// the same curve drawn in 2D. They followed the chords between the curve's drawn points.
#[test]
fn a_pattern_along_a_3d_arc_turns_its_copies_with_the_arc() {
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({"name": "Rail"}));
    let arc = run(&mut s, "sketch.arc3d", json!({"start": [20, 0, 0], "through": [0, 20, 0], "end": [-20, 0, 0]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner": [19, -1, 0], "length": 2, "width": 6, "height": 2}));
    pattern_a_third_round(&mut s, arc);
    let want = a_third_round([0.0, 2.0, 1.0], [2.0, 6.0, 2.0]);
    let [min, max] = body_boxes(&mut s).into_iter().max_by(|a, b| a[1][1].total_cmp(&b[1][1])).unwrap_or([[f64::NAN; 3]; 2]);
    for (have, want) in min.into_iter().chain(max).zip(want.into_iter().flatten()) {
        assert!((have - want).abs() < 1e-4, "{min:?} {max:?}, want {want}");
    }
}

/// A 3D arc drawn in XZ turns its copies in its own plane, not the 3D sketch's: in a pattern made
/// now, and in one saved before the rotation-minimising frame, which turns by the tangent about
/// the path's normal.
#[test]
fn a_pattern_along_a_3d_arc_off_the_sketch_plane_turns_in_the_arcs_plane() {
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({"name": "Rail"}));
    let arc = run(&mut s, "sketch.arc3d", json!({"start": [20, 0, 0], "through": [0, 0, 20], "end": [-20, 0, 0]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner": [19, 0, -1], "length": 2, "width": 2, "height": 6}));
    pattern_a_third_round(&mut s, arc);
    let want = a_third_round([0.0, 2.0, 1.0], [2.0, 6.0, 2.0]).map(|[x, along, across]| [x, across, along]);
    let check = |s: &mut Session, what: &str| {
        let [min, max] = body_boxes(s).into_iter().max_by(|a, b| a[1][2].total_cmp(&b[1][2])).unwrap_or([[f64::NAN; 3]; 2]);
        for (have, want) in min.into_iter().chain(max).zip(want.into_iter().flatten()) {
            assert!((have - want).abs() < 1e-4, "{what}: {min:?} {max:?}, want {want}");
        }
    };
    check(&mut s, "made now");
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Path { follow_frame, .. }, .. } = &mut f.kind {
            *follow_frame = false;
        }
    }
    s.doc = std::sync::Arc::new(doc);
    s.refresh();
    check(&mut s, "saved before the frame");
}

/// `arc3d-path-pattern-0.68.0.sc` was saved by the SolidCraft 0.68.0 release CLI: a box copied a
/// third of the way along a 3D arc in XZ, on the chords between the arc's drawn points. Opened
/// now, the rebuild says the copy came out differently and keeps it as saved; Undo shows it
/// rebuilt, on the arc.
#[test]
fn a_3d_arc_path_pattern_saved_by_0_68_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/arc3d-path-pattern-0.68.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let copy_from = |s: &mut Session| body_boxes(s).into_iter().map(|b| b[0][0]).fold(f64::INFINITY, f64::min);
    let saved = copy_from(&mut opened);
    assert!((saved - 5.235_129_3).abs() < 1e-6, "shown as 0.68.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((copy_from(&mut opened) - saved).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = copy_from(&mut opened);
    let want = a_third_round([0.0, 2.0, 1.0], [2.0, 6.0, 2.0])[0][0];
    assert!((rebuilt - want).abs() < 1e-4, "{rebuilt}, want {want}");
}

/// A path pattern moves its copies, so no operation of the kernel tags it with the make family,
/// and the saved tag of one made before copies followed a 3D curve itself names none. The model
/// cache asks for the family (`required_family`), so such a pattern is made again once when it is
/// opened; saved by this build it is kept as it is.
#[test]
fn a_path_pattern_saved_without_the_make_family_is_made_again_once() {
    use solidcraft_doc::{FeatureKind, Model, SavedModel};
    use solidcraft_kernel::result_versions::{Family, version};
    let mut s = plate_with_hole();
    run(&mut s, "solid.pattern.path", json!({"features": ["Hole1"], "path_sketch": "Path", "path": ["l1"], "count": 3, "spacing": 20}));
    let at = s.doc.features.iter().position(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap();
    let saved = s.model.saved(&s.doc).expect("saved model");
    assert_eq!(saved.records["features"][at]["results"]["make"], json!(version(Family::Make)));
    let kept = saved.up_to_first_changed(&s.doc).expect("kept");
    assert_eq!(Model::adopt(&s.doc, &kept).expect("taken").last_recomputed, 0, "saved by this build: kept");

    let mut older = SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    older.records["features"][at]["results"] = json!({});
    let kept = older.up_to_first_changed(&s.doc).expect("kept up to the pattern");
    assert!(kept.records["features"][at].get("state").is_none(), "the pattern is not kept");
    assert_eq!(Model::adopt(&s.doc, &kept).expect("taken").last_recomputed, 1, "only the pattern is made again");
    assert!(Model::adopt(&s.doc, &older).is_err(), "not this build's own model");
}

/// The bounding boxes of the bodies, `[min, max]` each, in order of their lowest x, then y.
fn body_boxes(s: &mut Session) -> Vec<[[f64; 3]; 2]> {
    let m = run(s, "inspect.measure", json!({}));
    let at = |b: &Value, k: &str| [0, 1, 2].map(|i| b["bbox"][k][i].as_f64().unwrap_or(f64::NAN));
    let mut boxes: Vec<[[f64; 3]; 2]> = m["bodies"].as_array().unwrap().iter().map(|b| [at(b, "min"), at(b, "max")]).collect();
    boxes.sort_by(|a, b| a[0][0].total_cmp(&b[0][0]).then(a[0][1].total_cmp(&b[0][1])));
    boxes
}

fn assert_box(got: &[[f64; 3]; 2], want: [[f64; 3]; 2]) {
    let off = (0..2).flat_map(|k| (0..3).map(move |i| (k, i))).map(|(k, i)| (got[k][i] - want[k][i]).abs()).fold(0.0, f64::max);
    assert!(off < 1e-6, "{got:?} vs {want:?}");
}

/// #16084: Pattern on Path follows a chain of a body's edges. A 2 mm cube on the top front edge
/// of a 100 long block, copied three times 20 apart along that edge: the path starts at the
/// edge's end nearest the first point, so a point near x = 0 runs the copies to +x, a point near
/// x = 100 runs them to -x, as Flip does.
#[test]
fn pattern_on_path_follows_a_bodys_edge_from_the_end_nearest_the_first_point() {
    let start = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 100, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
        run(s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, 10], "body_name": "Pin"}));
    };
    let pin = |x: f64| [[x - 1.0, -1.0, 10.0], [x + 1.0, 1.0, 12.0]];
    for (edge, flip, xs) in
        [([5.0, 0.0, 10.0], false, [0.0, 20.0, 40.0]), ([95.0, 0.0, 10.0], false, [-40.0, -20.0, 0.0]), ([5.0, 0.0, 10.0], true, [-40.0, -20.0, 0.0])]
    {
        let mut s = Session::default();
        start(&mut s);
        run(
            &mut s,
            "solid.pattern.path",
            json!({"bodies": ["Pin"], "path_body": "Block", "path_edges": [edge], "count": 3, "spacing": 20, "flip": flip}),
        );
        let boxes = body_boxes(&mut s);
        assert_eq!(boxes.len(), 4, "{boxes:?}");
        // The block is the box from x = 0 with y from 0; the pins are the three others.
        let pins: Vec<_> = boxes.iter().filter(|b| b[0][1] < -0.5).collect();
        assert_eq!(pins.len(), 3, "{boxes:?}");
        for (got, x) in pins.iter().zip(xs) {
            assert_box(got, pin(x));
        }
    }
}

/// A Pattern on Path along the edges of a body in another component, moved and turned, follows
/// the edges where they are shown, picked there; so does a Pipe along them. A 100 long rail in a
/// part moved 50 along y and turned a quarter about z runs from y = 50 to 150 along x = 0. Before,
/// a point on its edge where it is shown found no edge, and a point where the rail was before the
/// move built the copies (and the pipe) along x, where the rail is not.
#[test]
fn a_pattern_along_the_edges_of_a_moved_and_turned_part_follows_them_where_they_are_shown() {
    let start = |bead: bool| {
        let mut s = Session::default();
        if bead {
            run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, 49, 2], "body_name": "Bead"}));
        }
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 2, "height": 2, "corner": [0, 0, 0], "operation": "new_body", "body_name": "Rail"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 50, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        let _ = s.execute("component.activate", &json!({"component": "Root"}));
        assert_eq!(s.active_component, 0);
        s
    };
    let rail = [[-2.0, 50.0, 0.0], [0.0, 150.0, 2.0]];
    let bead = |y: f64| [[-1.0, y - 1.0, 2.0], [1.0, y + 1.0, 4.0]];

    let mut s = start(true);
    run(&mut s, "solid.pattern.path", json!({"bodies": ["Bead"], "path_body": "Rail", "path_edges": [[0, 60, 2]], "count": 3, "spacing": 20}));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        let boxes = body_boxes(s);
        assert_eq!(boxes.len(), 4, "{boxes:?}");
        assert_box(&boxes[0], rail);
        for (got, y) in boxes[1..].iter().zip([50.0, 70.0, 90.0]) {
            assert_box(got, bead(y));
        }
    }
    // Turned a further quarter about the picked point, the rail runs along x through it, and so
    // do the copies: the pattern is built again, not served as it was.
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 60, 0]}));
    let beads: Vec<[[f64; 3]; 2]> = body_boxes(&mut s).into_iter().filter(|b| (b[1][0] - b[0][0] - 2.0).abs() < 1e-6).collect();
    assert_eq!(beads.len(), 3, "{beads:?}");
    let mut along: Vec<f64> = beads.iter().map(|b| ((b[0][0] + b[1][0]) / 2.0).abs().round()).collect();
    along.sort_by(f64::total_cmp);
    assert_eq!(along, [0.0, 20.0, 40.0], "{beads:?}");
    assert!(beads.iter().all(|b| (b[0][1] - 49.0).abs() < 1e-6), "{beads:?}");

    let mut s = start(false);
    run(&mut s, "solid.pipe", json!({"path_body": "Rail", "path_edges": [[0, 60, 2]], "diameter": 1, "operation": "new_body", "body_name": "Tube"}));
    let boxes = body_boxes(&mut s);
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    assert_box(&boxes[0], rail);
    assert_box(&boxes[1], [[-0.5, 50.0, 1.5], [0.5, 150.0, 2.5]]);
}

/// A Sweep and a Surface Sweep made in the root, whose profile and path edges are both in a
/// moved and turned part, take the profile where it is shown, as they take the edges. A circle
/// of radius 0.5 sketched round the middle of a 100 long rail's end, swept along the rail's
/// bottom edge, is a tube inside the rail where the rail is shown: x = -1 ± 0.5, y 50 to 150,
/// z = 1 ± 0.5.
#[test]
fn a_sweep_from_the_root_along_a_moved_parts_edges_takes_its_profile_from_that_part_where_it_is_shown() {
    for command in ["solid.sweep", "surface.sweep"] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 2, "height": 2, "corner": [0, 0, 0], "operation": "new_body", "body_name": "Rail"}));
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Prof"}));
        run(&mut s, "sketch.circle.center", json!({"center": [1, 1], "radius": 0.5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 50, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        let _ = s.execute("component.activate", &json!({"component": "Root"}));
        assert_eq!(s.active_component, 0);
        let mut p = json!({"sketch": "Prof", "path_body": "Rail", "path_edges": [[0, 100, 0]], "body_name": "Tube"});
        if command == "solid.sweep" {
            p["operation"] = json!("new_body");
        }
        run(&mut s, command, p);
        let boxes = body_boxes(&mut s);
        assert_eq!(boxes.len(), 2, "{command}: {boxes:?}");
        assert_box(&boxes[0], [[-2.0, 50.0, 0.0], [0.0, 150.0, 2.0]]);
        assert_box(&boxes[1], [[-1.5, 50.0, 0.5], [-0.5, 150.0, 1.5]]);
    }
}

/// A Pipe and a Sweep made in the root that cut grooves along the edges of a box in a part, saved
/// by 0.62.0 (`edge-path-cut-moved-part-0.62.0.sc`) after the part was moved 7 along x. That build
/// read the box where it is modelled, so the saved grooves sit where the box was. Opened as a
/// window opens it, the saved model is not taken as this build's: the rebuild says the box came
/// out differently, and the cuts ask for the edges to be picked again where the box is shown.
/// The same file with its results numbered as this build numbers them (a build after 0.62.0 and
/// before this reading, whose kernel results are this build's) is made again too.
#[test]
fn a_pipe_and_a_sweep_along_a_moved_parts_edges_saved_by_0_62_are_made_again_on_open() {
    use std::io::{Read as _, Write as _};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/edge-path-cut-moved-part-0.62.0.sc");
    // The same file with each feature's result tag at this build's numbers.
    let dir = tempfile::tempdir().unwrap();
    let retagged = dir.path().join("retagged.sc");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&retagged).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut cache: Value = serde_json::from_slice(&data).unwrap();
            for feature in cache["model"]["features"].as_array_mut().unwrap() {
                for (family, number) in feature["results"].as_object_mut().unwrap() {
                    let family = solidcraft_kernel::result_versions::Family::named(family).unwrap();
                    *number = json!(solidcraft_kernel::result_versions::version(family));
                }
            }
            data = serde_json::to_vec(&cache).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();
    for file in [path, retagged] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Box came out differently"), "{file:?}: {said}");
        for kind in ["Pipe", "Sweep"] {
            let f = s.doc.features.iter().find(|f| f.name.starts_with(kind)).unwrap();
            let error = s.model.result(f.id).unwrap().error.clone().unwrap_or_default();
            assert!(error.contains("no edge near a picked point"), "{file:?} {}: {error}", f.name);
        }
    }
}

/// #16084: a closed chain of edges starts where the first point picks it. A 2 mm cube centred
/// on the front of the top outline of a 40 x 20 x 10 block with its upright edges rounded 4,
/// picked there, is copied 10 or 20 along the outline: 10 stays on the 32 long front edge, at
/// x = 20 ± 10, and 20 runs 16 to the corner and 4 round its radius 4 arc, a turn of 1 radian:
/// at x = 20 ± (16 + 4 sin 1), y = 4 - 4 cos 1. The chain may run either way round.
#[test]
fn pattern_on_path_round_a_closed_outline_starts_at_the_first_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5], [40, 0, 5], [0, 20, 5], [40, 20, 5]], "radius": 4, "tangent_chain": false}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [19, -1, 11], "body_name": "Pin"}));
    let c = 8.0 * std::f64::consts::FRAC_1_SQRT_2;
    let outline = json!([
        [20, 0, 10],
        [36.0 + c / 2.0, 4.0 - c / 2.0, 10],
        [40, 10, 10],
        [36.0 + c / 2.0, 16.0 + c / 2.0, 10],
        [20, 20, 10],
        [4.0 - c / 2.0, 16.0 + c / 2.0, 10],
        [0, 10, 10],
        [4.0 - c / 2.0, 4.0 - c / 2.0, 10]
    ]);
    run(&mut s, "solid.pattern.path", json!({"bodies": ["Pin"], "path_body": "Block", "path_edges": outline, "count": 2, "spacing": 10}));
    let pins: Vec<_> = body_boxes(&mut s).into_iter().filter(|b| b[1][2] > 12.5).collect();
    assert_eq!(pins.len(), 2, "{pins:?}");
    let centre = |b: &[[f64; 3]; 2]| [0, 1, 2].map(|i| (b[0][i] + b[1][i]) / 2.0);
    let xs: Vec<f64> = pins.iter().map(|b| centre(b)[0]).collect();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    assert!(pins.iter().all(|b| near(centre(b)[1], 0.0) && near(centre(b)[2], 12.0)), "{pins:?}");
    assert!((near(xs[0], 10.0) && near(xs[1], 20.0)) || (near(xs[0], 20.0) && near(xs[1], 30.0)), "{xs:?}");
    // One step of 20: past the end of the straight, 4 round the corner.
    let mut s2 = Session::default();
    run(&mut s2, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s2, "solid.fillet", json!({"edges": [[0, 0, 5], [40, 0, 5], [0, 20, 5], [40, 20, 5]], "radius": 4, "tangent_chain": false}));
    run(&mut s2, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [19, -1, 11], "body_name": "Pin"}));
    run(&mut s2, "solid.pattern.path", json!({"bodies": ["Pin"], "path_body": "Block", "path_edges": outline, "count": 2, "spacing": 20}));
    let copy = body_boxes(&mut s2).into_iter().filter(|b| b[1][2] > 12.5).map(|b| centre(&b)).find(|p| !near(p[0], 20.0)).unwrap();
    let dx = 16.0 + 4.0 * 1f64.det_sin();
    assert!((near(copy[0], 20.0 + dx) || near(copy[0], 20.0 - dx)) && near(copy[1], 4.0 - 4.0 * 1f64.det_cos()) && near(copy[2], 12.0), "{copy:?}");
}

/// #16084: copies along a body's circular edge, turning with the path, go round its centre: a
/// 4 x 2 x 2 bar lying across the top edge of a radius 20 cylinder, copied four times a quarter
/// of the circle (10 pi) apart, stands across the edge at 90, 180 and 270 degrees. A chain that
/// leaves every plane (three edges of a block's corner) cannot turn the copies, and says so.
#[test]
fn pattern_on_path_turns_copies_round_a_bodys_circular_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Can"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 2, "height": 2, "corner": [18, -1, 10], "body_name": "Bar"}));
    run(
        &mut s,
        "solid.pattern.path",
        json!({"bodies": ["Bar"], "path_body": "Can", "path_edges": [[20, 0, 10]], "count": 4, "spacing": format!("{} mm", 10.0 * PI), "orientation": "path"}),
    );
    let boxes = body_boxes(&mut s);
    assert_eq!(boxes.len(), 5, "{boxes:?}");
    let bars: Vec<_> = boxes.iter().filter(|b| b[1][2] > 11.0).collect();
    assert_eq!(bars.len(), 4, "{boxes:?}");
    let want = [
        [[-22.0, -1.0, 10.0], [-18.0, 1.0, 12.0]],
        [[-1.0, -22.0, 10.0], [1.0, -18.0, 12.0]],
        [[-1.0, 18.0, 10.0], [1.0, 22.0, 12.0]],
        [[18.0, -1.0, 10.0], [22.0, 1.0, 12.0]],
    ];
    for (got, want) in bars.iter().zip(want) {
        assert_box(got, want);
    }

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1], "body_name": "Pin"}));
    let corner = json!({"bodies": ["Pin"], "path_body": "Block", "path_edges": [[20, 0, 0], [40, 0, 5], [40, 10, 10]], "count": 2, "spacing": 30});
    run(&mut s, "solid.pattern.path", corner.clone());
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let mut turned = corner;
    turned["orientation"] = json!("path");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1], "body_name": "Pin"}));
    let refused = s.execute("solid.pattern.path", &turned).map(|_| s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default());
    let message = match refused {
        Ok(error) => error,
        Err(e) => e.to_string(),
    };
    assert!(message.contains("only along a path in one plane"), "{message}");
}

#[test]
fn patterns_of_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Cube"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cube"], "axis": "Z", "count": 4}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 4, "{m}");
    assert!(rel(volume(&mut s), 4000.0) < 1e-4);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Cube"], "dir1": [0, 0, 1], "count1": 3, "spacing1": 20}));
    assert!(rel(volume(&mut s), 6000.0) < 1e-4);
    assert!(s.execute("solid.pattern.rectangular", &json!({"bodies": ["Nope"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 5})).is_err());
}

/// The copies' offsets along x and y of the last rectangular pattern `p` adds to a 10 mm cube,
/// sorted, and the stored pattern.
fn rectangular_offsets(p: Value) -> (Vec<[f64; 2]>, Session) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    let mut p = p;
    p["bodies"] = json!(["Cube"]);
    run(&mut s, "solid.pattern.rectangular", p);
    let Some(solidcraft_doc::FeatureKind::Pattern { pattern, .. }) = s.doc.features.last().map(|f| &f.kind) else {
        panic!("no pattern");
    };
    let mats = solidcraft_doc::pattern_matrices(&s.doc, &s.model.state(), pattern).unwrap();
    let mut offsets: Vec<[f64; 2]> = mats.iter().map(|m| [m[3][0], m[3][1]]).collect();
    offsets.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (offsets, s)
}

fn assert_offsets(got: &[[f64; 2]], want: &[[f64; 2]]) {
    assert_eq!(got.len(), want.len(), "{got:?} != {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g[0] - w[0]).abs() < 1e-9 && (g[1] - w[1]).abs() < 1e-9, "{got:?} != {want:?}");
    }
}

/// Each direction of a Rectangular Pattern is set by count and spacing, count and extent, or
/// spacing and extent (#8523): 80 mm at 15 mm fits 6 copies, the last at 75 mm, and Copy at the
/// end adds a 7th at 80 mm; a spacing that divides the extent adds none.
#[test]
fn rectangular_pattern_distance_types_place_the_copies() {
    let x = |v: &[f64]| v.iter().map(|x| [*x, 0.0]).collect::<Vec<_>>();
    let (got, s) = rectangular_offsets(json!({"dir1": [1, 0, 0], "distance1": "count_extent", "count1": 5, "extent1": 80}));
    assert_offsets(&got, &x(&[20.0, 40.0, 60.0, 80.0]));
    // The worked-out spacing is kept, so switching back to count and spacing finds it.
    let Some(solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Rectangular { spacing1, .. }, .. }) =
        s.doc.features.last().map(|f| &f.kind)
    else {
        panic!("no rectangular pattern");
    };
    assert_eq!(spacing1.as_str(), "20 mm");
    let (got, s) = rectangular_offsets(json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 15, "extent1": 80}));
    assert_offsets(&got, &x(&[15.0, 30.0, 45.0, 60.0, 75.0]));
    let Some(solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Rectangular { count1, .. }, .. }) =
        s.doc.features.last().map(|f| &f.kind)
    else {
        panic!("no rectangular pattern");
    };
    assert_eq!(count1.as_str(), "6");
    let (got, _) =
        rectangular_offsets(json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 15, "extent1": 80, "copy_at_end1": true}));
    assert_offsets(&got, &x(&[15.0, 30.0, 45.0, 60.0, 75.0, 80.0]));
    let (got, _) =
        rectangular_offsets(json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 20, "extent1": 80, "copy_at_end1": true}));
    assert_offsets(&got, &x(&[20.0, 40.0, 60.0, 80.0]));
    // Float noise must not drop or double the copy at the end: 0.3 / 0.1 is 2.9999…
    let (got, _) =
        rectangular_offsets(json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 0.1, "extent1": 0.3, "copy_at_end1": true}));
    assert_eq!(got.len(), 3, "{got:?}");
    // Flip runs the row the other way. Centred, the copies reach half the extent each way, as
    // many on each side: 40 mm at 15 mm fits two, and Copy at the end adds one at each end.
    let (got, _) = rectangular_offsets(
        json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 15, "extent1": 80, "copy_at_end1": true, "reversed": true}),
    );
    assert_offsets(&got, &x(&[-80.0, -75.0, -60.0, -45.0, -30.0, -15.0]));
    let (got, _) = rectangular_offsets(
        json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 15, "extent1": 80, "copy_at_end1": true, "alignment": "center"}),
    );
    assert_offsets(&got, &x(&[-40.0, -30.0, -15.0, 15.0, 30.0, 40.0]));
    let (got, _) =
        rectangular_offsets(json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 15, "extent1": 80, "alignment": "center"}));
    assert_offsets(&got, &x(&[-30.0, -15.0, 15.0, 30.0]));
    // Each direction chooses on its own.
    let (got, _) = rectangular_offsets(json!({
        "dir1": [1, 0, 0], "count1": 2, "spacing1": 30,
        "dir2": [0, 1, 0], "distance2": "count_extent", "count2": 3, "extent2": 50
    }));
    assert_offsets(&got, &[[0.0, 25.0], [0.0, 50.0], [30.0, 0.0], [30.0, 25.0], [30.0, 50.0]]);
}

/// Extent measures translation, not the occupied length (#24645). For three 10 mm
/// cubes occupying 59.74 mm, the last translation is 49.74 mm and the step is
/// 24.87 mm. This documents the existing expression workaround; automatic seed
/// width measurement is not provided by count-and-extent.
#[test]
fn rectangular_pattern_extent_excludes_the_seed_width() {
    let (got, _) = rectangular_offsets(json!({
        "dir1": [1, 0, 0], "distance1": "count_extent", "count1": 3,
        "extent1": "59.74 mm - 10 mm"
    }));
    assert_offsets(&got, &[[24.87, 0.0], [49.74, 0.0]]);
    // The seed occupies [0, 10]; its last translated copy ends at 59.74.
    assert!((got.last().unwrap()[0] + 10.0 - 59.74).abs() < 1e-9);
}

/// Three 10 mm cubes fill 59.74 mm: centres are 5, 29.87 and 54.74 mm.
/// The original count-and-spacing mode continues to interpret its length as a pitch.
#[test]
fn rectangular_pattern_total_length_includes_seed_and_keeps_default_spacing() {
    let (offsets, mut total) = rectangular_offsets(json!({
        "dir1": [1, 0, 0], "distance1": "count_total", "count1": 3, "extent1": "59.74 mm"
    }));
    assert_offsets(&offsets, &[[24.87, 0.0], [49.74, 0.0]]);
    let check = |s: &mut Session, centres: &[f64]| {
        let boxes = body_boxes(s);
        assert_eq!(boxes.len(), centres.len());
        for (bb, centre) in boxes.iter().zip(centres) {
            assert!(((bb[0][0] + bb[1][0]) / 2.0 - centre).abs() < 1e-6, "{boxes:?}");
        }
    };
    check(&mut total, &[5.0, 29.87, 54.74]);
    let saved = total.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    check(&mut reopened, &[5.0, 29.87, 54.74]);
    let (_, mut default) = rectangular_offsets(json!({"dir1": [1, 0, 0], "count1": 3, "spacing1": 59.74}));
    check(&mut default, &[5.0, 64.74, 124.48]);
    // An incomplete second direction remains omitted when the first uses total length.
    let (_, mut incomplete) = rectangular_offsets(json!({
        "dir1": [1, 0, 0], "distance1": "count_total", "count1": 3, "extent1": "59.74 mm",
        "dir2": [0, 1, 0], "count2": 2
    }));
    check(&mut incomplete, &[5.0, 29.87, 54.74]);
}

/// Reversed, a total length runs the other way from the original with the same spacing (#36068):
/// 59.74 mm holding three 10 mm cubes steps by (59.74 - 10) / 2 = 24.87 mm, and 40 mm holding two
/// steps by 30 mm. Each direction turns on its own, and the original stays where it is.
#[test]
fn rectangular_pattern_total_length_reverses_each_direction_with_the_same_spacing() {
    let row = |reversed: bool, reversed2: bool| {
        rectangular_offsets(json!({
            "dir1": [1, 0, 0], "distance1": "count_total", "count1": 3, "extent1": "59.74 mm", "reversed": reversed,
            "dir2": [0, 1, 0], "distance2": "count_total", "count2": 2, "extent2": "40 mm", "reversed2": reversed2
        }))
    };
    let (ahead, _) = row(false, false);
    assert_offsets(&ahead, &[[0.0, 30.0], [24.87, 0.0], [24.87, 30.0], [49.74, 0.0], [49.74, 30.0]]);
    let (first, _) = row(true, false);
    assert_offsets(&first, &[[-49.74, 0.0], [-49.74, 30.0], [-24.87, 0.0], [-24.87, 30.0], [0.0, 30.0]]);
    let (second, _) = row(false, true);
    assert_offsets(&second, &[[0.0, -30.0], [24.87, -30.0], [24.87, 0.0], [49.74, -30.0], [49.74, 0.0]]);
    let (both, s) = row(true, true);
    assert_offsets(&both, &[[-49.74, -30.0], [-49.74, 0.0], [-24.87, -30.0], [-24.87, 0.0], [0.0, -30.0]]);
    // The bodies fill the same two lengths, now ending at the original's far sides, x = 10 and
    // y = 10, and do so again once the design is reopened.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let boxes = body_boxes(&mut reopened);
    assert_eq!(boxes.len(), 6);
    for (axis, low) in [(0, 10.0 - 59.74), (1, 10.0 - 40.0)] {
        let min = boxes.iter().map(|b| b[0][axis]).fold(f64::INFINITY, f64::min);
        let max = boxes.iter().map(|b| b[1][axis]).fold(f64::NEG_INFINITY, f64::max);
        assert!((min - low).abs() < 1e-6 && (max - 10.0).abs() < 1e-6, "axis {axis}: {min} to {max}");
    }
}

/// A sphere is 10 mm wide in every direction. Its world AABB projected onto
/// (3/5, 4/5, 0) would incorrectly give 14 mm; measure the rotated geometry instead.
#[test]
fn rectangular_pattern_total_length_uses_directional_geometry_bounds() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 5, "body_name": "Ball"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({
            "bodies": ["Ball"], "dir1": [3, 4, 0], "distance1": "count_total", "count1": 3, "extent1": "59.74 mm"
        }),
    );
    let solidcraft_doc::FeatureKind::Pattern { pattern, .. } = &s.doc.features.last().unwrap().kind else { panic!("no pattern") };
    let matrices = solidcraft_doc::pattern_matrices(&s.doc, &s.model.state(), pattern).unwrap();
    assert_eq!(matrices.len(), 2);
    for (matrix, xy) in matrices.iter().zip([[14.922, 19.896], [29.844, 39.792]]) {
        assert!((matrix[3][0] - xy[0]).abs() < 1e-6 && (matrix[3][1] - xy[1]).abs() < 1e-6, "{matrix:?}");
    }
}

/// The saved total remains an expression, not a snapshot of the measured spacing.
#[test]
fn rectangular_pattern_total_length_follows_parameters_and_both_directions() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "width", "width": 10, "height": 10, "body_name": "Cube"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({
            "bodies": ["Cube"], "dir1": [1, 0, 0], "distance1": "count_total", "count1": 3, "extent1": "59.74 mm",
            "dir2": [0, 1, 0], "distance2": "count_total", "count2": 2, "extent2": "40 mm"
        }),
    );
    let reach = |s: &mut Session| {
        let boxes = body_boxes(s);
        assert_eq!(boxes.len(), 6);
        assert!((boxes.iter().map(|b| b[1][0]).fold(f64::NEG_INFINITY, f64::max) - 59.74).abs() < 1e-6);
        assert!((boxes.iter().map(|b| b[1][1]).fold(f64::NEG_INFINITY, f64::max) - 40.0).abs() < 1e-6);
    };
    reach(&mut s);
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "14 mm"}));
    reach(&mut s);
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    reach(&mut reopened);
}

/// The command works a row out with the values the pattern is built with, so an expression's
/// bare number is read in the design's unit there too (#8523): in an inch design `2 + 0` is a
/// 2 in extent, not 2 mm that a 1 in spacing would not fit in. The spacings are checked the same
/// way before that: with `inset` at 1 mm, `1 - inset` is 24.4 mm there, not the 0 mm a division would
/// refuse.
#[test]
fn rectangular_pattern_extent_reads_an_expression_in_the_design_unit() {
    let pattern = |p: Value| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "inset", "expression": "1 mm"}));
        run(&mut s, "solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "10 mm", "body_name": "Cube"}));
        let mut p = p;
        p["bodies"] = json!(["Cube"]);
        run(&mut s, "solid.pattern.rectangular", p);
        let Some(solidcraft_doc::FeatureKind::Pattern { pattern, .. }) = s.doc.features.last().map(|f| f.kind.clone()) else {
            panic!("no pattern");
        };
        let mats = solidcraft_doc::pattern_matrices(&s.doc, &s.model.state(), &pattern).unwrap();
        let mut xs: Vec<f64> = mats.iter().map(|m| m[3][0]).collect();
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (xs, pattern)
    };
    let (xs, p) = pattern(json!({"dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": "1 in", "extent1": "2 + 0"}));
    assert_eq!(xs.len(), 2, "{xs:?}");
    assert!((xs[0] - 25.4).abs() < 1e-9 && (xs[1] - 50.8).abs() < 1e-9, "{xs:?}");
    let solidcraft_doc::PatternKind::Rectangular { count1, .. } = &p else { panic!("not rectangular") };
    assert_eq!(count1.as_str(), "3");
    let (xs, p) = pattern(json!({"dir1": [1, 0, 0], "distance1": "count_extent", "count1": 3, "extent1": "2 + 0"}));
    assert_eq!(xs.len(), 2, "{xs:?}");
    assert!((xs[1] - 50.8).abs() < 1e-9, "{xs:?}");
    let solidcraft_doc::PatternKind::Rectangular { spacing1, .. } = &p else { panic!("not rectangular") };
    assert_eq!(spacing1.as_str(), "25.4 mm");
    let gap = 10.0 / 24.4;
    for p in [
        json!({"dir1": [1, 0, 0], "count1": 2, "spacing1": "10 mm * 1 mm / (1 - inset)"}),
        json!({"dir1": [1, 0, 0], "distance1": "count_list", "count1": 2, "spacing_list1": ["10 mm * 1 mm / (1 - inset)"]}),
    ] {
        let (xs, _) = pattern(p.clone());
        assert!(xs.len() == 1 && (xs[0] - gap).abs() < 1e-9, "{p}: {xs:?}");
    }
}

/// A direction set by count and spacing list takes the list's gaps in turn and from the start
/// again: 10, 20 and 30 mm with a count of 5 put the copies at 10, 30, 60 and 70 mm. Centred, the
/// list runs out from the original on both sides; Flip runs it the other way.
#[test]
fn rectangular_pattern_spacing_list_places_the_copies() {
    let x = |v: &[f64]| v.iter().map(|x| [*x, 0.0]).collect::<Vec<_>>();
    let list = |extra: Value| {
        let mut p = json!({"dir1": [1, 0, 0], "distance1": "count_list", "count1": 5, "spacing_list1": [10, "20 mm", 30]});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        rectangular_offsets(p)
    };
    let (got, s) = list(json!({}));
    assert_offsets(&got, &x(&[10.0, 30.0, 60.0, 70.0]));
    // The list is saved as given; the spacing keeps its first gap for switching back.
    let Some(solidcraft_doc::FeatureKind::Pattern {
        pattern: solidcraft_doc::PatternKind::Rectangular { spacing1, spacing_list1, distance1, .. },
        ..
    }) = s.doc.features.last().map(|f| &f.kind)
    else {
        panic!("no rectangular pattern");
    };
    assert_eq!(*distance1, solidcraft_doc::PatternDistance::CountList);
    assert_eq!(spacing_list1.iter().map(|e| e.as_str()).collect::<Vec<_>>(), ["10", "20 mm", "30"]);
    assert_eq!(spacing1.as_str(), "10 mm");
    let (got, _) = list(json!({"count1": 7}));
    assert_offsets(&got, &x(&[10.0, 30.0, 60.0, 70.0, 90.0, 120.0]));
    let (got, _) = list(json!({"reversed": true}));
    assert_offsets(&got, &x(&[-70.0, -60.0, -30.0, -10.0]));
    let (got, _) = list(json!({"alignment": "center"}));
    assert_offsets(&got, &x(&[-30.0, -10.0, 10.0, 30.0]));
    // An even count centred: the extra copy goes ahead, or behind with Flip.
    let (got, _) = list(json!({"alignment": "center", "count1": 4}));
    assert_offsets(&got, &x(&[-10.0, 10.0, 30.0]));
    let (got, _) = list(json!({"alignment": "center", "count1": 4, "reversed": true}));
    assert_offsets(&got, &x(&[-30.0, -10.0, 10.0]));
    let (got, _) = list(json!({"alignment": "left"}));
    assert_offsets(&got, &x(&[-70.0, -60.0, -30.0, -10.0]));
    // Each direction chooses on its own.
    let (got, _) = rectangular_offsets(json!({
        "dir1": [1, 0, 0], "count1": 2, "spacing1": 30,
        "dir2": [0, 1, 0], "distance2": "count_list", "count2": 3, "spacing_list2": [5, 15]
    }));
    assert_offsets(&got, &[[0.0, 5.0], [0.0, 20.0], [30.0, 0.0], [30.0, 5.0], [30.0, 20.0]]);
    // A list on a direction set another way isn't kept.
    let (_, s) = rectangular_offsets(json!({"dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "spacing_list1": [4, 5]}));
    assert!(!s.doc.to_json().contains("spacing_list1"));
}

/// The spacing list is saved, undone and reopened with the design, and its gaps follow
/// parameters.
#[test]
fn rectangular_pattern_spacing_list_saves_reopens_and_follows_parameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let before = s.doc.to_json();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "distance1": "count_list", "count1": 4, "spacing_list1": ["gap", "2 * gap"]}),
    );
    let reach = |s: &Session| {
        let st = s.model.state();
        st.bodies.iter().filter_map(|mb| solidcraft_kernel::measure(&mb.body).ok()).map(|m| m.bbox.max.x).fold(f64::NEG_INFINITY, f64::max)
    };
    // Copies at 10, 30 and 40 mm.
    assert_eq!(s.model.state().bodies.len(), 4);
    assert!((reach(&s) - 42.0).abs() < 1e-6, "{}", reach(&s));
    let saved = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(reopened.model.state().bodies.len(), 4);
    run(&mut reopened, "parameters.change", json!({"name": "gap", "expression": "20 mm"}));
    // Now at 20, 60 and 80 mm.
    assert!((reach(&reopened) - 82.0).abs() < 1e-6, "{}", reach(&reopened));
    // In an inch design a bare number inside an expression is inches, for the copies and for the
    // spacing kept for switching back alike.
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "solid.box", json!({"length": "2 mm", "width": "2 mm", "height": "2 mm", "body_name": "Cube"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "distance1": "count_list", "count1": 3, "spacing_list1": ["1 + 0"]}),
    );
    assert!((reach(&s) - 52.8).abs() < 1e-6, "{}", reach(&s));
    let Some(solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Rectangular { spacing1, .. }, .. }) =
        s.doc.features.last().map(|f| &f.kind)
    else {
        panic!("no rectangular pattern");
    };
    assert_eq!(spacing1.as_str(), "25.4 mm");
}

/// The distance type, the extent and Copy at the end are saved, undone and reopened with the
/// design, and the extent follows a parameter; a pattern set by count and spacing saves none of
/// them, so older designs are unchanged.
#[test]
fn rectangular_pattern_extent_saves_reopens_and_follows_parameters() {
    let (_, s) = rectangular_offsets(json!({"dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    let plain = s.doc.to_json();
    for key in ["distance1", "extent1", "copy_at_end1"] {
        assert!(!plain.contains(key), "{key} in {plain}");
    }
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "80 mm"}));
    // Small enough that the copy 5 mm past the last stays a body of its own.
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let before = s.doc.to_json();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": 15, "extent1": "span", "copy_at_end1": true}),
    );
    assert_eq!(s.model.state().bodies.len(), 7);
    let saved = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(reopened.model.state().bodies.len(), 7);
    run(&mut reopened, "parameters.change", json!({"name": "span", "expression": "45 mm"}));
    // 45 mm at 15 mm: copies at 0, 15, 30 and 45, which the spacing divides, so none more.
    assert_eq!(reopened.model.state().bodies.len(), 4);
}

/// A distance type, extent or Copy at the end the pattern can't use is refused with its own
/// message and leaves the design as it was: no extent, a zero or negative extent or spacing, a
/// spacing longer than the extent, more copies than a pattern makes.
#[test]
fn rectangular_pattern_refuses_unusable_extents_atomically() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let cases = [
        (
            json!({"distance1": "pitch", "count1": 3, "spacing1": 10}),
            "`distance1` must be count_spacing, count_extent, spacing_extent, count_list or count_total",
        ),
        (json!({"distance1": 2, "count1": 3, "spacing1": 10}), "`distance1` must be"),
        (json!({"distance1": "spacing_extent", "spacing1": 10, "extent1": 80, "copy_at_end1": "yes"}), "`copy_at_end1` must be true or false"),
        (json!({"distance1": "count_extent", "count1": 3}), "`extent1`"),
        (json!({"distance1": "spacing_extent", "extent1": 80}), "`spacing1`"),
        (json!({"distance1": "count_extent", "count1": 3, "extent1": 0}), "extent must be greater than zero"),
        (json!({"distance1": "count_extent", "count1": 3, "extent1": -20}), "extent must be greater than zero"),
        (json!({"distance1": "count_extent", "count1": 0, "extent1": 20}), "count"),
        (json!({"distance1": "spacing_extent", "spacing1": 0, "extent1": 80}), "spacing must be greater than zero"),
        (json!({"distance1": "spacing_extent", "spacing1": -15, "extent1": 80}), "spacing must be greater than zero"),
        (json!({"distance1": "spacing_extent", "spacing1": 90, "extent1": 80}), "is longer than its extent"),
        (json!({"distance1": "spacing_extent", "spacing1": 50, "extent1": 80, "alignment": "center"}), "is longer than half its extent"),
        (json!({"distance1": "spacing_extent", "spacing1": 0.001, "extent1": 100000}), "pattern count must be"),
        (json!({"distance1": "spacing_extent", "spacing1": 1e-300, "extent1": 1e8}), "pattern count must be"),
        (json!({"distance1": "count_extent", "count1": 3, "extent1": "5 deg"}), "extent1"),
        (json!({"count1": 2, "spacing1": 10, "dir2": [0, 1, 0], "distance2": "spacing_extent", "spacing2": 30, "extent2": 20}), "direction 2"),
        (json!({"distance1": "count_list", "count1": 3}), "`spacing_list1` must list at least one spacing"),
        (json!({"distance1": "count_list", "count1": 3, "spacing_list1": []}), "`spacing_list1` must list at least one spacing"),
        (json!({"distance1": "count_list", "count1": 3, "spacing_list1": 10}), "`spacing_list1` must be a list of spacings"),
        (json!({"distance1": "count_list", "count1": 3, "spacing_list1": [10, true]}), "`spacing_list1` must be a list of spacings"),
        (json!({"distance1": "count_list", "count1": 3, "spacing_list1": [10, " "]}), "`spacing_list1` must be a list of spacings"),
        (json!({"distance1": "count_list", "count1": 3, "spacing_list1": [10, "5 deg"]}), "spacing_list1 spacing 2"),
        (json!({"distance1": "count_list", "count1": 3, "spacing_list1": [10, 0]}), "spacing 2 must be greater than zero"),
        (json!({"distance1": "count_list", "count1": 3, "spacing_list1": [-10]}), "spacing 1 must be greater than zero"),
        (json!({"distance1": "count_list", "spacing_list1": [10]}), "`count1`"),
        (json!({"distance1": "count_list", "count1": 0, "spacing_list1": [10]}), "count"),
        (
            json!({"count1": 2, "spacing1": 10, "dir2": [0, 1, 0], "distance2": "count_list", "count2": 3}),
            "`spacing_list2` must list at least one spacing",
        ),
    ];
    for (mut p, message) in cases {
        p["bodies"] = json!(["Cube"]);
        p["dir1"] = json!([1, 0, 0]);
        let error = s.execute("solid.pattern.rectangular", &p).err().map(|e| e.to_string());
        assert!(error.as_deref().is_some_and(|e| e.contains(message)), "{p}: {error:?}");
        assert_eq!(s.doc.to_json(), before, "{p}");
        assert_eq!(s.undo.len(), undo, "{p}");
    }
}

/// #9088: a spacing of zero, given with more than one copy, put every copy on the original: a
/// rectangular pattern by count and spacing built with only a warning that its copies removed no
/// material, and a path pattern built them all in one place. Both are refused when given, also
/// through a parameter, and leave the design as it was. A negative spacing still runs the other
/// way, and one copy needs no spacing.
#[test]
fn a_pattern_spacing_of_zero_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "0 mm"}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let cases = [
        (json!({"count1": 3, "spacing1": 0}), "`spacing1` must not be zero"),
        (json!({"count1": 3, "spacing1": "0 mm"}), "`spacing1` must not be zero"),
        (json!({"count1": 3, "spacing1": "gap"}), "`spacing1` must not be zero"),
        (json!({"distance1": "count_spacing", "count1": 2, "spacing1": 0}), "`spacing1` must not be zero"),
        (json!({"count1": 2, "spacing1": 20, "dir2": [0, 1, 0], "count2": 2, "spacing2": 0}), "`spacing2` must not be zero"),
    ];
    for (mut p, message) in cases {
        p["bodies"] = json!(["Cube"]);
        p["dir1"] = json!([1, 0, 0]);
        let error = s.execute("solid.pattern.rectangular", &p).err().map(|e| e.to_string());
        assert!(error.as_deref().is_some_and(|e| e.contains(message)), "{p}: {error:?}");
        assert_eq!(s.doc.to_json(), before, "{p}");
        assert_eq!(s.undo.len(), undo, "{p}");
    }
    // One copy needs no spacing, and a negative one runs the other way.
    for spacing in [0, -20] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "count1": if spacing == 0 { 1 } else { 2 }, "spacing1": spacing}),
        );
    }

    let mut s = plate_with_hole();
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for (extra, message) in [
        (json!({"spacing": 0}), "`spacing` must not be zero"),
        (json!({"spacing": "0 mm"}), "`spacing` must not be zero"),
        (json!({"distance": 0}), "`distance` must not be zero"),
    ] {
        let mut p = json!({"features": ["Hole1"], "path_sketch": "Path", "path": ["l1"], "count": 3});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let error = s.execute("solid.pattern.path", &p).err().map(|e| e.to_string());
        assert!(error.as_deref().is_some_and(|e| e.contains(message)), "{p}: {error:?}");
        assert_eq!(s.doc.to_json(), before, "{p}");
        assert_eq!(s.undo.len(), undo, "{p}");
    }
    run(&mut s, "solid.pattern.path", json!({"features": ["Hole1"], "path_sketch": "Path", "path": ["l1"], "count": 1, "spacing": 0}));
}

/// A construction axis picked in the dialog comes as its name (#2885): the copies turn about it,
/// and follow it when it is edited.
#[test]
fn circular_pattern_about_a_construction_axis_follows_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [40, 0, 0], "body_name": "Cube"}));
    let axis = |x: f64| json!({"a": {"point": [x, 0, 0]}, "b": {"point": [x, 0, 10]}, "name": "Axis1"});
    run(&mut s, "construct.axis.two_points", axis(30.0));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cube"], "axis": "Axis1", "count": 4}));
    // The x and y extent of the four cubes.
    let span = |s: &Session| {
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 4);
        let mut out = [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY];
        for b in st.bodies.iter().filter_map(|mb| solidcraft_kernel::measure(&mb.body).ok()).map(|m| m.bbox) {
            out = [out[0].min(b.min.x), out[1].max(b.max.x), out[2].min(b.min.y), out[3].max(b.max.y)];
        }
        out
    };
    // About x = 30: the cube at x 40…42 also lands at 18…20, and at y ±(10…12).
    for (got, want) in span(&s).into_iter().zip([18.0, 42.0, -12.0, 12.0]) {
        assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    }
    run(&mut s, "timeline.redefine", json!({"feature": "Axis1", "command": "construct.axis.two_points", "params": axis(35.0)}));
    for (got, want) in span(&s).into_iter().zip([28.0, 42.0, -7.0, 7.0]) {
        assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    }
}

#[test]
fn patterns_of_components_place_occurrences() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Peg"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Peg"], "dir1": [0, 0, 1], "count1": 3, "spacing1": 20}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(2), "{r}");
    assert!(r.get("feature").and_then(|v| v.as_u64()).is_some(), "component pattern records a Pattern feature: {r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 3, "{m}");
    let zs: Vec<f64> = m["bodies"].as_array().unwrap().iter().filter_map(|b| b["bbox"]["min"][2].as_f64()).collect();
    for z in [0.0, 20.0, 40.0] {
        assert!(zs.iter().any(|x| (x - z).abs() < 1e-6), "{zs:?}");
    }
    assert!(s.execute("solid.pattern.circular", &json!({"components": ["Nope"], "axis": "Z", "count": 2})).is_err());
}

/// A component inside a subassembly that is turned in the design is patterned along the
/// direction given, in the design's axes: its copies are not laid out along the subassembly's
/// own turned axes instead.
#[test]
fn a_pattern_of_a_component_in_a_turned_subassembly_follows_the_designs_axes() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    let sub = s.doc.occurrences.iter().find(|o| o.name == "Sub:1").map(|o| o.id).unwrap();
    // Sub turned a quarter turn about Z and moved 100 mm along X.
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": sub, "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    run(&mut s, "component.create", json!({"name": "Peg"}));
    // A 10 mm cube at Peg's origin: in the world it spans x 90..100, y 0..10.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Peg"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 50}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(2), "{r}");
    let mut corners: Vec<[f64; 2]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let min = b.mesh().bounds().min;
            [min.x, min.y]
        })
        .collect();
    corners.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let want = [[90.0, 0.0], [140.0, 0.0], [190.0, 0.0]];
    assert_eq!(corners.len(), want.len(), "{corners:?}");
    for (got, want) in corners.iter().zip(want) {
        assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "copies at {corners:?}, want {want:?}");
    }
}

/// #12116: a Pattern of a component keeps its count expression, so changing the parameter
/// adds or removes placements the way a body or feature pattern does. Survivors keep their ids.
#[test]
fn component_pattern_follows_its_count_parameter() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "component.create", json!({"name": "Unit"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Unit"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(1), "{r}");
    let first_copy = r["occurrences"][0].as_u64().expect("copy id");
    let names = |s: &Session| -> Vec<String> { s.doc.occurrences.iter().filter(|o| o.component != 0).map(|o| o.name.clone()).collect() };
    assert_eq!(names(&s), ["Unit:1", "Unit:2"], "{:?}", names(&s));

    let change = run(&mut s, "parameters.change", json!({"name": "n", "expression": "4"}));
    assert!(change["recomputed"].as_u64().unwrap_or(0) >= 1, "pattern must rebuild: {change}");
    assert_eq!(names(&s), ["Unit:1", "Unit:2", "Unit:3", "Unit:4"], "{:?}", names(&s));
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_copy), "survivor keeps its id");
    // The box is centred on each placement: centres at 0, 30, 60, 90 (bbox min is 5 mm left).
    let xs: Vec<f64> = run(&mut s, "inspect.measure", json!({}))["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| {
            let lo = b["bbox"]["min"][0].as_f64()?;
            let hi = b["bbox"]["max"][0].as_f64()?;
            Some((lo + hi) / 2.0)
        })
        .collect();
    for x in [0.0_f64, 30.0, 60.0, 90.0] {
        assert!(xs.iter().any(|v| (v - x).abs() < 1e-6), "want centre x={x} in {xs:?}");
    }

    let shrink = run(&mut s, "parameters.change", json!({"name": "n", "expression": "2"}));
    assert!(shrink["recomputed"].as_u64().unwrap_or(0) >= 1, "{shrink}");
    assert_eq!(names(&s), ["Unit:1", "Unit:2"], "{:?}", names(&s));
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_copy), "survivor keeps its id after shrink");

    run(&mut s, "parameters.change", json!({"name": "n", "expression": "4"}));
    assert_eq!(names(&s).len(), 4, "{:?}", names(&s));
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_copy), "survivor keeps its id after grow again");

    // #22942: the pattern is still a feature that follows its count after save and reload.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(names(&reopened), names(&s));
    run(&mut reopened, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(names(&reopened), ["Unit:1", "Unit:2", "Unit:3"], "{:?}", names(&reopened));
}

/// A component made of one box, placed once at the root.
fn placed_box_component(s: &mut Session, name: &str) {
    run(s, "component.create", json!({"name": name}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"}));
    run(s, "component.activate", json!({"component": "root"}));
}

fn placements_of(s: &Session, name: &str) -> usize {
    let Some(id) = s.doc.components.iter().find(|c| c.name == name).map(|c| c.id) else { return 0 };
    s.doc.occurrences.iter().filter(|o| o.component == id).count()
}

/// Deleting the component a Pattern of components copies takes the pattern with it, and a
/// pattern made afterwards places its copies. Before, the pattern stayed in the timeline
/// placing nothing, and every later pattern of components placed no copy, with no error.
#[test]
fn deleting_a_patterned_component_takes_its_pattern_and_later_patterns_still_place() {
    let mut s = Session::default();
    placed_box_component(&mut s, "Screw");
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Screw"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}));
    let pattern = r["feature"].as_u64().expect("pattern feature");
    assert_eq!(placements_of(&s, "Screw"), 3);

    run(&mut s, "component.delete", json!({"component": "Screw"}));
    assert!(s.doc.feature(pattern).is_none(), "the pattern of the deleted component stays in the timeline");

    placed_box_component(&mut s, "Nut");
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Nut"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(placements_of(&s, "Nut"), 2);
}

/// A design saved with a Pattern of components whose component is gone (as deleting it left
/// one before) still places the copies of a pattern made after it.
#[test]
fn a_saved_pattern_of_a_gone_component_does_not_stop_later_patterns() {
    let mut s = Session::default();
    placed_box_component(&mut s, "Screw");
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Screw"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}));
    let pattern = r["feature"].as_u64().expect("pattern feature");
    // The component and its placements go, the pattern stays, as a deletion left them before.
    let mut doc = (*s.doc).clone();
    let screw = doc.components.iter().find(|c| c.name == "Screw").map(|c| c.id).expect("component");
    let placed: std::collections::BTreeSet<u64> = doc.occurrences.iter().filter(|o| o.component == screw).map(|o| o.id).collect();
    doc.remove_occurrences(&placed);
    doc.features.retain(|f| f.component != screw);
    doc.components.retain(|c| c.id != screw);
    assert!(doc.feature(pattern).is_some());

    let mut s = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).expect("saved design"));
    placed_box_component(&mut s, "Nut");
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Nut"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(placements_of(&s, "Nut"), 2);
}

fn pattern_copies(doc: &solidcraft_doc::Document, pattern: u64) -> Vec<u64> {
    match doc.feature(pattern).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { occurrences, .. }) => occurrences.clone(),
        _ => Vec::new(),
    }
}

/// Opens a design saved with a Pattern of components [Screw, Washer] of `count` whose Screw was
/// deleted, as deleting it left the pattern before (still naming Screw and its copies), then
/// refreshes three times. The Washer keeps the copies it had, with their ids, the pattern names
/// only the Washer, and no copy is added or left outside the pattern.
fn an_old_pattern_of_a_gone_and_a_kept_component_stays_put(count: usize) {
    let mut s = Session::default();
    placed_box_component(&mut s, "Screw");
    placed_box_component(&mut s, "Washer");
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Screw", "Washer"], "dir1": [1, 0, 0], "count1": count, "spacing1": 30}));
    let pattern = r["feature"].as_u64().expect("pattern feature");
    let mut doc = (*s.doc).clone();
    let id_of = |name: &str| doc.components.iter().find(|c| c.name == name).map(|c| c.id).expect("component");
    let (screw, washer) = (id_of("Screw"), id_of("Washer"));
    let component_of = |id: u64| doc.occurrences.iter().find(|o| o.id == id).map(|o| o.component);
    let washer_copies: Vec<u64> = pattern_copies(&doc, pattern).into_iter().filter(|id| component_of(*id) == Some(washer)).collect();
    let copies = count - 1;
    assert_eq!(washer_copies.len(), copies);
    assert_eq!(pattern_copies(&doc, pattern).len(), 2 * copies);
    let placed: std::collections::BTreeSet<u64> = doc.occurrences.iter().filter(|o| o.component == screw).map(|o| o.id).collect();
    doc.remove_occurrences(&placed);
    doc.features.retain(|f| f.component != screw);
    doc.components.retain(|c| c.id != screw);

    let mut s = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).expect("saved design"));
    for refresh in 1..=3 {
        s.refresh();
        assert_eq!(pattern_copies(&s.doc, pattern), washer_copies, "refresh {refresh}");
        assert_eq!(s.doc.occurrences.len(), copies + 1, "refresh {refresh}");
    }
    match s.doc.feature(pattern).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { components, .. }) => assert_eq!(components, &[washer]),
        other => panic!("the pattern must stay: {other:?}"),
    }
}

/// Two copies per component: before, the Washer's copies got new ids on every refresh.
#[test]
fn an_old_pattern_of_three_with_a_gone_component_keeps_the_other_copies() {
    an_old_pattern_of_a_gone_and_a_kept_component_stays_put(3);
}

/// One copy per component: before, the Washer's copy was left outside the pattern and another
/// was added on every refresh.
#[test]
fn an_old_pattern_of_two_with_a_gone_component_keeps_the_other_copy() {
    an_old_pattern_of_a_gone_and_a_kept_component_stays_put(2);
}

/// Three copies per component: before, both happened.
#[test]
fn an_old_pattern_of_four_with_a_gone_component_keeps_the_other_copies() {
    an_old_pattern_of_a_gone_and_a_kept_component_stays_put(4);
}

/// A Pattern of two components keeps patterning the one left when the other is deleted, and
/// still follows its count.
#[test]
fn deleting_one_of_two_patterned_components_keeps_the_pattern_of_the_other() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    placed_box_component(&mut s, "Screw");
    placed_box_component(&mut s, "Washer");
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Screw", "Washer"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30}));
    let pattern = r["feature"].as_u64().expect("pattern feature");
    assert_eq!((placements_of(&s, "Screw"), placements_of(&s, "Washer")), (2, 2));

    run(&mut s, "component.delete", json!({"component": "Screw"}));
    let washer = s.doc.components.iter().find(|c| c.name == "Washer").map(|c| c.id).expect("washer");
    match s.doc.feature(pattern).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { components, occurrences, .. }) => {
            assert_eq!(components, &[washer]);
            assert_eq!(occurrences.len(), 1);
        }
        other => panic!("the pattern must stay: {other:?}"),
    }
    assert_eq!(placements_of(&s, "Washer"), 2);
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(placements_of(&s, "Washer"), 3);
}

#[test]
fn inactive_component_patterns_keep_their_occurrences_and_joints() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "name": "Base"}));
    run(&mut s, "component.create", json!({"name": "Unit"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pattern_params = json!({"components": ["Unit"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30});
    let pattern = run(&mut s, "solid.pattern.rectangular", pattern_params.clone());
    let feature = pattern["feature"].as_u64().expect("pattern feature");
    let copy = pattern["occurrences"][0].as_u64().expect("copy");
    let made_joint = run(&mut s, "joint.as_built", json!({"type": "rigid", "a": 0, "b": copy}));
    let joint_id = made_joint["joint"].as_u64().expect("joint");
    let joints = s.doc.assembly.joints.clone();
    let marker = s.doc.feature_index(feature).expect("pattern position");
    let shown = |s: &mut Session, expected| {
        assert_eq!(s.occurrence_placement(&[copy]).is_ok(), expected);
        let children = s.occurrence_children(&[]).expect("active root children");
        assert_eq!(children.len(), if expected { 2 } else { 1 });
        assert_eq!(children.iter().any(|child| child.occurrence == copy), expected);
        let measured = run(s, "inspect.measure", json!({}));
        assert_eq!(measured["body_count"], if expected { 3 } else { 2 });
        let mass = s.mass_properties().expect("active assembly mass");
        assert_eq!(mass.occurrences.iter().any(|row| row.occurrence == copy), expected);
        let solved = run(s, "joint.solve", json!({}));
        assert_eq!(solved["errors"], json!([]));
        let dof = solved["dof"].as_array().expect("degrees of freedom");
        assert_eq!(dof.iter().any(|entry| entry["occurrence"] == copy), expected);
    };

    // A saved rollback still contains, but does not place or solve, the Pattern's copies.
    s.visibility.shown_component_origins.push(vec![copy]);
    run(&mut s, "timeline.roll_to", json!({"position": marker}));
    shown(&mut s, false);
    assert_eq!(s.doc.assembly.joints, joints);
    assert_eq!(s.visibility.shown_component_origins, vec![vec![copy]]);
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("rolled-back design"));
    shown(&mut s, false);
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    shown(&mut s, true);
    assert_eq!(s.doc.assembly.joints, joints);

    // Edit Feature rolls the scratch design behind the later pattern while building the edit.
    run(&mut s, "timeline.redefine", json!({"feature": "Base", "command": "solid.box", "params": {"length":9, "width":8, "height":8}}));
    shown(&mut s, true);
    assert_eq!(s.doc.assembly.joints, joints);

    let mut larger = pattern_params.clone();
    larger["count1"] = json!(3);
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "solid.pattern.rectangular", "params": larger}));
    assert!(s.occurrence_placement(&[copy]).is_ok());
    assert_eq!(s.doc.assembly.joints, joints);
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], 4);

    let extra_copy = s.doc.active_occurrences().last().expect("new copy").id;
    assert_ne!(extra_copy, copy);
    let extra = run(&mut s, "joint.as_built", json!({"type": "rigid", "a": 0, "b": extra_copy}));
    assert!(extra["joint"].is_number());
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "solid.pattern.rectangular", "params": pattern_params}));
    assert!(!s.doc.occurrences.iter().any(|o| o.id == extra_copy));
    assert_eq!(s.doc.assembly.joints, joints);
    shown(&mut s, true);

    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
    shown(&mut s, false);
    assert_eq!(s.doc.assembly.joints, joints);
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
    assert!(s.occurrence_placement(&[copy]).is_ok());
    assert_eq!(s.doc.assembly.joints, joints);
    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));

    // Deleting the inactive feature really removes its placements and their references.
    run(&mut s, "timeline.delete", json!({"feature": feature}));
    assert!(!s.doc.occurrences.iter().any(|o| o.id == copy));
    assert!(!s.doc.assembly.joints.iter().any(|joint| joint.id == joint_id));
    shown(&mut s, false);
}

#[test]
fn an_inactive_pattern_does_not_drive_an_active_joints_reported_value() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Unit", "grounded": false}));
    let seed = s.doc.occurrences.first().expect("seed occurrence").id;
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Unit"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    let copy = pattern["occurrences"][0].as_u64().expect("copy");
    let driver = run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": copy}))["joint"].as_u64().expect("driver");
    let follower = run(&mut s, "joint.as_built", json!({"type": "slider", "a": 0, "b": seed}))["joint"].as_u64().expect("follower");
    run(&mut s, "joint.motion_link", json!({"a": driver, "b": follower, "ratio": 1, "offset": 7}));
    let check = |s: &mut Session, expected: f64| {
        let listed = run(s, "joint.list", json!({}));
        let row = listed["joints"].as_array().unwrap().iter().find(|row| row["id"] == follower).expect("listed follower");
        assert_eq!(row["values"][0]["value"], expected);
        let inspected = run(s, "joint.inspect", json!({"joint": follower}));
        assert_eq!(inspected["joints"][0]["values"][0]["value"], expected);
    };
    check(&mut s, 7.0);
    run(&mut s, "timeline.suppress", json!({"feature": pattern["feature"], "suppressed": true}));
    check(&mut s, 0.0);
    let target = solidcraft_doc::joints::Reach {
        occurrence: seed,
        point: cad_values::Vec3::ZERO,
        to: cad_values::Vec3::new(0.0, 0.0, 3.0),
        axis: None,
        joints: None,
        path: Vec::new(),
        scope: Default::default(),
    };
    let reached = solidcraft_doc::joints::reach(&s.doc, &s.model.state(), &target).unwrap();
    assert_eq!(reached.values.keys().copied().collect::<Vec<_>>(), [follower]);
    run(&mut s, "timeline.suppress", json!({"feature": pattern["feature"], "suppressed": false}));
    check(&mut s, 7.0);

    // Replacing the dormant link preserves the active slider's solved position, even though
    // the old link would have driven it to 7 mm if its pattern were active.
    run(&mut s, "timeline.suppress", json!({"feature": pattern["feature"], "suppressed": true}));
    run(&mut s, "component.create", json!({"name": "Rotor", "activate": false, "grounded": false}));
    let spin = run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Rotor"}))["joint"].as_u64().expect("revolute driver");
    let before = s.occurrence_placement(&[seed]).unwrap().world;
    run(&mut s, "joint.screw", json!({"a": spin, "b": follower, "link": 0, "pitch": 2}));
    check(&mut s, 0.0);
    assert_eq!(s.occurrence_placement(&[seed]).unwrap().world, before);
}

/// Component-pattern copies inherit their seed occurrence's constraint and DOF rather than
/// reporting `dof: 6` across rectangular, circular, and path patterns (#22213).
#[test]
fn component_pattern_copies_inherit_seed_dof_and_anchor_downstream_joints() {
    let dof_map = |s: &mut Session| -> std::collections::BTreeMap<u64, u64> {
        run(s, "joint.list", json!({}))["dof"]
            .as_array()
            .expect("dof array")
            .iter()
            .map(|e| (e["occurrence"].as_u64().expect("occ"), e["dof"].as_u64().expect("dof")))
            .collect()
    };

    // 1. Grounded seed + rectangular, circular, and path patterns: all copies report dof 0.
    for kind in ["rectangular", "circular", "path"] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Pin", "activate": true}));
        run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let seed = s.doc.occurrences[0].id;
        let pattern = match kind {
            "rectangular" => run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15})),
            "circular" => run(&mut s, "solid.pattern.circular", json!({"components": ["Pin"], "axis": "Z", "count": 3})),
            _ => {
                let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().expect("sketch");
                run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.pattern.path", json!({"components": ["Pin"], "path_sketch": sk, "path": ["l1"], "count": 3, "distance": 30}))
            }
        };
        let copies: Vec<u64> = pattern["occurrences"].as_array().expect("copies").iter().map(|v| v.as_u64().expect("copy id")).collect();
        assert_eq!(copies.len(), 2, "{kind}");
        let dofs = dof_map(&mut s);
        assert_eq!(dofs.get(&seed), Some(&0), "{kind} seed");
        for copy in &copies {
            assert_eq!(dofs.get(copy), Some(&0), "{kind} copy {copy}");
        }
        let free = run(&mut s, "joint.list", json!({"dof_free_only": true}));
        assert_eq!(free["dof"].as_array().expect("free dof").len(), 0, "{kind} dof_free_only");
    }

    // 2. Seed on a slider joint (dof 1): copies inherit dof 1, and a part joined to a copy
    //    is anchored (not a floating chain).
    let mut s = Session::default();
    let base = run(&mut s, "component.create", json!({"name": "Base", "activate": true}))["occurrence"].as_u64().expect("base");
    run(&mut s, "solid.box", json!({"length": 50, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "activate": true}))["occurrence"].as_u64().expect("pin");
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.as_built", json!({"a": base, "b": pin, "type": "slider", "at": {"occurrence": base, "point": [0, 0, 10], "z": [0, 0, 1]}}));
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15}));
    let copy1 = pattern["occurrences"][0].as_u64().expect("copy1");
    let copy2 = pattern["occurrences"][1].as_u64().expect("copy2");
    let cap = run(&mut s, "component.create", json!({"name": "Cap", "activate": true}))["occurrence"].as_u64().expect("cap");
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 4}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.as_built", json!({"a": copy1, "b": cap, "type": "rigid", "at": {"occurrence": copy1, "point": [15, 0, 10], "z": [0, 0, 1]}}));
    let listed = run(&mut s, "joint.list", json!({}));
    assert_eq!(listed["floating"], json!([]), "joint on pattern copy should not float");
    assert_eq!(listed["conflicts"], json!([]));
    assert_eq!(listed["errors"], json!([]));
    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&base), Some(&0));
    assert_eq!(dofs.get(&pin), Some(&1));
    assert_eq!(dofs.get(&copy1), Some(&1));
    assert_eq!(dofs.get(&copy2), Some(&1));
    assert_eq!(dofs.get(&cap), Some(&1));

    // 3. Unconstrained seed (grounded: false, no joints): seed and copies stay dof 6.
    let mut s = Session::default();
    let free_seed =
        run(&mut s, "component.create", json!({"name": "Loose", "activate": true, "grounded": false}))["occurrence"].as_u64().expect("loose");
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Loose"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15}));
    let free_copy = pattern["occurrences"][0].as_u64().expect("free copy");
    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&free_seed), Some(&6));
    assert_eq!(dofs.get(&free_copy), Some(&6));

    // 4. Loop closure moving a sub-assembly refreshes its pattern copies, downstream joints,
    //    and downstream DOFs.
    let mut s = Session::default();
    let base = run(&mut s, "component.create", json!({"name": "Base", "activate": true}))["occurrence"].as_u64().expect("base");
    run(&mut s, "solid.box", json!({"length": 50, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sub_res = run(&mut s, "component.create", json!({"name": "Sub", "activate": true, "grounded": false}));
    let sub_comp = sub_res["component"].as_u64().expect("sub comp");
    let sub_occ = sub_res["occurrence"].as_u64().expect("sub occ");
    run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10}));
    let pin_occ = run(&mut s, "component.create", json!({"name": "Pin", "parent": sub_comp, "activate": true, "grounded": false}))["occurrence"]
        .as_u64()
        .expect("pin occ");
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10}));
    run(&mut s, "component.activate", json!({"component": sub_comp}));
    run(
        &mut s,
        "joint.as_built",
        json!({"a": sub_occ, "b": pin_occ, "type": "rigid", "at": {"occurrence": sub_occ, "point": [0, 0, 10], "z": [0, 0, 1]}}),
    );
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15}));
    let copy_occ = pattern["occurrences"][0].as_u64().expect("copy occ");
    run(&mut s, "component.activate", json!({"component": "root"}));
    let cap_occ =
        run(&mut s, "component.create", json!({"name": "Cap", "activate": true, "grounded": false}))["occurrence"].as_u64().expect("cap occ");
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 4}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.as_built",
        json!({"a": copy_occ, "b": cap_occ, "type": "rigid", "at": {"occurrence": copy_occ, "point": [15, 0, 10], "z": [0, 0, 1]}}),
    );
    run(
        &mut s,
        "joint.as_built",
        json!({"a": base, "b": sub_occ, "type": "slider", "at": {"occurrence": base, "point": [0, 0, 10], "z": [0, 0, 1]}}),
    );
    // Closing rigid joint with offset 10 forces the slider from 0 to 10 mm and reduces DOF to 0.
    let closing = run(
        &mut s,
        "joint.as_built",
        json!({"a": base, "b": sub_occ, "type": "rigid", "at": {"occurrence": base, "point": [0, 0, 10], "z": [0, 0, 1]}}),
    )["joint"]
        .as_u64()
        .expect("closing joint");
    run(&mut s, "joint.edit", json!({"joint": closing, "offset": 10}));
    let listed = run(&mut s, "joint.list", json!({}));
    assert_eq!(listed["conflicts"], json!([]));
    assert_eq!(listed["errors"], json!([]));
    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&sub_occ), Some(&0));
    assert_eq!(dofs.get(&pin_occ), Some(&0));
    assert_eq!(dofs.get(&copy_occ), Some(&0));
    assert_eq!(dofs.get(&cap_occ), Some(&0));
    let sub_z = s.occurrence_placement(&[sub_occ]).expect("sub placement").world[3][2];
    let copy_z = s.occurrence_placement(&[sub_occ, copy_occ]).expect("copy placement").world[3][2];
    let cap_z = s.occurrence_placement(&[cap_occ]).expect("cap placement").world[3][2];
    assert!((sub_z - 10.0).abs() < 1e-6, "loop closure should move sub: {sub_z}");
    assert!((copy_z - 10.0).abs() < 1e-6, "copy should follow loop-closed parent: {copy_z}");
    assert!((cap_z - 10.0).abs() < 1e-6, "downstream cap should follow refreshed copy: {cap_z}");

    // 5. A pattern copy contained inside a joint-dependent descendant (`cap_occ`) also refreshes
    //    after loop closure, and a second descendant with its own local parallel-slider loop keeps
    //    its independently measured DOF (1) instead of having the seed's -1 delta subtracted again.
    let cap_comp = s.doc.occurrences.iter().find(|o| o.id == cap_occ).expect("cap occ").component;
    let nested_pin =
        run(&mut s, "component.create", json!({"name": "NestedPin", "parent": cap_comp, "activate": true, "grounded": false}))["occurrence"]
            .as_u64()
            .expect("nested pin");
    run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 5}));
    run(&mut s, "component.activate", json!({"component": cap_comp}));
    run(
        &mut s,
        "joint.as_built",
        json!({"a": cap_occ, "b": nested_pin, "type": "rigid", "at": {"occurrence": cap_occ, "point": [0, 0, 10], "z": [0, 0, 1]}}),
    );
    let nested_pattern =
        run(&mut s, "solid.pattern.rectangular", json!({"components": ["NestedPin"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 8}));
    let nested_copy = nested_pattern["occurrences"][0].as_u64().expect("nested copy");
    run(&mut s, "component.activate", json!({"component": "root"}));
    let slider_cap = run(&mut s, "component.create", json!({"name": "SliderCap", "activate": true, "grounded": false}))["occurrence"]
        .as_u64()
        .expect("slider cap");
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 4}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.as_built",
        json!({"a": copy_occ, "b": slider_cap, "type": "slider", "at": {"occurrence": copy_occ, "point": [15, 0, 10], "z": [0, 0, 1]}}),
    );
    run(
        &mut s,
        "joint.as_built",
        json!({"a": copy_occ, "b": slider_cap, "type": "slider", "at": {"occurrence": copy_occ, "point": [15, 3, 10], "z": [0, 0, 1]}}),
    );
    // Re-trigger loop closure with a new offset (15 mm) and verify nested_copy & slider_cap.
    run(&mut s, "joint.edit", json!({"joint": closing, "offset": 15}));
    let dofs = dof_map(&mut s);
    assert_eq!(dofs.get(&nested_pin), Some(&0));
    assert_eq!(dofs.get(&nested_copy), Some(&0));
    assert_eq!(dofs.get(&slider_cap), Some(&1), "independently measured local loop keeps 1 DOF");
    let nested_z = s.occurrence_placement(&[cap_occ, nested_copy]).expect("nested copy placement").world[3][2];
    assert!((nested_z - 15.0).abs() < 1e-6, "nested copy inside downstream cap should follow loop closure: {nested_z}");
}

/// A component pattern's copies placed again on a rebuild read the spacing as the first copies
/// were placed (#8523): in an inch design `1 + 0` is 1 in, before and after the count changes.
#[test]
fn component_pattern_copies_keep_the_design_unit_when_the_count_changes() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "component.create", json!({"name": "Unit"}));
    run(&mut s, "solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "10 mm", "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Unit"], "dir1": [1, 0, 0], "count1": "n", "spacing1": "1 + 0"}));
    let xs = |s: &Session| -> Vec<f64> {
        let mut xs: Vec<f64> = s.doc.occurrences.iter().filter(|o| o.component != 0).map(|o| o.transform[3][0]).collect();
        xs.sort_by(f64::total_cmp);
        xs
    };
    let placed = xs(&s);
    assert!(placed.len() == 2 && (placed[1] - placed[0] - 25.4).abs() < 1e-9, "{placed:?}");
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    let placed = xs(&s);
    assert_eq!(placed.len(), 3, "{placed:?}");
    for (i, x) in placed.iter().enumerate() {
        assert!((x - placed[0] - 25.4 * i as f64).abs() < 1e-9, "{placed:?}");
    }
}

/// A component inside a subassembly moved 50 mm along X, patterned from the root along an L-shaped
/// path. The copies are measured from where the part sits on the path (50 mm along it), not from
/// where it sits inside the subassembly (the path's start), so the third copy turns the corner.
#[test]
fn a_path_pattern_of_a_component_in_a_moved_subassembly_measures_from_where_it_sits() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    let sub = s.doc.occurrences.iter().find(|o| o.name == "Sub:1").map(|o| o.id).unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": sub, "translate": [50, 0, 0], "capture": true, "move_grounded": true}));
    run(&mut s, "component.create", json!({"name": "Peg"}));
    // A 10 mm cube at Peg's origin: in the world its corner is at (50, 0).
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [100, 200]]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "solid.pattern.path", json!({"components": ["Peg"], "path_sketch": sk, "path": ["l1", "l2"], "count": 3, "spacing": 50}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(2), "{r}");
    let mut corners: Vec<[f64; 2]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let min = b.mesh().bounds().min;
            [min.x, min.y]
        })
        .collect();
    corners.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    // Measured from 50 mm along the path: the copies sit at 100 mm (the corner) and 150 mm
    // (50 mm up the second line), so they move by (50, 0) and (50, 50).
    let want = [[50.0, 0.0], [100.0, 0.0], [100.0, 50.0]];
    assert_eq!(corners.len(), want.len(), "{corners:?}");
    for (got, want) in corners.iter().zip(want) {
        assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "copies at {corners:?}, want {want:?}");
    }
}

/// #4763: a body of a component moved 60 mm along X, patterned from the root. The copy goes
/// where the pattern puts the body as it is shown (beside it), not where the body sits before
/// its component is placed (x 10, near the origin).
#[test]
fn patterns_of_a_body_in_a_moved_component_follow_its_placement() {
    for (kind, params, want) in [
        ("solid.pattern.path", json!({"bodies": ["Pin"], "path_sketch": "Path", "path": ["l1"], "count": 2, "spacing": 10}), [70.0, 0.0]),
        ("solid.pattern.rectangular", json!({"bodies": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10}), [70.0, 0.0]),
        ("solid.pattern.circular", json!({"bodies": ["Pin"], "axis": "Z", "count": 2, "angle": "90 deg"}), [-4.0, 60.0]),
    ] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Screw"}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Pin"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        // The first part is grounded when it is made; this one is moved.
        run(&mut s, "occurrence.ground", json!({"occurrence": 2, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": 2, "translate": [60, 0, 0]}));
        run(&mut s, kind, params);
        let m = run(&mut s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        let at = |name: &str| {
            let b = bodies.iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{kind}: no `{name}` in {m}"));
            [b["bbox"]["min"][0].as_f64().unwrap(), b["bbox"]["min"][1].as_f64().unwrap()]
        };
        assert!((at("Pin")[0] - 60.0).abs() < 1e-6, "{kind}: the source stays at x 60");
        let copy = at("Pin (2)");
        assert!((copy[0] - want[0]).abs() < 1e-6 && (copy[1] - want[1]).abs() < 1e-6, "{kind}: the copy is at {copy:?}, want {want:?}");
    }
}

#[test]
fn even_path_pattern_measures_the_arc_before_skipping_a_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [19, -1, 0], "body_name": "Tab"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "sweep": 90, "id": "a1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pattern.path", json!({"bodies":["Tab"], "path_sketch":"Arc", "path":["a1"], "count":3, "even_spacing":true, "skip":[2]}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2);
    let b = bodies.iter().find(|b| b["name"] != "Tab").unwrap();
    assert!((b["bbox"]["min"][1].as_f64().unwrap() - 19.).abs() < 1e-6, "{b}");
}

#[test]
fn path_pattern_orientation_follows_the_path() {
    let width_of_copy = |orient: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 2, "width": 4, "height": 2, "corner": [19, -2, 0], "body_name": "Tab"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "sweep": 90, "id": "a1"}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.pattern.path",
            json!({"bodies": ["Tab"], "path_sketch": "Arc", "path": ["a1"], "count": 2, "distance": "pi * 10", "orientation": orient}),
        );
        let m = run(&mut s, "inspect.measure", json!({}));
        let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] != "Tab").unwrap().clone();
        let (lo, hi) = (b["bbox"]["min"].clone(), b["bbox"]["max"].clone());
        // The copy sits at the arc's end (0, 20).
        assert!(((lo[1].as_f64().unwrap() + hi[1].as_f64().unwrap()) / 2.0 - 20.0).abs() < 1e-6, "{b}");
        hi[0].as_f64().unwrap() - lo[0].as_f64().unwrap()
    };
    assert!((width_of_copy("identical") - 2.0).abs() < 1e-6);
    assert!((width_of_copy("path") - 4.0).abs() < 1e-6);
}

/// The centres of mass of the bodies other than `original`, in the order they were made.
fn copy_centres(s: &mut Session, original: &str) -> Vec<[f64; 3]> {
    let m = run(s, "inspect.measure", json!({}));
    let centre = |b: &Value| [0, 1, 2].map(|i| b["center_of_mass"][i].as_f64().unwrap_or(f64::NAN));
    m["bodies"].as_array().into_iter().flatten().filter(|b| b["name"] != original).map(centre).collect()
}

fn assert_centres(got: &[[f64; 3]], want: &[[f64; 3]], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: {got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-3), "{what}: a copy is at {g:?}, want {w:?} (all: {got:?})");
    }
}

/// A ball on a half circle (radius 20 about the origin, from (20, 0) through (0, 20) to
/// (−20, 0); 20π mm long), `out` mm outward from the circle at 45°.
fn ball_on_half_circle(out: f64) -> Session {
    let mut s = Session::default();
    let at = 20.0 + out;
    run(
        &mut s,
        "solid.sphere",
        json!({"radius": 1, "center": [format!("{at} * cos(45 deg)"), format!("{at} * sin(45 deg)"), 0], "body_name": "Ball"}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "sweep": 180, "id": "a1"}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The point at `deg` on the circle of radius `r` about the origin.
fn on_circle(r: f64, deg: f64) -> [f64; 3] {
    let a = deg.to_radians();
    [r * a.det_cos(), r * a.det_sin(), 0.0]
}

/// #6054: the start point says where along the path the original sits (a distance, or a fraction
/// of the path's length), and the copies are measured on from there. The ball sits on the half
/// circle at 45° (5π mm along it); copies 5π apart go to 90° and 135°.
#[test]
fn path_pattern_start_point_measures_the_copies_from_the_original() {
    let pattern = |extra: Value| {
        let mut s = ball_on_half_circle(0.0);
        let mut p = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": "5 * pi"});
        if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
            p.extend(extra);
        }
        run(&mut s, "solid.pattern.path", p);
        copy_centres(&mut s, "Ball")
    };
    let on_path = [on_circle(20.0, 90.0), on_circle(20.0, 135.0)];
    assert_centres(&pattern(json!({"start": "5 * pi"})), &on_path, "start as a distance");
    assert_centres(&pattern(json!({"start_fraction": 0.25})), &on_path, "start as a fraction");
    // No start point: the ball sits on the half circle at 45° (5π mm along it), so the copies
    // are measured from there and stay on the circle (#22097).
    let ball = on_circle(20.0, 45.0);
    let moved = |deg: f64| {
        let (a, b) = (on_circle(20.0, deg), on_circle(20.0, 0.0));
        [ball[0] + a[0] - b[0], ball[1] + a[1] - b[1], 0.0]
    };
    assert_centres(&pattern(json!({})), &on_path, "no start point");
    // A pattern saved before `from_seed` is still measured from the path's start, so those
    // copies leave the circle.
    let mut saved = ball_on_half_circle(0.0);
    run(&mut saved, "solid.pattern.path", json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": "5 * pi"}));
    let mut doc = (*saved.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Path { from_seed, .. }, .. } = &mut f.kind {
            assert!(*from_seed, "a pattern made now measures from the bodies");
            *from_seed = false;
        }
    }
    saved.doc = std::sync::Arc::new(doc);
    saved.refresh();
    assert_centres(&copy_centres(&mut saved, "Ball"), &[moved(45.0), moved(90.0)], "saved before from_seed");
    // Flipped, the path runs from (−20, 0): three quarters of it from there is the 45° point
    // again, and the copies go on toward (20, 0).
    let flipped = pattern(json!({"start_fraction": 0.75, "flip": true, "count": 2}));
    assert_centres(&flipped, &[on_circle(20.0, 0.0)], "flipped");

    // The start point is a parameter: the copies follow it.
    let mut s = ball_on_half_circle(0.0);
    run(
        &mut s,
        "solid.pattern.path",
        json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 2, "spacing": "5 * pi", "start": "5 * pi"}),
    );
    // Its parameters: the count, the spacing and the start point.
    let start = s.doc.features.last().and_then(|f| f.param_names.get(2).cloned()).unwrap_or_default();
    run(&mut s, "parameters.change", json!({"name": start, "expression": "10 * pi"}));
    // The ball now stands for the 90° point, so its copy moves by path(15π) − path(10π).
    let (a, b) = (on_circle(20.0, 135.0), on_circle(20.0, 90.0));
    assert_centres(&copy_centres(&mut s, "Ball"), &[[ball[0] + a[0] - b[0], ball[1] + a[1] - b[1], 0.0]], "start edited");

    // A start point off the path, copies running past either end, and both forms at once are
    // refused.
    let refused = |extra: Value, want: &str| {
        let mut s = ball_on_half_circle(0.0);
        let mut p = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": "5 * pi"});
        if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
            p.extend(extra);
        }
        let err = s.execute("solid.pattern.path", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains(want), "{p}: {err}");
    };
    refused(json!({"start": "21 * pi"}), "start point must lie on the path");
    refused(json!({"start": -1}), "start point must lie on the path");
    refused(json!({"start_fraction": 1.5}), "0…1 of the path's length");
    refused(json!({"start": "15 * pi"}), "past the end of the path");
    refused(json!({"start": "5 * pi", "spacing": "-5 * pi"}), "past the start of the path");
    refused(json!({"start": 5, "start_fraction": 0.5}), "not both");
    // A start point that isn't a number or an expression is refused, not read as the path's start.
    refused(json!({"start": [10]}), "`start` must be a number or an expression");
    refused(json!({"start": ""}), "`start` must be a number or an expression");
    refused(json!({"start_fraction": true}), "`start_fraction` must be a number or an expression");
    refused(json!({"start_fraction": {"value": 0.5}}), "`start_fraction` must be a number or an expression");
    // Backwards from a start point, the copies may run toward the path's start.
    assert_centres(
        &pattern(json!({"start": "10 * pi", "spacing": "-5 * pi"})),
        &[
            {
                let (a, b) = (on_circle(20.0, 45.0), on_circle(20.0, 90.0));
                [ball[0] + a[0] - b[0], ball[1] + a[1] - b[1], 0.0]
            },
            {
                let (a, b) = (on_circle(20.0, 0.0), on_circle(20.0, 90.0));
                [ball[0] + a[0] - b[0], ball[1] + a[1] - b[1], 0.0]
            },
        ],
        "backwards",
    );
}

/// A Pattern on Path saved before `from_seed`, with no start point, measures its copies from the
/// start of an open path. A negative spacing puts every copy before that start: the pattern is
/// refused, as it is with a start point, instead of piling every copy onto the path's start.
#[test]
fn an_older_path_pattern_whose_copies_run_back_past_the_start_is_refused() {
    let mut s = ball_on_half_circle(0.0);
    run(&mut s, "solid.pattern.path", json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": "5 * pi"}));
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Path { from_seed, spacing, .. }, .. } = &mut f.kind {
            *from_seed = false;
            *spacing = "-5 * pi".into();
        }
    }
    s.doc = Arc::new(doc);
    s.refresh();
    let error = s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("past the start of the path"), "copies at {:?}, error {error:?}", copy_centres(&mut s, "Ball"));
}

/// #22097: copies follow a closed path from where the body sits, and continue round past the
/// end. A 6 × 2 × 2 bar centred at (40, 0, 1) on a 90 mm square (360 mm round) is copied four
/// times 100 mm apart, with Path direction. The stations are 140, 240, 340 and 440 mm: 440 is
/// 80 mm along, past the end and back onto the first side. Each copy lies along that side. On
/// an open path the copies carry on straight past the end instead.
#[test]
fn pattern_on_a_closed_path_follows_the_body_round_the_loop() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 6, "width": 2, "height": 2, "corner": [37, -1, 0], "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Loop"}));
    for (id, a, b) in [("l1", [0, 0], [90, 0]), ("l2", [90, 0], [90, 90]), ("l3", [90, 90], [0, 90]), ("l4", [0, 90], [0, 0])] {
        run(&mut s, "sketch.line", json!({"points": [a, b], "connect": false, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let mut params = json!({"bodies": ["Bar"], "path_sketch": "Loop", "path": ["l1", "l2", "l3", "l4"], "count": 5, "spacing": 100,
        "orientation": "path", "body_name_template": "Bar {i}", "body_name_start": 7});
    let markers = s.pattern_markers("solid.pattern.path", &params).unwrap();
    let id = run(&mut s, "solid.pattern.path", params.clone())["feature"].as_u64().unwrap();
    let centre = |b: &[[f64; 3]; 2]| [0, 1, 2].map(|i| (b[0][i] + b[1][i]) / 2.0);
    let boxes = body_boxes(&mut s);
    let bars: Vec<_> = boxes.iter().filter(|b| centre(b)[2] < 5.0).collect();
    assert_eq!(bars.len(), 5, "{boxes:?}");
    let long = |b: &[[f64; 3]; 2], axis: usize| b[1][axis] - b[0][axis];
    let want = [
        ([40.0, 0.0, 1.0], 0), // the bar, along the first side
        ([90.0, 50.0, 1.0], 1),
        ([30.0, 90.0, 1.0], 0),
        ([0.0, 20.0, 1.0], 1),
        ([80.0, 0.0, 1.0], 0), // wrapped past the end
    ];
    for (slot, (at, axis)) in want.into_iter().enumerate() {
        let found = bars.iter().find(|b| (0..3).all(|i| (centre(b)[i] - at[i]).abs() < 1e-4));
        let Some(b) = found else { panic!("no bar at {at:?} in {boxes:?}") };
        assert!((long(b, axis) - 6.0).abs() < 1e-4 && (long(b, 1 - axis) - 2.0).abs() < 1e-4, "the bar at {at:?} does not lie along the path: {b:?}");
        if slot > 0 {
            let marker = markers.iter().find(|m| m.slot == slot + 1).unwrap();
            let p = marker.positions[0];
            assert!((p.x - at[0]).abs() < 1e-4 && (p.y - at[1]).abs() < 1e-4 && (p.z - at[2]).abs() < 1e-4, "{marker:?}");
        }
    }
    let by_name =
        |s: &Session| s.model.state().bodies.iter().map(|b| (b.name.clone(), b.body.exact_bounds().unwrap().center())).collect::<BTreeMap<_, _>>();
    let all = by_name(&s);
    params["skip"] = json!([3]);
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":"solid.pattern.path","params":params}));
    let mut remaining = all.clone();
    assert!(remaining.remove("Bar 8").is_some());
    assert_eq!(by_name(&s), remaining);
    assert!(s.pattern_marker_info_for_edit("solid.pattern.path", &params, Some(id)).unwrap().markers.iter().any(|m| m.slot == 3));
    params["skip"] = json!([]);
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":"solid.pattern.path","params":params}));
    assert_eq!(by_name(&s), all);

    // On an open path the copies carry on straight past its end. The bar sits 40 mm along an L
    // of 100 mm along x then 50 mm up y (150 mm). Stations 40, 90, 140 and 190: 140 is 40 mm up
    // the second side, and 190 is 40 mm past its end at (100, 50), straight on to (100, 90).
    let mut open = Session::default();
    run(&mut open, "solid.box", json!({"length": 6, "width": 2, "height": 2, "corner": [37, -1, 0], "body_name": "Bar"}));
    run(&mut open, "sketch.create", json!({"plane": "XY", "name": "Ell"}));
    for (id, a, b) in [("l1", [0, 0], [100, 0]), ("l2", [100, 0], [100, 50])] {
        run(&mut open, "sketch.line", json!({"points": [a, b], "connect": false, "ids": [id]}));
    }
    run(&mut open, "sketch.finish", json!({}));
    run(
        &mut open,
        "solid.pattern.path",
        json!({"bodies": ["Bar"], "path_sketch": "Ell", "path": ["l1", "l2"], "count": 4, "spacing": 50, "orientation": "path"}),
    );
    let boxes = body_boxes(&mut open);
    assert_eq!(boxes.len(), 4, "{boxes:?}");
    for (at, axis) in [([40.0, 0.0, 1.0], 0), ([90.0, 0.0, 1.0], 0), ([100.0, 40.0, 1.0], 1), ([100.0, 90.0, 1.0], 1)] {
        let found = boxes.iter().find(|b| (0..3).all(|i| (centre(b)[i] - at[i]).abs() < 1e-4));
        let Some(b) = found else { panic!("no bar at {at:?} in {boxes:?}") };
        assert!((long(b, axis) - 6.0).abs() < 1e-4 && (long(b, 1 - axis) - 2.0).abs() < 1e-4, "the bar at {at:?} does not lie along the path: {b:?}");
    }
}

/// #36547: a full turn of a closed path brings the last copy back onto the original. A join or a
/// cut leaves that copy out and says so. The path is a 90 mm square (360 mm round) and the boss a
/// 6 × 6 × 4 block centred 45 mm along it, on a 120 × 120 × 5 plate. Five instances over 360 mm
/// are 90 mm apart, at (45, 0), (90, 45), (45, 90), (0, 45) and (45, 0) again: the plate, 72000,
/// and four bosses of 144 make 72576. Over 324 mm (9/10 of the turn) they are 81 mm apart, the
/// last at (9, 0), clear of the original: five bosses make 72720. Round a circle of radius 30 the
/// copies also turn a quarter each and the fifth is turned a whole turn: an 80 × 80 × 5 plate,
/// 32000, and four bosses make 32576. A boss extruded from a sketch picked with it is the same:
/// the sketch is not copied.
///
/// A hole of radius 3 through the 5 mm plate takes 45π, and four take 180π. With the user's own
/// exclusions, instance 5 (the one on the original) is out already: the original and copies 2 to
/// 4 make 72576. Without instance 3 there are three bosses, 72432. Nine instances over 720 mm go
/// round twice, instances 5 and 9 on the original and 6 to 8 on 2 to 4: with 2 to 5 excluded,
/// only 9 is left to report, and the original and 6 to 8 make 72576.
#[test]
fn a_full_turn_of_a_closed_path_leaves_out_the_copy_on_the_original() {
    let note = "the copies go all the way round the closed path, so the last one would lie on the original; it was left out";
    let square = |plate: bool, operation: &str| {
        let mut s = Session::default();
        if plate {
            run(&mut s, "solid.box", json!({"length": 120, "width": 120, "height": 5, "corner": [-15, -15, -5], "body_name": "Plate"}));
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Loop"}));
        for (id, a, b) in [("l1", [0, 0], [90, 0]), ("l2", [90, 0], [90, 90]), ("l3", [90, 90], [0, 90]), ("l4", [0, 90], [0, 0])] {
            run(&mut s, "sketch.line", json!({"points": [a, b], "connect": false, "ids": [id]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        if !operation.is_empty() {
            let boss = json!({"length": 6, "width": 6, "height": 4, "corner": [42, -3, 0], "name": "Boss", "operation": operation});
            run(&mut s, "solid.box", boss);
        }
        s
    };
    let along = json!({"features": ["Boss"], "path_sketch": "Loop", "path": ["l1", "l2", "l3", "l4"], "count": 5, "distance": 360});

    let mut s = square(true, "join");
    let reply = run(&mut s, "solid.pattern.path", along.clone());
    assert_eq!(reply["warning"], note);
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    assert!(rel(volume(&mut s), 72_576.0) < 1e-6);

    let mut s = square(true, "join");
    let mut short = along.clone();
    short["distance"] = json!(324);
    let reply = run(&mut s, "solid.pattern.path", short);
    assert!(reply["warning"].is_null(), "{reply}");
    assert!(rel(volume(&mut s), 72_720.0) < 1e-6);

    // Copies that are bodies of their own are all kept: the original and four more.
    let mut s = square(false, "new");
    let reply = run(&mut s, "solid.pattern.path", along.clone());
    assert!(reply["warning"].is_null(), "{reply}");
    assert_eq!(body_boxes(&mut s).len(), 5);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 5, "corner": [-40, -40, -5], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 4, "corner": [27, -3, 0], "name": "Boss", "operation": "join"}));
    let round = json!({"features": ["Boss"], "path_sketch": "Ring", "path": ["c1"], "count": 5, "distance": format!("{} mm", 60.0 * PI),
        "orientation": "path"});
    let reply = run(&mut s, "solid.pattern.path", round);
    assert_eq!(reply["warning"], note);
    assert!(rel(volume(&mut s), 32_576.0) < 1e-6);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 5, "corner": [-40, -40, -5], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 30, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [27, -3], "p1": [33, 3]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Square", "distance": 4, "operation": "join", "name": "Boss"}));
    let with_sketch = json!({"features": ["Square", "Boss"], "path_sketch": "Ring", "path": ["c1"], "count": 5,
        "distance": format!("{} mm", 60.0 * PI), "orientation": "path"});
    let reply = run(&mut s, "solid.pattern.path", with_sketch);
    assert_eq!(reply["warning"], note);
    assert!(rel(volume(&mut s), 32_576.0) < 1e-6);

    let mut s = square(true, "");
    run(&mut s, "solid.hole", json!({"position": [45, 0, 0], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "Hole"}));
    let mut drilled = along.clone();
    drilled["features"] = json!(["Hole"]);
    let reply = run(&mut s, "solid.pattern.path", drilled);
    assert_eq!(reply["warning"], note);
    assert!(rel(volume(&mut s), 72_000.0 - 180.0 * PI) < 1e-6);

    for (count, distance, skip, warning, expected) in
        [(5, 360, json!([5]), None, 72_576.0), (5, 360, json!([3]), Some(note), 72_432.0), (9, 720, json!([2, 3, 4, 5]), Some(note), 72_576.0)]
    {
        let mut s = square(true, "join");
        let mut params = along.clone();
        params["count"] = json!(count);
        params["distance"] = json!(distance);
        params["skip"] = skip;
        let reply = run(&mut s, "solid.pattern.path", params);
        assert_eq!(reply["warning"].as_str(), warning, "{reply}");
        assert!(rel(volume(&mut s), expected) < 1e-6);
    }

    // An open path says nothing, and keeps all three holes, at x = 10, 50 and 90.
    let mut s = plate_with_hole();
    let reply = run(&mut s, "solid.pattern.path", json!({"features": ["Hole1"], "path_sketch": "Path", "path": ["l1"], "count": 3, "distance": 80}));
    assert!(reply["warning"].is_null(), "{reply}");
    assert!(rel(volume(&mut s), PLATE - 3.0 * HOLE) < 1e-6);
}

/// `pattern-full-turn-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: a 6 × 20 × 20
/// boss joined to a 120 × 120 × 5 plate, centred 45 mm along the 360 mm square above, and five
/// instances of it over 360.003 mm. The last copy lies 0.003 mm past the original, within the
/// 360 × 0.00001 + 0.000001 = 0.003601 mm that now counts as on it. 0.70.0 joined it: the plate,
/// 72000, four bosses of 2400 and a sliver of 0.003 × 20 × 20 = 1.2 make 81601.2. Opened now, the
/// rebuild says the body came out differently and keeps it as saved; Undo shows it without the
/// copy, at 81600.
#[test]
fn a_full_turn_saved_by_0_70_0_loses_the_sliver_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-full-turn-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-3;
    let saved = volume(&mut opened);
    assert!(near(saved, 81_601.2), "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&mut opened);
    assert!(near(kept, 81_601.2), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let rebuilt = volume(&mut opened);
    assert!(near(rebuilt, 81_600.0), "rebuilt: {rebuilt}");
}

/// #18476: a pattern of a feature follows a bend from where the feature sits, not from the
/// path's start. A 6 × 2 × 2 bar centred at (40, 0, 1) is 40 mm along an L (100 mm along x,
/// then 80 mm up y). One copy 80 mm on is 20 mm up the second side, centred at (100, 20, 1),
/// and with Path orientation it lies along that side. Measuring from the path's start keeps
/// the bar's 40 mm offset and leaves the copy at (120, 0, 1), still on the first side's line.
/// The same bar 20 mm along a 60 mm line and then a quarter circle of radius 20 (centre (60, 20),
/// from (60, 0) to (80, 20)) is copied 50 mm on: 10 mm along the arc, a turn of 0.5 rad, at
/// (60 + 20 sin 0.5, 20 − 20 cos 0.5, 1).
#[test]
fn path_pattern_of_a_feature_follows_a_bend_from_where_the_feature_sits() {
    let centre = |b: &[[f64; 3]; 2]| [0, 1, 2].map(|i| (b[0][i] + b[1][i]) / 2.0);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "RibSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [37, -1], "p1": [43, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "RibSketch", "distance": 2, "name": "Rib"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]], "connect": false, "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [100, 80]], "connect": false, "ids": ["l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.pattern.path",
        json!({"features": ["Rib"], "path_sketch": "Path", "path": ["l1", "l2"], "count": 2, "spacing": 80, "orientation": "path"}),
    );
    let boxes = body_boxes(&mut s);
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    let copy = boxes.iter().find(|b| (centre(b)[0] - 40.0).abs() > 1.0).map(centre);
    assert!(
        copy.is_some_and(|p| (p[0] - 100.0).abs() < 1e-4 && (p[1] - 20.0).abs() < 1e-4 && (p[2] - 1.0).abs() < 1e-4),
        "the copy is at {copy:?}, want (100, 20, 1); all {boxes:?}"
    );
    let turned = boxes.iter().find(|b| (centre(b)[0] - 100.0).abs() < 1e-4).unwrap();
    let span = |axis: usize| turned[1][axis] - turned[0][axis];
    assert!((span(1) - 6.0).abs() < 1e-4 && (span(0) - 2.0).abs() < 1e-4, "the copy does not lie along the second side: {turned:?}");

    // A pattern saved before the body rule still follows the bend: that rule never placed a feature.
    for f in Arc::make_mut(&mut s.doc).features.iter_mut() {
        if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Path { from_seed, .. }, .. } = &mut f.kind {
            *from_seed = false;
        }
    }
    s.refresh();
    let kept = body_boxes(&mut s);
    let again = kept.iter().find(|b| (centre(b)[0] - 40.0).abs() > 1.0).map(centre);
    assert!(again.is_some_and(|p| (p[0] - 100.0).abs() < 1e-4 && (p[1] - 20.0).abs() < 1e-4), "a pattern saved earlier leaves the bend: {again:?}");

    let mut arc = Session::default();
    run(&mut arc, "sketch.create", json!({"plane": "XY", "name": "RibSketch"}));
    run(&mut arc, "sketch.rectangle.two_point", json!({"p0": [17, -1], "p1": [23, 1]}));
    run(&mut arc, "sketch.finish", json!({}));
    run(&mut arc, "solid.extrude", json!({"sketch": "RibSketch", "distance": 2, "name": "Rib"}));
    run(&mut arc, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut arc, "sketch.line", json!({"points": [[0, 0], [60, 0]], "connect": false, "ids": ["l1"]}));
    run(&mut arc, "sketch.arc.center_point", json!({"center": [60, 20], "start": [60, 0], "sweep": 90, "id": "a1"}));
    run(&mut arc, "sketch.finish", json!({}));
    run(
        &mut arc,
        "solid.pattern.path",
        json!({"features": ["Rib"], "path_sketch": "Path", "path": ["l1", "a1"], "count": 2, "spacing": 50, "orientation": "identical"}),
    );
    let on_arc = [60.0 + 20.0 * 0.5f64.det_sin(), 20.0 - 20.0 * 0.5f64.det_cos(), 1.0];
    let boxes = body_boxes(&mut arc);
    let copy = boxes.iter().find(|b| (centre(b)[0] - 20.0).abs() > 1.0).map(centre);
    assert!(
        copy.is_some_and(|p| (0..3).all(|i| (p[i] - on_arc[i]).abs() < 1e-4)),
        "the copy is at {copy:?}, want {on_arc:?} on the arc; all {boxes:?}"
    );

    // A real rib: a wall 6 long, 2 thick, from a line at z 10 down to the top of plate A at
    // z 5, centred at (40, 0, 7.5), 40 mm along the same L. Its copy 80 mm on, turned along
    // the second side, stands on plate B at (100, 20): B's top rises to z 10 and the volume
    // grows by two walls of 6 × 2 × 5 = 60. Measured from the path's start, the copy would
    // stand at x = 120, past both plates.
    let mut rib = Session::default();
    run(&mut rib, "solid.box", json!({"length": 120, "width": 20, "height": 5, "corner": [-10, -10, 0], "body_name": "A"}));
    run(&mut rib, "solid.box", json!({"length": 20, "width": 90, "height": 5, "corner": [90, 10, 0], "operation": "new_body", "body_name": "B"}));
    run(&mut rib, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"}));
    run(&mut rib, "sketch.line", json!({"points": [[37, 10], [43, 10]], "ids": ["r1"]}));
    run(&mut rib, "sketch.finish", json!({}));
    run(&mut rib, "solid.rib", json!({"sketch": "RibSketch", "curves": ["r1"], "thickness": 2, "name": "Rib"}));
    run(&mut rib, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut rib, "sketch.line", json!({"points": [[0, 0], [100, 0]], "connect": false, "ids": ["l1"]}));
    run(&mut rib, "sketch.line", json!({"points": [[100, 0], [100, 80]], "connect": false, "ids": ["l2"]}));
    run(&mut rib, "sketch.finish", json!({}));
    let plates = 120.0 * 20.0 * 5.0 + 20.0 * 90.0 * 5.0;
    assert!(rel(volume(&mut rib), plates + 60.0) < 1e-6, "the rib itself");
    run(
        &mut rib,
        "solid.pattern.path",
        json!({"features": ["Rib"], "path_sketch": "Path", "path": ["l1", "l2"], "count": 2, "spacing": 80, "orientation": "path"}),
    );
    let err = rib.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(err.is_empty(), "{err}");
    assert!(rel(volume(&mut rib), plates + 120.0) < 1e-6, "two ribs");
    let boxes = body_boxes(&mut rib);
    let b = boxes.iter().find(|b| (b[0][1] - 10.0).abs() < 1e-6);
    assert!(b.is_some_and(|b| (b[1][2] - 10.0).abs() < 1e-6), "the copy does not stand on plate B: {boxes:?}");
}

/// #6054: with Path orientation each copy keeps the original's place relative to the path.
/// A ball 5 mm outward of the half circle at 45° stays 5 mm outward at 90° and 135°; with
/// Identical orientation it keeps its offset (5 mm along 45°) instead.
#[test]
fn path_pattern_orientation_keeps_the_original_relation_to_an_arc() {
    let pattern = |orientation: &str| {
        let mut s = ball_on_half_circle(5.0);
        run(
            &mut s,
            "solid.pattern.path",
            json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": "5 * pi", "start": "5 * pi", "orientation": orientation}),
        );
        copy_centres(&mut s, "Ball")
    };
    assert_centres(&pattern("path"), &[on_circle(25.0, 90.0), on_circle(25.0, 135.0)], "path");
    let off = on_circle(5.0, 45.0);
    let shifted = |deg: f64| {
        let p = on_circle(20.0, deg);
        [p[0] + off[0], p[1] + off[1], 0.0]
    };
    assert_centres(&pattern("identical"), &[shifted(90.0), shifted(135.0)], "identical");
}

/// Spacing measured in a straight line is the distance between neighbours on the path, as a
/// chain's links sit on their pins: on the half circle of radius 20 copies 10 mm apart are
/// `2 asin(10 / 40)` = 28.955° apart, not the 28.648° that 10 mm along the arc would give, with
/// the copies turned or not. Spacing measured along the path (the default) keeps 28.648°.
#[test]
fn path_pattern_straight_spacing_spaces_the_copies_by_the_chord() {
    let pattern = |extra: Value| {
        let mut s = ball_on_half_circle(0.0);
        let mut p = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": 10, "start": "5 * pi"});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        run(&mut s, "solid.pattern.path", p);
        copy_centres(&mut s, "Ball")
    };
    let chord = 2.0 * (10.0_f64 / 40.0).det_asin().to_degrees();
    let straight = [on_circle(20.0, 45.0 + chord), on_circle(20.0, 45.0 + 2.0 * chord)];
    assert_centres(&pattern(json!({"spacing_measured": "straight", "orientation": "path"})), &straight, "straight, turned");
    assert_centres(&pattern(json!({"spacing_measured": "straight"})), &straight, "straight, identical");
    let arc = (10.0_f64 / 20.0).to_degrees();
    assert_centres(
        &pattern(json!({"spacing_measured": "along_path"})),
        &[on_circle(20.0, 45.0 + arc), on_circle(20.0, 45.0 + 2.0 * arc)],
        "along the path",
    );
}

/// Even spacing measures along the path, so it is refused together with straight spacing.
#[test]
fn path_pattern_does_not_use_an_arc_step_as_a_straight_distance() {
    let mut s = ball_on_half_circle(0.0);
    let params = json!({
        "bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3,
        "even_spacing": true, "spacing_measured": "straight",
    });
    let message = match s.execute("solid.pattern.path", &params) {
        Ok(_) => s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default(),
        Err(e) => e.to_string(),
    };
    assert!(message.contains("even spacing measures along the path"), "{message}");
}

/// Even spacing with the start point at the open path's end has no path to spread over: refused
/// for a single instance as for three.
#[test]
fn even_path_pattern_refuses_a_start_at_the_path_end_for_any_count() {
    for count in [1, 3] {
        let mut s = ball_on_half_circle(0.0);
        let params = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": count, "even_spacing": true, "start_fraction": 1});
        let message = match s.execute("solid.pattern.path", &params) {
            Ok(_) => s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default(),
            Err(e) => e.to_string(),
        };
        assert!(message.contains("no path remains after the start point"), "count {count}: {message}");
    }
}

/// `even_spacing` is a switch: a string is refused, not read as off with a spacing beside it.
#[test]
fn even_path_pattern_refuses_a_non_boolean_switch() {
    let mut s = ball_on_half_circle(0.0);
    let params = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "even_spacing": "true", "spacing": 10});
    let message = s.execute("solid.pattern.path", &params).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(message.contains("`even_spacing` must be true or false"), "{message}");
}

/// On an open path, copies spaced in a straight line must still fit on it: each takes more of a
/// bend than its spacing. From 2.5 mm along the half circle of radius 20 (62.832 mm long), six
/// steps of 10 mm along the path end at 62.5 mm and fit; six straight 10 mm steps take
/// 6 × 40 asin(1/4) = 60.643 mm of it and end at 63.143 mm, past its end, so the pattern is
/// refused rather than its last copy left off the path.
#[test]
fn path_pattern_straight_spacing_refuses_copies_past_an_open_path_end() {
    let params = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 7, "spacing": 10, "start": 2.5});
    let mut s = ball_on_half_circle(0.0);
    run(&mut s, "solid.pattern.path", params.clone());
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "along the path the copies fit");
    let mut straight = params;
    straight["spacing_measured"] = json!("straight");
    let mut s = ball_on_half_circle(0.0);
    let refused = s.execute("solid.pattern.path", &straight).map(|_| s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default());
    let message = match refused {
        Ok(error) => error,
        Err(e) => e.to_string(),
    };
    assert!(message.contains("past the end of the path"), "{message}");
}

/// What a Pattern on Path says when it is refused on the half circle of radius 20 (62.832 mm long, 2.473695 in), in a
/// design of `units`. The design's unit is set after the geometry is built in millimetres.
fn path_refusal(units: &str, extra: Value) -> String {
    let mut s = ball_on_half_circle(0.0);
    s.doc_mut().units = units.into();
    let mut p = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": "5 mm * pi"});
    if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
        p.extend(extra);
    }
    match s.execute("solid.pattern.path", &p) {
        Ok(_) => s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default(),
        Err(e) => e.to_string(),
    }
}

/// A Pattern on Path's refusals name the path's length in the design's unit: a millimetre design reads 62.832 mm, an
/// inch design the same length in inches and no millimetres.
#[test]
fn a_path_patterns_refusals_name_the_paths_length_in_the_designs_unit() {
    let cases = [
        (json!({"start": "100 mm"}), "the start point must lie on the path (0…", ")"),
        (json!({"start": "15 mm * pi"}), "the instances run past the end of the path (", " long)"),
        (json!({"start": "5 mm * pi", "spacing": "-5 mm * pi"}), "the instances run past the start of the path (", " long)"),
        (
            json!({"count": 7, "spacing": "10 mm", "start": "2.5 mm", "spacing_measured": "straight"}),
            "the instances run past the end of the path (",
            " long)",
        ),
    ];
    for (extra, before, after) in cases {
        let (mm, inch) = (path_refusal("mm", extra.clone()), path_refusal("in", extra.clone()));
        assert!(mm.contains(&format!("{before}62.832 mm{after}")), "{extra}: {mm}");
        assert!(inch.contains(&format!("{before}2.473695 in{after}")) && !inch.contains("mm"), "{extra}: {inch}");
    }
}

/// A spacing longer than its extent is refused with both lengths in the design's unit, when the pattern is made and
/// when a parameter change makes a saved one too long.
#[test]
fn a_rectangular_spacing_past_its_extent_names_both_in_the_designs_unit() {
    let refusals = |units: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        s.doc_mut().units = units.into();
        run(&mut s, "parameters.add", json!({"name": "gap", "expression": "10 mm"}));
        let mut p = json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "distance1": "spacing_extent", "spacing1": "90 mm", "extent1": "80 mm"});
        let made = s.execute("solid.pattern.rectangular", &p).expect_err("the spacing is past the extent").to_string();
        p["spacing1"] = json!("gap");
        run(&mut s, "solid.pattern.rectangular", p);
        run(&mut s, "parameters.change", json!({"name": "gap", "expression": "90 mm"}));
        (made, s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default())
    };
    let (made, rebuilt) = refusals("mm");
    for text in [made, rebuilt] {
        assert!(text.contains("the pattern's spacing (90 mm) is longer than its extent (80 mm)"), "{text}");
    }
    let (made, rebuilt) = refusals("in");
    for text in [made, rebuilt] {
        assert!(text.contains("the pattern's spacing (3.54330709 in) is longer than its extent (3.1496063 in)"), "{text}");
    }
}

/// Straight spacing on a 3D sketch's path. The path runs 10 mm along X and then up Z (a 3D sketch
/// on XY, so the path's plane is XZ, not the sketch's); a ball 5 mm above its start, two copies
/// 12 mm apart in a straight line: the copy starts at (10, 0, √44) on the second leg. Being the
/// last, it lies along the path there (+Z), turned in the XZ plane from the first chord's
/// direction (10, 0, √44) / 12, and the ball turns with it. Turning about the sketch's normal
/// did not turn it at all: it sat 5 mm straight above the copy's start. A path that leaves every
/// plane has no one axis to turn about and is refused, and so is a negative straight spacing,
/// rather than spacing the copies along the path while the dialog says Straight line.
#[test]
fn path_pattern_straight_spacing_turns_in_the_path_plane_and_refuses_what_it_cannot_space() {
    let refusal = |s: &mut Session, params: &Value| {
        let refused = s.execute("solid.pattern.path", params).map(|_| s.model.results.last().and_then(|r| r.error.clone()).unwrap_or_default());
        match refused {
            Ok(error) => error,
            Err(e) => e.to_string(),
        }
    };
    let ball_on_3d_path = |points: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"radius": 1, "center": [0, 0, 5], "body_name": "Ball"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let legs = run(&mut s, "sketch.line3d", json!({"points": points}))["curves"].clone();
        run(&mut s, "sketch.finish", json!({}));
        let params = json!({"bodies": ["Ball"], "path_sketch": "Path", "path": legs, "count": 2, "spacing": 12, "orientation": "path", "spacing_measured": "straight"});
        (s, params)
    };

    let (mut s, params) = ball_on_3d_path(json!([[0, 0, 0], [10, 0, 0], [10, 0, 10]]));
    run(&mut s, "solid.pattern.path", params);
    let z = 44.0_f64.sqrt();
    let turn = 0.5 * PI - z.det_atan2(10.0);
    assert_centres(&copy_centres(&mut s, "Ball"), &[[10.0 - 5.0 * turn.det_sin(), 0.0, z + 5.0 * turn.det_cos()]], "turned in the XZ plane");

    let (mut s, params) = ball_on_3d_path(json!([[0, 0, 0], [10, 0, 0], [10, 10, 0], [10, 10, 10]]));
    let message = refusal(&mut s, &params);
    assert!(message.contains("only along a path in one plane"), "{message}");

    let mut s = ball_on_half_circle(0.0);
    let backward = json!({"bodies": ["Ball"], "path_sketch": "Arc", "path": ["a1"], "count": 3, "spacing": -10, "start": "15 * pi", "spacing_measured": "straight"});
    let message = refusal(&mut s, &backward);
    assert!(message.contains("use Flip to go the other way"), "{message}");
}

/// #6054: on a path that leaves its sketch's plane the copies turn with the path's tangent and
/// keep the original's relation to it. The path runs 10 mm along X and then 10 mm up Z (a 3D
/// sketch on XY); a ball 5 mm above its start (square to the path, in the plane of its bend)
/// sits, 5 mm up the second leg, 5 mm back from it along −X: the path turned a quarter about
/// −Y, and so did the ball. Turning only about the sketch's normal did not turn it at all: it
/// ended up 5 mm further up the second leg, on the path.
#[test]
fn path_pattern_orientation_follows_a_3d_path() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 1, "center": [0, 0, 5], "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let legs = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [10, 0, 0], [10, 0, 10]]}))["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.pattern.path",
        json!({"bodies": ["Ball"], "path_sketch": "Path", "path": legs, "count": 2, "spacing": 15, "orientation": "path"}),
    );
    assert_centres(&copy_centres(&mut s, "Ball"), &[[5.0, 0.0, 5.0]], "bent 3D path");

    // Up a steep helix (radius 20, rising 100 mm a turn, drawn as a 3D spline through points on
    // it), a ball 5 mm outward of its start. A rotation-minimising frame never rolls about the
    // path, so a quarter turn on the copy is still 5 mm from the path, square to it, and turned
    // from the outward direction about the path by the helix's torsion times the length run:
    // a·h / √(r² + h²) at angle a. The turn about the sketch's normal alone left it about 2 mm
    // along the path, 4.5 mm from it.
    let (mut s, _) = ball_on_helix();
    let (r, h) = HELIX;
    let n = r.det_hypot(h);
    let c = copy_centres(&mut s, "Ball").first().copied().unwrap_or([f64::NAN; 3]);
    // The nearest point of the helix, and the copy's offset from it.
    let at = |a: f64| [r * a.det_cos(), r * a.det_sin(), h * a];
    let gap = |a: f64| (0..3).map(|k| (c[k] - at(a)[k]).det_powi(2)).sum::<f64>();
    let a = (0..=100_000).map(|i| f64::from(i) * PI / 100_000.0).min_by(|x, y| gap(*x).total_cmp(&gap(*y))).unwrap_or(f64::NAN);
    let off = [c[0] - at(a)[0], c[1] - at(a)[1], c[2] - at(a)[2]];
    let (outward, tangent) = ([a.det_cos(), a.det_sin(), 0.0], [-r * a.det_sin() / n, r * a.det_cos() / n, h / n]);
    let side = [
        tangent[1] * outward[2] - tangent[2] * outward[1],
        tangent[2] * outward[0] - tangent[0] * outward[2],
        tangent[0] * outward[1] - tangent[1] * outward[0],
    ];
    let dot = |u: [f64; 3]| off[0] * u[0] + off[1] * u[1] + off[2] * u[2];
    assert!((gap(a).sqrt() - 5.0).abs() < 0.05, "the copy is {} mm from the path: {c:?}", gap(a).sqrt());
    let turned = dot(side).det_atan2(dot(outward));
    assert!((turned + a * h / n).abs() < 0.01, "the copy turned {turned} rad about the path at {a} rad, want {}: {c:?}", -a * h / n);

    // A design saved before the frame keeps what it built: its copy is turned about the
    // sketch's normal only, so the ball's 5 mm outward offset stays level. It sits 5 mm from the
    // path's point at a quarter turn, (0, r, h·π/2), at that point's height, where the frame
    // tilts it with the path.
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Path { follow_frame, .. }, .. } = &mut f.kind {
            assert!(*follow_frame, "a pattern made now follows the frame");
            *follow_frame = false;
        }
    }
    s.doc = std::sync::Arc::new(doc);
    s.refresh();
    let old = copy_centres(&mut s, "Ball").first().copied().unwrap_or([f64::NAN; 3]);
    let level = old[0].det_hypot(old[1] - r);
    assert!((old[2] - h * 0.5 * PI).abs() < 0.05 && (level - 5.0).abs() < 0.05, "the older design's copy is at {old:?}");
    assert!((c[2] - h * 0.5 * PI).abs() > 0.5, "the frame tilts the offset with the path: {c:?}");
}

/// The 3D helix of [`path_pattern_orientation_follows_a_3d_path`]: radius 20, rising 100 mm a
/// turn, as (radius, rise per radian).
const HELIX: (f64, f64) = (20.0, 50.0 / PI);

/// A ball 5 mm outward of the start of [`HELIX`] (half a turn, a 3D spline through points on
/// it), patterned a quarter turn along it with Path direction; with the command's parameters.
fn ball_on_helix() -> (Session, Value) {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 1, "center": [25, 0, 0], "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Helix"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let (r, h) = HELIX;
    let points: Vec<[f64; 3]> = (0..=12).map(|i| f64::from(i) * PI / 12.0).map(|a| [r * a.det_cos(), r * a.det_sin(), h * a]).collect();
    let helix = run(&mut s, "sketch.spline3d", json!({"points": points}))["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    let params =
        json!({"bodies": ["Ball"], "path_sketch": "Helix", "path": helix, "count": 2, "spacing": 0.5 * PI * r.det_hypot(h), "orientation": "path"});
    run(&mut s, "solid.pattern.path", params.clone());
    (s, params)
}

/// The path pattern's `follow_frame`, for the one Pattern on Path in `s`.
fn follows_frame(s: &Session) -> bool {
    s.doc.features.iter().any(|f| {
        matches!(&f.kind, solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Path { follow_frame: true, .. }, .. })
    })
}

/// Editing a Pattern on Path saved before the rotation-minimising frame does not move its
/// copies: OK in its dialog sends `timeline.redefine` with the same parameters, and the copies
/// stay where the older design built them. Choosing the orientation again is a new choice, and
/// then the copies follow the frame, as in a pattern made now.
#[test]
fn editing_an_older_path_pattern_keeps_its_copies_where_they_were() {
    let (mut s, params) = ball_on_helix();
    let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    let framed = copy_centres(&mut s, "Ball");
    // As the design was saved before the frame: no `follow_frame`.
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Path { follow_frame, .. }, .. } = &mut f.kind {
            *follow_frame = false;
        }
    }
    s.doc = std::sync::Arc::new(doc);
    s.refresh();
    let older = copy_centres(&mut s, "Ball");
    assert!(older.iter().zip(&framed).any(|(a, b)| (0..3).any(|k| (a[k] - b[k]).abs() > 0.5)), "{older:?} vs {framed:?}");

    let edit = |s: &mut Session, params: Value| {
        run(s, "timeline.redefine", json!({"feature": id, "command": "solid.pattern.path", "params": params}));
    };
    edit(&mut s, params.clone());
    assert!(!follows_frame(&s), "the edit kept the older design's orientation");
    assert_centres(&copy_centres(&mut s, "Ball"), &older, "the older design, edited");
    // Another option changed, here a start point given at the path's start, keeps it too.
    let mut started = params.clone();
    started["start_fraction"] = json!("0");
    edit(&mut s, started);
    assert!(!follows_frame(&s), "a start point keeps the older orientation");
    assert_centres(&copy_centres(&mut s, "Ball"), &older, "the older design, given a start point");

    // Orientation picked again: Identical, then Path direction, as a pattern made now.
    let mut identical = params.clone();
    identical["orientation"] = json!("identical");
    edit(&mut s, identical);
    edit(&mut s, params);
    assert!(follows_frame(&s), "a newly chosen orientation follows the frame");
    assert_centres(&copy_centres(&mut s, "Ball"), &framed, "orientation chosen again");
}

/// Patterns of a blind hole drill every copy to the full depth from the face at the copy
/// (QA s30): n copies remove n times one hole.
#[test]
fn patterns_of_a_blind_hole_drill_every_copy() {
    let one = {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 50, "width": 25, "height": 15}));
        let v0 = volume(&mut s);
        run(&mut s, "solid.hole", json!({"position": [10, 12, 15], "diameter": "5 mm", "depth": "10 mm"}));
        v0 - volume(&mut s)
    };
    let patterned = |p: (&str, Value)| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 50, "width": 25, "height": 15}));
        let v0 = volume(&mut s);
        run(&mut s, "solid.hole", json!({"position": [10, 12, 15], "diameter": "5 mm", "depth": "10 mm"}));
        run(&mut s, p.0, p.1);
        v0 - volume(&mut s)
    };
    let r = patterned(("solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": "15 mm"})));
    assert!((r - 3.0 * one).abs() < 1e-3 * one, "{r} vs 3 × {one}");
    let c = patterned((
        "solid.pattern.circular",
        json!({"features": ["Hole1"], "axis": {"origin": [25, 12, 0], "dir": [0, 0, 1]}, "count": 2, "angle": 360}),
    ));
    assert!((c - 2.0 * one).abs() < 1e-3 * one, "{c} vs 2 × {one}");
}

#[test]
fn rectangular_pattern_skips_slots_without_moving_remaining_holes() {
    fn centres(s: &Session) -> Vec<i64> {
        let st = s.model.state();
        let plate = &st.body("Plate").unwrap().body;
        let mut xs: Vec<i64> = (0..plate.face_count())
            .filter_map(|i| match solidcraft_kernel::face_surface(plate, i) {
                Some(solidcraft_kernel::FaceSurface::Cylinder { origin, .. }) => Some(origin.x.round() as i64),
                _ => None,
            })
            .collect();
        xs.sort_unstable();
        xs.dedup();
        xs
    }

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 20, 10], "diameter": 5, "depth": 10, "name": "Seed hole"}));
    let params = json!({"features": ["Seed hole"], "dir1": [1, 0, 0], "count1": 7, "skip": [6, 3, 6],
                       "spacing1": 30, "name": "Row"});
    let markers = s.pattern_markers("solid.pattern.rectangular", &params).unwrap();
    assert_eq!(
        markers.iter().map(|m| (m.slot, m.positions[0].x.round() as i64)).collect::<Vec<_>>(),
        [(2, 40), (3, 70), (4, 100), (5, 130), (6, 160), (7, 190)]
    );
    let mut invalid = params.clone();
    invalid["skip"] = json!([1]);
    assert!(s.execute("solid.pattern.rectangular", &invalid).is_err());
    run(&mut s, "solid.pattern.rectangular", params);
    assert_eq!(centres(&s), [10, 40, 100, 130, 190]);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(centres(&reopened), [10, 40, 100, 130, 190]);
}

#[test]
fn rectangular_pattern_skips_one_profile_of_a_two_hole_extrude() {
    let mut s = Session::default();
    for command in crate::sample::script()["commands"].as_array().unwrap() {
        run(&mut s, command["command"].as_str().unwrap(), command["params"].clone());
    }
    let mut params = json!({"features": ["Holes"], "dir1": [0, 1, 0], "count1": 3,
                            "spacing1": 10});
    let markers = s.pattern_markers("solid.pattern.rectangular", &params).unwrap();
    let opening = |m: &solidcraft_doc::PatternMarker| {
        let p = m.positions.iter().max_by(|a, b| a.z.total_cmp(&b.z)).unwrap();
        assert!((p.z - 8.0).abs() < 1e-7);
        (p.x.round() as i64, p.y.round() as i64)
    };
    let mut centres: Vec<_> = markers.iter().map(opening).collect();
    centres.sort_unstable();
    assert_eq!(centres, [(12, 35), (12, 45), (68, 35), (68, 45)]);
    let skipped = markers.iter().find(|m| opening(m) == (12, 35)).unwrap();
    params["skip_members"] = json!([skipped.member]);
    run(&mut s, "solid.pattern.rectangular", params);

    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let state = reopened.model.state();
    let plate = &state.body("Plate").unwrap().body;
    let mut remaining = Vec::new();
    for face in 0..plate.face_count() {
        if let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. }) = solidcraft_kernel::face_surface(plate, face)
            && (radius - 4.0).abs() < 1e-7
        {
            remaining.push((origin.x.round() as i64, origin.y.round() as i64));
        }
    }
    remaining.sort_unstable();
    remaining.dedup();
    assert_eq!(remaining, [(12, 25), (12, 45), (68, 25), (68, 35), (68, 45)]);
}

#[test]
fn feature_and_body_pattern_copy_names_keep_their_slots_when_skipped() {
    fn copies(s: &Session, pattern: u64) -> Vec<(String, i64)> {
        s.model
            .state()
            .bodies
            .iter()
            .filter(|b| b.feature == pattern)
            .map(|b| (b.name.clone(), b.body.exact_bounds().unwrap().min.x.round() as i64))
            .collect()
    }

    let command = "solid.pattern.rectangular";
    for (key, seed) in [("features", "Seed feature"), ("bodies", "Seed body")] {
        for initially_skipped in [false, true] {
            let mut s = Session::default();
            run(
                &mut s,
                "solid.box",
                json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "name": "Seed feature", "body_name": "Seed body"}),
            );
            let mut params = json!({"dir1": [1, 0, 0], "count1": 4, "spacing1": 10, "body_name": "Copy"});
            params[key] = json!([seed]);
            params["skip"] = if initially_skipped { json!([3]) } else { json!([]) };
            let reply = run(&mut s, command, params.clone());
            let id = reply["feature"].as_u64().unwrap();
            let before = copies(&s, id);
            assert_eq!(reply["created_bodies"], json!(before.iter().map(|(name, _)| name).collect::<Vec<_>>()));
            if !initially_skipped {
                assert_eq!(before.iter().map(|(_, x)| *x).collect::<Vec<_>>(), [10, 20, 30]);
                params["skip"] = json!([3]);
                run(&mut s, "timeline.redefine", json!({"feature": id, "command": command, "params": params}));
            }
            let kept: Vec<_> = before.into_iter().filter(|(_, x)| *x != 20).collect();
            assert_eq!(copies(&s, id), kept, "{key}: the remaining copies keep their names");
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert_eq!(copies(&reopened, id), kept, "{key}: names agree with the command after reopening");
            params["skip"] = json!([]);
            run(&mut reopened, "timeline.redefine", json!({"feature": id, "command": command, "params": params}));
            let restored = copies(&reopened, id);
            assert_eq!(restored.iter().map(|(_, x)| *x).collect::<Vec<_>>(), [10, 20, 30]);
            assert_eq!(restored.into_iter().filter(|(_, x)| *x != 20).collect::<Vec<_>>(), kept, "{key}: names after restore");
        }
    }
}

#[test]
fn a_feature_pattern_keeps_pinned_copy_names_when_opened_and_restored() {
    let mut session = Session::default();
    run(&mut session, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "name": "Seed feature"}));
    let command = "solid.pattern.rectangular";
    let mut params = json!({"features": ["Seed feature"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 10, "skip": [2]});
    let id = run(&mut session, command, params.clone())["feature"].as_u64().unwrap();
    // The current format pins names by logical copy slot, including omitted copies.
    // Prerelease compact-name conversion is handled by the standalone sample converter.
    let mut saved: Value = serde_json::from_str(&session.doc.to_json()).unwrap();
    let feature = saved["features"].as_array_mut().unwrap().iter_mut().find(|feature| feature["id"] == id).unwrap();
    feature["body_names"] = json!(["", "Copy", "Copy (2)"]);
    let doc = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap();

    let mut reopened = Session::new(doc);
    assert_eq!(reopened.doc.feature(id).unwrap().body_names, ["", "Copy", "Copy (2)"]);
    let location = |s: &Session, name| s.model.state().body(name).unwrap().body.exact_bounds().unwrap().min.x.round() as i64;
    assert_eq!((location(&reopened, "Copy"), location(&reopened, "Copy (2)")), (20, 30));

    params["skip"] = json!([]);
    run(&mut reopened, "timeline.redefine", json!({"feature": id, "command": command, "params": params}));
    assert_eq!(reopened.model.state().bodies.iter().filter(|b| b.feature == id).count(), 3);
    assert_eq!((location(&reopened, "Copy"), location(&reopened, "Copy (2)")), (20, 30));
}

fn pattern_hole_centres(s: &Session) -> std::collections::BTreeSet<(i64, i64)> {
    let state = s.model.state();
    let plate = &state.body("Plate").unwrap().body;
    (0..plate.face_count())
        .filter_map(|face| match solidcraft_kernel::face_surface(plate, face) {
            Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. }) if (radius - 4.0).abs() < 1e-7 => {
                Some((origin.x.round() as i64, origin.y.round() as i64))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn rectangular_skip_stays_on_the_same_hole_when_the_second_direction_shrinks() {
    for skip_group in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":90,"width":60,"height":8,"body_name":"Plate"}));
        let source = run(&mut s, "solid.hole", json!({"position":[10,10,8],"diameter":8,"depth":8,"name":"Seed"}))["feature"].clone();
        run(&mut s, "parameters.add", json!({"name":"rows","expression":"2","unit":""}));
        let mut pattern = json!({"features":["Seed"],"dir1":[1,0,0],"count1":3,"spacing1":20,"dir2":[0,1,0],"count2":"rows","spacing2":20});
        if skip_group {
            pattern["skip"] = json!([3]);
        } else {
            pattern["skip_members"] = json!([[3, source, 0]]);
        }
        run(&mut s, "solid.pattern.rectangular", pattern);
        let full = [(10, 10), (10, 30), (30, 30), (50, 10), (50, 30)].into_iter().collect();
        assert_eq!(pattern_hole_centres(&s), full);
        run(&mut s, "parameters.change", json!({"name":"rows","expression":"1"}));
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(pattern_hole_centres(&reopened), [(10, 10), (50, 10)].into_iter().collect());
        run(&mut reopened, "parameters.change", json!({"name":"rows","expression":"2"}));
        assert_eq!(pattern_hole_centres(&reopened), full);
    }
}

#[test]
fn path_pattern_skips_one_of_two_holes_at_one_placement() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":86,"height":8,"body_name":"Plate"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Profiles"}));
    for x in [30, 70] {
        run(&mut s, "sketch.circle.center", json!({"center":[x,20],"radius":4}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"name":"Pair","operation":"cut","distance":8}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Path"}));
    run(&mut s, "sketch.line", json!({"points":[[12,8],[12,73]]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut params = json!({"features":["Pair"],"path_sketch":"Path","path":["l1"],"count":3,"spacing":20});
    let markers = s.pattern_markers("solid.pattern.path", &params).unwrap();
    assert_eq!(markers.len(), 4);
    let skipped = markers.iter().find(|m| m.positions.iter().any(|p| (p.x - 70.0).abs() < 1e-7 && (p.y - 40.0).abs() < 1e-7)).unwrap();
    params["skip_members"] = json!([skipped.member]);
    run(&mut s, "solid.pattern.path", params);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(pattern_hole_centres(&reopened), [(30, 20), (30, 40), (30, 60), (70, 20), (70, 60)].into_iter().collect());
}

/// #14050: a through hole at a sketch point on a plane below the box drills up into it, and so
/// does every copy of it. Judged where the source hole already left an empty bore, the copies
/// drilled away from the box and cut almost nothing (test and analysis by Ehuntabi).
#[test]
fn patterns_of_a_sketch_point_hole_below_the_box_drill_every_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 90, "width": 60, "height": 10, "center": [0, 0, 5]}));
    let v0 = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "VP", "offset": -1}));
    run(&mut s, "sketch.point", json!({"point": [-20, -10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "VP", "points": ["p1"], "diameter": 6, "depth": 12, "name": "H1"}));
    let one = v0 - volume(&mut s);
    assert!((one - PI * 9.0 * 10.0).abs() < 1e-3 * one, "{one}");
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["H1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "dir2": [0, 1, 0], "count2": 2, "spacing2": 20}),
    );
    let six = v0 - volume(&mut s);
    assert!((six - 6.0 * one).abs() < 1e-3 * one, "{six} vs 6 × {one}");
}

/// #33764: a Mirror of a fillet alone, whose edge was made by a feature not mirrored with it, is
/// refused naming the fillet, saying the point is its edge's mirrored position, and what to
/// select; mirrored with the box that makes the edge, it builds.
#[test]
fn a_mirrored_fillet_with_no_edge_there_names_the_fillet_and_what_to_add() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": "40", "width": "20", "height": "10", "corner": [0, 10, 0]}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 30, 10]], "radius": "3"}));
    let why = s.execute("solid.mirror", &json!({"features": ["Fillet1"], "plane": "XZ"})).unwrap_err().to_string();
    for part in
        ["Fillet1 has no edge at (20.000, -30.000, 10.000) to round", "the mirrored position of its edge", "select the feature that makes that edge"]
    {
        assert!(why.contains(part), "{part}: {why}");
    }
    run(&mut s, "solid.mirror", json!({"features": ["Box1", "Fillet1"], "plane": "XZ"}));
}

/// A 40 × 80 × 10 plate with a pocket 2 deep in its front, its profile a trapezoid symmetric about
/// the YZ plane: 24 wide at z = 10, 12 wide at z = 70.
fn plate_with_a_symmetric_pocket() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 5, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, 0], "p1": [20, 80]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -5, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-12, 10], [12, 10], [6, 70], [-6, 70], [-12, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "-2", "operation": "cut"}));
    s
}

/// The pocket plate with `rounded_corners` of its lower corners rounded at `radius`: the plate,
/// 40 × 80 × 10, less the pocket, (24 + 12) / 2 × 60 × 2, is 29840. At a lower corner the pocket's angle θ has
/// cos θ = 6 / √3636 = 1 / √101, and a round of radius r there fills r² (cot(θ/2) − (π − θ) / 2)
/// of the section, with cot(θ/2) = sin θ / (1 − cos θ) = (√101 + 1) / 10, along a depth of 2.
fn pocket_plate_volume(radius: f64, rounded_corners: f64) -> f64 {
    let theta = (1.0 / 101.0_f64.sqrt()).det_acos();
    let section = radius * radius * ((101.0_f64.sqrt() + 1.0) / 10.0 - (std::f64::consts::PI - theta) / 2.0);
    29840.0 + rounded_corners * section * 2.0
}

/// #37045: a fillet mirrored or patterned onto a corner that already has its own round was applied
/// to the nearest other edge. It is refused, naming the fillet, and the part stays as it was; also
/// for a round small enough that its faces pass 0.15 from the old corner.
#[test]
fn a_fillet_copied_onto_a_rounded_corner_is_refused_and_rounds_no_other_edge() {
    let copies = [
        ("solid.mirror", json!({"plane": "YZ", "features": ["Fillet2"]}), "mirrored"),
        ("solid.pattern.rectangular", json!({"features": ["Fillet2"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 24}), "patterned"),
    ];
    for radius in [2.0, 0.3] {
        let mut s = plate_with_a_symmetric_pocket();
        run(&mut s, "solid.fillet", json!({"body": "Body1", "edges": [[12, -4, 10]], "radius": radius}));
        run(&mut s, "solid.fillet", json!({"body": "Body1", "edges": [[-12, -4, 10]], "radius": radius}));
        for (command, params, verb) in &copies {
            let why = s.execute(command, params).unwrap_err().to_string();
            let position = format!("the {verb} position of its edge");
            for part in ["Fillet2 has no edge at (12.000, -4.000, 10.000) to round", position.as_str(), "may already be rounded"] {
                assert!(why.contains(part), "{command} at {radius}, {part}: {why}");
            }
            let v = volume(&mut s);
            assert!((v - pocket_plate_volume(radius, 2.0)).abs() < 1e-3, "{command} at {radius}: {v}");
        }
    }
}

/// #37045: a copied round of a circular rim still builds where the image is that of another rim.
/// The plate 60 × 20 × 10 has two holes of radius R = 5 made apart, 30 apart. A round of radius
/// r = 1 on a rim takes off a square of side r less a quarter disc centred at its far corner,
/// turned about the hole's axis: by Pappus, 2π (r² (R + r / 2) − (π r² / 4)(R + r − 4r / 3π)).
#[test]
fn a_patterned_round_of_a_hole_rim_rounds_the_other_holes_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [-30, -10, 0]}));
    for x in [15, -15] {
        run(&mut s, "solid.hole", json!({"position": [x, 0, 10], "diameter": 10, "depth": 10}));
    }
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 1}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Fillet1"], "axis": {"dir": [0, 0, 1]}, "count": 2}));
    let round = 2.0 * PI * (5.5 - PI / 4.0 * (6.0 - 4.0 / (3.0 * PI)));
    let want = 12000.0 - 500.0 * PI - 2.0 * round;
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: a round patterned to a hole whose size was changed takes that hole's rim, which passes
/// 0.1 from the copied point. The box 40 × 20 × 10 has holes of radius R = 2 and 2.1 through it,
/// 10 apart: 8000 − (4 + 4.41) × 10π. A round of radius r = 0.5 takes 2π (r² (R + r / 2) −
/// (π r² / 4)(R + r − 4r / 3π)) off a rim, by Pappus: 0.7118 and 0.7455 mm³. It leaves 7734.335.
#[test]
fn a_round_patterned_to_a_hole_of_another_size_rounds_its_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 10}));
    for (x, diameter) in [(-10, 4.0), (0, 4.2)] {
        run(&mut s, "solid.hole", json!({"position": [x, 0, 10], "direction": [0, 0, -1], "diameter": diameter, "depth": 10}));
    }
    run(&mut s, "solid.fillet", json!({"edges": [[-8, 0, 10]], "radius": 0.5}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Fillet1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10}));
    let round = |rim: f64| 2.0 * PI * (0.25 * (rim + 0.25) - PI / 16.0 * (rim + 0.5 - 2.0 / (3.0 * PI)));
    let want = 8000.0 - 84.1 * PI - round(2.0) - round(2.1);
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: a round of r = 0.5 patterned 10 along to a hole 10.2 along, so its point passes 0.17 from
/// that hole's rim, takes the rim: no other edge that runs the same way is near. The box
/// 30 × 20 × 10 has two holes of radius R = 2 through it: 6000 − 80π. A round takes 2π (r² (R + r / 2)
/// − (π r² / 4)(R + r − 4r / 3π)) off a rim, by Pappus: 0.7118 mm³. It leaves 5747.249.
#[test]
fn a_round_patterned_to_a_hole_off_its_spacing_rounds_its_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 30, "width": 20, "height": 10}));
    for x in [0.0, 10.2] {
        run(&mut s, "solid.cylinder", json!({"base": [x, 0, -1], "radius": 2, "height": 12, "operation": "cut"}));
    }
    run(&mut s, "solid.fillet", json!({"edges": [[2, 0, 10]], "radius": 0.5}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Fillet1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10}));
    let round = 2.0 * PI * (0.25 * 2.25 - PI / 16.0 * (2.5 - 2.0 / (3.0 * PI)));
    let want = 6000.0 - 80.0 * PI - 2.0 * round;
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: a round or chamfer of 1 mirrored onto a corner that has a chamfer of 0.2 is refused: the
/// chamfer's two edges run the same way, one on each side of the old corner and as far from it. The
/// part stays the box of 8000 less that chamfer, 0.2 × 0.2 / 2 × 10, and the first blend, a prism of
/// 1 × 1 / 2 × 10 or (1 − π / 4) × 10.
#[test]
fn a_blend_mirrored_onto_a_corner_with_a_small_chamfer_is_refused() {
    for (command, size, each, verb) in [("solid.chamfer", "distance", 5.0, "chamfer"), ("solid.fillet", "radius", 10.0 - 2.5 * PI, "round")] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 10}));
        run(&mut s, "solid.chamfer", json!({"edges": [[20, -10, 5]], "distance": 0.2, "name": "Small"}));
        let mut blend = json!({"edges": [[-20, -10, 5]], "name": "Blend"});
        blend[size] = json!(1);
        run(&mut s, command, blend);
        let why = s.execute("solid.mirror", &json!({"features": ["Blend"], "plane": "YZ"})).unwrap_err().to_string();
        assert!(why.contains(&format!("Blend has no edge at (20.000, -10.000, 5.000) to {verb}")), "{why}");
        let v = volume(&mut s);
        assert!((v - (8000.0 - 0.2 - each)).abs() < 1e-3, "{command}: {v}");
    }
}

/// #37045: a round or chamfer of 1 on an upright edge, mirrored in a plane 0.01 off the middle of
/// the box, lands 0.02 off the edge across from it and still takes that edge. Each chamfer takes a
/// prism of 1 × 1 / 2 × 10 off the box of 8000, each round (1 − π / 4) × 10.
#[test]
fn a_blend_mirrored_in_a_plane_off_the_middle_takes_the_edge_across() {
    for (command, size, each) in [("solid.chamfer", "distance", 5.0), ("solid.fillet", "radius", 10.0 - 2.5 * PI)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 10}));
        let mut blend = json!({"edges": [[-20, -10, 5]], "name": "Blend"});
        blend[size] = json!(1);
        run(&mut s, command, blend);
        run(&mut s, "solid.mirror", json!({"features": ["Blend"], "plane": {"origin": [0.01, 0, 0], "normal": [1, 0, 0]}}));
        let v = volume(&mut s);
        assert!((v - (8000.0 - 2.0 * each)).abs() < 1e-3, "{command}: {v}");
    }
}

/// #37045: a round or chamfer of 1 on an edge 10 high, mirrored to an edge 4 high: its point, 5 up,
/// is 1 past that edge's end and as near to the two level edges that end there. It takes the
/// upright one. The step takes 5 × 20 × 6 off the box of 8000: 7400. A chamfer takes 1 / 2 off the
/// section of both edges and a round 1 − π / 4, along 10 + 4.
#[test]
fn a_blend_mirrored_to_a_shorter_edge_takes_that_edge() {
    for (command, size, section) in [("solid.chamfer", "distance", 0.5), ("solid.fillet", "radius", 1.0 - PI / 4.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 10}));
        run(&mut s, "solid.box", json!({"corner": [15, -11, 4], "length": 6, "width": 22, "height": 7, "operation": "cut"}));
        let v = volume(&mut s);
        assert!((v - 7400.0).abs() < 1e-6, "the step: {v}");
        let mut blend = json!({"edges": [[-20, -10, 5]], "name": "Blend"});
        blend[size] = json!(1);
        run(&mut s, command, blend);
        run(&mut s, "solid.mirror", json!({"features": ["Blend"], "plane": "YZ"}));
        let v = volume(&mut s);
        assert!((v - (7400.0 - 14.0 * section)).abs() < 1e-3, "{command}: {v}");
    }
}

/// #37045: rounds patterned 24 along to a slot 24.2 or 23.8 along take that slot's edges. The slots are
/// drawn with ends of radius R = 2.5 and a straight part of 1, so the round edge at an end runs on
/// smoothly from the straight one, and lies as near across from the copy's point. The plate
/// 52 × 40 × 8 less two slots of (5 + 6.25π) × 8 is 16560 − 100π. A round of r = 0.5 takes
/// 2 (r² − π r² / 4) off the straight edges and 2π (r² (R + r / 2) − (π r² / 4)(R + r − 4r / 3π)) off
/// the round ones, by Pappus, at each slot. It leaves 16243.865.
#[test]
fn rounds_patterned_to_a_short_slot_off_its_spacing_take_its_edges() {
    for centre in [24.2, 23.8] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-14, -20, 0], "length": 52, "width": 40, "height": 8, "body_name": "P"}));
        for x in [0.0, centre] {
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            for (side, y) in [(2.5, 0.5), (-2.5, -0.5)] {
                run(&mut s, "sketch.line", json!({"points": [[x + side, -y], [x + side, y]]}));
                run(&mut s, "sketch.arc.three_point", json!({"start": [x + side, y], "end": [x - side, y], "through": [x, 6.0 * y]}));
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 8, "operation": "cut", "targets": ["P"]}));
        }
        let v = volume(&mut s);
        assert!((v - (16560.0 - 100.0 * PI)).abs() < 1e-3, "the slots at {centre}: {v}");
        run(&mut s, "solid.fillet", json!({"edges": [[2.5, 0, 8], [0, 3, 8], [-2.5, 0, 8], [0, -3, 8]], "radius": 0.5}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Fillet1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 24}));
        let straight = 2.0 * (0.25 - PI / 16.0);
        let ends = 2.0 * PI * (0.25 * 2.75 - PI / 16.0 * (3.0 - 2.0 / (3.0 * PI)));
        let want = 16560.0 - 100.0 * PI - 2.0 * (straight + ends);
        let v = volume(&mut s);
        assert!((v - want).abs() < 1e-3, "{centre}: {v} {want}");
    }
}

/// #37045: the next edge along the same line is not the copy's. Grooves 3 deep and 0.5 high part
/// the upright edges at x = ±20 into one 2 high and one from 2.5 up. The lower right one is rounded
/// already, so a mirror of the lower left one's round is refused, though the upper right edge is
/// 1.5 from its point, on its line. Two grooves of 3 × 20 × 0.5 leave 7940, two rounds of 1 along
/// 2 take 4 − π off that.
#[test]
fn a_fillet_mirrored_onto_a_rounded_corner_leaves_the_next_edge_along_its_line() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 10}));
    for x in [17, -21] {
        run(&mut s, "solid.box", json!({"corner": [x, -11, 2], "length": 4, "width": 22, "height": 0.5, "operation": "cut"}));
    }
    for x in [20, -20] {
        run(&mut s, "solid.fillet", json!({"edges": [[x, -10, 1]], "radius": 1}));
    }
    let why = s.execute("solid.mirror", &json!({"features": ["Fillet2"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(why.contains("Fillet2 has no edge at (20.000, -10.000, 1.000) to round"), "{why}");
    let v = volume(&mut s);
    assert!((v - (7936.0 + PI)).abs() < 1e-3, "{v}");
}

/// #37045: a groove 1 high, 3 deep, and 20 long halfway up parts the right edge into two pieces 4.5
/// high, and the mirrored chamfer's point lies 0.5 past the end of both. Neither is nearer, so the
/// mirror is refused. The groove takes 60 off the box of 8000 and the first chamfer 1 / 2 × 10.
#[test]
fn a_chamfer_mirrored_between_two_pieces_of_an_edge_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [17, -11, 4.5], "length": 4, "width": 22, "height": 1, "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[-20, -10, 5]], "distance": 1, "name": "Blend"}));
    let why = s.execute("solid.mirror", &json!({"features": ["Blend"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(why.contains("Blend has no edge at (20.000, -10.000, 5.000) to chamfer"), "{why}");
    let v = volume(&mut s);
    assert!((v - 7935.0).abs() < 1e-3, "{v}");
}

/// #37045: a chamfer patterned 24 along y lands at (0.12, 2.3): 0.12 across from the edge x = 0, which
/// ends at y = 1.2, and 0.7 from a slanted edge beside the point. The middle of the slanted one,
/// (0, 3.3), lies on the line of the first, but it is another edge: the nearer one is taken. The outline
/// holds 600.23 by the shoelace formula. Chamfers of 0.2 take 0.02 off along 12 and along 1.2.
#[test]
fn a_patterned_chamfer_is_not_put_on_an_edge_that_crosses_the_line_of_its_own() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let outline = json!([
        [0.12, -27.7],
        [0.12, -15.7],
        [6, -15.7],
        [6, 0],
        [0, 0],
        [0, 1.2],
        [3.5, 1.2],
        [3.5, 2.1],
        [-0.6, 2.5],
        [0.6, 4.1],
        [22, 4.1],
        [22, -27.7],
        [0.12, -27.7]
    ]);
    run(&mut s, "sketch.line", json!({"points": outline}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 9}));
    let v = volume(&mut s);
    assert!((v - 5402.07).abs() < 1e-6, "{v}");
    run(&mut s, "solid.chamfer", json!({"edges": [[0.12, -21.7, 9]], "distance": 0.2, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 24}));
    let v = volume(&mut s);
    assert!((v - (5402.07 - 0.264)).abs() < 1e-3, "{v}");
}

/// #37045: a round of r = 0.308 patterned to a boss turned by 60.4 degrees takes its nearest top edge.
/// The boss's other top edge is turned by only 29.6 degrees, but it is further off. The plate of
/// 60 × 40 × 10 and two bosses of a × b × 5.091 are 24000 + 2 × 5.091 a b, and a round takes
/// (1 − π / 4) r² off along b = 9.163 at each: 24517.709.
#[test]
fn a_round_patterned_to_a_boss_turned_past_60_degrees_takes_its_nearest_edge() {
    let (a, b, h, r) = (5.553, 9.163, 5.091, 0.308);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -20, 0], "length": 60, "width": 40, "height": 10}));
    let (sin, cos) = 60.4_f64.to_radians().det_sin_cos();
    let half = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5), (-0.5, -0.5)];
    let corners: Vec<[f64; 2]> = half.iter().map(|(x, y)| (x * a, y * b)).map(|(x, y)| [-15.0 + x * cos - y * sin, x * sin + y * cos]).collect();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": corners}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": h, "operation": "join"}));
    run(&mut s, "solid.box", json!({"corner": [15.0 - a / 2.0, -b / 2.0, 10], "length": a, "width": b, "height": h, "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[15.0 + a / 2.0, 0, 10.0 + h]], "radius": r, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -30}));
    let want = 24000.0 + 2.0 * a * b * h - 2.0 * (1.0 - PI / 4.0) * r * r * b;
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: the sides of an octagon are not chamfers of a square corner. A chamfer of c = 0.417 on a
/// corner of a square boss, patterned to an octagon boss as high (4.081), lands 0.3 off its corner and
/// takes it. The square of half diagonal 2.383 holds 2 × 2.383², the octagon of radius 2.683
/// 2√2 × 2.683². The chamfer takes c² / 2 off the square corner and c² sin 135° / 2 off the octagon's:
/// 24128.835.
#[test]
fn a_chamfer_patterned_to_a_corner_of_an_octagon_takes_it() {
    let (square, octagon, h, c) = (2.383_f64, 2.683_f64, 4.081, 0.417);
    let root = 2.0_f64.sqrt();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -20, 0], "length": 60, "width": 40, "height": 10}));
    let d = octagon / root;
    let of_square = vec![[15.0 + square, 0.0], [15.0, square], [15.0 - square, 0.0], [15.0, -square], [15.0 + square, 0.0]];
    let of_octagon: Vec<[f64; 2]> =
        [(octagon, 0.0), (d, d), (0.0, octagon), (-d, d), (-octagon, 0.0), (-d, -d), (0.0, -octagon), (d, -d), (octagon, 0.0)]
            .iter()
            .map(|(x, y)| [x - 15.0, *y])
            .collect();
    for outline in [of_square, of_octagon] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": outline}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": h, "operation": "join"}));
    }
    run(&mut s, "solid.chamfer", json!({"edges": [[15.0 + square, 0, 10.0 + h / 2.0]], "distance": c, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -30}));
    let want = 24000.0 + 2.0 * h * (square * square + root * octagon * octagon) - h * c * c / 2.0 * (1.0 + 1.0 / root);
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: the top of a ridge, 3.512 wide between sides that lean 45 degrees, is no chamfer. A chamfer
/// of c = 0.62 patterned from a box lands 0.17 beside its edge and takes it. The plate, the box, and
/// the ridge are 24000 + 3.512 × 16 × 4.968 + (13.448 + 3.512) / 2 × 4.968 × 16, and the chamfers take
/// c² / 2 off the square corner and c² sin 135° / 2 off the ridge's, along 16: 24947.970.
#[test]
fn a_chamfer_patterned_to_the_top_of_a_ridge_takes_its_edge() {
    let c = 0.62;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -20, 0], "length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [13.244, -8, 10], "length": 3.512, "width": 16, "height": 4.968, "operation": "join"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[-21.559, 10], [-8.111, 10], [-13.079, 14.968], [-16.591, 14.968], [-21.559, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    // the plane looks along -y
    run(&mut s, "solid.extrude", json!({"distance": 16, "operation": "join"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[16.756, 0, 14.968]], "distance": c, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -30}));
    let solid = 24000.0 + 3.512 * 16.0 * 4.968 + (13.448 + 3.512) / 2.0 * 4.968 * 16.0;
    let want = solid - 16.0 * c * c / 2.0 * (1.0 + 0.5_f64.sqrt());
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: a ridge turned by 18 degrees, its top 2t = 5.796 wide between sides that lean 50 degrees,
/// takes a chamfer of c = 0.5 patterned from a box on the edge of its top. The plate, the box, and the
/// ridge are 36000 + 2t × 12h + (2t + h tan 50°) × 12h with h = 5.322, and the chamfers take c² / 2 and
/// c² cos 50° / 2 off, along 12: 37142.905.
#[test]
fn a_chamfer_patterned_to_the_top_of_a_turned_ridge_takes_its_edge() {
    let (t, h, c) = (2.898, 5.322, 0.5);
    let (sin, cos) = 18.0_f64.to_radians().det_sin_cos();
    let (lean_sin, lean_cos) = 50.0_f64.to_radians().det_sin_cos();
    let foot = t + h * lean_sin / lean_cos;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [15.0 - t, -6, 10], "length": 2.0 * t, "width": 12, "height": h, "operation": "join"}));
    let plane = json!({"origin": [-14.975 + 6.0 * sin, -6.0 * cos, 10], "x_dir": [cos, sin, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": plane}));
    run(&mut s, "sketch.line", json!({"points": [[-foot, -0.5], [foot, -0.5], [foot, 0], [t, h], [-t, h], [-foot, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    // the plane looks away from the ridge
    run(&mut s, "solid.extrude", json!({"distance": -12, "operation": "join"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[15.0 + t, 0, 10.0 + h]], "distance": c, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -30}));
    let solid = 36000.0 + 24.0 * t * h + 12.0 * h * (t + foot);
    let want = solid - 6.0 * c * c * (1.0 + lean_cos);
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: a round of r = 0.5 on a boss's side that curves inward, patterned to the same boss turned by
/// a quarter turn, takes that side there too: at the point beside the copy it runs 82 degrees from the
/// copied edge. Each boss is 6 × 10 × 4 less the segment of its arc, chord 10 and height 1.5, so
/// R = (25 + 1.5²) / 3 and the segment is R² asin(5 / R) − 5 (R − 1.5). A round takes the integral over
/// u from 0 to r of (r − √(r² − (r − u)²)) 2 (R + u) asin(5 / (R + u)) = 0.567255 off, up to the boss's
/// flat ends. It leaves 36397.4435.
#[test]
fn a_round_patterned_to_a_boss_a_quarter_turn_round_takes_its_curved_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 10}));
    let bosses = [
        ([[18.0, -5.0], [12.0, -5.0], [12.0, 5.0], [18.0, 5.0]], [16.5, 0.0]),
        ([[-10.0, 3.0], [-10.0, -3.0], [-20.0, -3.0], [-20.0, 3.0]], [-15.0, 1.5]),
    ];
    for (corners, through) in bosses {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": corners}));
        run(&mut s, "sketch.arc.three_point", json!({"start": corners[3], "end": corners[0], "through": through}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 4, "operation": "join"}));
    }
    let radius = 27.25 / 3.0;
    let segment = radius * radius * (5.0_f64 / radius).det_asin() - 5.0 * (radius - 1.5);
    let solid = 36000.0 + 8.0 * (60.0 - segment);
    let v = volume(&mut s);
    assert!((v - solid).abs() < 1e-3, "the bosses: {v} {solid}");
    run(&mut s, "solid.fillet", json!({"edges": [[16.5, 0, 14]], "radius": 0.5, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -30}));
    let v = volume(&mut s);
    assert!((v - 36397.4435).abs() < 1e-3, "{v}");
}

/// #37045: a round of r = 0.5 patterned from a box to a cylinder of radius R = 5 that stands 4 off its
/// place takes the whole rim, the only edge there. A round takes (1 − π / 4) r² × 8 off the box and, by
/// Pappus, 2π (r² (R − r / 2) − (π r² / 4)(R − r + 4r / 3π)) off the rim: 36504.082.
#[test]
fn a_round_patterned_to_a_cylinder_off_its_place_takes_the_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [12, -4, 10], "length": 6, "width": 8, "height": 4, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [-12, 4, 10], "radius": 5, "height": 4, "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[18, 0, 14]], "radius": 0.5, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -30}));
    let rim = 2.0 * PI * (0.25 * 4.75 - PI / 16.0 * (4.5 + 2.0 / (3.0 * PI)));
    let want = 36192.0 + 100.0 * PI - 2.0 * (1.0 - PI / 4.0) - rim;
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} {want}");
}

/// #37045: the same mirror onto a corner still sharp rounds it.
#[test]
fn a_fillet_mirrored_onto_the_sharp_image_of_its_corner_rounds_it() {
    let mut s = plate_with_a_symmetric_pocket();
    run(&mut s, "solid.fillet", json!({"body": "Body1", "edges": [[-12, -4, 10]], "radius": "2"}));
    run(&mut s, "solid.mirror", json!({"plane": "YZ", "features": ["Fillet1"]}));
    let v = volume(&mut s);
    assert!((v - pocket_plate_volume(2.0, 2.0)).abs() < 1e-3, "{v}");
}

/// #37045: `mirror-onto-rounded-corner-0.69.0.sc`, saved by the 0.69.0 release, holds the mirror of
/// Fillet2 onto Fillet1's corner, which that release applied to another edge. Built again, the
/// mirror fails and names the fillet.
#[test]
fn a_mirror_onto_a_rounded_corner_saved_by_0_69_0_says_so_when_built_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirror-onto-rounded-corner-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    s.settle_recheck(true);
    let built = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(built["errors"], 1, "{built}");
    let mirror = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Mirror { .. })).unwrap().id;
    let why = run(&mut s, "timeline.inspect", json!({"feature": mirror}))["error"].as_str().unwrap_or_default().to_string();
    assert!(why.contains("Fillet2 has no edge at (12.000, -4.000, 10.000) to round"), "{why}");
}

/// #37045: `mirrored-round-on-a-shorter-edge-0.69.0.sc`, saved by the 0.69.0 release, is the stepped
/// box of `a_blend_mirrored_to_a_shorter_edge_takes_that_edge` (7400 mm³) with its round of 1
/// mirrored to the edge 4 high. The copy's point is 1 past that edge's end, as near to the two level
/// edges that end there, and 0.69.0 rounded the level one along x, 5 long, up to the step's wall. A
/// round takes 1 - π / 4 off the section, so that release's part has lost 10 + 5 of it. The upright
/// edge makes it 10 + 4. The design opens as saved, says that Block came out differently, and Undo
/// shows the round on the upright edge.
#[test]
fn a_round_mirrored_to_a_shorter_edge_saved_by_0_69_0_says_it_came_out_differently() {
    let section = 1.0 - PI / 4.0;
    let (saved, rebuilt) = (7400.0 - 15.0 * section, 7400.0 - 14.0 * section);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirrored-round-on-a-shorter-edge-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let v = volume(&mut s);
    assert!((v - saved).abs() < 1e-6, "shown as saved: {v} against {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let v = volume(&mut s);
    assert!((v - saved).abs() < 1e-6, "kept as saved: {v} against {saved}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let v = volume(&mut s);
    assert!((v - rebuilt).abs() < 1e-6, "rebuilt: {v} against {rebuilt}");
}

/// A plate 60 × 20 × 10 with two bosses 6 × 10 × 5 on it, 24 apart: one about x = 12, and one about
/// x = -12 that is turned by `degrees`. 12000 + 2 × 300 is 12600.
fn plate_with_a_turned_boss(degrees: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -10, 0], "length": 60, "width": 20, "height": 10}));
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    let corners: Vec<[f64; 2]> = [(-3.0, -5.0), (3.0, -5.0), (3.0, 5.0), (-3.0, 5.0), (-3.0, -5.0)]
        .iter()
        .map(|(x, y)| [-12.0 + x * cos - y * sin, x * sin + y * cos])
        .collect();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": corners}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5", "operation": "join"}));
    run(&mut s, "solid.box", json!({"corner": [9, -5, 10], "length": 6, "width": 10, "height": 5, "operation": "join"}));
    s
}

/// A round or chamfer of 1 on the top edge of one boss, patterned to a boss turned by 28 to 44
/// degrees, takes that boss's own top edge: it is the nearest one (#40579). Each edge is 10 long; a chamfer takes a prism of 1 × 1 / 2 × 10 off it, a round
/// (1 − π / 4) × 10.
#[test]
fn a_blend_patterned_to_a_turned_boss_takes_its_edge() {
    for degrees in [28.0, 31.0, -36.0, 44.0] {
        for (command, size, each) in [("solid.chamfer", "distance", 5.0), ("solid.fillet", "radius", 10.0 - 2.5 * PI)] {
            let mut s = plate_with_a_turned_boss(degrees);
            let mut blend = json!({"edges": [[15, 0, 15]], "name": "Blend"});
            blend[size] = json!(1);
            run(&mut s, command, blend);
            run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -24}));
            let v = volume(&mut s);
            assert!((v - (12600.0 - 2.0 * each)).abs() < 1e-3, "{command} at {degrees}: {v}");
        }
    }
}

/// The same with a second boss, 2 × 2 × 5, beside the turned one: its edge is parallel to the copied
/// edge but 1.8 from the copy's point, and the turned edge passes 3 − 3 cos 36° = 0.573 from it. The
/// copy takes the turned one, 10 long, not the neighbour's, 2 long (#40579). 12600 + 20 is 12620.
#[test]
fn a_blend_patterned_to_a_turned_boss_leaves_its_neighbour_alone() {
    for (command, size, each) in [("solid.chamfer", "distance", 5.0), ("solid.fillet", "radius", 10.0 - 2.5 * PI)] {
        let mut s = plate_with_a_turned_boss(36.0);
        run(&mut s, "solid.box", json!({"corner": [-7.2, -1, 10], "length": 2, "width": 2, "height": 5, "operation": "join"}));
        let mut blend = json!({"edges": [[15, 0, 15]], "name": "Blend"});
        blend[size] = json!(1);
        run(&mut s, command, blend);
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -24}));
        let v = volume(&mut s);
        assert!((v - (12620.0 - 2.0 * each)).abs() < 1e-3, "{command}: {v}");
    }
}

/// #40579: `round-patterned-to-a-turned-boss-0.72.0.sc`, saved by the 0.72.0 release, is that plate
/// with the boss turned by 30.735 degrees and a round of 1.253 patterned to it. Built again it is
/// the same part, with nothing to say about it: 12600 less 2 × (1 − π / 4) × 1.253² × 10, to the
/// 0.01 that the corners, written with 4 decimals, leave open.
#[test]
fn a_round_patterned_to_a_turned_boss_saved_by_0_72_0_builds_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-patterned-to-a-turned-boss-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let built = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(built["errors"], 0, "{built}");
    let want = 12600.0 - 2.0 * (1.0 - PI / 4.0) * 1.253 * 1.253 * 10.0;
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-2, "{v} against {want}");
}

/// #37045: the same on bosses only 0.5 high, the second turned by 28 degrees. Its top edge passes
/// 3 − 3 cos 28° = 0.351 from the copy's point and its bottom edge 0.611: the top one is the nearest.
/// A chamfer of 0.2 takes 0.2 × 0.2 / 2 × 10 off each of the two, from 12000 + 2 × 30.
#[test]
fn a_chamfer_patterned_to_a_low_turned_boss_takes_its_top_edge() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -10, 0], "length": 60, "width": 20, "height": 10}));
    let (sin, cos) = 28.0_f64.to_radians().det_sin_cos();
    let corners: Vec<[f64; 2]> = [(-3.0, -5.0), (3.0, -5.0), (3.0, 5.0), (-3.0, 5.0), (-3.0, -5.0)]
        .iter()
        .map(|(x, y)| [-12.0 + x * cos - y * sin, x * sin + y * cos])
        .collect();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": corners}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "0.5", "operation": "join"}));
    run(&mut s, "solid.box", json!({"corner": [9, -5, 10], "length": 6, "width": 10, "height": 0.5, "operation": "join"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[15, 0, 10.5]], "distance": 0.2, "name": "Blend"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Blend"], "dir1": [1, 0, 0], "count1": 2, "spacing1": -24}));
    let v = volume(&mut s);
    assert!((v - (12060.0 - 0.4)).abs() < 1e-3, "{v}");
}

/// #37045: a corner with an unequal chamfer, 0.2 along one face and 0.5 along the other, has its two
/// edges 0.2 and 0.5 from where the corner was, so one is clearly the nearest. It is still what the
/// chamfer left: the faces beyond its two edges are square to each other, as the copied edge's are.
/// The mirror is refused, and the part stays 8000 less 0.2 × 0.5 / 2 × 10 and the first blend.
#[test]
fn a_blend_mirrored_onto_a_corner_with_an_unequal_chamfer_is_refused() {
    for (command, size, each) in [("solid.chamfer", "distance", 5.0), ("solid.fillet", "radius", 10.0 - 2.5 * PI)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -10, 0], "length": 40, "width": 20, "height": 10}));
        run(&mut s, "solid.chamfer", json!({"edges": [[20, -10, 5]], "distance": 0.2, "distance2": 0.5, "name": "Small"}));
        let mut blend = json!({"edges": [[-20, -10, 5]], "name": "Blend"});
        blend[size] = json!(1);
        run(&mut s, command, blend);
        let why = s.execute("solid.mirror", &json!({"features": ["Blend"], "plane": "YZ"})).unwrap_err().to_string();
        assert!(why.contains("Blend has no edge at (20.000, -10.000, 5.000)"), "{why}");
        let v = volume(&mut s);
        assert!((v - (8000.0 - 0.5 - each)).abs() < 1e-3, "{command}: {v}");
    }
}

/// Feature patterns and mirrors reference features by id (#1134): a rename leaves the
/// references alone, and they keep pointing at the same feature (#401).
#[test]
fn renaming_a_source_feature_leaves_pattern_and_mirror_references_alone() {
    let mut s = plate_with_hole();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 0, "name": "Mirror plane"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "Copies"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "Mirror plane", "name": "Mirrored"}));
    let hole = s.doc.find_feature("Hole1").unwrap().id;
    let mirror_plane = s.doc.find_feature("Mirror plane").unwrap().id;
    let renamed = run(&mut s, "timeline.rename", json!({"feature": "Hole1", "name": "Single hole"}));
    assert_eq!(renamed["name"], "Single hole", "{renamed}");
    run(&mut s, "timeline.rename", json!({"feature": "Mirror plane", "name": "Renamed plane"}));
    for feature in ["Copies", "Mirrored"] {
        let inspected = run(&mut s, "timeline.inspect", json!({"feature": feature}));
        assert!(inspected["error"].is_null(), "{feature}: {inspected}");
        assert_eq!(inspected["definition"]["features"], json!([hole]), "{inspected}");
    }
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": "Mirrored"}));
    assert_eq!(inspected["definition"]["plane"], json!({"type": "construction", "feature": mirror_plane}), "{inspected}");
}

/// timeline.edit keeps accepting seed and plane names as input: they resolve to ids (#1134).
#[test]
fn editing_a_pattern_by_seed_name_resolves_it_to_the_id() {
    let mut s = plate_with_hole();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "Copies"}));
    run(&mut s, "timeline.rename", json!({"feature": "Hole1", "name": "Single hole"}));
    run(&mut s, "timeline.edit", json!({"feature": "Copies", "set": {"features": ["Single hole"]}}));
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": "Copies"}));
    assert!(inspected["error"].is_null(), "{inspected}");
    let hole = s.doc.find_feature("Single hole").unwrap().id;
    assert_eq!(inspected["definition"]["features"], json!([hole]), "{inspected}");
    // A name that finds no feature is refused, as the commands that take names refuse it.
    let e = s.execute("timeline.edit", &json!({"feature": "Copies", "set": {"features": ["Nope"]}})).unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
}

/// Whether a job four times the size took at most about twice linear: `pair` times the small job,
/// then the big one. Linear is 4×, the old quadratic costs 16× or more. The load of the other test
/// binaries can rise between the two runs (on a 16-core Mac under `cargo xtask test`, 32 circles
/// took 4.7 s and 128 took 42 s, though both together take 18 s alone), so a pair that misses is
/// measured again, up to three times. Load only ever slows a run, so each size keeps its fastest
/// time and the ratio is taken of those: a retry cannot pass a regression on a small run that a
/// spike happened to slow, once an earlier small run was fast. (A spike on the very first small
/// run can still hide one, as it could before the retries.)
fn scales_linearly(pair: impl FnMut() -> (std::time::Duration, std::time::Duration)) -> Result<(), String> {
    scales_within(8.0, pair)
}

/// `scales_linearly` with the allowed multiple of the small time given: at most `factor` times the
/// fastest small run plus 2 s.
fn scales_within(factor: f64, mut pair: impl FnMut() -> (std::time::Duration, std::time::Duration)) -> Result<(), String> {
    let (mut small, mut big) = (f64::INFINITY, f64::INFINITY);
    let mut runs = Vec::new();
    for _ in 0..3 {
        let (s, b) = pair();
        small = small.min(s.as_secs_f64());
        big = big.min(b.as_secs_f64());
        runs.push(format!("{s:?} then {b:?}"));
        if big < factor * small + 2.0 {
            return Ok(());
        }
    }
    Err(format!("{}; fastest {small:.2} s and {big:.2} s, limit {:.2} s", runs.join(", "), factor * small + 2.0))
}

#[test]
fn scales_linearly_keeps_each_sizes_fastest_run() {
    use std::time::Duration;
    let pairs = |p: Vec<(u64, u64)>| {
        let mut p = p.into_iter().map(|(s, b)| (Duration::from_secs(s), Duration::from_secs(b)));
        move || p.next().unwrap_or((Duration::from_secs(1000), Duration::from_secs(1000)))
    };
    assert!(scales_linearly(pairs(vec![(1, 4)])).is_ok());
    // A big run slowed by load, then a quiet pair.
    assert!(scales_linearly(pairs(vec![(1, 30), (1, 5)])).is_ok());
    // A quadratic cost (16×) whose later small runs a spike slowed: the fast first one still counts.
    let r = scales_linearly(pairs(vec![(1, 16), (3, 16), (3, 16)]));
    assert!(r.as_ref().is_err_and(|e| e.contains("fastest 1.00 s and 16.00 s, limit 10.00 s")), "{r:?}");
}

/// A plate with `n` Ø2 circles drawn in one sketch (16 a row, 6 mm apart) and cut by one extrude:
/// how long the cut took. It runs on its own thread so a hang fails the test instead of CI.
fn sketch_hole_cut(n: usize) -> std::time::Duration {
    use std::time::{Duration, Instant};
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 100, "height": 1, "operation": "new_body", "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "2", "name": "H"}));
    for i in 0..n {
        run(&mut s, "sketch.circle.center", json!({"center": [4 + (i % 16) * 6, 4 + (i / 16) * 6], "diameter": 2}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let t = Instant::now();
        let r =
            s.execute("solid.extrude", &json!({"sketch": "H", "distance": "4", "direction": "negative", "operation": "cut", "targets": ["Plate"]}));
        let took = t.elapsed();
        let v = r.map(|_| volume(&mut s)).map_err(|e| e.to_string());
        let _ = tx.send((v, took));
    });
    let (v, took) = rx.recv_timeout(Duration::from_secs(900)).expect("the cut did not finish within 900 s");
    let n = n as f64;
    let v = v.expect("cut");
    // The measure meshes the bores: each hole reads about 0.06 % small, so allow 0.1 % a hole.
    assert!((v - (200.0 * 100.0 - n * PI)).abs() < n * PI * 1e-3, "{n} holes: {v}");
    took
}

/// Many holes drawn in one sketch and cut by one extrude (#368), the usual way to draw a vent
/// field: 32 took 2 s and 128 took 60 s, though a feature pattern of the same holes is near
/// linear since #261. Linear is 4×. A ratio, not a time: CI runs every test binary at once and is
/// many times slower than a machine running this alone.
#[test]
fn one_extrude_of_many_sketch_circles_scales_linearly() {
    if let Err(missed) = scales_linearly(|| (sketch_hole_cut(32), sketch_hole_cut(128))) {
        panic!("32 circles, then 128, took {missed}");
    }
}

/// A bar with sawtooth teeth cut along one side (#400): the tooth profile drawn once, or all
/// `teeth` in one sketch. Each tooth's slope starts on the previous tooth's wall.
fn sawtooth_bar(teeth: usize, pattern: bool) -> (Session, Option<u64>) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bar"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, 0], "p1": [10, 200]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bar", "distance": 4, "operation": "new", "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Tooth"}));
    if pattern {
        run(&mut s, "sketch.line", json!({"points": [[9, 4.375], [14, 2.5], [14, 4.375]], "closed": true}));
    } else {
        let mut pts = vec![json!([9, 4.375])];
        for k in 0..teeth {
            pts.push(json!([14 + 4 * k, 2.5]));
            pts.push(json!([14 + 4 * k, if k + 1 == teeth { 4.375 } else { 4.0 }]));
        }
        run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
    }
    run(&mut s, "sketch.finish", json!({}));
    // Total thickness 16 mm keeps the sawtooth cut spanning 8 mm on each side of YZ.
    run(&mut s, "solid.extrude", json!({"sketch": "Tooth", "distance": 16, "direction": "symmetric", "operation": "cut", "name": "Tooth cut"}));
    let id = pattern.then(|| {
        let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Tooth cut"], "dir1": [0, 1, 0], "count1": teeth, "spacing1": 4}));
        r["feature"].as_u64().unwrap()
    });
    (s, id)
}

/// A feature pattern of a cut whose copies touch (#400): every copy went through the planar
/// fallback, each left split edges the next copy had to cut through (2110 kernel edges for 333),
/// and 40 teeth took 6.5 s where one sketch of all of them took 0.04 s. The pattern must build
/// what the single cut builds, with no retry and no leftover topology.
#[test]
fn pattern_of_touching_cuts_needs_no_fallback() {
    let (mut s, id) = sawtooth_bar(40, true);
    let result = s.model.result(id.unwrap()).unwrap();
    assert!(result.error.is_none() && result.warning.is_none(), "{result:?}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let (mut one, _) = sawtooth_bar(40, false);
    let single = run(&mut one, "inspect.measure", json!({}));
    // Bar less 40 teeth: in the bar each is a triangle 4 long and 1.5 deep (the slope leaves the
    // top at y = 10), cut 8 mm to each side.
    let want = 20.0 * 200.0 * 4.0 - 40.0 * 0.5 * 4.0 * 1.5 * 16.0;
    for m in [&m, &single] {
        let b = &m["bodies"][0];
        assert!(rel(b["volume_mm3"].as_f64().unwrap(), want) < 1e-9, "{b}");
        assert_eq!(b["kernel"]["edges"], b["edges"], "{b}");
        assert_eq!(b["kernel"]["vertices"], b["vertices"], "{b}");
    }
    for k in ["faces", "edges", "vertices"] {
        assert_eq!(m["bodies"][0][k], single["bodies"][0][k], "{k}");
    }
}

/// A pattern of cuts beside a round, on a bar whose long top edges are rounded, takes the exact
/// planar route for every copy rather than the general boolean's retries: the teeth touch side
/// by side and never reach the rounds (#1197). Retries and volume, not timing (see
/// `scales_linearly`).
#[test]
fn pattern_of_cuts_beside_a_round_needs_no_retries() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, 0, 0], "length": 20, "width": 200, "height": 4, "name": "Bar"}));
    run(&mut s, "solid.fillet", json!({"edges": [[-10, 100, 4], [10, 100, 4]], "radius": 1}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Tooth"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 4], [24, 2], [24, 5], [20, 5]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let cut =
        run(&mut s, "solid.extrude", json!({"sketch": "Tooth", "distance": 16, "direction": "symmetric", "operation": "cut", "name": "Tooth cut"}));
    let teeth =
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Tooth cut"], "dir1": [0, 1, 0], "count1": 40, "spacing1": 4, "name": "Teeth"}));
    for created in [&cut, &teeth] {
        let id = created["feature"].as_u64().unwrap();
        let result = s.model.result(id).unwrap();
        assert!(result.error.is_none() && result.warning.is_none(), "{result:?}");
    }
    // The bar, less the rounds' corners and 40 teeth (a 4 x 2 triangle below the top, 16 wide).
    let expected = 16000.0 - 400.0 * (1.0 - PI / 4.0) - 40.0 * 4.0 * 16.0;
    let v = volume(&mut s);
    assert!(rel(v, expected) < 1e-5, "{v} vs {expected}");
}

/// #2755: a cut cylinder with `targets` cuts only those bodies, and so do its pattern and mirror
/// copies: a body over the plate that the cylinder was told to leave alone keeps its volume.
#[test]
fn copies_of_a_primitive_cut_only_its_targets() {
    let body_volume = |s: &mut Session, name: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": [name]}));
        m["bodies"][0]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    };
    // The command, and the holes in the plate after it (the cylinder's and its copies).
    for (copy, holes) in [
        (json!(["solid.pattern.rectangular", {"features": ["Trou"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}]), 3.0),
        (json!(["solid.mirror", {"features": ["Trou"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}]), 2.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plaque"}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 5], "operation": "new", "body_name": "Voisin"}));
        let cyl = json!({"radius": 3, "height": 30, "base": [10, 10, -5], "operation": "cut", "targets": ["Plaque"], "name": "Trou"});
        run(&mut s, "solid.cylinder", cyl);
        assert!(rel(body_volume(&mut s, "Voisin"), 60000.0) < 1e-9);
        let (id, p) = (copy[0].as_str().unwrap_or_default(), copy[1].clone());
        let r = run(&mut s, id, p);
        assert_eq!(r["changed_bodies"], json!(["Plaque"]), "{id}");
        assert!(rel(body_volume(&mut s, "Voisin"), 60000.0) < 1e-9, "{id} cut Voisin");
        let removed = 60000.0 - body_volume(&mut s, "Plaque");
        assert!(rel(removed, holes * PI * 9.0 * 10.0) < 1e-3, "{id}: {removed} mm³ cut from Plaque");
    }
}

/// #3378: a pattern or mirror of a join whose targets the join merged into one body copies onto
/// that body, as before #2755, instead of looking for the target the join used up. The spoke
/// starts 1 mm inside the hub, so it shares volume with both (one tangent to the hub would only
/// touch it along a line, and the join would keep the hub a body of its own).
#[test]
fn copies_of_a_join_that_merged_its_targets_join_the_merged_body() {
    for (copy, n) in [
        (json!(["solid.pattern.circular", {"features": ["spoke"], "axis": "Y", "count": 5}]), 5.0),
        (json!(["solid.mirror", {"features": ["spoke"], "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}}]), 2.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 66, "height": 3, "base": [0, 0, 0], "axis": "Y", "body_name": "rim"}));
        run(&mut s, "solid.cylinder", json!({"radius": 63, "height": 3, "base": [0, 0, 0], "axis": "Y", "operation": "cut", "targets": ["rim"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 12, "height": 3, "base": [0, 0, 0], "axis": "Y", "body_name": "hub"}));
        let v0 = volume(&mut s);
        let spoke = json!({"length": 53, "width": 3, "height": 2.5, "corner": [11, 0, -1.25], "operation": "join", "targets": ["rim", "hub"], "name": "spoke"});
        run(&mut s, "solid.box", spoke);
        let v1 = volume(&mut s);
        let (id, p) = (copy[0].as_str().unwrap_or_default(), copy[1].clone());
        run(&mut s, id, p);
        let names = run(&mut s, "inspect.measure", json!({}))["bodies"].as_array().map(|b| b.iter().map(|x| x["name"].clone()).collect::<Vec<_>>());
        assert_eq!(names, Some(vec![json!("rim")]), "{id}: one body, the merged rim and hub");
        // Every copy adds what the seed spoke added (curved bodies measure to about 0.02 %; a
        // missing or doubled spoke is about 5 %).
        assert!(rel(volume(&mut s), v0 + n * (v1 - v0)) < 1e-3, "{id}: {} vs {}", volume(&mut s), v0 + n * (v1 - v0));
    }
}

/// A separate rib is not a support for its own seed. Markers use its fitted height,
/// and skipped placements reserve their numbers even for a newly fitted copy.
#[test]
fn new_body_rib_pattern_reconstructs_the_seed_and_names_its_copies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":50,"height":3,"corner":[0,0,0],"body_name":"Base"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":15,"name":"R"}));
    run(&mut s, "sketch.line", json!({"points":[[5,5],[35,5]],"ids":["a"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.rib",
        json!({"sketch":"R","curves":["a"],"direction":"normal","thickness":2,
        "operation":"new","name":"Rib","body_name":"Divider"}),
    );
    let command = "solid.pattern.rectangular";
    // Measure from the seed at y = 5 to 15 short of the plate's far edge at y = 50.
    let mut params = json!({"features":["Rib"],"dir1":[0,1,0],"reference1":{"edge":[20,50,3]},"offset1":15,"count1":4,
        "body_name_template":"Wall {i}","body_name_start":7});
    let markers = s.pattern_markers(command, &params).unwrap();
    assert_eq!(markers.len(), 3);
    for (marker, y) in markers.iter().zip([15.0, 25.0, 35.0]) {
        assert!((marker.positions[0].y - y).abs() < 1e-6);
        assert!((marker.positions[0].z - 9.0).abs() < 1e-6);
    }
    params["skip_members"] = json!([markers[1].member]);
    run(&mut s, command, params);
    assert_eq!(body_names(&s), ["Base", "Divider", "Wall 7", "Wall 9"]);
    for name in ["Divider", "Wall 7", "Wall 9"] {
        assert!(rel(body_volume(&mut s, name), 30.0 * 2.0 * 12.0) < 1e-8);
    }
}

/// #37901: a separate rib joined to its plate by a Combine is patterned with that Combine, and a
/// copy can be skipped. The plate is 40 x 50 x 3 = 6000 mm³. The rib fills the gap from the plate's
/// top (z = 3) to its sketch (z = 15): 30 x 2 x 12 = 720 mm³. Copies stand at y = 15, 25 and 35.
/// Without the copy at y = 15 the plate has three walls: 6000 + 3 x 720 = 8160 mm³. The Combine
/// copies the rib as it found it, so each rib copy also stays as a body of its own, and Keep Tools
/// keeps the first rib too. Skipping the rib's member alone leaves out only that rib copy's own
/// body: the Combine's copies still join all four walls, 6000 + 4 x 720 = 8880 mm³.
#[test]
fn a_separate_rib_and_its_combine_are_patterned_with_a_copy_skipped() {
    let wall = 30.0 * 2.0 * 12.0;
    let member = json!([[2, "Rib", 0]]);
    let cases: [(&str, Value, f64, usize); 5] = [
        ("no skip", json!({}), 4.0, 3),
        ("skip", json!({"skip": [2]}), 3.0, 2),
        ("skip the last", json!({"skip": [4]}), 3.0, 2),
        ("skip two", json!({"skip": [2, 3]}), 2.0, 1),
        ("skip_members", json!({"skip_members": member}), 4.0, 2),
    ];
    for keep_tools in [false, true] {
        for (what, skips, walls, copies) in &cases {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":40,"width":50,"height":3,"corner":[0,0,0],"body_name":"Base"}));
            run(&mut s, "sketch.create", json!({"plane":"XY","offset":15,"name":"R"}));
            run(&mut s, "sketch.line", json!({"points":[[5,5],[35,5]],"ids":["a"]}));
            run(&mut s, "sketch.finish", json!({}));
            run(
                &mut s,
                "solid.rib",
                json!({"sketch":"R","curves":["a"],"direction":"normal","thickness":2,
                "operation":"new","name":"Rib","body_name":"Divider"}),
            );
            run(&mut s, "solid.combine", json!({"target":"Base","tools":["Divider"],"operation":"join","keep_tools":keep_tools,"name":"K"}));
            let mut params = json!({"features":["Rib","K"],"dir1":[0,1,0],"count1":4,"spacing1":10});
            for (key, value) in skips.as_object().unwrap() {
                params[key] = value.clone();
            }
            let r = run(&mut s, "solid.pattern.rectangular", params);
            let what = format!("{what}, keep_tools {keep_tools}");
            assert!(r["error"].is_null(), "{what}: {r}");
            let base = body_volume(&mut s, "Base");
            assert!(rel(base, 6000.0 + *walls * wall) < 1e-8, "{what}: {base}");
            let apart = *copies + usize::from(keep_tools);
            assert_eq!(body_names(&s).len(), 1 + apart, "{what}: {:?}", body_names(&s));
            let total = 6000.0 + (*walls + apart as f64) * wall;
            assert!(rel(volume(&mut s), total) < 1e-8, "{what}: {} against {total}", volume(&mut s));
        }
    }
}

/// A Combine's members are counted by the tool bodies it takes, not by the tool features it names:
/// one extrude of two squares is two tools, so three copies of the Combine are 3 x 2 = 6 members
/// that cannot be picked, whether or not the Combine keeps the tools.
#[test]
fn a_patterned_combine_counts_every_body_of_its_tool_feature() {
    for keep_tools in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":50,"height":3,"corner":[0,0,0],"body_name":"Base"}));
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":3,"name":"P"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[7,7]}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[15,5],"p1":[17,7]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"P","distance":4,"operation":"new","name":"Posts"}));
        assert_eq!(body_names(&s).len(), 3, "{:?}", body_names(&s));
        run(&mut s, "solid.combine", json!({"target":"Base","tool_features":["Posts"],"operation":"join","keep_tools":keep_tools,"name":"K"}));
        let r = run(&mut s, "solid.pattern.rectangular", json!({"features":["Posts"],"dir1":[0,1,0],"count1":4,"spacing1":10}));
        assert!(r["error"].is_null(), "{r}");
        let combine = s.doc.features.iter().find(|feature| feature.name == "K").map(|feature| solidcraft_doc::FeatureId(feature.id));
        let Some((id, solidcraft_doc::FeatureKind::Pattern { pattern, .. })) = s.doc.features.last().map(|f| (f.id, &f.kind)) else {
            panic!("a pattern");
        };
        let state = s.model.state_before(id);
        let catalogue = solidcraft_doc::pattern_member_catalogue(&s.doc, &state, 0, pattern, combine.as_slice(), &[], &[]);
        assert_eq!(catalogue.map(|c| c.unavailable_members).ok(), Some(6), "keep_tools {keep_tools}");
    }
}

/// A separate rib's copy that lies entirely inside the part has no wall to make: it is left out
/// with its number, and the other copies are made. The block is 40 × 20 × 10 = 8000. The sketch
/// is at z = 5 and the line at y = 25, beside the block, so the wall 30 long, 2 thick and 3 deep
/// is 180. A copy 15 nearer is at y = 10, its whole wall (y 9 to 11) inside the block; one 30
/// nearer is at y = −5, outside it again, and 180. The mirror in y = 17.5 puts its copy at y = 10.
#[test]
fn new_body_rib_copies_buried_in_the_part_are_left_out() {
    let ribbed = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10,"corner":[0,0,0],"name":"Box","body_name":"Block"}));
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":5,"name":"R"}));
        run(&mut s, "sketch.line", json!({"points":[[5,25],[35,25]],"ids":["a"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.rib",
            json!({"sketch":"R","curves":["a"],"direction":"normal","depth":3,"thickness":2,
            "operation":"new","name":"Rib","body_name":"Divider"}),
        );
        s
    };
    let pattern = |count: u32| {
        json!({"features":["Rib"],"dir1":[0,-1,0],"spacing1":15,"count1":count,"name":"Copies",
            "body_name_template":"Wall {i}","body_name_start":7})
    };
    let note = "copy 2 of `Rib` lies entirely inside the part and was left out";

    let mut s = ribbed();
    let reply = run(&mut s, "solid.pattern.rectangular", pattern(3));
    assert_eq!(reply["warning"].as_str(), Some(note), "{reply}");
    // The buried copy keeps its number: the copy after it is still the second one named.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        assert_eq!(body_names(s), ["Block", "Divider", "Wall 8"]);
        for (name, expected) in [("Block", 8000.0), ("Divider", 180.0), ("Wall 8", 180.0)] {
            assert!(rel(body_volume(s, name), expected) < 1e-8, "{name}");
        }
    }

    let mut s = ribbed();
    let reply = run(&mut s, "solid.mirror", json!({"features":["Rib"],"plane":{"origin":[0,17.5,0],"normal":[0,1,0]}}));
    assert_eq!(reply["warning"].as_str(), Some(note), "{reply}");
    assert_eq!(body_names(&s), ["Block", "Divider"]);
    assert!(rel(body_volume(&mut s, "Divider"), 180.0) < 1e-8);

    // Widened to 40, the block holds the original too: no wall is left anywhere, so refused.
    let mut s = ribbed();
    let reply = run(&mut s, "solid.pattern.rectangular", pattern(2));
    let id = reply["feature"].as_u64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature":"Box","set":{"width":"40"}}));
    let error = s.model.result(id).unwrap().error.clone();
    assert!(error.is_some(), "{:?}", s.model.result(id));
}

/// A buried copy of a separate rib keeps its stored name where the pattern or mirror also copies
/// something else, here a cut, so the copy after it keeps its own. The block is 40 × w × 10 and
/// the plate 10 × 45 × 10 = 4500, above and clear of the ribs. A 2 × 2 notch through the plate
/// at y = 30, and its copies 15 and 30 nearer, take 3 × 40, leaving 4380. The rib's wall at
/// y = 25 is 30 × 2 × 3 = 180. At w = 5 both its copies, at y = 10 and y = −5, are beside the block; at w = 20 the one at
/// y = 10 is inside it. Mirrored in y = 17.5, that rib lands at y = 10, buried, and a second rib
/// at y = 40 lands at y = −5, outside.
#[test]
fn buried_rib_copies_in_mixed_plans_keep_the_other_copies_names() {
    let rib = |s: &mut Session, sketch: &str, y: u32, name: &str, body: &str| {
        run(s, "sketch.create", json!({"plane":"XY","offset":5,"name":sketch}));
        run(s, "sketch.line", json!({"points":[[5,y],[35,y]],"ids":["a"]}));
        run(s, "sketch.finish", json!({}));
        run(
            s,
            "solid.rib",
            json!({"sketch":sketch,"curves":["a"],"direction":"normal","depth":3,"thickness":2,
            "operation":"new","name":name,"body_name":body}),
        );
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":5,"height":10,"corner":[0,0,0],"name":"Box","body_name":"Block"}));
    run(
        &mut s,
        "solid.box",
        json!({"length":10,"width":45,"height":10,"corner":[100,-5,50],"operation":"new_body","name":"Base","body_name":"Plate"}),
    );
    rib(&mut s, "R", 25, "Rib", "Divider");
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":20,"corner":[102,30,45],"operation":"cut","targets":["Plate"],"name":"Notch"}));
    let reply = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features":["Rib","Notch"],"dir1":[0,-1,0],"spacing1":15,"count1":3,"name":"Copies","body_names":["Wall A","Wall B"]}),
    );
    assert_eq!(reply["warning"].as_str(), None, "{reply}");
    assert_eq!(body_names(&s), ["Block", "Plate", "Divider", "Wall A", "Wall B"]);

    let id = reply["feature"].as_u64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature":"Box","set":{"width":"20"}}));
    let note = "copy 2 of `Rib` lies entirely inside the part and was left out";
    assert_eq!(s.model.result(id).unwrap().warning.as_deref(), Some(note));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        assert_eq!(body_names(s), ["Block", "Plate", "Divider", "Wall B"]);
        for (name, expected) in [("Plate", 4380.0), ("Divider", 180.0), ("Wall B", 180.0)] {
            assert!(rel(body_volume(s, name), expected) < 1e-8, "{name}");
        }
    }
    run(&mut s, "timeline.edit", json!({"feature":"Box","set":{"width":"5"}}));
    assert_eq!(body_names(&s), ["Block", "Plate", "Divider", "Wall A", "Wall B"]);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10,"corner":[0,0,0],"name":"Box","body_name":"Block"}));
    rib(&mut s, "R", 25, "Rib", "Divider");
    rib(&mut s, "Q", 40, "Second", "Other");
    let reply = run(
        &mut s,
        "solid.mirror",
        json!({"features":["Rib","Second"],"plane":{"origin":[0,17.5,0],"normal":[0,1,0]},"body_names":["Wall A","Wall B"]}),
    );
    assert_eq!(reply["warning"].as_str(), Some(note), "{reply}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&s, &reopened] {
        assert_eq!(body_names(s), ["Block", "Divider", "Other", "Wall B"]);
    }
}

/// #4593: a rib is the source of a pattern or mirror. Each copy is built again where it is, its
/// walls run until they meet the body there. An 80 × 80 × 5 plate with a 16 × 16 × 30 boss in the
/// middle; the rib's triangle (8, 5)-(8, 25)-(30, 5) in the XZ plane, 4 thick, is 880 mm³.
#[test]
fn patterns_and_mirrors_of_a_rib() {
    use cad_values::Vec3;
    let rib = 0.5 * 22.0 * 20.0 * 4.0;
    let ribbed = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 5, "corner": [-40, -40, 0]}));
        run(&mut s, "solid.box", json!({"length": 16, "width": 16, "height": 30, "corner": [-8, -8, 0], "operation": "join"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"}));
        run(&mut s, "sketch.line", json!({"points": [[8, 25], [30, 5]], "ids": ["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = volume(&mut s);
        run(&mut s, "solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4, "name": "Rib"}));
        assert!(rel(volume(&mut s), before + rib) < 1e-6, "the rib itself");
        (s, before)
    };
    // The issue's step: a circular pattern of the rib (here four, a quarter turn apart).
    let (mut s, before) = ribbed();
    run(&mut s, "solid.pattern.circular", json!({"features": ["Rib"], "axis": {"origin": [0, 0, -100], "dir": [0, 0, 1]}, "count": 4, "angle": 360}));
    let ribs = [Vec3::new(12.0, 0.0, 8.0), Vec3::new(0.0, 12.0, 8.0), Vec3::new(-12.0, 0.0, 8.0), Vec3::new(0.0, -12.0, 8.0)];
    let check = |s: &Session, inside: &[Vec3]| {
        let st = s.world_state().unwrap();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        assert_eq!(st.bodies.len(), 1);
        let body = &st.bodies[0].body;
        for p in inside {
            assert_eq!(body.classify_point(*p).unwrap(), solidcraft_kernel::PointClass::Inside, "a rib at {p:?}");
            // Beside it, across its thickness: no material (clear of the boss too).
            let side = if p.y == 0.0 { Vec3::new(0.0, 3.0, 0.0) } else { Vec3::new(3.0, 0.0, 0.0) };
            assert_eq!(body.classify_point(*p + side).unwrap(), solidcraft_kernel::PointClass::Outside, "nothing beside the rib at {p:?}");
        }
    };
    check(&s, &ribs);
    assert!(rel(volume(&mut s), before + 4.0 * rib) < 1e-6, "four ribs: {} vs {}", volume(&mut s), before + 4.0 * rib);
    // A mirror of the rib across YZ.
    let (mut s, before) = ribbed();
    run(&mut s, "solid.mirror", json!({"features": ["Rib"], "plane": {"origin": [0, 0, 0], "normal": [1, 0, 0]}}));
    check(&s, &[ribs[0], ribs[2]]);
    assert!(rel(volume(&mut s), before + 2.0 * rib) < 1e-6, "two ribs: {} vs {}", volume(&mut s), before + 2.0 * rib);
}

/// #395: a pattern or mirror of features takes a pattern or mirror of features as a source: it
/// copies what that one made (its copies, not its source). The issue's design: a 40 × 30 × 20
/// box with a hole `H` at (−15, −10) and `Pat`, two more holes along x at 10 mm steps.
#[test]
fn patterns_and_mirrors_of_patterns_and_mirrors() {
    use cad_values::Vec3;
    let hole = PI * 1.5 * 1.5 * 20.0;
    let design = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [-20, -15, 0], "name": "Box"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Spot"}));
        run(&mut s, "sketch.circle.center", json!({"center": [-15, -10], "radius": 1.5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Spot", "through_all": true, "operation": "cut", "name": "H"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "Pat"}));
        s
    };
    let across_xz = json!({"origin": [0, 0, 0], "normal": [0, 1, 0]});
    let across_yz = json!({"origin": [0, 0, 0], "normal": [1, 0, 0]});
    // Each case: the steps after `design`, the holes there must be, and the spots that must
    // stay material.
    type Case = (Vec<(&'static str, Value)>, Vec<[f64; 2]>, Vec<[f64; 2]>);
    let cases: Vec<(&str, Case)> = vec![
        // The issue's step: the mirror of `Pat` is its two copies mirrored.
        (
            "mirror of a pattern",
            (vec![("solid.mirror", json!({"features": ["Pat"], "plane": across_xz}))], vec![[-5.0, 10.0], [5.0, 10.0]], vec![[-15.0, 10.0]]),
        ),
        // With its source too: the six holes the issue expects.
        (
            "mirror of a hole and its pattern",
            (
                vec![("solid.mirror", json!({"features": ["H", "Pat"], "plane": across_xz}))],
                vec![[-15.0, 10.0], [-5.0, 10.0], [5.0, 10.0]],
                vec![[15.0, 10.0]],
            ),
        ),
        (
            "pattern of a pattern",
            (
                vec![("solid.pattern.rectangular", json!({"features": ["Pat"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20}))],
                vec![[-5.0, 10.0], [5.0, 10.0]],
                vec![[-15.0, 10.0]],
            ),
        ),
        (
            "mirror of a mirror",
            (
                vec![
                    ("solid.mirror", json!({"features": ["H"], "plane": across_yz, "name": "Mir"})),
                    ("solid.mirror", json!({"features": ["Mir"], "plane": across_xz})),
                ],
                vec![[15.0, -10.0], [15.0, 10.0]],
                vec![[-15.0, 10.0]],
            ),
        ),
        (
            "pattern of a mirror",
            (
                vec![
                    ("solid.mirror", json!({"features": ["H"], "plane": across_yz, "name": "Mir"})),
                    ("solid.pattern.rectangular", json!({"features": ["Mir"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20})),
                ],
                vec![[15.0, -10.0], [15.0, 10.0]],
                vec![[-15.0, 10.0]],
            ),
        ),
    ];
    for (what, (steps, holes, material)) in cases {
        let mut s = design();
        let before = volume(&mut s);
        for (id, p) in steps {
            run(&mut s, id, p);
        }
        for r in &s.model.results {
            assert!(r.error.is_none(), "{what}: {}: {:?}", r.name, r.error);
        }
        let st = s.world_state().unwrap();
        assert_eq!(st.bodies.len(), 1, "{what}");
        let body = &st.bodies[0].body;
        for [x, y] in &holes {
            assert_eq!(body.classify_point(Vec3::new(*x, *y, 10.0)).unwrap(), solidcraft_kernel::PointClass::Outside, "{what}: a hole at ({x}, {y})");
            assert_eq!(
                body.classify_point(Vec3::new(*x, *y + 2.5, 10.0)).unwrap(),
                solidcraft_kernel::PointClass::Inside,
                "{what}: material beside ({x}, {y})"
            );
        }
        for [x, y] in &material {
            assert_eq!(body.classify_point(Vec3::new(*x, *y, 10.0)).unwrap(), solidcraft_kernel::PointClass::Inside, "{what}: no hole at ({x}, {y})");
        }
        // The listed holes the steps added (in the last two cases `Mir` made the first of them).
        let added = holes.len();
        // Measured on the body's mesh, like the other tests here: to 1e-5 of the whole body.
        let after = volume(&mut s);
        let want = before - added as f64 * hole;
        assert!(rel(after, want) < 1e-5, "{what}: {after} mm³, {added} more holes than {before} = {want}");
    }
}

/// #6508: a mirror or pattern that lists a pattern without the feature that pattern repeats
/// copies only that pattern's copies (#395), and says so, naming what to add; the copies are as
/// before. A 100 × 40 × 10 block (40000 mm³) with a 2 × 2 × 1 pocket (4 mm³) at (0, 15) on top.
#[test]
fn a_copy_of_a_pattern_without_its_source_says_what_to_add() {
    let block = |count: u32, alignment: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "center": [0, 0, 5]}));
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 1, "center": [0, 15, 9.5], "operation": "cut", "name": "Pocket"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": count, "spacing1": 10, "alignment": alignment, "name": "Pat"}),
        );
        s
    };
    let check = |s: &mut Session, reply: &Value, warning: Option<&str>, want: f64, what: &str| {
        for r in &s.model.results {
            assert!(r.error.is_none(), "{what}: {}: {:?}", r.name, r.error);
        }
        let id = reply["feature"].as_u64().unwrap();
        assert_eq!(s.model.result(id).unwrap().warning.as_deref(), warning, "{what}");
        assert_eq!(reply["warning"].as_str(), warning, "{what}: {reply}");
        assert_eq!(s.world_state().unwrap().bodies.len(), 1, "{what}");
        let got = volume(s);
        assert!((got - want).abs() < 1e-6, "{what}: {got} mm³, expected {want}");
    };
    // The issue's design: five pockets centred, mirrored across XZ. The mirror makes the four
    // copies' images, not the pocket's: 9 pockets, as before.
    let mut s = block(5, "center");
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Pat"], "plane": "XZ"}));
    let note = "copies only the copies `Pat` made, not `Pocket` itself: add `Pocket` to mirror it too";
    check(&mut s, &reply, Some(note), 40000.0 - 9.0 * 4.0, "mirror of the pattern");
    // The pocket listed with it: all 10 pockets and nothing to say.
    let mut s = block(5, "center");
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Pocket", "Pat"], "plane": "XZ"}));
    check(&mut s, &reply, None, 40000.0 - 10.0 * 4.0, "mirror of the pocket and the pattern");
    // A pattern of the pattern (three along x, two rows along −y) repeats the two copies only: 5
    // pockets, not 6.
    let mut s = block(3, "right");
    let reply = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Pat"], "dir1": [0, -1, 0], "count1": 2, "spacing1": 10}));
    let note = "copies only the copies `Pat` made, not `Pocket` itself: add `Pocket` to repeat it too";
    check(&mut s, &reply, Some(note), 40000.0 - 5.0 * 4.0, "pattern of the pattern");
    // Two features left out are named in one note. A second pocket at (−40, 10) patterned with
    // the first (two of each) and mirrored: 4 pockets and the images of the 2 copies.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "center": [0, 0, 5]}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 1, "center": [0, 15, 9.5], "operation": "cut", "name": "Pocket"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 1, "center": [-40, 10, 9.5], "operation": "cut", "name": "Pocket2"}));
    let pair = json!({"features": ["Pocket", "Pocket2"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Pat"});
    run(&mut s, "solid.pattern.rectangular", pair);
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Pat"], "plane": "XZ"}));
    let note = "copies only the copies `Pat` made, not `Pocket` and `Pocket2` themselves: add them to mirror them too";
    check(&mut s, &reply, Some(note), 40000.0 - 6.0 * 4.0, "mirror of a pattern of two pockets");
}

/// A gear's tooth extruded To Object up to the disc's top, patterned 6 times: after the disc is
/// made twice as thick, every copy reaches the new top like the tooth itself, so the whole part
/// doubles (#2121). The copies kept the 5 mm height of the face where it was picked.
#[test]
fn copies_of_a_to_object_extrude_follow_the_moved_face() {
    let mut s = Session::default();
    for (id, p) in [
        ("sketch.create", json!({"plane":"XY","name":"Disc"})),
        ("sketch.circle.center", json!({"center":[0,0],"radius":20})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance":5})),
        ("sketch.create", json!({"plane":"XY","name":"Tooth"})),
        ("sketch.rectangle.two_point", json!({"p0":[18,-2],"p1":[24,2]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Tooth","profiles":[0],"to":[0,0,5],"operation":"join"})),
        ("solid.pattern.circular", json!({"features":["Extrude2"],"axis":"Z","count":6,"angle":"360 deg"})),
    ] {
        run(&mut s, id, p);
    }
    let thin = volume(&mut s);
    run(&mut s, "timeline.edit", json!({"feature":"Extrude1","set":{"extent.distance":"10 mm"}}));
    let thick = volume(&mut s);
    assert!(rel(thick, 2.0 * thin) < 1e-6, "5 mm: {thin} mm³, 10 mm: {thick} mm³ (expected {})", 2.0 * thin);
}

/// A curved To Object end comes from the seed's inputs, even if the target has since been removed.
#[test]
fn copies_of_an_extrude_keep_its_curved_end_after_removing_the_target() {
    let mut seed = Session::default();
    for (command, params) in [
        ("solid.cylinder", json!({"base":[-20,0,30],"axis":[1,0,0],"radius":10,"height":40,"body_name":"Bar"})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-4,-5],"p1":[4,5]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[0,0,20],"to_offset":-2,"body_name":"Post","name":"Seed"})),
        ("solid.remove", json!({"bodies":["Bar"]})),
    ] {
        run(&mut seed, command, params);
    }
    let post = volume(&mut seed);
    for (command, params) in [
        ("solid.mirror", json!({"features":["Seed"],"plane":{"origin":[0,0,30],"normal":[0,0,1]}})),
        ("solid.pattern.rectangular", json!({"features":["Seed"],"dir1":[1,0,0],"count1":2,"spacing1":15})),
    ] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&seed.doc.to_json()).unwrap());
        run(&mut s, command, params);
        let total = volume(&mut s);
        // Both transforms preserve volume and keep the copies disjoint from the seed.
        assert!(rel(total, 2.0 * post) < 1e-6, "{command}: {total} mm³, expected {} mm³", 2.0 * post);
        let bodies = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(bodies["body_count"], 2);
        let copy = &bodies["bodies"][1];
        assert_eq!(copy["closed"], true);
        assert_eq!(copy["face_types"]["cylinder"], 1, "the copied cap must stay curved: {copy}");
    }
}

/// The curve ends partly on a box joined to the cylinder. A later edit or removal of that
/// reference must not rebind the clipped face's ordinal to a different face or lose its name.
#[test]
fn a_copied_extrude_names_trimmed_faces_from_the_seed_reference() {
    let mut seed = Session::default();
    for (command, params) in [
        ("solid.cylinder", json!({"base":[-5,0,30],"axis":[1,0,0],"radius":10,"height":10,"body_name":"Bar"})),
        ("solid.box", json!({"corner":[4,-6,18],"length":9,"width":12,"height":19,"operation":"join","targets":["Bar"]})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-4,-3],"p1":[10,3]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[0,0,20],"operation":"new","name":"Seed","body_name":"Post"})),
    ] {
        run(&mut seed, command, params);
    }
    for edit in [
        None,
        Some(("solid.box", json!({"corner":[8,-6,17],"length":3,"width":12,"height":10,"operation":"join","targets":["Bar"]}))),
        Some(("solid.remove", json!({"bodies":["Bar"]}))),
    ] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&seed.doc.to_json()).unwrap());
        if let Some((command, params)) = edit {
            run(&mut s, command, params);
        }
        run(&mut s, "solid.mirror", json!({"features":["Seed"],"plane":{"origin":[0,0,30],"normal":[0,0,1]},"body_name":"Copy"}));
        let check = |s: &mut Session, z: f64| {
            let faces = run(s, "model.faces", json!({"body":"Copy"}));
            let face = faces["faces"].as_array().unwrap().iter().find(|f| f["name"] == "F2:-z").expect("the reference box's underside");
            assert_eq!(face["exact"], true, "{face}");
            assert!(face["plane_normal"][2].as_f64().unwrap() < -0.999, "{face}");
            assert!((face["centroid"][2].as_f64().unwrap() - z).abs() < 1e-8, "{face}");
        };
        // Reflection of the reference box's underside at Z = 18 across Z = 30.
        check(&mut s, 42.0);
        let saved = s.model.saved(&s.doc).expect("a valid model can be saved");
        let mut reopened = Session::opened((*s.doc).clone(), Some(&saved));
        check(&mut reopened, 42.0);
        run(&mut reopened, "solid.offset_face", json!({"faces":["F2:-z"],"distance":0.25,"body":"Copy"}));
        check(&mut reopened, 41.75);
    }
}

/// Old designs may name the same pocket wall with a longer qualifier when replay used the
/// Plate's original pocket as the stop instead of the removed Bar. Keep saved offsets working.
#[test]
fn a_saved_offset_still_finds_a_numbered_wall_of_a_patterned_to_object_cut() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.cylinder", json!({"base":[-5,0,30],"axis":[1,0,0],"radius":10,"height":10,"body_name":"Bar"})),
        ("solid.box", json!({"corner":[4,-6,18],"length":9,"width":12,"height":19,"operation":"join","targets":["Bar"]})),
        ("solid.box", json!({"corner":[-15,-10,-5],"length":90,"width":20,"height":29,"body_name":"Plate"})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-4,-3],"p1":[10,3]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[0,0,20],"operation":"cut","targets":["Plate"],"name":"Seed"})),
        ("solid.remove", json!({"bodies":["Bar"]})),
        ("solid.pattern.rectangular", json!({"features":["Seed"],"dir1":[1,0,0],"count1":3,"spacing1":25})),
    ] {
        run(&mut s, command, params);
    }
    for (rank, x, other) in [(1, 21.0, 46.0), (2, 46.0, 21.0)] {
        let mut edited = Session::new((*s.doc).clone());
        run(&mut edited, "solid.offset_face", json!({"faces":[[x,0,10]],"distance":0.25,"body":"Plate"}));
        let mut doc = (*edited.doc).clone();
        // The same point with the name saved by the unpatched release, before cold reopening.
        doc.features.last_mut().unwrap().face_names = vec![format!("F7:side:l4#[F1:side,F7:start]#{rank}")];
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        let result = reopened.model.results.last().unwrap();
        assert!(result.error.is_none(), "{:?}", result.error);
        let faces = run(&mut reopened, "model.faces", json!({"body":"Plate"}));
        let has_wall = |x: f64| {
            faces["faces"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["name"].as_str().is_some_and(|n| n.starts_with("F7:side:l4")) && (f["centroid"][0].as_f64().unwrap() - x).abs() < 1e-8)
        };
        assert!(has_wall(x + 0.25) && has_wall(other), "only the selected wall moves: {faces}");
    }
}

/// Respacing the pattern moves the walls a stored reference numbered: the reference follows the
/// wall of its stored number, never the wall that now stands where the reference was picked
/// (the replay shortens the walls' qualifiers, so the number is what still names one).
#[test]
fn a_respaced_pattern_offset_follows_the_numbered_wall_not_the_old_place() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.cylinder", json!({"base":[-5,0,30],"axis":[1,0,0],"radius":10,"height":10,"body_name":"Bar"})),
        ("solid.box", json!({"corner":[4,-6,18],"length":9,"width":12,"height":19,"operation":"join","targets":["Bar"]})),
        ("solid.box", json!({"corner":[-15,-10,-5],"length":90,"width":20,"height":29,"body_name":"Plate"})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-4,-3],"p1":[10,3]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[0,0,20],"operation":"cut","targets":["Plate"],"name":"Seed"})),
        ("solid.remove", json!({"bodies":["Bar"]})),
        ("solid.pattern.rectangular", json!({"features":["Seed"],"dir1":[1,0,0],"count1":3,"spacing1":25,"name":"Copied"})),
    ] {
        run(&mut s, command, params);
    }
    // The second wall (at x=46) offset by the name the unpatched release saved for it, with its
    // point on that wall, then the pattern respaced over the same span: four pockets, and the
    // third now stands at the stored point's place (x=46). The reference must stay with the
    // second wall (now at x=100/3-4), not move to the third. The pick is the point the unpatched
    // release stored for that wall (its nearest face point), an input, not an expectation.
    let mut edited = Session::new((*s.doc).clone());
    run(&mut edited, "solid.offset_face", json!({"faces":[[46.0, 0.0, 2.5835622624235026]],"distance":0.25,"body":"Plate"}));
    let mut doc = (*edited.doc).clone();
    doc.features.last_mut().unwrap().face_names = vec!["F7:side:l4#[F1:side,F7:start]#2".to_string()];
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    assert!(reopened.model.results.last().unwrap().error.is_none());
    run(&mut reopened, "timeline.edit", json!({"feature":"Copied","set":{"pattern.count1":4,"pattern.spacing1":"50 / 3"}}));
    let faces = run(&mut reopened, "model.faces", json!({"body":"Plate"}));
    let l4 = |faces: &serde_json::Value| {
        faces["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["name"].as_str().is_some_and(|n| n.starts_with("F7:side:l4")))
            .map(|f| f["centroid"][0].as_f64().unwrap())
            .collect::<Vec<f64>>()
    };
    let walls = l4(&faces);
    let has = |x: f64| walls.iter().any(|w| (*w - x).abs() < 1e-6);
    assert!(has(100.0 / 3.0 - 4.0 + 0.25) && has(46.0) && has(50.0 / 3.0 - 4.0), "the second wall moved, the others stayed: {walls:?}");
    assert!(!walls.iter().any(|w| (*w - 46.25).abs() < 1e-6), "the wall at the stored point's place stayed: {walls:?}");
    // Spacing the pattern out without adding a pocket moves the wall away from the stored
    // point entirely: the reference still follows it (the name, not the place, is its identity).
    run(&mut reopened, "timeline.edit", json!({"feature":"Copied","set":{"pattern.count1":3,"pattern.spacing1":30}}));
    let faces = run(&mut reopened, "model.faces", json!({"body":"Plate"}));
    let walls = l4(&faces);
    assert!(
        walls.iter().any(|w| (*w - 56.25).abs() < 1e-6) && walls.iter().any(|w| (*w - 26.0).abs() < 1e-6),
        "the named wall followed the wider spacing: {walls:?}"
    );
}

/// A bare name an unpatched release stored for a mirrored cap now matches the pieces of the
/// face every copy ended on. A name saved after this change asks for a reselection rather than
/// follow a stored point an edit could move onto another copy's piece; a name saved before (the
/// plain marker the format step writes) still means the one piece its saved point lies on, and
/// a point on no piece or on several still asks. The same offset picked by its point alone
/// always works.
#[test]
fn a_bare_name_of_a_mirrored_cap_resolves_only_the_way_it_was_saved() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.cylinder", json!({"base":[-5,0,30],"axis":[1,0,0],"radius":10,"height":10,"body_name":"Bar"})),
        ("solid.box", json!({"corner":[4,-6,18],"length":9,"width":12,"height":19,"operation":"join","targets":["Bar"]})),
        ("solid.box", json!({"corner":[-15,-10,-5],"length":90,"width":20,"height":6,"body_name":"Plate"})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-4,-3],"p1":[10,3]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[0,0,20],"operation":"join","targets":["Plate"],"name":"Seed"})),
        // A later join changes the far side of the stop without touching the face the seed
        // ended on: the mirrored cap keeps the seed's shape either way.
        ("solid.box", json!({"corner":[-4,-6,35],"length":9,"width":12,"height":5,"operation":"join","targets":["Bar"]})),
        ("solid.mirror", json!({"features":["Seed"],"plane":{"origin":[16,0,0],"normal":[1,0,0]}})),
    ] {
        run(&mut s, command, params);
    }
    // The pick the unpatched release stored on the mirrored cap (its nearest face point): an
    // input recorded by that release, not an expectation.
    let pick = [35.37603890040617, -0.9068032957160501, 20.041199480716624];
    let plate = |s: &mut Session| {
        let measured = run(s, "inspect.measure", json!({}));
        measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Plate").unwrap().clone()
    };
    // The plate as it is before either offset: the refused result must be exactly this, not
    // merely different from the offset control.
    let mut plain = Session::new((*s.doc).clone());
    let plain = plate(&mut plain);
    // The same offset picked by its point alone, which every build resolves, is the control.
    let mut control = Session::new((*s.doc).clone());
    run(&mut control, "solid.offset_face", json!({"faces":[pick],"distance":0.25,"body":"Plate"}));
    let control = plate(&mut control);
    assert!(
        rel(control["volume_mm3"].as_f64().unwrap(), plain["volume_mm3"].as_f64().unwrap()) > 1e-6,
        "the control actually offsets: {control} {plain}"
    );
    // The bare name the unpatched release saved for the mirrored cap, with the pick on it: the
    // copy's cap and the original's are now two pieces of the face they both ended on, and the
    // pieces of one stem can be pieces of several faces, so a name saved after this change asks
    // for a reselection rather than follow a pick an edit could have moved onto another copy's
    // piece. The plain marker the format step writes on an older design's features keeps such a
    // stored name meaning the one piece its saved point lies on: the cap the release that saved
    // it picked there, found again with no reselection.
    let mut edited = Session::new((*s.doc).clone());
    run(&mut edited, "solid.offset_face", json!({"faces":[pick],"distance":0.25,"body":"Plate"}));
    let mut doc = (*edited.doc).clone();
    doc.features.last_mut().unwrap().face_names = vec!["F1:side".to_string()];
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    let result = reopened.model.results.last().unwrap();
    let error = result.error.as_ref().map(|e| format!("{e:?}")).unwrap_or_default();
    assert!(result.error.is_some() && error.contains("reselect"), "a name saved after the change asks for a reselection: {error}");
    let refused = plate(&mut reopened);
    assert!(
        rel(refused["volume_mm3"].as_f64().unwrap(), plain["volume_mm3"].as_f64().unwrap()) < 1e-9,
        "the refused design keeps the unoffset plate exactly: {refused} {plain}"
    );
    // The same stored name in a design saved before the change, the marker the format step
    // writes on it: it finds the cap its saved point lies on and offsets it, exactly as the
    // unpatched release did. A point on no piece still asks.
    doc.features.last_mut().unwrap().plain_face_names = true;
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    let result = reopened.model.results.last().unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    let found = plate(&mut reopened);
    assert!(
        rel(found["volume_mm3"].as_f64().unwrap(), control["volume_mm3"].as_f64().unwrap()) < 1e-9,
        "the plain name offsets the same cap the point does: {found} {control}"
    );
    let mut off: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    off["features"].as_array_mut().unwrap().last_mut().unwrap()["faces"] = json!([[75.0, 0.0, 20.0]]);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&off.to_string()).unwrap());
    let result = reopened.model.results.last().unwrap();
    let error = result.error.as_ref().map(|e| format!("{e:?}")).unwrap_or_default();
    assert!(result.error.is_some() && error.contains("reselect"), "a point on no piece still asks: {error}");
}

/// A two-sided To Object cut, both of its stops removed before the pattern: every copy keeps
/// the seed's curved end and the seed's flat start, so the whole pattern removes exactly what
/// the seed's own pocket removed, once per pocket.
#[test]
fn a_pattern_of_a_two_sided_to_object_cut_whose_stops_are_removed_keeps_both_ends() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.cylinder", json!({"base":[-5,0,30],"axis":[1,0,0],"radius":10,"height":10,"body_name":"Bar"})),
        ("solid.box", json!({"corner":[4,-6,18],"length":9,"width":12,"height":19,"operation":"join","targets":["Bar"]})),
        // The lower stop: its top face at z = -3 ends side two.
        ("solid.box", json!({"corner":[-6,-4,-8],"length":20,"width":8,"height":5,"body_name":"Floor"})),
        ("solid.box", json!({"corner":[-15,-10,-5],"length":90,"width":20,"height":29,"body_name":"Plate"})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-4,-3],"p1":[10,3]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[0,0,20],"to2":[0,0,-3],"operation":"cut","targets":["Plate"],"name":"Seed"})),
        ("solid.remove", json!({"bodies":["Bar","Floor"]})),
        ("solid.pattern.rectangular", json!({"features":["Seed"],"dir1":[1,0,0],"count1":3,"spacing1":25})),
    ] {
        run(&mut s, command, params);
    }
    let volume = |s: &mut Session| {
        let measured = run(s, "inspect.measure", json!({}));
        measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Plate").unwrap()["volume_mm3"].as_f64().unwrap()
    };
    let faces = run(&mut s, "model.faces", json!({"body":"Plate"}));
    let cylinder = faces["faces"].as_array().unwrap().iter().filter(|f| f["cylinder"].is_object()).count();
    assert_eq!(cylinder, 3, "the seed's pocket and both copies keep their curved ends: {faces}");
    let walls = faces["faces"].as_array().unwrap().iter().filter(|f| f["name"].as_str().is_some_and(|n| n.starts_with("F8:side:l4"))).count();
    assert_eq!(walls, 2, "both copies cut their own pocket walls: {faces}");
    // The seed's own pocket (rolled back to before the pattern) is the measure of a copy. The
    // pattern's first instance lands on the seed's own place and cuts nothing new, so count 3
    // makes two copies beside it.
    let pattern_volume = volume(&mut s);
    run(&mut s, "timeline.rollback", json!({"position": 7}));
    let seed_volume = volume(&mut s);
    run(&mut s, "timeline.rollback", json!({"position": 5}));
    let plain_volume = volume(&mut s);
    let pocket = plain_volume - seed_volume;
    assert!(
        pocket > 0.0 && rel(seed_volume - pattern_volume, 2.0 * pocket) < 1e-9,
        "two copies remove twice the seed's pocket: {pattern_volume} {seed_volume} {pocket}"
    );
}

/// #30177: a copy of an Extrude To Next ends where its seed ends, on the near face of the slab
/// over both of them. Before, the copy was built against the model with the seed's own post in
/// it, started inside that post and ran on through the slab to its far face.
#[test]
fn a_pattern_of_a_to_next_extrude_ends_its_copies_where_the_seed_ends() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.box", json!({"corner":[0,0,50],"length":60,"width":40,"height":5,"operation":"new","body_name":"Slab"})),
        ("sketch.create", json!({"plane":"XY","name":"Base"})),
        ("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[20,20]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Base","to_next":true,"operation":"new","name":"Up","body_name":"Post"})),
        ("solid.pattern.rectangular", json!({"features":["Up"],"dir1":[1,0,0],"count1":2,"spacing1":20})),
    ] {
        run(&mut s, command, params);
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 3, "the slab, the post and its copy: {measured}");
    for b in bodies.iter().filter(|b| b["name"] != "Slab") {
        let top = b["bbox"]["max"][2].as_f64().unwrap_or(f64::NAN);
        let v = b["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        // A 10 x 10 post from z = 0 up to the slab's near face at z = 50.
        assert!((top - 50.0).abs() < 1e-6 && rel(v, 5000.0) < 1e-9, "{} ends on the slab's near face: top {top}, volume {v}", b["name"]);
    }
}

/// Capturing a later position of the end face does not move an earlier To Object end.
#[test]
fn a_copied_extrude_uses_the_to_face_at_the_seed_position() {
    let mut s = Session::default();
    for (command, params) in [
        ("component.create", json!({"name":"Stop","grounded":false})),
        ("solid.cylinder", json!({"base":[-20,0,20],"axis":[1,0,0],"radius":10,"height":40,"body_name":"Bar"})),
        ("component.activate", json!({"component":"root"})),
        ("occurrence.move", json!({"occurrence":"Stop:1","translate":[0,0,10],"capture":false})),
        ("component.capture_position", json!({})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[4,-5],"p1":[12,5]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[8,0,20],"to_offset":-2,"name":"Seed","body_name":"Post"})),
        // Leave the occurrence unpinned so the historical evaluation frame, not a pick-time
        // transform, decides where the face is. The two captures differ by 15 mm.
        ("timeline.edit", json!({"feature":"Seed","set":{"extent.picked_placements":[]}})),
        ("occurrence.move", json!({"occurrence":"Stop:1","translate":[0,0,15],"capture":false})),
        ("component.capture_position", json!({})),
        ("solid.mirror", json!({"features":["Seed"],"plane":"YZ","body_name":"Copy"})),
    ] {
        run(&mut s, command, params);
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    let volume = |name: &str| measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap()["volume_mm3"].as_f64().unwrap();
    // Integral of 8 (30 - sqrt(12² - y²)) over y in [-5, 5]: the radius-12 offset of the
    // original cylinder. Using the second capture would add 8 × 10 × 15 mm³ instead.
    let expected = 8.0 * (300.0 - 5.0 * 119.0_f64.sqrt() - 144.0 * (5.0_f64 / 12.0).det_asin());
    for name in ["Post", "Copy"] {
        assert!(rel(volume(name), expected) < 1e-8, "{name}: {measured}");
    }
}

/// The moved reference and its seed both disappear before the replay. Incremental evaluation
/// must still invalidate the copy, and the model cache must agree with a cold rebuild.
#[test]
fn a_copied_extrude_follows_a_moved_reference_removed_before_the_copy() {
    let mut s = Session::default();
    for (command, params) in [
        ("component.create", json!({"name":"Stock","grounded":false})),
        ("solid.box", json!({"corner":[10,0,0],"length":10,"width":10,"height":5,"body_name":"Blank"})),
        ("component.activate", json!({"component":"root"})),
        ("occurrence.copy", json!({"occurrence":"Stock:1","translate":[20,0,10]})),
        ("occurrence.copy", json!({"occurrence":"Stock:1","translate":[90,0,10]})),
        ("solid.mirror", json!({"bodies":["Blank (Stock:3)"],"plane":"YZ","name":"ReflectUnrelated","body_name":"Unrelated"})),
        ("solid.mirror", json!({"bodies":["Blank (Stock:2)"],"plane":"YZ","name":"ReflectStop","body_name":"Stop"})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-38,2],"p1":[-36,4]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","to":[-37,3,10],"name":"Seed","body_name":"Post"})),
        ("solid.remove", json!({"bodies":["Stop","Post","Unrelated"]})),
        ("solid.mirror", json!({"features":["Seed"],"plane":"XZ","name":"Replay","body_name":"Copy"})),
    ] {
        run(&mut s, command, params);
    }
    let check = |s: &mut Session, height: f64| {
        let measured = run(s, "inspect.measure", json!({}));
        let copy = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Copy").unwrap();
        assert!(rel(copy["volume_mm3"].as_f64().unwrap(), 4.0 * height) < 1e-9, "{copy}");
        assert!(rel(copy["bbox"]["max"][2].as_f64().unwrap(), height) < 1e-9, "{copy}");
    };
    check(&mut s, 10.0);
    // Moving another pose-only copy, also removed before Replay, must not rebuild Replay's tool.
    let copy = s.model.state().body("Copy").unwrap().body.clone();
    let mut doc = (*s.doc).clone();
    doc.occurrences.iter_mut().find(|o| o.name == "Stock:3").unwrap().transform[3][2] = 17.0;
    s.model.evaluate(&doc);
    s.doc = Arc::new(doc.clone());
    assert!(s.model.state().body("Copy").unwrap().body.same(&copy), "an unrelated placement invalidated the copy");
    check(&mut s, 10.0);
    // Now move the occurrence whose reflection is the actual end reference.
    doc.occurrences.iter_mut().find(|o| o.name == "Stock:2").unwrap().transform[3][2] = 17.0;
    s.model.evaluate(&doc);
    s.doc = Arc::new(doc.clone());
    check(&mut s, 17.0);
    let mut cold = Session::new(doc.clone());
    check(&mut cold, 17.0);
    let saved = s.model.saved(&doc).expect("a valid model can be saved");
    assert!(solidcraft_doc::Model::adopt(&doc, &saved).is_ok(), "the saved model must be reusable");
    let mut reopened = Session::opened(doc, Some(&saved));
    check(&mut reopened, 17.0);
}

/// Through All still reaches the current target if a later join makes the copy's side deeper.
#[test]
fn a_mirrored_from_object_through_all_cut_reaches_the_thicker_target() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.box", json!({"corner":[-20,-10,0],"length":40,"width":20,"height":5,"body_name":"Plate"})),
        ("sketch.create", json!({"plane":"XY","name":"Profile"})),
        ("sketch.rectangle.two_point", json!({"p0":[-12,-2],"p1":[-8,2]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch":"Profile","from":[0,0,0],"through_all":true,"operation":"cut","targets":["Plate"],"name":"Seed"})),
        ("solid.box", json!({"corner":[5,-5,4],"length":10,"width":10,"height":16,"operation":"join"})),
        ("solid.mirror", json!({"features":["Seed"],"plane":"YZ"})),
    ] {
        run(&mut s, command, params);
    }
    // 40 × 20 plate, 5 thick, plus a 10 × 10 pad 15 above it. The original and mirrored
    // 4 × 4 cuts go through 5 and 20 mm, respectively.
    let expected = 40.0 * 20.0 * 5.0 + 10.0 * 10.0 * 15.0 - 4.0 * 4.0 * (5.0 + 20.0);
    let actual = volume(&mut s);
    assert!(rel(actual, expected) < 1e-9, "expected {expected} mm³, got {actual} mm³");
}

/// The lid of #11792: a boss (`Extrude1`) joined to a half-ring, and a cut (`Extrude2`) that starts
/// on the boss's `F5:bottom` face. Mirroring both across the front plane copies the boss and the
/// cut, so the part gains what the two features added a second time.
#[test]
fn mirror_of_a_boss_and_a_cut_from_its_face_makes_both_copies() {
    let text = include_str!("../../../../examples/regressions/mirror_from_object_lid.json");
    let open = |through: i64| {
        let mut value: Value = serde_json::from_str(text).unwrap_or_default();
        if let Some(features) = value.get_mut("features").and_then(Value::as_array_mut) {
            features.retain(|f| f.get("id").and_then(Value::as_i64).is_some_and(|id| id <= through));
        }
        let doc = solidcraft_doc::Document::from_json(&value.to_string()).unwrap_or_else(|e| panic!("{e}"));
        Session::opened(doc, None)
    };
    let ring = volume(&mut open(4));
    let mut s = open(6);
    let lid = volume(&mut s);
    run(&mut s, "solid.mirror", json!({"features":["Extrude1","Extrude2"],"plane":"XZ"}));
    let both = volume(&mut s);
    let want = lid + (lid - ring);
    assert!(rel(both, want) < 1e-6, "ring {ring} mm³, lid {lid} mm³, mirrored {both} mm³ (expected {want})");
}

/// #23564: a post joined to a plate, a slot cut into the post's wall, and a circular pattern of
/// both about the post's own axis. Each copy of the post lies on the post, so it re-added the
/// material the original slot had removed: only the three copies of the slot were left. The
/// pattern copies the post before the slot, as the timeline made them, so all four slots stay.
#[test]
fn a_pattern_of_a_join_and_a_later_cut_keeps_the_original_cut() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 300, "width": 300, "height": 40}));
    run(&mut s, "solid.cylinder", json!({"radius": 44, "height": 120, "base": [150, 150, 40], "operation": "join"}));
    run(&mut s, "solid.box", json!({"corner": [190, 147, 110], "length": 40, "width": 6, "height": 40, "operation": "cut"}));
    let r = run(
        &mut s,
        "solid.pattern.circular",
        json!({"features": ["Cylinder1", "Box2"], "axis": {"face": [194, 150, 45]}, "count": 4, "angle": "270 deg"}),
    );
    assert!(r["error"].is_null(), "{r}");
    // One slot takes, over its 6 mm width and 40 mm height, the post's wall beyond x = 40 mm
    // from the axis: the integral of sqrt(44² - y²) - 40 over y in [-3, 3], times 40.
    let (r0, a) = (44.0f64, 3.0f64);
    let slot = 40.0 * (a * (r0 * r0 - a * a).sqrt() + r0 * r0 * (a / r0).det_asin() - 2.0 * a * 40.0);
    let want = 300.0 * 300.0 * 40.0 + PI * r0 * r0 * 120.0 - 4.0 * slot;
    let v = volume(&mut s);
    assert!(rel(v, want) < 1e-6, "{v} mm³, expected {want} mm³ (four slots of {slot} mm³)");
    // The original slot keeps its own faces, named as the cut's (no instance after them).
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}));
    let names: Vec<&str> = faces["faces"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str()).collect();
    for role in ["+y", "-y", "+z", "-z", "-x"] {
        let name = format!("F3:{role}");
        assert!(names.contains(&name.as_str()), "no face {name} in {names:?}");
    }
}

/// #30184: #23564 with a post made as a new body and a pattern that joins its copies. The copies
/// of the post join the post only after the pattern's copies are made, so they filled the original
/// slot in: Body2 kept only the copies' slots. With a slot that names the post, each copy of the
/// slot cut only its own copy of the post, and the join filled those slots in too. With `join` the
/// original slot keeps its five faces and Body2 has the faces it has without `join`.
#[test]
fn a_joined_pattern_of_a_new_body_and_a_later_cut_keeps_the_original_cut() {
    let faces_of_post = |join: bool, named: bool, moved: bool| {
        let mut s = Session::default();
        if moved {
            run(&mut s, "component.create", json!({"name": "Unit"}));
        }
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 300, "width": 300, "height": 40}));
        run(&mut s, "solid.cylinder", json!({"radius": 44, "height": 120, "base": [150, 150, 40], "operation": "new_body"}));
        let mut slot = json!({"corner": [190, 147, 110], "length": 40, "width": 6, "height": 40, "operation": "cut"});
        if named {
            slot["targets"] = json!(["Body2"]);
        }
        run(&mut s, "solid.box", slot);
        let r = run(
            &mut s,
            "solid.pattern.circular",
            json!({"features": ["Cylinder1", "Box2"], "axis": {"face": [194, 150, 45]}, "count": 4, "angle": "270 deg", "join": join}),
        );
        assert!(r["error"].is_null(), "{r}");
        // Every copy of the slot cuts its own post: none of them is reported as removing nothing.
        assert!(r["warning"].is_null(), "join {join}, named {named}, moved {moved}: {r}");
        if moved {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "occurrence.ground", json!({"occurrence": 2, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": 2, "translate": [60, 0, 0]}));
        }
        let faces = run(&mut s, "model.faces", json!({"body": "Body2"}));
        let names: Vec<String> = faces["faces"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str().map(str::to_owned)).collect();
        let post = s.model.state().body("Body2").map(|b| b.body.clone());
        assert!(post.is_some_and(|b| !b.is_surface() && solidcraft_kernel::validity(&b).ok()), "Body2 is not a valid solid");
        let m = run(&mut s, "inspect.measure", json!({}));
        assert!(m["bodies"].as_array().into_iter().flatten().all(|b| b["closed"] == true), "{m}");
        let slot_id = s.doc.features.iter().find(|f| f.name == "Box2").map_or(0, |f| f.id);
        (names, m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN), slot_id)
    };
    // The plate and the post with four slots, each as in the test above for a joined post.
    let (r0, a) = (44.0f64, 3.0f64);
    let slot = 40.0 * (a * (r0 * r0 - a * a).sqrt() + r0 * r0 * (a / r0).det_asin() - 2.0 * a * 40.0);
    let want = 300.0 * 300.0 * 40.0 + PI * r0 * r0 * 120.0 - 4.0 * slot;
    // With `moved`, it is all built in a component that is then moved 60 mm along x, as in
    // `window_pattern_with_a_rail`: the post's tools and the slot's lie in that component's frame.
    for (named, moved) in [(false, false), (true, false), (false, true), (true, true)] {
        let (apart, _, _) = faces_of_post(false, named, moved);
        let (joined, joined_volume, slot_id) = faces_of_post(true, named, moved);
        for role in ["+y", "-y", "+z", "-z", "-x"] {
            let name = format!("F{slot_id}:{role}");
            assert!(joined.contains(&name), "named {named}, moved {moved}: no face {name} in {joined:?}");
        }
        // The post's side, top and bottom, and five faces for each of its slots (a slot's +x end
        // lies outside the post): joined, all four, 3 + 4 * 5. Apart, an unnamed slot's copies cut
        // every post they reach, and the posts lie on each other, so Body2 has all four too; a slot
        // that names the post is copied onto each copy of it, so Body2 keeps its own: 3 + 5.
        let apart_faces = if named { 8 } else { 23 };
        assert_eq!((joined.len(), apart.len()), (23, apart_faces), "named {named}, moved {moved}: joined {joined:?}, apart {apart:?}");
        assert!(rel(joined_volume, want) < 1e-6, "named {named}, moved {moved}: {joined_volume} mm³, expected {want} mm³ (four slots of {slot} mm³)");
    }
}

/// #30184: a joined pattern of a new block and a cut that runs 20 mm past it, into the copy's
/// place. Each copy of the block keeps all but its own copy's notch, with or without `join`: the
/// copy touching the block (spacing 10), 1 mm apart (11) or well apart (20). Only what a copy puts
/// back into the original cut is cut from it again, never the rest of the original cut's tool.
/// With `moved`, it is all built in a component, which is then moved 60 mm along x, so the
/// block's tools and the cut's are built in that component's frame, not the design's.
#[test]
fn a_joined_pattern_cuts_a_new_body_copy_only_where_it_fills_the_original_cut() {
    let volume_with = |spacing: f64, join: bool, moved: bool| {
        let mut s = Session::default();
        if moved {
            run(&mut s, "component.create", json!({"name": "Unit"}));
        }
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"corner": [8, 4, 5], "length": 22, "width": 2, "height": 10, "operation": "cut"}));
        let r = run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["Box1", "Box2"], "dir1": [1, 0, 0], "count1": 2, "spacing1": spacing, "join": join}),
        );
        assert!(r["error"].is_null(), "{r}");
        if moved {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "occurrence.ground", json!({"occurrence": 2, "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": 2, "translate": [60, 0, 0]}));
        }
        volume(&mut s)
    };
    // Each block loses the notch at its +x end, x 8 to 10, y 4 to 6, z 5 to 10: 2 * 2 * 5 mm³.
    let want = 2.0 * (1000.0 - 20.0);
    for moved in [false, true] {
        for spacing in [10.0, 11.0, 20.0] {
            for join in [false, true] {
                let v = volume_with(spacing, join, moved);
                assert!(rel(v, want) < 1e-9, "moved {moved}, spacing {spacing}, join {join}: {v} mm³, expected {want} mm³");
            }
        }
    }
}

/// #30184: a joined pattern, count 3, of a new block and a cut that names it and runs 20 mm past
/// it, at a spacing of 9 mm, so each block overlaps the next. Each copy of the cut cuts its own
/// block, and its notch is kept where the next block lies on it: the joined blocks, x 0 to 28,
/// lose three whole notches, x 8, 17 and 26 to 2 mm more. No copy's tool cuts another block.
#[test]
fn a_joined_pattern_of_overlapping_new_bodies_cuts_each_copy_by_its_own_named_cut() {
    let volume_with = |join: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
        run(&mut s, "solid.box", json!({"corner": [8, 4, 5], "length": 22, "width": 2, "height": 10, "operation": "cut", "targets": ["Body1"]}));
        let r = run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["Box1", "Box2"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 9, "join": join}),
        );
        assert!(r["error"].is_null(), "{r}");
        assert!(r["warning"].is_null(), "join {join}: {r}");
        volume(&mut s)
    };
    // A notch is x 2 by y 2 by z 5 mm. Apart, three blocks of 1000 mm³ with one notch each.
    let notch = 2.0 * 2.0 * 5.0;
    let apart = volume_with(false);
    assert!(rel(apart, 3.0 * (1000.0 - notch)) < 1e-9, "apart: {apart} mm³");
    let joined = volume_with(true);
    let want = 28.0 * 10.0 * 10.0 - 3.0 * notch;
    assert!(rel(joined, want) < 1e-9, "joined: {joined} mm³, expected {want} mm³");
}

/// #37125: a whole bar copied with its patterned pockets, whose cut names the bar. Each copy of the
/// inner pattern's pockets cuts the copy of the bar it belongs to: they cut the original bar again,
/// where its pockets already were, so the copy kept the first pocket only. The same with a mirror,
/// with a joined pattern, with a fillet in each pocket, with the row made by a pattern of a pattern,
/// and for a copy of the copies.
#[test]
fn a_copied_part_keeps_every_pocket_of_a_nested_pattern_that_names_its_body() {
    // Runs the bar and one pocket, then `copies`, and gives each body's volume and face count.
    let bodies_after = |named: bool, copies: &[(&str, serde_json::Value)]| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "name": "Base", "body_name": "A"}));
        let mut pocket = json!({"length": 2, "width": 4, "height": 4, "corner": [4, 3, 6], "operation": "cut", "name": "Pocket"});
        if named {
            pocket["targets"] = json!(["A"]);
        }
        run(&mut s, "solid.box", pocket);
        for (command, params) in copies {
            let r = run(&mut s, command, params.clone());
            assert!(r["error"].is_null(), "named {named}, {command}: {r}");
            assert!(r["warning"].is_null(), "named {named}, {command}: {r}");
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().cloned().unwrap_or_default();
        bodies.iter().map(|b| (b["volume_mm3"].as_f64().unwrap_or(f64::NAN), b["faces"].as_u64().unwrap_or(0))).collect::<Vec<_>>()
    };
    let rect = "solid.pattern.rectangular";
    let row = (rect, json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 10, "name": "Row"}));
    let part = json!(["Base", "Pocket", "Row"]);
    let whole = (rect, json!({"features": part, "dir1": [0, 1, 0], "count1": 3, "spacing1": 30, "name": "Whole"}));
    let mirror = ("solid.mirror", json!({"features": part, "plane": {"origin": [0, -10, 0], "normal": [0, 1, 0]}}));
    // The same four pockets, 10 mm apart, made two at a time.
    let pair = (rect, json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "Pair"}));
    let pairs = (rect, json!({"features": ["Pocket", "Pair"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Row"}));
    let deep = (rect, json!({"features": ["Base", "Pocket", "Pair", "Row"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
    let twice = (rect, json!({"features": ["Base", "Pocket", "Row", "Whole"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 30}));
    let joined = (rect, json!({"features": part, "dir1": [0, 1, 0], "count1": 2, "spacing1": 10, "join": true}));

    // A bar of 40 x 10 x 10 mm with four pockets of 2 x 4 x 4 mm: 6 faces, and 5 for each pocket.
    let (volume, faces) = (4000.0 - 4.0 * 32.0, 6 + 4 * 5);
    for named in [false, true] {
        for (what, copies, count) in [
            ("pattern", vec![row.clone(), whole.clone()], 3),
            ("mirror", vec![row.clone(), mirror.clone()], 2),
            ("pattern of a pattern", vec![pair.clone(), pairs.clone(), deep.clone()], 2),
            ("copy of the copies", vec![row.clone(), whole.clone(), twice.clone()], 6),
        ] {
            let bodies = bodies_after(named, &copies);
            assert_eq!(bodies.len(), count, "named {named}, {what}: {bodies:?}");
            for (v, f) in &bodies {
                assert!(rel(*v, volume) < 1e-9 && *f == faces, "named {named}, {what}: {bodies:?}, expected {volume} mm³ and {faces} faces");
            }
        }
        // Two bars side by side, joined into one.
        let bodies = bodies_after(named, &[row.clone(), joined.clone()]);
        assert!(matches!(bodies.as_slice(), [(v, _)] if rel(*v, 2.0 * volume) < 1e-9), "named {named}, joined: {bodies:?}");
        // Each pocket with a 0.5 mm fillet along a 2 mm floor edge, repeated with it: one more face
        // each, and the fillet leaves the corner outside its quarter circle.
        let round = ("solid.fillet", json!({"edges": [[5, 3, 6]], "radius": 0.5, "body": "A", "name": "Round"}));
        let rounded_row = (rect, json!({"features": ["Pocket", "Round"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 10, "name": "Row"}));
        let rounded = (rect, json!({"features": ["Base", "Pocket", "Round", "Row"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
        let want = volume + 4.0 * 2.0 * 0.25 * (1.0 - PI / 4.0);
        let bodies = bodies_after(named, &[round, rounded_row, rounded]);
        assert_eq!(bodies.len(), 2, "named {named}, rounded: {bodies:?}");
        for (v, f) in &bodies {
            assert!(rel(*v, want) < 1e-9 && *f == faces + 4, "named {named}, rounded: {bodies:?}, expected {want} mm³ and {} faces", faces + 4);
        }
    }
}

/// #30184: two slots that name the post, one above the other, in one joined pattern: both keep
/// their original faces and all their copies.
#[test]
fn a_joined_pattern_of_a_new_body_and_two_named_cuts_keeps_both_original_cuts() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 300, "width": 300, "height": 40}));
    run(&mut s, "solid.cylinder", json!({"radius": 44, "height": 120, "base": [150, 150, 40], "operation": "new_body"}));
    for z in [110, 60] {
        run(&mut s, "solid.box", json!({"corner": [190, 147, z], "length": 40, "width": 6, "height": 40, "operation": "cut", "targets": ["Body2"]}));
    }
    let r = run(
        &mut s,
        "solid.pattern.circular",
        json!({"features": ["Cylinder1", "Box2", "Box3"], "axis": {"face": [194, 150, 45]}, "count": 4, "angle": "270 deg", "join": true}),
    );
    assert!(r["error"].is_null(), "{r}");
    assert!(r["warning"].is_null(), "{r}");
    let faces = run(&mut s, "model.faces", json!({"body": "Body2"}));
    let names: Vec<String> = faces["faces"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str().map(str::to_owned)).collect();
    for slot in ["F3", "F4"] {
        for role in ["+y", "-y", "+z", "-z", "-x"] {
            let name = format!("{slot}:{role}");
            assert!(names.contains(&name), "no face {name} in {names:?}");
        }
    }
    // The post's side, top and bottom, and five faces for each of its eight slots: 3 + 8 * 5.
    assert_eq!(names.len(), 43, "{names:?}");
}

/// #30184: a key lying in the slot. Made after the slot and not copied, the slot cut again leaves
/// it whole. Copied, its copies fill the four slots of the joined post: made after the slot, or
/// made before a slot that names only the post, so that the slot never cut the key.
#[test]
fn a_joined_pattern_of_a_new_body_and_a_later_cut_leaves_a_key_in_the_cut() {
    let (r0, a) = (44.0f64, 3.0f64);
    // The slot's part inside the post, as in the tests above, and the key, 40 x 6 x 40 mm.
    let slot = 40.0 * (a * (r0 * r0 - a * a).sqrt() + r0 * r0 * (a / r0).det_asin() - 2.0 * a * 40.0);
    let key = 40.0 * 6.0 * 40.0;
    let plate = 300.0 * 300.0 * 40.0;
    let post = PI * r0 * r0 * 120.0;
    for (copied, key_first) in [(false, false), (true, false), (true, true)] {
        let mut s = Session::default();
        let slot_box = json!({"corner": [190, 147, 110], "length": 40, "width": 6, "height": 40, "operation": "cut"});
        let key_box = json!({"corner": [190, 147, 110], "length": 40, "width": 6, "height": 40, "operation": "new_body", "body_name": "Key"});
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 300, "width": 300, "height": 40}));
        run(&mut s, "solid.cylinder", json!({"radius": 44, "height": 120, "base": [150, 150, 40], "operation": "new_body"}));
        if key_first {
            run(&mut s, "solid.box", key_box);
            let mut named = slot_box;
            named["targets"] = json!(["Body2"]);
            run(&mut s, "solid.box", named);
        } else {
            run(&mut s, "solid.box", slot_box);
            run(&mut s, "solid.box", key_box);
        }
        let features = if copied { json!(["Cylinder1", "Box2", "Box3"]) } else { json!(["Cylinder1", "Box2"]) };
        let r = run(
            &mut s,
            "solid.pattern.circular",
            json!({"features": features, "axis": {"face": [194, 150, 45]}, "count": 4, "angle": "270 deg", "join": true}),
        );
        assert!(r["error"].is_null(), "{r}");
        let m = run(&mut s, "inspect.measure", json!({}));
        if copied {
            // The post with four slots and four keys, which fill them: post + 4 * (key - slot).
            let want = plate + post + 4.0 * (key - slot);
            let v = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
            assert!(rel(v, want) < 1e-6, "key first {key_first}: {v} mm³, expected {want} mm³: {m}");
        } else {
            let got = m["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == "Key").and_then(|b| b["volume_mm3"].as_f64());
            assert!(got.is_some_and(|v| rel(v, key) < 1e-9), "Key {got:?} mm³, expected {key} mm³: {m}");
        }
    }
}

/// #23564 with a finite To Object slot whose stop is gone before the pattern: the slot is cut
/// again before the post's copies from its own inputs, as its copies are, and not refused because
/// its stop face is no longer in the model. All four slots stay, in the plate and in the post.
#[test]
fn a_pattern_of_a_join_and_a_later_to_object_cut_whose_stop_is_removed_keeps_the_original_cut() {
    let mut s = Session::default();
    for (command, params) in [
        ("solid.box", json!({"corner": [0, 0, 0], "length": 300, "width": 300, "height": 40})),
        ("solid.cylinder", json!({"radius": 44, "height": 120, "base": [150, 150, 40], "operation": "join"})),
        // The slot's stop: its bottom face at z = 150 ends the cut.
        ("solid.box", json!({"corner": [180, 140, 150], "length": 60, "width": 20, "height": 10, "body_name": "Stop"})),
        ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
        ("sketch.rectangle.two_point", json!({"p0": [190, 147], "p1": [230, 153]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Profile", "to": [210, 150, 150], "operation": "cut", "targets": ["Body1"], "name": "Slot"})),
        ("solid.remove", json!({"bodies": ["Stop"]})),
    ] {
        run(&mut s, command, params);
    }
    let r = run(
        &mut s,
        "solid.pattern.circular",
        json!({"features": ["Cylinder1", "Slot"], "axis": {"face": [106, 150, 45]}, "count": 4, "angle": "270 deg"}),
    );
    assert!(r["error"].is_null(), "{r}");
    // One slot takes 40 x 6 x 40 mm of the plate, and, over its 110 mm in the post, the post's
    // wall beyond x = 40 mm from the axis: the integral of sqrt(44² - y²) - 40 over y in [-3, 3].
    let (r0, a) = (44.0f64, 3.0f64);
    let in_post = 110.0 * (a * (r0 * r0 - a * a).sqrt() + r0 * r0 * (a / r0).det_asin() - 2.0 * a * 40.0);
    let want = 300.0 * 300.0 * 40.0 + PI * r0 * r0 * 120.0 - 4.0 * (40.0 * 6.0 * 40.0 + in_post);
    let v = volume(&mut s);
    assert!(rel(v, want) < 1e-6, "{v} mm³, expected {want} mm³ (four slots)");
}

/// #27418: a wall with a rail joined to it, a window cut through the wall, and an R3 fillet on the
/// window's four edges along x, patterned 50 mm up. With `rail_bottom` -5, the rail's copy (z 45
/// to 48) only touches the top of the original window. With -6, it reaches 1 mm into the window's
/// span (z 44 to 47), in front of the wall. Cutting the original window again before its copies
/// took the original's rounds with it; only the copies kept theirs. With `moved`, it is all built
/// in a component, which is then moved 60 mm along x.
fn window_pattern_with_a_rail(rail_bottom: f64, moved: bool) -> Session {
    let mut s = Session::default();
    if moved {
        run(&mut s, "component.create", json!({"name": "Unit"}));
    }
    for (command, params) in [
        ("solid.box", json!({"corner": [-5, -100, -15], "length": 5, "width": 100, "height": 175, "body_name": "Wall"})),
        ("solid.box", json!({"corner": [0, -100, rail_bottom], "length": 10, "width": 30, "height": 3, "operation": "join", "name": "Rail"})),
        ("sketch.create", json!({"plane": "YZ", "name": "WindowSketch"})),
        ("sketch.rectangle.two_point", json!({"p0": [-80, 20], "p1": [-10, 45]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10, "operation": "cut", "direction": "symmetric", "through_all": true, "name": "Window"})),
        ("solid.fillet", json!({"edges": [[-2.5, -80, 20], [-2.5, -10, 20], [-2.5, -80, 45], [-2.5, -10, 45]], "radius": 3, "name": "Rounds"})),
    ] {
        run(&mut s, command, params);
    }
    let r =
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Rail", "Window", "Rounds"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50}));
    assert!(r["error"].is_null(), "{r}");
    if moved {
        run(&mut s, "component.activate", json!({"component": "root"}));
        // The first part is grounded when it is made; this one is moved.
        run(&mut s, "occurrence.ground", json!({"occurrence": 2, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": 2, "translate": [60, 0, 0]}));
    }
    s
}

/// Both windows of [`window_pattern_with_a_rail`] keep their rounds: eight cylinder faces, and
/// the volume of the wall and two rails, less two windows through the 5 mm wall, plus eight
/// rounds of 3² (1 − π/4) × 5 mm³ each, less `refilled` (the rail copy's part in the window).
fn assert_both_windows_rounded(s: &mut Session, refilled: f64) {
    let want = 5.0 * 100.0 * 175.0 + 2.0 * 10.0 * 30.0 * 3.0 - 2.0 * 5.0 * 70.0 * 25.0 + 8.0 * 9.0 * (1.0 - PI / 4.0) * 5.0 - refilled;
    let v = volume(s);
    assert!(rel(v, want) < 1e-6, "{v} mm³, expected {want} mm³");
    let cylinders = run(s, "inspect.measure", json!({}))["bodies"][0]["face_types"]["cylinder"].clone();
    assert_eq!(cylinders, json!(8), "both windows keep their four rounds");
}

#[test]
fn a_pattern_whose_join_copy_touches_the_original_cut_keeps_its_fillets() {
    let mut s = window_pattern_with_a_rail(-5.0, false);
    assert_both_windows_rounded(&mut s, 0.0);
}

/// The rail's copy reaches 1 mm into the original window's span: that 10 × 10 × 1 mm of it, in
/// front of the wall, is cut away as the window cuts it, and the original window keeps its rounds.
#[test]
fn a_pattern_whose_join_copy_fills_part_of_the_original_cut_keeps_its_fillets() {
    let mut s = window_pattern_with_a_rail(-6.0, false);
    assert_both_windows_rounded(&mut s, 10.0 * 10.0 * 1.0);
}

/// The same, all in a component that is moved after the pattern: the rail's copy is met in the
/// frame the window's tool is built in, so the part of it in the window is still found.
#[test]
fn a_pattern_in_a_moved_component_whose_join_copy_fills_part_of_the_original_cut_keeps_its_fillets() {
    let mut s = window_pattern_with_a_rail(-6.0, true);
    assert_both_windows_rounded(&mut s, 10.0 * 10.0 * 1.0);
}

/// The same, with the wall and the rail in a component moved 60 mm along x, and the window and its
/// rounds made in the root: the rail's copy is built in the component's frame and the window's
/// tool in the root's, so the copy is moved into the tool's frame to find its part in the window.
#[test]
fn a_pattern_of_a_join_in_a_moved_component_and_a_cut_in_the_root_keeps_its_fillets() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Unit", "grounded": false}));
    let unit = s.doc.occurrences.first().expect("occurrence").id;
    run(&mut s, "solid.box", json!({"corner": [-5, -100, -15], "length": 5, "width": 100, "height": 175, "body_name": "Wall"}));
    run(&mut s, "solid.box", json!({"corner": [0, -100, -6], "length": 10, "width": 30, "height": 3, "operation": "join", "name": "Rail"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": unit, "translate": [60, 0, 0]}));
    for (command, params) in [
        ("sketch.create", json!({"plane": "YZ", "name": "WindowSketch"})),
        ("sketch.rectangle.two_point", json!({"p0": [-80, 20], "p1": [-10, 45]})),
        ("sketch.finish", json!({})),
        (
            "solid.extrude",
            json!({"distance": 10, "operation": "cut", "direction": "symmetric", "through_all": true, "targets": ["Wall"], "name": "Window"}),
        ),
        ("solid.fillet", json!({"edges": [[57.5, -80, 20], [57.5, -10, 20], [57.5, -80, 45], [57.5, -10, 45]], "radius": 3, "name": "Rounds"})),
    ] {
        run(&mut s, command, params);
    }
    let r =
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Rail", "Window", "Rounds"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50}));
    assert!(r["error"].is_null(), "{r}");
    assert_both_windows_rounded(&mut s, 10.0 * 10.0 * 1.0);
}

/// #15054: a boss (`Boss`) joined to a bar, and a cut (`Slot`) up to the boss's top that splits
/// the boss in two. Mirrored or patterned together, each copy of the cut ends at the copy of that
/// top, as the cut did: the top the cut was made up to is in two pieces once the cut has run, so
/// it was "no longer exists as it was picked" for the copies.
#[test]
fn copies_of_a_boss_and_a_cut_up_to_its_top_make_both_copies() {
    for (command, params) in [
        ("solid.mirror", json!({"features": ["Boss", "Slot"], "plane": "YZ"})),
        ("solid.pattern.rectangular", json!({"features": ["Boss", "Slot"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 40})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 10, "height": 10, "corner": [-40, 0, -10], "body_name": "Bar"}));
        let bar = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
        for (name, sketch, p0, p1) in [("Boss", "B", [5, 0], [35, 10]), ("Slot", "C", [15, 0], [25, 10])] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
            run(&mut s, "sketch.finish", json!({}));
            let extent = if name == "Boss" { json!({"distance": 5, "operation": "join"}) } else { json!({"to": [20, 5, 5], "operation": "cut"}) };
            let mut p = json!({"sketch": sketch, "profiles": [0], "name": name});
            if let (Some(p), Some(e)) = (p.as_object_mut(), extent.as_object()) {
                p.extend(e.clone());
            }
            run(&mut s, "solid.extrude", p);
        }
        let one = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
        let r = run(&mut s, command, params);
        assert!(r["error"].is_null(), "{command}: {r}");
        let both = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
        // The bar 80 × 10 × 10 and two bosses 30 × 10 × 5, each with a 10 mm slot through it.
        let v = |m: &Value| m["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        let want = 80.0 * 10.0 * 10.0 + 2.0 * (30.0 - 10.0) * 10.0 * 5.0;
        assert!(rel(v(&one), 80.0 * 10.0 * 10.0 + (30.0 - 10.0) * 10.0 * 5.0) < 1e-9, "{command}: one boss {one}");
        assert!(rel(v(&both), want) < 1e-9, "{command}: {} mm³, expected {want} mm³ (bar {bar})", v(&both));
        // The copy adds the faces, edges and vertices the boss and its slot added, apart from it.
        let count = |m: &Value, what: &str| m[what].as_i64().unwrap_or(-1);
        assert_eq!(both["kernel"]["shells"].as_i64(), Some(1), "{command}: {both}");
        for what in ["faces", "edges", "vertices"] {
            let want = count(&bar, what) + 2 * (count(&one, what) - count(&bar, what));
            assert_eq!(count(&both, what), want, "{command}: {what}: bar {bar}, one boss {one}, both {both}");
        }
    }
}

/// #17692: a pocket cut up to the plate's top, then a chamfer round the pocket's mouth that cuts
/// the top away where the cut's end was picked. The pattern comes after the chamfer and copies
/// only the pocket: its copy ends at the plate's top, as the pocket does, so it is the same
/// 22 × 22 × 5 pocket. The copy used to end at the chamfer's slope left at the pick and was
/// refused ("the profile reaches past the To face").
#[test]
fn a_copied_cut_up_to_a_face_a_later_chamfer_cut_away_at_the_pick_ends_at_that_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 84, "width": 42, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cell"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [32, 32]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cell", "profiles": [0], "to": [33, 21, 5], "operation": "cut", "name": "Pocket"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[21, 10, 5], [21, 32, 5], [10, 21, 5], [32, 21, 5]], "distance": 3, "name": "Lip"}));
    let before = volume(&mut s);
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 42}));
    assert!(r["error"].is_null() && r["warning"].is_null(), "{r}");
    let after = volume(&mut s);
    assert!(rel(before - after, 22.0 * 22.0 * 5.0) < 1e-9, "the copy removed {} mm³, expected {} mm³", before - after, 22.0 * 22.0 * 5.0);
}

/// #14305: in a component, a pattern or mirror of two cuts makes the copies of both. The first
/// cut's copies used to hand the plate back outside its component, so the second cut's copies
/// found no body there ("there is no body to cut or intersect").
#[test]
fn copies_of_two_cuts_in_a_component_cut_its_body() {
    for (command, params, copies) in [
        ("solid.pattern.circular", json!({"features": ["CutA", "CutB"], "axis": "Z", "count": 4, "angle": 360}), 3.0),
        ("solid.mirror", json!({"features": ["CutA", "CutB"], "plane": "YZ"}), 1.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 5, "corner": [-50, -50, 0]}));
        for (name, x, r) in [("A", 30, 3), ("B", 40, 2)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": r}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": name, "through_all": true, "operation": "cut", "name": format!("Cut{name}")}));
        }
        run(&mut s, command, params);
        // The plate and each instance's two bores, radius 3 and 2, through its 5 mm.
        let want = 100.0 * 100.0 * 5.0 - (1.0 + copies) * PI * (9.0 + 4.0) * 5.0;
        let v = volume(&mut s);
        assert!(rel(v, want) < 1e-6, "{command}: {v} mm³, expected {want}");
    }
}

/// #14305: a copied cut that splits the plate leaves its pieces in the component, so the copies of
/// holes after it still find the piece each falls on. The slot's copy splits the left part of the
/// plate in two, and one hole's copy lands on each piece.
#[test]
fn copies_of_a_cut_that_splits_the_body_in_a_component_leave_its_pieces_there() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 5, "corner": [-50, -50, 0]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, -60], "p1": [24, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "through_all": true, "operation": "cut", "name": "CutSlot"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 2}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "B", "through_all": true, "operation": "cut", "name": "CutB"}));
    run(&mut s, "solid.mirror", json!({"features": ["CutSlot", "CutB"], "plane": "YZ"}));
    // The plate less two 4 × 100 slots across it and four bores of radius 2, through its 5 mm.
    let want = 100.0 * 100.0 * 5.0 - 2.0 * 4.0 * 100.0 * 5.0 - 4.0 * PI * 4.0 * 5.0;
    let v = volume(&mut s);
    assert!(rel(v, want) < 1e-6, "{v} mm³, expected {want}");
}

/// #14305: a chamfer among the copied features hands the disc back in its component, so a hole
/// copied after it still finds the disc there, as it does at the design's root.
#[test]
fn copies_of_a_chamfer_and_a_later_hole_in_a_component_cut_its_body() {
    let pi = std::f64::consts::PI;
    // Per instance: the bore, π·3²·10, one ring of the chamfer's triangle (Pappus, as below) and
    // the pin hole, π·2²·10. The six instances do not meet.
    let instance = pi * 9.0 * 10.0 + 2.0 * pi * (3.0 + 0.5 / 3.0) * 0.125 + pi * 4.0 * 10.0;
    let want = pi * 900.0 * 10.0 - 6.0 * instance;
    for in_component in [false, true] {
        let mut s = Session::default();
        if in_component {
            run(&mut s, "component.create", json!({"name": "Part"}));
        }
        run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 10, "name": "Disc"}));
        run(&mut s, "solid.hole", json!({"position": [20, 0, 10], "diameter": 6, "name": "Bore"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[23, 0, 10]], "distance": 0.5, "name": "TopChamfer"}));
        run(&mut s, "solid.hole", json!({"position": [0, 10, 10], "diameter": 4, "name": "Pin"}));
        run(&mut s, "solid.pattern.circular", json!({"features": ["Bore", "TopChamfer", "Pin"], "axis": "Z", "count": 6, "angle": 360}));
        let v = volume(&mut s);
        assert!((v - want).abs() < 4e-7 * want, "component {in_component}: {v} mm³, expected {want}");
    }
}

const BOTH: [&str; 2] = ["BoxA", "BoxB"];

/// Two 40 × 40 × 10 parts: BoxA in A at x −20..20, y −20..20, z 0..10, not placed, and BoxB in B
/// at x −10..30, y −20..20, z 0..10 in its own frame, B turned `angle` degrees about Z and lifted
/// `lift`.
fn placed_parts(angle: f64, lift: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "BoxA"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-10, -20, 0], "operation": "new", "body_name": "BoxB"}));
    for (part, body) in [("A", "BoxA"), ("B", "BoxB")] {
        run(&mut s, "component.create", json!({"name": part, "parent": "root", "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": [body], "component": part}));
    }
    let turn = json!({"occurrence": "B:1", "axis": [0, 0, 1], "angle": format!("{angle} deg"), "origin": [0, 0, 0], "translate": [0, 0, lift]});
    run(&mut s, "occurrence.move", turn);
    run(&mut s, "component.capture_position", json!({}));
    s
}

/// [`placed_parts`] and a root cut of x 1..7, y 5..10, sketched 5 mm above B's floor, down through
/// `targets`.
fn root_cut_into_a_placed_part(angle: f64, lift: f64, targets: &[&str]) -> Session {
    let mut s = placed_parts(angle, lift);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": lift + 5.0, "name": "CutSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [1, 5], "p1": [7, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"through_all": true, "direction": "negative", "operation": "cut", "targets": targets, "name": "Cut"}));
    s
}

/// BoxA and BoxB after a mirror of the cut across x = 5: one 8 × 5 pocket at x 1..9, y 5..10 in
/// each where it is shown, 5 mm deep in B (z lift..lift + 5) and as deep in A as the cut reaches.
fn assert_mirrored_into_both(s: &mut Session, angle: f64, lift: f64) {
    let (a, _, a_ends) = pockets(s, "BoxA");
    let (b, b_faces, b_ends) = pockets(s, "BoxB");
    let a_depth = if lift > 0.0 { 10.0 } else { 5.0 };
    let case = format!("turned {angle}, lifted {lift}: BoxA {a} {a_ends:?}, BoxB {b} {b_faces} faces {b_ends:?}");
    assert!(rel(a, 16000.0 - 40.0 * a_depth) < 1e-9, "{case}");
    assert!(rel(b, 15800.0) < 1e-9, "{case}");
    assert_eq!((b_faces, b_ends.len(), a_ends.len()), (11, 1, usize::from(lift == 0.0)), "{case}");
    let (area, at) = b_ends[0];
    assert!(rel(area, 40.0) < 1e-9 && near(at, [5.0, 7.5, lift + 5.0]), "{case}");
}

fn near(p: [f64; 3], q: [f64; 3]) -> bool {
    p.iter().zip(q).map(|(a, b)| (a - b).det_powi(2)).sum::<f64>().sqrt() < 1e-6
}

fn mirror_the_cut(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
    let r = run(s, "solid.mirror", json!({"features": ["Cut"], "plane": "MirrorPlane", "name": "Mirror"}));
    assert!(r["warning"].is_null(), "{r}");
}

/// #19451: a root mirror of a root cut into a part placed turned and lifted cuts the world mirror
/// image of the cut. It cut where the image would be in the part's own frame, turned with the part,
/// and through the whole part, from where the cut started with the part not placed.
#[test]
fn a_mirrored_cut_into_a_turned_and_lifted_part_lands_at_its_world_image() {
    for angle in [180.0, 90.0] {
        let mut s = root_cut_into_a_placed_part(angle, 20.0, &BOTH);
        mirror_the_cut(&mut s);
        assert_mirrored_into_both(&mut s, angle, 20.0);
    }
}

#[test]
fn a_mirrored_cut_into_a_turned_part_lands_at_its_world_image() {
    let mut s = root_cut_into_a_placed_part(180.0, 0.0, &BOTH);
    mirror_the_cut(&mut s);
    assert_mirrored_into_both(&mut s, 180.0, 0.0);
}

#[test]
fn a_mirrored_cut_into_a_lifted_part_starts_where_the_cut_does() {
    let mut s = root_cut_into_a_placed_part(0.0, 20.0, &BOTH);
    mirror_the_cut(&mut s);
    assert_mirrored_into_both(&mut s, 0.0, 20.0);
}

#[test]
fn a_mirrored_cut_into_parts_not_placed_lands_at_its_image() {
    let mut s = root_cut_into_a_placed_part(0.0, 0.0, &BOTH);
    mirror_the_cut(&mut s);
    assert_mirrored_into_both(&mut s, 0.0, 0.0);
}

/// Turning the part after the mirror moves the mirrored cut with the original.
#[test]
fn a_mirrored_cut_follows_its_part_turned_later() {
    let mut s = root_cut_into_a_placed_part(0.0, 20.0, &BOTH);
    mirror_the_cut(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "axis": [0, 0, 1], "angle": "180 deg", "origin": [0, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    assert_mirrored_into_both(&mut s, 180.0, 20.0);
}

/// A copy cutting only the part placed turned and lifted is checked against it where it is shown:
/// it removes material there, so the mirror says nothing of copies that remove none.
#[test]
fn a_mirrored_cut_into_a_turned_and_lifted_part_alone_removes_material_there() {
    let mut s = root_cut_into_a_placed_part(180.0, 20.0, &["BoxB"]);
    mirror_the_cut(&mut s);
    let (b, b_faces, b_ends) = pockets(&mut s, "BoxB");
    assert!(rel(b, 15800.0) < 1e-9 && b_faces == 11 && b_ends.len() == 1 && near(b_ends[0].1, [5.0, 7.5, 25.0]), "{b} {b_faces} {b_ends:?}");
    assert!(rel(pockets(&mut s, "BoxA").0, 16000.0) < 1e-9);
}

/// #19451: a rectangular pattern of the cut 10 mm along −x copies it to x −9..−3 in the world, in
/// a part turned and lifted too: two 6 × 5 pockets, through BoxA and 5 mm deep in BoxB.
#[test]
fn a_patterned_cut_into_a_turned_and_lifted_part_lands_at_its_world_copy() {
    let mut s = root_cut_into_a_placed_part(180.0, 20.0, &BOTH);
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Cut"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 10}));
    assert!(r["warning"].is_null(), "{r}");
    let (a, _, a_ends) = pockets(&mut s, "BoxA");
    let (b, b_faces, b_ends) = pockets(&mut s, "BoxB");
    let case = format!("BoxA {a} {a_ends:?}, BoxB {b} {b_faces} faces {b_ends:?}");
    assert!(rel(a, 16000.0 - 2.0 * 300.0) < 1e-9 && a_ends.is_empty(), "{case}");
    assert!(rel(b, 16000.0 - 2.0 * 150.0) < 1e-9 && b_faces == 16, "{case}");
    let want = [[-6.0, 7.5, 25.0], [4.0, 7.5, 25.0]];
    assert!(b_ends.len() == 2 && b_ends.iter().zip(want).all(|((area, at), w)| rel(*area, 30.0) < 1e-9 && near(*at, w)), "{case}");
}

/// #19451: a root mirror of a hole at a root sketch's point, 5 mm into B's top where it is shown,
/// drills the world image of the hole: bores ending at x 2 and x 8, y 7.5, z 25.
#[test]
fn a_mirrored_sketch_point_hole_into_a_turned_and_lifted_part_lands_at_its_world_image() {
    let mut s = placed_parts(180.0, 20.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 30, "name": "HoleSketch"}));
    run(&mut s, "sketch.point", json!({"point": [2, 7.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "HoleSketch", "points": ["p1"], "diameter": 2, "depth": 5, "targets": ["BoxB"], "name": "Hole"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
    let r = run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": "MirrorPlane"}));
    assert!(r["warning"].is_null(), "{r}");
    let (b, _, ends) = pockets(&mut s, "BoxB");
    let want = [[2.0, 7.5, 25.0], [8.0, 7.5, 25.0]];
    assert!(rel(b, 16000.0 - 10.0 * PI) < 1e-6 && ends.len() == 2 && ends.iter().zip(want).all(|((_, at), w)| near(*at, w)), "{b} {ends:?}");
}

/// #19451: a root mirror of a root rib standing on B's top where it is shown stands there too:
/// two walls 3 long, 2 thick and 5 tall, down from the line at z 35 to the top at z 30.
#[test]
fn a_mirrored_rib_on_a_turned_and_lifted_part_stands_on_it_where_it_is_shown() {
    let mut s = placed_parts(180.0, 20.0);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"}));
    run(&mut s, "sketch.line", json!({"points": [[1, 35], [4, 35]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 2, "participants": ["BoxB"], "name": "Rib"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
    run(&mut s, "solid.mirror", json!({"features": ["Rib"], "plane": "MirrorPlane"}));
    let b = pockets(&mut s, "BoxB").0;
    assert!(rel(b, 16000.0 + 2.0 * 30.0) < 1e-9, "{b}");
}

/// [`part_with_a_boss_and_a_round`] and MirrorPlane at x = −10, made in the root: where it is
/// shown, Base is its own image across it, Boss at x −26..−20, y −10..−5.
fn part_and_mirror_plane() -> Session {
    let mut s = part_with_a_boss_and_a_round();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": -10, "name": "MirrorPlane"}));
    s
}

/// [`part_with_a_boss_and_a_round`] with Boss joined into `targets` (none: the part's bodies),
/// before Part is placed, Part active.
fn part_with_a_boss(targets: &[&str]) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-10, -20, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "BossSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 5], "p1": [26, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join", "targets": targets, "name": "Boss"}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 20, 5]], "radius": 2, "name": "Round"}));
    s
}

/// Part turned 180° about Z and lifted 20, and MirrorPlane at x = −10, both made in the root.
fn place_the_part(s: &mut Session) {
    run(s, "component.activate", json!({"component": "root"}));
    let turn = json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "180 deg", "origin": [0, 0, 0], "translate": [0, 0, 20]});
    run(s, "occurrence.move", turn);
    run(s, "component.capture_position", json!({}));
    run(s, "construct.plane.offset", json!({"base": "YZ", "offset": -10, "name": "MirrorPlane"}));
}

/// #19451: a root mirror or pattern of a join drawn in a part placed turned and lifted adds the
/// world copy of the boss: its top at x 0..6 across x = −10, at x −6..0 20 along x. The copy was
/// made as if the part had no placement, turned with it, off Base.
#[test]
fn a_copied_join_in_a_turned_and_lifted_part_lands_at_its_world_copy() {
    for (command, params, x) in [
        ("solid.mirror", json!({"features": ["Boss"], "plane": "MirrorPlane"}), 3.0),
        ("solid.pattern.rectangular", json!({"features": ["Boss"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}), -3.0),
    ] {
        let mut s = part_and_mirror_plane();
        let r = run(&mut s, command, params);
        assert!(r["warning"].is_null(), "{command}: {r}");
        let (v, _, tops) = pockets(&mut s, "Base");
        let case = format!("{command}: {v} {tops:?}");
        assert!(rel(v, 16000.0 + 2.0 * 150.0 - ROUND) < 1e-9, "{case}");
        let want = [[-23.0, -7.5, 35.0], [x, -7.5, 35.0]];
        assert!(tops.len() == 2 && tops.iter().zip(want).all(|((area, at), w)| rel(*area, 30.0) < 1e-9 && near(*at, w)), "{case}");
    }
}

/// #19451: moving the part after the mirror moves the copied boss to the new world image: with
/// Part 4 further along x, Boss's top is at x −19 and its image across x = −10 at x −1.
#[test]
fn a_mirrored_join_follows_its_part_moved_later() {
    let mut s = part_and_mirror_plane();
    run(&mut s, "solid.mirror", json!({"features": ["Boss"], "plane": "MirrorPlane"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [4, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    let (_, _, tops) = pockets(&mut s, "Base");
    let want = [[-19.0, -7.5, 35.0], [-1.0, -7.5, 35.0]];
    assert!(tops.len() == 2 && tops.iter().zip(want).all(|((_, at), w)| near(*at, w)), "{tops:?}");
}

/// #19451: a root mirror of a round in a part placed turned and lifted rounds the image of its
/// edge where the part is shown, the upright edge at x 10, y −20, taking off what the round does.
/// The copy looked for the edge where the image would be in the part's own frame, off Base.
#[test]
fn a_mirrored_round_in_a_turned_and_lifted_part_rounds_the_image_of_its_edge() {
    let mut s = part_and_mirror_plane();
    let before = pockets(&mut s, "Base").0;
    assert!(rel(before, 16150.0 - ROUND) < 1e-9, "{before}");
    let r = run(&mut s, "solid.mirror", json!({"features": ["Round"], "plane": "MirrorPlane"}));
    assert!(r["warning"].is_null(), "{r}");
    let v = pockets(&mut s, "Base").0;
    let axes = round_axes(&mut s, "Base", 2.0);
    assert!(rel(before - v, ROUND) < 1e-9, "{before} -> {v}");
    assert!(axes.len() == 2 && near2(axes[0], [-28.0, -18.0]) && near2(axes[1], [8.0, -18.0]), "{axes:?}");
}

/// #19451: a root mirror across XZ of that mirror rounds the image of its copy, the edge at x 10,
/// y 20. It looked for the edge where the image would be in the part's own frame.
#[test]
fn a_mirror_of_a_mirrored_round_in_a_turned_part_rounds_the_image_of_its_copy() {
    let mut s = part_and_mirror_plane();
    run(&mut s, "solid.mirror", json!({"features": ["Round"], "plane": "MirrorPlane", "name": "Mirror"}));
    let r = run(&mut s, "solid.mirror", json!({"features": ["Mirror"], "plane": "XZ"}));
    assert!(r["warning"].is_null(), "{r}");
    let v = pockets(&mut s, "Base").0;
    let axes = round_axes(&mut s, "Base", 2.0);
    assert!(rel(v, 16150.0 - 3.0 * ROUND) < 1e-9, "{v}");
    let want = [[-28.0, -18.0], [8.0, -18.0], [8.0, 18.0]];
    assert!(axes.len() == 3 && axes.iter().zip(want).all(|(a, w)| near2(*a, w)), "{axes:?}");
}

/// #19451: a root mirror or pattern of a join that names no body, drawn in a part placed turned
/// and lifted, joins the part at the world copy of the boss, as the join did: Base takes the
/// 150 mm³ boss again and no body is made. The copy was a new body at the part's own coordinates.
#[test]
fn a_copied_untargeted_join_in_a_turned_and_lifted_part_joins_the_part() {
    for (command, params, x) in [
        ("solid.mirror", json!({"features": ["Boss"], "plane": "MirrorPlane"}), 3.0),
        ("solid.pattern.rectangular", json!({"features": ["Boss"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}), -3.0),
    ] {
        let mut s = part_with_a_boss(&[]);
        place_the_part(&mut s);
        let before = pockets(&mut s, "Base").0;
        let r = run(&mut s, command, params);
        assert!(r["warning"].is_null(), "{command}: {r}");
        let (v, _, tops) = pockets(&mut s, "Base");
        let bodies: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let case = format!("{command}: {bodies:?} {before} -> {v} {tops:?}");
        assert!(bodies == ["Base"] && rel(v - before, 150.0) < 1e-9, "{case}");
        let want = [[-23.0, -7.5, 35.0], [x, -7.5, 35.0]];
        assert!(tops.len() == 2 && tops.iter().zip(want).all(|((_, at), w)| near(*at, w)), "{case}");
    }
}

/// What a 1 mm round takes off an upright 5 mm edge of the boss.
const BOSS_ROUND: f64 = (4.0 - PI) / 4.0 * 5.0;

/// [`part_and_mirror_plane`] with an untargeted Boss and BossRound, 1 mm rounds of its two
/// upright edges at x 26 (x −26 where it is shown), mirrored by Mirror across x = −10 with Boss,
/// the two picked in the order of `features`.
fn mirrored_untargeted_boss_and_its_rounds(features: [&str; 2]) -> Session {
    let mut s = part_with_a_boss(&[]);
    run(&mut s, "solid.fillet", json!({"edges": [[26, 10, 12.5], [26, 5, 12.5]], "radius": 1, "name": "BossRound"}));
    place_the_part(&mut s);
    let r = run(&mut s, "solid.mirror", json!({"features": features, "plane": "MirrorPlane", "name": "Mirror"}));
    assert!(r["warning"].is_null(), "{r}");
    s
}

/// #19451: a root mirror of an untargeted join in a part placed turned and lifted and of the
/// rounds of the edges it made rounds the copy's edges: the boss's image at x 0..6 has rounds
/// about x 5, y −9 and y −6, as the boss has about x −25.
#[test]
fn a_mirrored_untargeted_join_and_its_rounds_in_a_turned_part_land_together() {
    let mut s = mirrored_untargeted_boss_and_its_rounds(["Boss", "BossRound"]);
    let v = pockets(&mut s, "Base").0;
    let axes = round_axes(&mut s, "Base", 1.0);
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!(rel(v, 16000.0 + 2.0 * 150.0 - ROUND - 4.0 * BOSS_ROUND) < 1e-9, "{v}");
    let want = [[-25.0, -9.0], [-25.0, -6.0], [5.0, -9.0], [5.0, -6.0]];
    assert!(axes.len() == 4 && axes.iter().zip(want).all(|(a, w)| near2(*a, w)), "{axes:?}");
}

/// #19451: a root mirror across XZ of that mirror makes every copy of its copies: a third boss at
/// x 0..6, y 5..10, its rounds about x 5, y 6 and y 9. It copies them in timeline order, whatever
/// order they were picked in: picked first, the round's copy found no edge of the boss's copy.
#[test]
fn a_mirror_of_a_mirrored_untargeted_join_and_its_rounds_lands_every_copy() {
    for features in [["Boss", "BossRound"], ["BossRound", "Boss"]] {
        let mut s = mirrored_untargeted_boss_and_its_rounds(features);
        let r = s.execute("solid.mirror", &json!({"features": ["Mirror"], "plane": "XZ"}));
        assert!(r.as_ref().is_ok_and(|r| r["warning"].is_null()), "{features:?}: {r:?}");
        let v = pockets(&mut s, "Base").0;
        let axes = round_axes(&mut s, "Base", 1.0);
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(rel(v, 16000.0 + 3.0 * 150.0 - ROUND - 6.0 * BOSS_ROUND) < 1e-9, "{features:?}: {v}");
        let want = [[-25.0, -9.0], [-25.0, -6.0], [5.0, -9.0], [5.0, -6.0], [5.0, 6.0], [5.0, 9.0]];
        assert!(axes.len() == 6 && axes.iter().zip(want).all(|(a, w)| near2(*a, w)), "{features:?}: {axes:?}");
    }
}

/// The same mirror made in the part, across x = −10 where it is shown (its own x = 10), copies
/// the boss and the round in the part's frame, as before: the same copies.
#[test]
fn a_mirror_in_a_turned_part_of_its_own_features_copies_them_in_its_frame() {
    let mut s = part_and_mirror_plane();
    run(&mut s, "component.activate", json!({"component": "Part"}));
    let r = run(&mut s, "solid.mirror", json!({"features": ["Boss", "Round"], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}}));
    assert!(r["warning"].is_null(), "{r}");
    let (v, _, tops) = pockets(&mut s, "Base");
    let axes = round_axes(&mut s, "Base", 2.0);
    assert!(rel(v, 16000.0 + 2.0 * 150.0 - 2.0 * ROUND) < 1e-9, "{v}");
    let want = [[-23.0, -7.5, 35.0], [3.0, -7.5, 35.0]];
    assert!(tops.len() == 2 && tops.iter().zip(want).all(|((_, at), w)| near(*at, w)), "{tops:?}");
    assert!(axes.len() == 2 && near2(axes[0], [-28.0, -18.0]) && near2(axes[1], [8.0, -18.0]), "{axes:?}");
}

/// Base, a root body moved into Part by a transfer, with Pocket, an untargeted cut of x 0..6,
/// y −15..−10 5 deep into its top, Boss, an untargeted join of x 20..26, y 5..10 on its top, 5
/// high, and BossBlend, a 1 mm `blend` (`solid.fillet` or `solid.chamfer`) of the boss's upright
/// edges at x 26, naming Base; then Part placed turned 180° about Z and lifted 20. Where it is
/// shown, Base is at x −30..10, y −20..20, z 20..30, the pocket at x −6..0, y 10..15 and the
/// boss at x −26..−20, y −10..−5.
fn transferred_part_with_a_blended_boss(blend: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-10, -20, 0], "body_name": "Base"}));
    run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "grounded": false, "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Base"], "component": "Part"}));
    run(&mut s, "component.activate", json!({"component": "Part"}));
    for (name, p0, p1) in [("Pocket", [0, -15], [6, -10]), ("Boss", [20, 5], [26, 10])] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"distance": 5, "operation": "join", "name": name});
        if name == "Pocket" {
            p["operation"] = json!("cut");
            p["direction"] = json!("negative");
        }
        run(&mut s, "solid.extrude", p);
    }
    let mut p = json!({"edges": [[26, 10, 12.5], [26, 5, 12.5]], "body": "Base", "name": "BossBlend"});
    p[if blend == "solid.fillet" { "radius" } else { "distance" }] = json!(1);
    run(&mut s, blend, p);
    place_the_part(&mut s);
    s
}

/// What a 1 mm `blend` takes off one upright 5 mm edge of the boss.
fn boss_blend(blend: &str) -> f64 {
    if blend == "solid.fillet" { BOSS_ROUND } else { 2.5 }
}

/// The x − y = −8 plane where it is shown, square to Z: not one the part's turn leaves in place.
fn diagonal_plane() -> Value {
    json!({"origin": [-8, 0, 0], "normal": [1, -1, 0]})
}

/// Base's volume, pocket floors, boss tops (each within 0.3 mm: the blend takes their corners
/// off) and rounds after `copies` mirrored copies of Pocket, Boss and BossBlend.
fn assert_blended_copies(s: &mut Session, blend: &str, copies: usize, floors: &[[f64; 2]], tops: &[[f64; 2]], rounds: &[[f64; 2]]) {
    let v = pockets(s, "Base").0;
    let (got_floors, got_tops) = (pocket_ends_at(s, "Base", 25.0), pocket_ends_at(s, "Base", 35.0));
    let case = format!("{blend}: {v}, floors {got_floors:?}, tops {got_tops:?}");
    assert!(rel(v, 16000.0 - 2.0 * (copies + 1) as f64 * boss_blend(blend)) < 1e-9, "{case}");
    assert!(got_floors.len() == floors.len() && got_floors.iter().zip(floors).all(|(a, w)| near2(*a, *w)), "{case}");
    let close = |a: &[f64; 2], w: &[f64; 2]| (a[0] - w[0]).det_hypot(a[1] - w[1]) < 0.3;
    assert!(got_tops.len() == tops.len() && got_tops.iter().zip(tops).all(|(a, w)| close(a, w)), "{case}");
    if blend == "solid.fillet" {
        let axes = round_axes(s, "Base", 1.0);
        assert!(axes.len() == rounds.len() && axes.iter().zip(rounds).all(|(a, w)| near2(*a, *w)), "{blend}: {axes:?}");
    }
}

/// #19451: a root mirror across a diagonal plane of a pocket, a boss and a blend of the boss's
/// edges in a part placed turned, its body moved there by a transfer, makes each copy at its
/// world image, the blend by its edges' names and by its picks: the pocket's image at x 2..7,
/// y 2..8, the boss's at x −18..−13, y −18..−12, its rounds about y −17. Once the pocket's copy
/// had changed Base, the copies took Base for a root body: the boss's copy was made through the
/// part's placement twice and the blend's looked for its edges at their image in the part's own
/// frame, off Base, and blended the nearest body there.
#[test]
fn a_mirrored_blend_in_a_transferred_turned_part_lands_at_its_world_image() {
    for (blend, by_name) in [("solid.fillet", true), ("solid.fillet", false), ("solid.chamfer", true)] {
        let mut s = transferred_part_with_a_blended_boss(blend);
        if !by_name {
            let f = s.doc_mut().features.iter_mut().find(|f| f.name == "BossBlend").unwrap();
            f.edge_names.clear();
            f.edge_refs.clear();
        }
        let r = s.execute("solid.mirror", &json!({"features": ["Pocket", "Boss", "BossBlend"], "plane": diagonal_plane()}));
        assert!(r.as_ref().is_ok_and(|r| r["warning"].is_null()), "{blend} by name {by_name}: {r:?}");
        let rounds = [[-25.0, -9.0], [-25.0, -6.0], [-17.0, -17.0], [-14.0, -17.0]];
        assert_blended_copies(&mut s, blend, 1, &[[-3.0, 12.5], [4.5, 5.0]], &[[-23.0, -7.5], [-15.5, -15.0]], &rounds);
    }
}

/// #19451: a root mirror across XZ of that mirror makes every copy of its copies there too: a
/// third pocket at x 2..7, y −8..−2, a third boss at x −18..−13, y 12..18 and its rounds about
/// y 17. It looked for the blend's edges in the part's own frame, and refused the smooth edge it
/// found there.
#[test]
fn a_mirror_of_a_mirrored_blend_in_a_transferred_turned_part_lands_every_copy() {
    for blend in ["solid.fillet", "solid.chamfer"] {
        let mut s = transferred_part_with_a_blended_boss(blend);
        run(&mut s, "solid.mirror", json!({"features": ["Pocket", "Boss", "BossBlend"], "plane": diagonal_plane(), "name": "Mirror"}));
        let r = s.execute("solid.mirror", &json!({"features": ["Mirror"], "plane": "XZ"}));
        assert!(r.as_ref().is_ok_and(|r| r["warning"].is_null()), "{blend}: {r:?}");
        let floors = [[-3.0, 12.5], [4.5, -5.0], [4.5, 5.0]];
        let tops = [[-23.0, -7.5], [-15.5, -15.0], [-15.5, 15.0]];
        let rounds = [[-25.0, -9.0], [-25.0, -6.0], [-17.0, -17.0], [-17.0, 17.0], [-14.0, -17.0], [-14.0, 17.0]];
        assert_blended_copies(&mut s, blend, 2, &floors, &tops, &rounds);
    }
}

/// #19451: a root mirror whose first copy makes a body (Spare's copy) joins a later untargeted
/// join's copy to the part, as the join did: the bodies the mirror makes are not the root's to
/// join. The boss's copy went into Spare's copy as a separate piece, off Base.
#[test]
fn a_copied_untargeted_join_after_a_copied_body_joins_the_part() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-10, -20, 0], "body_name": "Base"}));
    run(&mut s, "solid.move", json!({"bodies": ["Base"], "translate": [0, 0, 50], "copy": true, "name": "Spare"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "BossSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 5], "p1": [26, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join", "name": "Boss"}));
    place_the_part(&mut s);
    let r = run(&mut s, "solid.mirror", json!({"features": ["Spare", "Boss"], "plane": "MirrorPlane"}));
    assert!(r["warning"].is_null(), "{r}");
    let (v, _, tops) = pockets(&mut s, "Base");
    let want = [[-23.0, -7.5, 35.0], [3.0, -7.5, 35.0]];
    assert!(rel(v, 16000.0 + 2.0 * 150.0) < 1e-9 && tops.len() == 2 && tops.iter().zip(want).all(|((_, at), w)| near(*at, w)), "{v} {tops:?}");
}

/// #19451: a root mirror of a round in a part placed turned and lifted rounds the image of its
/// edge on the body there, a root body: Twin, at x 20..60 where Base's image across x = 15 is,
/// is rounded at its upright edge at x 60, y −20.
#[test]
fn a_mirrored_round_in_a_turned_part_rounds_a_root_body_at_its_image() {
    let mut s = part_with_a_boss_and_a_round();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [20, -20, 20], "operation": "new", "body_name": "Twin"}));
    let r = run(&mut s, "solid.mirror", json!({"features": ["Round"], "plane": {"origin": [15, 0, 0], "normal": [1, 0, 0]}}));
    assert!(r["warning"].is_null(), "{r}");
    let v = pockets(&mut s, "Twin").0;
    let axes = round_axes(&mut s, "Twin", 2.0);
    assert!(rel(v, 16000.0 - ROUND) < 1e-9 && axes.len() == 1 && near2(axes[0], [58.0, -18.0]), "{v} {axes:?}");
}

/// #19451: a root mirror of a hole placed at a point picked on B's top, kept in BoxB's frame,
/// drills the world image of the hole: bores ending at x 2 and x 8, y 7.5, z 25. The copy was
/// drilled at the image in BoxB's own frame, x −12 where it is shown.
#[test]
fn a_mirrored_picked_hole_in_a_turned_and_lifted_part_lands_at_its_world_image() {
    let mut s = placed_parts(180.0, 20.0);
    run(&mut s, "solid.hole", json!({"position": [-2, -7.5, 10], "diameter": 2, "depth": 5, "targets": ["BoxB"], "name": "Hole"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
    let r = run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": "MirrorPlane"}));
    assert!(r["warning"].is_null(), "{r}");
    let (b, _, ends) = pockets(&mut s, "BoxB");
    let want = [[2.0, 7.5, 25.0], [8.0, 7.5, 25.0]];
    assert!(rel(b, 16000.0 - 10.0 * PI) < 1e-6 && ends.len() == 2 && ends.iter().zip(want).all(|((_, at), w)| near(*at, w)), "{b} {ends:?}");
}

/// #20208 review: a root pattern of a root Move copy of Left and Right, whose copy of Right a
/// transfer moved into Part, placed lifted 20, copies each copy where it is shown, and moving
/// Part after the pattern gives what moving it first gives. The pattern read where the first
/// copy, Left's, is kept, the root, and so kept the copy of Right's copy where Part had been.
#[test]
fn a_pattern_of_a_moved_copy_follows_the_part_its_second_copy_was_moved_into() {
    let setup = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Left"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "Right"}));
        run(&mut s, "solid.move", json!({"bodies": ["Left", "Right"], "translate": [0, 30, 0], "copy": true, "name": "Copy"}));
        let copy = s.doc.features.iter().find(|f| f.name == "Copy").unwrap().id;
        let made: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == copy).map(|b| b.name.clone()).collect();
        assert_eq!(made.len(), 2, "{made:?}");
        run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "grounded": false, "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": [made[1]], "component": "Part"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 20]}));
        s
    };
    let pattern = json!({"features": ["Copy"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 100, "name": "Pat"});
    let copies = |s: &Session| {
        let pat = s.doc.features.iter().find(|f| f.name == "Pat").unwrap().id;
        let st = s.model.state();
        let centroid = |b: &solidcraft_doc::ModelBody| b.measure().map(|m| [m.centroid.x, m.centroid.y, m.centroid.z]).unwrap();
        let mut at: Vec<[f64; 3]> = st.bodies.iter().filter(|b| b.feature == pat).map(centroid).collect();
        at.sort_by(|a, b| a[0].total_cmp(&b[0]));
        at
    };
    let later_move = json!({"occurrence": "Part:1", "translate": [0, 0, 40]});
    let mut s = setup();
    run(&mut s, "solid.pattern.rectangular", pattern.clone());
    let before = copies(&s);
    assert!(before.len() == 2 && near(before[0], [105.0, 35.0, 5.0]) && near(before[1], [125.0, 35.0, 25.0]), "{before:?}");
    run(&mut s, "occurrence.move", later_move.clone());
    let later = copies(&s);
    let mut first = setup();
    run(&mut first, "occurrence.move", later_move);
    run(&mut first, "solid.pattern.rectangular", pattern);
    let moved_first = copies(&first);
    assert!(near(moved_first[1], [125.0, 35.0, 65.0]), "{moved_first:?}");
    assert!(later.len() == 2 && later.iter().zip(&moved_first).all(|(a, b)| near(*a, *b)), "moved after {later:?}, before {moved_first:?}");
}

/// #20208 review: a mirror of a Thread of two holes on two plates threads each copy on its own
/// plate, though the second plate's geometry is kept in another frame. PlateA at x 0..40, y 0..30
/// and PlateB, made at x −40..0, y 50..80 and offset 40 along x, each have holes at x 10 and
/// x 30 where they are shown; the Thread is on the holes at x 10, the mirror across x = 20. The
/// second face's copy was moved by the mirror in PlateB's own frame, to x 66.6 there, off it.
#[test]
fn a_mirror_of_a_thread_on_two_bodies_threads_each_where_its_body_is_kept() {
    let mut s = Session::default();
    for (name, x, y) in [("PlateA", 0, 0), ("PlateB", -40, 50)] {
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [x, y, 0], "operation": "new", "body_name": name}));
        for hx in [x + 10, x + 30] {
            run(&mut s, "solid.hole", json!({"position": [hx, y + 15, 10], "diameter": 6.8, "depth": 10, "targets": [name]}));
        }
    }
    let faces = json!([{"body": "PlateA", "point": [13.4, 15, 5]}, {"body": "PlateB", "point": [-26.6, 65, 5]}]);
    run(&mut s, "solid.thread", json!({"faces": faces, "designation": "M8", "name": "Thread"}));
    let mut offset = solidcraft_doc::IDENTITY;
    offset[3][0] = 40.0;
    s.doc_mut().body_offsets.insert("PlateB".into(), offset);
    let r = s.execute("solid.mirror", &json!({"features": ["Thread"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    assert!(r.as_ref().is_ok_and(|r| r["warning"].is_null()), "{r:?}");
    let st = s.model.state();
    let mut axes: Vec<(&str, f64)> = st.threads.iter().map(|t| (t.body.as_str(), t.axis_point.x)).collect();
    axes.sort_by(|a, b| a.0.cmp(b.0).then(a.1.total_cmp(&b.1)));
    let want = [("PlateA", 10.0), ("PlateA", 30.0), ("PlateB", -30.0), ("PlateB", -10.0)];
    assert!(axes.len() == 4 && axes.iter().zip(want).all(|(a, w)| a.0 == w.0 && (a.1 - w.1).abs() < 1e-6), "{axes:?}");
}

/// A disc with an off-centre hole whose top and bottom edges are chamfered.
fn disc_with_chamfered_hole() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 10, "name": "Disc"}));
    run(&mut s, "solid.hole", json!({"position": [20, 0, 10], "diameter": 6, "name": "Bore"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[23, 0, 10]], "distance": 0.5, "name": "TopChamfer"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[23, 0, 0]], "distance": 0.5, "name": "BottomChamfer"}));
    s
}

#[test]
fn circular_pattern_of_a_hole_and_its_chamfers_copies_all_of_them() {
    let mut one = disc_with_chamfered_hole();
    let v1 = volume(&mut one);
    let mut s = disc_with_chamfered_hole();
    let v0 = volume(&mut s);
    assert!(rel(v0, v1) < 1e-9);
    run(&mut s, "solid.pattern.circular", json!({"features": ["Bore", "TopChamfer", "BottomChamfer"], "axis": "Z", "count": 6, "angle": 360}));
    let v = volume(&mut s);
    // One chamfered hole takes its bore, π·3²·10, and two rings of the chamfer's triangle,
    // 0.5 × 0.5 / 2, about the bore's axis at its centroid's radius 3 + 0.5/3 (Pappus). The
    // copies, 20 apart on the radius 20, do not meet: the pattern takes five more.
    let pi = std::f64::consts::PI;
    let hole = pi * 9.0 * 10.0 + 2.0 * 2.0 * pi * (3.0 + 0.5 / 3.0) * 0.125;
    assert!((v1 - (pi * 900.0 * 10.0 - hole)).abs() < 4e-7 * v1, "{v1}");
    assert!((v - (v1 - 5.0 * hole)).abs() < 4e-7 * v1, "{v1} -> {v}, expected {}", v1 - 5.0 * hole);
}

/// The volume of a disc r 24, 10 high, with `n` notches r 5 round centres 25 out, cut from
/// z 2 up, each top edge chamfered 1 mm: the disc, less the notches (`n` lenses of the two
/// circles, 8 deep) and the chamfers. A chamfer takes 6 - ρ above the point ρ from its notch's
/// axis, for 5 ≤ ρ < 6; where two chamfers overlap (on a tooth narrower than 2 mm) the nearer
/// notch's takes more, so each notch's share is the ring 5 ≤ ρ < 6 inside the disc and on its
/// side of the bisector with its neighbour, ±α(ρ) round the direction to the disc's centre:
/// 25² + ρ² - 2·25·ρ·cos α ≤ 24² (the disc), and sin(α + π/n) ≤ 25·sin(π/n)/ρ (the bisector).
fn chamfered_notch_ring_volume(n: f64) -> f64 {
    let (big, small, apart) = (24.0_f64, 5.0_f64, 25.0_f64);
    let lens = small * small * ((apart * apart + small * small - big * big) / (2.0 * apart * small)).det_acos()
        + big * big * ((apart * apart + big * big - small * small) / (2.0 * apart * big)).det_acos()
        - 0.5 * ((-apart + small + big) * (apart + small - big) * (apart - small + big) * (apart + small + big)).sqrt();
    let half = PI / n;
    let reach = |rho: f64| {
        let disc = ((apart * apart - big * big + rho * rho) / (2.0 * apart * rho)).det_acos();
        let s = apart * half.det_sin() / rho;
        if s < 1.0 { disc.min(s.det_asin() - half) } else { disc }
    };
    // Simpson's rule over 5 ≤ ρ ≤ 6 (the integrand has one kink, where the bisector takes over)
    let steps = 20_000;
    let h = 1.0 / f64::from(steps);
    let f = |rho: f64| (6.0 - rho) * rho * 2.0 * reach(rho);
    let mut sum = f(5.0) + f(6.0);
    for i in 1..steps {
        sum += if i % 2 == 1 { 4.0 } else { 2.0 } * f(5.0 + f64::from(i) * h);
    }
    let chamfer = sum * h / 3.0;
    PI * big * big * 10.0 - n * 8.0 * lens - n * chamfer
}

/// A circular pattern of 15 of a notch and its top edge's chamfer (14 built): the teeth between
/// the notches narrow to 0.44 mm, under the 1 mm chamfer, so each chamfer runs past its
/// neighbour's onto the rim. The last copy, between two chamfered notches, was refused
/// ("the chamfer is larger than the faces beside its edges allow ... 0.564649 mm"), and before
/// that the first copy's trim took the whole body ("would take off part of the body beyond its
/// sheet"): the crease where the chamfer crosses the rim past the tooth was never cut.
#[test]
fn a_ring_of_chamfered_notches_builds_when_the_teeth_are_narrower_than_the_chamfer() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 24, "height": 10, "axis": "Z", "name": "disc"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 25, 2], "radius": 5, "height": 9, "axis": "Z", "operation": "cut", "targets": ["Body1"], "name": "pocket"}),
    );
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 20, 10]], "distance": 1, "name": "chamfer", "body": "Body1"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["pocket", "chamfer"], "axis": "Z", "count": 15, "name": "pockets"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let expected = chamfered_notch_ring_volume(15.0);
    let v = volume(&mut s);
    assert!(rel(v, expected) < 1e-8, "{v}, expected {expected}");
}

/// The features are copied in timeline order, not in the order they were picked in: a chamfer
/// picked before its hole used to find no edge ("no edge near ...").
#[test]
fn pattern_of_features_picked_in_any_order_copies_them_in_timeline_order() {
    let mut reference = disc_with_chamfered_hole();
    run(
        &mut reference,
        "solid.pattern.circular",
        json!({"features": ["Bore", "TopChamfer", "BottomChamfer"], "axis": "Z", "count": 6, "angle": 360}),
    );
    let expected = volume(&mut reference);
    for picked in [["BottomChamfer", "TopChamfer", "Bore"], ["TopChamfer", "Bore", "BottomChamfer"]] {
        let mut s = disc_with_chamfered_hole();
        run(&mut s, "solid.pattern.circular", json!({"features": picked, "axis": "Z", "count": 6, "angle": 360}));
        assert!(rel(volume(&mut s), expected) < 1e-9, "{picked:?}");
    }
}

#[test]
fn pattern_count_units_explain_how_to_use_a_parameter() -> Result<(), Box<dyn std::error::Error>> {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Seed"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0]], "ids": ["line"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.add", json!({"name": "columns", "expression": "3", "unit": "mm"}));
    run(&mut s, "parameters.add", json!({"name": "turns", "expression": "3", "unit": "deg"}));
    for (command, field, params) in [
        ("solid.pattern.rectangular", "count1", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "spacing1": 10})),
        (
            "solid.pattern.rectangular",
            "count2",
            json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "spacing1": 10, "count1": 2, "dir2": [0, 1, 0], "spacing2": 10}),
        ),
        ("solid.pattern.circular", "count", json!({"bodies": ["Seed"], "axis": "Z"})),
        ("solid.pattern.path", "count", json!({"bodies": ["Seed"], "path_sketch": "Path", "path": ["line"], "spacing": 10})),
    ] {
        for (expression, message) in [
            ("columns", "`columns` is a length (mm); set its Unit to none to use it as a count"),
            ("columns * 2", "this expression is a length (mm)"),
            ("turns", "`turns` is an angle (deg); set its Unit to none to use it as a count"),
        ] {
            let mut params = params.clone();
            params[field] = json!(expression);
            let before = s.doc.to_json();
            let error = s.execute(command, &params).err().ok_or("dimensioned count was accepted")?.to_string();
            assert!(error.contains(message), "{command} {field}: {error}");
            assert_eq!(s.doc.to_json(), before);
        }
    }
    Ok(())
}

/// #9015: in an inch design, pattern spacing `baseLength - 1` subtracts one inch, not one mm.
#[test]
fn pattern_spacing_bare_offsets_follow_design_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "baseLength", "expression": "4"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Seed"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 2, "spacing1": "baseLength - 1"}));
    assert_eq!(s.model.state().bodies.len(), 2);
    // Spacing is 3 in = 76.2 mm (not 3 mm): the seed is 10 in, so the copy starts at x = 76.2.
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().expect("bodies");
    let xmin = |b: &Value| b["bbox"]["min"][0].as_f64().unwrap_or(0.0);
    assert!(bodies.iter().any(|b| (xmin(b) - 76.2).abs() < 1e-6), "expected a copy spaced 3 in apart, got {m}");
}

#[test]
fn pattern_count_fractions_are_refused() -> Result<(), Box<dyn std::error::Error>> {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Seed"}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2.5", "unit": ""}));
    for expression in [json!(2.5), json!("n"), json!("n * 2 - 2.5")] {
        let params = json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": expression, "spacing1": 10});
        let error = s.execute("solid.pattern.rectangular", &params).err().ok_or("fractional count was accepted")?.to_string();
        assert!(error.contains("a count must be a whole number;"), "{error}");
        assert!(error.contains("is 2.5"), "{error}");
        if expression == json!("n") {
            assert!(error.contains("`n` is 2.5"), "{error}");
        }
    }
    Ok(())
}

#[test]
fn pattern_count_integer_parameters_survive_save_and_reject_fractional_edits() -> Result<(), Box<dyn std::error::Error>> {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Seed"}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 10, "name": "Copies"}));
    assert_eq!(s.model.state().bodies.len(), 3);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json())?);
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(reopened.model.state().bodies.len(), 3);
    let error = reopened
        .execute("timeline.edit", &json!({"feature": "Copies", "set": {"pattern": {"count1": "n / 2"}}}))
        .err()
        .ok_or("fractional edit was accepted")?
        .to_string();
    assert!(error.contains("a count must be a whole number;"), "{error}");
    let mut saved = solidcraft_doc::Document::from_json(&s.doc.to_json())?;
    for feature in &mut saved.features {
        if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Rectangular { count1, .. }, .. } = &mut feature.kind {
            *count1 = "n / 2".into();
        }
    }
    let invalid = Session::new(solidcraft_doc::Document::from_json(&saved.to_json())?);
    assert!(invalid.model.results.iter().any(|r| r.error.as_ref().is_some_and(|e| e.contains("a count must be a whole number;"))));
    Ok(())
}

/// Editing a pattern behind the history marker (double-clicking its greyed-out item and pressing
/// OK) changes nothing in the model: the reply says so, where the edit used to look as if it had
/// silently failed, and it still carries what building the copies met (#8100).
#[test]
fn editing_a_rolled_back_pattern_says_it_is_not_built() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"corner":[0,0,0],"body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius":2,"height":20,"base":[10,15,-5],"operation":"cut","targets":["Plate"],"name":"Cut"}));
    let pattern = |count: u32, origin: [f64; 3]| json!({"features":["Cut"],"axis":{"origin":origin,"dir":[0,0,1]},"count":count});
    let redefine = |count, origin| json!({"feature":"Pattern","command":"solid.pattern.circular","params":pattern(count, origin)});
    let centre = [20.0, 15.0, 0.0];
    let hole = PI * 4.0 * 10.0;
    let mut first = pattern(2, centre);
    first["name"] = json!("Pattern");
    let id = run(&mut s, "solid.pattern.circular", first)["feature"].as_u64().unwrap();
    assert!(rel(volume(&mut s), 12000.0 - 2.0 * hole) < 1e-4);
    // A pattern that is built: the edit is built at once, with nothing to say.
    let reply = run(&mut s, "timeline.redefine", redefine(3, centre));
    assert_eq!(reply["rolled_back"], json!(false), "{reply}");
    assert!(reply.get("note").is_none(), "{reply}");
    assert!(rel(volume(&mut s), 12000.0 - 3.0 * hole) < 1e-4);
    // Behind the marker: the edit is kept but not built, and the reply says why nothing changed.
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    let reply = run(&mut s, "timeline.redefine", redefine(4, centre));
    assert_eq!(reply["rolled_back"], json!(true), "{reply}");
    assert_eq!(reply["note"], "Pattern is after the history marker, so it is not built: move the marker past it to build it");
    assert!(reply.get("warning").is_none(), "{reply}");
    assert!(rel(volume(&mut s), 12000.0 - hole) < 1e-4);
    assert!(s.model.result(id).is_some_and(|r| r.skipped && r.error.is_none()));
    run(&mut s, "timeline.roll_to", json!({}));
    assert!(rel(volume(&mut s), 12000.0 - 4.0 * hole) < 1e-4);
    // What building the rolled-back copies met still reaches the reply: here a copy that misses.
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    let reply = run(&mut s, "timeline.redefine", redefine(2, [0.0, 0.0, 0.0]));
    assert_eq!(reply["rolled_back"], json!(true), "{reply}");
    assert_eq!(reply["warning"], "1 of 1 cut copies remove no material", "{reply}");
}

/// A 100 x 60 x 30 box shelled 5 mm (floor included) with a 20 x 11 boss joined to its +Y wall:
/// 67,500 mm³ hollow, 73,500 mm³ with the boss, which adds 6,000 mm³ (#6452).
fn hollow_box_with_join_boss() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -30], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 30, "operation": "new", "name": "Block", "body_name": "Box"}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 30]], "thickness": 5, "name": "Shell"}));
    assert!(rel(volume(&mut s), 67500.0) < 1e-6, "hollow box");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Boss"}));
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[20, 29], [40, 29], [40, 40], [20, 40]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Boss", "distance": 30, "operation": "join", "targets": ["Box"], "name": "Join Boss"}));
    assert!(rel(volume(&mut s), 73500.0) < 1e-6, "joined boss");
    s
}

/// The copy of a join is built where the source stands, and the source's own material used to
/// read as the target already filling the copy's bottom band: the mirrored boss lost its
/// 20 x 10 x 5 mm floor-level slice with no warning (#6452).
#[test]
fn mirror_of_a_join_on_a_hollow_part_copies_the_whole_boss() {
    let mut s = hollow_box_with_join_boss();
    run(&mut s, "solid.mirror", json!({"features": ["Join Boss"], "plane": "XZ", "name": "Mirror Boss"}));
    assert!(rel(volume(&mut s), 79500.0) < 1e-6, "mirrored copy lost material");
}

#[test]
fn mirror_of_a_join_on_a_hollow_part_copies_the_whole_boss_across_a_custom_plane() {
    let mut s = hollow_box_with_join_boss();
    run(&mut s, "solid.mirror", json!({"features": ["Join Boss"], "plane": {"origin": [0, 0, 0], "normal": [0, 1, 0]}, "name": "Mirror Boss"}));
    assert!(rel(volume(&mut s), 79500.0) < 1e-6, "mirrored copy lost material");
}

#[test]
fn a_mirrored_join_keeps_a_detached_or_edge_touching_tab_separate() {
    for left in [-10, -7, -6, -4] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10-left, "width": 8, "height": 4, "corner": [left, -4, 0], "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tab"}));
        // The seed overlaps x=6..8. Its copy runs from x=-8 to -6, with the
        // bottom of its extrusion on the plate's top. At x=-6 it shares an
        // edge, and at x=-4 it is detached. Neither contact joins the pieces.
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [6, -1], "p1": [8, 1]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({
                "sketch": "Tab", "start_offset": 4, "distance": 3, "operation": "join",
                "targets": ["Plate"], "name": "Join Tab"
            }),
        );
        let seed_volume = f64::from(10 - left) * 8.0 * 4.0 + 12.0;
        assert!(rel(volume(&mut s), seed_volume) < 1e-9);
        let reply = run(&mut s, "solid.mirror", json!({"features": ["Join Tab"], "plane": "YZ"}));
        assert!(rel(volume(&mut s), seed_volume + 12.0) < 1e-9);
        let bodies = &s.model.state().bodies;
        match left {
            -6 => {
                assert_eq!(bodies.len(), 2);
                assert_eq!(bodies[1].name, "Plate (1)");
                assert!(rel(bodies[1].body.volume_at(1e-8).unwrap(), 12.0) < 1e-9);
                assert!(reply["notice"]["message"].as_str().is_some_and(|message| message.contains("edge")), "{reply}");
            }
            -4 => {
                assert_eq!(bodies.len(), 1);
                assert_eq!(bodies[0].body.lumps().unwrap().len(), 2);
                assert!(reply["warning"].as_str().is_some_and(|warning| warning.contains("`Plate` is now in 2 separate pieces")), "{reply}");
            }
            _ => {
                assert_eq!(bodies.len(), 1);
                assert_eq!(bodies[0].body.lumps().unwrap().len(), 1);
                assert!(reply["warning"].is_null(), "{reply}");
            }
        }
    }
}

#[test]
fn a_later_mirrored_extrusion_can_connect_an_earlier_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 14, "width": 8, "height": 4, "corner": [-4, -4, 0], "body_name": "Plate"}));
    for (name, p0, p1) in [("Tab", [6, -1], [8, 1]), ("Bridge", [3, -1], [7, 1])] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": name, "start_offset": 3, "distance": 3, "operation": "join", "targets": ["Plate"], "name": format!("Join {name}")}),
        );
    }
    let reply = run(&mut s, "solid.mirror", json!({"features": ["Join Tab", "Join Bridge"], "plane": "YZ"}));
    assert!(reply["warning"].is_null(), "{reply}");
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0].body.lumps().unwrap().len(), 1);
    // The plate is 448 mm³. At z=3..4,
    // only the reflected x=-8..-4 strip adds material. At z=4..6 both 5-by-2
    // footprints add material.
    assert!(rel(volume(&mut s), 496.0) < 1e-9);
}

/// Issue #21113: Feature Mirror joins two extruded tabs onto the opposite curved inner wall of a
/// symmetric cylindrical enclosure, whether both tabs come from one multi-profile Extrude
/// (`union_all_tagged`) or two separate Extrude features (`boolean_tagged_owned`).
#[test]
fn feature_mirror_joins_two_extruded_tabs_to_opposite_curved_wall() {
    let pt = |r: f64, deg: f64| -> [f64; 2] {
        let a = deg.to_radians();
        [r * a.det_cos(), r * a.det_sin()]
    };
    let add_annular_tab = |s: &mut Session, a0_deg: f64, a1_deg: f64| {
        run(s, "sketch.arc.center_point", json!({"center": [0, 0], "start": pt(25.0, a0_deg), "end": pt(25.0, a1_deg)}));
        run(s, "sketch.arc.center_point", json!({"center": [0, 0], "start": pt(20.0, a0_deg), "end": pt(20.0, a1_deg)}));
        run(s, "sketch.line", json!({"points": [pt(20.0, a0_deg), pt(25.0, a0_deg)], "closed": false}));
        run(s, "sketch.line", json!({"points": [pt(20.0, a1_deg), pt(25.0, a1_deg)], "closed": false}));
    };
    let make_enclosure = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 20, "body_name": "Housing"}));
        run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 22, "base": [0, 0, -1], "operation": "cut", "targets": ["Housing"]}));
        s
    };

    // Hollow cylinder (R_o = 30, R_i = 25, H = 20): 5500 * pi mm³.
    // Each 20° annular-sector tab (r in [20, 25], z in [4, 16]): 150 * pi mm³.
    let housing_vol = PI * (30.0 * 30.0 - 25.0 * 25.0) * 20.0;
    let tab_vol = 0.5 * (25.0 * 25.0 - 20.0 * 20.0) * 20.0_f64.to_radians() * 12.0;
    let seed_vol = housing_vol + 2.0 * tab_vol;
    let mirrored_vol = housing_vol + 4.0 * tab_vol;

    let assert_joined = |s: &mut Session, reply: &Value, label: &str| {
        assert!(reply["warning"].is_null(), "{label}: {reply}");
        assert!(reply["notice"].is_null(), "{label}: {reply}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{label}: {:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1, "{label}: expected one body");
        assert!(bodies[0].is_closed(), "{label}: expected closed solid");
        assert!(bodies[0].body.validity().is_empty(), "{label}: {:?}", bodies[0].body.validity());
        assert_eq!(bodies[0].body.lumps().unwrap().len(), 1, "{label}: expected single manifold lump");
        assert!(rel(volume(s), mirrored_vol) < 1e-6, "{label}: got {} vs expected {mirrored_vol}", volume(s));
    };

    // 1. Single Extrude feature with two tab profiles (exercises union_all_tagged).
    let mut s_single = make_enclosure();
    run(&mut s_single, "sketch.create", json!({"plane": "XY", "name": "Tabs"}));
    add_annular_tab(&mut s_single, 10.0, 30.0);
    add_annular_tab(&mut s_single, -30.0, -10.0);
    run(&mut s_single, "sketch.finish", json!({}));
    run(
        &mut s_single,
        "solid.extrude",
        json!({"sketch": "Tabs", "start_offset": 4, "distance": 12, "operation": "join", "targets": ["Housing"], "name": "Join Tabs"}),
    );
    assert!(rel(volume(&mut s_single), seed_vol) < 1e-6, "single seed: {}", volume(&mut s_single));
    let reply_single = run(&mut s_single, "solid.mirror", json!({"features": ["Join Tabs"], "plane": "YZ", "name": "Mirror Tabs"}));
    assert_joined(&mut s_single, &reply_single, "single multi-profile extrude");

    // 2. Two separate Extrude features mirrored together (exercises boolean_tagged_owned).
    let mut s_two = make_enclosure();
    for (sketch_name, feat_name, a0, a1) in [("TabUpper", "Join Tab Upper", 10.0, 30.0), ("TabLower", "Join Tab Lower", -30.0, -10.0)] {
        run(&mut s_two, "sketch.create", json!({"plane": "XY", "name": sketch_name}));
        add_annular_tab(&mut s_two, a0, a1);
        run(&mut s_two, "sketch.finish", json!({}));
        run(
            &mut s_two,
            "solid.extrude",
            json!({"sketch": sketch_name, "start_offset": 4, "distance": 12, "operation": "join", "targets": ["Housing"], "name": feat_name}),
        );
    }
    assert!(rel(volume(&mut s_two), seed_vol) < 1e-6, "two seeds: {}", volume(&mut s_two));
    let reply_two = run(&mut s_two, "solid.mirror", json!({"features": ["Join Tab Upper", "Join Tab Lower"], "plane": "YZ", "name": "Mirror Tabs"}));
    assert_joined(&mut s_two, &reply_two, "two separate extrudes");
}

/// A pure translation loses the same slice: the copy must be congruent to the original,
/// whatever filled the space where its tool was rebuilt (#6452).
#[test]
fn rectangular_pattern_of_a_join_on_a_hollow_part_copies_the_whole_boss() {
    let mut s = hollow_box_with_join_boss();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Join Boss"], "dir1": [0, -1, 0], "count1": 2, "spacing1": 69, "name": "Pattern Boss"}),
    );
    assert!(rel(volume(&mut s), 79500.0) < 1e-6, "patterned copy lost material");
}

/// A Move that copies can be the source of a feature pattern (#5931): each pattern copy is
/// another moved copy, placed round the axis, and the same as patterning the copied body.
#[test]
fn circular_pattern_of_a_moved_copy_adds_one_body_per_instance() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Block"}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [10, 0, 0], "copy": true, "name": "Move1"}));
    let one = volume(&mut s);
    run(&mut s, "solid.pattern.circular", json!({"features": ["Move1"], "axis": "Z", "count": 4, "angle": "360 deg"}));
    assert!(rel(volume(&mut s), one * 2.5) < 1e-6 && s.world_state().unwrap().bodies.len() == 5, "the moved copy repeats three more times");
    // Moving the first copy elsewhere moves the repeats with it: they follow the feature.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Move1", "command": "solid.move", "params": {"bodies": ["Block"], "translate": [20, 0, 0], "copy": true}}),
    );
    assert_eq!(s.world_state().unwrap().bodies.len(), 5);
    let far = s.world_state().unwrap().bodies.iter().map(|b| b.mesh().bounds().max.x).fold(f64::MIN, f64::max);
    assert!(far > 20.0, "the repeats follow the redefined Move: {far}");
}

/// A pattern of bodies makes copies that look and weigh like their sources (#12115): the same
/// part in another place. Two bodies, three along X: each source's two copies take its own
/// appearance or material, not the other source's and not the default.
#[test]
fn a_body_pattern_keeps_each_sources_appearance_and_material() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"center":[0,0,5],"operation":"new","body_name":"Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter":6,"height":20,"base":[0,0,10],"operation":"new","body_name":"Post"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Post"],"color":[200,30,30]}));
    run(&mut s, "material.assign", json!({"bodies":["Base"],"material":"Steel"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies":["Base","Post"],"dir1":[1,0,0],"count1":3,"spacing1":30}));
    let red = s.doc.appearances.bodies.get("Post").cloned().expect("Post is red");
    for copy in ["Base (2)", "Base (3)"] {
        assert_eq!(s.doc.resolved_body_material(copy), Some("Steel"), "{copy}");
        assert!(!s.doc.appearances.bodies.contains_key(copy), "{copy} was not painted");
    }
    for copy in ["Post (2)", "Post (3)"] {
        assert_eq!(s.doc.appearances.bodies.get(copy), Some(&red), "{copy}");
        assert_eq!(s.doc.resolved_body_material(copy), None, "{copy} has no material of its own");
    }
}

#[test]
fn a_body_pattern_keeps_appearance_when_a_source_has_fewer_copies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"center":[0,0,5],"operation":"new","body_name":"Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter":6,"height":20,"base":[0,0,10],"operation":"new","body_name":"Post"}));
    run(&mut s, "appearance.assign", json!({"bodies":["Post"],"color":[200,30,30]}));
    run(&mut s, "material.assign", json!({"bodies":["Base"],"material":"Steel"}));
    let result = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies":["Base","Post"],"dir1":[1,0,0],"count1":4,"spacing1":30,"skip_members":[[2,0,0],[3,0,0]]}),
    );
    let feature = result["feature"].as_u64().unwrap();
    let state = s.model.state();
    let red = s.doc.appearances.bodies.get("Post").unwrap();
    let (mut bases, mut posts) = (0, 0);
    for copy in state.bodies.iter().filter(|b| b.feature == feature) {
        if copy.mesh().bounds().max.z < 20.0 {
            bases += 1;
            assert_eq!(s.doc.copy_seed_body(&copy.name), Some("Base"));
            assert_eq!(s.doc.resolved_body_material(&copy.name), Some("Steel"));
            assert!(!s.doc.materials.contains_key(&copy.name));
            assert!(!s.doc.appearances.bodies.contains_key(&copy.name));
        } else {
            posts += 1;
            assert_eq!(s.doc.copy_seed_body(&copy.name), Some("Post"));
            assert_eq!(s.doc.appearances.bodies.get(&copy.name), Some(red));
            assert_eq!(s.doc.resolved_body_material(&copy.name), None);
            assert!(!s.doc.materials.contains_key(&copy.name));
        }
    }
    assert_eq!((bases, posts), (1, 3));
}

/// A pattern of bodies that makes no copy (a count of 1) is still added: the copies' look is
/// copied only where there are copies.
#[test]
fn a_body_pattern_with_no_copies_is_still_added() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"center":[0,0,5],"operation":"new","body_name":"Base"}));
    run(&mut s, "material.assign", json!({"bodies":["Base"],"material":"Steel"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies":["Base"],"dir1":[1,0,0],"count1":1,"spacing1":30}));
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// Regression (#21245): editing a body pattern via `timeline.edit` copies source material and
/// appearance onto newly created copies (from `count1 = 1` or more copies), preserves an
/// existing copy's explicit override, and applies a newly chosen seed body's material/appearance.
#[test]
fn editing_a_body_pattern_keeps_source_material_and_appearance_on_copies() {
    // 1) Increasing count1 via timeline.edit copies material & appearance while keeping overrides.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [0, 50, 0], "operation": "new", "body_name": "Post"}));
    run(&mut s, "material.assign", json!({"bodies": ["Base"], "material": "Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Base"], "color": [40, 120, 200]}));
    run(&mut s, "material.assign", json!({"bodies": ["Post"], "material": "Brass"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Post"], "color": [200, 30, 30]}));
    let blue = s.doc.appearances.bodies.get("Base").cloned().expect("Base has appearance");
    let red = s.doc.appearances.bodies.get("Post").cloned().expect("Post is red");
    let pat = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Base"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}))["feature"]
        .as_u64()
        .unwrap();
    // Override Base (2) manually; it must stay Brass/green when count1 rises to 4.
    run(&mut s, "material.assign", json!({"bodies": ["Base (2)"], "material": "Brass"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Base (2)"], "color": [20, 180, 60]}));
    let green = s.doc.appearances.bodies.get("Base (2)").cloned().expect("Base (2) is green");

    run(&mut s, "timeline.edit", json!({"feature": pat, "set": {"pattern.count1": 4}}));
    assert_eq!(s.doc.materials.get("Base (2)").map(String::as_str), Some("Brass"));
    assert_eq!(s.doc.appearances.bodies.get("Base (2)"), Some(&green));
    for copy in ["Base (3)", "Base (4)"] {
        assert_eq!(s.doc.resolved_body_material(copy), Some("Steel"), "{copy}");
        assert_eq!(s.doc.appearances.bodies.get(copy), Some(&blue), "{copy}");
    }

    // 2) Starting from count1 = 1 (no initial copies), raising count1 to 3 copies onto new copies.
    let mut one = Session::default();
    run(&mut one, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Base"}));
    run(&mut one, "material.assign", json!({"bodies": ["Base"], "material": "Aluminum"}));
    let single = run(&mut one, "solid.pattern.rectangular", json!({"bodies": ["Base"], "dir1": [1, 0, 0], "count1": 1, "spacing1": 30}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut one, "timeline.edit", json!({"feature": single, "set": {"pattern.count1": 3}}));
    for copy in ["Base (2)", "Base (3)"] {
        assert_eq!(one.doc.resolved_body_material(copy), Some("Aluminum"), "{copy}");
    }

    // 3) Changing the seed body via timeline.edit copies the new seed body's material and look.
    run(&mut s, "timeline.edit", json!({"feature": pat, "set": {"bodies": ["Post"], "pattern.count1": 3}}));
    for copy in ["Post (2)", "Post (3)"] {
        assert_eq!(s.doc.resolved_body_material(copy), Some("Brass"), "{copy}");
        assert_eq!(s.doc.appearances.bodies.get(copy), Some(&red), "{copy}");
    }

    // 4) Switching to an unstyled seed body while keeping explicit copy names clears stale
    // material and appearance entries from the previous seed.
    let mut clear = Session::default();
    run(&mut clear, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Styled"}));
    run(&mut clear, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 40, 5], "operation": "new", "body_name": "Plain"}));
    run(&mut clear, "material.assign", json!({"bodies": ["Styled"], "material": "Steel"}));
    run(&mut clear, "appearance.assign", json!({"bodies": ["Styled"], "color": [40, 120, 200]}));
    let named_pat =
        run(&mut clear, "solid.pattern.rectangular", json!({"bodies": ["Styled"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}))["feature"]
            .as_u64()
            .unwrap();
    run(&mut clear, "timeline.edit", json!({"feature": named_pat, "set": {"body_names": ["CopyA", "CopyB"]}}));
    run(&mut clear, "timeline.edit", json!({"feature": named_pat, "set": {"bodies": ["Styled"]}}));
    // Re-seed from Styled -> CopyA/CopyB carry Steel and appearance; now switch to Plain.
    run(&mut clear, "material.assign", json!({"bodies": ["CopyA", "CopyB"], "material": "Steel"}));
    run(&mut clear, "appearance.assign", json!({"bodies": ["CopyA", "CopyB"], "color": [40, 120, 200]}));
    run(&mut clear, "timeline.edit", json!({"feature": named_pat, "set": {"bodies": ["Plain"], "body_names": ["CopyA", "CopyB"]}}));
    for copy in ["CopyA", "CopyB"] {
        assert_eq!(clear.doc.materials.get(copy), None, "{copy}");
        assert_eq!(clear.doc.appearances.bodies.get(copy), None, "{copy}");
    }
}

/// #12199: a path whose curves are listed out of chain order is the same path as in chain order.
#[test]
fn pattern_on_path_orders_the_curves_into_one_chain() {
    // Four lines: (10,10) → (30,10) → (30,30) → (60,30) → (60,10); 90 mm long.
    let copies = |order: [&str; 4]| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [9, 9, 0], "body_name": "Pin"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        for (id, a, b) in [("l1", [10, 10], [30, 10]), ("l2", [30, 10], [30, 30]), ("l3", [30, 30], [60, 30]), ("l4", [60, 30], [60, 10])] {
            run(&mut s, "sketch.line", json!({"points": [a, b], "connect": false, "ids": [id]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.pattern.path", json!({"bodies": ["Pin"], "path_sketch": "Path", "path": order, "count": 4, "spacing": 25}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let mut at: Vec<(i64, i64)> = m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| ((b["bbox"]["min"][0].as_f64().unwrap() * 1e3).round() as i64, (b["bbox"]["min"][1].as_f64().unwrap() * 1e3).round() as i64))
            .collect();
        at.sort();
        at
    };
    // The copies sit 0, 25, 50 and 75 mm along the path, as displacements from its start.
    let want = vec![(9_000, 9_000), (29_000, 14_000), (39_000, 29_000), (59_000, 24_000)];
    assert_eq!(copies(["l1", "l2", "l3", "l4"]), want);
    assert_eq!(copies(["l1", "l3", "l2", "l4"]), want);
    assert_eq!(copies(["l4", "l3", "l2", "l1"]), copies(["l4", "l2", "l3", "l1"]));
}

/// #12199: putting the listed curves in chain order does not join curves with a gap between
/// them: such a path is still refused.
#[test]
fn pattern_on_path_with_a_gap_is_still_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [9, 9, 0], "body_name": "Pin"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    // (10,10) → (30,10), then a 20 mm gap, then (30,30) → (60,30).
    for (id, a, b) in [("l1", [10, 10], [30, 10]), ("l3", [30, 30], [60, 30])] {
        run(&mut s, "sketch.line", json!({"points": [a, b], "connect": false, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    for order in [["l1", "l3"], ["l3", "l1"]] {
        let p = json!({"bodies": ["Pin"], "path_sketch": "Path", "path": order, "count": 3, "spacing": 10});
        let error = s.execute("solid.pattern.path", &p).unwrap_err().to_string();
        assert!(error.contains("not connected end to end"), "{order:?}: {error}");
    }
}

/// #24969: a sketch picked with the features built from it is left out of a mirror or pattern,
/// which copies those features, instead of failing with "Sketch cannot be patterned or mirrored
/// yet". A pin of radius 3 and height 10 on a 100 x 40 x 10 plate is patterned 3 times 10 apart
/// (x = 20, 30, 40) and mirrored across x = 50 with its sketch picked: six pins. #26200: a pick of
/// the sketch alone, in a mirror or a pattern, is refused saying what copies it instead, and
/// leaves the timeline as it was.
#[test]
fn mirror_and_pattern_leave_out_a_picked_sketch() {
    let pin = std::f64::consts::PI * 9.0 * 10.0;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Boss"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 20], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Boss", "distance": 10, "operation": "join", "name": "Pin"}));
    let r =
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Boss", "Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "Row"}));
    assert!(r["error"].is_null(), "pattern: {r}");
    assert!(rel(volume(&mut s), 40000.0 + 3.0 * pin) < 1e-6, "pattern: {}", volume(&mut s));
    let plane = json!({"origin": [50, 0, 0], "normal": [1, 0, 0]});
    let features = s.doc.features.len();
    let alone = [
        ("solid.mirror", json!({"features": ["Boss"], "plane": plane})),
        ("solid.mirror", json!({"features": ["Boss"], "plane": "XZ"})),
        ("solid.pattern.rectangular", json!({"features": ["Boss"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10})),
    ];
    for (cmd, p) in alone {
        let error = s.execute(cmd, &p).map(|_| ()).unwrap_err().to_string();
        assert!(error.contains("Boss is a sketch") && error.contains("the sketch's own Mirror or Pattern"), "{cmd}: {error}");
        assert_eq!(s.doc.features.len(), features, "{cmd}: the refused copy is not left in the timeline");
    }
    let r = run(&mut s, "solid.mirror", json!({"features": ["Boss", "Pin", "Row"], "plane": plane}));
    assert!(r["error"].is_null(), "mirror: {r}");
    assert!(rel(volume(&mut s), 40000.0 + 6.0 * pin) < 1e-6, "mirror: {}", volume(&mut s));
}

/// #12585: a pattern or mirror of an Offset Face repeats it at the copied faces instead of
/// failing with "cannot be patterned or mirrored yet". A 40 x 30 x 20 box whose top is split into
/// strips at x = 10 and x = 30 has its left strip raised 5; the copy raises the right strip.
#[test]
fn pattern_and_mirror_of_an_offset_face_raise_the_copied_face() {
    for (copy, params) in [
        ("solid.mirror", json!({"features": ["Raise"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.pattern.rectangular", json!({"features": ["Raise"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
        run(&mut s, "solid.split_face", json!({"faces": [[20, 15, 20]], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
        run(&mut s, "solid.offset_face", json!({"faces": [[5, 15, 20]], "distance": 5, "name": "Raise"}));
        let strip = 10.0 * 30.0 * 5.0;
        assert!(rel(volume(&mut s), 24000.0 + strip) < 1e-6, "{copy}: the source raises one strip");
        let r = run(&mut s, copy, params);
        assert!(r["error"].is_null(), "{copy}: {r}");
        assert!(rel(volume(&mut s), 24000.0 + 2.0 * strip) < 1e-6, "{copy}: {} vs {}", volume(&mut s), 24000.0 + 2.0 * strip);
    }
}

/// #31414: an Offset Face or Draft that names its body (`body: "Block"`) repeats on each copy of
/// that body when the pattern or mirror copies the box too. Before, the copy kept looking on the
/// original `Block` and failed with "invalid input: no face at [80, 0, 5]".
#[test]
fn pattern_and_mirror_of_named_body_offset_face_and_draft_edit_each_copied_body() {
    let draft_volume = 16000.0 - 2000.0 * 5.0_f64.to_radians().det_tan();
    let cases = [
        ("offset_face", json!({"body": "Block", "faces": [[20, 0, 5]], "distance": 3, "name": "Edit1"}), 17200.0),
        ("draft", json!({"body": "Block", "faces": [[20, 0, 5]], "angle": 5, "neutral": "XY", "name": "Edit1"}), draft_volume),
    ];
    for (kind, edit_params, each_want) in cases {
        for (copy, copy_params) in [
            ("solid.pattern.rectangular", json!({"features": ["BlockBox", "Edit1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60})),
            ("solid.mirror", json!({"features": ["BlockBox", "Edit1"], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}})),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
            let edit_cmd = if kind == "offset_face" { "solid.offset_face" } else { "solid.draft" };
            run(&mut s, edit_cmd, edit_params.clone());
            let r = run(&mut s, copy, copy_params);
            assert!(r["error"].is_null(), "{kind} {copy}: {r}");
            let st = s.model.state();
            assert_eq!(st.bodies.len(), 2, "{kind} {copy}");
            for b in &st.bodies {
                let v = b.measure().unwrap().volume;
                assert!(rel(v, each_want) < 1e-6, "{kind} {copy} {}: {v} vs {each_want}", b.name);
            }
        }
    }
}

/// #31414: a Delete Face that names its body (`body: "Block"`) deletes the copied face on each
/// copied body, both with `heal: true` and with `heal: false` followed by `surface.stitch`.
#[test]
fn pattern_of_named_body_delete_face_edits_each_copied_body() {
    // Heal on: delete a pocket's floor/side face on a box, pattern box + DeleteFace.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 3, "height": 12, "operation": "cut", "targets": ["Block"], "name": "Hole1"}));
    run(&mut s, "face.delete", json!({"body": "Block", "faces": [[3, 0, 5]], "heal": true, "name": "DeleteFace1"}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["BlockBox", "Hole1", "DeleteFace1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}),
    );
    assert!(r["error"].is_null(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2);
    for b in &st.bodies {
        let v = b.measure().unwrap().volume;
        assert!(rel(v, 16000.0) < 1e-6, "{}: {v}", b.name);
    }

    // Heal off + Stitch: mirror/pattern of box + named-body DeleteFace + Stitch.
    let mut s2 = Session::default();
    run(&mut s2, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    run(&mut s2, "face.delete", json!({"body": "Block", "faces": [[20, 0, 5]], "heal": false, "name": "DeleteFace1"}));
    run(&mut s2, "sketch.create", json!({"plane": "YZ", "offset": 20, "name": "Opening"}));
    run(&mut s2, "sketch.rectangle.two_point", json!({"p0": [-20, 0], "p1": [20, 10]}));
    run(&mut s2, "sketch.finish", json!({}));
    run(&mut s2, "solid.extrude", json!({"sketch": "Opening", "distance": 2.0, "taper": -45, "operation": "new", "body_name": "Cap"}));
    run(&mut s2, "face.delete", json!({"faces": [[20, 0, 5]], "body": "Cap", "heal": false}));
    run(&mut s2, "surface.stitch", json!({"bodies": ["Block", "Cap"], "name": "Stitch1"}));
    let r = run(
        &mut s2,
        "solid.pattern.rectangular",
        json!({"features": ["BlockBox", "DeleteFace1", "Stitch1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}),
    );
    assert!(r["error"].is_null() && r["warning"].is_null(), "{r}");
    let st2 = s2.model.state();
    assert_eq!(st2.bodies.len(), 2);
    for b in &st2.bodies {
        assert!(!b.body.is_surface(), "{} should be solid", b.name);
        let v = b.measure().unwrap().volume;
        assert!(rel(v, 16000.0 + CAP) < 1e-6, "{}: {v}", b.name);
    }
}

/// #31414: chained edits in one pattern (`[BlockBox, Fillet1, OffsetFace1(body: "Block")]` and
/// `[BlockBox, Fillet1, DeleteFace1(body: "Block")]`) still find the copied body after the Fillet
/// wraps its lineage in a Stage operand.
#[test]
fn pattern_of_chained_fillet_and_named_body_face_edit_finds_staged_copy() {
    let round = 10.0 * (4.0 - PI);
    // Fillet + OffsetFace on +X face.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    run(&mut s, "solid.fillet", json!({"body": "Block", "edges": [[-20, -20, 5]], "radius": 2, "name": "Fillet1"}));
    run(&mut s, "solid.offset_face", json!({"body": "Block", "faces": [[20, 0, 5]], "distance": 3, "name": "OffsetFace1"}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["BlockBox", "Fillet1", "OffsetFace1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}),
    );
    assert!(r["error"].is_null(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2);
    for b in &st.bodies {
        let v = b.measure().unwrap().volume;
        assert!(rel(v, 17200.0 - round) < 1e-6, "{}: {v}", b.name);
    }

    // Fillet + DeleteFace on the filleted corner face (heals back to the sharp box).
    let mut s2 = Session::default();
    run(&mut s2, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    run(&mut s2, "solid.fillet", json!({"body": "Block", "edges": [[-20, -20, 5]], "radius": 2, "name": "Fillet1"}));
    let fillet_pt = -20.0 + 2.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    run(&mut s2, "face.delete", json!({"body": "Block", "faces": [[fillet_pt, fillet_pt, 5.0]], "heal": true, "name": "DeleteFace1"}));
    let r = run(
        &mut s2,
        "solid.pattern.rectangular",
        json!({"features": ["BlockBox", "Fillet1", "DeleteFace1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}),
    );
    assert!(r["error"].is_null(), "{r}");
    let st2 = s2.model.state();
    assert_eq!(st2.bodies.len(), 2);
    for b in &st2.bodies {
        let v = b.measure().unwrap().volume;
        assert!(rel(v, 16000.0) < 1e-6, "{}: {v}", b.name);
    }
}

/// #31414: when a pattern does NOT copy the named body (`Base`), a named-body OffsetFace on a
/// boss joined onto `Base` still edits the copied bosses on `Base`.
#[test]
fn pattern_of_boss_and_named_body_offset_face_without_copying_base_keeps_base() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 5, "corner": [10, 15, 10], "operation": "join", "targets": ["Base"], "name": "Boss1"}),
    );
    run(&mut s, "solid.offset_face", json!({"body": "Base", "faces": [[15, 20, 15]], "distance": 3, "name": "OffsetFace1"}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Boss1", "OffsetFace1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}));
    assert!(r["error"].is_null(), "{r}");
    let want = 40000.0 + 2.0 * (10.0 * 10.0 * 8.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
}

/// #31414: inside a moved/rotated component, a pattern in `Part` of a box and a named-body
/// OffsetFace or Draft edits both the original and the copied body; and a pattern from `root`
/// of a joined boss and a named-body OffsetFace on `Base` (`PickFrames.at = Some(...)`) edits both
/// bosses on `Base`.
#[test]
fn pattern_of_moved_component_named_body_offset_face_and_draft() {
    let draft_volume = 16000.0 - 2000.0 * 5.0_f64.to_radians().det_tan();
    for (kind, edit_cmd, edit_params, each_want) in [
        ("offset_face", "solid.offset_face", json!({"body": "Block", "faces": [[20, 0, 5]], "distance": 3, "name": "Edit1"}), 17200.0),
        ("draft", "solid.draft", json!({"body": "Block", "faces": [[20, 0, 5]], "angle": 5, "neutral": "XY", "name": "Edit1"}), draft_volume),
    ] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
        run(&mut s, edit_cmd, edit_params);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0], "translate": [10, 20, 5]}),
        );
        run(&mut s, "component.capture_position", json!({}));
        run(&mut s, "component.activate", json!({"component": "Part"}));
        let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["BlockBox", "Edit1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}));
        assert!(r["error"].is_null(), "{kind}: {r}");
        let ws = s.world_state().unwrap();
        assert_eq!(ws.bodies.len(), 2, "{kind}");
        for b in &ws.bodies {
            let v = b.measure().unwrap().volume;
            assert!(rel(v, each_want) < 1e-6, "{kind} {}: {v} vs {each_want}", b.name);
        }
    }

    // Pattern from `root` of a joined boss and a named-body OffsetFace on `Base` in a moved component.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 5, "corner": [10, 15, 10], "operation": "join", "targets": ["Base"], "name": "Boss1"}),
    );
    run(&mut s, "solid.offset_face", json!({"body": "Base", "faces": [[15, 20, 15]], "distance": 3, "name": "OffsetFace1"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0], "translate": [10, 20, 5]}),
    );
    run(&mut s, "component.capture_position", json!({}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Boss1", "OffsetFace1"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 50}));
    assert!(r["error"].is_null(), "root pattern: {r}");
    let want = 40000.0 + 2.0 * (10.0 * 10.0 * 8.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "root pattern: {} vs {want}", volume(&mut s));
}

/// #31414: when a multi-body creator makes two bodies and a named-body OffsetFace edits only one
/// (`BlockB`), a pattern of both features edits only each copy of `BlockB` and leaves `BlockA`
/// unchanged.
#[test]
fn pattern_of_multi_body_extrude_and_named_body_offset_face_edits_only_matching_copy() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sk"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, -20], "p1": [80, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sk", "distance": 10, "operation": "new", "name": "TwoBoxes"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2);
    run(&mut s, "body.rename", json!({"body": names[0], "name": "BlockA"}));
    run(&mut s, "body.rename", json!({"body": names[1], "name": "BlockB"}));
    run(&mut s, "solid.offset_face", json!({"body": "BlockB", "faces": [[80, 0, 5]], "distance": 3, "name": "OffsetFace1"}));
    let r =
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["TwoBoxes", "OffsetFace1"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 60}));
    assert!(r["error"].is_null(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 4);
    let mut vols: Vec<f64> = st.bodies.iter().map(|b| b.measure().unwrap().volume).collect();
    vols.sort_by(f64::total_cmp);
    assert!(rel(vols[0], 16000.0) < 1e-6 && rel(vols[1], 16000.0) < 1e-6, "{vols:?}");
    assert!(rel(vols[2], 17200.0) < 1e-6 && rel(vols[3], 17200.0) < 1e-6, "{vols:?}");
}

/// #31414: skipping an instance in a pattern of a box and a named-body OffsetFace keeps the
/// remaining instances paired with their own copied bodies.
#[test]
fn pattern_with_skipped_instance_and_named_body_offset_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    run(&mut s, "solid.offset_face", json!({"body": "Block", "faces": [[20, 0, 5]], "distance": 3, "name": "OffsetFace1"}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["BlockBox", "OffsetFace1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 60, "skip": [2]}),
    );
    assert!(r["error"].is_null(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2);
    for b in &st.bodies {
        let v = b.measure().unwrap().volume;
        assert!(rel(v, 17200.0) < 1e-6, "{}: {v}", b.name);
    }
}

/// #31414: a Fillet or Chamfer that names `body: "Block"` on an edge shared with a touching body
/// `Other` blends each copy of `Block` when patterned together, leaving `Other` and its copies
/// untouched.
#[test]
fn pattern_of_named_body_fillet_and_chamfer_on_touching_bodies_blends_only_named_copy() {
    let round = 40.0 * (4.0 - PI);
    let bevel = 40.0 * 2.0;
    for (cmd, param, blend_loss) in [("solid.fillet", "radius", round), ("solid.chamfer", "distance", bevel)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [20, 0, 0], "body_name": "Other", "name": "OtherBox"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Block", "name": "BlockBox"}));
        let mut p = json!({"body": "Block", "edges": [[20, 20, 10]], "tangent_chain": false, "name": "Blend1"});
        p[param] = json!(2);
        run(&mut s, cmd, p);
        let r = run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["OtherBox", "BlockBox", "Blend1"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 60}),
        );
        assert!(r["error"].is_null(), "{cmd}: {r}");
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 4, "{cmd}");
        let mut vols: Vec<f64> = st.bodies.iter().map(|b| b.measure().unwrap().volume).collect();
        vols.sort_by(f64::total_cmp);
        let want_block = 8000.0 - blend_loss;
        assert!(rel(vols[0], want_block) < 1e-6 && rel(vols[1], want_block) < 1e-6, "{cmd}: {vols:?} vs {want_block}");
        assert!(rel(vols[2], 16000.0) < 1e-6 && rel(vols[3], 16000.0) < 1e-6, "{cmd}: {vols:?}");
    }
}

/// #31414: a Thread with `faces: [{"body": "Pin", ...}]` (`target_bodies`) threads each copied
/// body when patterned together with the cylinder, including when `body_name_template` renames
/// the copied bodies (`modelled_threads` records follow the renamed body).
#[test]
fn pattern_of_cylinder_and_named_body_thread_threads_each_copy() {
    for modeled in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "body_name": "Pin", "name": "PinCyl"}));
        run(
            &mut s,
            "solid.thread",
            json!({"faces": [{"body": "Pin", "point": [4, 0, 5]}], "designation": "M8", "modeled": modeled, "name": "Thread1"}),
        );
        let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["PinCyl", "Thread1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
        assert!(r["error"].is_null(), "modeled={modeled}: {r}");
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 2, "modeled={modeled}");
        if modeled {
            let full = std::f64::consts::PI * 16.0 * 10.0;
            for b in &st.bodies {
                let v = b.measure().unwrap().volume;
                assert!(v < full - 1.0, "modeled={modeled} {}: {v} should be threaded (< {full})", b.name);
            }
        } else {
            let mut bodies: Vec<&str> = st.threads.iter().map(|t| t.body.as_str()).collect();
            bodies.sort_unstable();
            assert_eq!(bodies.len(), 2, "cosmetic threads: {bodies:?}");
            assert_ne!(bodies[0], bodies[1], "cosmetic threads should target distinct bodies");
        }
    }

    // With `body_name_template`, modelled thread records must also be remapped to the final name.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "body_name": "Pin", "name": "PinCyl"}));
    run(&mut s, "solid.thread", json!({"faces": [{"body": "Pin", "point": [4, 0, 5]}], "designation": "M8", "modeled": true, "name": "Thread1"}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["PinCyl", "Thread1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "body_name_template": "Pin-{i}"}),
    );
    assert!(r["error"].is_null(), "template: {r}");
    let st = s.model.state();
    assert!(st.body("Pin-1").is_some(), "expected Pin-1 in {:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let mut thread_bodies: Vec<&str> = st.modelled_threads.values().flatten().map(|t| t.body.as_str()).collect();
    thread_bodies.sort_unstable();
    assert_eq!(thread_bodies, vec!["Pin", "Pin-1"]);
}

/// #31414 review: when a multi-body constructor makes `A` and `B` and `skip_members` excludes
/// only `A` in the first copy, the copied named-body OffsetFace on `A` falls back to `A` rather
/// than redirecting to `B`'s copy.
#[test]
fn pattern_of_multi_body_extrude_excluding_named_member_keeps_original_body_fallback() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sk"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [140, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sk", "distance": 10, "operation": "new", "name": "TwoBoxes"}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2);
    run(&mut s, "body.rename", json!({"body": names[0], "name": "A"}));
    run(&mut s, "body.rename", json!({"body": names[1], "name": "B"}));
    run(&mut s, "solid.offset_face", json!({"body": "A", "faces": [[20, 20, 10]], "distance": 0.01, "name": "OffsetA"}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["TwoBoxes", "OffsetA"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 5, "skip_members": [[2, "TwoBoxes", 0]]}),
    );
    assert!(r["error"].is_null(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 3);
    // Original A receives the initial offset + fallback copy offset = 10.02 mm height.
    let v_a = st.body("A").unwrap().measure().unwrap().volume;
    assert!(rel(v_a, 40.0 * 40.0 * 10.02) < 1e-6, "A: {v_a}");
    // B and its copy remain untouched at 10.0 mm height.
    for b in st.bodies.iter().filter(|b| b.name != "A") {
        let v = b.measure().unwrap().volume;
        assert!(rel(v, 16000.0) < 1e-6, "{}: {v}", b.name);
    }
}

/// #31414 review: patterning `solid.move` (`copy: true`) together with a named-body OffsetFace on
/// the moved copy does not apply the offset a second time to the live copy.
#[test]
fn pattern_of_move_copy_and_named_body_offset_face_does_not_double_offset() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, 60, 0], "copy": true, "body_name": "B", "name": "MoveCopy"}));
    run(&mut s, "solid.offset_face", json!({"body": "B", "faces": [[20, 80, 10]], "distance": 0.01, "name": "OffsetB"}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["MoveCopy", "OffsetB"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}));
    assert!(r["error"].is_null(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 3);
    let v_b = st.body("B").unwrap().measure().unwrap().volume;
    let v_copy = st.bodies.iter().find(|b| b.name != "A" && b.name != "B").unwrap().measure().unwrap().volume;
    let want = 40.0 * 40.0 * 10.01;
    assert!(rel(v_b, want) < 1e-6, "B: {v_b} vs {want}");
    assert!(rel(v_copy, want) < 1e-6, "B copy: {v_copy} vs {want}");
}

/// #31414 review: patterning a plural cosmetic Thread together with only one of its target
/// cylinders from `root` groups the resolved faces by owner component so both targets succeed.
#[test]
fn pattern_from_root_of_one_cylinder_and_plural_thread_groups_by_component() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 50, "base": [0, 0, 0], "body_name": "CylA", "name": "MakeA"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 50, "base": [20, 0, 0], "body_name": "CylB", "name": "MakeB"}));
    run(
        &mut s,
        "solid.thread",
        json!({
            "faces": [{"body": "CylA", "point": [4, 0, 25]}, {"body": "CylB", "point": [24, 0, 25]}],
            "designation": "M8",
            "modeled": false,
            "name": "ThreadBoth"
        }),
    );
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 10]}));
    run(&mut s, "component.capture_position", json!({}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["MakeA", "ThreadBoth"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 5}));
    assert!(r["error"].is_null(), "{r}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 3);
    assert!(st.threads.iter().any(|t| t.body == "CylA"));
    assert!(st.threads.iter().any(|t| t.body == "CylB"));
    assert!(st.threads.iter().any(|t| t.body != "CylA" && t.body != "CylB"), "copied cylinder should also be threaded: {:?}", st.threads);
}

/// #18048: a pattern or mirror of a Draft drafts the copied face instead of failing with
/// "Draft1 cannot be patterned or mirrored yet". A 20 x 20 x 20 pad joined on a 100 x 40 x 10
/// plate has its side at x = 10 drafted 5 deg about its bottom edge (neutral plane z = 10): the
/// side sweeps a wedge of 0.5 * 20 * (20 tan 5 deg) * 20 = 4000 tan 5 deg. Each copy of the pad
/// is drafted by the same wedge, whether the pad is copied with the draft or was copied before.
#[test]
fn pattern_and_mirror_of_a_draft_draft_the_copied_face() {
    let wedge = 4000.0 * 5.0_f64.to_radians().det_tan();
    let pattern = json!({"dir1": [1, 0, 0], "count1": 2, "spacing1": 50});
    let with = |features: Value, mut p: Value| {
        p["features"] = features;
        p
    };
    let cases = [
        ("mirror", None, ("solid.mirror", json!({"features": ["Pad1", "Draft1"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}))),
        ("pattern", None, ("solid.pattern.rectangular", with(json!(["Pad1", "Draft1"]), pattern.clone()))),
        (
            "pattern of the draft alone",
            Some(with(json!(["Pad1"]), pattern.clone())),
            ("solid.pattern.rectangular", with(json!(["Draft1"]), pattern.clone())),
        ),
    ];
    for (what, before, (copy, params)) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"corner": [10, 10, 10], "length": 20, "width": 20, "height": 20, "operation": "join", "name": "Pad1"}));
        let pad_copied_before = before.is_some();
        if let Some(p) = before {
            let r = run(&mut s, "solid.pattern.rectangular", p);
            assert!(r["error"].is_null(), "{what}: {r}");
        }
        let pads = volume(&mut s);
        run(
            &mut s,
            "solid.draft",
            json!({"faces": [[10, 20, 20]], "angle": "5 deg", "neutral": {"origin": [0, 0, 10], "normal": [0, 0, 1]}, "name": "Draft1"}),
        );
        let drafted = volume(&mut s) - pads;
        assert!(rel(drafted.abs(), wedge) < 1e-6, "{what}: the source drafts {drafted} mm³, not ±{wedge}");
        let r = run(&mut s, copy, params);
        assert!(r["error"].is_null(), "{what}: {r}");
        // Both pads undrafted: the second pad is either there already or copied now.
        let pads = if pad_copied_before { pads } else { 48000.0 + 8000.0 };
        let want = pads + 2.0 * drafted;
        assert!(rel(volume(&mut s), want) < 1e-6, "{what}: {} vs {want}", volume(&mut s));
    }
}

/// A pattern or mirror of a Combine combines a copy of its tool bodies with its target, with the
/// Combine's operation, instead of failing with "Combine1 cannot be patterned or mirrored yet".
/// The tools are taken as the Combine found them: a cut that did not keep its tools has removed
/// them. A 10 x 10 x 10 peg at x = 10..20, z = 5..15 cuts a 10 x 10 x 5 notch out of a
/// 100 x 40 x 10 plate; three copies 30 apart cut three notches, a mirror across x = 50 two. A
/// join of the peg sitting on the plate adds 1000 mm³ for each copy. The copies make no body.
#[test]
fn pattern_and_mirror_of_a_combine_combine_the_copied_tools() {
    let pattern = json!({"features": ["Combine1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30});
    let mirror = json!({"features": ["Combine1"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}});
    let cases = [
        ("cut, pattern", "cut", false, 5, ("solid.pattern.rectangular", pattern.clone()), 40000.0 - 3.0 * 500.0, 1),
        ("cut, mirror", "cut", false, 5, ("solid.mirror", mirror.clone()), 40000.0 - 2.0 * 500.0, 1),
        ("cut keeping the peg, pattern", "cut", true, 5, ("solid.pattern.rectangular", pattern.clone()), 40000.0 - 3.0 * 500.0 + 1000.0, 2),
        ("join, pattern", "join", false, 10, ("solid.pattern.rectangular", pattern.clone()), 40000.0 + 3.0 * 1000.0, 1),
        ("join, mirror", "join", false, 10, ("solid.mirror", mirror), 40000.0 + 2.0 * 1000.0, 1),
    ];
    for (what, operation, keep_tools, z, (copy, params), want, bodies) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"corner": [10, 15, z], "length": 10, "width": 10, "height": 10, "body_name": "Peg"}));
        run(
            &mut s,
            "solid.combine",
            json!({"target": "Plate", "tools": ["Peg"], "operation": operation, "keep_tools": keep_tools, "name": "Combine1"}),
        );
        let r = run(&mut s, copy, params);
        assert!(r["error"].is_null(), "{what}: {r}");
        assert!(rel(volume(&mut s), want) < 1e-6, "{what}: {} vs {want}", volume(&mut s));
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], bodies, "{what}: {m}");
    }
}

/// A 40 x 40 x 5 plate (8000 mm³, body Plate, feature PlateBox), a new-body peg (body Peg, feature
/// PegCyl) and a Combine PegCut of the plate with the peg. For a cut or an intersect the peg is r 5,
/// 20 tall through the plate (125 pi of it inside, 500 pi in all); for a join it is r 5, 10 tall
/// standing on the plate (250 pi).
fn combined_plate(keep_tools: bool, operation: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
    let (z, height) = if operation == "join" { (5, 10) } else { (-5, 20) };
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 5, "height": height, "base": [20, 20, z], "operation": "new_body", "body_name": "Peg", "name": "PegCyl"}),
    );
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Peg"], "operation": operation, "keep_tools": keep_tools, "name": "PegCut"}));
    s
}

/// The bodies by name, with their volumes.
fn named_volumes(s: &mut Session) -> BTreeMap<String, f64> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap_or("").to_string(), b["volume_mm3"].as_f64().unwrap_or(f64::NAN)))
        .collect()
}

/// The bodies are exactly `want`, by name, each with its volume.
fn assert_named_volumes(what: &str, s: &mut Session, want: &[(&str, f64)]) {
    let got = named_volumes(s);
    let names: Vec<&String> = got.keys().collect();
    let mut wanted: Vec<&str> = want.iter().map(|(n, _)| *n).collect();
    wanted.sort_unstable();
    assert_eq!(names, wanted, "{what}: {got:?}");
    for (name, volume) in want {
        assert!(rel(got[*name], *volume) < 1e-6, "{what}: {name} {} vs {volume}", got[*name]);
    }
}

/// A pattern of a new-body plate and a Combine that cuts it with a peg, with copies skipped, cuts
/// each kept copy of the plate. Before, a skip made the pattern fail with "unknown body `Peg`, a
/// tool of PegCut" when the peg was gone by the pattern (not kept, or removed later), and with the
/// peg kept every copy of the plate stayed uncut: each copy's cut went to the original plate,
/// already cut there. Named copies (`body_name_template`) took the same path even with no skip.
/// The copies are 100 apart along X, or 90 deg apart about a Z axis 50 from the plate, so no two
/// meet; a cut plate is 8000 - 125 pi. A pattern of the Combine alone, 12 apart with copy 3 of 3
/// skipped, cuts the one plate twice. Skipping only the plate of copy 2 leaves the Combine's copy
/// there out, with no warning: it has no plate of its own to cut (with another kind of feature in
/// the pattern too, see `a_combine_copy_whose_plate_is_skipped_is_left_out_beside_a_cut`).
#[test]
fn a_pattern_with_skipped_copies_cuts_each_kept_copy_of_a_combine_target() {
    let cut_plate = 8000.0 - 125.0 * PI;
    let row = |extra: Value| {
        let mut p = json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    let rect = "solid.pattern.rectangular";
    let round =
        json!({"features": ["PlateBox", "PegCut"], "axis": {"origin": [-50, 20, 0], "dir": [0, 0, 1]}, "count": 4, "angle": "270 deg", "skip": [3]});
    // (what, pattern, its parameters, plates, each plate's volume, names that must be there)
    let cases = [
        ("skip 2 of 3", rect, row(json!({"skip": [2]})), 2, cut_plate, vec![]),
        ("skip 2 and 3 of 4", rect, row(json!({"count1": 4, "skip": [2, 3]})), 2, cut_plate, vec![]),
        ("circular, skip 3 of 4", "solid.pattern.circular", round, 3, cut_plate, vec![]),
        ("named copies, no skip", rect, row(json!({"join": false, "body_name_template": "Plate {i}"})), 3, cut_plate, vec!["Plate 1", "Plate 2"]),
        (
            "named copies, skip 2 of 3",
            rect,
            row(json!({"join": false, "skip": [2], "body_name_template": "Plate {i}"})),
            2,
            cut_plate,
            vec!["Plate 2"],
        ),
        ("skip only the plate of copy 2", rect, row(json!({"skip_members": [[2, "PlateBox", 0]]})), 2, cut_plate, vec![]),
        (
            "the Combine alone, skip 3 of 3",
            rect,
            json!({"features": ["PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 12, "skip": [3]}),
            1,
            8000.0 - 2.0 * 125.0 * PI,
            vec![],
        ),
    ];
    for (what, command, params, plates, plate, names) in &cases {
        for keep_tools in [false, true] {
            for join in [false, true] {
                let mut p = params.clone();
                if p.get("join").is_some() || p["features"].as_array().is_some_and(|f| f.len() == 1) {
                    if join {
                        continue;
                    }
                } else {
                    p["join"] = json!(join);
                }
                let what = format!("{what}, keep_tools {keep_tools}, join {join}");
                let mut s = combined_plate(keep_tools, "cut");
                let r = s.execute(command, &p).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(r["error"].is_null() && r["warning"].is_null(), "{what}: {r}");
                let bodies = named_volumes(&mut s);
                let (pegs, made): (Vec<_>, Vec<_>) = bodies.iter().partition(|(name, _)| *name == "Peg");
                assert_eq!(made.len(), *plates, "{what}: {bodies:?}");
                assert!(made.iter().all(|(_, v)| rel(**v, *plate) < 1e-6), "{what}: {bodies:?}");
                assert_eq!(pegs.len(), usize::from(keep_tools), "{what}: {bodies:?}");
                assert!(pegs.iter().all(|(_, v)| rel(**v, 500.0 * PI) < 1e-6), "{what}: {bodies:?}");
                for name in names {
                    assert!(bodies.contains_key(*name), "{what}: no {name} in {bodies:?}");
                }
            }
        }
    }
    // Kept, but removed by a later feature before the pattern: gone by the pattern all the same.
    let mut s = combined_plate(true, "cut");
    run(&mut s, "solid.remove", json!({"bodies": ["Peg"]}));
    run(&mut s, rect, row(json!({"skip": [2]})));
    let bodies = named_volumes(&mut s);
    assert_eq!(bodies.len(), 2, "tool removed later: {bodies:?}");
    assert!(bodies.values().all(|v| rel(*v, cut_plate) < 1e-6), "tool removed later: {bodies:?}");
}

/// A Combine join or intersect patterned with its target and a skipped copy changes each kept
/// copy of the target, as without the skip: a 250 pi peg joined on top of each plate, or each
/// plate cut down to the 125 pi of the peg inside it. Before, the skip failed when the peg was
/// gone, and with it kept the join went to the original plate (in two pieces) and the intersect
/// found nothing of the original plate at the copy.
#[test]
fn a_skipped_pattern_of_a_combine_join_or_intersect_changes_each_kept_copy() {
    for (operation, plate) in [("join", 8000.0 + 250.0 * PI), ("intersect", 125.0 * PI)] {
        for keep_tools in [false, true] {
            let what = format!("{operation}, keep_tools {keep_tools}");
            let mut skipped = combined_plate(keep_tools, operation);
            let r = run(
                &mut skipped,
                "solid.pattern.rectangular",
                json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "skip": [2]}),
            );
            assert!(r["warning"].is_null(), "{what}: {r}");
            let bodies = named_volumes(&mut skipped);
            let plates: Vec<f64> = bodies.iter().filter(|(n, _)| *n != "Peg").map(|(_, v)| *v).collect();
            assert_eq!(plates.len(), 2, "{what}: {bodies:?}");
            assert!(plates.iter().all(|v| rel(*v, plate) < 1e-6), "{what}: {bodies:?}");
            assert_eq!(bodies.contains_key("Peg"), keep_tools, "{what}: {bodies:?}");
        }
    }
}

/// The skip markers of a pattern of a plate and the Combine that cuts it: the plate's copies are
/// drawn, the Combine's are counted as members that cannot be picked one by one, as when it keeps
/// its peg. Before, the markers failed with "unknown body `Peg`" once the Combine had removed the
/// peg. A Combine whose tool feature is suppressed has no members, so nothing is said about it.
#[test]
fn skip_markers_of_a_pattern_count_a_combine_whose_tool_is_gone() {
    let params = json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "skip": [2]});
    for keep_tools in [false, true] {
        let s = combined_plate(keep_tools, "cut");
        let info = s.pattern_marker_info("solid.pattern.rectangular", &params).unwrap_or_else(|e| panic!("keep_tools {keep_tools}: {e}"));
        assert!(!info.markers.is_empty(), "keep_tools {keep_tools}");
        assert_eq!(info.unavailable_members, info.markers.len(), "keep_tools {keep_tools}: one Combine member per plate copy");
    }
    let mut s = combined_plate(false, "cut");
    run(&mut s, "timeline.suppress", json!({"feature": "PegCyl", "suppressed": true}));
    let info = s.pattern_marker_info("solid.pattern.rectangular", &params).unwrap();
    assert_eq!(info.unavailable_members, 0);
}

/// Patterns around a skipped pattern of a plate and its Combine cut, with the peg kept or not:
/// every copy of the plate is cut. An outer pattern of an inner one with a skip takes the same
/// path as a skip of its own; so does an outer pattern with a skip of an inner one without, and a
/// mirror of the skipped pattern. With a new-body tab copied after the Combine, each copy is named
/// after the body it copies (Plate (2), Tab (2)), the skipped copy taking no name from them. With
/// no skip anywhere the copies are as before.
#[test]
fn patterns_around_a_skipped_combine_pattern_cut_every_plate_and_keep_their_names() {
    let cut = 8000.0 - 125.0 * PI;
    let peg = 500.0 * PI;
    let inner = |skip: bool| {
        let mut p = json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "name": "Inner"});
        if skip {
            p["skip"] = json!([2]);
        }
        p
    };
    for keep_tools in [false, true] {
        let with_peg = |mut want: Vec<(&'static str, f64)>| {
            if keep_tools {
                want.push(("Peg", peg));
            }
            want
        };
        let what = |case: &str| format!("{case}, keep_tools {keep_tools}");
        // An outer pattern, no skip, of the inner pattern with copy 2 skipped.
        let mut s = combined_plate(keep_tools, "cut");
        run(&mut s, "solid.pattern.rectangular", inner(true));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Inner"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 100}));
        assert_named_volumes(&what("outer of a skipped inner"), &mut s, &with_peg(vec![("Plate", cut), ("Plate (2)", cut), ("Plate (3)", cut)]));
        // An outer pattern with copy 2 skipped, of the plate, the Combine and an inner pattern.
        let mut s = combined_plate(keep_tools, "cut");
        run(&mut s, "solid.pattern.rectangular", inner(false));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["PlateBox", "PegCut", "Inner"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 100, "skip": [2]}),
        );
        let bodies = named_volumes(&mut s);
        let plates: Vec<f64> = bodies.iter().filter(|(n, _)| *n != "Peg").map(|(_, v)| *v).collect();
        assert_eq!(plates.len(), 6, "{}: {bodies:?}", what("skipped outer"));
        assert!(plates.iter().all(|v| rel(*v, cut) < 1e-6), "{}: {bodies:?}", what("skipped outer"));
        // A mirror of the plate, the Combine and the skipped pattern.
        let mut s = combined_plate(keep_tools, "cut");
        run(&mut s, "solid.pattern.rectangular", inner(true));
        run(&mut s, "solid.mirror", json!({"features": ["PlateBox", "PegCut", "Inner"], "plane": {"origin": [0, 100, 0], "normal": [0, 1, 0]}}));
        assert_named_volumes(&what("mirror"), &mut s, &with_peg(vec![("Plate", cut), ("Plate (2)", cut), ("Body1", cut), ("Body2", cut)]));
        // A new-body tab after the Combine, copied too, copy 2 skipped: the names are kept.
        let mut s = combined_plate(keep_tools, "cut");
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 50, 0], "length": 10, "width": 10, "height": 5, "operation": "new_body", "body_name": "Tab", "name": "TabBox"}),
        );
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features": ["PlateBox", "PegCut", "TabBox"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "join": false, "skip": [2]}),
        );
        assert_named_volumes(&what("tab"), &mut s, &with_peg(vec![("Plate", cut), ("Tab", 500.0), ("Plate (2)", cut), ("Tab (2)", 500.0)]));
    }
    // No skip anywhere: unchanged.
    let mut s = combined_plate(false, "cut");
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "join": true}),
    );
    assert_named_volumes("no skip, join", &mut s, &[("Plate", cut), ("Plate (2)", cut), ("Plate (3)", cut)]);
    let mut s = combined_plate(true, "cut");
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "join": false}),
    );
    assert_named_volumes("no skip, keep_tools", &mut s, &[("Plate", cut), ("Peg", peg), ("Plate (2)", cut), ("Plate (3)", cut)]);
}

/// A skipped pattern of a plate and its Combine cut made with the peg kept, then the Combine
/// edited to remove the peg: the pattern still builds, with its copy cut. Undone, the peg is back
/// and the copy still cut; redone and reopened, the same. Before, the edit left the pattern
/// failing with "unknown body `Peg`, a tool of PegCut", and a reopened design the same.
#[test]
fn a_skipped_combine_pattern_still_builds_when_the_combine_stops_keeping_its_tool() {
    let cut = 8000.0 - 125.0 * PI;
    let mut s = combined_plate(true, "cut");
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "join": true, "skip": [2]}),
    );
    let kept = [("Plate", cut), ("Peg", 500.0 * PI), ("Plate (2)", cut)];
    assert_named_volumes("kept", &mut s, &kept);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "PegCut", "command": "solid.combine", "params": {"target": "Plate", "tools": ["Peg"], "operation": "cut", "keep_tools": false}}),
    );
    let removed = [("Plate", cut), ("Plate (2)", cut)];
    assert_named_volumes("edited", &mut s, &removed);
    run(&mut s, "edit.undo", json!({}));
    assert_named_volumes("undone", &mut s, &kept);
    run(&mut s, "edit.redo", json!({}));
    assert_named_volumes("redone", &mut s, &removed);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_named_volumes("reopened", &mut reopened, &removed);
}

/// A member skip of the plate of copy 2 leaves the Combine's copy there out also when the pattern
/// copies a feature that is not a new body: a 4 x 4 x 5 notch (80 mm³) cut into a separate
/// 260 x 40 x 5 base, whose copies all land in the base. Before, that copy of the Combine went to
/// the original plate: a cut warned that it removed nothing, an intersect failed, a join stuck the
/// peg onto the original plate.
#[test]
fn a_combine_copy_whose_plate_is_skipped_is_left_out_beside_a_cut() {
    for (operation, plate) in [("cut", 8000.0 - 125.0 * PI), ("join", 8000.0 + 250.0 * PI), ("intersect", 125.0 * PI)] {
        for keep_tools in [false, true] {
            let what = format!("{operation}, keep_tools {keep_tools}");
            let mut s = combined_plate(keep_tools, operation);
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-10, 100, 0], "length": 260, "width": 40, "height": 5, "operation": "new_body", "body_name": "Base"}),
            );
            run(&mut s, "solid.box", json!({"corner": [10, 110, 0], "length": 4, "width": 4, "height": 5, "operation": "cut", "name": "Notch"}));
            let r = s
                .execute(
                    "solid.pattern.rectangular",
                    &json!({"features": ["PlateBox", "PegCut", "Notch"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "skip_members": [[2, "PlateBox", 0]]}),
                )
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(r["warning"].is_null(), "{what}: {r}");
            let bodies = named_volumes(&mut s);
            assert!(rel(bodies["Base"], 52000.0 - 3.0 * 80.0) < 1e-6, "{what}: {bodies:?}");
            let plates: Vec<f64> = bodies.iter().filter(|(n, _)| *n != "Peg" && *n != "Base").map(|(_, v)| *v).collect();
            assert_eq!(plates.len(), 2, "{what}: {bodies:?}");
            assert!(plates.iter().all(|v| rel(*v, plate) < 1e-6), "{what}: {bodies:?}");
        }
    }
}

/// The same member skip with only two copies, 12 apart on a 100 x 40 x 5 plate (20000 mm³) with
/// an r 3 hole through it at x 10 (45 pi): the one copy of the plate is skipped, so no instance
/// has a plate of its own, and the Combine's copy is still left out. The plate keeps its one
/// hole; the kept peg is r 3 by 20 (180 pi). Before, the copy went to the original plate and cut
/// a second hole at x 22 in it, with no warning.
#[test]
fn a_combine_copy_is_left_out_when_the_only_copy_of_its_plate_is_skipped() {
    for keep_tools in [false, true] {
        for join in [false, true] {
            let what = format!("keep_tools {keep_tools}, join {join}");
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 3, "height": 20, "base": [10, 20, -5], "operation": "new_body", "body_name": "Peg", "name": "PegCyl"}),
            );
            run(
                &mut s,
                "solid.combine",
                json!({"target": "Plate", "tools": ["Peg"], "operation": "cut", "keep_tools": keep_tools, "name": "PegCut"}),
            );
            let r = s
                .execute(
                    "solid.pattern.rectangular",
                    &json!({"features": ["PlateBox", "PegCut"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 12, "join": join, "skip_members": [[2, "PlateBox", 0]]}),
                )
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(r["warning"].is_null(), "{what}: {r}");
            let mut want = vec![("Plate", 20000.0 - 45.0 * PI)];
            if keep_tools {
                want.push(("Peg", 180.0 * PI));
            }
            assert_named_volumes(&what, &mut s, &want);
        }
    }
}

/// A 4 mm bar across the plate cuts it in two 18 x 40 x 5 halves (3600 mm³ each). Named copies
/// with the plate of copy 2 skipped: copy 3's plate is named for its slot, Plate 2, as without the
/// cut, and the half its cut splits off keeps a name of its own, never that of another copy.
#[test]
fn named_copies_split_by_a_combine_cut_keep_their_own_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [18, -5, -5], "length": 4, "width": 50, "height": 15, "operation": "new_body", "body_name": "Bar", "name": "BarBox"}),
    );
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Bar"], "operation": "cut", "name": "BarCut"}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["PlateBox", "BarCut"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "join": false, "body_name_template": "Plate {i}", "skip_members": [[2, "PlateBox", 0]]}),
    );
    assert!(r["warning"].is_null(), "{r}");
    let bodies = named_volumes(&mut s);
    assert_eq!(bodies.len(), 4, "{bodies:?}");
    assert!(bodies.values().all(|v| rel(*v, 3600.0) < 1e-6), "{bodies:?}");
    assert!(bodies.contains_key("Plate 2"), "{bodies:?}");
    assert!(!bodies.contains_key("Plate 1"), "{bodies:?}");
}

/// The skip markers of a pattern of a Combine its copies refuse give that refusal, as the pattern
/// does: a Combine whose pin is placed against the plate by constraints.
#[test]
fn skip_markers_of_a_refused_combine_give_its_refusal() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate", "name": "PlateBox"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2, "height": 12, "base": [30, 20, -1], "operation": "cut", "targets": ["Plate"], "name": "Pilot"}),
    );
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [200, 200, 0], "operation": "new_body", "body_name": "Pin"}));
    let placement = json!([
        {"type": "concentric", "target": {"circle": [32, 20, 5]}, "tool": {"circle": [205, 200, 15]}},
        {"type": "flush", "target": {"face": [80, 50, 10]}, "tool": {"face": [200, 200, 30]}}
    ]);
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Pin"], "operation": "cut", "placement": placement, "name": "PinCut"}));
    let params = json!({"features": ["PlateBox", "PinCut"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 100, "skip": [2]});
    let refused = s.execute("solid.pattern.rectangular", &params).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("places its tool with constraints"), "{refused}");
    let markers = s.pattern_marker_info("solid.pattern.rectangular", &params).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(markers.contains("places its tool with constraints"), "{markers}");
}

/// An outer pattern of an inner pattern of the plate and of the Combine that cuts the plate: the
/// outer pattern copies the inner one's plates, never the plate itself, so the Combine's copy has
/// no plate to cut and says so, as it did before. Its copies of the plates are numbered by the
/// inner pattern, and are not taken for skipped copies of the plate.
#[test]
fn an_outer_pattern_of_a_plate_pattern_and_its_combine_still_says_the_cut_misses() {
    for keep_tools in [false, true] {
        let what = format!("keep_tools {keep_tools}");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "name": "Inner"}));
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [20, 20, -5], "operation": "new_body", "body_name": "Peg"}));
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Peg"], "operation": "cut", "keep_tools": keep_tools, "name": "PegCut"}));
        let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Inner", "PegCut"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 100}));
        let told = r["warning"].as_str().unwrap_or_default();
        assert!(told.contains("1 of 1 cut copies remove no material"), "{what}: {r}");
        assert!(told.contains("copies only the copies `Inner` made, not `PlateBox` itself"), "{what}: {r}");
        let bodies = named_volumes(&mut s);
        assert!(rel(bodies["Plate"], 8000.0 - 125.0 * PI) < 1e-6, "{what}: {bodies:?}");
        assert_eq!(bodies.values().filter(|v| rel(**v, 8000.0) < 1e-9).count(), 4, "{what}: {bodies:?}");
    }
}

/// A cylinder post, a new-body bar through its top and a Combine that cuts a
/// slot with the bar, patterned together. A skipped copy gives what a pattern without that copy
/// gives: three copies 130 apart up Z with copy 2 skipped are two copies 260 apart, and four
/// copies over 270 deg about the post's axis with copy 4 skipped are three over 180 deg. Before,
/// the skip failed with "unknown body `Bar`, a tool of SlotCut" without Keep Tools, and with it
/// each copy of the post stayed uncut.
#[test]
fn a_skipped_copy_of_a_slotted_post_pattern_gives_the_pattern_without_that_copy() {
    let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
    let pairs = [
        (
            "up Z, skip 2 of 3",
            "solid.pattern.rectangular",
            json!({"dir1": [0, 0, 1], "count1": 3, "spacing1": 130, "skip": [2]}),
            json!({"dir1": [0, 0, 1], "count1": 2, "spacing1": 260}),
        ),
        (
            "circular, skip 4 of 4",
            "solid.pattern.circular",
            json!({"axis": axis, "count": 4, "angle": "270 deg", "skip": [4]}),
            json!({"axis": axis, "count": 3, "angle": "180 deg"}),
        ),
    ];
    for (what, command, skipped, without) in pairs {
        for keep_tools in [false, true] {
            for join in [false, true] {
                let what = format!("{what}, keep_tools {keep_tools}, join {join}");
                let built = |params: &Value| {
                    let mut s = Session::default();
                    run(&mut s, "solid.cylinder", json!({"radius": 44, "height": 120, "base": [0, 0, 0], "name": "Post"}));
                    run(
                        &mut s,
                        "solid.box",
                        json!({"corner": [40, -3, 70], "length": 40, "width": 6, "height": 40, "operation": "new_body", "body_name": "Bar", "name": "BarBox"}),
                    );
                    run(
                        &mut s,
                        "solid.combine",
                        json!({"target": "Body1", "tools": ["Bar"], "operation": "cut", "keep_tools": keep_tools, "name": "SlotCut"}),
                    );
                    let mut p = params.clone();
                    p["features"] = json!(["Post", "BarBox", "SlotCut"]);
                    p["join"] = json!(join);
                    let r = s.execute(command, &p).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(r["error"].is_null(), "{what}: {r}");
                    let m = run(&mut s, "inspect.measure", json!({}));
                    (volume(&mut s), m["body_count"].clone())
                };
                let (got, want) = (built(&skipped), built(&without));
                assert!(rel(got.0, want.0) < 1e-6, "{what}: {} vs {}", got.0, want.0);
                assert_eq!(got.1, want.1, "{what}");
            }
        }
    }
}

/// The face names of every body of the model, body by body.
fn body_face_names(s: &Session) -> Vec<Vec<String>> {
    s.model.state().bodies.iter().map(|b| (*solidcraft_doc::naming::face_names(b)).clone()).collect()
}

/// #38275: a design saved and opened again keeps what was made after a Combine in every copy of a
/// pattern, under the face names it was saved with. A 40 x 40 x 5 plate has a radius 5 peg cut
/// out of it (8000 - 125 pi), then a radius 2 through hole (20 pi), or a 6 x 6 boss standing 1
/// above it (36), and three copies 100 apart. At height 4 the plate with the hole is
/// 6400 - 116 pi. At spacing 90 the steps before the pattern are not built again.
#[test]
fn pattern_of_a_combine_keeps_the_later_features_after_reopening() {
    let hole = json!({"radius": 2, "height": 20, "base": [6, 30, -5], "operation": "cut", "targets": ["Plate"], "name": "Later"});
    let boss = json!({"corner": [3, 27, 0], "length": 6, "width": 6, "height": 6, "operation": "join", "targets": ["Plate"], "name": "Later"});
    let low = json!({"feature": "PlateBox", "set": {"height": "4"}});
    let closer = json!({"feature": "Row", "set": {"pattern.spacing1": "90"}});
    let cases = [
        ("hole, height", "solid.cylinder", &hole, &low, 6400.0 - 116.0 * PI),
        ("hole, spacing", "solid.cylinder", &hole, &closer, 8000.0 - 145.0 * PI),
        ("boss, spacing", "solid.box", &boss, &closer, 8036.0 - 125.0 * PI),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("row.sc");
    for (what, command, later, edit, want) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [25, 25, -5], "operation": "new_body", "body_name": "Peg"}));
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Peg"], "operation": "cut", "name": "C1"}));
        run(&mut s, command, later.clone());
        let row = json!({"features": ["PlateBox", "C1", "Later"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "join": false, "name": "Row"});
        run(&mut s, "solid.pattern.rectangular", row);
        let saved = body_face_names(&s);
        run(&mut s, "file.save", json!({"path": path.to_str().unwrap()}));

        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path.to_str().unwrap()}));
        run(&mut opened, "timeline.edit", edit.clone());
        let m = run(&mut opened, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 3, "{what}: {m}");
        for body in m["bodies"].as_array().unwrap() {
            let volume = body["volume_mm3"].as_f64().unwrap();
            assert!(rel(volume, want) < 1e-6, "{what}: {volume} vs {want} in {body}");
        }
        assert_eq!(body_face_names(&opened), saved, "{what}");
    }
}

/// #38275: a round on an edge of a copy's pocket finds its edge again when the design is edited
/// after it was saved and opened. A 40 x 40 plate of height h has a 10 x 10 pocket cut through it
/// by a Combine, then a radius 2 hole: h (1600 - 100 - 4 pi). Of three copies 100 apart, the second
/// has a radius 2 round in the pocket's corner at (20, 20), which adds h (4 - pi). With a plane made
/// between the peg and the Combine, the step before the Combine did not make its tool: the copies
/// (no round here) keep the hole all the same.
#[test]
fn a_round_on_a_copys_combine_pocket_finds_its_edge_after_reopening() {
    let low = json!({"feature": "PlateBox", "set": {"height": "4"}});
    let closer = json!({"feature": "Row", "set": {"pattern.spacing1": "90"}});
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rounded.sc");
    for (what, edit, h, plane_between) in
        [("spacing", &closer, 5.0, false), ("height", &low, 4.0, false), ("spacing, plane between", &closer, 5.0, true)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
        run(&mut s, "solid.box", json!({"corner": [20, 20, -5], "length": 10, "width": 10, "height": 20, "body_name": "Peg"}));
        if plane_between {
            run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Between"}));
        }
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Peg"], "operation": "cut", "name": "C1"}));
        let hole = json!({"radius": 2, "height": 20, "base": [6, 30, -5], "operation": "cut", "targets": ["Plate"], "name": "Later"});
        run(&mut s, "solid.cylinder", hole);
        let row = json!({"features": ["PlateBox", "C1", "Later"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100, "join": false, "name": "Row"});
        run(&mut s, "solid.pattern.rectangular", row);
        if !plane_between {
            run(&mut s, "solid.fillet", json!({"edges": [[120, 20, 2.5]], "radius": 2, "name": "Round"}));
        }
        let saved = body_face_names(&s);
        run(&mut s, "file.save", json!({"path": path.to_str().unwrap()}));

        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path.to_str().unwrap()}));
        run(&mut opened, "timeline.edit", edit.clone());
        let m = run(&mut opened, "inspect.measure", json!({}));
        let mut volumes: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
        volumes.sort_by(f64::total_cmp);
        let plain = h * (1500.0 - 4.0 * PI);
        let round = if plane_between { 0.0 } else { h * (4.0 - PI) };
        let want = [plain, plain, plain + round];
        assert!(volumes.len() == 3 && volumes.iter().zip(want).all(|(v, w)| rel(*v, w) < 1e-6), "{what}: {volumes:?} vs {want:?}");
        if !plane_between {
            assert_eq!(body_face_names(&opened), saved, "{what}");
        }
    }
}

/// A circular pattern of a Combine cuts a groove for each copy of its tool round the axis: a
/// stringer slot repeated round a fuselage. A 4 x 7 x 60 bar at |y| <= 2, z = 18..25, x = 20..80
/// cuts a slot into a cylinder of radius 20 along X and stays (Keep tools). The slot's section is
/// the part of the circle above z = 18 with |y| <= 2: 2 sqrt(396) + 400 asin(0.1) - 4 * 18.
/// Six copies at 60 deg do not meet: the cylinder loses six slots, and the bar is still there.
#[test]
fn circular_pattern_of_a_combine_cuts_a_slot_round_the_axis() {
    let section = 2.0 * 396.0_f64.sqrt() + 400.0 * 0.1_f64.det_asin() - 4.0 * 18.0;
    let slot = 60.0 * section;
    let (cylinder, bar) = (PI * 400.0 * 100.0, 4.0 * 7.0 * 60.0);
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [1, 0, 0], "radius": 20, "height": 100, "body_name": "Fuselage"}));
    run(&mut s, "solid.box", json!({"corner": [20, -2, 18], "length": 60, "width": 4, "height": 7, "body_name": "Stringer"}));
    run(&mut s, "solid.combine", json!({"target": "Fuselage", "tools": ["Stringer"], "operation": "cut", "keep_tools": true, "name": "Slot"}));
    assert!(rel(volume(&mut s), cylinder - slot + bar) < 1e-6, "one slot: {}", volume(&mut s));
    let r = run(&mut s, "solid.pattern.circular", json!({"features": ["Slot"], "axis": {"origin": [0, 0, 0], "dir": [1, 0, 0]}, "count": 6}));
    assert!(r["error"].is_null(), "{r}");
    let want = cylinder - 6.0 * slot + bar;
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 2, "{m}");
}

/// A root mirror or pattern of a root Combine that cuts a part placed turned and lifted cuts the
/// world copy of its tool, as a copy of a root cut does (#19451). Peg, a root 6 x 5 x 10 box at
/// x 1..7, y 5..10, z 25..35, cuts a 6 x 5 x 5 pocket into BoxB where it is shown (z 20..30).
/// Mirrored across x = 5, its image at x 3..9 widens that to one 8 x 5 pocket; patterned 10 along
/// -x, it adds a second at x -9..-3. The copies were moved in BoxB's own frame, turned with it.
#[test]
fn a_copied_combine_into_a_turned_and_lifted_part_cuts_the_world_copy_of_its_tool() {
    let mirror = json!({"features": ["PegCut"], "plane": "MirrorPlane"});
    let pattern = json!({"features": ["PegCut"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 10});
    for (command, params, want, ends) in [
        ("solid.mirror", mirror, 16000.0 - 200.0, vec![(40.0, [5.0, 7.5, 25.0])]),
        ("solid.pattern.rectangular", pattern, 16000.0 - 300.0, vec![(30.0, [-6.0, 7.5, 25.0]), (30.0, [4.0, 7.5, 25.0])]),
    ] {
        let mut s = placed_parts(180.0, 20.0);
        run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
        run(&mut s, "solid.box", json!({"corner": [1, 5, 25], "length": 6, "width": 5, "height": 10, "operation": "new", "body_name": "Peg"}));
        run(&mut s, "solid.combine", json!({"target": "BoxB", "tools": ["Peg"], "operation": "cut", "keep_tools": true, "name": "PegCut"}));
        let (one, _, _) = pockets(&mut s, "BoxB");
        assert!(rel(one, 16000.0 - 150.0) < 1e-9, "{command}: the Combine alone leaves {one}");
        let r = run(&mut s, command, params);
        assert!(r["error"].is_null() && r["warning"].is_null(), "{command}: {r}");
        let (v, _, got) = pockets(&mut s, "BoxB");
        let case = format!("{command}: {v} {got:?}");
        assert!(rel(v, want) < 1e-9, "{case}");
        assert!(got.len() == ends.len() && got.iter().zip(&ends).all(|((a, at), (wa, wat))| rel(*a, *wa) < 1e-9 && near(*at, *wat)), "{case}");
    }
}

/// A pattern of a Combine whose tool is a further placement of a component (`Bit (Drill:2)`,
/// #20040) copies that placement's tool where it is shown. Drill's 10 x 10 x 5 bit is placed again
/// at x, y 20..30, where the Combine cuts 500 from the board's top; the copy 40 along x another 500.
#[test]
fn pattern_of_a_combine_with_a_tool_of_a_further_placement_copies_it_where_it_is_shown() {
    let board = |s: &Session| s.model.state().body("Board").map_or(f64::NAN, |b| b.measure().unwrap().volume);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Board"}));
    run(&mut s, "component.create", json!({"name": "Drill", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-50, -50, 5], "body_name": "Bit"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Drill", "translate": [70, 70, 0]}));
    run(&mut s, "solid.combine", json!({"target": "Board", "tools": ["Bit (Drill:2)"], "operation": "cut", "name": "Drilled"}));
    assert!(rel(board(&s), 100_000.0 - 500.0) < 1e-9, "the Combine: {}", board(&s));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Drilled"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40}));
    assert!(r["error"].is_null(), "{r}");
    assert!(rel(board(&s), 100_000.0 - 1000.0) < 1e-9, "{}", board(&s));
}

/// A Combine whose tools' feature is suppressed leaves its target as it is (#13474), and so do the
/// copies of a pattern of it, instead of failing with "Combine1 has no tool body to copy".
#[test]
fn pattern_of_a_combine_whose_tools_are_suppressed_changes_nothing() {
    for operation in ["cut", "intersect"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"corner": [10, 15, 5], "length": 10, "width": 10, "height": 10, "body_name": "Peg", "name": "PegBox"}));
        run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Peg"], "operation": operation, "name": "Combine1"}));
        run(&mut s, "timeline.suppress", json!({"feature": "PegBox", "suppressed": true}));
        let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Combine1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}));
        let pattern = r["feature"].as_u64().unwrap();
        assert_eq!(s.model.result(pattern).and_then(|r| r.error.clone()), None, "{operation}");
        assert!(rel(volume(&mut s), 40000.0) < 1e-6, "{operation}: {}", volume(&mut s));
    }
}

/// A root mirror of a root Combine whose tool and target are both in part B follows B moved
/// later, though the Combine, whose tool stays where it was on its target, is not built again:
/// the mirror across x = 5 is made in B's frame, which moved. With B 4 further along x, Peg's
/// pocket is at x 5..11 and its image at x -1..5, one 12 x 5 pocket; kept from before the move,
/// the image went with B to x 7..13.
#[test]
fn a_mirrored_combine_follows_the_part_of_its_tool_and_target_moved_later() {
    let mut s = placed_parts(180.0, 20.0);
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "MirrorPlane"}));
    run(&mut s, "solid.box", json!({"corner": [1, 5, 25], "length": 6, "width": 5, "height": 10, "operation": "new", "body_name": "Peg"}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Peg"], "component": "B"}));
    run(&mut s, "solid.combine", json!({"target": "BoxB", "tools": ["Peg"], "operation": "cut", "keep_tools": true, "name": "PegCut"}));
    let (one, _, _) = pockets(&mut s, "BoxB");
    assert!(rel(one, 16000.0 - 150.0) < 1e-9, "the Combine alone leaves {one}");
    let r = run(&mut s, "solid.mirror", json!({"features": ["PegCut"], "plane": "MirrorPlane"}));
    assert!(r["error"].is_null() && r["warning"].is_null(), "{r}");
    let (v, _, got) = pockets(&mut s, "BoxB");
    assert!(rel(v, 15800.0) < 1e-9 && got.len() == 1 && near(got[0].1, [5.0, 7.5, 25.0]), "before the move: {v} {got:?}");
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [4, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));
    let (v, _, got) = pockets(&mut s, "BoxB");
    let case = format!("{v} {got:?}");
    assert!(rel(v, 15700.0) < 1e-9, "{case}");
    assert!(got.len() == 1 && rel(got[0].0, 60.0) < 1e-9 && near(got[0].1, [5.0, 7.5, 25.0]), "{case}");
}

/// A pattern of a Combine saved before #2247, whose tools are `Posts` and the piece a cut used to
/// split off it, `Posts (1)` (in `Posts` now), copies `Posts` and skips the piece, as the Combine
/// does, instead of failing on an unknown body. Two 10 x 10 posts cut 10 deep through an 80 x 20 x
/// 10 slab; their copies 5 along x widen each hole to 15.
#[test]
fn pattern_of_a_combine_with_a_piece_a_cut_used_to_split_off_copies_its_body() {
    let mut s = Session::default();
    let post = |name: &str, x: f64| json!({"length": 10, "width": 10, "height": 30, "center": [x, 0, 25], "operation": "new", "body_name": name});
    run(&mut s, "solid.box", post("Posts", -20.0));
    run(&mut s, "solid.box", post("Post2", 20.0));
    run(&mut s, "solid.combine", json!({"target": "Posts", "tools": ["Post2"], "operation": "join"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 20, "height": 10, "center": [0, 0, 25], "operation": "new", "body_name": "Slab"}));
    run(
        &mut s,
        "solid.combine",
        json!({"target": "Slab", "tools": ["Posts", "Posts (1)"], "operation": "cut", "keep_tools": true, "name": "SlabCut"}),
    );
    let slab = |s: &Session| s.model.state().body("Slab").map_or(f64::NAN, |b| b.measure().unwrap().volume);
    assert!(rel(slab(&s), 16000.0 - 2000.0) < 1e-9, "the Combine alone: {}", slab(&s));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["SlabCut"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 5}));
    assert!(r["error"].is_null(), "{r}");
    assert!(rel(slab(&s), 16000.0 - 3000.0) < 1e-9, "{}", slab(&s));
}

/// Each body's name, the least x of its bounds, and its volume (whole mm and mm³), in the order of
/// their places.
fn bodies_by_place(s: &Session) -> Vec<(i64, String, i64)> {
    let round = |v: f64| v.round() as i64;
    let mut found: Vec<_> = s
        .model
        .state()
        .bodies
        .iter()
        .map(|b| (round(b.body.exact_bounds().unwrap().min.x), b.name.clone(), round(b.measure().unwrap().volume)))
        .collect();
    found.sort();
    found
}

/// A 40 × 40 × 5 plate (`PlateBox`) and a 6 × 7 post through it with a 2 × 2 hole (`PegCut`).
fn plate_and_hollow_post(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
    run(
        s,
        "solid.box",
        json!({"corner": [22, 21, -5], "length": 6, "width": 7, "height": 20, "operation": "new_body", "body_name": "Peg", "name": "PegF"}),
    );
    run(
        s,
        "solid.box",
        json!({"corner": [24, 24, -6], "length": 2, "width": 2, "height": 40, "operation": "cut", "targets": ["Peg"], "name": "PegCut"}),
    );
}

/// [`plate_and_hollow_post`] with the post cut out of the plate by a Combine (`C1`): the material
/// in the post's hole stays as a loose block.
fn plate_with_a_loose_block(s: &mut Session) {
    plate_and_hollow_post(s);
    cut_the_post(s);
}

fn cut_the_post(s: &mut Session) {
    run(s, "solid.combine", json!({"target": "Plate", "tools": ["Peg"], "operation": "cut", "keep_tools": false, "name": "C1"}));
}

fn row_of_plates(s: &mut Session, count: &str) {
    run(
        s,
        "solid.pattern.rectangular",
        json!({"features": ["PlateBox", "C1"], "dir1": [1, 0, 0], "count1": count, "spacing1": 100, "join": false, "name": "Row"}),
    );
}

/// The bodies of [`row_of_plates`] with `count` plates: each plate is 40 · 40 · 5 = 8000 less the
/// post's 6 · 7 · 5 = 210, so 7790 mm³, and its loose block, 24 from the plate's side, 2 · 2 · 5 =
/// 20 mm³.
fn plates_in_a_row(count: i64) -> Vec<(i64, String, i64)> {
    (0..count)
        .flat_map(|k| {
            let plate = if k == 0 { "Plate".to_string() } else { format!("Plate ({})", k + 1) };
            let block = format!("{plate} (1)");
            [(100 * k, plate, 7790), (100 * k + 24, block, 20)]
        })
        .collect()
}

fn no_errors(s: &Session, when: &str) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (r.name.clone(), e.clone()))).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
}

fn reopened(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// #38529: with two copies or more, a rebuild handed the second copy of the plate the name of the
/// first copy's loose block. Every piece keeps the name it had when the pattern was made, through
/// Compute All, a save, and a step that changes the third plate: a 5 × 5 hole through its 5 mm
/// leaves 7790 - 125 = 7665 mm³.
#[test]
fn copies_of_a_combine_that_leaves_two_pieces_keep_their_names_through_a_rebuild() {
    for count in [2, 3, 4] {
        let mut s = Session::default();
        plate_with_a_loose_block(&mut s);
        row_of_plates(&mut s, &count.to_string());
        let mut want = plates_in_a_row(count);
        assert_eq!(bodies_by_place(&s), want, "{count} plates, made");
        for pass in ["computed", "computed again"] {
            run(&mut s, "timeline.compute_all", json!({}));
            assert_eq!(bodies_by_place(&s), want, "{count} plates, {pass}");
        }
        assert_eq!(bodies_by_place(&reopened(&s)), want, "{count} plates, reopened");
        if count < 3 {
            continue;
        }
        run(
            &mut s,
            "solid.box",
            json!({"corner": [205, 5, -1], "length": 5, "width": 5, "height": 10, "operation": "cut", "targets": ["Plate (3)"], "name": "Hole3"}),
        );
        want[4].2 = 7665;
        assert_eq!(bodies_by_place(&s), want, "{count} plates, the third with a hole");
        run(&mut s, "timeline.compute_all", json!({}));
        no_errors(&s, "the hole, computed");
        assert_eq!(bodies_by_place(&s), want, "{count} plates, the third with a hole, computed");
        let again = reopened(&s);
        no_errors(&again, "the hole, reopened");
        assert_eq!(bodies_by_place(&again), want, "{count} plates, the third with a hole, reopened");
    }
}

/// The names of [`row_of_plates`] while the pattern changes: a higher count leaves the plates there
/// were alone and numbers the new one on, a renamed loose block keeps its new name, and names
/// stored while the Combine still left one piece stay on the plates once it leaves two.
#[test]
fn copies_of_a_combine_keep_their_names_when_the_count_or_the_pieces_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
    plate_with_a_loose_block(&mut s);
    row_of_plates(&mut s, "n");
    assert_eq!(bodies_by_place(&s), plates_in_a_row(2), "made");
    for count in [3, 4] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": count.to_string()}));
        assert_eq!(bodies_by_place(&s), plates_in_a_row(count), "raised to {count}");
    }
    run(&mut s, "body.rename", json!({"body": "Plate (2) (1)", "name": "Chip"}));
    let mut want = plates_in_a_row(4);
    want[3].1 = "Chip".to_string();
    assert_eq!(bodies_by_place(&s), want, "renamed");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), want, "renamed, computed");

    // With the post solid the Combine leaves the plate alone, and the pattern stores two names.
    let mut s = Session::default();
    plate_with_a_loose_block(&mut s);
    run(&mut s, "timeline.suppress", json!({"feature": "PegCut", "suppressed": true}));
    row_of_plates(&mut s, "3");
    let whole: Vec<_> = plates_in_a_row(3).into_iter().step_by(2).collect();
    assert_eq!(bodies_by_place(&s), whole, "one piece each");
    run(&mut s, "timeline.suppress", json!({"feature": "PegCut", "suppressed": false}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "two pieces each");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "two pieces each, computed");
}

/// A mirror makes one copy of each source, but its sources can be several: the copy of a second
/// body took the name of the first copy's loose block. Mirrored across x = -10, the plate at
/// 0..40 lands at -60..-20, its block at 24..26 at -46..-44, and the slab at 60..70 (10 · 10 · 5 =
/// 500 mm³) at -90..-80.
#[test]
fn mirrored_copies_of_a_split_plate_and_a_second_body_keep_their_names() {
    let mut s = Session::default();
    plate_and_hollow_post(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [60, 0, 0], "length": 10, "width": 10, "height": 5, "operation": "new_body", "body_name": "Slab", "name": "SlabBox"}),
    );
    cut_the_post(&mut s);
    run(
        &mut s,
        "solid.mirror",
        json!({"features": ["PlateBox", "SlabBox", "C1"], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}, "name": "Twin"}),
    );
    let made = bodies_by_place(&s);
    let places: Vec<_> = made.iter().map(|(x, _, volume)| (*x, *volume)).collect();
    assert_eq!(places, [(-90, 500), (-60, 7790), (-46, 20), (0, 7790), (24, 20), (60, 500)], "{made:?}");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), made, "computed");
    assert_eq!(bodies_by_place(&reopened(&s)), made, "reopened");
}

/// `pattern-of-a-splitting-combine-0.69.0.sc`, saved by the 0.69.0 release CLI, holds
/// [`plate_with_a_loose_block`] and [`row_of_plates`] with three plates (#38529). It opened with
/// a seventh body, a second loose block at x = 124, and said that `Plate (2) (1)` came out
/// differently and `Plate (3)` is no longer built. It opens as saved, with nothing said.
#[test]
fn a_pattern_of_a_splitting_combine_saved_by_0_69_0_opens_with_its_six_bodies() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-of-a-splitting-combine-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    no_errors(&s, "rebuilt on open");
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "rebuilt on open");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "computed");
}

/// #18048: a pattern of a Draft drafts the copied face where the draft finds it now. The pad's
/// side at x = 30 is drafted 5 deg about its bottom edge and the pad and draft are patterned
/// 50 apart; making the pad 30 long moves that side to x = 40, so the copy's side is at x = 90,
/// not at x = 80 where it was picked. Each pad is 30 x 20 x 20 less the wedge 4000 tan 5 deg.
#[test]
fn pattern_of_a_draft_follows_its_face_after_an_edit() {
    let wedge = 4000.0 * 5.0_f64.to_radians().det_tan();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [10, 10, 10], "length": 20, "width": 20, "height": 20, "operation": "join", "name": "Pad1"}));
    run(
        &mut s,
        "solid.draft",
        json!({"faces": [[30, 20, 20]], "angle": "5 deg", "neutral": {"origin": [0, 0, 10], "normal": [0, 0, 1]}, "name": "Draft1"}),
    );
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Pad1", "Draft1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}));
    assert!(r["error"].is_null(), "{r}");
    assert!(rel(volume(&mut s), 40000.0 + 2.0 * (8000.0 - wedge)) < 1e-6, "20 long: {}", volume(&mut s));
    let r = run(&mut s, "timeline.edit", json!({"feature": "Pad1", "set": {"length": "30 mm"}}));
    assert!(r["error"].is_null(), "{r}");
    let want = 40000.0 + 2.0 * (12000.0 - wedge);
    assert!(rel(volume(&mut s), want) < 1e-6, "30 long: {} vs {want}", volume(&mut s));
}

/// A 40 x 40 x 10 box `Block` whose four sides are split at z = 5 (`SplitSides`), and a Delete
/// Face of the +X side's upper piece (`DeleteFace1`), healed or left open.
fn block_with_split_sides(heal: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    let sides = json!([[20, 0, 5], [-20, 0, 5], [0, 20, 5], [0, -20, 5]]);
    run(
        &mut s,
        "solid.split_face",
        json!({"body": "Block", "faces": sides, "plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}, "name": "SplitSides"}),
    );
    run(&mut s, "face.delete", json!({"body": "Block", "faces": [[20, 0, 7.5]], "heal": heal, "name": "DeleteFace1"}));
    s
}

/// The surface area of body `name` and its number of faces.
fn area_and_faces(s: &Session, name: &str) -> (f64, usize) {
    let st = s.model.state();
    let b = st.body(name).unwrap();
    (b.measure().map_or(f64::NAN, |m| m.area), b.body.face_count())
}

/// Runs `copy` on `s`, accepted with no error or warning, and checks that `Block` has `area` and
/// `faces`, through undo and redo and in the design reopened.
fn copies_leave(s: &mut Session, copy: &str, params: &Value, area: f64, faces: usize) {
    let before = area_and_faces(s, "Block");
    let r = run(s, copy, params.clone());
    assert!(r["error"].is_null() && r["warning"].is_null(), "{copy} {params}: {r}");
    let check = |s: &Session, when: &str| {
        let (a, n) = area_and_faces(s, "Block");
        assert!(rel(a, area) < 1e-9 && n == faces, "{copy} {params}: {when}: area {a} vs {area}, {n} faces vs {faces}");
    };
    check(s, "made");
    run(s, "edit.undo", json!({}));
    assert_eq!(area_and_faces(s, "Block"), before, "{copy} {params}: undone");
    run(s, "edit.redo", json!({}));
    check(s, "redone");
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), "reopened");
}

/// A Delete Face's copies on one body each delete their own piece of a split face, also after
/// the first copy: a circular pattern about Z of the Delete Face of the +X side's upper piece,
/// 2, 3 or 4 copies 90 degrees apart, deletes the upper piece of each side it reaches, 200 mm^2
/// and one face each, and leaves the lower pieces. Before, every copy after the first deleted the
/// whole side, both pieces: 3 copies left 4000 mm^2 in 6 faces, not 4200 in 7.
#[test]
fn copies_of_a_delete_face_on_one_body_keep_the_pieces_of_split_faces_apart() {
    for (count, area, faces) in [(2, 4400.0, 8), (3, 4200.0, 7), (4, 4000.0, 6)] {
        let mut s = block_with_split_sides(false);
        assert_eq!(area_and_faces(&s, "Block"), (4600.0, 9));
        let angle = 90 * (count - 1);
        let params = json!({"features": ["DeleteFace1"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": count, "angle": angle});
        copies_leave(&mut s, "solid.pattern.circular", &params, area, faces);
    }
}

/// Two copies on one body by a mirror: a second Delete Face takes the -X side's upper piece, and
/// a mirror of both across the plane x = y deletes the +Y and -Y sides' upper pieces. Each copy
/// takes its own piece: 4800 - 4 x 200 mm^2 in 10 - 4 faces.
#[test]
fn a_mirror_of_two_delete_faces_on_one_body_keeps_the_pieces_of_split_faces_apart() {
    let mut s = block_with_split_sides(false);
    run(&mut s, "face.delete", json!({"body": "Block", "faces": [[-20, 0, 7.5]], "heal": false, "name": "DeleteFace2"}));
    let params = json!({"features": ["DeleteFace1", "DeleteFace2"], "plane": {"origin": [0, 0, 0], "normal": [1, -1, 0]}});
    copies_leave(&mut s, "solid.mirror", &params, 4000.0, 6);
}

/// #31010: a pattern or mirror of a Delete Face deletes the copied faces and heals the gap, as
/// the Delete Face does, instead of failing with "DeleteFace1 cannot be patterned or mirrored
/// yet". Holes of radius 3 go through a 100 x 40 x 10 plate at x = 20 and x = 80; deleting the
/// first one's wall fills it (90π). The copy across x = 50, or 60 along x, fills the second.
#[test]
fn pattern_and_mirror_of_a_delete_face_delete_and_heal_the_copied_faces() {
    let hole = PI * 9.0 * 10.0;
    for (copy, params) in [
        ("solid.mirror", json!({"features": ["DeleteFace1"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.pattern.rectangular", json!({"features": ["DeleteFace1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
        for x in [20, 80] {
            run(&mut s, "solid.cylinder", json!({"base": [x, 20, -1], "radius": 3, "height": 12, "operation": "cut"}));
        }
        run(&mut s, "face.delete", json!({"faces": [[23, 20, 5]], "name": "DeleteFace1"}));
        assert!(rel(volume(&mut s), 40000.0 - hole) < 1e-6, "{copy}: the source fills one hole: {}", volume(&mut s));
        let r = run(&mut s, copy, params);
        assert!(r["error"].is_null(), "{copy}: {r}");
        assert!(rel(volume(&mut s), 40000.0) < 1e-6, "{copy}: {} vs 40000", volume(&mut s));
    }
}

/// #31010: the copies of a Delete Face delete the faces where it found them when it ran. Widening
/// both holes from radius 3 to 4 moves the first one's wall off its pick at x = 23; the copy 60
/// along x deletes the second one's wall where it is now, not at x = 83, inside the bore.
#[test]
fn pattern_of_a_delete_face_follows_its_faces_after_an_edit() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, -1], "radius": 3, "height": 12, "operation": "cut", "name": "Hole1"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}));
    run(&mut s, "face.delete", json!({"faces": [[23, 20, 5]], "name": "DeleteFace1"}));
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["DeleteFace1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}));
    assert!(r["error"].is_null(), "{r}");
    assert!(rel(volume(&mut s), 40000.0) < 1e-6, "radius 3: {}", volume(&mut s));
    let r = run(&mut s, "timeline.edit", json!({"feature": "Hole1", "set": {"radius": "4 mm"}}));
    assert!(r["error"].is_null(), "{r}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert!(rel(volume(&mut s), 40000.0) < 1e-6, "radius 4: {}", volume(&mut s));
}

/// A 40 x 40 x 10 box centred on the Z axis, `Block` (made by `BlockBox`), whose +X face is
/// deleted without healing (`DeleteFace1`) and replaced by a cap standing 2 out of it: the 40 x 10
/// opening extruded 2 along x with a 45 deg taper inwards, to a 36 x 6 end, its own base deleted
/// without healing, stitched into the box (`Stitch1`). No face of the cap lies in the plane of a
/// face of the box. Block is a closed solid of 16000 + [`CAP`].
fn block_with_a_cap_stitched_on() -> Session {
    block_with_a_cap(2.0, None)
}

/// [`block_with_a_cap_stitched_on`] with a cap `depth` out of the box, and the Stitch's result
/// named `result` when given.
fn block_with_a_cap(depth: f64, result: Option<&str>) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    run(&mut s, "face.delete", json!({"faces": [[20, 0, 5]], "heal": false, "name": "DeleteFace1"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 20, "name": "Opening"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Opening", "distance": depth, "taper": -45, "operation": "new", "body_name": "Cap"}));
    run(&mut s, "face.delete", json!({"faces": [[20, 0, 5]], "body": "Cap", "heal": false}));
    let mut stitch = json!({"bodies": ["Block", "Cap"], "name": "Stitch1"});
    if let Some(name) = result {
        stitch["body_name"] = json!(name);
    }
    run(&mut s, "surface.stitch", stitch);
    s
}

/// The volume of a cap `d` deep, by the prismatoid rule: its ends are 40 x 10 and
/// (40 - 2d) x (10 - 2d), its middle (40 - d) x (10 - d).
fn cap(d: f64) -> f64 {
    d / 6.0 * (400.0 + (40.0 - 2.0 * d) * (10.0 - 2.0 * d) + 4.0 * (40.0 - d) * (10.0 - d))
}

/// The volume of the cap [`block_with_a_cap_stitched_on`] stitches on: 2 / 6 * (400 + 216 +
/// 4 * 38 * 8) = 1832 / 3.
const CAP: f64 = 1832.0 / 3.0;

/// The volume of `Block`, and whether it is a closed solid, the only body.
fn closed_block(s: &mut Session) -> (f64, bool) {
    let m = run(s, "inspect.measure", json!({}));
    let v = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    let closed = m["body_count"] == 1 && s.world_state().unwrap().body("Block").is_some_and(|b| !b.body.is_surface());
    (v, closed)
}

/// #31010: a mirror or circular pattern of a Delete Face and the Stitch that closes the gap again
/// deletes the copied face and sews a copy of the stitched surfaces, as the Stitch found them,
/// into the body: a cap on the +X face of a box, mirrored across YZ or turned about Z twice, stands
/// on the -X face too; turned four times, on every side. Each cap adds 1832 / 3, and the box stays
/// one closed solid. Before, these failed with "DeleteFace1 cannot be patterned or
/// mirrored yet". Undo and redo, and a reopened design, give the same.
#[test]
fn mirror_and_circular_pattern_of_a_delete_face_and_a_stitch_sew_the_copied_surfaces_in() {
    let features = json!(["DeleteFace1", "Stitch1"]);
    let about_z = |count: u32| json!({"features": features, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": count});
    for (copy, params, caps) in [
        ("solid.mirror", json!({"features": features, "plane": "YZ"}), 2.0),
        ("solid.pattern.circular", about_z(2), 2.0),
        ("solid.pattern.circular", about_z(4), 4.0),
    ] {
        let mut s = block_with_a_cap_stitched_on();
        let (v, closed) = closed_block(&mut s);
        assert!(closed && rel(v, 16000.0 + CAP) < 1e-6, "{copy}: the source makes {v} (closed: {closed})");
        let r = run(&mut s, copy, params.clone());
        assert!(r["error"].is_null() && r["warning"].is_null(), "{copy} {params}: {r}");
        let want = 16000.0 + caps * CAP;
        let (v, closed) = closed_block(&mut s);
        assert!(closed && rel(v, want) < 1e-6, "{copy} {params}: {v} vs {want} (closed: {closed})");
        run(&mut s, "edit.undo", json!({}));
        assert!(rel(volume(&mut s), 16000.0 + CAP) < 1e-6, "{copy} {params}: undone: {}", volume(&mut s));
        run(&mut s, "edit.redo", json!({}));
        let (v, closed) = closed_block(&mut s);
        assert!(closed && rel(v, want) < 1e-6, "{copy} {params}: redone: {v} (closed: {closed})");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let (v, closed) = closed_block(&mut reopened);
        assert!(closed && rel(v, want) < 1e-6, "{copy} {params}: reopened: {v} (closed: {closed})");
    }
}

/// #31010: a pattern of the box, its Delete Face and the Stitch builds the box again 60 along x and
/// sews the copied cap into that copy, the body the copied Delete Face opened, not into Block.
#[test]
fn pattern_of_a_box_with_a_stitched_cap_sews_the_copy_into_the_copied_box() {
    let mut s = block_with_a_cap_stitched_on();
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["BlockBox", "DeleteFace1", "Stitch1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 60}),
    );
    assert!(r["error"].is_null() && r["warning"].is_null(), "{r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 2, "{m}");
    assert!(s.world_state().unwrap().bodies.iter().all(|b| !b.body.is_surface()), "both are closed solids");
    let want = 2.0 * (16000.0 + CAP);
    let v = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    assert!(rel(v, want) < 1e-6, "{v} vs {want}");
}

/// The volume of body `name`, and whether it is a closed solid.
fn closed_body(s: &Session, name: &str) -> (f64, bool) {
    let st = s.model.state();
    let Some(b) = st.body(name) else { return (f64::NAN, false) };
    (b.measure().map_or(f64::NAN, |m| m.volume), !b.body.is_surface())
}

/// #31010: the copies of a Stitch that named its result (`Joined`) are sewn into that result, not
/// into a body made later under the name of a body it sewed in. A 5 x 5 x 5 box named `Block`,
/// made after `Block` was sewn into `Joined`, is left as it is (125), and Joined with a cap 4 deep
/// on either side is one closed solid of 16000 + 2 * 2656 / 3, by a mirror across YZ or a circular
/// pattern of 2 about Z. Before, the copies were sewn into the small Block, which they left open.
/// The result is found the same way once it is renamed, whether the Stitch named it or not.
#[test]
fn copies_of_a_stitch_sew_into_its_result_not_a_later_body_of_a_sewn_name() {
    let features = json!(["DeleteFace1", "Stitch1"]);
    let mirror = json!({"features": features, "plane": "YZ"});
    let circular = json!({"features": features, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 2});
    let want = 16000.0 + 2.0 * cap(4.0);
    assert!(rel(want, 17770.0 + 2.0 / 3.0) < 1e-12);
    // (the Stitch's result name, a rename of the result after it, the copy)
    let cases = [
        (Some("Joined"), None, ("solid.mirror", mirror.clone())),
        (Some("Joined"), None, ("solid.pattern.circular", circular.clone())),
        (Some("Joined"), Some("Shell"), ("solid.mirror", mirror.clone())),
        (None, Some("Shell"), ("solid.mirror", mirror.clone())),
        (None, Some("Shell"), ("solid.pattern.circular", circular)),
    ];
    for (named, renamed, (copy, params)) in cases {
        let case = format!("{named:?} renamed {renamed:?}, {copy}");
        let mut s = block_with_a_cap(4.0, named);
        let mut result = named.unwrap_or("Block").to_string();
        if let Some(new) = renamed {
            run(&mut s, "body.rename", json!({"body": result, "name": new}));
            result = new.to_string();
        }
        let later = named.is_some();
        if later {
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Block"}));
        }
        let (v, closed) = closed_body(&s, &result);
        assert!(closed && rel(v, 16000.0 + cap(4.0)) < 1e-6, "{case}: the source makes {v} (closed: {closed})");
        let r = run(&mut s, copy, params);
        assert!(r["error"].is_null() && r["warning"].is_null(), "{case}: {r}");
        let (v, closed) = closed_body(&s, &result);
        assert!(closed && rel(v, want) < 1e-6, "{case}: {result} is {v} vs {want} (closed: {closed})");
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], if later { 2 } else { 1 }, "{case}: {m}");
        if later {
            let (v, closed) = closed_body(&s, "Block");
            assert!(closed && rel(v, 125.0) < 1e-9, "{case}: the later Block is {v} (closed: {closed})");
        }
    }
}

/// #31010: the pattern window marks each copy of a Stitch at the middle of the Stitch's result,
/// found as the copies find it: a Stitch that named its result `Joined` is marked there, not at a
/// box made later under the name of the body it sewed in (`Block`, at x = 100..105). Joined, with
/// its cap 4 deep, spans x = -20..24: its middle is at x = 2, so the copies 60 and 120 along x are
/// marked at x = 62 and 122; the Delete Face's at its face, x = 80 and 140.
#[test]
fn pattern_markers_of_a_stitch_that_named_its_result_mark_that_result() {
    let mut s = block_with_a_cap(4.0, Some("Joined"));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Block"}));
    let params = json!({"features": ["DeleteFace1", "Stitch1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 60});
    let markers = s.pattern_markers("solid.pattern.rectangular", &params).unwrap();
    let mut at: Vec<[i64; 3]> = markers.iter().map(|m| m.positions[0]).map(|p| [p.x, p.y, p.z].map(|c| (c * 1000.0).round() as i64)).collect();
    at.sort_unstable();
    assert_eq!(at, [[62000, 0, 5000], [80000, 0, 5000], [122000, 0, 5000], [140000, 0, 5000]], "{markers:?}");
}

/// The issue's flat corner on a 40 x 40 x 10 block (#31010): a Surface Loft `Fence` splits the
/// block's faces near the +X top edge and is removed, the faces of the corner are deleted, and a
/// Boundary Surface `Patch` across the gap is stitched into the block, which closes at 15820.
fn block_with_a_flat_corner() -> Session {
    let mut s = Session::default();
    let script = [
        ("solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block"})),
        ("sketch.create3d", json!({"name": "FenceLines"})),
        ("sketch.line3d", json!({"points": [[21, -21, 6], [21, 21, 6]]})),
        ("sketch.line3d", json!({"points": [[16, -21, 11], [16, 21, 11]]})),
        ("sketch.finish", json!({})),
        (
            "surface.loft",
            json!({"sections": [{"sketch": "FenceLines", "curves": ["w1"]}, {"sketch": "FenceLines", "curves": ["w2"]}], "body_name": "Fence"}),
        ),
        (
            "solid.split_face",
            json!({"body": "Block", "faces": [[20, 0, 5], [0, 0, 10], [0, 20, 5], [0, -20, 5]], "tool": {"body": "Fence", "point": [18.5, 0, 8.5]}}),
        ),
        ("solid.remove", json!({"bodies": ["Fence"]})),
        ("face.delete", json!({"body": "Block", "faces": [[20, 0, 8.5], [18.5, 0, 10], [19.5, 20, 9.5], [19.5, -20, 9.5]], "heal": false})),
        ("sketch.create3d", json!({"name": "PatchEdges"})),
        ("sketch.line3d", json!({"points": [[20, -20, 7], [20, 20, 7]]})),
        ("sketch.line3d", json!({"points": [[17, -20, 10], [17, 20, 10]]})),
        ("sketch.finish", json!({})),
        ("surface.boundary", json!({"sketch": "PatchEdges", "u": ["w1", "w2"], "body_name": "Patch"})),
        ("surface.stitch", json!({"bodies": ["Block", "Patch"]})),
    ];
    for (command, params) in script {
        run(&mut s, command, params);
    }
    let (v, closed) = closed_block(&mut s);
    assert!(closed && rel(v, 15820.0) < 1e-6, "the flat corner: {v} (closed: {closed})");
    s
}

/// The sheets a design holds, as (area, bounding box) in mm, sorted by the box's low corner.
fn sheets(s: &Session) -> Vec<(f64, [f64; 6])> {
    let st = s.model.state();
    let mut sheets: Vec<(f64, [f64; 6])> = st
        .bodies
        .iter()
        .filter(|b| b.body.is_surface())
        .filter_map(|b| b.measure().ok())
        .map(|m| (m.area, [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z, m.bbox.max.x, m.bbox.max.y, m.bbox.max.z]))
        .collect();
    sheets.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    sheets
}

/// Whether `got` holds a sheet of area `area` in each box of `want`, and nothing else.
fn sheets_match(got: &[(f64, [f64; 6])], area: f64, want: &[[f64; 6]]) -> bool {
    let mut want = want.to_vec();
    want.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    got.len() == want.len() && got.iter().zip(&want).all(|((a, bb), w)| rel(*a, area) < 1e-6 && bb.iter().zip(w).all(|(p, q)| (p - q).abs() < 1e-6))
}

/// The sheet of #31010's Surface Loft and Boundary Surface: a 40 x 40 x 10 box `Block` and, beside
/// it, a strip `Sheet` (feature `F`) from the line (25, -5, 2)-(25, 5, 2) to the line
/// (30, -5, 8)-(30, 5, 8), 10 wide and sqrt(61) across, by a surface loft or a boundary surface.
fn block_and_a_sheet(boundary: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    run(&mut s, "sketch.create3d", json!({"name": "L3"}));
    run(&mut s, "sketch.line3d", json!({"points": [[25, -5, 2], [25, 5, 2]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[30, -5, 8], [30, 5, 8]]}));
    run(&mut s, "sketch.finish", json!({}));
    if boundary {
        run(&mut s, "surface.boundary", json!({"sketch": "L3", "u": ["w1", "w2"], "name": "F", "body_name": "Sheet"}));
    } else {
        let sections = json!([{"sketch": "L3", "curves": ["w1"]}, {"sketch": "L3", "curves": ["w2"]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "name": "F", "body_name": "Sheet"}));
    }
    s
}

/// The area of the strip of [`block_and_a_sheet`].
fn strip() -> f64 {
    10.0 * 61f64.sqrt()
}

/// #31010: a mirror, a circular pattern and a rectangular pattern of a Surface Loft or a Boundary
/// Surface make the sheet it builds again at each copy, a new open surface body moved (or mirrored)
/// there, and leave the box beside it as it is. Before, they failed with "F cannot be patterned
/// or mirrored yet". Undo and redo, and a reopened design, give the same.
#[test]
fn mirror_and_pattern_of_a_surface_loft_or_a_boundary_surface_copy_its_sheet() {
    let source = [25.0, -5.0, 2.0, 30.0, 5.0, 8.0];
    for boundary in [false, true] {
        for (copy, params, want) in [
            ("solid.mirror", json!({"features": ["F"], "plane": "YZ"}), vec![source, [-30.0, -5.0, 2.0, -25.0, 5.0, 8.0]]),
            (
                "solid.pattern.circular",
                json!({"features": ["F"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4}),
                vec![source, [-5.0, 25.0, 2.0, 5.0, 30.0, 8.0], [-30.0, -5.0, 2.0, -25.0, 5.0, 8.0], [-5.0, -30.0, 2.0, 5.0, -25.0, 8.0]],
            ),
            (
                "solid.pattern.rectangular",
                json!({"features": ["F"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20}),
                vec![source, [25.0, 15.0, 2.0, 30.0, 25.0, 8.0], [25.0, 35.0, 2.0, 30.0, 45.0, 8.0]],
            ),
        ] {
            let what = format!("{copy} {params} (boundary: {boundary})");
            let mut s = block_and_a_sheet(boundary);
            assert!(sheets_match(&sheets(&s), strip(), &[source]), "{what}: the source: {:?}", sheets(&s));
            let r = run(&mut s, copy, params.clone());
            assert!(r["error"].is_null() && r["warning"].is_null(), "{what}: {r}");
            let check = |s: &Session, when: &str| {
                assert!(sheets_match(&sheets(s), strip(), &want), "{what}: {when}: {:?}", sheets(s));
                let (v, closed) = closed_body(s, "Block");
                assert!(closed && rel(v, 16000.0) < 1e-9, "{what}: {when}: Block {v} (closed: {closed})");
            };
            check(&s, "made");
            run(&mut s, "edit.undo", json!({}));
            assert!(sheets_match(&sheets(&s), strip(), &[source]), "{what}: undone: {:?}", sheets(&s));
            run(&mut s, "edit.redo", json!({}));
            check(&s, "redone");
            let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            check(&reopened, "reopened");
        }
    }
}

/// #31010: the copies of a Surface Loft or a Boundary Surface are its pattern's copies of its sheet,
/// instance by instance: a mirror of the sheet and of a Stitch that sews a flat strip onto it sews a
/// mirrored strip onto the mirrored sheet, not onto the sheet. Each is one open sheet of both.
#[test]
fn a_stitch_onto_a_copied_sheet_sews_into_that_copy() {
    for boundary in [false, true] {
        let mut s = block_and_a_sheet(boundary);
        run(&mut s, "sketch.create3d", json!({"name": "L4"}));
        run(&mut s, "sketch.line3d", json!({"points": [[30, -5, 8], [30, 5, 8]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[35, -5, 8], [35, 5, 8]]}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"sketch": "L4", "curves": ["w1"]}, {"sketch": "L4", "curves": ["w2"]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Flat"}));
        run(&mut s, "surface.stitch", json!({"bodies": ["Sheet", "Flat"], "allow_open": true, "name": "Stitch1"}));
        let both = strip() + 50.0;
        assert!(sheets_match(&sheets(&s), both, &[[25.0, -5.0, 2.0, 35.0, 5.0, 8.0]]), "the source: {:?}", sheets(&s));
        let r = run(&mut s, "solid.mirror", json!({"features": ["F", "Stitch1"], "plane": "YZ"}));
        assert!(r["error"].is_null() && r["warning"].is_null(), "boundary: {boundary}: {r}");
        let want = [[25.0, -5.0, 2.0, 35.0, 5.0, 8.0], [-35.0, -5.0, 2.0, -25.0, 5.0, 8.0]];
        assert!(sheets_match(&sheets(&s), both, &want), "boundary: {boundary}: {:?}", sheets(&s));
    }
}

/// #31010: a mirror of the issue's Surface Loft or Boundary Surface alone makes its sheet on the
/// other side, although the sheet itself is gone by then: the Surface Loft's `Fence` was removed,
/// and the Boundary Surface's `Patch` sewn into the block, which stays closed at 15820.
#[test]
fn mirror_of_a_surface_whose_sheet_is_gone_still_makes_the_copy() {
    let fence = (42.0 * 5.0f64.det_hypot(5.0), [-21.0, -21.0, 6.0, -16.0, 21.0, 11.0]);
    let patch = (40.0 * 3.0f64.det_hypot(3.0), [-20.0, -20.0, 7.0, -17.0, 20.0, 10.0]);
    for (name, (area, at)) in [("SurfaceLoft1", fence), ("Boundary1", patch)] {
        let mut s = block_with_a_flat_corner();
        assert!(sheets(&s).is_empty(), "{name}: no sheet is left: {:?}", sheets(&s));
        let r = run(&mut s, "solid.mirror", json!({"features": [name], "plane": "YZ"}));
        assert!(r["error"].is_null() && r["warning"].is_null(), "{name}: {r}");
        assert!(sheets_match(&sheets(&s), area, &[at]), "{name}: {:?}", sheets(&s));
        let (v, closed) = closed_body(&s, "Block");
        assert!(closed && rel(v, 15820.0) < 1e-6, "{name}: Block {v} (closed: {closed})");
    }
}

/// #31010: the markers of a pattern of a Surface Loft or a Boundary Surface stand at the middle of
/// each copy of its sheet, 20 and 40 along y.
#[test]
fn pattern_markers_of_a_surface_loft_or_a_boundary_surface_mark_each_sheet() {
    for boundary in [false, true] {
        let s = block_and_a_sheet(boundary);
        let params = json!({"features": ["F"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20});
        let markers = s.pattern_markers("solid.pattern.rectangular", &params).unwrap();
        let mut at: Vec<[i64; 3]> = markers.iter().map(|m| m.positions[0]).map(|p| [p.x, p.y, p.z].map(|c| (c * 1000.0).round() as i64)).collect();
        at.sort_unstable();
        assert_eq!(at, [[27500, 20000, 5000], [27500, 40000, 5000]], "boundary: {boundary}: {markers:?}");
    }
}

/// The three copies the Remove tests make: a mirror across YZ, a circular pattern of 4 about Z and
/// a rectangular pattern of 3, 20 apart along y, each of `features`.
fn three_copies(features: Value) -> [(&'static str, Value); 3] {
    [
        ("solid.mirror", json!({"features": features, "plane": "YZ"})),
        ("solid.pattern.circular", json!({"features": features, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4})),
        ("solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": 3, "spacing1": 20})),
    ]
}

/// Runs `copy` on `s` and checks that it is accepted with no error or warning and leaves the bodies
/// named `want`, through undo and redo and in the design reopened.
fn copy_leaves(s: &mut Session, copy: &str, params: &Value, want: &[&str]) {
    let before = body_names(s);
    let r = run(s, copy, params.clone());
    assert!(r["error"].is_null() && r["warning"].is_null(), "{copy} {params}: {r}");
    assert_eq!(body_names(s), want, "{copy} {params}");
    run(s, "edit.undo", json!({}));
    assert_eq!(body_names(s), before, "{copy} {params}: undone");
    run(s, "edit.redo", json!({}));
    assert_eq!(body_names(s), want, "{copy} {params}: redone");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(body_names(&reopened), want, "{copy} {params}: reopened");
}

/// #31010: a mirror or pattern of a Surface Loft or a Boundary Surface and of the Remove that
/// removed its sheet removes each copy of the sheet again: only `Block` is left, unchanged at
/// 16000, as before. Before, they failed with "Remove1 cannot be patterned or mirrored yet".
#[test]
fn mirror_and_pattern_of_a_sheet_and_its_remove_leave_no_copy() {
    for boundary in [false, true] {
        for (copy, params) in three_copies(json!(["F", "Remove1"])) {
            let mut s = block_and_a_sheet(boundary);
            run(&mut s, "solid.remove", json!({"bodies": ["Sheet"], "name": "Remove1"}));
            copy_leaves(&mut s, copy, &params, &["Block"]);
            let (v, closed) = closed_body(&s, "Block");
            assert!(closed && rel(v, 16000.0) < 1e-9, "{copy} (boundary: {boundary}): Block {v} (closed: {closed})");
        }
    }
}

/// #31010: the same for a solid: a mirror or pattern of a box and of the Remove that removed it
/// leaves no copy of the box.
#[test]
fn mirror_and_pattern_of_a_box_and_its_remove_leave_no_copy() {
    for (copy, params) in three_copies(json!(["SpareBox", "Remove1"])) {
        let mut s = block_and_a_sheet(false);
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [24, 10, 0], "body_name": "Spare", "name": "SpareBox"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Spare"], "name": "Remove1"}));
        copy_leaves(&mut s, copy, &params, &["Block", "Sheet"]);
        assert!(rel(volume(&mut s), 16000.0) < 1e-9, "{copy}: {}", volume(&mut s));
    }
}

/// #31010: a mirror or pattern of a Remove alone has nothing to remove: the body it removed is
/// gone, and the pattern copies nothing it could remove a copy of. It is accepted and changes
/// nothing, as the copies of a Combine whose tools are all left out change nothing.
#[test]
fn mirror_and_pattern_of_a_remove_alone_change_nothing() {
    for (copy, params) in three_copies(json!(["Remove1"])) {
        let mut s = block_and_a_sheet(false);
        run(&mut s, "solid.remove", json!({"bodies": ["Sheet"], "name": "Remove1"}));
        copy_leaves(&mut s, copy, &params, &["Block"]);
    }
}

/// #31010: the copies a Remove's copies leave keep the names they have without the removed body
/// and its Remove in the pattern, also where the pattern skips a copy: a second sheet `Other`,
/// made and removed after `Sheet`, takes no name from the copies of `Sheet`.
#[test]
fn copies_left_by_a_remove_keep_their_names() {
    let mut names = Vec::new();
    for features in [json!(["F"]), json!(["F", "G", "Remove1"])] {
        let mut s = block_and_a_sheet(false);
        run(&mut s, "sketch.create3d", json!({"name": "L4"}));
        run(&mut s, "sketch.line3d", json!({"points": [[30, -5, 8], [30, 5, 8]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[35, -5, 8], [35, 5, 8]]}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"sketch": "L4", "curves": ["w1"]}, {"sketch": "L4", "curves": ["w2"]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "name": "G", "body_name": "Other"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Other"], "name": "Remove1"}));
        let params = json!({"features": features, "dir1": [0, 1, 0], "count1": 4, "spacing1": 20, "skip": [2]});
        let r = run(&mut s, "solid.pattern.rectangular", params.clone());
        assert!(r["error"].is_null() && r["warning"].is_null(), "{params}: {r}");
        let want = [[25.0, -5.0, 2.0, 30.0, 5.0, 8.0], [25.0, 35.0, 2.0, 30.0, 45.0, 8.0], [25.0, 55.0, 2.0, 30.0, 65.0, 8.0]];
        assert!(sheets_match(&sheets(&s), strip(), &want), "{params}: {:?}", sheets(&s));
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(body_names(&reopened), body_names(&s), "{params}: reopened");
        names.push(body_names(&s));
    }
    assert_eq!(names[0], names[1]);
}

/// #31010: a mirror of a sheet's Surface Loft without the Remove that removed the sheet still
/// makes the sheet's copy, as before.
#[test]
fn a_copy_of_a_removed_sheet_without_its_remove_stays() {
    let mut s = block_and_a_sheet(false);
    run(&mut s, "solid.remove", json!({"bodies": ["Sheet"], "name": "Remove1"}));
    let r = run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": "YZ"}));
    assert!(r["error"].is_null() && r["warning"].is_null(), "{r}");
    assert!(sheets_match(&sheets(&s), strip(), &[[-30.0, -5.0, 2.0, -25.0, 5.0, 8.0]]), "{:?}", sheets(&s));
}

/// #31010: a Remove's copies remove each copy as it is when the Remove comes in the timeline: a
/// Stitch between them has sewn a strip onto each copy of the sheet first, into this instance's
/// copy, and the Remove then removes that copy, strip and all. Without the Remove, the mirror
/// keeps the sewn copy. The Stitch's result, the sheet, is gone when the copies are made: before,
/// its copy failed with "unknown the body Stitch1 sewed `Sheet` into".
#[test]
fn a_remove_after_a_stitch_onto_a_copied_sheet_removes_the_sewn_copy() {
    for boundary in [false, true] {
        let mut s = block_and_a_sheet(boundary);
        run(&mut s, "sketch.create3d", json!({"name": "L4"}));
        run(&mut s, "sketch.line3d", json!({"points": [[30, -5, 8], [30, 5, 8]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[35, -5, 8], [35, 5, 8]]}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"sketch": "L4", "curves": ["w1"]}, {"sketch": "L4", "curves": ["w2"]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Flat"}));
        run(&mut s, "surface.stitch", json!({"bodies": ["Sheet", "Flat"], "allow_open": true, "name": "Stitch1"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Sheet"], "name": "Remove1"}));
        let mut kept = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let r = run(&mut kept, "solid.mirror", json!({"features": ["F", "Stitch1"], "plane": "YZ"}));
        assert!(r["error"].is_null() && r["warning"].is_null(), "boundary: {boundary}: {r}");
        let mirrored = [[-35.0, -5.0, 2.0, -25.0, 5.0, 8.0]];
        assert!(sheets_match(&sheets(&kept), strip() + 50.0, &mirrored), "boundary: {boundary}: {:?}", sheets(&kept));
        copy_leaves(&mut s, "solid.mirror", &json!({"features": ["F", "Stitch1", "Remove1"], "plane": "YZ"}), &["Block"]);
    }
}

/// #31010: a Stitch that names its result (`Joined`) makes a body of its own, which the pattern
/// does not copy: each copy sews the strip into this instance's copy of the sheet, as an unnamed
/// result's copies do, and that copy is the copy of `Joined` too. So a Remove of `Joined` removes
/// each sewn copy, and only `Block` is left. Before, the Remove's copies found no copy of `Joined`
/// and left the mirror's sewn copy, with no error or warning; and without the Remove the copies
/// sewed their strips into `Joined` itself, leaving the copies of the sheet bare.
#[test]
fn a_remove_of_a_named_stitch_result_removes_each_sewn_copy() {
    for boundary in [false, true] {
        let mut s = block_and_a_sheet(boundary);
        run(&mut s, "sketch.create3d", json!({"name": "L4"}));
        run(&mut s, "sketch.line3d", json!({"points": [[30, -5, 8], [30, 5, 8]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[35, -5, 8], [35, 5, 8]]}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"sketch": "L4", "curves": ["w1"]}, {"sketch": "L4", "curves": ["w2"]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Flat"}));
        let r = run(&mut s, "surface.stitch", json!({"bodies": ["Sheet", "Flat"], "allow_open": true, "name": "Stitch1", "body_name": "Joined"}));
        assert!(r["error"].is_null(), "boundary: {boundary}: {r}");
        assert_eq!(body_names(&s), ["Block", "Joined"], "boundary: {boundary}");
        let mut kept = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let r = run(&mut kept, "solid.mirror", json!({"features": ["F", "Stitch1"], "plane": "YZ"}));
        assert!(r["error"].is_null() && r["warning"].is_null(), "boundary: {boundary}: {r}");
        let both = [[25.0, -5.0, 2.0, 35.0, 5.0, 8.0], [-35.0, -5.0, 2.0, -25.0, 5.0, 8.0]];
        assert!(sheets_match(&sheets(&kept), strip() + 50.0, &both), "boundary: {boundary}: {:?}", sheets(&kept));
        run(&mut s, "solid.remove", json!({"bodies": ["Joined"], "name": "Remove1"}));
        for (copy, params) in three_copies(json!(["F", "Stitch1", "Remove1"])) {
            let mut each = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            copy_leaves(&mut each, copy, &params, &["Block"]);
        }
    }
}

/// `mirror-named-stitch-0.64.0.sc` was saved by SolidCraft 0.64.0, built from its tag, from
/// [`block_with_a_cap`] with a cap 4 deep and the Stitch's result named `Joined`, and a mirror of
/// `BlockBox`, `DeleteFace1` and `Stitch1` across x = 50. The copy sewed the mirrored cap into
/// `Joined` itself, which it left open ("Stitch result `Joined` remains open"), and left the
/// mirror's copy of the box, `Body1`, open where its face was deleted. Opened now, the rebuild
/// says they came out differently, keeps them as saved, and Undo shows each cap sewn into the box
/// on its own side: two closed solids of 16000 + 2656 / 3.
#[test]
fn a_mirror_of_a_named_stitch_saved_by_0_64_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirror-named-stitch-0.64.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(body_names(&opened), ["Joined", "Body1"]);
    let open = |s: &Session| ["Joined", "Body1"].map(|n| !closed_body(s, n).1);
    assert_eq!(open(&opened), [true, true], "shown as 0.64.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Joined came out differently") && said.contains("Body1 came out differently"), "{said}");
    assert_eq!(open(&opened), [true, true], "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(body_names(&opened), ["Joined", "Body1"]);
    let want = 16000.0 + cap(4.0);
    for name in ["Joined", "Body1"] {
        let (v, closed) = closed_body(&opened, name);
        assert!(closed && rel(v, want) < 1e-6, "{name}: {v} vs {want} (closed: {closed})");
    }
    assert!(opened.model.results.iter().all(|r| r.warning.is_none()), "{:?}", opened.model.results.iter().map(|r| &r.warning).collect::<Vec<_>>());
}

/// `mirror-named-stitch-0.65.0-dev-de3ccc839f.sc` was saved by a 0.65.0 development build of
/// main at `de3ccc839f`, not a release, whose kernel families had the numbers of the build this
/// test was written against, so that only the pattern's fingerprint made it rebuild. Its design is the one above without the Remove
/// (the strip `Flat` by `F2`, Stitch1 naming its result `Joined`) and a mirror of `F` and
/// `Stitch1` across YZ, when the copy sewed the mirrored strip into `Joined` itself: `Joined`
/// reached across both sides, the strip + 100 mm^2, and the mirror's copy of the sheet, `Body1`,
/// was left bare. Opened now, the mirror rebuilds once: the rebuild says they came out
/// differently, keeps them as saved, and Undo shows each strip sewn into the sheet on its own
/// side, both the strip + 50. Without the rebuild the saved result was shown as it was, with
/// nothing said.
#[test]
fn a_mirror_of_a_named_stitch_saved_before_its_copies_changed_rebuilds_once() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirror-named-stitch-0.65.0-dev-de3ccc839f.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(body_names(&opened), ["Block", "Joined", "Body1"]);
    let saved = [(strip() + 100.0, [-35.0, -5.0, 2.0, 35.0, 5.0, 8.0]), (strip(), [-30.0, -5.0, 2.0, -25.0, 5.0, 8.0])];
    let as_saved = |s: &Session| {
        let got = sheets(s);
        got.len() == saved.len()
            && got.iter().zip(&saved).all(|((a, bb), (area, w))| rel(*a, *area) < 1e-6 && bb.iter().zip(w).all(|(p, q)| (p - q).abs() < 1e-6))
    };
    assert!(as_saved(&opened), "shown as saved at first: {:?}", sheets(&opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Joined came out differently") && said.contains("Body1 came out differently"), "{said}");
    assert!(as_saved(&opened), "kept as saved: {:?}", sheets(&opened));
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(body_names(&opened), ["Block", "Joined", "Body1"]);
    let both = [[25.0, -5.0, 2.0, 35.0, 5.0, 8.0], [-35.0, -5.0, 2.0, -25.0, 5.0, 8.0]];
    assert!(sheets_match(&sheets(&opened), strip() + 50.0, &both), "{:?}", sheets(&opened));
}

/// A 20 x 20 x 10 box `A` (`BoxA`) at x = 10..30, y = 0..20, a 10 x 10 x 10 box `B` (`BoxB`) at
/// x = 25..35, y = 5..15 that overlaps it by 5 x 10 x 10 = 500, `Combine1` of `A` with `B` by
/// `operation`, keeping `B`, and `Remove1` of `B`.
fn a_combined_with_a_kept_b_then_b_removed(operation: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [10, 0, 0], "body_name": "A", "name": "BoxA"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [25, 5, 0], "body_name": "B", "name": "BoxB"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": operation, "keep_tools": true, "name": "Combine1"}));
    run(&mut s, "solid.remove", json!({"bodies": ["B"], "name": "Remove1"}));
    s
}

/// #31010: the copies of a Remove take away the copies of the body it removed, not a body a copy
/// of it was combined with. A Combine of `A` with `B` keeping `B`, and a Remove of `B`, copied
/// with the boxes: each instance keeps its copy of `A` as the Combine left it, 4000 less the
/// overlap of 500 (a cut), 4000 and 500 more (a join) or the overlap alone (an intersect), and no
/// copy of `B` is left. The copy of `A` holds the copy of `B` it was combined with among its
/// operands, but descends from the copy of `A`.
#[test]
fn a_remove_of_a_kept_combine_tool_leaves_each_copy_of_the_body_combined_with_it() {
    for (operation, want) in [("cut", 3500.0), ("join", 4500.0), ("intersect", 500.0)] {
        let features = json!(["BoxA", "BoxB", "Combine1", "Remove1"]);
        for (copy, params, names) in [
            ("solid.mirror", json!({"features": features, "plane": "YZ"}), vec!["A", "Body1"]),
            (
                "solid.pattern.circular",
                json!({"features": features, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4}),
                vec!["A", "A (2)", "A (3)", "A (4)"],
            ),
            ("solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": 3, "spacing1": 30}), vec!["A", "A (2)", "A (3)"]),
        ] {
            let mut s = a_combined_with_a_kept_b_then_b_removed(operation);
            copy_leaves(&mut s, copy, &params, &names);
            for name in names {
                let (v, closed) = closed_body(&s, name);
                assert!(closed && rel(v, want) < 1e-9, "{operation}, {copy}: {name} is {v} vs {want} (closed: {closed})");
            }
        }
    }
}

/// #31010: the same Combine and Remove copied without the box `A`, which they change in place:
/// each copy of the Combine changes `A` itself with its copy of `B`, and `A` is kept, with every
/// copy's cut or join. Mirrored across x = 20, the copy of `B` at x = 5..15 overlaps `A` by
/// another 500; 5 along -y twice, the copies at y = 0..10 overlap the first's 5 x 10 x 10 by half,
/// so together they take 5 x 15 x 10 = 750.
#[test]
fn a_remove_of_a_kept_combine_tool_copied_without_its_target_keeps_the_target() {
    for (operation, mirrored, along) in [("cut", 3000.0, 3250.0), ("join", 5000.0, 4750.0)] {
        for (copy, params, want) in [
            ("solid.mirror", json!({"features": ["BoxB", "Combine1", "Remove1"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}), mirrored),
            (
                "solid.pattern.rectangular",
                json!({"features": ["BoxB", "Combine1", "Remove1"], "dir1": [0, -1, 0], "count1": 2, "spacing1": 5}),
                along,
            ),
        ] {
            let mut s = a_combined_with_a_kept_b_then_b_removed(operation);
            copy_leaves(&mut s, copy, &params, &["A"]);
            let (v, closed) = closed_body(&s, "A");
            assert!(closed && rel(v, want) < 1e-9, "{operation}, {copy}: A is {v} vs {want} (closed: {closed})");
        }
    }
}

/// #31010: a body is not taken for a copy of a body by its name alone among what it was made
/// of. A Stitch sews the strip `Flat` into `Sheet`; a box made later takes the name `Flat` and a
/// Remove removes it. Each copy of the Stitch keeps its sewn sheet, the strip + 50, and only the
/// copies of the box go. Before, the copies of the Remove took the sewn sheets too, which hold a
/// copy of the first `Flat`, by that name, sewn in.
#[test]
fn a_remove_of_a_later_body_under_a_sewn_name_leaves_the_sewn_copies() {
    let mut s = block_and_a_sheet(false);
    run(&mut s, "sketch.create3d", json!({"name": "L4"}));
    run(&mut s, "sketch.line3d", json!({"points": [[30, -5, 8], [30, 5, 8]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[35, -5, 8], [35, 5, 8]]}));
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{"sketch": "L4", "curves": ["w1"]}, {"sketch": "L4", "curves": ["w2"]}]);
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Flat"}));
    run(&mut s, "surface.stitch", json!({"bodies": ["Sheet", "Flat"], "allow_open": true, "name": "Stitch1"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 30, 0], "body_name": "Flat", "name": "FlatBox"}));
    run(&mut s, "solid.remove", json!({"bodies": ["Flat"], "name": "Remove1"}));
    for ((copy, params), names) in three_copies(json!(["F", "Stitch1", "FlatBox", "Remove1"])).into_iter().zip([
        vec!["Block", "Sheet", "Body1"],
        vec!["Block", "Sheet", "Sheet (2)", "Sheet (3)", "Sheet (4)"],
        vec!["Block", "Sheet", "Sheet (2)", "Sheet (3)"],
    ]) {
        let mut each = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        copy_leaves(&mut each, copy, &params, &names);
        let got = sheets(&each);
        assert!(got.len() == names.len() - 1 && got.iter().all(|(a, _)| rel(*a, strip() + 50.0) < 1e-6), "{copy}: {got:?}");
    }
}

/// #31010: a copy of a Remove of a piece a cut split off a body is refused, saying so. A 2 mm
/// slab `B` through `A` at x = 15..17 cuts it in two, `A` (2600) and `A (1)` (1000), and `A (1)`
/// is removed. The copies of the cut split each copy of `A` too, but put its pieces in the
/// source's order only when the pattern ends, so which piece is `A (1)`'s copy is not known when
/// its Remove is copied: before, every piece of each copy went. A Split Body is not copied at all.
#[test]
fn a_copy_of_a_remove_of_a_split_piece_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [10, 0, 0], "body_name": "A", "name": "BoxA"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 30, "height": 30, "corner": [15, -5, -5], "body_name": "B", "name": "BoxB"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut", "keep_tools": true, "name": "Combine1"}));
    assert_eq!(body_names(&s), ["A", "A (1)", "B"]);
    run(&mut s, "solid.remove", json!({"bodies": ["A (1)"], "name": "Remove1"}));
    let features = s.doc.features.len();
    for (copy, params) in three_copies(json!(["BoxA", "BoxB", "Combine1", "Remove1"])) {
        let e = s.execute(copy, &params).unwrap_err().to_string();
        assert!(e.contains("Remove1 removes `A (1)`, a piece of a split body, so it cannot be patterned or mirrored yet"), "{copy}: {e}");
        assert_eq!(s.doc.features.len(), features, "{copy}: nothing is added");
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [10, 0, 0], "body_name": "A", "name": "BoxA"}));
    run(
        &mut s,
        "solid.split_body",
        json!({"body": "A", "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "keep_name_at": [12, 5, 5], "name": "Split1"}),
    );
    let e = s.execute("solid.mirror", &json!({"features": ["BoxA", "Split1"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(e.contains("Split1 cannot be patterned or mirrored yet"), "{e}");
}

/// #31010: a mirror of the issue's Surface Loft and the Remove of its `Fence` leaves the block
/// closed at 15820 and no other body.
#[test]
fn mirror_of_the_issues_fence_and_its_remove_leaves_the_block_alone() {
    let mut s = block_with_a_flat_corner();
    copy_leaves(&mut s, "solid.mirror", &json!({"features": ["SurfaceLoft1", "Remove1"], "plane": "YZ"}), &["Block"]);
    let (v, closed) = closed_block(&mut s);
    assert!(closed && rel(v, 15820.0) < 1e-6, "{v} (closed: {closed})");
}

/// #31010: a Remove has no markers of its own (what it removes is gone); a pattern of a sheet and
/// its Remove marks the sheet's copies, as the sheet's own pattern does.
#[test]
fn pattern_markers_of_a_remove_are_none() {
    let mut s = block_and_a_sheet(false);
    run(&mut s, "solid.remove", json!({"bodies": ["Sheet"], "name": "Remove1"}));
    let at = |features: Value| {
        let params = json!({"features": features, "dir1": [0, 1, 0], "count1": 3, "spacing1": 20});
        let markers = s.pattern_markers("solid.pattern.rectangular", &params).unwrap();
        let mut at: Vec<[i64; 3]> = markers.iter().map(|m| m.positions[0]).map(|p| [p.x, p.y, p.z].map(|c| (c * 1000.0).round() as i64)).collect();
        at.sort_unstable();
        at
    };
    assert_eq!(at(json!(["Remove1"])), Vec::<[i64; 3]>::new());
    assert_eq!(at(json!(["F", "Remove1"])), [[27500, 20000, 5000], [27500, 40000, 5000]]);
}

/// #31010: the issue's other surface feature is still refused by a mirror and a pattern, saying
/// which feature cannot be copied yet: Split Face.
#[test]
fn mirror_and_pattern_still_refuse_the_other_surface_features() {
    let mut s = block_with_a_flat_corner();
    let features = s.doc.features.len();
    for name in ["SplitFace1"] {
        for (copy, params) in [
            ("solid.mirror", json!({"features": [name], "plane": "YZ"})),
            ("solid.pattern.circular", json!({"features": [name], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 2})),
        ] {
            let error = s.execute(copy, &params).map(|_| ()).unwrap_err().to_string();
            assert!(error.contains(&format!("{name} cannot be patterned or mirrored yet")), "{copy} of {name}: {error}");
            assert_eq!(s.doc.features.len(), features, "{copy} of {name}: the refused copy is not left in the timeline");
        }
    }
}

/// #36178: a pattern or mirror of a Scale is refused, saying to pattern or mirror the scaled body
/// instead, and doing so works: a sphere of diameter 10 scaled by 2 is 4/3 π 10³ = 4188.79 mm³,
/// and so is each copy of it.
#[test]
fn a_refused_copy_of_a_scale_says_to_copy_the_body_and_that_works() {
    let mirror = json!({"origin": [30, 0, 0], "normal": [1, 0, 0]});
    let pattern = |what: &str, of: &str| {
        let mut params = json!({"dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
        params[what] = json!([of]);
        params
    };
    let mirrored = |what: &str, of: &str| {
        let mut params = json!({"plane": mirror});
        params[what] = json!([of]);
        params
    };
    for (copy, refused, advised, count) in [
        ("solid.pattern.rectangular", pattern("features", "Scale1"), pattern("bodies", "Body1"), 3),
        ("solid.mirror", mirrored("features", "Scale1"), mirrored("bodies", "Body1"), 2),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"radius": 5}));
        run(&mut s, "solid.scale", json!({"bodies": ["Body1"], "factor": 2}));
        let features = s.doc.features.len();
        let e = s.execute(copy, &refused).unwrap_err().to_string();
        assert!(e.contains("Scale1 cannot be patterned or mirrored yet: pattern or mirror the body `Body1` instead"), "{copy}: {e}");
        assert_eq!(s.doc.features.len(), features, "{copy}: the refused copy is not left in the timeline");
        let r = run(&mut s, copy, advised);
        assert!(r["error"].is_null() && r["warning"].is_null(), "{copy}: {r}");
        let names = body_names(&s);
        assert_eq!(names.len(), count, "{copy}: {names:?}");
        for name in names {
            let (v, closed) = closed_body(&s, &name);
            assert!(closed && rel(v, 4000.0 * PI / 3.0) < 1e-9, "{copy}: {name} is {v} (closed: {closed})");
        }
    }
}

/// #36178: the refusal of a Scale names no body when it scaled several, or when a later Combine
/// used up the one it scaled.
#[test]
fn a_refused_copy_of_a_scale_names_only_a_single_body_that_is_still_there() {
    for (scaled, combined, want) in [(json!(["Ball", "Block"]), false, "the scaled bodies"), (json!(["Ball"]), true, "the scaled body")] {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"radius": 5, "body_name": "Ball"}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 30, "body_name": "Block"}));
        run(&mut s, "solid.scale", json!({"bodies": scaled, "factor": 2}));
        if combined {
            run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Ball"], "operation": "join"}));
            assert_eq!(body_names(&s), ["Block"]);
        }
        for (copy, params) in three_copies(json!(["Scale1"])) {
            let e = s.execute(copy, &params).unwrap_err().to_string();
            let refusal = format!("Scale1 cannot be patterned or mirrored yet: pattern or mirror {want} instead");
            assert!(e.contains(&refusal), "{copy}: {e}");
        }
    }
}

/// #13278: a mirror of a Thread repeats it on the mirrored hole, whether the hole was mirrored
/// earlier or is mirrored together with the thread.
#[test]
fn mirror_of_a_thread_threads_the_mirrored_hole() {
    let plane = json!({"origin": [20, 0, 0], "normal": [1, 0, 0]});
    for (together, modeled) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "diameter": 6.8, "depth": 10, "name": "Hole1"}));
        if !together {
            let r = run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": plane}));
            assert!(r["error"].is_null(), "{r}");
        }
        run(&mut s, "solid.thread", json!({"face": [13.4, 15, 5], "designation": "M8", "modeled": modeled, "name": "Thread1"}));
        let features = if together { json!(["Hole1", "Thread1"]) } else { json!(["Thread1"]) };
        let r = run(&mut s, "solid.mirror", json!({"features": features, "plane": plane}));
        assert!(r["error"].is_null(), "together {together}: {r}");
        let state = s.world_state().unwrap();
        if modeled {
            assert_eq!(state.bodies.len(), 1, "{r}");
            let threaded = volume(&mut s);
            assert!(threaded < 40.0 * 30.0 * 10.0 - 2.0 * std::f64::consts::PI * 3.4 * 3.4 * 10.0 - 1.0, "both holes are threaded: {threaded}");
        } else {
            assert_eq!(state.threads.len(), 2, "together {together}: the source and its mirror");
        }
    }
}

/// #21031: a mirror or pattern of a tapped Hole repeats its own thread on each copy: a modelled
/// thread removes as much from the copy as from the original, and a cosmetic one is listed again.
#[test]
fn copies_of_a_tapped_hole_are_threaded() {
    let copies = [
        ("solid.mirror", json!({"features": ["Hole1"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20})),
    ];
    for modeled in [true, false] {
        for (copy, params) in &copies {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
            let block = volume(&mut s);
            run(&mut s, "solid.hole", json!({"position": [10, 15, 12], "thread": "M4", "depth": 8, "modeled": modeled, "name": "Hole1"}));
            let one = block - volume(&mut s);
            let r = run(&mut s, copy, params.clone());
            assert!(r["error"].is_null(), "{copy}: {r}");
            if modeled {
                let both = block - volume(&mut s);
                assert!(rel(both, 2.0 * one) < 1e-6, "{copy}: the original removes {one} mm³, both {both} mm³");
            } else {
                assert_eq!(s.world_state().unwrap().threads.len(), 2, "{copy}: the hole's thread and its copy's");
            }
        }
        // A copy off the part removes no material: it warns, and only the copies that cut are threaded.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
        let block = volume(&mut s);
        run(&mut s, "solid.hole", json!({"position": [10, 15, 12], "thread": "M4", "depth": 8, "modeled": modeled, "name": "Hole1"}));
        let one = block - volume(&mut s);
        let params = json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
        let r = run(&mut s, "solid.pattern.rectangular", params);
        assert!(r["error"].is_null(), "{r}");
        assert!(r.to_string().contains("1 of 2 cut copies remove no material"), "{r}");
        if modeled {
            let all = block - volume(&mut s);
            assert!(rel(all, 2.0 * one) < 1e-6, "the original removes {one} mm³, all {all} mm³");
        } else {
            assert_eq!(s.world_state().unwrap().threads.len(), 2, "the hole's thread and its one cutting copy's");
        }
    }
    // A copy over a 3 mm thick step is a through hole: it is drilled and threaded along its
    // whole wall, and that does not keep a warning (#34136). The pattern still evaluates.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 9, "corner": [20, 0, 3], "operation": "cut"}));
    let hole = json!({"position": [10, 15, 12], "thread": "M4", "depth": 10, "thread_depth": 6, "modeled": false, "name": "Hole1"});
    run(&mut s, "solid.hole", hole);
    let r = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
    assert!(r["error"].is_null(), "{r}");
    assert!(!r.to_string().contains("threaded along the whole wall"), "{r}");
    assert!(!r.to_string().contains("not threaded"), "{r}");
    assert_eq!(s.world_state().unwrap().threads.len(), 2, "the original hole's thread and its copy's");
}

/// #34136: mirroring a through tapped hole whose thread is longer than the plate does not leave
/// a lasting warning on the mirror. The thread runs the whole wall, which is the right result.
#[test]
fn a_mirror_of_a_through_tapped_hole_does_not_keep_a_thread_warning() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 3, "body_name": "Plate"}));
    let hole = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 15, 3], "thread": "M4", "depth": 10, "thread_depth": 8, "modeled": false, "name": "Hole1"}),
    );
    assert!(hole["error"].is_null() && !hole.to_string().contains("threaded along the whole wall"), "{hole}");
    let r = run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    assert!(r["error"].is_null(), "{r}");
    assert!(!r.to_string().contains("threaded along the whole wall"), "{r}");
    assert_eq!(s.world_state().unwrap().threads.len(), 2, "the hole and its mirror");
    // A depth equal to the plate ends on the exit face. The hole and its mirror stay quiet.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 3, "body_name": "Plate"}));
    let hole =
        run(&mut s, "solid.hole", json!({"position": [10, 15, 3], "thread": "M4", "depth": 3, "thread_depth": 8, "modeled": false, "name": "Hole1"}));
    assert!(hole["error"].is_null() && !hole.to_string().contains("threaded along the whole wall"), "{hole}");
    let r = run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    assert!(r["error"].is_null() && !r.to_string().contains("threaded along the whole wall"), "{r}");
    assert_eq!(s.world_state().unwrap().threads.len(), 2, "the exact-depth hole and its mirror");
}

/// #27215: a tapped hole drilled over a bore that is already there removes nothing, and says so.
/// A thread depth longer than that bore's wall threads the whole wall and says so too (#30844).
#[test]
fn a_tapped_hole_that_removes_nothing_says_so_and_threads_the_bore_there_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
    // The bore: 10 mm deep, threaded 6 mm down its wall.
    run(&mut s, "solid.hole", json!({"position": [10, 15, 12], "thread": "M4", "depth": 10, "thread_depth": 6, "modeled": false, "name": "Bore"}));
    assert_eq!(s.world_state().unwrap().threads.len(), 1, "the bore's thread");
    // A tapped hole over the same bore: it removes nothing, and asks for 20 mm of thread on a
    // wall 10 mm long, so it threads the whole wall.
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 15, 12], "thread": "M4", "depth": 10, "thread_depth": 20, "modeled": false, "name": "Tapped"}),
    );
    assert!(r["error"].is_null(), "{r}");
    assert!(r.to_string().contains("the hole removes no material"), "{r}");
    assert!(r.to_string().contains("thread depth 20 mm is longer than the 10 mm wall; threaded along the whole wall"), "{r}");
    assert!(!r.to_string().contains("not threaded"), "{r}");
    assert_eq!(s.world_state().unwrap().threads.len(), 2, "the second hole threads the whole bore");
}

/// #27509: a Hole feature with several spots over bores that are already there says how many of
/// its holes remove no material. A spot whose thread is longer than the wall, while the drill
/// stops inside that wall, is threaded along the whole wall and says so (#30844). The sketch
/// point sits on the plane above the step, so a 10 mm drill does not come out of the 3 mm wall.
#[test]
fn a_multi_spot_tapped_hole_threads_a_short_wall_with_a_warning() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "Block"}));
    // The right half is a step only 3 mm thick.
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 9, "corner": [20, 0, 3], "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 12], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    for (id, p) in [("a", [10, 15]), ("b", [30, 15])] {
        run(&mut s, "sketch.point", json!({"point": p, "id": id}));
    }
    run(&mut s, "sketch.finish", json!({}));
    // A bore through the 12 mm part and one through the 3 mm step.
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["a", "b"], "direction": [0, 0, -1], "diameter": 3.3, "depth": 40, "name": "Bores"}));
    // Drilled 10 mm it removes nothing. 6 mm of thread: the thick wall takes it. The step's wall
    // is 3 mm and the drill, started on the plane above it, stops inside that wall, so the thread
    // past it is still noted.
    let r = run(
        &mut s,
        "solid.hole",
        json!({"sketch": "Pts", "points": ["a", "b"], "direction": [0, 0, -1], "diameter": 3.3, "thread": "M4", "depth": 10, "thread_depth": 6, "modeled": false, "name": "Tapped"}),
    );
    assert!(r["error"].is_null(), "{r}");
    assert!(r.to_string().contains("2 of 2 holes remove no material"), "{r}");
    assert!(r.to_string().contains("thread depth 6 mm is longer than the 3 mm wall; threaded along the whole wall"), "{r}");
    assert!(!r.to_string().contains("not threaded"), "{r}");
}

/// #23252: a pattern of a body carries the cosmetic threads already present on that body.
#[test]
fn separate_body_pattern_copies_tapped_hole_markings() {
    use solidcraft_kernel::api::Vec3;

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    for (x, y) in [(5, 5), (5, 15), (15, 5), (15, 15)] {
        run(&mut s, "solid.hole", json!({"position": [x, y, 10], "thread": "M3", "depth": 6, "modeled": false}));
    }
    let original = s.world_state().unwrap().threads.clone();
    assert_eq!(original.len(), 4);
    let r = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 30}));
    assert!(r["error"].is_null(), "{r}");
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 4);
    assert_eq!(world.threads.len(), 16);
    for k in 0..4 {
        let name = &world.bodies[k].name;
        let markings: Vec<_> = world.threads.iter().filter(|t| &t.body == name).collect();
        assert_eq!(markings.len(), 4, "{name}");
        for source in &original {
            let expected = source.axis_point + Vec3::new(30.0 * k as f64, 0.0, 0.0);
            assert!(
                markings.iter().any(|t| t.axis_point.dist(expected) < 1e-6
                    && t.axis == source.axis
                    && t.designation == source.designation
                    && t.start == source.start
                    && t.end == source.end),
                "{name}: {expected:?}"
            );
        }
    }
    let reply = run(&mut s, "model.threads", json!({}));
    assert_eq!(reply["threads"].as_array().unwrap().len(), 16);
}

/// #16799: two holes placed from edges, mirrored together. The second hole's edge names mean the
/// edges of the original body, which the first hole's copy has already cut into.
#[test]
fn mirror_of_two_holes_placed_from_edges_makes_both_copies() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [60, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "operation": "new", "name": "E", "body_name": "Body1"}));
    let plain = volume(&mut s);
    for (name, x, from) in [("Hole1", -40, "20"), ("Hole2", -20, "40")] {
        let references = json!([{"edge": [-60, -30, 5], "distance": from}, {"edge": [0, -30, 0], "distance": "5"}]);
        run(&mut s, "solid.hole", json!({"position": [x, -30, 5], "diameter": 4, "references": references, "name": name}));
    }
    let holed = volume(&mut s);
    run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Hole2"], "plane": "YZ"}));
    let both = volume(&mut s);
    let want = plain - 2.0 * (plain - holed);
    assert!(rel(both, want) < 1e-6, "plain {plain} mm³, two holes {holed} mm³, mirrored {both} mm³ (expected {want})");
}

/// #16912: the mirror or pattern copy of a curvature or spline fillet is the same fillet, not a
/// constant-radius round: its face is the original's kind of surface (no cylinder), so the result
/// has twice the original's blend faces of that kind.
#[test]
fn copies_of_a_curvature_or_spline_fillet_keep_its_type() {
    let face_types = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["face_types"].clone();
    let fillets = [
        json!({"body": "Box", "edges": [[30, 0, 30]], "radius": 8, "type": "curvature", "name": "Round"}),
        json!({"body": "Box", "edges": [[30, 0, 30]], "radius": 12, "type": "spline", "start": [0, 0, 30], "radii": ["3"], "knots": [0, 0, 1, 1], "name": "Round"}),
    ];
    let copies = [
        ("solid.mirror", json!({"features": ["Round"], "plane": {"origin": [0, 20, 0], "normal": [0, 1, 0]}})),
        ("solid.pattern.rectangular", json!({"features": ["Round"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 40})),
    ];
    for fillet in &fillets {
        for (id, p) in &copies {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 30, "body_name": "Box"}));
            run(&mut s, "solid.fillet", fillet.clone());
            let one = face_types(&mut s);
            let other = one["other"].as_u64().unwrap_or(0);
            assert!(other > 0 && one.get("cylinder").is_none(), "{fillet}: {one}");
            run(&mut s, id, p.clone());
            let both = face_types(&mut s);
            assert!(both.get("cylinder").is_none(), "{id} of {fillet}: {both}");
            assert_eq!(both["other"].as_u64(), Some(2 * other), "{id} of {fillet}: {one} then {both}");
        }
    }
}

/// #16934: a circular pattern of a groove and the fillet that rounds its edges. The fillet's pick
/// on the groove's top rim sits at the vertex where the groove's seam splits the rim in two, as
/// near to one half as to the other: copies made from the pick rounded one half or the other as
/// rounding fell, so every other copy kept half its rim sharp. Every copy is the original turned.
#[test]
fn circular_pattern_of_a_groove_and_its_fillet_rounds_every_copy_alike() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "side", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plan"}));
    run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command": "sketch.polygon.inscribed", "params": {"center": [0, 0], "radius": 16.18, "sides": 10, "angle": 0},
               "dimensions": {"radius": "side / (2 * sin(18 deg))"}}),
    );
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["origin", "p1"], "mode": "horizontal"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plan", "distance": 10, "name": "Prism", "body_name": "Node"}));
    run(&mut s, "solid.extrude", json!({"face": [0, 0, 10], "distance": 6, "taper": "-45 deg", "operation": "join", "name": "Top"}));
    let plain = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "GrooveSketch"}));
    let corners = json!([[0, 28.92395], [-31.36774, -2.44379], [-33.48906, -0.32247], [-2.12132, 31.04527]]);
    run(&mut s, "sketch.line", json!({"closed": true, "points": corners}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "GrooveSketch", "axis": "l1", "operation": "cut", "targets": ["Node"], "name": "Groove"}));
    let edges = json!([[1.6583, -12.388, 13], [-1.6583, -12.388, 13], [0, -8.682, 16], [0, -15.388, 9.294]]);
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1, "name": "GrooveRounds"}));
    let one = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
    let r = run(&mut s, "solid.pattern.circular", json!({"features": ["Groove", "GrooveRounds"], "axis": "Z", "count": 10, "name": "Grooves"}));
    assert!(r["error"].is_null(), "{r}");
    let all = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
    // Each copy adds the faces the groove and its rounds added, and takes the material they took.
    let count = |m: &Value, kind: &str| m["face_types"][kind].as_u64().unwrap_or(0);
    for kind in ["cylinder", "other", "plane"] {
        let want = count(&plain, kind) + 10 * (count(&one, kind) - count(&plain, kind));
        assert_eq!(count(&all, kind), want, "{kind} faces: {all}");
    }
    let v = |m: &Value| m["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    let want = v(&plain) - 10.0 * (v(&plain) - v(&one));
    assert!(rel(v(&all), want) < 1e-6, "ten rounded grooves: {} mm³, expected {want} mm³", v(&all));
}

/// #20931: a ring revolved about X from a section with a 0.2 mm corner arc, a rib revolved 7°
/// across that corner and joined, a 0.75 mm round on the two edges where the rib's end meets the
/// ring, and a circular pattern of the rib and the round. Every copy is the original turned a
/// quarter, apart from the others, so from the second rib on each one splits the ring's faces as
/// the second did: four ribs have the faces of two plus twice what the second added. At count 4
/// SMLib's check refused the round of the last copy (Bad SpeedPt, Bad CurveCusp on a 2D curve):
/// the pattern joins its three rib copies in one union, and the round at the last of them fails
/// there, while the same copies joined one at a time round.
#[test]
fn circular_pattern_of_a_rib_and_its_round_on_a_ring_builds_at_four_copies() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/ring_rib_round_circular_pattern.json")).unwrap();
    let build = |count: u32| {
        let mut script = script.clone();
        for c in script["commands"].as_array_mut().unwrap() {
            if c["params"]["feature"]["type"] == "pattern" {
                c["params"]["feature"]["pattern"]["count"] = json!(count.to_string());
            }
        }
        let mut s = Session::default();
        s.run_script(&script).unwrap();
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "count {count}: {errors:?}");
        let st = s.model.state();
        let ring = st.body("Ring").unwrap();
        (ring.body.face_count(), ring.body.lumps().expect("the ring body reports its lumps").len())
    };
    let (one, _) = build(1);
    let (two, _) = build(2);
    let (four, pieces) = build(4);
    assert_eq!(pieces, 1, "the four ribs are joined to the ring");
    assert_eq!(four, two + 2 * (two - one), "faces: {one} with one rib, {two} with two, {four} with four");
}

/// Copies of a body made by a pattern are drawn from the body's own triangles and display plan,
/// moved, and keep doing so when they are moved into a component: a 30 by 30 pattern of a
/// filleted cylinder meshed and planned every copy, twice, and took over a minute to show.
#[test]
fn pattern_copies_share_their_bodys_meshes_through_a_move_to_a_component() {
    use solidcraft_doc::display_quality::DisplayQuality;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 6}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, 0, 6]], "radius": 1}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Body1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "dir2": [0, 1, 0], "count2": 2, "spacing2": 10}),
    );
    let copies: Vec<String> = r["bodies"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|b| *b != "Body1").map(String::from).collect();
    assert_eq!(copies.len(), 5, "{r}");
    let q = DisplayQuality::parse("normal").unwrap();
    let check = |s: &Session, when: &str| {
        let st = s.model.state();
        let source = st.body("Body1").unwrap();
        let (own, at) = source.mesh_in_place();
        assert_eq!(at, solidcraft_doc::IDENTITY);
        let own_plan = source.plan_mesh_at(q).unwrap();
        for name in &copies {
            let copy = st.body(name).unwrap();
            let (mesh, m) = copy.mesh_in_place();
            assert!(Arc::ptr_eq(&mesh, &own), "{when}: `{name}` is drawn from its own triangles");
            assert!(Arc::ptr_eq(&copy.plan_mesh_in_place_at(q).unwrap().0, &own_plan), "{when}: `{name}` is planned again");
            // The moved triangles lie where the copy is.
            let (bounds, shown) = (copy.body.exact_bounds().unwrap(), copy.mesh().bounds());
            assert!(bounds.min.dist(shown.min) < 0.05 && bounds.max.dist(shown.max) < 0.05, "{when}: `{name}` {bounds:?} vs {shown:?}");
            assert_ne!(m, solidcraft_doc::IDENTITY);
        }
    };
    check(&s, "patterned");
    run(&mut s, "component.create", json!({"name": "Grid", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": copies, "component": "Grid"}));
    check(&s, "moved into a component");
}

/// A pattern of one placement of a part placed twice (`occurrences`) places that placement again,
/// moved by the pattern, beside itself; the first placement is not what it copies.
#[test]
fn a_pattern_of_a_placement_places_that_placement_again() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Bracket"}));
    let component = c["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 4, "body_name": "Base"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();
    let r = run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[second]], "dir1": [0, 1, 0], "count1": 3, "spacing1": 40}));
    let made: Vec<u64> = r["occurrences"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert_eq!(made.len(), 2, "{r}");
    for (k, id) in made.iter().enumerate() {
        let o = s.doc.occurrences.iter().find(|o| o.id == *id).unwrap();
        assert_eq!((o.component, o.parent), (component, 0));
        let at = [o.transform[3][0], o.transform[3][1], o.transform[3][2]];
        let want = [50.0, 40.0 * (k as f64 + 1.0), 0.0];
        assert!(at.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{at:?}, want {want:?}");
    }
    // No body is copied.
    assert_eq!(s.model.state().bodies.len(), 1);
    // `occurrences` that is not a list is refused, not read as none (which would copy the bodies).
    for occurrences in [json!("7"), json!(7), json!({"path": [second]})] {
        let p = json!({"occurrences": occurrences, "bodies": ["Base"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 40});
        assert!(s.execute("solid.pattern.rectangular", &p).is_err(), "{p}");
    }
    assert_eq!(s.model.state().bodies.len(), 1);
    // `null` names none.
    let p = json!({"occurrences": null, "components": ["Bracket"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 40});
    assert!(s.execute("solid.pattern.rectangular", &p).is_ok(), "{p}");
    // A placement shown moved and not captured yet is refused, as a body picked there is: the
    // pattern goes by where the design places it, not where it is shown.
    let mut moved = solidcraft_doc::IDENTITY;
    moved[3] = [0.0, 0.0, 25.0, 1.0];
    s.pending_moves.insert(second, moved);
    let count = s.doc.occurrences.len();
    let p = json!({"occurrences": [[second]], "dir1": [0, 1, 0], "count1": 2, "spacing1": 40});
    let error = s.execute("solid.pattern.rectangular", &p).unwrap_err().to_string();
    assert!(error.contains("not captured yet"), "{error}");
    assert_eq!(s.doc.occurrences.len(), count, "nothing placed");
}

/// A part placed `paths` times, each placement listed as an occurrence path to pattern.
fn placements_to_pattern(s: &mut Session, paths: usize) -> Vec<Value> {
    let c = run(s, "component.create", json!({"name": "Bracket"}));
    run(s, "component.activate", json!({"component": 0}));
    let mut list = vec![json!([c["occurrence"]])];
    for k in 1..paths {
        list.push(json!([run(s, "occurrence.copy", json!({"component": c["component"], "translate": [0, 0, 50 * k]}))["occurrence"]]));
    }
    list
}

/// A pattern of picked placements asking for more copies than a design holds (11 placements,
/// 10,000 copies each) is refused before any is placed, as a pattern of components is: before,
/// each copy was placed with a look through the whole design, and the refusal came after the
/// hundred-thousandth, minutes later. Copies within the most are placed with a look at the design
/// once, and named as before.
#[test]
fn a_pattern_of_placements_past_the_most_a_design_holds_is_refused_before_placing() {
    let mut s = Session::default();
    let list = placements_to_pattern(&mut s, 11);
    let started = std::time::Instant::now();
    let p = json!({"occurrences": list, "dir1": [0, 1, 0], "count1": 10_000, "spacing1": 40});
    let error = s.execute("solid.pattern.rectangular", &p).unwrap_err().to_string();
    assert!(error.contains("too many occurrences"), "{error}");
    assert_eq!(s.doc.occurrences.len(), 11, "nothing placed");
    // On the code before, this took 171 s on an M-series Mac.
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
    // Within the most: three placements, 10,000 copies each, placed beside each in turn.
    let mut s = Session::default();
    let list = placements_to_pattern(&mut s, 3);
    let r = run(&mut s, "solid.pattern.rectangular", json!({"occurrences": list, "dir1": [0, 1, 0], "count1": 10_000, "spacing1": 40}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(3 * 9_999));
    assert_eq!(s.doc.occurrences.len(), 3 + 3 * 9_999);
    let names: Vec<&str> = s.doc.occurrences.iter().map(|o| o.name.as_str()).collect();
    assert_eq!((names.first(), names.get(3), names.last()), (Some(&"Bracket:1"), Some(&"Bracket:4"), Some(&"Bracket:30000")));
    let last = s.doc.occurrences.last().map(|o| o.transform[3]).unwrap();
    assert!(last.iter().zip([0.0, 40.0 * 9_999.0, 100.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{last:?}");
}

/// The box of `body` as the world shows it.
fn world_bounds(s: &Session, body: &str) -> (cad_values::Vec3, cad_values::Vec3) {
    let b = s.world_state().unwrap().body(body).unwrap_or_else(|| panic!("no body `{body}`")).mesh().bounds();
    (b.min, b.max)
}

/// A part "Arm" holding "ArmBody", placed twice (turned and moved, then a further instance
/// above it), with the design itself active: the further instance's world name.
fn arm_placed_twice(s: &mut Session) -> String {
    let c = run(s, "component.create", json!({"name": "Arm", "grounded": false}));
    run(s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 4, "height": 6, "body_name": "ArmBody"}));
    run(s, "component.activate", json!({"component": 0}));
    run(s, "occurrence.move", json!({"occurrence": c["occurrence"], "axis": [1, 0, 0], "angle": "90 deg", "translate": [30, 50, 0]}));
    run(s, "occurrence.copy", json!({"component": c["component"], "translate": [0, 0, 40]}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    names.into_iter().find(|n| n.starts_with("ArmBody") && n != "ArmBody").unwrap_or_else(|| panic!("no further instance"))
}

/// A body pattern of every body an assembly shows, picked as the Browser names them: a body of a
/// part placed twice is copied where each placement shows it. Before, the world name of the
/// second placement was "no body", and the whole pattern was refused.
#[test]
fn a_pattern_copies_each_placement_of_a_part_where_it_is_shown() {
    let mut s = Session::default();
    let instance = arm_placed_twice(&mut s);
    let r = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["ArmBody", instance], "dir1": [1, 0, 0], "count1": 2, "spacing1": 100}));
    let pattern = s.doc.features.last().unwrap().id;
    let copies: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == pattern).map(|b| b.name.clone()).collect();
    assert_eq!(copies.len(), 2, "{r}");
    let shifted = |(lo, hi): (cad_values::Vec3, cad_values::Vec3)| {
        let d = cad_values::Vec3::new(100.0, 0.0, 0.0);
        (lo + d, hi + d)
    };
    let close = |a: (cad_values::Vec3, cad_values::Vec3), b: (cad_values::Vec3, cad_values::Vec3)| a.0.dist(b.0) < 1e-6 && a.1.dist(b.1) < 1e-6;
    let wanted = [shifted(world_bounds(&s, "ArmBody")), shifted(world_bounds(&s, &instance))];
    for (copy, want) in copies.iter().zip(wanted) {
        assert!(close(world_bounds(&s, copy), want), "{copy}: {:?}, want {want:?}", world_bounds(&s, copy));
    }
    // It reads back the same from a saved design.
    let t = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for (copy, want) in copies.iter().zip(wanted) {
        assert!(close(world_bounds(&t, copy), want), "{copy} after reopening");
    }
}

/// A body the pattern cannot copy any more (here: the placement it was picked at is gone) is left
/// out with a warning, and every other body is still copied. Before, one such body failed the
/// whole pattern.
#[test]
fn a_pattern_leaves_out_a_body_it_cannot_copy_and_copies_the_rest() {
    let mut s = Session::default();
    let instance = arm_placed_twice(&mut s);
    run(&mut s, "solid.box", json!({"corner": [0, -50, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["ArmBody", instance, "Block"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100}));
    let pattern = s.doc.features.last().unwrap().id;
    if let Some(f) = Arc::make_mut(&mut s.doc).feature_mut(pattern)
        && let solidcraft_doc::FeatureKind::Pattern { placements, .. } = &mut f.kind
    {
        assert_eq!(placements.len(), 3, "{placements:?}");
        // The further instance's placement, as if its occurrence were deleted since.
        if let Some(path) = placements.get_mut(1) {
            *path = vec![u64::MAX];
        }
    }
    s.refresh();
    let result = s.model.result(pattern).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    let warning = result.warning.clone().unwrap_or_default();
    assert!(warning.contains("1 of the bodies could not be copied") && warning.contains("ArmBody"), "{warning}");
    let copies = s.model.state().bodies.iter().filter(|b| b.feature == pattern).count();
    assert_eq!(copies, 4, "two copies each of ArmBody and Block");
}

/// While a pattern leaves a body out, the names stored for that body's copies stay in their
/// places: once the body is back, every copy has the name it had before. Before, the names of
/// the copies made were stored one after another, so the body's copies took another body's
/// names when it came back, and that body's copies had new ones.
#[test]
fn a_pattern_keeps_the_names_of_a_left_out_bodys_copies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "A"}));
    let a = s.doc.features.last().unwrap().id;
    run(&mut s, "solid.box", json!({"corner": [0, 50, 0], "length": 5, "width": 5, "height": 5, "body_name": "B"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["A", "B"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    let pattern = s.doc.features.last().unwrap().id;
    // Each copy's name with where it is (its box's lowest corner, rounded).
    let copies = |s: &Session| -> Vec<(String, (i64, i64))> {
        let mut copies: Vec<(String, (i64, i64))> = s
            .model
            .state()
            .bodies
            .iter()
            .filter(|b| b.feature == pattern)
            .map(|b| {
                let lo = b.mesh().bounds().min;
                (b.name.clone(), (lo.x.round() as i64, lo.y.round() as i64))
            })
            .collect();
        copies.sort();
        copies
    };
    let before = copies(&s);
    assert_eq!(before.len(), 4, "{before:?}");
    run(&mut s, "timeline.suppress", json!({"feature": a, "suppressed": true}));
    let result = s.model.result(pattern).unwrap();
    assert!(result.error.is_none() && result.warning.as_deref().is_some_and(|w| w.contains("A")), "{result:?}");
    let b_copies: Vec<_> = before.iter().filter(|(_, (_, y))| *y == 50).cloned().collect();
    assert_eq!(copies(&s), b_copies, "B's copies keep their names while A is left out");
    run(&mut s, "timeline.suppress", json!({"feature": a, "suppressed": false}));
    assert_eq!(copies(&s), before, "every copy has its name back");
}

#[cfg(feature = "solidcore")]
/// Placing a part many times moves none of its bodies' records: the placed world keeps each
/// part's record with each placement's motion, and a placement's record is moved only when its
/// own exact geometry is needed. Every placement of a large assembly placed a hundred times was
/// moved as it was placed, tens of gigabytes.
#[test]
fn placing_a_part_many_times_moves_no_record_until_one_is_needed() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    for k in 0..3 {
        run(&mut s, "solid.cylinder", json!({"base": [12 * k, 0, 0], "radius": 5, "height": 20, "body_name": format!("B{k}")}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    for k in 1..=10 {
        run(&mut s, "occurrence.copy", json!({"component": c["component"], "translate": [0, 40 * k, 0]}));
    }
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 3 * 11);
    // Their shapes are drawn, named and framed from the part's: meshes, face counts, outlines,
    // whether they are closed (the viewport asks every frame it builds).
    for b in &world.bodies {
        let _ = (b.body.face_count(), b.mesh_in_place(), b.outline_bounds(), b.is_closed());
    }
    assert!(world.bodies.iter().all(|b| !b.body.lazy_move_made()), "no placement's record moved to place or draw it");
    // A measure of one placement needs its own geometry: that one is moved, once.
    let placed = world.bodies.iter().find(|b| b.placed_definition().is_some()).unwrap();
    let _ = placed.body.record();
    assert!(placed.body.lazy_move_made());
}

/// Review of #18732: a per-edge fillet whose picks include a smooth edge (dropped, with a note)
/// copies each remaining edge at its own radius. A 60 x 40 x 30 block, its top front edge rounded
/// r 5 first; then a per-edge fillet of that round's lower tangent edge (smooth, dropped) at 1 and
/// the bottom front edge at 2, mirrored onto the bottom back edge. Each round of radius r on a
/// 90 deg edge of length L removes (1 - pi/4) r^2 L: 72000 - 60 (1 - pi/4) (25 + 4 + 4). Copying
/// each edge at its position among the picks gave the copy the dropped pick's radius, 1.
#[test]
fn a_mirror_of_a_per_edge_fillet_with_a_dropped_smooth_pick_keeps_each_edges_radius() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"body": "Box", "edges": [[30, 0, 30]], "radius": 5}));
    run(
        &mut s,
        "solid.fillet",
        json!({"body": "Box", "edges": [[30, 0, 25], [30, 0, 0]], "radius": 1, "edge_radii": [1, 2], "tangent_chain": false, "name": "Each"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Each"], "plane": {"origin": [0, 20, 0], "normal": [0, 1, 0]}}));
    let v = volume(&mut s);
    assert!((v - 71575.08836352694).abs() < 1e-6 * v, "{v}");
}

// The test below and its helpers are kaievns's, from their branch for #19451 (review of #20119):
// a root mirror of a mirror made in a placed part, which main gets right and a first version of
// #20119 broke.

/// A body's volume, its face count and the ends of its pockets (planar faces square to Z under
/// 1000 mm²) as (area, centroid) where it is shown, in x order.
fn pockets(s: &mut Session, body: &str) -> (f64, usize, Vec<(f64, [f64; 3])>) {
    let v = s.model.state().body(body).map_or(f64::NAN, |b| b.measure().unwrap().volume);
    let r = run(s, "model.faces", json!({"body": body}));
    let faces = r["faces"].as_array().unwrap();
    let mut ends: Vec<(f64, [f64; 3])> = faces
        .iter()
        .filter(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z.abs() > 0.999) && f["area"].as_f64().is_some_and(|a| a < 1000.0))
        .map(|f| (f["area"].as_f64().unwrap(), std::array::from_fn(|i| f["centroid"][i].as_f64().unwrap())))
        .collect();
    ends.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
    (v, faces.len(), ends)
}

/// What a 2 mm round takes off an upright 10 mm edge of a box.
const ROUND: f64 = (4.0 - PI) * 10.0;

/// Part, placed turned 180° about Z and lifted 20, and in it Base, 40 × 40 × 10 at x −10..30,
/// y −20..20, z 0..10, with Boss, a join of x 20..26, y 5..10 on its top, 5 high, and Round, a 2 mm
/// round of its upright edge at x 30, y 20. Where it is shown, Base is at x −30..10, y −20..20,
/// z 20..30.
fn part_with_a_boss_and_a_round() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-10, -20, 0], "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "BossSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 5], "p1": [26, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join", "targets": ["Base"], "name": "Boss"}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 20, 5]], "radius": 2, "name": "Round"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let turn = json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "180 deg", "origin": [0, 0, 0], "translate": [0, 0, 20]});
    run(&mut s, "occurrence.move", turn);
    run(&mut s, "component.capture_position", json!({}));
    s
}

/// The (x, y) of the axes of `body`'s rounds of `radius` where they are shown, in x then y order
/// (to the micrometre).
fn round_axes(s: &mut Session, body: &str, radius: f64) -> Vec<[f64; 2]> {
    let r = run(s, "model.faces", json!({"body": body}));
    let mut axes: Vec<[f64; 2]> = r["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["cylinder"]["radius"].as_f64().is_some_and(|r| (r - radius).abs() < 1e-9))
        .map(|f| [f["cylinder"]["origin"][0].as_f64().unwrap(), f["cylinder"]["origin"][1].as_f64().unwrap()])
        .collect();
    axes.sort_by_key(micrometres);
    axes
}

/// (x, y) to the micrometre, to sort points that rounding leaves a hair apart.
fn micrometres(p: &[f64; 2]) -> (i64, i64) {
    ((p[0] * 1e3).round() as i64, (p[1] * 1e3).round() as i64)
}

fn near2(p: [f64; 2], q: [f64; 2]) -> bool {
    (p[0] - q[0]).det_hypot(p[1] - q[1]) < 1e-6
}

/// The centroids (x, y) of the ends of `body`'s pockets at height `z` ([`pockets`]), in x then
/// y order.
fn pocket_ends_at(s: &mut Session, body: &str, z: f64) -> Vec<[f64; 2]> {
    let mut at: Vec<[f64; 2]> = pockets(s, body).2.iter().filter(|(_, c)| (c[2] - z).abs() < 1e-6).map(|(_, c)| [c[0], c[1]]).collect();
    at.sort_by_key(micrometres);
    at
}

/// #19451 review: a root mirror across XZ of a mirror made in the part copies that mirror's copies
/// at their world images, as main does: the inner mirror's copies are placed through the part's
/// frame already. A third boss at x 0..6, y 5..10, its top at x 3, y 7.5, and a third round about
/// x 8, y 18.
#[test]
fn a_root_mirror_of_a_mirror_in_a_turned_part_copies_its_copies_at_their_world_images() {
    let mut s = part_with_a_boss_and_a_round();
    run(&mut s, "component.activate", json!({"component": "Part"}));
    let plane = json!({"origin": [-10, 0, 0], "normal": [1, 0, 0]});
    run(&mut s, "solid.mirror", json!({"features": ["Boss", "Round"], "plane": plane, "name": "PartMirror"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(&mut s, "solid.mirror", json!({"features": ["PartMirror"], "plane": "XZ"}));
    assert!(r["warning"].is_null(), "{r}");
    let v = pockets(&mut s, "Base").0;
    let tops = pocket_ends_at(&mut s, "Base", 35.0);
    let axes = round_axes(&mut s, "Base", 2.0);
    assert!(rel(v, 16000.0 + 3.0 * 150.0 - 3.0 * ROUND) < 1e-9, "{v}");
    let want = [[-23.0, -7.5], [3.0, -7.5], [3.0, 7.5]];
    assert!(tops.len() == 3 && tops.iter().zip(want).all(|(a, w)| near2(*a, w)), "{tops:?}");
    let want = [[-28.0, -18.0], [8.0, -18.0], [8.0, 18.0]];
    assert!(axes.len() == 3 && axes.iter().zip(want).all(|(a, w)| near2(*a, w)), "{axes:?}");
}

#[cfg(feature = "solidcore")]
/// #14407: copies of a split pipe surface (2 faces, 6 edges) showed 1 face and 2 edges, their split
/// lines dropped by the move.
#[test]
fn a_body_pattern_of_a_split_surface_copies_its_split_faces() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 12.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Round", "distance": "20 mm", "name": "Pipe", "body_name": "Pipe"}));
    run(&mut s, "solid.split_face", json!({"body": "Pipe", "faces": [[42.5, 0, 10]], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Pipe"], "axis": "Z", "count": 3}));
    let st = s.model.state();
    let shown: Vec<(String, usize, usize)> = st
        .bodies
        .iter()
        .map(|b| {
            let t = solidcraft_kernel::merged_topology(&b.body).unwrap();
            (b.name.clone(), t.faces, t.edges)
        })
        .collect();
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert!(shown.iter().all(|(_, faces, edges)| (*faces, *edges) == (2, 6)), "{shown:?}");
}

fn skip_api_rig(level: crate::schema::ParamCheck) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":120,"width":120,"height":8,"body_name":"Plate"}));
    run(&mut s, "solid.hole", json!({"position":[40,40,8],"diameter":8,"depth":8,"name":"Seed"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Guide"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[0,100]]}));
    run(&mut s, "sketch.finish", json!({}));
    s.param_check = level;
    s
}

#[test]
fn rectangular_pattern_skip_uses_the_second_directions_computed_extent_count() {
    let mut s = skip_api_rig(crate::schema::ParamCheck::Strict);
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({
            "features": ["Seed"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15,
            "dir2": [0, 1, 0], "distance2": "spacing_extent", "spacing2": 20,
            "extent2": 35, "copy_at_end2": true, "skip": [4]
        }),
    );
    let expected = [(40, 40), (40, 60), (40, 75), (55, 60), (55, 75)].into_iter().collect();
    assert_eq!(pattern_hole_centres(&s), expected);
}

fn skip_api_patterns() -> [(&'static str, Value, &'static str); 3] {
    [
        ("solid.pattern.rectangular", json!({"features":["Seed"],"dir1":[1,0,0],"count1":4,"spacing1":20}), "count1"),
        ("solid.pattern.circular", json!({"features":["Seed"],"axis":{"origin":[40,30,0],"dir":[0,0,1]},"count":4}), "count"),
        ("solid.pattern.path", json!({"features":["Seed"],"path_sketch":"Guide","path":["l1"],"count":4,"spacing":20}), "count"),
    ]
}

#[test]
fn every_pattern_refuses_new_invalid_skip_selectors_in_off_and_strict_without_mutation() {
    use crate::schema::ParamCheck;
    for (command, base, _) in skip_api_patterns() {
        let mut messages = Vec::new();
        for level in [ParamCheck::Off, ParamCheck::Strict] {
            let mut s = skip_api_rig(level);
            let unrelated = s.doc.find_feature("Guide").unwrap().id;
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let variants = [
                json!({"skip":[1]}),
                json!({"skip":[5]}),
                json!({"skip":[[[0,8,0]]]}),
                json!({"skip_members":[[1,"Seed",0]]}),
                json!({"skip_members":[[5,"Seed",0]]}),
                json!({"skip_members":[[2,"Missing",0]]}),
                json!({"skip_members":[[2,unrelated,0]]}),
                json!({"skip_members":[[2,"Seed",99]]}),
                json!({"skip_members":[[2,0,0]]}),
                json!({"skip_members":[[2,"Seed",{"type":"sketch_point","sketch":unrelated,"point":"absent"}]]}),
            ];
            let mut errors = Vec::new();
            for changes in variants {
                let mut params = base.clone();
                params.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
                errors.push(s.execute(command, &params).expect_err(&format!("{command}: {params}")).to_string());
                assert_eq!(s.doc.to_json(), before, "{command}: {params}");
                assert_eq!(s.undo.len(), undo, "failed skip must not add an undo step");
            }
            messages.push(errors);
        }
        assert_eq!(messages[0], messages[1], "{command}: strict and handler refusals must agree");
    }
}

#[test]
fn every_pattern_resolves_skip_source_names_and_keeps_groups_through_undo_and_redo() {
    use crate::schema::ParamCheck;
    for (command, base, _) in skip_api_patterns() {
        let mut s = skip_api_rig(ParamCheck::Strict);
        let source = s.doc.find_feature("Seed").unwrap().id;
        let mut params = base.clone();
        params["skip"] = json!([2]);
        params["skip_members"] = json!([[3, "Seed", 0]]);
        let id = run(&mut s, command, params)["feature"].as_u64().unwrap();
        let feature = s.doc.feature(id).unwrap();
        let solidcraft_doc::FeatureKind::Pattern { pattern, .. } = &feature.kind else { panic!() };
        assert!(matches!(pattern.skips(), [solidcraft_doc::PatternAddress::Steps(_)]));
        let saved = serde_json::to_value(&feature.kind).unwrap();
        assert!(saved["pattern"]["skip_members"][0][0].is_array(), "authored instance numbers are pinned before saving");
        assert_eq!(saved["pattern"]["skip_members"][0][1], json!(source));
        assert_eq!(saved["pattern"]["skip_members"][0][2], json!({"type":"single"}));
        let skipped = s.doc.to_json();
        run(&mut s, "timeline.edit", json!({"feature":id,"set":{"pattern":{"skip":[],"skip_members":[]}}}));
        let restored = s.doc.to_json();
        assert_ne!(skipped, restored);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), skipped, "{command}: undo retains canonical exclusions");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), restored, "{command}: redo restores every copy");
    }
}

#[test]
fn every_pattern_preserves_exact_dormant_exclusions_on_edit_and_redefine_but_refuses_new_ones() {
    use crate::schema::ParamCheck;
    for (command, base, count) in skip_api_patterns() {
        for level in [ParamCheck::Off, ParamCheck::Strict] {
            let mut s = skip_api_rig(level);
            let mut params = base.clone();
            params["skip"] = json!([4]);
            params["skip_members"] = json!([[3, "Seed", 0]]);
            let id = run(&mut s, command, params)["feature"].as_u64().unwrap();
            let original = serde_json::to_value(&s.doc.feature(id).unwrap().kind).unwrap();
            let groups = original["pattern"]["skip"].clone();
            let members = original["pattern"]["skip_members"].clone();
            run(&mut s, "timeline.edit", json!({"feature":id,"set":{"pattern":{(count):"2"}}}));
            let shrunk = serde_json::to_value(&s.doc.feature(id).unwrap().kind).unwrap();
            assert_eq!(shrunk["pattern"]["skip"], groups, "{command}");
            assert_eq!(shrunk["pattern"]["skip_members"], members, "{command}");
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let mut new = base.clone();
            new[count] = json!(2);
            new["skip"] = groups.clone();
            new["skip_members"] = members.clone();
            assert!(s.execute(command, &new).is_err(), "new patterns cannot manufacture dormant exclusions");
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), undo);
            run(&mut s, "timeline.redefine", json!({"feature":id,"command":command,"params":new}));
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let mut forged = groups.clone();
            forged.as_array_mut().unwrap().push(json!([[0, 9, 0]]));
            assert!(s.execute("timeline.edit", &json!({"feature":id,"set":{"pattern":{"skip":forged}}})).is_err());
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), undo);
            for selector in [json!([[2, "Guide", 0]]), json!([[2, "Seed", 99]]), json!([[2,"Seed",{"type":"single","extra":true}]])] {
                assert!(s.execute("timeline.edit", &json!({"feature":id,"set":{"pattern":{"skip_members":selector}}})).is_err());
                assert_eq!(s.doc.to_json(), before);
                assert_eq!(s.undo.len(), undo);
            }
            let mut invalid = base.clone();
            invalid[count] = json!(2);
            invalid["skip"] = json!([99]);
            assert!(s.execute("timeline.redefine", &json!({"feature":id,"command":command,"params":invalid})).is_err());
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), undo);
            run(&mut s, "timeline.edit", json!({"feature":id,"set":{"pattern":{(count):"4"}}}));
            let restored = serde_json::to_value(&s.doc.feature(id).unwrap().kind).unwrap();
            assert_eq!(restored["pattern"]["skip"], groups);
            assert_eq!(restored["pattern"]["skip_members"], members);
        }
    }
}

#[test]
fn a_skipped_sketch_point_keeps_its_identity_when_an_earlier_point_is_deleted_and_restored() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":90,"height":8,"body_name":"Plate"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,8],"x_dir":[1,0,0],"y_dir":[0,1,0]},"name":"Pts"}));
    run(&mut s, "sketch.point", json!({"point":[30,20],"id":"a"}));
    run(&mut s, "sketch.point", json!({"point":[70,20],"id":"b"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch":"Pts","points":["a","b"],"diameter":8,"depth":8,"name":"Pair"}));
    let id =
        run(&mut s, "solid.pattern.rectangular", json!({"features":["Pair"],"dir1":[0,1,0],"count1":3,"spacing1":20,"skip_members":[[2,"Pair",1]]}))
            ["feature"]
            .as_u64()
            .unwrap();
    let stored = serde_json::to_value(&s.doc.feature(id).unwrap().kind).unwrap()["pattern"]["skip_members"].clone();
    assert_eq!(pattern_hole_centres(&s), [(30, 20), (30, 40), (30, 60), (70, 20), (70, 60)].into_iter().collect());
    run(&mut s, "sketch.edit", json!({"sketch":"Pts"}));
    run(&mut s, "sketch.delete", json!({"entities":["a"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(pattern_hole_centres(&s), [(70, 20), (70, 60)].into_iter().collect());
    assert_eq!(serde_json::to_value(&s.doc.feature(id).unwrap().kind).unwrap()["pattern"]["skip_members"], stored);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(pattern_hole_centres(&s), [(30, 20), (30, 40), (30, 60), (70, 20), (70, 60)].into_iter().collect());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(pattern_hole_centres(&s), [(70, 20), (70, 60)].into_iter().collect());
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(pattern_hole_centres(&reopened), pattern_hole_centres(&s));
}

#[test]
fn a_skipped_body_follows_its_name_through_source_reorder_rename_undo_and_save() {
    let mut s = Session::default();
    for (name, x) in [("A", 5), ("B", 15)] {
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"center":[x,0,0],"body_name":name}));
    }
    let id = run(&mut s, "solid.pattern.rectangular", json!({"bodies":["A","B"],"dir1":[1,0,0],"count1":3,"spacing1":40,"skip_members":[[2,0,0]]}))["feature"].as_u64().unwrap();
    let centers = |s: &Session| {
        let mut xs = s.model.state().bodies.iter().map(|body| body.body.exact_bounds().unwrap().center().x.round() as i64).collect::<Vec<_>>();
        xs.sort_unstable();
        xs
    };
    let expected = [5, 15, 55, 85, 95];
    assert_eq!(centers(&s), expected);
    run(&mut s, "timeline.edit", json!({"feature":id,"set":{"bodies":["B","A"]}}));
    assert_eq!(centers(&s), expected, "reordering the sources must not skip B in place of A");
    run(&mut s, "body.rename", json!({"body":"A","name":"Renamed"}));
    assert_eq!(centers(&s), expected);
    let stored = serde_json::to_value(&s.doc.feature(id).unwrap().kind).unwrap();
    assert_eq!(stored["pattern"]["skip_members"][0][2]["body"], json!("Renamed"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(centers(&s), expected);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(centers(&s), expected);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(centers(&s), expected);
    run(&mut s, "edit.redo", json!({}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(centers(&reopened), expected);
}

#[test]
fn a_skipped_profile_keeps_its_curves_when_an_earlier_profile_is_deleted_and_undone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":90,"height":8,"body_name":"Plate"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Profiles"}));
    run(&mut s, "sketch.circle.center", json!({"center":[30,20],"radius":4,"id":"a"}));
    run(&mut s, "sketch.circle.center", json!({"center":[70,20],"radius":4,"id":"b"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Profiles","distance":8,"operation":"cut","name":"Pair"}));
    let params = json!({"features":["Pair"],"dir1":[0,1,0],"count1":3,"spacing1":20});
    let skipped = s
        .pattern_markers("solid.pattern.rectangular", &params)
        .unwrap()
        .into_iter()
        .find(|marker| marker.slot == 2 && marker.positions.iter().any(|at| (at.x - 70.0).abs() < 1e-6))
        .unwrap();
    let mut params = params;
    params["skip_members"] = json!([skipped.member]);
    run(&mut s, "solid.pattern.rectangular", params);
    let expected = [(30, 20), (30, 40), (30, 60), (70, 20), (70, 60)].into_iter().collect();
    assert_eq!(pattern_hole_centres(&s), expected);
    run(&mut s, "sketch.edit", json!({"sketch":"Profiles"}));
    run(&mut s, "sketch.delete", json!({"entities":["a"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(pattern_hole_centres(&s), [(70, 20), (70, 60)].into_iter().collect());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(pattern_hole_centres(&s), expected);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(pattern_hole_centres(&s), [(70, 20), (70, 60)].into_iter().collect());
}

#[test]
fn single_source_pattern_copy_names_survive_quantity_shrink_and_reopen() {
    for (key, seed) in [("bodies", "Seed body"), ("features", "Seed feature")] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"n","expression":"4","unit":""}));
        run(
            &mut s,
            "solid.box",
            json!({"length":4,"width":4,"height":4,"corner":[0,0,0],"operation":"new","name":"Seed feature","body_name":"Seed body"}),
        );
        let mut params = json!({"dir1":[1,0,0],"count1":"n","spacing1":20,"body_names":["Copy2","Custom3","Custom4"]});
        params[key] = json!([seed]);
        let id = run(&mut s, "solid.pattern.rectangular", params)["feature"].as_u64().unwrap();
        let copies = |s: &Session| {
            let mut made = s
                .model
                .state()
                .bodies
                .iter()
                .filter(|body| body.feature == id)
                .map(|body| (body.name.clone(), body.body.exact_bounds().unwrap().center().x.round() as i64))
                .collect::<Vec<_>>();
            made.sort_by_key(|(_, center)| *center);
            made
        };
        let expected = vec![("Copy2".to_owned(), 22), ("Custom3".to_owned(), 42), ("Custom4".to_owned(), 62)];
        assert_eq!(copies(&s), expected, "{key}");
        run(&mut s, "parameters.change", json!({"name":"n","expression":"2"}));
        assert_eq!(copies(&s), expected[..1], "{key}: only the first copy is in range");
        assert_eq!(s.doc.feature(id).unwrap().body_names, ["Copy2", "Custom3", "Custom4"], "{key}: absent copies keep their stored names");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(copies(&reopened), expected[..1]);
        run(&mut reopened, "parameters.change", json!({"name":"n","expression":"4"}));
        assert_eq!(copies(&reopened), expected, "{key}: the same names return at the same centres");
    }
}

#[test]
fn pattern_member_numbers_start_with_two_in_every_command() {
    for (command, params) in [
        ("solid.pattern.rectangular", json!({"features":["Seed"],"dir1":[1,0,0],"count1":2,"spacing1":30})),
        ("solid.pattern.circular", json!({"features":["Seed"],"axis":{"origin":[50,10,0],"dir":[0,0,1]},"count":2})),
        ("solid.pattern.path", json!({"features":["Seed"],"path_sketch":"Path","path":["l1"],"count":2,"spacing":30})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":100,"width":50,"height":8,"body_name":"Plate"}));
        let seed = run(&mut s, "solid.hole", json!({"position":[10,10,8],"diameter":8,"depth":8,"name":"Seed"}))["feature"].clone();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Path"}));
        run(&mut s, "sketch.line", json!({"points":[[10,10],[90,10]],"ids":["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let marker = s.pattern_markers(command, &params).unwrap();
        assert_eq!(marker.len(), 1, "{command}");
        assert_eq!(marker[0].slot, 2, "{command}: the first copy is instance 2");
        let mut invalid = params.clone();
        invalid["skip_members"] = json!([[1, seed, 0]]);
        let before = s.doc.to_json();
        assert!(s.execute(command, &invalid).is_err(), "{command}: the original cannot be skipped");
        assert_eq!(s.doc.to_json(), before);
        let mut selected = params;
        selected["skip_members"] = json!([[2, seed, 0]]);
        run(&mut s, command, selected);
        assert_eq!(pattern_hole_centres(&s), [(10, 10)].into_iter().collect(), "{command}");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(pattern_hole_centres(&reopened), [(10, 10)].into_iter().collect(), "{command}: reopened");
    }
}

/// The bodies of the design, by name.
fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

/// A gear made of one sector (#21625): with Join, a circular pattern of a body that crosses the
/// axis is one body at any count, and the count can change without a Combine to keep up. Without
/// it each copy is a body of its own, as before. Copies that touch nothing stay apart; bodies the
/// pattern doesn't copy are left alone; and the choice is saved with the design.
#[test]
fn a_patterns_join_makes_one_body_of_the_copies_that_touch() {
    let sector = |s: &mut Session| {
        run(s, "parameters.add", json!({"name": "teeth", "expression": "6", "unit": "none"}));
        run(s, "solid.box", json!({"corner": [0, -2, 0], "length": 20, "width": 4, "height": 5, "body_name": "Tooth", "name": "ToothBox"}));
        run(s, "solid.box", json!({"corner": [50, 50, 0], "length": 5, "width": 5, "height": 5, "body_name": "Other"}));
    };
    let one = {
        let mut s = Session::default();
        sector(&mut s);
        volume(&mut s)
    };
    // Off, as before: a body per copy.
    let mut s = Session::default();
    sector(&mut s);
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Tooth"], "axis": "Z", "count": "teeth"}));
    assert_eq!(body_names(&s).len(), 7, "{:?}", body_names(&s));
    // On: the six overlapping teeth are one body, under the source's name; Other is left alone.
    for (what, from) in [("bodies", json!({"bodies": ["Tooth"]})), ("features", json!({"features": ["ToothBox"]}))] {
        let mut s = Session::default();
        sector(&mut s);
        let mut p = json!({"axis": "Z", "count": "teeth", "join": true, "name": "Teeth"});
        if let (Some(p), Some(from)) = (p.as_object_mut(), from.as_object()) {
            p.extend(from.clone());
        }
        run(&mut s, "solid.pattern.circular", p);
        assert_eq!(body_names(&s), ["Tooth", "Other"], "{what}");
        let joined = volume(&mut s);
        assert!(joined > one && joined < 7.0 * one - 1.0, "{what}: the teeth overlap at the axis: {joined} vs {one} each");
        // More teeth: still one body, with no Combine to update.
        run(&mut s, "parameters.change", json!({"name": "teeth", "expression": "9"}));
        assert_eq!(body_names(&s), ["Tooth", "Other"], "{what}: nine teeth");
        // Saved and opened again.
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut reopened = Session::new(doc);
        reopened.refresh();
        assert_eq!(body_names(&reopened), ["Tooth", "Other"], "{what}: reopened");
    }
    // Turned on for a pattern made without it.
    let mut s = Session::default();
    sector(&mut s);
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Tooth"], "axis": "Z", "count": "teeth", "name": "Teeth"}));
    run(&mut s, "timeline.edit", json!({"feature": "Teeth", "set": {"join": true}}));
    assert_eq!(body_names(&s), ["Tooth", "Other"], "joined by an edit");
    // Teeth that don't reach the axis don't touch: each stays a body of its own.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [10, -2, 0], "length": 10, "width": 4, "height": 5, "body_name": "Tooth"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Tooth"], "axis": "Z", "count": 4, "join": true}));
    assert_eq!(body_names(&s).len(), 4, "{:?}", body_names(&s));
    // A rectangular pattern of overlapping slabs joins too.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 4, "height": 2, "body_name": "Slab"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Slab"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 8, "join": true}));
    assert_eq!(body_names(&s), ["Slab"]);
    // `join` must be a bool.
    let error = s.execute("solid.pattern.rectangular", &json!({"bodies": ["Slab"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 10, "join": "yes"}));
    assert!(error.is_err(), "{error:?}");
}

/// A pattern or mirror of a plate and a boss joined onto it: each copied boss joins its own copied
/// plate. Before, every copy of the boss was joined to the original plate, so a copy that didn't
/// touch it was left out (or floated as a body of its own) and the copied plate had no boss.
#[test]
fn a_copied_join_lands_on_the_copy_of_its_own_body() {
    let plate_and_boss = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
        run(
            s,
            "solid.box",
            json!({"corner": [4, 2, 5], "length": 4, "width": 4, "height": 3, "operation": "join", "targets": ["Plate"], "name": "Boss"}),
        );
    };
    let one = 20.0 * 10.0 * 5.0 + 4.0 * 4.0 * 3.0;
    let copies = [
        (
            "rectangular pattern",
            "solid.pattern.rectangular",
            json!({"features": ["PlateBox", "Boss"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40}),
        ),
        ("mirror", "solid.mirror", json!({"features": ["PlateBox", "Boss"], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}})),
    ];
    for (what, id, params) in copies {
        let mut s = Session::default();
        plate_and_boss(&mut s);
        run(&mut s, id, params);
        let names = body_names(&s);
        let want = if id == "solid.mirror" { 2 } else { 3 };
        assert_eq!(names.len(), want, "{what}: a body per plate, no loose boss: {names:?}");
        for name in &names {
            let v = s.model.state().bodies.iter().find(|b| &b.name == name).and_then(|b| solidcraft_kernel::measure(&b.body).ok()).map(|m| m.volume);
            assert!(v.is_some_and(|v| rel(v, one) < 1e-6), "{what}: {name} is a plate with its boss: {v:?} vs {one}");
        }
    }
}

/// Regression (#21548): deleting sibling occurrences of a component whose body was patterned and
/// then mirrored must not break the mirror when `mirror_copy_frame` migrates the pattern copy
/// between the root and the now-single-placed component (and adding a sibling occurrence back
/// must not break it in the reverse direction either).
#[test]
fn deleting_or_adding_sibling_occurrences_keeps_mirror_of_pattern_copy_working() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mirror-pattern-occ-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let plate_path = dir.join("plate.sc");

    let mut plate = Session::default();
    run(&mut plate, "solid.box", json!({"length": 10, "width": 10, "height": 2, "center": [0, 0, 1], "body_name": "P"}));
    run(&mut plate, "file.save", json!({"path": plate_path.to_string_lossy()}));

    // 1) Start with 3 occurrences of `P`, pattern body on occurrence #3, mirror both, then delete
    // the two unrelated sibling occurrences (count 3 -> 1) and verify dry_run + compute_all + geometry.
    let mut s = Session::default();
    let o1 = run(&mut s, "component.insert_design", json!({"path": plate_path.to_string_lossy()}))["occurrence"].as_u64().unwrap();
    let o2 =
        run(&mut s, "component.insert_design", json!({"path": plate_path.to_string_lossy(), "reuse": true, "translate": [20, 0, 0]}))["occurrence"]
            .as_u64()
            .unwrap();
    let o3 =
        run(&mut s, "component.insert_design", json!({"path": plate_path.to_string_lossy(), "reuse": true, "translate": [40, 0, 0]}))["occurrence"]
            .as_u64()
            .unwrap();

    let frames = s.doc.body_frames_with_source(&s.model.state());
    let third = frames.iter().find(|(_, _, _, path, _)| path == &vec![o3]).map(|(w, ..)| w.clone()).expect("third occurrence body");
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [third], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "name": "REP"}));
    let copy_name = s
        .model
        .state()
        .bodies
        .iter()
        .find(|b| s.doc.feature(b.feature).is_some_and(|f| f.name == "REP"))
        .map(|b| b.name.clone())
        .expect("pattern copy");
    run(&mut s, "solid.mirror", json!({"bodies": [third, copy_name], "plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}, "name": "SYM"}));

    let sym_bboxes = |s: &Session| -> Vec<([f64; 3], [f64; 3])> {
        let st = s.model.state();
        let mut out: Vec<_> = s
            .doc
            .body_frames_with_source(&st)
            .into_iter()
            .filter_map(|(_, own, _, _, m)| {
                let mb = st.body(&own)?;
                if !s.doc.feature(mb.feature).is_some_and(|f| f.name == "SYM") {
                    return None;
                }
                let placed = solidcraft_kernel::transform_matrix(&mb.body, m).ok()?;
                let bb = solidcraft_kernel::measure(&placed).ok()?.bbox;
                Some(([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z]))
            })
            .collect();
        out.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]).then(a.0[0].total_cmp(&b.0[0])));
        out
    };
    let before = sym_bboxes(&s);
    assert_eq!(before.len(), 2, "{before:?}");

    // Dry run must not predict SYM failing when deleting the two unrelated occurrences.
    let dry = run(&mut s, "selection.delete", json!({"occurrences": [o1, o2], "dry_run": true}));
    let would_fail: Vec<&str> = dry["would_fail"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(!would_fail.contains(&"SYM"), "dry_run must not fail SYM: {dry}");

    run(&mut s, "selection.delete", json!({"occurrences": [o1, o2]}));
    run(&mut s, "timeline.compute_all", json!({}));
    let sym_id = s.doc.features.iter().find(|f| f.name == "SYM").unwrap().id;
    assert_eq!(s.model.result(sym_id).and_then(|r| r.error.as_deref()), None, "SYM must stay healthy after deleting sibling occurrences");
    let after = sym_bboxes(&s);
    assert_eq!(after.len(), 2, "{after:?}");
    for (a, b) in before.iter().zip(&after) {
        for i in 0..3 {
            assert!((a.0[i] - b.0[i]).abs() < 1e-6 && (a.1[i] - b.1[i]).abs() < 1e-6, "before={a:?} after={b:?}");
        }
    }

    // Moving the remaining occurrence after downward migration must still invalidate SYM's pose
    // cache and move both mirrored copies across the z=10 mirror plane.
    run(&mut s, "occurrence.move", json!({"occurrence": o3, "translate": [0, 0, 2], "capture": true}));
    let moved = sym_bboxes(&s);
    assert_eq!(moved.len(), 2, "{moved:?}");
    for (a, b) in after.iter().zip(&moved) {
        assert!((b.0[0] - a.0[0]).abs() < 1e-6 && (b.0[1] - a.0[1]).abs() < 1e-6, "after={a:?} moved={b:?}");
        assert!((b.0[2] - (a.0[2] - 2.0)).abs() < 1e-6 && (b.1[2] - (a.1[2] - 2.0)).abs() < 1e-6, "after={a:?} moved={b:?}");
    }

    // 2) Reverse direction: start with 1 occurrence so REP puts the copy inside the component and
    // SYM stores `[[o1], [o1]]`, then insert a 2nd occurrence (count 1 -> 2) which migrates the
    // copy up to root; SYM must still evaluate cleanly with identical geometry.
    let mut s2 = Session::default();
    let r1 = run(&mut s2, "component.insert_design", json!({"path": plate_path.to_string_lossy(), "translate": [40, 0, 0]}))["occurrence"]
        .as_u64()
        .unwrap();
    let first = s2
        .doc
        .body_frames_with_source(&s2.model.state())
        .into_iter()
        .find(|(_, _, _, path, _)| path == &vec![r1])
        .map(|(w, ..)| w)
        .expect("single occurrence body");
    run(&mut s2, "solid.pattern.rectangular", json!({"bodies": [first], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "name": "REP"}));
    let copy2 = s2
        .model
        .state()
        .bodies
        .iter()
        .find(|b| s2.doc.feature(b.feature).is_some_and(|f| f.name == "REP"))
        .map(|b| b.name.clone())
        .expect("pattern copy");
    run(&mut s2, "solid.mirror", json!({"bodies": [first, copy2], "plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}, "name": "SYM"}));
    let sym2_id = s2.doc.features.iter().find(|f| f.name == "SYM").unwrap().id;
    let before2 = sym_bboxes(&s2);
    assert_eq!(before2.len(), 2, "{before2:?}");
    let _r2 =
        run(&mut s2, "component.insert_design", json!({"path": plate_path.to_string_lossy(), "reuse": true, "translate": [80, 0, 0]}))["occurrence"]
            .as_u64()
            .unwrap();
    run(&mut s2, "timeline.compute_all", json!({}));
    assert_eq!(s2.model.result(sym2_id).and_then(|r| r.error.as_deref()), None, "SYM must stay healthy after adding a 2nd occurrence");
    let after2 = sym_bboxes(&s2);
    assert_eq!(after2.len(), 2, "{after2:?}");
    for (a, b) in before2.iter().zip(&after2) {
        for i in 0..3 {
            assert!((a.0[i] - b.0[i]).abs() < 1e-6 && (a.1[i] - b.1[i]).abs() < 1e-6, "before2={a:?} after2={b:?}");
        }
    }

    // 3) Deleting the referenced occurrence itself (`o3`) still fails SYM as expected.
    run(&mut s, "selection.delete", json!({"occurrences": [o3]}));
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.result(sym_id).and_then(|r| r.error.as_deref()).is_some(), "deleting the referenced occurrence must still fail SYM");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pattern_and_mirror_copies_follow_seed_material_after_creation_and_respect_overrides() {
    let measured_material = |s: &mut Session, body: &str| -> String {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"].as_str() == Some(body))
            .and_then(|b| b["material"].as_str())
            .unwrap_or_default()
            .to_string()
    };

    // Case B: pattern created while seed is Default, then seed is assigned Steel.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Body1"}));
    let pat = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Body1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["Body1"], "material": "Steel"}));
    for body in ["Body1", "Body1 (2)", "Body1 (3)"] {
        assert_eq!(s.doc.body_material(body), "Steel", "{body}");
        assert!((s.doc.density(body) - 7.85).abs() < 1e-9, "{body}");
        assert_eq!(measured_material(&mut s, body), "Steel", "{body}");
    }
    assert_eq!(s.doc.body_look("Body1 (2)", pat), s.doc.material_look("Steel"));

    // Case C: timeline.edit re-sending `bodies: ["Body1"]` keeps Steel on every copy.
    run(&mut s, "timeline.edit", json!({"feature": pat, "set": {"bodies": ["Body1"]}}));
    for body in ["Body1 (2)", "Body1 (3)"] {
        assert_eq!(s.doc.body_material(body), "Steel", "{body}");
        assert_eq!(measured_material(&mut s, body), "Steel", "{body}");
    }

    // Explicit copy override takes precedence over seed material and survives seed changes.
    run(&mut s, "material.assign", json!({"bodies": ["Body1 (2)"], "material": "Brass"}));
    assert_eq!(s.doc.body_material("Body1 (2)"), "Brass");
    assert_eq!(s.doc.body_material("Body1 (3)"), "Steel");
    run(&mut s, "material.assign", json!({"bodies": ["Body1"], "material": "Aluminum"}));
    assert_eq!(s.doc.body_material("Body1"), "Aluminum");
    assert_eq!(s.doc.body_material("Body1 (2)"), "Brass");
    assert_eq!(s.doc.body_material("Body1 (3)"), "Aluminum");
    assert_eq!(measured_material(&mut s, "Body1 (2)"), "Brass");
    assert_eq!(measured_material(&mut s, "Body1 (3)"), "Aluminum");

    // Case G: editing spacing, direction, and count keeps overrides and gives new copies seed material.
    run(&mut s, "timeline.edit", json!({"feature": pat, "set": {"pattern.spacing1": 35, "pattern.dir1": [0, 1, 0], "pattern.count1": 4}}));
    assert_eq!(s.doc.body_material("Body1 (2)"), "Brass");
    for copy in ["Body1 (3)", "Body1 (4)"] {
        assert_eq!(s.doc.body_material(copy), "Aluminum", "{copy}");
        assert_eq!(measured_material(&mut s, copy), "Aluminum", "{copy}");
    }

    // Case G directly after Case B (unstyled existing copy + new copies on count/spacing edit).
    let mut g = Session::default();
    run(&mut g, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Plate"}));
    let pat_g = run(&mut g, "solid.pattern.rectangular", json!({"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut g, "material.assign", json!({"bodies": ["Plate"], "material": "Copper"}));
    run(&mut g, "timeline.edit", json!({"feature": pat_g, "set": {"pattern.spacing1": 30, "pattern.count1": 4}}));
    for copy in ["Plate (2)", "Plate (3)", "Plate (4)"] {
        assert_eq!(g.doc.body_material(copy), "Copper", "{copy}");
        assert_eq!(measured_material(&mut g, copy), "Copper", "{copy}");
    }

    // Parameter-driven count increase inherits seed material without any timeline.edit.
    let mut param = Session::default();
    run(&mut param, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
    run(&mut param, "solid.box", json!({"length": 8, "width": 8, "height": 8, "center": [0, 0, 4], "operation": "new", "body_name": "Block"}));
    run(&mut param, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 20}));
    run(&mut param, "material.assign", json!({"bodies": ["Block"], "material": "Titanium"}));
    run(&mut param, "parameters.change", json!({"name": "n", "expression": "4"}));
    for copy in ["Block (2)", "Block (3)", "Block (4)"] {
        assert_eq!(param.doc.body_material(copy), "Titanium", "{copy}");
        assert_eq!(measured_material(&mut param, copy), "Titanium", "{copy}");
    }
}

#[test]
fn pattern_edit_in_assembly_keeps_seed_materials_for_added_renamed_and_circular_copies() {
    let mut s = Session::default();
    let o1 = run(&mut s, "component.create", json!({"name": "PartA", "activate": true}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "PinA"}));
    run(&mut s, "material.assign", json!({"bodies": ["PinA"], "material": "Steel"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    let o2 = run(&mut s, "component.create", json!({"name": "PartB", "activate": true}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 30, 0], "operation": "new", "body_name": "PinB"}));
    run(&mut s, "material.assign", json!({"bodies": ["PinB"], "material": "Aluminum"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    let o3 = run(&mut s, "component.create", json!({"name": "PartC", "activate": true}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 60, 0], "operation": "new", "body_name": "PinC"}));
    run(&mut s, "material.assign", json!({"bodies": ["PinC"], "material": "Brass"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    // Case E: timeline.edit adding a new seed body with aligned bodies/placements/body_names.
    let rect = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["PinA"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["PinA (2)"], "material": "Copper"}));
    run(
        &mut s,
        "timeline.edit",
        json!({"feature": rect, "set": {"bodies": ["PinA", "PinB"], "placements": [[o1], [o2]], "body_names": ["PinA (2)", "PinB (2)"]}}),
    );
    assert_eq!(s.doc.body_material("PinA (2)"), "Copper", "existing explicit override survives adding a new seed body");
    assert_eq!(s.doc.body_material("PinB (2)"), "Aluminum", "added seed body's copy inherits its seed's material");
    let mass = run(&mut s, "assembly.mass_properties", json!({}));
    let mass_material = |body: &str| -> Option<String> {
        mass["occurrences"]
            .as_array()?
            .iter()
            .flat_map(|o| o["bodies"].as_array().into_iter().flatten())
            .find(|b| b["name"].as_str() == Some(body))
            .and_then(|b| b["material"].as_str())
            .map(str::to_string)
    };
    assert_eq!(mass_material("PinA (2)").as_deref(), Some("Copper"));
    assert_eq!(mass_material("PinB (2)").as_deref(), Some("Aluminum"));

    // Case F (part 1): timeline.edit adding a seed body while omitting body_names.
    run(&mut s, "timeline.edit", json!({"feature": rect, "set": {"bodies": ["PinA", "PinB", "PinC"], "placements": [[o1], [o2], [o3]]}}));
    assert_eq!(s.doc.body_material("PinA (2)"), "Copper");
    assert_eq!(s.doc.body_material("PinB (2)"), "Aluminum");
    assert_eq!(s.doc.body_material("PinC (2)"), "Brass");

    // Case F (part 2): timeline.edit renaming copies via body_names.
    run(&mut s, "timeline.edit", json!({"feature": rect, "set": {"body_names": ["CopyA", "CopyB", "CopyC"]}}));
    assert_eq!(s.doc.body_material("CopyA"), "Steel");
    assert_eq!(s.doc.body_material("CopyB"), "Aluminum");
    assert_eq!(s.doc.body_material("CopyC"), "Brass");

    // Circular pattern: timeline.edit adding a second seed body with aligned placements.
    let circ = run(
        &mut s,
        "solid.pattern.circular",
        json!({"bodies": ["PinA"], "axis": {"origin": [-30, 0, 0], "dir": [0, 0, 1]}, "count": 2, "angle": "90 deg"}),
    )["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "timeline.edit", json!({"feature": circ, "set": {"bodies": ["PinA", "PinB"], "placements": [[o1], [o2]]}}));
    let circ_copies: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == circ).map(|b| b.name.clone()).collect();
    assert_eq!(circ_copies.len(), 2, "{circ_copies:?}");
    assert_eq!(s.doc.body_material(&circ_copies[0]), "Steel");
    assert_eq!(s.doc.body_material(&circ_copies[1]), "Aluminum");
}

#[test]
fn nested_pattern_and_mirror_copies_inherit_seed_material_recursively() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "Seed"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 25}));
    let pat2 = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Seed (2)"], "axis": "Z", "count": 2, "angle": "180 deg"}));
    let nested_copy = pat2["created_bodies"][0].as_str().unwrap().to_string();
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": [nested_copy], "plane": {"origin": [0, 0, 30], "normal": [0, 0, 1]}}));
    let mirror_id = mirror["feature"].as_u64().unwrap();
    let mirrored_nested = mirror["created_bodies"][0].as_str().unwrap().to_string();

    // Assign Titanium to Seed AFTER all pattern and mirror features already exist.
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Titanium"}));
    for body in ["Seed", "Seed (2)", "Seed (3)", nested_copy.as_str(), mirrored_nested.as_str()] {
        assert_eq!(s.doc.body_material(body), "Titanium", "{body}");
    }

    // Overriding intermediate `Seed (2)` propagates to its downstream copies but not siblings/seed.
    run(&mut s, "material.assign", json!({"bodies": ["Seed (2)"], "material": "Brass"}));
    assert_eq!(s.doc.body_material("Seed"), "Titanium");
    assert_eq!(s.doc.body_material("Seed (3)"), "Titanium");
    assert_eq!(s.doc.body_material("Seed (2)"), "Brass");
    assert_eq!(s.doc.body_material(&nested_copy), "Brass");
    assert_eq!(s.doc.body_material(&mirrored_nested), "Brass");

    // Updating Seed afterwards updates Seed (3), while Seed (2) and its descendants keep Brass.
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Copper"}));
    assert_eq!(s.doc.body_material("Seed"), "Copper");
    assert_eq!(s.doc.body_material("Seed (3)"), "Copper");
    assert_eq!(s.doc.body_material("Seed (2)"), "Brass");
    assert_eq!(s.doc.body_material(&nested_copy), "Brass");
    assert_eq!(s.doc.body_material(&mirrored_nested), "Brass");

    // Editing Mirror via timeline.edit to add `Seed (3)` gives the new mirrored copy Copper.
    run(&mut s, "timeline.edit", json!({"feature": mirror_id, "set": {"bodies": [nested_copy, "Seed (3)"]}}));
    let mirrored: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == mirror_id).map(|b| b.name.clone()).collect();
    assert_eq!(mirrored.len(), 2, "{mirrored:?}");
    assert_eq!(s.doc.body_material(&mirrored[0]), "Brass");
    assert_eq!(s.doc.body_material(&mirrored[1]), "Copper");
}

#[test]
fn assigning_default_to_a_copy_overrides_seed_material_while_root_clears_entry() {
    let measured_material = |s: &mut Session, body: &str| -> String {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"].as_str() == Some(body))
            .and_then(|b| b["material"].as_str())
            .unwrap_or_default()
            .to_string()
    };

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Seed"}));
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Steel"}));
    let pat = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}))["feature"]
        .as_u64()
        .unwrap();
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": ["Seed (2)"], "plane": {"origin": [0, 30, 0], "normal": [0, 1, 0]}}));
    let mirrored = mirror["created_bodies"][0].as_str().unwrap().to_string();

    // Explicitly assigning Default to a copy keeps it (and its downstream copy) on Default
    // rather than falling back to the Steel seed.
    run(&mut s, "material.assign", json!({"bodies": ["Seed (2)"], "material": "Default"}));
    assert_eq!(s.doc.materials.get("Seed (2)").map(String::as_str), Some(solidcraft_doc::DEFAULT_MATERIAL));
    assert_eq!(s.doc.body_material("Seed (2)"), solidcraft_doc::DEFAULT_MATERIAL);
    assert!((s.doc.density("Seed (2)") - solidcraft_doc::DEFAULT_DENSITY).abs() < 1e-9);
    assert_eq!(s.doc.body_look("Seed (2)", pat), None);
    assert_eq!(measured_material(&mut s, "Seed (2)"), solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(s.doc.body_material(&mirrored), solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(measured_material(&mut s, &mirrored), solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(s.doc.body_material("Seed"), "Steel");
    assert_eq!(s.doc.body_material("Seed (3)"), "Steel");

    // Assigning Default to a non-copy root body still removes its stored entry.
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Default"}));
    assert!(!s.doc.materials.contains_key("Seed"));
    assert_eq!(s.doc.body_material("Seed"), solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(s.doc.body_material("Seed (3)"), solidcraft_doc::DEFAULT_MATERIAL);
}

#[test]
fn explicit_copy_override_survives_when_seed_temporarily_matches_same_material() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Seed"}));
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Steel"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}));
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": ["Seed"], "plane": {"origin": [0, 30, 0], "normal": [0, 1, 0]}}));
    let mirrored = mirror["created_bodies"][0].as_str().unwrap().to_string();
    let moved = run(&mut s, "solid.move", json!({"bodies": ["Seed"], "translate": [0, -30, 0], "copy": true}))["created_bodies"][0]
        .as_str()
        .unwrap()
        .to_string();

    // Give explicit Copper overrides on a pattern copy, a mirrored copy, and a moved copy.
    run(&mut s, "material.assign", json!({"bodies": ["Seed (2)", mirrored.as_str(), moved.as_str()], "material": "Copper"}));
    assert_eq!(s.doc.body_material("Seed (3)"), "Steel");

    // Seed changes Steel -> Copper -> Aluminum: inherited sibling follows, explicit overrides stay Copper.
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Copper"}));
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Aluminum"}));
    assert_eq!(s.doc.body_material("Seed"), "Aluminum");
    assert_eq!(s.doc.body_material("Seed (3)"), "Aluminum");
    assert_eq!(s.doc.body_material("Seed (2)"), "Copper");
    assert_eq!(s.doc.body_material(&mirrored), "Copper");
    assert_eq!(s.doc.body_material(&moved), "Copper");
}

#[test]
fn reseeding_a_pattern_updates_downstream_copies_automatically() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "SteelSeed"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 50, 0], "operation": "new", "body_name": "AlumSeed"}));
    run(&mut s, "material.assign", json!({"bodies": ["SteelSeed"], "material": "Steel"}));
    run(&mut s, "material.assign", json!({"bodies": ["AlumSeed"], "material": "Aluminum"}));

    let pat_p = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["SteelSeed"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "timeline.edit", json!({"feature": pat_p, "set": {"body_names": ["CopyP"]}}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["CopyP"], "dir1": [0, 0, 1], "count1": 3, "spacing1": 25}));
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": ["CopyP (2)"], "plane": {"origin": [-20, 0, 0], "normal": [1, 0, 0]}}));
    let mirrored_q = mirror["created_bodies"][0].as_str().unwrap().to_string();
    run(&mut s, "material.assign", json!({"bodies": ["CopyP (3)"], "material": "Brass"}));

    assert_eq!(s.doc.body_material("CopyP"), "Steel");
    assert_eq!(s.doc.body_material("CopyP (2)"), "Steel");
    assert_eq!(s.doc.body_material(&mirrored_q), "Steel");
    assert_eq!(s.doc.body_material("CopyP (3)"), "Brass");

    // Re-seeding pattern P from SteelSeed to AlumSeed updates CopyP and all unoverridden
    // downstream copies (CopyP (2) and its mirror) while preserving CopyP (3)'s explicit Brass.
    run(&mut s, "timeline.edit", json!({"feature": pat_p, "set": {"bodies": ["AlumSeed"], "body_names": ["CopyP"]}}));
    assert_eq!(s.doc.body_material("CopyP"), "Aluminum");
    assert_eq!(s.doc.body_material("CopyP (2)"), "Aluminum");
    assert_eq!(s.doc.body_material(&mirrored_q), "Aluminum");
    assert_eq!(s.doc.body_material("CopyP (3)"), "Brass");
}

#[test]
fn multi_seed_joined_pattern_separate_copies_inherit_unanimous_seed_material() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Left"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 40, 0], "operation": "new", "body_name": "Right"}));
    run(&mut s, "material.assign", json!({"bodies": ["Left", "Right"], "material": "Steel"}));
    let pat =
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Left", "Right"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "join": true}))
            ["feature"]
            .as_u64()
            .unwrap();

    let copies: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == pat).map(|b| b.name.clone()).collect();
    assert!(copies.len() >= 2, "{copies:?}");
    for copy in &copies {
        assert_eq!(s.doc.body_material(copy), "Steel", "{copy}");
    }
    run(&mut s, "material.assign", json!({"bodies": [copies[0].as_str()], "material": "Default"}));
    assert_eq!(s.doc.body_material(&copies[0]), solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(s.doc.body_material(&copies[1]), "Steel");
}

/// The copies of a pattern take the name their source is renamed to when the rename is made with
/// the timeline rolled back before the pattern, and a copy renamed by hand keeps its name (#22761).
/// A rename made at the end of the timeline keeps the copies' names (#3510, #265).
#[test]
fn a_pattern_follows_a_source_renamed_while_rolled_back() {
    for rolled_back in [true, false] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "MyBody1", "name": "Box"}));
        run(&mut s, "solid.pattern.circular", json!({"bodies": ["MyBody1"], "axis": "Z", "count": 4}));
        run(&mut s, "body.rename", json!({"body": "MyBody1 (3)", "name": "Mine"}));
        if rolled_back {
            run(&mut s, "timeline.rollback", json!({"position": 1}));
        }
        run(&mut s, "body.rename", json!({"body": "MyBody1", "name": "SpecialBody"}));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let expected = if rolled_back {
            ["SpecialBody", "SpecialBody (2)", "Mine", "SpecialBody (4)"]
        } else {
            ["SpecialBody", "MyBody1 (2)", "Mine", "MyBody1 (4)"]
        };
        assert_eq!(body_names(&s), expected, "rolled back: {rolled_back}");
    }
}

fn a_box_and_its_pattern(s: &mut Session) {
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(s, "solid.pattern.circular", json!({"bodies": ["A"], "axis": "Z", "count": 3}));
}

#[test]
fn a_pattern_keeps_the_copies_a_later_feature_names() {
    let mut s = Session::default();
    a_box_and_its_pattern(&mut s);
    run(&mut s, "solid.move", json!({"bodies": ["A (2)"], "translate": [0, 0, 5]}));
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "body.rename", json!({"body": "A", "name": "X"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(body_names(&s), ["X", "A (2)", "A (3)"]);

    // The same with a quote and a backslash in the source's name, which JSON writes escaped.
    let (a, copy) = (r#"A"\B"#, |n: u32| format!(r#"A"\B ({n})"#));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": a}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": [a], "axis": "Z", "count": 3}));
    run(&mut s, "solid.move", json!({"bodies": [copy(2)], "translate": [0, 0, 5]}));
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "body.rename", json!({"body": a, "name": "X"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(body_names(&s), ["X".to_string(), copy(2), copy(3)]);
}

#[test]
fn a_pattern_copy_named_by_hand_with_the_sources_prefix_keeps_its_name() {
    let mut s = Session::default();
    a_box_and_its_pattern(&mut s);
    run(&mut s, "body.rename", json!({"body": "A (3)", "name": "A (spare)"}));
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "body.rename", json!({"body": "A", "name": "X"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(body_names(&s), ["X", "X (2)", "A (spare)"]);
}

#[test]
fn a_renamed_pattern_copy_keeps_what_the_design_holds_under_its_name() {
    let mut s = Session::default();
    a_box_and_its_pattern(&mut s);
    run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "draft": "3 deg"}));
    run(&mut s, "plastic.assign_rule", json!({"bodies": ["A (3)"], "rule": "Housing"}));
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "body.rename", json!({"body": "A", "name": "X"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(body_names(&s), ["X", "X (2)", "X (3)"]);
    assert_eq!(run(&mut s, "plastic.rules", json!({}))["assigned"], json!({"X (3)": "Housing"}));
}

/// Renaming or deleting an input body of a multi-body pattern (with no placement) must fail the
/// pattern with an unknown-body error instead of silently skipping the missing entries.
#[test]
fn pattern_reports_error_when_input_body_is_renamed_or_deleted() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [10, -5, 0], "length": 10, "width": 10, "height": 10, "body_name": "Bracket"}));
    let p1 = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Bracket"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "GridPat"}),
    )["feature"]
        .as_u64()
        .unwrap();
    let p2 = run(
        &mut s,
        "solid.pattern.circular",
        json!({"bodies": ["Bracket", "Bracket (2)", "Bracket (3)"], "axis": "Z", "count": 2, "name": "CircPat"}),
    )["feature"]
        .as_u64()
        .unwrap();
    let p3 = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Bracket", "Bracket (2)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 25, "name": "StackPat"}),
    )["feature"]
        .as_u64()
        .unwrap();

    assert!(s.model.result(p2).unwrap().error.is_none());
    assert!(s.model.result(p3).unwrap().error.is_none());

    // Rename P1's copies so Bracket (2) and Bracket (3) no longer exist.
    run(&mut s, "timeline.edit", json!({"feature": p1, "set": {"body_names": ["Renamed_1", "Renamed_2"]}}));
    let computed = run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(computed["errors"].as_u64(), Some(2), "{computed}");

    let err_p2 = s.model.result(p2).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(
        err_p2.contains("unknown body `Bracket (2)`") && err_p2.contains("2 missing") && err_p2.contains("`Bracket (3)`"),
        "expected missing-bodies error on CircPat, got: {err_p2:?}"
    );
    let err_p3 = s.model.result(p3).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_p3.contains("unknown body `Bracket (2)`"), "expected unknown-body error on StackPat, got: {err_p3:?}");

    let inspected = run(&mut s, "document.inspect", json!({"bodies": false, "sketches": false}));
    let timeline = inspected["timeline"].as_array().unwrap();
    for name in ["CircPat", "StackPat"] {
        let row = timeline.iter().find(|r| r["name"] == name).unwrap();
        assert!(row["error"].as_str().is_some_and(|e| e.contains("unknown body")), "{name}: {row}");
    }

    // Deleting one seed body of a two-body pattern also fails the pattern cleanly.
    let mut del = Session::default();
    run(&mut del, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut del, "solid.box", json!({"corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Spacer", "name": "SpacerBox"}));
    let pat = run(
        &mut del,
        "solid.pattern.rectangular",
        json!({"bodies": ["Pin", "Spacer"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "name": "PairPat"}),
    )["feature"]
        .as_u64()
        .unwrap();
    run(&mut del, "timeline.delete", json!({"feature": "SpacerBox"}));
    let err_del = del.model.result(pat).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_del.contains("unknown body `Spacer`"), "expected unknown-body error after delete, got: {err_del:?}");
}

/// An explicit placement on a body pattern must resolve strictly within that placement instead of
/// falling back to a same-named body in the root component (whether a plain root body or an
/// unrelated root pattern copy).
#[test]
fn pattern_explicit_placement_is_not_shadowed_by_same_named_root_body() {
    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "SubAsm", "grounded": false}));
    let occ = sub["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 100, 0]}));

    run(&mut s, "solid.box", json!({"corner": [0, -80, 0], "length": 10, "width": 10, "height": 10, "body_name": "Housing"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Housing"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25, "name": "RootPat"}));

    let circ = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Pin", "Housing"], "axis": "Z", "count": 2, "name": "CircPat"}))["feature"]
        .as_u64()
        .unwrap();
    assert!(s.model.result(circ).unwrap().error.is_none());

    // 1) Plain root body ("Housing") paired with occurrence placement `[occ]` must fail instead
    //    of silently falling back to the root body.
    if let Some(f) = Arc::make_mut(&mut s.doc).feature_mut(circ)
        && let solidcraft_doc::FeatureKind::Pattern { bodies, placements, .. } = &mut f.kind
    {
        *bodies = vec!["Housing".into(), "Pin".into()];
        *placements = vec![vec![occ], vec![occ]];
    }
    s.refresh();
    let err_root = s.model.result(circ).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_root.contains("no longer shows it"), "plain root body must not shadow explicit placement: {err_root:?}");

    // 2) Unrelated root pattern copy ("Housing (2)") paired with `[occ]` must also fail instead
    //    of matching `migrated_copy_placement`'s root prefix `&[]`.
    if let Some(f) = Arc::make_mut(&mut s.doc).feature_mut(circ)
        && let solidcraft_doc::FeatureKind::Pattern { bodies, placements, .. } = &mut f.kind
    {
        *bodies = vec!["Housing (2)".into(), "Pin".into()];
        *placements = vec![vec![occ], vec![occ]];
    }
    s.refresh();
    let err_copy = s.model.result(circ).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_copy.contains("no longer shows it"), "root pattern copy must not shadow explicit placement: {err_copy:?}");
}

#[test]
fn pattern_edit_without_body_names_preserves_copy_names_and_overrides_with_left_out_entries() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [20, 0, 0], "operation": "new", "body_name": "FastenerA"}));
    let feat_b =
        run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [20, 20, 0], "operation": "new", "body_name": "FastenerB"}))
            ["feature"]
            .as_u64()
            .unwrap();
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [20, 40, 0], "operation": "new", "body_name": "FastenerC"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [20, 60, 0], "operation": "new", "body_name": "FastenerD"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [20, 80, 0], "operation": "new", "body_name": "FastenerE"}));

    run(&mut s, "material.assign", json!({"bodies": ["FastenerA", "FastenerB"], "material": "Steel"}));
    run(&mut s, "material.assign", json!({"bodies": ["FastenerC"], "material": "Aluminum"}));
    run(&mut s, "material.assign", json!({"bodies": ["FastenerD"], "material": "Copper"}));
    run(&mut s, "material.assign", json!({"bodies": ["FastenerE"], "material": "Titanium"}));

    let pat = run(
        &mut s,
        "solid.pattern.circular",
        json!({"bodies": ["FastenerA", "FastenerB", "FastenerC", "FastenerD"], "axis": "Z", "count": 2, "angle": "180 deg"}),
    )["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "timeline.edit", json!({"feature": pat, "set": {"body_names": ["Copy1", "Copy2", "Copy3", "Copy4"]}}));
    run(&mut s, "material.assign", json!({"bodies": ["Copy4"], "material": "Brass"}));

    // Suppress FastenerB so the pattern leaves index 1 out while keeping 4 source-aligned slots.
    run(&mut s, "timeline.suppress", json!({"feature": feat_b, "suppressed": true}));
    let left_out_copies: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == pat).map(|b| b.name.clone()).collect();
    assert_eq!(left_out_copies, vec!["Copy1", "Copy3", "Copy4"]);

    // Adding FastenerE without body_names while FastenerB is left out must keep Copy1/Copy3/Copy4
    // aligned to their sources (preserving Copy4's explicit Brass) and give FastenerE's copy Titanium.
    run(&mut s, "timeline.edit", json!({"feature": pat, "set": {"bodies": ["FastenerA", "FastenerB", "FastenerC", "FastenerD", "FastenerE"]}}));
    let after_add: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == pat).map(|b| b.name.clone()).collect();
    assert_eq!(after_add.len(), 4, "{after_add:?}");
    assert_eq!(after_add[..3], ["Copy1", "Copy3", "Copy4"]);
    assert_eq!(s.doc.body_material("Copy1"), "Steel");
    assert_eq!(s.doc.body_material("Copy3"), "Aluminum");
    assert_eq!(s.doc.body_material("Copy4"), "Brass");
    assert_eq!(s.doc.body_material(&after_add[3]), "Titanium");

    // Purging FastenerB and FastenerC without body_names must keep Copy4 on FastenerD (not Copy3)
    // and retain both inherited materials and Copy4's explicit Brass override.
    let copy_e = after_add[3].clone();
    run(&mut s, "timeline.edit", json!({"feature": pat, "set": {"bodies": ["FastenerA", "FastenerD", "FastenerE"]}}));
    let after_purge: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == pat).map(|b| b.name.clone()).collect();
    assert_eq!(after_purge, ["Copy1", "Copy4", copy_e.as_str()]);
    assert_eq!(s.doc.body_material("Copy1"), "Steel");
    assert_eq!(s.doc.body_material("Copy4"), "Brass");
    assert_eq!(s.doc.body_material(&copy_e), "Titanium");
}

#[test]
fn mirror_combine_unmerged_copies_inherit_seed_material() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 30, 0], "operation": "new", "body_name": "Spacer"}));

    // Single-seed combined mirror of a body away from the mirror plane yields an unmerged copy lump.
    let single = run(&mut s, "solid.mirror", json!({"bodies": ["Bracket"], "plane": "YZ", "combine": true}));
    let single_id = single["feature"].as_u64().unwrap();
    let single_copy =
        s.model.state().bodies.iter().find(|b| b.feature == single_id).map(|b| b.name.clone()).expect("disconnected mirror combine copy");

    run(&mut s, "material.assign", json!({"bodies": ["Bracket"], "material": "Steel"}));
    assert_eq!(s.doc.body_material(&single_copy), "Steel");
    run(&mut s, "material.assign", json!({"bodies": [single_copy.as_str()], "material": "Default"}));
    assert_eq!(s.doc.body_material(&single_copy), solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(s.doc.body_material("Bracket"), "Steel");

    // Multi-seed combined mirror inherits unanimously when seeds share the same material.
    run(&mut s, "material.assign", json!({"bodies": ["Spacer"], "material": "Steel"}));
    let multi =
        run(&mut s, "solid.mirror", json!({"bodies": ["Bracket", "Spacer"], "plane": {"origin": [0, -20, 0], "normal": [0, 1, 0]}, "combine": true}));
    let multi_id = multi["feature"].as_u64().unwrap();
    let multi_copies: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == multi_id).map(|b| b.name.clone()).collect();
    assert_eq!(multi_copies.len(), 2, "{multi_copies:?}");
    for copy in &multi_copies {
        assert_eq!(s.doc.body_material(copy), "Steel", "{copy}");
    }
    run(&mut s, "material.assign", json!({"bodies": ["Spacer"], "material": "Aluminum"}));
    for copy in &multi_copies {
        assert_eq!(s.doc.body_material(copy), solidcraft_doc::DEFAULT_MATERIAL, "{copy}");
    }
}

#[test]
fn body_patterns_and_mirror_follow_seed_appearance_and_material_changes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "Seed"}));
    // Sketch line for a path pattern along +Y.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [20, 80]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));

    // Assign both a physical material and an appearance on Seed before creating patterns.
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Steel"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Seed"], "appearance": "ABS - Red"}));
    let red = s.doc.appearances.bodies.get("Seed").cloned().expect("Seed red appearance");

    let rect_id = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25}))["feature"]
        .as_u64()
        .unwrap();
    let circ_id = run(
        &mut s,
        "solid.pattern.circular",
        json!({"bodies": ["Seed"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 3, "angle": "180 deg"}),
    )["feature"]
        .as_u64()
        .unwrap();
    let path_id =
        run(&mut s, "solid.pattern.path", json!({"bodies": ["Seed"], "path_sketch": "Path", "path": ["l1"], "count": 3, "spacing": 25}))["feature"]
            .as_u64()
            .unwrap();
    let mirror_id = run(&mut s, "solid.mirror", json!({"bodies": ["Seed"], "plane": "YZ", "combine": false}))["feature"].as_u64().unwrap();
    let mirror_combine_id =
        run(&mut s, "solid.mirror", json!({"bodies": ["Seed"], "plane": {"origin": [0, -30, 0], "normal": [0, 1, 0]}, "combine": true}))["feature"]
            .as_u64()
            .unwrap();
    let move_id = run(&mut s, "solid.move", json!({"bodies": ["Seed"], "translate": [0, 0, 30], "copy": true}))["feature"].as_u64().unwrap();

    let copies_of =
        |s: &Session, fid: u64| -> Vec<String> { s.model.state().bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.clone()).collect() };
    let rect_copies = copies_of(&s, rect_id);
    let circ_copies = copies_of(&s, circ_id);
    let path_copies = copies_of(&s, path_id);
    let mirror_copies = copies_of(&s, mirror_id);
    let mirror_combine_copies = copies_of(&s, mirror_combine_id);
    let move_copies = copies_of(&s, move_id);
    assert_eq!(rect_copies.len(), 2);
    assert_eq!(circ_copies.len(), 2);
    assert_eq!(path_copies.len(), 2);
    assert_eq!(mirror_copies.len(), 1);
    assert_eq!(mirror_combine_copies.len(), 1);
    assert_eq!(move_copies.len(), 1);

    let all_copies: Vec<String> = rect_copies
        .iter()
        .chain(&circ_copies)
        .chain(&path_copies)
        .chain(&mirror_copies)
        .chain(&mirror_combine_copies)
        .chain(&move_copies)
        .cloned()
        .collect();
    for copy in &all_copies {
        assert_eq!(s.doc.body_material(copy), "Steel", "{copy} initial material");
        assert_eq!(s.doc.appearances.bodies.get(copy), Some(&red), "{copy} initial appearance");
    }

    // Override one rectangular copy explicitly and explicitly clear one circular copy.
    run(&mut s, "appearance.assign", json!({"bodies": [rect_copies[0].as_str()], "appearance": "Copper"}));
    let copper = s.doc.appearances.bodies.get(&rect_copies[0]).cloned().expect("Copper override");
    run(&mut s, "appearance.assign", json!({"bodies": [circ_copies[0].as_str()]}));
    assert_eq!(s.doc.appearances.bodies.get(&circ_copies[0]), None);

    // Changing Seed's appearance updates every non-overridden copy across all pattern types, mirror, and move.
    run(&mut s, "appearance.assign", json!({"bodies": ["Seed"], "appearance": "ABS - Blue"}));
    let blue = s.doc.appearances.bodies.get("Seed").cloned().expect("Seed blue appearance");
    assert_eq!(s.doc.appearances.bodies.get(&rect_copies[0]), Some(&copper), "explicit copy override preserved");
    assert_eq!(s.doc.appearances.bodies.get(&circ_copies[0]), None, "explicit copy clear preserved");
    for copy in [
        rect_copies[1].as_str(),
        circ_copies[1].as_str(),
        path_copies[0].as_str(),
        path_copies[1].as_str(),
        mirror_copies[0].as_str(),
        mirror_combine_copies[0].as_str(),
        move_copies[0].as_str(),
    ] {
        assert_eq!(s.doc.appearances.bodies.get(copy), Some(&blue), "{copy} follows Seed appearance");
    }

    // Clearing Seed's appearance clears copies following Seed so they fall back to Seed's physical material.
    run(&mut s, "appearance.assign", json!({"bodies": ["Seed"]}));
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Brass"}));
    let brass_look = s.doc.material_look("Brass");
    assert_eq!(s.doc.appearances.bodies.get(&rect_copies[0]), Some(&copper));
    for copy in [
        rect_copies[1].as_str(),
        circ_copies[0].as_str(),
        circ_copies[1].as_str(),
        path_copies[0].as_str(),
        path_copies[1].as_str(),
        mirror_copies[0].as_str(),
        mirror_combine_copies[0].as_str(),
        move_copies[0].as_str(),
    ] {
        assert_eq!(s.doc.appearances.bodies.get(copy), None, "{copy} cleared with Seed");
        assert_eq!(s.doc.body_material(copy), "Brass", "{copy} follows Seed material");
        let mb = s.model.state().body(copy).cloned().expect("copy exists");
        assert_eq!(s.doc.model_body_look(&mb), brass_look, "{copy} shows Brass look");
    }

    // Assigning one physical material to Seed + all copies together (as Component/Root -> Physical Material does)
    // keeps copies inheriting so a later seed-only material change updates every copy.
    let mut batch = vec!["Seed".to_string()];
    batch.extend(all_copies.iter().cloned());
    run(&mut s, "material.assign", json!({"bodies": batch, "material": "Aluminum"}));
    for copy in &all_copies {
        assert!(!s.doc.materials.contains_key(copy), "{copy} should stay inherited when assigned with its seed");
        assert_eq!(s.doc.body_material(copy), "Aluminum", "{copy}");
    }
    run(&mut s, "material.assign", json!({"bodies": ["Seed"], "material": "Copper"}));
    for copy in &all_copies {
        assert_eq!(s.doc.body_material(copy), "Copper", "{copy} follows Seed after batch assign");
    }
}

#[test]
fn timeline_redefine_keeps_a_cleared_mirror_identification_color() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 20, 0], "body_name": "Seed"}));
    run(&mut s, "appearance.identification_color", json!({"body": "Seed", "color": "#ff0000", "uniform": true}));
    let mirror = run(&mut s, "solid.mirror", json!({"bodies": ["Seed"], "plane": "YZ", "body_name": "Copy"}));
    assert_eq!(s.doc.identification_body("Copy"), s.doc.identification_body("Seed"));
    run(&mut s, "appearance.identification_color", json!({"body": "Copy"}));
    let before = s.doc.identification.bodies.clone();

    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": mirror["feature"], "command": "solid.mirror", "params": {"bodies": ["Seed"], "plane": "XZ", "body_name": "Copy"}}),
    );
    assert!(s.model.state().body("Copy").is_some());
    assert_eq!(s.doc.identification.bodies, before);
}

#[test]
fn timeline_redefine_on_body_pattern_updates_reseeded_copies_and_downstream_chain() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "SeedA"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 50, 0], "operation": "new", "body_name": "SeedB"}));
    run(&mut s, "material.assign", json!({"bodies": ["SeedA"], "material": "Steel"}));
    run(&mut s, "material.assign", json!({"bodies": ["SeedB"], "material": "Aluminum"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["SeedA"], "appearance": "ABS - Red"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["SeedB"], "appearance": "ABS - Blue"}));
    let blue = s.doc.appearances.bodies.get("SeedB").cloned().expect("SeedB blue");
    run(&mut s, "appearance.identification_color", json!({"body":"SeedA","color":"#ff0000"}));
    run(&mut s, "appearance.identification_color", json!({"body":"SeedB","color":"#00ff00"}));

    let pat_id = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["SeedA"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25, "body_names": ["CopyA"]}),
    )["feature"]
        .as_u64()
        .unwrap();
    let nested_id = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["CopyA"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 25}))["feature"]
        .as_u64()
        .unwrap();
    let nested_copy = s.model.state().bodies.iter().find(|b| b.feature == nested_id).map(|b| b.name.clone()).expect("nested copy");

    // Explicit material override and explicit appearance clear on CopyA from when it copied SeedA.
    run(&mut s, "material.assign", json!({"bodies": ["CopyA"], "material": "Copper"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["CopyA"]}));
    run(&mut s, "appearance.identification_color", json!({"body":"CopyA","color":"#0000ff"}));
    assert_eq!(s.doc.body_material("CopyA"), "Copper");
    assert_eq!(s.doc.body_material(&nested_copy), "Copper");
    assert_eq!(s.doc.appearances.bodies.get("CopyA"), None);
    assert_eq!(s.doc.appearances.bodies.get(&nested_copy), None);

    // Updating spacing/count via timeline.redefine without changing the seed preserves CopyA's
    // material override and explicit appearance clear, and gives the new copy SeedA's looks.
    run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": pat_id,
            "command": "solid.pattern.rectangular",
            "params": {"bodies": ["SeedA"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}
        }),
    );
    let red = s.doc.appearances.bodies.get("SeedA").cloned().expect("SeedA red");
    let extra_copy =
        s.model.state().bodies.iter().find(|b| b.feature == pat_id && b.name != "CopyA").map(|b| b.name.clone()).expect("extra pattern copy");
    assert_eq!(s.doc.body_material("CopyA"), "Copper", "unchanged copy keeps explicit override on timeline.redefine");
    assert_eq!(s.doc.appearances.bodies.get("CopyA"), None, "unchanged copy keeps explicit clear on timeline.redefine");
    assert_eq!(s.doc.appearances.bodies.get(&nested_copy), None, "downstream copy stays cleared");
    assert_eq!(s.doc.body_material(&extra_copy), "Steel", "new copy inherits SeedA material");
    assert_eq!(s.doc.appearances.bodies.get(&extra_copy), Some(&red), "new copy inherits SeedA appearance");
    assert_eq!(s.doc.identification_body("CopyA").unwrap().color, [0, 0, 255]);
    assert_eq!(s.doc.identification_body(&extra_copy), s.doc.identification_body("SeedA"));

    // Re-seeding the pattern via timeline.redefine (the UI Edit Feature path) clears CopyA's stale
    // material override and propagates SeedB's appearance and material to CopyA and its nested copy.
    run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": pat_id,
            "command": "solid.pattern.rectangular",
            "params": {"bodies": ["SeedB"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25, "body_names": ["CopyA"]}
        }),
    );
    assert_eq!(s.doc.body_material("CopyA"), "Aluminum");
    assert_eq!(s.doc.body_material(&nested_copy), "Aluminum");
    assert_eq!(s.doc.appearances.bodies.get("CopyA"), Some(&blue));
    assert_eq!(s.doc.appearances.bodies.get(&nested_copy), Some(&blue));
    assert_eq!(s.doc.identification_body("CopyA"), s.doc.identification_body("SeedB"));
}

/// A pattern count that works out to less than one is refused with its range, not accepted.
#[test]
fn a_pattern_count_below_one_is_refused() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "0"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Peg"}));
    let made = s.execute("solid.pattern.rectangular", &json!({"bodies": ["Peg"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 5}));
    let failed = made.is_err() || s.model.results.iter().any(|r| r.error.as_deref().is_some_and(|e| e.contains("pattern count must be")));
    assert!(failed, "a count of 0 must be refused");
}

/// A body pattern redefined to a component's first, root-level placement, or to the component by
/// name, becomes a pattern of that component: the same timeline feature, still editable (#22942).
#[test]
fn a_body_pattern_redefined_to_components_stays_in_the_timeline() {
    for by_name in [false, true] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part"}));
        let (component, occurrence) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,0],"body_name":"PartBox"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[30,0,0],"body_name":"Block"}));
        run(&mut s, "solid.pattern.rectangular", json!({"bodies":["Block"],"dir1":[0,0,1],"count1":3,"spacing1":20,"name":"Row"}));
        let id = s.doc.features.iter().find(|f| f.name == "Row").unwrap().id;
        let mut params = json!({"dir1":[0,0,1],"count1":3,"spacing1":20});
        if by_name {
            params["components"] = json!(["Part"]);
        } else {
            params["occurrences"] = json!([[occurrence]]);
        }
        run(&mut s, "timeline.redefine", json!({"feature":"Row","command":"solid.pattern.rectangular","params":params}));
        let placed = |s: &Session| s.doc.occurrences.iter().filter(|o| o.component == component).count();
        assert!(s.doc.is_component_pattern(id), "the same feature, now of components");
        assert_eq!(placed(&s), 3, "the seed and two copies");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        run(
            &mut reopened,
            "timeline.redefine",
            json!({"feature":"Row","command":"solid.pattern.rectangular",
            "params":{"components":["Part"],"dir1":[0,0,1],"count1":4,"spacing1":20}}),
        );
        assert_eq!(placed(&reopened), 4, "it can still be edited after reload");
    }
}

/// A pattern of picked placements placed once (here a placement inside a subassembly's second
/// placement) adds them again once and keeps no timeline feature, so a body pattern redefined into
/// one says so instead of "did not make a feature" (#22942). Two placements of one part picked
/// together were the case here before #34451 made them a pattern of components, and one in the
/// subassembly's first placement before #35218 did.
#[test]
fn a_body_pattern_redefined_to_picked_placements_says_why_it_is_refused() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,0],"body_name":"PartBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[30,0,0],"body_name":"Block"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies":["Block"],"dir1":[0,0,1],"count1":3,"spacing1":20,"name":"Pattern"}));
    let sub = run(&mut s, "occurrence.copy", json!({"component": "Sub", "translate": [0, 0, 100]}))["occurrence"].as_u64().unwrap();
    // A placement inside a subassembly's second placement is not what a pattern of components repeats.
    let (doc, occurrences) = (s.doc.clone(), s.doc.occurrences.len());
    let err = s
        .execute(
            "timeline.redefine",
            &json!({"feature":"Pattern","command":"solid.pattern.rectangular","params":{
                "occurrences":[[sub, part]],"dir1":[0,0,1],"count1":3,"spacing1":20}}),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("not kept in the timeline"), "{err}");
    assert!(!err.contains("did not make a feature"), "{err}");
    assert_eq!(s.doc, doc, "the refused edit leaves the design as it was");
    assert_eq!(s.doc.occurrences.len(), occurrences, "no placement is added");
}

#[test]
fn a_mirror_across_a_picked_face_follows_the_source_parameter() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"height", "expression":"10 mm"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":"height","body_name":"Block"}));
    run(&mut s, "solid.mirror", json!({"bodies":["Block"],"plane":{"face":[10,10,10]},"combine":true}));
    let feature = s.doc.features.last().unwrap();
    assert!(matches!(&feature.kind, solidcraft_doc::FeatureKind::Mirror { plane: solidcraft_doc::PlaneRef::Face { .. }, .. }));
    let max_z = |s: &Session| {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        state.bodies[0].body.exact_bounds().unwrap().max.z
    };
    assert!((max_z(&s) - 20.).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name":"height","expression":"15 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    assert!((max_z(&s) - 30.).abs() < 1e-6);
}

/// The extrusion end face is a dependency, including after saving and reopening (#23240).
#[test]
fn a_mirror_of_a_parameterized_extrusion_follows_its_end_face_after_reopen() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"height","expression":"10 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Section"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Section","distance":"height","body_name":"Block"}));
    run(&mut s, "solid.mirror", json!({"bodies":["Block"],"plane":{"face":[10,10,10]},"combine":true}));
    let check = |s: &Session, height: f64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        // Reflecting [0, h] across z=h adds [h, 2h].
        let bounds = state.bodies[0].body.exact_bounds().unwrap();
        assert!(bounds.min.z.abs() < 1e-6, "{bounds:?}");
        assert!((bounds.max.z - 2. * height).abs() < 1e-6, "{bounds:?}");
        assert!(matches!(
            &s.doc.features.last().unwrap().kind,
            solidcraft_doc::FeatureKind::Mirror { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(_), .. }, .. }
        ));
    };
    check(&s, 10.);
    run(&mut s, "parameters.change", json!({"name":"height","expression":"15 mm"}));
    check(&s, 15.);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, 15.);
    // Shrink past the original pick: resolving by its saved coordinates would lose the face.
    run(&mut reopened, "parameters.change", json!({"name":"height","expression":"5 mm"}));
    check(&reopened, 5.);
    // Persist the shrunken extrusion too: its anchor must survive another rebuild.
    let reopened_again = Session::new(solidcraft_doc::Document::from_json(&reopened.doc.to_json()).unwrap());
    check(&reopened_again, 5.);
}

/// The feature owner changes from root to the component of the copied seed.
/// The picked face and its anchor must both be authored in that frame.
#[test]
fn a_root_mirror_of_a_placed_feature_keeps_the_face_anchor_in_its_owner() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"height","expression":"10 mm"}));
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    let component = part["component"].as_u64().unwrap();
    let occurrence = part["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":"height","corner":[0,0,0],"name":"Seed","body_name":"Block"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[0,0,30],"capture":true}));
    run(&mut s, "solid.mirror", json!({"features":["Seed"],"plane":{"face":[10,10,40]},"name":"FaceMirror"}));
    let f = s.doc.find_feature("FaceMirror").unwrap();
    assert_eq!(f.component, component);
    let solidcraft_doc::FeatureKind::Mirror { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &f.kind else {
        panic!("expected a durable face reference");
    };
    assert_eq!(anchor.author_path, vec![occurrence]);
    let max_z = |s: &Session| {
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 2);
        st.bodies.iter().map(|b| b.body.exact_bounds().unwrap().max.z).fold(f64::NEG_INFINITY, f64::max)
    };
    assert!((max_z(&s) - 20.).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name":"height","expression":"15 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((max_z(&s) - 30.).abs() < 1e-6);
    let fresh = fresh_no_cache_model(&s.doc);
    let bounds = fresh.state().bodies.iter().map(|b| b.body.exact_bounds().unwrap().max.z).fold(f64::NEG_INFINITY, f64::max);
    assert!((bounds - max_z(&s)).abs() < 1e-6);
}

#[test]
fn body_name_templates_survive_count_changes_and_rebuilds() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"copies", "expression":"5", "unit":"none"}));
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":"copies","body_name_template":"Block {i}"}),
    );
    let check = |s: &Session, count: usize| {
        let names: Vec<_> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let expected: Vec<_> = std::iter::once("Seed".to_string()).chain((1..=count).map(|i| format!("Block {i}"))).collect();
        assert_eq!(names, expected);
    };
    check(&s, 4);
    run(&mut s, "parameters.change", json!({"name":"copies","expression":"7"}));
    check(&s, 6);
    s.refresh();
    check(&s, 6);
    let saved = serde_json::to_value(&s.doc).unwrap();
    assert!(saved.to_string().contains("Block {i}"));
    s.doc = serde_json::from_value(saved).unwrap();
    s.refresh();
    check(&s, 6);
}

#[test]
fn body_name_templates_refuse_duplicates_and_require_an_index() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed"}));
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[0,10,0],"body_name":"Block 1"}));
    for (template, message) in [("Block {i}", "Block 1"), ("Block", "{i}")] {
        let error = s
            .execute("solid.pattern.rectangular", &json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_name_template":template}))
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(s.model.state().bodies.len(), 2);
    }
}

#[test]
fn body_patterns_without_templates_keep_legacy_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":3}));
    let names: Vec<_> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Seed", "Seed (2)", "Seed (3)"]);
    let mut saved = serde_json::to_value(&s.doc).unwrap();
    for feature in saved["features"].as_array_mut().unwrap() {
        feature.as_object_mut().unwrap().remove("body_name_template");
    }
    s.doc = serde_json::from_value(saved).unwrap();
    s.refresh();
    assert_eq!(s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), names);
}

/// The pattern repeats the full cut, including the tapered bore, helical groove, and any lead-in.
fn check_modelled_tapered_hole_patterns(circular: bool, lead_in: bool) {
    use crate::Vec3;
    for designation in ["Rc 1/2", "1/2-14 NPT"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 120, "height": 16, "body_name": "Plate"}));
        let stock = volume(&mut s);
        let mut hole = json!({
            "position": [15, 50, 16], "direction": [0, 0, -1], "diameter": 18, "thread_depth": 10,
            "thread": designation, "modeled": true, "name": "Tap"
        });
        if lead_in {
            hole["chamfer_distance"] = json!(1);
        }
        run(&mut s, "solid.hole", hole);
        let drilled = volume(&mut s);
        let one_cut = stock - drilled;
        assert!(one_cut > 0.0, "{designation}: the seed hole must remove material");

        for count in [2, 4, 6] {
            let (command, params) = if circular {
                (
                    "solid.pattern.circular",
                    json!({"features": ["Tap"], "axis": {"origin": [50, 50, 0], "dir": [0, 0, 1]}, "count": count, "angle": 360}),
                )
            } else {
                (
                    "solid.pattern.rectangular",
                    json!({"features": ["Tap"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 35,
                        "dir2": [0, 1, 0], "count2": count / 2, "spacing2": 28}),
                )
            };
            let case = format!("{designation}, {command}, count {count}, lead-in {lead_in}");
            let result = s.execute(command, &params).unwrap_or_else(|err| panic!("{case}: {err}"));
            assert!(result["error"].is_null() && result["warning"].is_null(), "{case}: {result}");
            // Rigid copies of disjoint cuts in the same stock remove additive volumes.
            // The command count includes the seed, which is already removed from drilled.
            let removed = drilled - volume(&mut s);
            let expected = f64::from(count - 1) * one_cut;
            assert!(rel(removed, expected) < 1e-3, "{case}: removed {removed} mm³, expected {expected} mm³");

            let state = s.world_state().unwrap();
            assert_eq!(state.bodies.len(), 1, "{case}");
            for index in 0..count {
                let (x, y) = if circular {
                    let theta = 2.0 * PI * f64::from(index) / f64::from(count);
                    (50.0 - 35.0 * theta.det_cos(), 50.0 - 35.0 * theta.det_sin())
                } else {
                    (15.0 + 35.0 * f64::from(index % 2), 50.0 + 28.0 * f64::from(index / 2))
                };
                let point = Vec3::new(x, y, 8.0);
                assert_eq!(
                    state.bodies[0].body.classify_point(point).unwrap(),
                    solidcraft_kernel::PointClass::Outside,
                    "{case}: missing hole at {point:?}"
                );
            }
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

#[test]
fn rectangular_patterns_repeat_modelled_tapered_holes() {
    check_modelled_tapered_hole_patterns(false, false);
}

#[test]
fn rectangular_patterns_repeat_modelled_tapered_holes_with_lead_in() {
    check_modelled_tapered_hole_patterns(false, true);
}

#[test]
fn circular_patterns_repeat_modelled_tapered_holes() {
    check_modelled_tapered_hole_patterns(true, false);
}

#[test]
fn circular_patterns_repeat_modelled_tapered_holes_with_lead_in() {
    check_modelled_tapered_hole_patterns(true, true);
}

#[cfg(feature = "solidcore")]
/// A spacing expression that places a copy past the brep coordinate ceiling is an error,
/// and the design stays as it was. `Brep::validate_built` rejects a vertex with absolute value
/// above 1e12. This shaft's radius is 4, so a spacing of 1e12 cannot fit; a spacing of 1e9 plus
/// a few millimetres of the body is still below 1e12.
#[test]
fn a_rectangular_pattern_spacing_expression_past_the_coordinate_ceiling_is_refused() {
    // `Brep::validate_built`'s coordinate ceiling.
    const CEILING: f64 = 1e12;

    fn fresh() -> Session {
        let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Default::default() };
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 8, "body_name": "Shaft"}));
        run(&mut s, "solid.thread", json!({"face": [4, 0, 4], "designation": "M8"}));
        s
    }

    fn feature_list(s: &Session) -> Vec<(u64, String)> {
        s.doc.features.iter().map(|f| (f.id, f.name.clone())).collect()
    }

    fn body_names(s: &Session) -> Vec<String> {
        s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
    }

    fn threads(s: &mut Session) -> Vec<Value> {
        run(s, "model.threads", json!({}))["threads"].as_array().cloned().unwrap_or_default()
    }

    fn axis_within_ceiling(thread: &Value) -> bool {
        thread["axis_point"]
            .as_array()
            .is_some_and(|point| point.len() == 3 && point.iter().all(|c| c.as_f64().is_some_and(|c| c.is_finite() && c.abs() <= CEILING)))
    }

    fn pattern(spacing: Value, count: i64) -> Value {
        json!({"bodies": ["Shaft"], "dir1": [1, 0, 0], "count1": count, "spacing1": spacing})
    }

    fn copy_name(reply: &Value) -> String {
        let created = reply["created_bodies"].as_array().unwrap_or_else(|| panic!("{reply}"));
        assert_eq!(created.len(), 1, "{reply}");
        let copy = created[0].as_str().unwrap_or_else(|| panic!("{reply}")).to_string();
        assert_ne!(copy, "Shaft");
        copy
    }

    // Spacing 20 mm: one copy. The shaft's M8 stays. A thread row for the copy, when the
    // pattern records one, stays finite and within the ceiling.
    {
        let mut s = fresh();
        let before = body_names(&s);
        let reply = run(&mut s, "solid.pattern.rectangular", pattern(json!("20"), 2));
        let copy = copy_name(&reply);
        assert_eq!(body_names(&s).len(), before.len() + 1, "{:?}", body_names(&s));
        let listed = threads(&mut s);
        assert!(listed.iter().any(|t| t["body"] == "Shaft" && t["designation"] == "M8"), "{listed:?}");
        // Every listed axis, including a copy's when the pattern records one on that body.
        assert!(listed.iter().all(axis_within_ceiling), "{listed:?}");
        assert!(listed.iter().filter(|t| t["body"] == copy).all(axis_within_ceiling), "{listed:?}");
    }

    // 1e9 mm along X plus this body's extent (radius 4, height 8) is still under 1e12.
    {
        let mut s = fresh();
        let reply = run(&mut s, "solid.pattern.rectangular", pattern(json!("1e9"), 2));
        let copy = copy_name(&reply);
        let state = s.model.state();
        let body = state.body(&copy).unwrap_or_else(|| panic!("copy {copy} was not stored: {reply}"));
        let vertices: Vec<[f64; 3]> = body.body.record().vertices.iter().map(|v| v.point).collect();
        assert!(!vertices.is_empty(), "{copy} has no vertices to read");
        // The spacing is applied: some coordinate is far past the shaft, and none crosses 1e12.
        assert!(
            vertices.iter().any(|point| point.iter().any(|coordinate| coordinate.abs() > 1e8)),
            "{copy} vertices were not placed at the 1e9 spacing: {vertices:?}"
        );
        for point in &vertices {
            for coordinate in point {
                assert!(coordinate.is_finite() && coordinate.abs() <= CEILING, "{copy} vertex {point:?}");
            }
        }
        drop(state);
        let listed = threads(&mut s);
        assert!(listed.iter().any(|t| t["body"] == "Shaft" && t["designation"] == "M8"), "{listed:?}");
        assert!(listed.iter().filter(|t| t["body"] == copy).all(axis_within_ceiling), "{listed:?}");
    }

    fn refused(spacing: Value, count: i64) {
        let mut s = fresh();
        let features = feature_list(&s);
        let bodies = body_names(&s);
        let params = pattern(spacing, count);
        let _err = s.execute("solid.pattern.rectangular", &params).unwrap_err();
        assert_eq!(feature_list(&s), features, "{params}");
        assert_eq!(body_names(&s), bodies, "{params}");
        let listed = threads(&mut s);
        assert!(listed.iter().all(axis_within_ceiling), "a thread copy is past the ceiling: {listed:?}");
        assert!(listed.iter().any(|t| t["body"] == "Shaft" && t["designation"] == "M8"), "the shaft's M8 thread is gone: {listed:?}");
        assert_eq!(listed.len(), 1, "a thread copy was stored: {listed:?}");
    }

    // A JSON number, not an expression: the length cap already refuses 1e20.
    refused(json!(1e20), 2);
    // The second step is 2 * 9e307, which is not finite.
    refused(json!("9e307"), 3);
    for spacing in ["1e20", "1e308", "-1e308", "1e12"] {
        refused(json!(spacing), 2);
    }
}
const PATTERN_COORDINATE_CEILING: f64 = 1e12;

fn shaft_for_coordinate_ceiling_patterns() -> Session {
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Default::default() };
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 8, "body_name": "Shaft"}));
    run(&mut s, "solid.thread", json!({"face": [4, 0, 4], "designation": "M8"}));
    s
}

fn shaft_pattern_row(spacing: Value, count: Value) -> Value {
    json!({"bodies": ["Shaft"], "dir1": [1, 0, 0], "count1": count, "spacing1": spacing})
}

fn reject_pattern_without_changing_design(s: &mut Session, command: &str, params: &Value) -> String {
    let doc = s.doc.to_json();
    let undo = s.undo.clone();
    let body_names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let bodies = body_names(s);

    let error = s.execute(command, params).unwrap_err();
    assert!(!matches!(error, crate::EngineError::Internal(..)), "{command} {params}: {error}");
    assert_eq!(s.doc.to_json(), doc);
    assert_eq!(body_names(s), bodies);
    assert_eq!(s.undo.len(), undo.len());
    assert!(s.undo.iter().zip(&undo).all(|(after, before)| after.label == before.label && Arc::ptr_eq(&after.doc, &before.doc)));
    error.to_string()
}

fn assert_pattern_coordinate_message(message: &str, adjustment: &str) {
    let text = message.to_ascii_lowercase();
    assert!(!text.contains("portable b-rep"), "{message}");
    assert!(text.contains("coordinate"), "{message}");
    assert!(text.contains("range") || text.contains("limit") || text.contains("ceiling"), "{message}");
    assert!(text.contains(adjustment), "{message}");
}

#[test]
fn pattern_coordinate_ceiling_reports_the_rectangular_threaded_shaft_refusal() {
    let mut s = shaft_for_coordinate_ceiling_patterns();
    let error = reject_pattern_without_changing_design(&mut s, "solid.pattern.rectangular", &shaft_pattern_row(json!("999999999996"), json!(2)));
    assert_pattern_coordinate_message(&error, "spacing");
}

#[cfg(feature = "solidcore")]
#[test]
fn pattern_coordinate_ceiling_covers_the_rectangular_and_circular_cap_origins() {
    let mut s = shaft_for_coordinate_ceiling_patterns();
    let ceiling = PATTERN_COORDINATE_CEILING;
    let inside = ceiling - 10.0;
    let outside = ceiling - 8.0;
    let state = s.model.state();
    let shaft = state.body("Shaft").unwrap().body.record();
    // The shaft lies within radius 4 of its axis. The stored cap plane origin can lie
    // outside the cap. Compare both offsets with the source record to prove that the
    // outside case crosses the ceiling at a cap origin while the vertices still fit.
    assert!(shaft.vertices.iter().all(|v| (v.point[0] + outside).abs() <= ceiling));
    let cap_x = shaft
        .faces
        .iter()
        .filter_map(|face| match face.surface {
            solidcraft_kernel::api::record::brep::Surface::Plane { origin, .. }
            | solidcraft_kernel::api::record::brep::Surface::PlaneThrough { origin, .. } => Some(origin[0]),
            _ => None,
        })
        .max_by(f64::total_cmp)
        .unwrap();
    assert!(cap_x + inside < ceiling && cap_x + outside > ceiling, "{cap_x}");

    let row = |offset: f64| shaft_pattern_row(json!(offset.to_string()), json!(2));
    let placed = run(&mut s, "solid.pattern.rectangular", row(inside));
    let copies = placed["created_bodies"].as_array().unwrap();
    assert_eq!(copies.len(), 1);
    let copy = copies[0].as_str().unwrap();

    // A half-turn about the Z direction through x = a sends x to 2*a - x.
    // The copy at the inside offset stays in range about x = 0. Moving the
    // axis to x = -1 makes the same cap origin cross the negative ceiling.
    let ring = |axis_x: i32| json!({"bodies": [copy], "axis": {"origin": [axis_x, 0, 0], "dir": [0, 0, 1]}, "count": 2, "angle": "180 deg"});
    let rotated = run(&mut s, "solid.pattern.circular", ring(0));
    assert_eq!(rotated["created_bodies"].as_array().unwrap().len(), 1);

    let rect_error = reject_pattern_without_changing_design(&mut s, "solid.pattern.rectangular", &row(outside));
    let circ_error = reject_pattern_without_changing_design(&mut s, "solid.pattern.circular", &ring(-1));
    assert_pattern_coordinate_message(&rect_error, "spacing");
    assert_pattern_coordinate_message(&circ_error, "count");
}

#[test]
fn pattern_coordinate_ceiling_hostile_spacing_angle_and_counts_are_refused() {
    let mut s = shaft_for_coordinate_ceiling_patterns();
    for spacing in ["NaN", "inf", "1e309"] {
        reject_pattern_without_changing_design(&mut s, "solid.pattern.rectangular", &shaft_pattern_row(json!(spacing), json!(2)));
        reject_pattern_without_changing_design(
            &mut s,
            "solid.pattern.circular",
            &json!({"bodies": ["Shaft"], "axis": "Z", "count": 2, "angle": spacing}),
        );
    }
    reject_pattern_without_changing_design(&mut s, "solid.pattern.rectangular", &shaft_pattern_row(json!(10), json!(u64::MAX)));
    reject_pattern_without_changing_design(&mut s, "solid.pattern.circular", &json!({"bodies": ["Shaft"], "axis": "Z", "count": u64::MAX}));
}

// ---- no-cache model helpers
fn fresh_no_cache_model(doc: &solidcraft_doc::Document) -> solidcraft_doc::Model {
    let mut m = solidcraft_doc::Model::new();
    m.no_cache = true;
    m.evaluate(doc);
    assert!(
        m.results.iter().all(|r| r.error.is_none()),
        "fresh eval errors: {:?}",
        m.results.iter().filter_map(|r| r.error.as_deref()).collect::<Vec<_>>()
    );
    m
}

/// Hub/Profile/Sweep(cut, twist 180 deg)/Circular Pattern in C1 referencing a 2D
/// planar XZ Path sketch in C2. Moving C2 must invalidate the Sweep and Circular Pattern caches
/// so the cached Hub area matches a fresh `Model::no_cache` evaluation.
#[test]
fn moving_component_with_planar_sweep_path_recomputes_twisted_cut_pattern() {
    let mut s = Session::default();
    let c1 = run(&mut s, "component.create", json!({"name": "C1", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius": 15, "height": 40, "base": [0, 0, 0], "body_name": "Hub"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.circle.center", json!({"center": [13, 0], "radius": 3, "id": "prof"}));
    run(&mut s, "sketch.finish", json!({}));

    let c2_occ = run(&mut s, "component.create", json!({"name": "C2", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[13, 0], [13, -40]], "ids": ["path_line"]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "component.activate", json!({"component": c1}));
    run(
        &mut s,
        "solid.sweep",
        json!({
            "sketch": "Profile",
            "path_sketch": "Path",
            "path": ["path_line"],
            "twist": "180 deg",
            "operation": "cut",
            "targets": ["Hub"],
            "name": "Groove"
        }),
    );
    run(&mut s, "solid.pattern.circular", json!({"features": ["Groove"], "axis": "Z", "count": 4, "name": "Pattern"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    run(&mut s, "occurrence.move", json!({"occurrence": c2_occ, "translate": [2, 0, 0], "capture": true}));
    let fresh = fresh_no_cache_model(&s.doc);
    assert!(s.model.last_recomputed > 0, "expected recomputation after moving C2, got last_recomputed={}", s.model.last_recomputed);

    let hub_area = |m: &solidcraft_doc::Model| solidcraft_kernel::measure(&m.state().body("Hub").unwrap().body).unwrap().area;
    let cached = hub_area(&s.model);
    let expected = hub_area(&fresh);
    assert!((cached - expected).abs() < 1e-3, "cached Hub area {cached} vs fresh {expected}");
}

/// Moving component C2 owning a 2D planar `Pipe` `path_sketch` invalidates the Pipe in C1 and
/// matches fresh `Model::no_cache` evaluation.
#[test]
fn moving_component_with_planar_pipe_path_recomputes_pipe() {
    let mut s = Session::default();
    let c1 = run(&mut s, "component.create", json!({"name": "C1", "grounded": false}))["component"].as_u64().unwrap();
    let c2_occ = run(&mut s, "component.create", json!({"name": "C2", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "PipePath"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -20]], "ids": ["p1"]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "component.activate", json!({"component": c1}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "PipePath", "path": ["p1"], "diameter": 4, "operation": "new", "body_name": "Tube"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    run(&mut s, "occurrence.move", json!({"occurrence": c2_occ, "translate": [5, 0, 0], "capture": true}));
    let fresh = fresh_no_cache_model(&s.doc);
    assert!(s.model.last_recomputed > 0, "expected recomputation after moving C2, got last_recomputed={}", s.model.last_recomputed);

    let bounds = |m: &solidcraft_doc::Model| solidcraft_kernel::measure(&m.state().body("Tube").unwrap().body).unwrap().bbox;
    let cached = bounds(&s.model);
    let expected = bounds(&fresh);
    assert!(cached.min.dist(expected.min) < 1e-3 && cached.max.dist(expected.max) < 1e-3, "cached {cached:?} vs fresh {expected:?}");
}

/// Moving component C2 owning a 2D planar `solid.pattern.path` `path_sketch` invalidates the
/// path pattern in C1 and matches fresh `Model::no_cache` evaluation.
#[test]
fn moving_component_with_planar_pattern_path_recomputes_path_pattern() {
    let mut s = Session::default();
    let c1 = run(&mut s, "component.create", json!({"name": "C1", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "body_name": "Pin"}));

    let c2_occ = run(&mut s, "component.create", json!({"name": "C2", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PatternPath"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "component.activate", json!({"component": c1}));
    run(&mut s, "solid.pattern.path", json!({"bodies": ["Pin"], "path_sketch": "PatternPath", "path": ["l1"], "count": 3, "spacing": 10}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    run(&mut s, "occurrence.move", json!({"occurrence": c2_occ, "axis": [0, 0, 1], "angle": "90 deg", "capture": true}));
    let fresh = fresh_no_cache_model(&s.doc);
    assert!(s.model.last_recomputed > 0, "expected recomputation after moving C2, got last_recomputed={}", s.model.last_recomputed);

    let body_boxes = |m: &solidcraft_doc::Model| {
        m.state()
            .bodies
            .iter()
            .map(|b| {
                let bb = solidcraft_kernel::measure(&b.body).unwrap().bbox;
                (b.name.clone(), bb.min, bb.max)
            })
            .collect::<Vec<_>>()
    };
    let cached = body_boxes(&s.model);
    let expected = body_boxes(&fresh);
    assert_eq!(cached.len(), expected.len());
    for ((cn, cmin, cmax), (en, emin, emax)) in cached.iter().zip(&expected) {
        assert_eq!(cn, en);
        assert!(cmin.dist(*emin) < 1e-3 && cmax.dist(*emax) < 1e-3, "{cn}: cached ({cmin:?}, {cmax:?}) vs fresh ({emin:?}, {emax:?})");
    }
}

/// Moving component C2 owning a 2D planar guide rail (`rails`) on `solid.sweep` invalidates the
/// Sweep in C1 and matches fresh `Model::no_cache` evaluation.
#[test]
fn moving_component_with_planar_sweep_rail_recomputes_railed_sweep() {
    let mut s = Session::default();
    let c1 = run(&mut s, "component.create", json!({"name": "C1", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));

    let c2_occ = run(&mut s, "component.create", json!({"name": "C2", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "RailSketch"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [5, -40]], "ids": ["in"]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "component.activate", json!({"component": c1}));
    run(
        &mut s,
        "solid.sweep",
        json!({
            "sketch": "Profile",
            "path_sketch": "Path",
            "path": ["up"],
            "rails": [{"sketch": "RailSketch", "curves": ["in"]}],
            "operation": "new",
            "body_name": "Frustum"
        }),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

    run(&mut s, "occurrence.move", json!({"occurrence": c2_occ, "translate": [4, 0, 0], "capture": true}));
    let fresh = fresh_no_cache_model(&s.doc);
    assert!(s.model.last_recomputed > 0, "expected recomputation after moving C2, got last_recomputed={}", s.model.last_recomputed);
    let measure = |m: &solidcraft_doc::Model| solidcraft_kernel::measure(&m.state().body("Frustum").unwrap().body).unwrap();
    let cached = measure(&s.model);
    let expected = measure(&fresh);
    assert!((cached.volume - expected.volume).abs() < 1e-3, "cached vol {} vs fresh {}", cached.volume, expected.volume);
    assert!((cached.area - expected.area).abs() < 1e-3, "cached area {} vs fresh {}", cached.area, expected.area);
}

// ---- moved-component path/rail tests

/// Scene: `Tube` pipe in C1 along a planar XZ path owned by C2 (nested under `Asm` when
/// `nested`). Returns the session and the occurrence id to move (C2, or `Asm` when nested).
fn planar_pipe_scene(nested: bool) -> (Session, u64) {
    let mut s = Session::default();
    let mut mover = 0;
    let mut owner_parent = 0;
    if nested {
        let asm = run(&mut s, "component.create", json!({"name": "Asm", "grounded": false}));
        mover = asm["occurrence"].as_u64().unwrap();
        owner_parent = asm["component"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let c1 = run(&mut s, "component.create", json!({"name": "C1", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": owner_parent}));
    let c2 = run(&mut s, "component.create", json!({"name": "C2", "grounded": false}));
    if !nested {
        mover = c2["occurrence"].as_u64().unwrap();
    }
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "PipePath"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -20]], "ids": ["p1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": c1}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "PipePath", "path": ["p1"], "diameter": 4, "operation": "new", "body_name": "Tube"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    (s, mover)
}

fn tube_box(m: &solidcraft_doc::Model) -> (crate::Vec3, crate::Vec3) {
    let b = solidcraft_kernel::measure(&m.state().body("Tube").unwrap().body).unwrap().bbox;
    (b.min, b.max)
}

fn assert_tube_fresh(s: &Session, what: &str) {
    let fresh = fresh_no_cache_model(&s.doc);
    let (cmin, cmax) = tube_box(&s.model);
    let (fmin, fmax) = tube_box(&fresh);
    assert!(cmin.dist(fmin) < 1e-3 && cmax.dist(fmax) < 1e-3, "{what}: cached ({cmin:?},{cmax:?}) vs fresh ({fmin:?},{fmax:?})");
}

/// the owner of the planar path is nested under a moved assembly; the pipe's component is not.
#[test]
fn moving_assembly_around_planar_path_owner_recomputes_pipe() {
    let (mut s, asm_occ) = planar_pipe_scene(true);
    run(&mut s, "occurrence.move", json!({"occurrence": asm_occ, "translate": [7, 0, 0], "capture": true}));
    assert_tube_fresh(&s, "after nested move");
}

/// undo and redo of the move keep the cached pipe equal to a fresh evaluation.
#[test]
fn undo_redo_of_moving_planar_path_owner_keeps_pipe_fresh() {
    let (mut s, occ) = planar_pipe_scene(false);
    let (before_min, _) = tube_box(&s.model);
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [5, 0, 0], "capture": true}));
    assert_tube_fresh(&s, "after move");
    let (moved_min, _) = tube_box(&s.model);
    assert!(moved_min.dist(before_min) > 1.0, "the move must change the pipe");
    run(&mut s, "edit.undo", json!({}));
    assert_tube_fresh(&s, "after undo");
    assert!(tube_box(&s.model).0.dist(before_min) < 1e-3, "undo restores the pipe");
    run(&mut s, "edit.redo", json!({}));
    assert_tube_fresh(&s, "after redo");
    assert!(tube_box(&s.model).0.dist(moved_min) < 1e-3, "redo restores the moved pipe");
}

/// a moved design saved and reopened evaluates to the same pipe the live session shows.
#[test]
fn save_reload_after_moving_planar_path_owner_matches_live_pipe() {
    let (mut s, occ) = planar_pipe_scene(false);
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [5, 0, 0], "capture": true}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let (lmin, lmax) = tube_box(&s.model);
    let (rmin, rmax) = tube_box(&reopened.model);
    assert!(lmin.dist(rmin) < 1e-3 && lmax.dist(rmax) < 1e-3, "live ({lmin:?},{lmax:?}) vs reopened ({rmin:?},{rmax:?})");
}

/// A plate with a hole, moved into another component, where the hole
/// is patterned afterwards. The copies are drilled from the carried hole, not from its authored
/// spot, so every copy cuts (or the command refuses): never a success that cuts nothing.
fn plate_with_hole_in_a_moved_component() -> (Session, f64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 15, 8], "diameter": 6, "depth": 2, "name": "H"}));
    let one = PLATE_574 - volume(&mut s);
    let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let arm = c["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let occ = s.doc.occurrences.iter().find(|o| o.component == arm).map(|o| o.id).unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 80, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Plate"], "component": arm}));
    (s, one)
}

const PLATE_574: f64 = 100.0 * 30.0 * 8.0;

#[test]
fn patterns_of_a_hole_after_a_body_transfer_cut_every_copy() {
    for circular in [false, true] {
        for arm_active in [true, false] {
            let (mut s, one) = plate_with_hole_in_a_moved_component();
            let seen = volume(&mut s);
            assert!((PLATE_574 - seen - one).abs() < 1e-3 * one, "the transfer keeps the hole");
            let (cmd, mut p) = if circular {
                (
                    "solid.pattern.circular",
                    // World coordinates: the transfer keeps the plate where it is shown.
                    json!({"features": ["H"], "axis": {"origin": [20, 15, 0], "dir": [0, 0, 1]}, "count": 3, "angle": 90}),
                )
            } else {
                ("solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}))
            };
            if arm_active {
                run(&mut s, "component.activate", json!({"component": "Arm"}));
            } else {
                p["participants"] = json!(["Plate"]);
            }
            let tag = format!("circular {circular}, arm active {arm_active}");
            match s.execute(cmd, &p) {
                Ok(_) => {
                    let cut = PLATE_574 - volume(&mut s);
                    assert!((cut - 3.0 * one).abs() < 1e-3 * one, "{tag}: success must cut 3 holes: {cut} vs 3 x {one}");
                    run(&mut s, "edit.undo", json!({}));
                    assert!((PLATE_574 - volume(&mut s) - one).abs() < 1e-3 * one, "{tag}: undo");
                    run(&mut s, "edit.redo", json!({}));
                    assert!((PLATE_574 - volume(&mut s) - 3.0 * one).abs() < 1e-3 * one, "{tag}: redo");
                }
                Err(e) => assert!(!e.to_string().is_empty(), "{tag}"),
            }
        }
    }
}

/// The other order: the pattern first, then the transfer, keeps every copy.
#[test]
fn patterns_of_a_hole_before_a_body_transfer_keep_every_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 15, 8], "diameter": 6, "depth": 2, "name": "H"}));
    let one = PLATE_574 - volume(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let arm = c["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let occ = s.doc.occurrences.iter().find(|o| o.component == arm).map(|o| o.id).unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "translate": [0, 80, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Plate"], "component": arm}));
    assert!((PLATE_574 - volume(&mut s) - 3.0 * one).abs() < 1e-3 * one);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert!((PLATE_574 - volume(&mut s) - 3.0 * one).abs() < 1e-3 * one);
}

#[test]
fn body_name_templates_keep_suppressed_source_slots() {
    let mut s = Session::default();
    for (name, y) in [("A", 0), ("B", 10)] {
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[0,y,0],"body_name":name,"name":name}));
    }
    run(&mut s, "solid.pattern.rectangular", json!({"bodies":["A","B"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_name_template":"Block {i}"}));
    assert_eq!(body_names(&s), ["A", "B", "Block 1", "Block 2", "Block 3", "Block 4"]);
    run(&mut s, "timeline.suppress", json!({"feature":"A","suppressed":true}));
    assert_eq!(body_names(&s), ["B", "Block 3", "Block 4"]);
    run(&mut s, "timeline.suppress", json!({"feature":"A","suppressed":false}));
    assert_eq!(body_names(&s), ["A", "B", "Block 1", "Block 2", "Block 3", "Block 4"]);
}

#[test]
fn pattern_body_name_template_keeps_the_original_slot_after_a_skip() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"width":1,"length":1,"height":1,"body_name":"Seed"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({
            "bodies":["Seed"], "dir1":[1,0,0], "count1":4,
            "distance1":"count_list", "spacing_list1":[3,4], "skip":[3], "body_name_template":"Copy {i}"
        }),
    );
    assert_eq!(body_names(&s), ["Seed", "Copy 1", "Copy 3"]);
}

#[test]
fn body_name_templates_refuse_copy_renames() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_name_template":"Block {i}","name":"Pattern1"}),
    );
    for params in [json!({"body":"Block 2","name":"Other"}), json!({"bodies":["Seed","Block 2"],"name":"Other"})] {
        let before = s.doc.clone();
        let error = s.execute("body.rename", &params).unwrap_err().to_string();
        for text in ["Block 2", "Pattern1", "Block {i}", "clear"] {
            assert!(error.contains(text), "{error}");
        }
        assert_eq!(s.doc, before);
    }
    let mut plain = Session::default();
    run(&mut plain, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed"}));
    run(&mut plain, "solid.pattern.rectangular", json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":2}));
    run(&mut plain, "body.rename", json!({"body":"Seed (2)","name":"Other"}));
    plain.refresh();
    assert_eq!(body_names(&plain), ["Seed", "Other"]);
}

#[test]
fn body_name_templates_survive_inspect_and_redefine() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_name_template":"Block {i}","body_name_start":2,"name":"Pattern1"}),
    );
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":"Pattern1"}));
    // The command's geometric parameters live under `pattern` in the saved definition.
    let mut params = inspected["definition"]["pattern"].clone();
    params.as_object_mut().unwrap().remove("type");
    params["bodies"] = inspected["definition"]["bodies"].clone();
    params["body_name_template"] = inspected["definition"]["body_name_template"].clone();
    params["body_name_start"] = inspected["definition"]["body_name_start"].clone();
    assert_eq!(params["body_name_start"], 2);
    assert_eq!(params["body_name_template"], "Block {i}");
    let before = body_names(&s);
    run(&mut s, "timeline.redefine", json!({"feature":"Pattern1","command":"solid.pattern.rectangular","params":params}));
    s.refresh();
    assert_eq!(body_names(&s), before);
    for template in [json!(""), json!(42), json!("Different {i}")] {
        let mut invalid = params.clone();
        invalid["body_name_template"] = template;
        invalid["body_names"] = json!(["Pinned 1", "Pinned 2"]);
        assert!(s.execute("timeline.redefine", &json!({"feature":"Pattern1","command":"solid.pattern.rectangular","params":invalid})).is_err());
        assert_eq!(body_names(&s), before);
    }
}

#[test]
fn rectangular_pattern_reference_distributes_seven_holes_and_follows_the_edge() {
    fn check(s: &Session, length: f64, offset: f64, skip: Option<usize>) {
        let st = s.model.state();
        let body = &st.body("Plate").unwrap().body;
        let mut x: Vec<f64> = (0..body.face_count())
            .filter_map(|i| match solidcraft_kernel::face_surface(body, i) {
                Some(solidcraft_kernel::FaceSurface::Cylinder { origin, .. }) => Some(origin.x),
                _ => None,
            })
            .collect();
        x.sort_by(f64::total_cmp);
        x.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(x.len(), 7 - usize::from(skip.is_some()), "hole centres: {x:?}");
        for (i, x) in (0..7).filter(|i| skip != Some(i + 1)).zip(x) {
            let expected = 10.0 + i as f64 * (length - offset - 10.0) / 6.0;
            assert!((x - expected).abs() < 1e-6, "hole {i}: {x} vs {expected}");
        }
    }

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "plateLength", "expression": "200 mm"}));
    run(&mut s, "parameters.add", json!({"name": "endInset", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "plateLength", "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 20, 10], "diameter": 5, "depth": 10, "name": "Seed hole"}));
    let copy = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Seed hole"], "dir1": [1, 0, 0], "count1": 7,
               "reference1": {"edge": [200, 20, 10]}, "offset1": "endInset"}),
    );
    check(&s, 200.0, 10.0, None);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, 200.0, 10.0, None);
    run(&mut reopened, "parameters.change", json!({"name": "plateLength", "expression": "230 mm"}));
    check(&reopened, 230.0, 10.0, None);
    run(&mut reopened, "parameters.change", json!({"name": "endInset", "expression": "16 mm"}));
    check(&reopened, 230.0, 16.0, None);
    run(
        &mut reopened,
        "timeline.redefine",
        json!({"feature": copy["feature"], "command": "solid.pattern.rectangular", "params": {
            "features": ["Seed hole"], "dir1": [1, 0, 0], "count1": 7,
            "reference1": {"edge": [230, 20, 10]}, "offset1": "endInset", "skip_members": [[3,"Seed hole",0]]
        }}),
    );
    check(&reopened, 230.0, 16.0, Some(3));
}

#[test]
fn rectangular_pattern_reference_in_direction_two_works_with_spacing_in_direction_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 80, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "center": [10, 10, 20], "body_name": "Seed"}));
    let params = json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20,
                        "dir2": [0, -1, 0], "count2": 3, "reference2": {"face": [100, 80, 5]}, "offset2": 10});
    for offset in [json!(-1), json!(70), json!(71)] {
        let mut invalid = params.clone();
        invalid["offset2"] = offset;
        let before = s.doc.to_json();
        assert!(s.execute("solid.pattern.rectangular", &invalid).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
    run(&mut s, "solid.pattern.rectangular", params);
    let st = s.model.state();
    let centres: Vec<_> = st.bodies.iter().filter(|b| b.name != "Plate").map(|b| b.body.exact_bounds().unwrap().center()).collect();
    assert_eq!(centres.len(), 6);
    for x in [10.0, 30.0] {
        for y in [10.0, 40.0, 70.0] {
            assert!(centres.iter().any(|p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6), "missing ({x}, {y}): {centres:?}");
        }
    }
}

#[test]
fn body_pattern_pinned_list_survives_save_and_redefine() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"width":1,"length":1,"height":1,"body_name":"Seed"}));
    let params = json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_names":["Pinned 1","Pinned 2"],"name":"Pattern1"});
    run(&mut s, "solid.pattern.rectangular", params.clone());
    assert_eq!(body_names(&s), ["Seed", "Pinned 1", "Pinned 2"]);
    let saved = serde_json::to_value(&s.doc).unwrap();
    let feature = saved["features"].as_array().unwrap().iter().find(|f| f["name"] == "Pattern1").unwrap();
    assert_eq!(feature["body_names"], json!(["Pinned 1", "Pinned 2"]));
    assert!(feature.get("body_name_template").is_none());
    s.doc = serde_json::from_value(saved).unwrap();
    s.refresh();
    assert_eq!(body_names(&s), ["Seed", "Pinned 1", "Pinned 2"]);
    run(&mut s, "timeline.redefine", json!({"feature":"Pattern1","command":"solid.pattern.rectangular","params":params}));
    assert_eq!(body_names(&s), ["Seed", "Pinned 1", "Pinned 2"]);
}

#[test]
fn rectangular_body_pattern_follows_a_reference_in_a_moved_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "center": [10, 0, 0], "body_name": "Seed"}));
    let part = run(&mut s, "component.create", json!({"name": "Guide", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 8, "height": 8, "corner": [100, -4, -4], "body_name": "Stop"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    for (kind, point, end) in [("face", [100, 0, 0], 100.0), ("edge", [100, 0, 4], 100.0)] {
        let mut params = json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 2, "body_name": kind, "offset1": 10});
        params["reference1"][kind] = json!(point);
        run(&mut s, "solid.pattern.rectangular", params);
        let x = s.model.state().body(kind).unwrap().body.exact_bounds().unwrap().center().x;
        assert!((x - (end - 10.0)).abs() < 1e-6, "{kind}: {x}");
    }
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [30, 0, 0]}));
    for name in ["face", "edge"] {
        let x = s.model.state().body(name).unwrap().body.exact_bounds().unwrap().center().x;
        assert!((x - 120.0).abs() < 1e-6, "{name} should follow the moved stop: {x}");
    }
}

#[test]
fn rectangular_pattern_measures_the_seed_at_its_resolved_from_face() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "startHeight", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": "startHeight", "corner": [0, 0, 0], "body_name": "Start"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 1, "corner": [30, 0, 99], "body_name": "Stop"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [1, 1], "p1": [3, 3]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Square", "from": [2, 2, 10], "distance": 10, "operation": "new", "name": "Seed feature", "body_name": "Seed"}),
    );
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Seed feature"], "dir1": [0, 0, 1], "count1": 2, "reference1": {"face": [32, 2, 100]}, "body_name": "Copy"}),
    );
    let center = |s: &Session, name| s.model.state().body(name).unwrap().body.exact_bounds().unwrap().center().z;
    assert!((center(&s, "Seed") - 15.0).abs() < 1e-6);
    assert!((center(&s, "Copy") - 100.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "startHeight", "expression": "20 mm"}));
    assert!((center(&s, "Seed") - 25.0).abs() < 1e-6);
    assert!((center(&s, "Copy") - 100.0).abs() < 1e-6);
}

#[test]
fn feature_body_name_templates_start_and_round_trip() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Block 1","name":"Seed"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_name_template":"Block {i}","body_name_start":2}),
    );
    assert_eq!(body_names(&s), ["Block 1", "Block 2", "Block 3"]);
    let saved = serde_json::to_value(&s.doc).unwrap();
    let pattern = saved["features"].as_array().unwrap().last().unwrap();
    assert_eq!(pattern["body_name_start"], 2);
    assert_eq!(pattern["body_name_template"], "Block {i}");
    s.doc = serde_json::from_value(saved).unwrap();
    s.refresh();
    assert_eq!(body_names(&s), ["Block 1", "Block 2", "Block 3"]);
}

/// #30356: copies of a feature that made a new body are named after that body, as body-pattern
/// copies are, and stay so through a count change and reopening.
#[test]
fn feature_pattern_copies_are_named_after_the_body_they_copy() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "mounts", "expression": "3", "unit": ""}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 0], "axis": "Z", "radius": 10, "height": 5, "operation": "new", "body_name": "mount", "name": "Mount"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Mount"], "dir1": [1, 0, 0], "count1": "mounts", "spacing1": 40}));
    assert_eq!(body_names(&s), ["mount", "mount (2)", "mount (3)"]);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(body_names(&reopened), ["mount", "mount (2)", "mount (3)"]);
    run(&mut s, "parameters.change", json!({"name": "mounts", "expression": "4"}));
    assert_eq!(body_names(&s), ["mount", "mount (2)", "mount (3)", "mount (4)"]);
}

/// A feature pattern of a body that only has a counted name names its copies counted too, as
/// before: the body gives no name of its own to copy (#30356).
#[test]
fn feature_pattern_copies_of_an_unnamed_body_stay_counted() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 10, "height": 5, "operation": "new", "name": "Mount"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Mount"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40}));
    assert_eq!(body_names(&s), ["Body1", "Body2", "Body3"]);
}

/// A rename of one copy of a feature pattern keeps its place and leaves how later copies are
/// numbered alone: a copy added by raising the quantity counts on from the highest stored
/// `mount (n)` (#30356).
#[test]
fn renaming_a_feature_pattern_copy_keeps_the_seed_numbering() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "mounts", "expression": "4", "unit": ""}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 0], "axis": "Z", "radius": 10, "height": 5, "operation": "new", "body_name": "mount", "name": "Mount"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Mount"], "dir1": [1, 0, 0], "count1": "mounts", "spacing1": 40}));
    assert_eq!(body_names(&s), ["mount", "mount (2)", "mount (3)", "mount (4)"]);
    run(&mut s, "body.rename", json!({"body": "mount (3)", "name": "Custom"}));
    run(&mut s, "parameters.change", json!({"name": "mounts", "expression": "5"}));
    assert_eq!(body_names(&s), ["mount", "mount (2)", "Custom", "mount (4)", "mount (5)"]);
}

/// A pattern names each copy after the body its tool built: a body a later Remove took away
/// leaves its copy `BodyN` instead of taking the surviving body's name (#30356).
#[test]
fn feature_pattern_copies_name_the_body_each_tool_built_after_a_removal() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profiles"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Profiles", "profiles": [0, 1], "distance": 5, "operation": "new", "body_name": "A", "name": "Posts"}),
    );
    assert_eq!(body_names(&s), ["A", "A (2)"]);
    run(&mut s, "solid.remove", json!({"bodies": ["A"]}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Posts"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40}));
    assert_eq!(body_names(&s), ["A (2)", "Body1", "A (2) (2)", "Body2", "A (2) (3)"]);
}

/// A name already in use is skipped, and a feature made without a name still gets `BodyN`.
#[test]
fn feature_pattern_copies_skip_taken_names_and_leave_other_naming_alone() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 0], "axis": "Z", "radius": 10, "height": 5, "operation": "new", "body_name": "mount", "name": "Mount"}),
    );
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [60, 0, 0], "operation": "new", "body_name": "mount (2)"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Mount"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40}));
    assert_eq!(body_names(&s), ["mount", "mount (2)", "mount (3)", "mount (4)"]);
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [120, 0, 0]}));
    assert_eq!(body_names(&s).last().map(String::as_str), Some("Body1"));
}

#[test]
fn feature_copy_names_keep_the_start_number_and_gaps_when_skipping() {
    let mut s = Session::default();
    for (feature, body, y) in [("First", "A", 0), ("Second", "B", 5)] {
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[0,y,0],"body_name":body,"name":feature}));
    }
    let command = "solid.pattern.rectangular";
    let mut params = json!({"features":["First","Second"],"dir1":[1,0,0],"spacing1":3,"count1":4,
        "body_name_template":"Copy {i} body {j}","body_name_start":7});
    let first = s.pattern_markers(command, &params).unwrap().into_iter().find(|m| m.slot == 2 && m.positions[0].y < 1.0).unwrap();
    let id = run(&mut s, command, params.clone())["feature"].as_u64().unwrap();
    let mut all = body_names(&s);
    all.sort();
    assert_eq!(all, ["A", "B", "Copy 7 body 1", "Copy 7 body 2", "Copy 8 body 1", "Copy 8 body 2", "Copy 9 body 1", "Copy 9 body 2"]);

    params["skip"] = json!([3]);
    params["skip_members"] = json!([first.member]);
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":command,"params":params}));
    let expected = ["A", "B", "Copy 7 body 2", "Copy 9 body 1", "Copy 9 body 2"];
    let names = |s: &Session| {
        let mut names = body_names(s);
        names.sort();
        names
    };
    assert_eq!(names(&s), expected);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(names(&reopened), expected);

    params["skip"] = json!([]);
    params["skip_members"] = json!([]);
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":command,"params":params}));
    assert_eq!(names(&s), all);
}

#[test]
fn body_name_start_zero_and_invalid_values() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed"}));
    let params = json!({"bodies":["Seed"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_name_template":"Block {i}","body_name_start":0});
    for start in [json!(-1), json!(1.5), json!("2"), json!(18446744073709551616.0), json!(u64::MAX)] {
        let mut invalid = params.clone();
        invalid["body_name_start"] = start;
        assert!(s.execute("solid.pattern.rectangular", &invalid).is_err());
    }
    run(&mut s, "solid.pattern.rectangular", params);
    assert_eq!(body_names(&s), ["Seed", "Block 0", "Block 1"]);
}

#[test]
fn feature_body_name_templates_require_body_index_for_multiple_bodies() {
    for indexed in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"A","name":"First"}));
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[0,5,0],"body_name":"B","name":"Second"}));
        let params = json!({"features":["First","Second"],"dir1":[1,0,0],"spacing1":3,"count1":3,"body_name_template":if indexed { "Copy {i} body {j}" } else { "Copy {i}" }});
        if indexed {
            run(&mut s, "solid.pattern.rectangular", params);
            let mut names = body_names(&s);
            names.sort();
            assert_eq!(names, ["A", "B", "Copy 1 body 1", "Copy 1 body 2", "Copy 2 body 1", "Copy 2 body 2"]);
        } else {
            let error = s.execute("solid.pattern.rectangular", &params).unwrap_err();
            assert!(error.to_string().contains("{j}"), "{error}");
        }
    }
}

#[test]
fn feature_templates_preserve_copy_face_and_edge_names_with_missed_cuts() {
    fn build(templated: bool) -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"}));
        run(&mut s, "solid.hole", json!({"position":[5,5,10],"diameter":2,"depth":10,"name":"Hole"}));
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[0,20,0],"body_name":"Seed","name":"SeedFeature"}));
        let mut params = json!({"features":["Hole","SeedFeature"],"dir1":[1,0,0],"spacing1":15,"count1":4,"name":"Pattern"});
        if templated {
            params["body_name_template"] = json!("Copy {i}");
            params["body_name_start"] = json!(7);
        }
        let reply = run(&mut s, "solid.pattern.rectangular", params);
        assert_eq!(reply["warning"], "3 of 3 cut copies remove no material");
        s
    }
    let plain = build(false);
    let named = build(true);
    let plain = plain.model.state();
    let named = named.model.state();
    assert_eq!(plain.bodies.len(), named.bodies.len());
    for (a, b) in plain.bodies.iter().zip(&named.bodies) {
        let mut a_faces = solidcraft_doc::naming::face_names(a).as_ref().clone();
        let mut b_faces = solidcraft_doc::naming::face_names(b).as_ref().clone();
        a_faces.sort();
        b_faces.sort();
        assert_eq!(a_faces, b_faces);
        let mut a_edges = solidcraft_doc::naming::edge_names(a);
        let mut b_edges = solidcraft_doc::naming::edge_names(b);
        a_edges.sort();
        b_edges.sort();
        assert_eq!(a_edges, b_edges);
    }
    assert_eq!(named.bodies.iter().skip(2).map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Copy 7", "Copy 8", "Copy 9"]);
}

#[test]
fn nested_feature_templates_number_outer_copies_and_each_body() {
    for copies in [1, 2] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Seed","name":"SeedFeature"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features":["SeedFeature"],"dir1":[1,0,0],"spacing1":3,"count1":3,"name":"Inner"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features":["Inner"],"dir1":[0,1,0],"spacing1":5,"count1":copies+1,"body_name_template":"Outer {i} body {j}","body_name_start":7}),
        );
        let names = body_names(&s);
        assert_eq!(names.len(), 3 + copies * 2);
        for i in 7..7 + copies {
            for j in 1..=2 {
                assert!(names.contains(&format!("Outer {i} body {j}")), "{names:?}");
            }
        }
    }
}

#[test]
fn feature_templates_handle_removed_and_split_bodies_by_identity() {
    for split in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":2,"height":2,"body_name":"A"}));
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[20,0,0],"body_name":"B"}));
        // The original cutter misses; its translated copy either bisects A or consumes B.
        let (length, corner, spacing) = if split { (2, -10, 14) } else { (4, -10, 29) };
        run(&mut s, "solid.box", json!({"length":length,"width":4,"height":4,"corner":[corner,-1,-1],"operation":"cut","name":"Cutter"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features":["Cutter"],"dir1":[1,0,0],"spacing1":spacing,"count1":2,"body_name_template":"Piece {i} {j}"}),
        );
        let names = body_names(&s);
        if split {
            assert!(names.contains(&"A".to_string()));
            assert!(names.contains(&"B".to_string()));
            assert!(names.contains(&"Piece 1 1".to_string()));
            assert_eq!(names.len(), 3);
        } else {
            assert_eq!(names, ["A"]);
        }
    }
}

/// A parts generator's guideway: a block made as a new body with a tapped hole on it, copied by a feature pattern whose
/// count is a parameter. The seed is "Block 1"; the copies are "Block 2".. through every count change, each with its thread.
#[test]
fn feature_template_names_a_block_with_its_tapped_hole_through_count_changes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "blocks", "expression": "3", "unit": ""}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Block 1", "name": "Block", "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Holes"}));
    run(&mut s, "sketch.point", json!({"point": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Holes", "thread": "M5", "depth": 8, "name": "Threads"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Block", "Threads"], "dir1": [1, 0, 0], "spacing1": 30, "count1": "blocks",
               "body_name_template": "Block {i}", "body_name_start": 2, "name": "Blocks"}),
    );
    for count in [3usize, 2, 4] {
        if count != 3 {
            run(&mut s, "parameters.change", json!({"changes": {"blocks": count.to_string()}}));
        }
        let mut names = body_names(&s);
        names.sort();
        let expected: Vec<String> = (1..=count).map(|i| format!("Block {i}")).collect();
        let threads = run(&mut s, "model.threads", json!({}))["threads"].as_array().cloned().unwrap_or_default();
        assert_eq!(names, expected, "count {count}: bodies {names:?}, threads {threads:?}");
        for name in &expected {
            assert_eq!(
                threads.iter().filter(|t| t["body"] == json!(name)).count(),
                1,
                "count {count}: {name}, bodies {names:?}, threads {threads:?}"
            );
        }
    }
}

#[test]
fn chained_component_pattern_of_rectangular_pattern_updates_parametrically() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "nx", "expression": "3", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "ny", "expression": "4", "unit": ""}));

    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "center": [10, 5, 5], "body_name": "PinBody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    run(&mut s, "component.create", json!({"name": "Sleeve"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 6, "base": [10, 5, 0], "body_name": "SleeveBody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    let rect = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({
            "components": ["Pin", "Sleeve"],
            "dir1": [1, 0, 0],
            "count1": "nx",
            "spacing1": 10,
            "dir2": [0, 1, 0],
            "count2": "ny",
            "spacing2": 10,
            "name": "RectCompPat"
        }),
    );
    let rect_id = rect["feature"].as_u64().expect("rect pattern feature");
    let rect_occs = rect["occurrences"].as_array().expect("rect occurrences");
    assert_eq!(rect_occs.len(), 22, "2 components * (3*4 - 1) copies: {rect}");
    let first_rect_occ = rect_occs[0].as_u64().unwrap();

    // Pattern the rectangular component pattern circularly (2x around Z at 360 deg -> 180 deg copy).
    let circ = run(
        &mut s,
        "solid.pattern.circular",
        json!({
            "features": ["RectCompPat"],
            "axis": "Z",
            "count": 2,
            "angle": "360 deg",
            "name": "CircCompPat"
        }),
    );
    let circ_id = circ["feature"].as_u64().expect("circ pattern feature");
    let circ_occs = circ["occurrences"].as_array().expect("circ occurrences");
    assert_eq!(circ_occs.len(), 24, "2 components * 12 occurrences rotated by 180 deg: {circ}");
    let first_circ_occ = circ_occs[0].as_u64().unwrap();

    let count_comp = |s: &Session, name: &str| -> usize {
        let comp_id = s.doc.resolve_component(name).unwrap().unwrap();
        s.doc.active_occurrences().filter(|o| o.component == comp_id).count()
    };
    assert_eq!(count_comp(&s, "Pin"), 24);
    assert_eq!(count_comp(&s, "Sleeve"), 24);

    // Verify Pin centroids lie at both +x/+y (10..30, 5..35) and mirrored/rotated -x/-y (-30..-10, -35..-5).
    let pin_centers = |s: &mut Session| -> Vec<(i64, i64)> {
        let measured = run(s, "inspect.measure", json!({}));
        let mut pts: Vec<(i64, i64)> = measured["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| b["name"].as_str().is_some_and(|n| n.starts_with("PinBody")))
            .map(|b| {
                let cx = (b["bbox"]["min"][0].as_f64().unwrap() + b["bbox"]["max"][0].as_f64().unwrap()) / 2.0;
                let cy = (b["bbox"]["min"][1].as_f64().unwrap() + b["bbox"]["max"][1].as_f64().unwrap()) / 2.0;
                (cx.round() as i64, cy.round() as i64)
            })
            .collect();
        pts.sort();
        pts
    };
    let mut expected_24 = Vec::new();
    for ix in 0..3 {
        for iy in 0..4 {
            let x = 10 + ix * 10;
            let y = 5 + iy * 10;
            expected_24.push((x, y));
            expected_24.push((-x, -y));
        }
    }
    expected_24.sort();
    assert_eq!(pin_centers(&mut s), expected_24);

    // Parametric shrink: 3x4 -> 2x2 automatically updates outer circular pattern to 2*2*2 = 8 per component.
    run(&mut s, "parameters.change", json!({"name": "nx", "expression": "2"}));
    run(&mut s, "parameters.change", json!({"name": "ny", "expression": "2"}));
    assert_eq!(count_comp(&s, "Pin"), 8);
    assert_eq!(count_comp(&s, "Sleeve"), 8);
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_rect_occ), "surviving inner occ keeps id");
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_circ_occ), "surviving outer occ keeps id");
    let mut expected_8 = Vec::new();
    for ix in 0..2 {
        for iy in 0..2 {
            let x = 10 + ix * 10;
            let y = 5 + iy * 10;
            expected_8.push((x, y));
            expected_8.push((-x, -y));
        }
    }
    expected_8.sort();
    assert_eq!(pin_centers(&mut s), expected_8);

    // Suppress outer -> 4 per component; unsuppress -> 8 per component with preserved ids.
    run(&mut s, "timeline.suppress", json!({"feature": circ_id, "suppressed": true}));
    assert_eq!(count_comp(&s, "Pin"), 4);
    assert_eq!(count_comp(&s, "Sleeve"), 4);
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_circ_occ), "inactive outer occ stays stored");
    run(&mut s, "timeline.suppress", json!({"feature": circ_id, "suppressed": false}));
    assert_eq!(count_comp(&s, "Pin"), 8);
    assert_eq!(count_comp(&s, "Sleeve"), 8);
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_circ_occ), "reactivated outer occ keeps id");

    // Rollback between RectCompPat and CircCompPat -> 4 per component; roll to end -> 8 per component.
    let circ_pos = s.doc.feature_index(circ_id).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": circ_pos}));
    assert_eq!(count_comp(&s, "Pin"), 4);
    assert_eq!(count_comp(&s, "Sleeve"), 4);
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    assert_eq!(count_comp(&s, "Pin"), 8);
    assert_eq!(count_comp(&s, "Sleeve"), 8);
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_circ_occ), "rolled-back outer occ keeps id");

    // Suppress inner RectCompPat -> only the 1 seed per component remains active; unsuppress -> 8 per component.
    run(&mut s, "timeline.suppress", json!({"feature": rect_id, "suppressed": true}));
    assert_eq!(count_comp(&s, "Pin"), 1);
    assert_eq!(count_comp(&s, "Sleeve"), 1);
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_rect_occ), "inactive inner occ stays stored");
    run(&mut s, "timeline.suppress", json!({"feature": rect_id, "suppressed": false}));
    assert_eq!(count_comp(&s, "Pin"), 8);
    assert_eq!(count_comp(&s, "Sleeve"), 8);
    assert!(s.doc.occurrences.iter().any(|o| o.id == first_rect_occ), "reactivated inner occ keeps id");
}

/// A pattern of a component pattern places occurrences, which can't be skipped one by one, as a
/// pattern of components can't. Asking to skip one says so, instead of saying the component
/// pattern can't be patterned at all, which it can.
#[test]
fn a_pattern_of_a_component_pattern_refuses_skips_for_what_they_are() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "center": [10, 0, 5], "body_name": "PinBody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Row"}));
    let ring = json!({"features": ["Row"], "axis": "Z", "count": 4});
    for (key, value) in [("skip", json!([2])), ("skip_members", json!([[3, "Row", 0]]))] {
        let mut p = ring.clone();
        p[key] = value;
        let error = reject_pattern_without_changing_design(&mut s, "solid.pattern.circular", &p);
        assert!(error.contains("skipping instances is available for features and bodies"), "{key}: {error}");
    }
    let placed = run(&mut s, "solid.pattern.circular", ring);
    assert_eq!(placed["occurrences"].as_array().map(Vec::len), Some(6), "two pins turned three times: {placed}");
}

#[test]
fn chained_component_pattern_validates_inputs_and_cross_component_frames() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "BaseBox"}));
    run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
    let sub_occ = s.doc.occurrences.last().unwrap().id;
    run(&mut s, "component.create", json!({"name": "Peg", "parent": "Sub", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "center": [10, 0, 2], "body_name": "PegBody"}));
    run(&mut s, "component.activate", json!({"component": "Sub"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Peg"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "SubRectPat"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": sub_occ, "translate": [100, 0, 0]}));
    run(&mut s, "component.capture_position", json!({}));

    // Mixing component pattern with solid feature or join: true must fail cleanly.
    let mixed = s.execute("solid.pattern.circular", &json!({"features": ["SubRectPat", "BaseBox"], "axis": "Z", "count": 2})).unwrap_err();
    assert!(mixed.to_string().contains("cannot be mixed"), "{mixed}");
    let joined = s.execute("solid.pattern.circular", &json!({"features": ["SubRectPat"], "axis": "Z", "count": 2, "join": true})).unwrap_err();
    assert!(joined.to_string().contains("joins bodies"), "{joined}");

    // Outer circular pattern in root rotates Sub's 2 occurrences (world x = 110, 120) by 180 deg to x = -110, -120.
    let circ = run(&mut s, "solid.pattern.circular", json!({"features": ["SubRectPat"], "axis": "Z", "count": 2, "angle": "360 deg"}));
    assert_eq!(circ["occurrences"].as_array().map(Vec::len), Some(2), "{circ}");
    let measured = run(&mut s, "inspect.measure", json!({}));
    let mut peg_xs: Vec<i64> = measured["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["name"].as_str().is_some_and(|n| n.starts_with("PegBody")))
        .map(|b| ((b["bbox"]["min"][0].as_f64().unwrap() + b["bbox"]["max"][0].as_f64().unwrap()) / 2.0).round() as i64)
        .collect();
    peg_xs.sort();
    assert_eq!(peg_xs, vec![-120, -110, 110, 120]);
}

#[test]
fn circular_pattern_of_rectangular_body_pattern_duplicates_all_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 6, "center": [20, 5, 3], "body_name": "Block"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "dir2": [0, 1, 0], "count2": 2, "spacing2": 10, "name": "BodyRectPat"}),
    );
    let circ = run(&mut s, "solid.pattern.circular", json!({"features": ["BodyRectPat"], "axis": "Z", "count": 2, "angle": "360 deg"}));
    assert!(circ["warning"].is_null(), "{circ}");

    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 8, "4 from BodyRectPat + 4 from circular pattern: {measured}");
    let mut centers: Vec<(i64, i64)> = measured["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            let cx = (b["bbox"]["min"][0].as_f64().unwrap() + b["bbox"]["max"][0].as_f64().unwrap()) / 2.0;
            let cy = (b["bbox"]["min"][1].as_f64().unwrap() + b["bbox"]["max"][1].as_f64().unwrap()) / 2.0;
            (cx.round() as i64, cy.round() as i64)
        })
        .collect();
    centers.sort();
    assert_eq!(centers, vec![(-30, -15), (-30, -5), (-20, -15), (-20, -5), (20, 5), (20, 15), (30, 5), (30, 15)]);

    // Joined rectangular body pattern -> circular pattern with `join: true` merges overlapping copies cleanly.
    let mut s2 = Session::default();
    run(&mut s2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, -5, 0], "body_name": "Tab"}));
    run(
        &mut s2,
        "solid.pattern.rectangular",
        json!({"bodies": ["Tab"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 6, "join": true, "name": "JoinedRectPat"}),
    );
    let circ_joined =
        run(&mut s2, "solid.pattern.circular", json!({"features": ["JoinedRectPat"], "axis": "Z", "count": 2, "angle": "360 deg", "join": true}));
    assert!(circ_joined["warning"].is_null(), "{circ_joined}");
    let m2 = run(&mut s2, "inspect.measure", json!({}));
    assert_eq!(m2["body_count"], 2, "each 16x10x10 side is disjoint across Z: {m2}");
    assert!(rel(volume(&mut s2), 2.0 * 16.0 * 10.0 * 10.0) < 1e-6);
}

#[test]
fn circular_pattern_can_skip_one_body_from_a_source_pattern() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 6, "center": [20, 5, 3], "body_name": "Block"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "BodyRectPat"}));
    let command = "solid.pattern.circular";
    let params = json!({"features": ["BodyRectPat"], "axis": "Z", "count": 2, "angle": "360 deg", "skip_members": [[2, "BodyRectPat", 0]]});
    let preview = s.pattern_marker_info_for_edit(command, &params, None).unwrap();
    assert_eq!(preview.markers.len(), 2);
    let result = run(&mut s, command, params);
    assert!(result["warning"].is_null(), "{result}");
    let mut xs: Vec<_> = s.model.state().bodies.iter().map(|b| b.body.exact_bounds().unwrap().center().x.round() as i64).collect();
    xs.sort_unstable();
    assert_eq!(xs, [-30, 20, 30]);
}

#[test]
fn circular_pattern_of_rectangular_feature_pattern_duplicates_patterned_cuts() {
    use crate::Vec3;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [-50, -50, 0], "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, 15], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "PocketSketch", "through_all": true, "operation": "cut", "name": "Pocket"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15, "dir2": [0, 1, 0], "count2": 2, "spacing2": 15, "name": "FeatRectPat"}),
    );
    let circ = run(&mut s, "solid.pattern.circular", json!({"features": ["Pocket", "FeatRectPat"], "axis": "Z", "count": 2, "angle": "360 deg"}));
    assert!(circ["warning"].is_null(), "{circ}");

    let st = s.world_state().unwrap();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies[0].body;
    for (x, y) in [(15.0, 15.0), (30.0, 15.0), (15.0, 30.0), (30.0, 30.0), (-15.0, -15.0), (-30.0, -15.0), (-15.0, -30.0), (-30.0, -30.0)] {
        assert_eq!(body.classify_point(Vec3::new(x, y, 5.0)).unwrap(), solidcraft_kernel::PointClass::Outside, "hole at ({x}, {y})");
    }
    let hole_vol = PI * 4.0 * 10.0;
    assert!(rel(volume(&mut s), 100_000.0 - 8.0 * hole_vol) < 1e-5);
}

/// Mirroring a sheet-metal Fold copies the bend onto the mirrored bend line, flipping the side
/// that stays so both ends fold symmetrically in the same direction, tracks parameter edits, and
/// unfolds cleanly in a flat pattern (#25429).
#[test]
fn mirror_sheet_fold_makes_symmetric_bends_and_unfolds() {
    for (flip, expect_down) in [(false, false), (true, true)] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "a", "expression": "90 deg"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -30], "p1": [50, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
        run(
            &mut s,
            "sheet.fold",
            json!({"points": [[30, -30, 0], [30, 30, 0]], "angle": "a", "position": "centerline", "flip": flip, "fixed": [0, 0, 0], "name": "Fold1"}),
        );
        let one_bend = run(&mut s, "inspect.measure", json!({}));
        let z_min_1 = one_bend["bodies"][0]["bbox"]["min"][2].as_f64().unwrap();
        let z_max_1 = one_bend["bodies"][0]["bbox"]["max"][2].as_f64().unwrap();

        let mir = run(&mut s, "solid.mirror", json!({"features": ["Fold1"], "plane": "YZ"}));
        assert!(mir["warning"].is_null(), "flip={flip}: {mir}");

        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "mirror stays one sheet body: {m}");
        let bb = &m["bodies"][0]["bbox"];
        let (x_min, x_max) = (bb["min"][0].as_f64().unwrap(), bb["max"][0].as_f64().unwrap());
        let (z_min, z_max) = (bb["min"][2].as_f64().unwrap(), bb["max"][2].as_f64().unwrap());
        assert!((x_min + x_max).abs() < 1e-4, "flip={flip}: mirrored bends must be symmetric in X: [{x_min}, {x_max}]");
        assert!((z_min - z_min_1).abs() < 1e-4 && (z_max - z_max_1).abs() < 1e-4, "flip={flip}: z [{z_min}, {z_max}] vs [{z_min_1}, {z_max_1}]");
        if expect_down {
            assert!(z_min < -10.0, "flip=true bends downward: {z_min}");
        } else {
            assert!(z_max > 10.0, "flip=false bends upward: {z_max}");
        }

        // Parametric edit to Fold1 updates both the original and mirrored bends symmetrically.
        run(&mut s, "parameters.change", json!({"changes": {"a": "60 deg"}}));
        let m60 = run(&mut s, "inspect.measure", json!({}));
        let bb60 = &m60["bodies"][0]["bbox"];
        let (x60_min, x60_max) = (bb60["min"][0].as_f64().unwrap(), bb60["max"][0].as_f64().unwrap());
        assert!((x60_min + x60_max).abs() < 1e-4, "flip={flip}: edited angle stays symmetric: [{x60_min}, {x60_max}]");
        assert!(x60_max > x_max + 2.0, "60 deg fold spans wider than 90 deg: {x60_max} vs {x_max}");

        // Flat pattern unfolds both bends and recovers the 100 x 60 blank.
        let flat = run(&mut s, "sheet.flat_pattern", json!({}));
        assert_eq!(flat["bends"].as_array().unwrap().len(), 2, "two bends in flat pattern: {flat}");
        assert!((flat["blank_size_mm"][0].as_f64().unwrap() - 100.0).abs() < 1e-2, "{flat}");
        assert!((flat["blank_size_mm"][1].as_f64().unwrap() - 60.0).abs() < 1e-2, "{flat}");
    }
}

/// A mirrored Fold of 180° lays the plate's other end back over it too: both ends fold back by
/// half a turn, their legs parallel to the plate, and the flat pattern is the 100 x 60 blank with
/// two bends of 180°. Default rule: T 2.5, R 2.5, K 0.44.
#[test]
fn mirror_sheet_fold_of_180_degrees_folds_both_ends_back() {
    let (t, r, k) = (2.5, 2.5, 0.44);
    let ba = PI * (r + k * t);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -30], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
    run(&mut s, "sheet.fold", json!({"points": [[30, -30, 0], [30, 30, 0]], "angle": "180 deg", "fixed": [0, 0, 0], "name": "Fold1"}));
    let mir = run(&mut s, "solid.mirror", json!({"features": ["Fold1"], "plane": "YZ"}));
    assert!(mir["warning"].is_null(), "{mir}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    // Each end: the zone starts BA/2 short of x = ±30 and the bend's outside reaches R + T past
    // that; the leg lies 2R above the plate.
    let bb = &m["bodies"][0]["bbox"];
    let at = |end: &str, i: usize| bb[end][i].as_f64().unwrap_or(f64::NAN);
    let reach = 30.0 - ba / 2.0 + r + t;
    assert!((at("max", 0) - reach).abs() < 1e-6 && (at("min", 0) + reach).abs() < 1e-6, "{bb}");
    assert!((at("max", 2) - at("min", 2) - (2.0 * t + 2.0 * r)).abs() < 1e-6, "{bb}");
    // Each bend turns its zone's flat BA·T·60 into π·T·(R + T/2)·60.
    let want = 15000.0 + 2.0 * 60.0 * (PI * t * (r + t / 2.0) - ba * t);
    assert!(rel(volume(&mut s), want) < 1e-6, "{} vs {want}", volume(&mut s));
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let bends = flat["bends"].as_array().cloned().unwrap_or_default();
    assert!(bends.len() == 2 && bends.iter().all(|b| (b["angle_deg"].as_f64().unwrap_or(0.0) - 180.0).abs() < 1e-9), "{flat}");
    assert!((flat["blank_size_mm"][0].as_f64().unwrap_or(0.0) - 100.0).abs() < 1e-6, "{flat}");
    assert!((flat["blank_size_mm"][1].as_f64().unwrap_or(0.0) - 60.0).abs() < 1e-6, "{flat}");
}

/// Circularly patterning a sheet-metal Fold folds every petal along its rotated bend line,
/// assigns distinct persistent panel names to every copy, and unfolds all bends (#25429).
#[test]
fn circular_pattern_sheet_fold_folds_every_petal_and_keeps_distinct_panel_names() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cross"}));
    run(
        &mut s,
        "sketch.line",
        json!({
            "points": [
                [15, -10], [40, -10], [40, 10], [15, 10],
                [10, 15], [10, 40], [-10, 40], [-10, 15],
                [-15, 10], [-40, 10], [-40, -10], [-15, -10],
                [-10, -15], [-10, -40], [10, -40], [10, -15],
                [15, -10]
            ],
            "infer": false
        }),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Cross"}));
    run(&mut s, "sheet.fold", json!({"points": [[20, -10, 0], [20, 10, 0]], "angle": "90 deg", "fixed": [0, 0, 0], "name": "Fold1"}));
    let one = run(&mut s, "inspect.measure", json!({}));
    let z_max_1 = one["bodies"][0]["bbox"]["max"][2].as_f64().unwrap();

    let pat = run(&mut s, "solid.pattern.circular", json!({"features": ["Fold1"], "axis": "Z", "count": 4, "angle": "360 deg"}));
    assert!(pat["warning"].is_null(), "{pat}");

    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let bb = &m["bodies"][0]["bbox"];
    let (x_min, x_max) = (bb["min"][0].as_f64().unwrap(), bb["max"][0].as_f64().unwrap());
    let (y_min, y_max) = (bb["min"][1].as_f64().unwrap(), bb["max"][1].as_f64().unwrap());
    let z_max = bb["max"][2].as_f64().unwrap();
    assert!((x_min + x_max).abs() < 1e-4 && (y_min + y_max).abs() < 1e-4, "4-petal folds symmetric: x=[{x_min},{x_max}] y=[{y_min},{y_max}]");
    assert!((x_max - y_max).abs() < 1e-4, "4-petal folds equal in X and Y: {x_max} vs {y_max}");
    assert!(x_max < 25.0 && (z_max - z_max_1).abs() < 1e-4, "all 4 petals bent up: x_max={x_max}, z_max={z_max} vs {z_max_1}");

    let st = s.model.state();
    let names: std::collections::BTreeSet<&str> = st.surface_sheets[0].sheet.panels.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names.len(), 5, "hub + 4 folded petals have distinct panel names: {names:?}");

    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    assert_eq!(flat["bends"].as_array().unwrap().len(), 4, "four bends in flat pattern: {flat}");
}

/// Rectangularly patterning a sheet-metal Fold replays copies in pattern order against the sheet
/// left by earlier folds, and a copy whose bend line lands off the sheet reports a clean geometric
/// error rather than refusing the feature type (#25429).
#[test]
fn rectangular_pattern_sheet_fold_applies_copies_in_order() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank"}));
    run(&mut s, "sheet.fold", json!({"points": [[35, 0, 0], [35, 60, 0]], "angle": "90 deg", "fixed": [70, 30, 0], "name": "Fold1"}));
    let pat = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Fold1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": "20 mm"}));
    assert!(pat["warning"].is_null(), "{pat}");

    let st = s.model.state();
    assert_eq!(st.surface_sheets[0].sheet.panels.len(), 3, "two sequential folds produce 3 panels");
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    assert_eq!(flat["bends"].as_array().unwrap().len(), 2, "two sequential bends unfold: {flat}");

    // Mirroring across YZ on a blank in x=[0, 100] puts the copy at x=-35 (off the sheet):
    // fails cleanly on geometry, not "cannot be patterned or mirrored yet".
    let err = s.execute("solid.mirror", &json!({"features": ["Fold1"], "plane": "YZ"})).unwrap_err().to_string();
    assert!(err.contains("flat face of the sheet"), "expected geometric refusal, got: {err}");

    // Translating a fold line along its own direction onto a second coplanar sheet lands on the
    // second sheet rather than falsely matching the source sheet via the infinite line.
    let mut s2 = Session::default();
    run(&mut s2, "sketch.create", json!({"plane": "XY", "name": "Blank1"}));
    run(&mut s2, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s2, "sketch.finish", json!({}));
    run(&mut s2, "sheet.flange", json!({"sketch": "Blank1"}));
    run(&mut s2, "sketch.create", json!({"plane": "XY", "name": "Blank2"}));
    run(&mut s2, "sketch.rectangle.two_point", json!({"p0": [0, 100], "p1": [100, 160]}));
    run(&mut s2, "sketch.finish", json!({}));
    run(&mut s2, "sheet.flange", json!({"sketch": "Blank2"}));
    run(&mut s2, "sheet.fold", json!({"points": [[35, 0, 0], [35, 60, 0]], "angle": "90 deg", "fixed": [70, 30, 0], "name": "Fold1"}));
    let pat2 = run(&mut s2, "solid.pattern.rectangular", json!({"features": ["Fold1"], "dir1": [0, 1, 0], "count1": 2, "spacing1": "100 mm"}));
    assert!(pat2["warning"].is_null(), "{pat2}");
    let st2 = s2.model.state();
    assert_eq!(st2.surface_sheets.len(), 2);
    assert_eq!(st2.surface_sheets[0].sheet.panels.len(), 2, "source sheet keeps its single fold");
    assert_eq!(st2.surface_sheets[1].sheet.panels.len(), 2, "second sheet receives the translated fold");
}

/// Regression (#25967): raising a pattern's count parameter after saving/reopening gives the newly
/// added copies the source body's appearance, including `STYLED_ITEM` entries in STEP export, and
/// rolls back cleanly with `edit.undo`.
#[test]
fn pattern_copies_added_by_raising_count_parameter_inherit_source_appearance() {
    let dir = std::env::temp_dir().join(format!("solidcraft-test-25967-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let sc_path = dir.join("pegs.sc");
    let step_path = dir.join("pegs_k5.step");

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "2", "unit": ""}));
    run(
        &mut s,
        "solid.box",
        json!({"length": "2 mm", "width": "2 mm", "height": "3 mm", "corner": [0, 0, 0], "operation": "new", "body_name": "peg_1"}),
    );
    run(&mut s, "appearance.assign", json!({"bodies": ["peg_1"], "color": "#ff8000"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["peg_1"], "dir1": [1, 0, 0], "count1": "k", "spacing1": "5 mm", "body_name_template": "peg_{i}", "body_name_start": 2}),
    );
    let orange = s.doc.appearances.bodies.get("peg_1").cloned().expect("peg_1 is orange");
    assert_eq!(s.doc.appearances.bodies.get("peg_2"), Some(&orange));
    run(&mut s, "file.save", json!({"path": sc_path.to_str().unwrap()}));

    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": sc_path.to_str().unwrap()}));
    let evals_before = reopened.evaluations;
    run(&mut reopened, "parameters.change", json!({"name": "k", "expression": "5"}));
    assert_eq!(reopened.evaluations, evals_before + 1, "inheriting copy appearances must not trigger a second refresh");

    let st = reopened.model.state();
    for name in ["peg_1", "peg_2", "peg_3", "peg_4", "peg_5"] {
        assert_eq!(reopened.doc.appearances.bodies.get(name), Some(&orange), "{name} should inherit appearance");
        let mb = st.body(name).unwrap_or_else(|| panic!("missing body {name}"));
        assert_eq!(reopened.doc.model_body_look(mb), Some(orange.clone()), "{name} model_body_look");
    }

    run(&mut reopened, "file.export_step", json!({"path": step_path.to_str().unwrap()}));
    let step = std::fs::read_to_string(&step_path).expect("read exported STEP");
    let mut brep_ids = std::collections::BTreeMap::new();
    for line in step.lines() {
        if let Some(rest) = line.strip_prefix('#')
            && let Some((id, tail)) = rest.split_once("=MANIFOLD_SOLID_BREP('")
            && let Some((name, _)) = tail.split_once('\'')
        {
            brep_ids.insert(name.to_string(), format!("#{id})"));
        }
    }
    for name in ["peg_1", "peg_2", "peg_3", "peg_4", "peg_5"] {
        let target = brep_ids.get(name).unwrap_or_else(|| panic!("STEP missing MANIFOLD_SOLID_BREP for {name}"));
        let styled = step.lines().any(|line| line.contains("STYLED_ITEM(") && line.contains(target));
        assert!(styled, "STEP missing STYLED_ITEM for {name} ({target})");
    }

    run(&mut reopened, "edit.undo", json!({}));
    assert_eq!(reopened.doc.appearances.bodies.get("peg_1"), Some(&orange));
    assert_eq!(reopened.doc.appearances.bodies.get("peg_2"), Some(&orange));
    for name in ["peg_3", "peg_4", "peg_5"] {
        assert!(!reopened.doc.appearances.bodies.contains_key(name), "undo must revert {name} appearance");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression (#25967): parameter-, configuration-, and unsuppress-driven pattern growth inherits
/// source appearances for new copies while preserving existing copy overrides and explicit clears.
#[test]
fn pattern_count_parameter_preserves_existing_copy_overrides_and_clears() {
    // 1) Existing overrides and explicit clears survive raising `k`; new copies inherit orange.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "3", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 3, "corner": [0, 0, 0], "operation": "new", "body_name": "peg_1"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["peg_1"], "color": "#ff8000"}));
    let pat = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["peg_1"], "dir1": [1, 0, 0], "count1": "k", "spacing1": 5, "body_name_template": "peg_{i}", "body_name_start": 2}),
    )["feature"]
        .as_u64()
        .unwrap();
    let orange = s.doc.appearances.bodies.get("peg_1").cloned().unwrap();
    run(&mut s, "appearance.assign", json!({"bodies": ["peg_2"], "color": "#00aa44"}));
    let green = s.doc.appearances.bodies.get("peg_2").cloned().unwrap();
    run(&mut s, "appearance.assign", json!({"bodies": ["peg_3"]}));
    assert_eq!(s.doc.appearances.bodies.get("peg_3"), None);

    run(&mut s, "parameters.change", json!({"name": "k", "expression": "5"}));
    assert_eq!(s.doc.appearances.bodies.get("peg_2"), Some(&green), "explicit override on peg_2 preserved");
    assert_eq!(s.doc.appearances.bodies.get("peg_3"), None, "explicit clear on peg_3 preserved");
    assert_eq!(s.doc.appearances.bodies.get("peg_4"), Some(&orange), "new peg_4 inherits orange");
    assert_eq!(s.doc.appearances.bodies.get("peg_5"), Some(&orange), "new peg_5 inherits orange");

    // 2) Raising `k` while the pattern is suppressed then unsuppressing colours only new copies.
    run(&mut s, "timeline.suppress", json!({"feature": pat, "suppressed": true}));
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "6"}));
    run(&mut s, "timeline.suppress", json!({"feature": pat, "suppressed": false}));
    assert_eq!(s.doc.appearances.bodies.get("peg_2"), Some(&green));
    assert_eq!(s.doc.appearances.bodies.get("peg_3"), None);
    assert_eq!(s.doc.appearances.bodies.get("peg_6"), Some(&orange), "peg_6 added while suppressed inherits orange");

    // 3) Starting at `k = 1` (zero initial copies) + multi-body + circular + config row activation.
    let mut multi = Session::default();
    run(&mut multi, "parameters.add", json!({"name": "k", "expression": "1", "unit": ""}));
    run(&mut multi, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "operation": "new", "body_name": "Base"}));
    run(&mut multi, "solid.cylinder", json!({"diameter": 3, "height": 8, "base": [0, 12, 0], "operation": "new", "body_name": "Post"}));
    run(&mut multi, "appearance.assign", json!({"bodies": ["Post"], "color": "#cc2222"}));
    let red = multi.doc.appearances.bodies.get("Post").cloned().unwrap();
    run(&mut multi, "solid.pattern.rectangular", json!({"bodies": ["Base", "Post"], "dir1": [1, 0, 0], "count1": "k", "spacing1": 15}));
    run(
        &mut multi,
        "solid.pattern.circular",
        json!({"bodies": ["Post"], "axis": {"origin": [-20, 12, 0], "dir": [0, 0, 1]}, "count": "k", "angle": "180 deg"}),
    );
    run(&mut multi, "config.column", json!({"param": "k"}));
    run(&mut multi, "config.row", json!({"name": "Three", "values": {"k": "3"}}));
    run(&mut multi, "config.activate", json!({"row": "Three"}));
    for copy in ["Base (2)", "Base (3)"] {
        assert_eq!(multi.doc.appearances.bodies.get(copy), None, "{copy} source was unstyled");
    }
    for copy in ["Post (2)", "Post (3)"] {
        assert_eq!(multi.doc.appearances.bodies.get(copy), Some(&red), "{copy} should inherit red");
    }
    let circ_id = multi.doc.features.last().unwrap().id;
    let circ_copies: Vec<String> = multi.model.state().bodies.iter().filter(|b| b.feature == circ_id).map(|b| b.name.clone()).collect();
    assert_eq!(circ_copies.len(), 2);
    for copy in circ_copies {
        assert_eq!(multi.doc.appearances.bodies.get(&copy), Some(&red), "circular copy {copy} should inherit red");
    }
}

/// A pattern copy of a seed in a group nothing fixed reaches is afloat with its seed, and so is
/// what a joint places from the copy: the chain floats and a drive refuses it (#26373).
#[test]
fn pattern_copies_of_a_floating_seed_float_with_it() {
    let mut s = Session::default();
    let base = run(&mut s, "component.create", json!({"name": "Base", "activate": true}))["occurrence"].as_u64().expect("base");
    run(&mut s, "solid.box", json!({"length": 50, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let arm = run(&mut s, "component.create", json!({"name": "Arm", "activate": true}))["occurrence"].as_u64().expect("arm");
    run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    // The anchored group: Base is grounded, so Arm is placed from it, and later groups are the
    // ones nothing fixed reaches.
    run(
        &mut s,
        "joint.as_built",
        json!({"name": "Shoulder", "a": base, "b": arm, "type": "revolute", "at": {"occurrence": base, "point": [0, 0, 10], "z": [0, 0, 1]}}),
    );
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "activate": true}))["occurrence"].as_u64().expect("pin");
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let rig = run(&mut s, "component.create", json!({"name": "Rig", "activate": true}))["occurrence"].as_u64().expect("rig");
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    // A group of its own, joined to nothing grounded: Rig holds still, Pin is placed afloat.
    run(
        &mut s,
        "joint.as_built",
        json!({"name": "Hinge", "a": rig, "b": pin, "type": "revolute", "at": {"occurrence": rig, "point": [5, 5, 10], "z": [0, 0, 1]}}),
    );
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15}));
    let copy = pattern["occurrences"][0].as_u64().expect("copy");
    let cap = run(&mut s, "component.create", json!({"name": "Cap", "activate": true}))["occurrence"].as_u64().expect("cap");
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 4}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.as_built",
        json!({"name": "Mount", "a": copy, "b": cap, "type": "rigid", "at": {"occurrence": copy, "point": [15, 0, 10], "z": [0, 0, 1]}}),
    );
    // The copy floats with its seed, so the part the joint places from the copy floats too.
    let floating = run(&mut s, "joint.list", json!({}))["floating"].clone();
    let names: Vec<String> = floating
        .as_array()
        .expect("floating")
        .iter()
        .flat_map(|c| c["occurrences"].as_array().expect("occurrences").iter().map(|o| o.as_str().unwrap_or_default().to_string()))
        .collect();
    assert!(names.iter().any(|n| n == "Cap:1"), "the part joined to a copy of a floating seed floats too: {names:?}");
    // That chain does not move, and the reply says what it is joined to nothing through.
    let d = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 30}));
    assert_eq!(d["moved"], json!(false), "a floating chain does not move: {d}");
    assert_eq!(d["unconnected"], json!("Rig:1"), "{d}");
}

#[test]
fn rectangular_pattern_zero_direction_gives_clear_error() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Seed"}));
    let err1 =
        s.execute("solid.pattern.rectangular", &json!({"bodies": ["Seed"], "dir1": [0, 0, 0], "count1": 2, "spacing1": 15})).unwrap_err().to_string();
    assert!(err1.contains("first pattern direction must be non-zero and finite"), "{err1}");

    let err2 = s
        .execute(
            "solid.pattern.rectangular",
            &json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15, "dir2": [0, 0, 0], "count2": 2, "spacing2": 15}),
        )
        .unwrap_err()
        .to_string();
    assert!(err2.contains("second pattern direction must be non-zero and finite"), "{err2}");
}

/// #28849: `separate_placements` reads the design's frames and placements once, and again after
/// each separation, instead of for every body; the answers stay the previous code's.
mod combine_placement_reads {
    use serde_json::json;

    use super::super::{COMBINE_DESIGN_READS, Result, Vec3, bad, combine_frames, combine_placements, separate_placements};
    use super::*;

    /// The previous `separate_placements`, reading the design for every body (reference).
    fn reference(
        s: &mut Session,
        cmd: &str,
        target: &str,
        tools: Vec<String>,
        keep_tools: bool,
        join: bool,
    ) -> Result<(String, Vec<String>, Vec<(String, String, Vec3)>)> {
        let wanted: Vec<(String, bool)> = std::iter::once((target.to_string(), true)).chain(tools.iter().map(|t| (t.clone(), false))).collect();
        let frames = combine_frames(s);
        let mut keys: Vec<_> =
            wanted.iter().map(|(n, t)| (n.clone(), *t, frames.iter().find(|f| f.0 == *n).map(|f| (f.2, f.3.clone(), f.1.clone())))).collect();
        let (mut done, mut names, mut target_component) = (Vec::new(), Vec::new(), None);
        for i in 0..keys.len() {
            let (name, is_target, key) = keys[i].clone();
            let Some((comp, path, source)) = key else {
                names.push(name);
                continue;
            };
            let shared = combine_placements(s).iter().filter(|(c, ..)| *c == comp).count() > 1;
            let own = if is_target { s.active_component == comp } else { keep_tools || Some(comp) == target_component };
            let kept_tool = !is_target && !join && combine_frames(s).iter().any(|f| f.0 == name && f.0 != f.1);
            if !shared || own || kept_tool {
                if is_target {
                    target_component = Some(comp);
                }
                let current = combine_frames(s).into_iter().find(|f| f.2 == comp && f.3 == path && f.1 == source);
                names.push(current.map(|f| if is_target { f.1 } else { f.0 }).unwrap_or(name));
                continue;
            }
            let Some(world) = combine_frames(s).iter().find(|f| f.2 == comp && f.3 == path && f.1 == source).map(|f| f.4) else {
                names.push(name);
                continue;
            };
            let [occurrence] = path.as_slice() else {
                return Err(bad(
                    cmd,
                    format!("`{name}` is placed inside an assembly that is placed more than once: make that placement independent first"),
                ));
            };
            let occurrence = *occurrence;
            if s.doc.assembly.joints.iter().any(|j| j.a.occurrences().chain(j.b.occurrences()).any(|o| o == occurrence)) {
                return Err(bad(
                    cmd,
                    format!("`{name}` is a placement with a joint: remove its joints first, as making it independent would delete them"),
                ));
            }
            let bodies: Vec<String> = combine_frames(s).into_iter().filter(|f| f.2 == comp && f.3 == path).map(|f| f.1).collect();
            let index = bodies.iter().position(|b| *b == source);
            let made = s.execute("component.paste_new", &json!({"component": comp, "occurrence": occurrence}))?;
            let copy_comp = made["component"].as_u64().ok_or_else(|| bad(cmd, format!("`{name}` could not be copied")))?;
            let first = made["occurrence"].as_u64().map(|o| vec![o]);
            s.doc_mut().remove_occurrences(&std::collections::BTreeSet::from([occurrence]));
            s.refresh();
            let frames = combine_frames(s);
            let found = frames.iter().filter(|f| f.2 == copy_comp && first.as_ref().is_none_or(|p| f.3.last() == p.last())).nth(index.unwrap_or(0));
            let copy = found.map(|f| f.0.clone()).ok_or_else(|| bad(cmd, format!("`{name}` could not be found in its copy")))?;
            // A later body of the placement that is gone is the copy's.
            let copies: Vec<_> = frames.iter().filter(|f| f.2 == copy_comp && first.as_ref().is_none_or(|p| f.3.last() == p.last())).collect();
            for later in keys.iter_mut().skip(i + 1) {
                let Some((c, p, b)) = &later.2 else { continue };
                if *c == comp
                    && *p == path
                    && let Some(theirs) = bodies.iter().position(|x| x == b).and_then(|k| copies.get(k))
                {
                    later.2 = Some((theirs.2, theirs.3.clone(), theirs.1.clone()));
                }
            }
            if is_target {
                target_component = Some(copy_comp);
            }
            done.push((name.clone(), copy.clone(), Vec3::new(world[3][0], world[3][1], world[3][2])));
            names.push(copy);
        }
        let mut it = names.into_iter();
        let target = it.next().unwrap_or_else(|| target.to_string());
        let tools: Vec<String> = it.collect();
        for (from, to, anchor) in &done {
            let text = format!(
                "`{from}` was one of several placements of a part. Combining it made it independent: a copy at its placement, `{to}`, unlinked from the part. The other placements keep their link and places."
            );
            let id = s.doc_mut().new_object_id()?;
            s.doc_mut().notes.push(solidcraft_doc::notes::Note { id, anchor: *anchor, text, hidden: false, component: 0, plane: None });
        }
        Ok((target, tools, done))
    }

    /// A part of two bodies placed three times (the third held by a joint), a part inside an
    /// assembly placed twice, and `roots` root bodies.
    fn design(roots: usize) -> Session {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Cube"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [3, 3, 10], "body_name": "Cap"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Cube", "translate": [30, 0, 0]}));
        let third = run(&mut s, "occurrence.copy", json!({"component": "Cube", "translate": [60, 0, 0]}))["occurrence"].as_u64().unwrap();
        let asm = run(&mut s, "component.create", json!({"name": "Asm"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.create", json!({"name": "Leaf"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0], "body_name": "Leaf"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Asm", "translate": [20, 0, 0]}));
        let at = |o: u64| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
        run(&mut s, "joint.create", json!({"type": "rigid", "a": at(third), "b": at(asm), "flip": true}));
        for k in 0..roots {
            run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [10 * k, -5, 5], "body_name": format!("R{k}")}));
        }
        s
    }

    type Outcome = (std::result::Result<(String, Vec<String>, Vec<(String, String, Vec3)>), String>, Vec<String>, Vec<u64>, usize);

    /// One call by `separate_placements` or the reference, its answer, the notes, the
    /// placements left and the design reads it made.
    fn call(roots: usize, old: bool, target: &str, tools: &[String], keep_tools: bool, join: bool) -> Outcome {
        let mut s = design(roots);
        let before = COMBINE_DESIGN_READS.with(std::cell::Cell::get);
        let f = if old { reference } else { separate_placements };
        let r = f(&mut s, "solid.combine", target, tools.to_vec(), keep_tools, join).map_err(|e| e.to_string());
        let reads = COMBINE_DESIGN_READS.with(std::cell::Cell::get) - before;
        (r, s.doc.notes.iter().map(|n| n.text.clone()).collect(), s.doc.occurrences.iter().map(|o| o.id).collect(), reads)
    }

    #[test]
    fn separations_refusals_and_unknown_names_answer_as_before() {
        let names: Vec<String> = combine_frames(&design(3)).into_iter().map(|f| f.0).collect();
        let placed =
            |stem: &str, k: usize| names.iter().filter(|n| n.starts_with(stem)).nth(k).cloned().unwrap_or_else(|| panic!("{stem} {k}: {names:?}"));
        let (cube2, cube3, leaf2) = (placed("Cube (", 0), placed("Cube (", 1), placed("Leaf", 1));
        let s = |n: &str| n.to_string();
        // Two separations, the joint's and the assembly's refusals, a separated target with an
        // unknown tool, a cut's kept tool, and tools kept by `keep_tools`.
        let mut cases = vec![
            (s("R0"), vec![cube2.clone(), s("Cube")], false, true),
            (s("R0"), vec![s("R1"), cube3], false, true),
            (s("R0"), vec![leaf2], false, true),
            (cube2.clone(), vec![s("R1"), s("Nope")], false, false),
            (s("R0"), vec![cube2.clone(), s("R2")], false, false),
            (s("R0"), vec![cube2, s("Cap")], true, true),
        ];
        let mut seed = 28_849u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let pool: Vec<String> = names.iter().cloned().chain([s("Nope")]).collect();
        for _ in 0..30 {
            let target = pool[next(pool.len())].clone();
            let tools: Vec<String> = (0..1 + next(4)).map(|_| pool[next(pool.len())].clone()).collect();
            cases.push((target, tools, next(3) == 0, next(2) == 0));
        }
        let (mut separated, mut refused) = (0, 0);
        for (case, (target, tools, keep_tools, join)) in cases.iter().enumerate() {
            let (old, new) = (call(3, true, target, tools, *keep_tools, *join), call(3, false, target, tools, *keep_tools, *join));
            assert_eq!((&old.0, &old.1, &old.2), (&new.0, &new.1, &new.2), "case {case}: {target} {tools:?} keep {keep_tools} join {join}");
            separated += usize::from(old.0.as_ref().is_ok_and(|r| !r.2.is_empty()));
            refused += usize::from(old.0.is_err());
        }
        assert!(separated >= 2 && refused >= 2, "{separated} {refused}");
    }

    #[test]
    fn many_root_tools_read_the_design_once() {
        let tools: Vec<String> = (1..40).map(|k| format!("R{k}")).collect();
        for join in [true, false] {
            let (old, new) = (call(40, true, "R0", &tools, false, join), call(40, false, "R0", &tools, false, join));
            assert_eq!((&old.0, &old.1, &old.2), (&new.0, &new.1, &new.2));
            assert_eq!(new.0.as_ref().unwrap().1, tools);
            eprintln!("join {join}: design reads {} before, {} now", old.3, new.3);
            assert!(new.3 == 2 && old.3 >= 80, "{} {}", old.3, new.3);
        }
    }
}

/// Two bodies of one placement of a part placed twice, combined from the root: the first body
/// made that placement independent, and the second was then looked up on the placement that was
/// gone. At the first placement its name now meant the other placement's body; at the second the
/// combine was refused with "unknown body".
#[test]
fn combine_takes_both_bodies_from_the_placement_named() {
    for (second, own, operation, keep_tools) in
        [(false, "PB", "join", false), (true, "PB", "join", false), (false, "PB", "join", true), (true, "PB", "cut", false)]
    {
        let case = format!("second placement: {second}, {operation}, keep tools: {keep_tools}");
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": own}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 30, "corner": [10, 10, 0], "body_name": "B2", "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}));
        let named = |name: &str| if second { format!("{name} (Part:2)") } else { name.to_string() };
        run(&mut s, "solid.combine", json!({"target": named(own), "tools": [named("B2")], "operation": operation, "keep_tools": keep_tools}));
        // Where each body starts in x, and its volume: the other placement, at `left`, keeps both.
        let (at, left) = if second { (100.0, 0.0) } else { (0.0, 100.0) };
        let mut bodies: Vec<(i64, i64)> = s
            .world_state()
            .unwrap()
            .bodies
            .iter()
            .map(|b| (b.mesh().bounds().min.x.round() as i64, solidcraft_doc::kernel::measure(&b.body).unwrap().volume.round() as i64))
            .collect();
        bodies.sort_unstable();
        // The boxes overlap in 10 x 10 x 20 mm.
        let combined = if operation == "join" { 8000 + 12000 - 2000 } else { 8000 - 2000 };
        let mut expected = vec![(at as i64, combined), (left as i64, 8000), (left as i64 + 10, 12000)];
        if keep_tools {
            expected.push((at as i64 + 10, 12000));
        }
        expected.sort_unstable();
        assert_eq!(bodies, expected, "{case}");
    }
}

/// Refs #2046: picking Chamfer1 before its joined boss must still chamfer every copy.
#[test]
fn rectangular_pattern_of_a_joined_boss_chamfers_every_copy_in_either_pick_order() {
    for features in [["Chamfer1", "Extrude2"], ["Extrude2", "Chamfer1"]] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch1"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 120], [0, 120]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 5}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [10, 30, 5]}, "name": "Sketch2"}));
        run(&mut s, "sketch.line", json!({"points": [[5, 50], [15, 50], [15, 62.6], [5, 62.6]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Sketch2", "distance": 5, "operation": "join"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[10, 62.6, 10]], "distance": 1}));
        run(&mut s, "solid.pattern.rectangular", json!({"count1": "3", "dir1": [0, 1, 0], "features": features, "spacing1": "20 mm"}));
        // Plate plus three bosses, each losing a triangular prism to its chamfer:
        // 20*120*5 + 3*(10*12.6*5 - 1*1*10/2) = 13875 mm³.
        let expected = 20.0 * 120.0 * 5.0 + 3.0 * (10.0 * 12.6 * 5.0 - 1.0 * 1.0 * 10.0 / 2.0);
        assert!(rel(volume(&mut s), expected) < 1e-9, "{features:?}");
        let measured = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(measured["body_count"], 1);
        assert_eq!(measured["bodies"][0]["closed"], true);
    }
}

/// #29369: a pattern of a component's first, root-level placement picked by its path
/// (`occurrences`, as the assistant sends it) is a pattern of that component, as the Pattern
/// dialog makes it: a named timeline feature, whose copy moves with its seed when a joint moves
/// the seed. Two picks of one part are a pattern too (#34451), with a copy of each.
#[test]
fn a_pattern_of_a_first_placement_is_a_feature_whose_copy_follows_its_seed() {
    let mut s = Session::default();
    let frame = run(&mut s, "component.create", json!({"name": "Frame"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 400, "width": 100, "height": 10, "body_name": "FrameBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 250, "width": 80, "height": 10, "corner": [0, 10, 10], "body_name": "PlateBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let shaft = run(&mut s, "component.create", json!({"name": "Shaft", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"diameter": 25, "height": 100, "base": [50, 50, 20], "axis": "Z", "body_name": "Rod"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (shaft, component) = (shaft["occurrence"].as_u64().unwrap(), shaft["component"].as_u64().unwrap());
    run(&mut s, "occurrence.ground", json!({"occurrence": frame, "grounded": true}));
    let at = json!({"occurrence": 0, "point": [0, 0, 10], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": frame, "b": plate, "name": "Rail", "at": at}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": plate, "b": shaft, "name": "Mount"}));
    let p = json!({"occurrences": [[shaft]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 104, "name": "Shafts"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert_eq!(s.doc.feature(feature).map(|f| f.name.as_str()), Some("Shafts"));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(1), "{r}");
    // Each body's lowest x: the frame, the plate, the seed's rod, the copy's rod 104 mm on.
    let min_x = |s: &Session| -> Vec<f64> {
        let mut xs: Vec<f64> = s.world_state().unwrap().bodies.iter().map(|b| b.body.exact_bounds().unwrap().min.x).collect();
        xs.sort_by(f64::total_cmp);
        xs
    };
    let before = min_x(&s);
    assert_eq!(before.len(), 4, "{before:?}");
    assert!((before[3] - before[2] - 104.0).abs() < 1e-6, "{before:?}");
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 50}));
    let moved: Vec<f64> = min_x(&s).iter().zip(&before).map(|(a, b)| a - b).collect();
    for (got, want) in moved.iter().zip([0.0, 50.0, 50.0, 50.0]) {
        assert!((got - want).abs() < 1e-6, "the plate, the seed and its copy move 50 mm: {moved:?}");
    }
    // Two placements of the part picked together are a pattern of the part listed twice, one copy
    // of each placement (count 2), with no warning (#34451; before, they were placed once as free
    // placements and the reply said so).
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 0, 200]}))["occurrence"].as_u64().unwrap();
    let features = s.doc.features.len();
    let p = json!({"occurrences": [[shaft], [second]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    assert!(r["feature"].as_u64().is_some() && r["warning"].is_null(), "{r}");
    assert_eq!((s.doc.features.len(), r["occurrences"].as_array().map(Vec::len)), (features + 1, Some(2)));
}

/// #35218: a pattern of a part's placement inside a subassembly, picked by its path in the
/// subassembly's first placement, is a pattern of the part as one picked by name is: a named
/// timeline feature whose copies go in the subassembly, where the name form puts them, and follow
/// the placement picked. Before, the copies were placed once as free placements and no feature was
/// made. The subassembly is placed moved and turned, so the copies are made through its placement.
/// A pick in its second placement, which a pattern of the part copies through the first, is still
/// placed once.
#[test]
fn a_pattern_of_a_placement_in_a_subassembly_is_a_feature_like_a_pattern_of_its_part() {
    let start = || {
        let mut s = Session::default();
        let outer = run(&mut s, "component.create", json!({"name": "Outer", "grounded": false}));
        let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "Cube"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let (placed, component) = (outer["occurrence"].as_u64().unwrap(), outer["component"].as_u64().unwrap());
        run(&mut s, "occurrence.move", json!({"occurrence": placed, "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        (s, placed, inner, component)
    };
    // Each body's lowest corner in the world, sorted by y then z.
    let corners = |s: &Session| -> Vec<[f64; 3]> {
        let mut at: Vec<[f64; 3]> = s
            .world_state()
            .unwrap()
            .bodies
            .iter()
            .map(|b| b.body.exact_bounds().unwrap().min)
            .map(|m| [m.x, m.y, m.z].map(|v| (v * 1e6).round() / 1e6))
            .collect();
        at.sort_by(|a, b| a[1].total_cmp(&b[1]).then(a[2].total_cmp(&b[2])));
        at
    };
    let transforms = |s: &Session, r: &Value| -> Vec<[[f64; 4]; 4]> {
        let made = r["occurrences"].as_array().unwrap().iter().map(|id| id.as_u64().unwrap());
        made.map(|id| s.doc.occurrences.iter().find(|o| o.id == id).unwrap().transform).collect()
    };
    let same = |a: &[[[f64; 4]; 4]], b: &[[[f64; 4]; 4]]| {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
                assert!((x - y).abs() < 1e-9, "{a:?} {b:?}");
            }
        }
    };
    let row = json!({"dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "Row"});
    let ring = json!({"axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4, "name": "Row"});
    for (command, given) in [("solid.pattern.rectangular", row), ("solid.pattern.circular", ring)] {
        let (mut by_name, _, _, _) = start();
        let mut p = given.clone();
        p["components"] = json!(["Inner"]);
        let named = run(&mut by_name, command, p);
        let (mut s, outer, inner, component) = start();
        let mut p = given.clone();
        p["occurrences"] = json!([[outer, inner]]);
        let r = run(&mut s, command, p);
        let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("{command}: a timeline feature: {r}"));
        assert!(r["warning"].is_null(), "{command}: {r}");
        assert_eq!(s.doc.feature(feature).map(|f| f.name.as_str()), Some("Row"));
        let inspected = run(&mut s, "timeline.inspect", json!({"feature": "Row"}));
        let listed = by_name.doc.features.last().map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Pattern { components, .. } => json!(components),
            _ => Value::Null,
        });
        assert_eq!(Some(inspected["definition"]["components"].clone()), listed, "{command}: {inspected}");
        // The copies are the name form's, in the subassembly.
        same(&transforms(&s, &r), &transforms(&by_name, &named));
        assert!(
            r["occurrences"].as_array().unwrap().iter().all(|id| s
                .doc
                .occurrences
                .iter()
                .any(|o| Some(o.id) == id.as_u64() && o.parent == component))
        );
        assert_eq!(corners(&s), corners(&by_name), "{command}");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(corners(&reopened), corners(&s), "{command}: reopened");
    }

    let (mut s, outer, inner, _) = start();
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"occurrences": [[outer, inner]], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "Row"}),
    );
    assert!(r["feature"].is_u64(), "{r}");
    // The seed and its copies 20 mm apart along y.
    let gaps = |s: &Session| corners(s).windows(2).map(|w| ((w[1][1] - w[0][1]) * 1e6).round() / 1e6).collect::<Vec<f64>>();
    assert_eq!(gaps(&s), [20.0, 20.0]);
    // Count and spacing are the feature's inputs: an edit places the copies again.
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": 4, "pattern.spacing1": "15"}}));
    assert_eq!(gaps(&s), [15.0, 15.0, 15.0]);
    // The copies follow the placement picked.
    let low = |s: &Session| corners(s).iter().map(|c| c[2]).collect::<Vec<f64>>();
    let before = low(&s);
    assert!(before.iter().all(|z| *z == before[0]), "{before:?}");
    run(&mut s, "occurrence.move", json!({"occurrence": inner, "translate": [0, 0, 30]}));
    assert_eq!(low(&s), [before[0] + 30.0; 4], "{:?}", corners(&s));
    assert_eq!(gaps(&s), [15.0, 15.0, 15.0]);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(corners(&reopened), corners(&s), "reopened");
    // With the subassembly placed again, its copies are in both placements, as a pattern of the
    // part's are; a pick in the second placement is placed once, as before.
    let again = run(&mut s, "occurrence.copy", json!({"component": "Outer", "translate": [0, 0, 100]}))["occurrence"].as_u64().unwrap();
    assert_eq!(corners(&s).len(), 8, "{:?}", corners(&s));
    let features = s.doc.features.len();
    let r = run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[again, inner]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}));
    assert!(r["feature"].is_null() && r["warning"].as_str().is_some_and(|w| w.contains("placed once")), "{r}");
    assert_eq!(s.doc.features.len(), features);
}

/// #29369: with a component placed turned active, a picked first placement is placed once, where
/// the pattern's direction says in the world: a feature's goes into that component's frame, which
/// is not where the picked placement is.
#[test]
fn a_pattern_of_a_first_placement_with_a_turned_component_active_copies_along_the_world() {
    let mut s = placed_parts(90.0, 0.0);
    let path = |s: &Session, part: &str| {
        let component = s.doc.resolve_component(part).unwrap().unwrap();
        (component, s.doc.occurrence_of(component).unwrap().id)
    };
    let (_, a) = path(&s, "A");
    let (b, _) = path(&s, "B");
    let p = json!({"occurrences": [[a]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 104});
    for (active, feature) in [(b, false), (0, true)] {
        run(&mut s, "component.activate", json!({"component": active}));
        let r = run(&mut s, "solid.pattern.rectangular", p.clone());
        assert_eq!((r["feature"].is_u64(), r["warning"].is_string()), (feature, !feature), "{active}: {r}");
        let made = r["occurrences"][0].as_u64().unwrap();
        let o = s.doc.occurrences.iter().find(|o| o.id == made).unwrap();
        assert_eq!(o.parent, 0);
        let seed = s.doc.occurrences.iter().find(|o| o.id == a).unwrap();
        for (k, (got, want)) in o.transform.iter().flatten().zip(seed.transform.iter().flatten()).enumerate() {
            let want = if k == 12 { want + 104.0 } else { *want };
            assert!((got - want).abs() < 1e-9, "{active}: {:?}", o.transform);
        }
    }
}

/// A pattern given `components` and `occurrences` copied each component from its first placement
/// and dropped the placements picked, with no warning: a circular pattern of a part's second
/// placement round an axis 10 mm from it put its copies 310 mm away, round the first one. Both
/// are now refused, and `occurrences` alone copies the placement picked.
#[test]
fn a_pattern_given_components_and_occurrences_is_refused_not_copied_from_the_first_placement() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "Screw"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 30, "base": [0, 0, 0], "axis": "Z", "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [300, 0, 0]}))["occurrence"].as_u64().unwrap();
    let axis = json!({"origin": [310, 0, 0], "dir": [0, 0, 1]});
    let placed = s.doc.occurrences.len();
    let features = s.doc.features.len();
    let both = [
        ("solid.pattern.circular", json!({"components": ["Screw"], "occurrences": [[second]], "axis": axis, "count": 4, "name": "Ring"})),
        ("solid.pattern.rectangular", json!({"components": ["Screw"], "occurrences": [[second]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40})),
    ];
    for (id, p) in both {
        let error = s.execute(id, &p).map(|r| format!("placed {r}")).unwrap_or_else(|e| e.to_string());
        assert!(error.contains("not both"), "{id}: {error}");
        assert_eq!((s.doc.occurrences.len(), s.doc.features.len()), (placed, features), "{id}: nothing is placed");
    }
    // The placement picked, alone: its copies go round the axis, 10 mm from it.
    let r = run(&mut s, "solid.pattern.circular", json!({"occurrences": [[second]], "axis": axis, "count": 4}));
    let mut at: Vec<[f64; 2]> = r["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| {
            let o = s.doc.occurrences.iter().find(|o| Some(o.id) == id.as_u64()).unwrap();
            let t: Vec<f64> = o.transform.iter().flatten().copied().collect();
            [t[12], t[13]]
        })
        .collect();
    at.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let want = [[310.0, -10.0], [310.0, 10.0], [320.0, 0.0]];
    assert_eq!(at.len(), want.len(), "{r}");
    for (got, want) in at.iter().zip(want) {
        assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "{at:?}");
    }
}

/// Refs #6869: replay the reported command workflow with hand-checkable dimensions.
#[test]
fn rectangular_feature_pattern_preserves_parameter_driven_extrusion_length() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"s_len","expression":"197.7 mm"}));
    run(&mut s, "parameters.add", json!({"name":"s_anzahl","expression":"3","unit":""}));
    run(&mut s, "parameters.add", json!({"name":"s_abstand","expression":"10 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":1,"distance":"s_len","operation":"new","name":"Extrude5"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features":["Extrude5"],"dir1":[1,0,0],"count1":"s_anzahl","spacing1":"s_abstand*2","reversed":true}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let measured = s.execute("inspect.measure", &json!({})).unwrap();
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 3);
    // Each copy is the same 10 × 5 profile extruded 197.7 mm, not 10 mm.
    for body in bodies {
        assert_eq!(body["closed"], json!(true));
        assert!((body["volume_mm3"].as_f64().unwrap() - 9885.0).abs() < 1e-5);
        let height = body["bbox"]["max"][2].as_f64().unwrap() - body["bbox"]["min"][2].as_f64().unwrap();
        assert!((height - 197.7).abs() < 1e-7);
    }
}

/// Refs #3473: replay the reported 16-instance Grip flute crash, including its expressions.
#[test]
fn sixteen_external_grip_flutes_complete_with_the_expected_volume() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "lid_outer_radius", "expression": 20, "unit": "mm"}));
    run(&mut s, "parameters.change", json!({"name": "lid_bottom", "expression": 0, "unit": "mm"}));
    run(&mut s, "parameters.change", json!({"name": "lid_height", "expression": 10, "unit": "mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": "lid_outer_radius", "height": "lid_height", "base": [0, 0, "lid_bottom"], "body_name": "LID"}));
    run(
        &mut s,
        "parameters.change",
        json!({"comment": "Radius of shallow external grip flutes", "expression": 2.4, "name": "grip_radius", "unit": "mm"}),
    );
    run(
        &mut s,
        "parameters.change",
        json!({"comment": "Flute depth leaves at least 1.6 mm backing at channels", "expression": 0.8, "name": "grip_depth", "unit": "mm"}),
    );
    run(&mut s, "parameters.change", json!({"comment": "External grip flute count", "expression": 16, "name": "grip_count", "unit": ""}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": ["lid_outer_radius + grip_radius - grip_depth", 0, "lid_bottom - 1 mm"], "height": "lid_height + 2 mm", "name": "Grip flute", "operation": "cut", "radius": "grip_radius", "targets": ["LID"]}),
    );
    run(&mut s, "solid.pattern.circular", json!({"angle": 360, "axis": "Z", "count": "grip_count", "features": ["Grip flute"]}));

    // The 16 flutes do not overlap. In plan each removes the lens between circles
    // R=20 and r=2.4 with centres d=21.6 apart, through the lid's height h=10.
    // Lens area = R² acos((d²+R²-r²)/(2dR)) + r² acos((d²+r²-R²)/(2dr))
    //             - sqrt((-d+R+r)(d+R-r)(d-R+r)(d+R+r))/2
    //           = 1.8923340774423494 mm².
    // V = pi R² h - 16 h lens = 12263.597161968397 mm³.
    let expected = 12_263.597_161_968_397;
    assert!(rel(volume(&mut s), expected) < 1e-6);
    let state = s.world_state().unwrap();
    assert_eq!(state.bodies.len(), 1);
    assert_eq!(state.bodies[0].name, "LID");
}

/// `block_with_split_sides` with, in place of the Delete Face, an Offset Face of the +X side's
/// upper piece 1 mm out (`OffsetFace1`): 16200 mm^3.
fn block_with_split_sides_raised() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block", "name": "BlockBox"}));
    let sides = json!([[20, 0, 5], [-20, 0, 5], [0, 20, 5], [0, -20, 5]]);
    run(
        &mut s,
        "solid.split_face",
        json!({"body": "Block", "faces": sides, "plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}, "name": "SplitSides"}),
    );
    run(&mut s, "solid.offset_face", json!({"body": "Block", "faces": [[20, 0, 7.5]], "distance": 1, "name": "OffsetFace1"}));
    s
}

/// An Offset Face's copies on one body each move their own piece of a split face: a circular
/// pattern about Z of the Offset Face of the +X side's upper piece, 2, 3 or 4 copies 90 degrees
/// apart, moves the upper piece of each side it reaches 1 mm out (200 mm^3 each, and 5 mm^3 where
/// two moved pieces meet at a corner). Before, every copy after the second moved the whole side:
/// 3 copies gave 16810 mm^3, not 16610, and 4 gave 17225, not 16820.
#[test]
fn copies_of_an_offset_face_on_one_body_keep_the_pieces_of_split_faces_apart() {
    for (count, want) in [(2, 16405.0), (3, 16610.0), (4, 16820.0)] {
        let mut s = block_with_split_sides_raised();
        let params = json!({"features": ["OffsetFace1"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": count, "angle": 90 * (count - 1)});
        let r = run(&mut s, "solid.pattern.circular", params);
        assert!(r["error"].is_null() && r["warning"].is_null(), "{count}: {r}");
        let check = |s: &Session, when: &str| {
            let (v, closed) = closed_body(s, "Block");
            assert!(closed && rel(v, want) < 1e-9, "{count} {when}: {v} vs {want} (closed: {closed})");
        };
        check(&s, "made");
        run(&mut s, "edit.undo", json!({}));
        assert!(rel(closed_body(&s, "Block").0, 16200.0) < 1e-9, "{count}: undone");
        run(&mut s, "edit.redo", json!({}));
        check(&s, "redone");
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), "reopened");
    }
}

/// `offset-face-copies-split-sides-0.61.0.sc` was saved by SolidCraft 0.61.0 from
/// [`block_with_split_sides_raised`] and a circular pattern of 4 copies of `OffsetFace1`
/// (`Ring`), when the later copies moved whole sides (17225 mm^3). Opened now, the
/// rebuild beside the window says the block came out differently, keeps it as it was saved, and
/// Undo shows it rebuilt: 16820 mm^3.
#[test]
fn offset_face_copies_on_split_sides_saved_by_0_61_0_say_they_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-copies-split-sides-0.61.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let (saved, _) = closed_body(&opened, "Block");
    assert!(rel(saved, 17225.0) < 1e-9, "shown as 0.61.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("16820.000 mm³ rebuilt"), "{said}");
    assert!(rel(closed_body(&opened, "Block").0, 17225.0) < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let (rebuilt, closed) = closed_body(&opened, "Block");
    assert!(closed && rel(rebuilt, 16820.0) < 1e-9, "{rebuilt}");
}

/// `delete-face-copies-split-sides-0.63.0.sc` was saved by SolidCraft 0.63.0, built from its
/// tag, from [`block_with_split_sides`] (heal off) and a circular pattern of 4 copies of
/// `DeleteFace1` about Z (`Ring`), when every copy after the second deleted whole sides: 3600 mm^2
/// in 4 faces. Opened now, the rebuild beside the window says the block came out differently,
/// keeps it as it was saved, and Undo shows it rebuilt: each side's upper piece deleted, 4000 mm^2
/// in 6 faces.
#[test]
fn delete_face_copies_on_split_sides_saved_by_0_63_0_say_they_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-copies-split-sides-0.63.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let (saved, faces) = area_and_faces(&opened, "Block");
    assert!(rel(saved, 3600.0) < 1e-9 && faces == 4, "shown as 0.63.0 saved it at first: {saved} in {faces} faces");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let (kept, faces) = area_and_faces(&opened, "Block");
    assert!(rel(kept, 3600.0) < 1e-9 && faces == 4, "kept as saved: {kept} in {faces} faces");
    run(&mut opened, "edit.undo", json!({}));
    let (rebuilt, faces) = area_and_faces(&opened, "Block");
    assert!(rel(rebuilt, 4000.0) < 1e-9 && faces == 6, "{rebuilt} in {faces} faces");
}

/// A grounded `Frame`, a `Plate` on a slider joint `Rail` along X, and a `Shaft` part whose first
/// placement stands free while its second, 200 mm higher, is joined rigidly to the plate. Returns
/// the plate's placement, the shaft's component and its two placements.
fn shaft_placed_twice_one_on_a_slider() -> (Session, u64, u64, u64, u64) {
    let mut s = Session::default();
    let frame = run(&mut s, "component.create", json!({"name": "Frame"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 400, "width": 100, "height": 10, "body_name": "FrameBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 250, "width": 80, "height": 10, "corner": [0, 10, 10], "body_name": "PlateBox"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let shaft = run(&mut s, "component.create", json!({"name": "Shaft", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"diameter": 25, "height": 100, "base": [50, 50, 20], "axis": "Z", "body_name": "Rod"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let (first, component) = (shaft["occurrence"].as_u64().unwrap(), shaft["component"].as_u64().unwrap());
    let second = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 0, 200]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": frame, "grounded": true}));
    let at = json!({"occurrence": 0, "point": [0, 0, 10], "z": [1, 0, 0]});
    run(&mut s, "joint.as_built", json!({"type": "slider", "a": frame, "b": plate, "name": "Rail", "at": at}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": plate, "b": second, "name": "Mount"}));
    (s, plate, component, first, second)
}

/// Where root-level placement `id` puts its part along X.
fn placed_x(s: &Session, id: u64) -> f64 {
    s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform[3][0]).unwrap_or_else(|| panic!("no placement {id}"))
}

fn pattern_seeds_of(doc: &solidcraft_doc::Document, pattern: u64) -> Vec<u64> {
    match doc.feature(pattern).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { seeds, .. }) => seeds.clone(),
        _ => Vec::new(),
    }
}

/// #29369 from a later placement: a pattern of a part's second, root-level placement picked by its
/// path is a named timeline feature that copies that placement (its `seeds`), not the first one.
/// Its copy moves with that placement when a joint moves it, and the first placement stays. Saved
/// and opened again, the pattern still copies the second placement. Before, the copy was placed
/// once, as a free placement that stayed where it was when the plate moved.
#[test]
fn a_pattern_of_a_later_placement_is_a_feature_whose_copy_follows_it() {
    let (mut s, plate, component, first, second) = shaft_placed_twice_one_on_a_slider();
    let p = json!({"occurrences": [[second]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 104, "name": "Shafts"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert!(r["warning"].is_null(), "{r}");
    assert_eq!(s.doc.feature(feature).map(|f| f.name.as_str()), Some("Shafts"));
    assert_eq!(pattern_seeds_of(&s.doc, feature), [second]);
    let copy = r["occurrences"][0].as_u64().unwrap_or_else(|| panic!("one copy: {r}"));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(1), "{r}");
    let o = s.doc.occurrences.iter().find(|o| o.id == copy).unwrap();
    let seed = s.doc.occurrences.iter().find(|o| o.id == second).unwrap();
    assert_eq!((o.component, o.parent), (component, 0));
    for (k, (got, want)) in o.transform.iter().flatten().zip(seed.transform.iter().flatten()).enumerate() {
        let want = if k == 12 { want + 104.0 } else { *want };
        assert!((got - want).abs() < 1e-9, "the copy is the second placement 104 mm on: {:?}", o.transform);
    }
    let ids = [plate, first, second, copy];
    let before: Vec<f64> = ids.iter().map(|id| placed_x(&s, *id)).collect();
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 50}));
    let moved: Vec<f64> = ids.iter().zip(&before).map(|(id, b)| placed_x(&s, *id) - b).collect();
    for (got, want) in moved.iter().zip([50.0, 0.0, 50.0, 50.0]) {
        assert!((got - want).abs() < 1e-6, "the plate, the second placement and its copy move 50 mm, the first stays: {moved:?}");
    }
    // Saved and opened again: the same seed, the copy where it was.
    let at = placed_x(&s, copy);
    let s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("saved design"));
    assert_eq!(pattern_seeds_of(&s.doc, feature), [second]);
    assert!((placed_x(&s, copy) - at).abs() < 1e-9, "{} vs {at}", placed_x(&s, copy));
}

/// #34451: one pattern of two placements of the same part (both picked by their paths) is one
/// named timeline feature that lists the part once for each and copies each from its own
/// placement: its copies follow the count parameter, and a placement's copies move with it when a
/// joint moves it while the other's stay. Saved and opened again, and redefined by the part's name
/// (as the Pattern dialog sends an edit), it still copies both. Deleting one placement leaves the
/// pattern copying the other. Before, `root_placements` refused a part picked twice, so the copies
/// were placed once as free placements, with no feature, and followed neither.
#[test]
fn a_pattern_of_two_placements_of_one_part_is_one_feature_copying_each() {
    let (mut s, plate, component, first, second) = shaft_placed_twice_one_on_a_slider();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    let p = json!({"occurrences": [[first], [second]], "dir1": [1, 0, 0], "count1": "n", "spacing1": 104, "name": "Shafts"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert!(r["warning"].is_null(), "{r}");
    assert_eq!(s.doc.feature(feature).map(|f| f.name.as_str()), Some("Shafts"));
    let listed = |s: &Session| match s.doc.feature(feature).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { components, .. }) => components.clone(),
        _ => Vec::new(),
    };
    assert_eq!(listed(&s), [component, component]);
    assert_eq!(pattern_seeds_of(&s.doc, feature), [first, second]);
    // Each placement's copies, a block per pick: `count` - 1 of each, `spacing` on in x.
    let check = |s: &Session, per: usize| {
        let copies = pattern_copies(&s.doc, feature);
        assert_eq!(copies.len(), 2 * per, "{copies:?}");
        for (i, copy) in copies.iter().enumerate() {
            let seed = s.doc.occurrences.iter().find(|o| o.id == [first, second][i / per]).unwrap();
            let o = s.doc.occurrences.iter().find(|o| o.id == *copy).unwrap();
            assert_eq!((o.component, o.parent), (component, 0));
            let shift = 104.0 * (i % per + 1) as f64;
            for (k, (got, want)) in o.transform.iter().flatten().zip(seed.transform.iter().flatten()).enumerate() {
                let want = if k == 12 { want + shift } else { *want };
                assert!((got - want).abs() < 1e-9, "copy {i} is its own placement {shift} mm on: {:?}", o.transform);
            }
        }
        copies
    };
    check(&s, 1);
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    let copies = check(&s, 2);
    // The plate carries the second placement: its copies move with it, the first's stay.
    let ids: Vec<u64> = [plate, first, second].into_iter().chain(copies.iter().copied()).collect();
    let before: Vec<f64> = ids.iter().map(|id| placed_x(&s, *id)).collect();
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 50}));
    let moved: Vec<f64> = ids.iter().zip(&before).map(|(id, b)| placed_x(&s, *id) - b).collect();
    for (got, want) in moved.iter().zip([50.0, 0.0, 50.0, 0.0, 0.0, 50.0, 50.0]) {
        assert!((got - want).abs() < 1e-6, "the plate, the second placement and its copies move 50 mm, the first's stay: {moved:?}");
    }
    check(&s, 2);
    // Saved and opened again: the same listings and seeds, the copies where they were.
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("saved design"));
    assert_eq!((listed(&s), pattern_seeds_of(&s.doc, feature)), (vec![component, component], vec![first, second]));
    assert_eq!(check(&s, 2), copies);
    // Redefined by the part's name, as the Pattern dialog sends an edit: still each placement's.
    let params = json!({"components": ["Shaft"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 104});
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "solid.pattern.rectangular", "params": params}));
    assert_eq!((listed(&s), pattern_seeds_of(&s.doc, feature)), (vec![component, component], vec![first, second]));
    assert_eq!(check(&s, 2), copies, "the edit keeps the copies' ids");
    // Deleting the first placement leaves the pattern copying the second, with its copies.
    run(&mut s, "selection.delete", json!({"occurrences": [first]}));
    assert_eq!((listed(&s), pattern_seeds_of(&s.doc, feature)), (vec![component], vec![second]));
    assert_eq!(pattern_copies(&s.doc, feature), copies[2..]);
}

/// #34451: a pattern of components naming one part twice and picking no placement (`components:
/// ["Part", "Part"]` from a script) copies both listings from the part's first placement, as
/// 0.68.0 did and saved it (no `seeds`): its copies stay through a quantity change and through
/// saving and opening again, and a design 0.68.0 saved so opens with all of them. Before, the
/// second listing copied no placement, so reconciling removed its copies and its listing.
#[test]
fn a_pattern_naming_a_part_twice_with_no_placement_picked_keeps_both_listings_copies() {
    let listed = |s: &Session, feature: u64| match s.doc.feature(feature).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { components, occurrences, .. }) => (components.clone(), occurrences.len()),
        _ => (Vec::new(), 0),
    };
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"components": ["Part", "Part"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "Row"}),
    );
    let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert!(pattern_seeds_of(&s.doc, feature).is_empty());
    assert_eq!(listed(&s, feature), (vec![part, part], 4), "{r}");
    run(&mut s, "timeline.edit", json!({"feature": feature, "set": {"pattern.count1": 4}}));
    assert_eq!(listed(&s, feature), (vec![part, part], 6), "a quantity change keeps both listings");
    let s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("saved design"));
    assert_eq!(listed(&s, feature), (vec![part, part], 6), "saved and opened again");

    // The same pattern as 0.68.0 saved it: two listings of part 1, no seeds, a block of two
    // copies for each.
    let identity = "[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]";
    let placed = |id: u64, n: u64, y: u64| {
        format!(
            r#"{{"component":1,"grounded":false,"id":{id},"name":"Part:{n}","parent":0,"transform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,{y}.0,0.0,1.0]]}}"#
        )
    };
    let saved = format!(
        r#"{{"components":[{{"id":1,"identification_color_index":0,"name":"Part","parent":0}}],"features":[{{"body_names":["Body1"],"component":1,"corner":[0.0,0.0,0.0],"height":"4","id":3,"length":"4","name":"Box1","operation":"new_body","param_names":["d1","d2","d3"],"suppressed":false,"type":"box","width":"4"}},{{"blend_copies_together":true,"components":[1,1],"features":[],"id":4,"name":"RectangularPattern1","occurrences":[5,6,7,8],"param_names":["d4","d5"],"pattern":{{"count1":"3","dir1":[0.0,1.0,0.0],"spacing1":"20","type":"rectangular"}},"suppressed":false,"type":"pattern"}}],"format":"solidcraft/97","name":"main","next_component_color_index":1,"next_id":9,"occurrences":[{{"component":1,"grounded":false,"id":2,"name":"Part:1","parent":0,"transform":{identity}}},{},{},{},{}],"params":[],"reserved_body_names":["Body1"],"units":"mm"}}"#,
        placed(5, 2, 20),
        placed(6, 3, 40),
        placed(7, 4, 20),
        placed(8, 5, 40),
    );
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).expect("a design 0.68.0 saved"));
    assert_eq!(listed(&s, 4), (vec![1, 1], 4), "opened");
    assert_eq!(pattern_copies(&s.doc, 4), [5, 6, 7, 8]);
    run(&mut s, "timeline.edit", json!({"feature": 4, "set": {"pattern.count1": 4}}));
    assert_eq!(listed(&s, 4), (vec![1, 1], 6), "a quantity change keeps both listings");
}

/// A pattern of a pattern that copies a later placement (a chained pattern, with no seeds of its
/// own) follows that placement in the joint solve too: with the first placement grounded and the
/// second on the slider, the chained copies have the second's one degree of freedom and move with
/// it. Before, the solver tied them to the first placement (no degree of freedom), while the
/// pattern placed them from the second.
#[test]
fn a_pattern_of_a_pattern_of_a_later_placement_follows_that_placement_in_the_joint_solve() {
    let (mut s, plate, _, first, second) = shaft_placed_twice_one_on_a_slider();
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": true}));
    let p = json!({"occurrences": [[second]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 104, "name": "Shafts"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let shafts = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert_eq!(pattern_seeds_of(&s.doc, shafts), [second]);
    let p = json!({"features": ["Shafts"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 150, "name": "Rows"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let rows = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert!(pattern_seeds_of(&s.doc, rows).is_empty());
    let chained = pattern_copies(&s.doc, rows);
    assert_eq!(chained.len(), 2, "the second placement and its copy, copied once more: {r}");

    let dofs: std::collections::BTreeMap<u64, u64> = run(&mut s, "joint.list", json!({}))["dof"]
        .as_array()
        .expect("dof array")
        .iter()
        .map(|e| (e["occurrence"].as_u64().expect("occ"), e["dof"].as_u64().expect("dof")))
        .collect();
    assert_eq!((dofs.get(&first), dofs.get(&second)), (Some(&0), Some(&1)));
    for copy in &chained {
        assert_eq!(dofs.get(copy), Some(&1), "chained copy {copy} has the second placement's degree of freedom: {dofs:?}");
    }

    let ids: Vec<u64> = [plate, first, second].into_iter().chain(chained.iter().copied()).collect();
    let before: Vec<f64> = ids.iter().map(|id| placed_x(&s, *id)).collect();
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 50}));
    let moved: Vec<f64> = ids.iter().zip(&before).map(|(id, b)| placed_x(&s, *id) - b).collect();
    for (got, want) in moved.iter().zip([50.0, 0.0, 50.0, 50.0, 50.0]) {
        assert!((got - want).abs() < 1e-6, "the plate, the second placement and the chained copies move 50 mm, the first stays: {moved:?}");
    }
}

/// #34451: a pattern of a part's two placements picked around another part's (`[Shaft, Plate,
/// Shaft]`), redefined with a new spacing by the parts' names (as the Pattern dialog sends an edit,
/// each part named once), keeps its listings in their order: its copies keep their ids, and a joint
/// on one of them stays. Before, the edit listed the part's two placements together (`[Shaft,
/// Shaft, Plate]`), so it removed every copy, and the joints on them, and placed new ones.
#[test]
fn a_spacing_edit_of_a_pattern_listing_a_part_around_another_keeps_its_copies_and_joints() {
    let (mut s, plate, component, first, second) = shaft_placed_twice_one_on_a_slider();
    let p = json!({"occurrences": [[first], [plate], [second]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 104, "name": "Shafts"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    let listed = |s: &Session| match s.doc.feature(feature).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { components, .. }) => components.clone(),
        _ => Vec::new(),
    };
    let plate_component = s.doc.occurrences.iter().find(|o| o.id == plate).map(|o| o.component).expect("the plate's part");
    assert_eq!(listed(&s), [component, plate_component, component]);
    let copies = pattern_copies(&s.doc, feature);
    assert_eq!(copies.len(), 3, "{r}");
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": first, "b": copies[0], "name": "Pin"}));
    let params = json!({"components": ["Shaft", "Plate"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 120});
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "solid.pattern.rectangular", "params": params}));
    assert_eq!(listed(&s), [component, plate_component, component]);
    assert_eq!(pattern_seeds_of(&s.doc, feature), [first, second]);
    assert_eq!(pattern_copies(&s.doc, feature), copies, "the edit keeps the copies' ids");
    assert!(s.doc.assembly.joints.iter().any(|j| j.name == "Pin"), "the joint on a copy stays");
}

/// #34928: a rectangular, circular or path pattern of a part's two placements, edited with the
/// placements picked (as the Pattern window sends an edit of a pattern that copies from placements
/// it names): sent both again, it keeps its listings, its copies' ids and a joint on a copy; sent
/// only the first, the second's copies go and the first's stay, with the joint; sent the first and
/// a third placement instead of the second, the third's copies replace the second's and the
/// first's stay, with the joint. Before, an
/// edit of a pattern of components took no placements (`finish_pattern` placed them once, so the
/// redefine was refused), and the window sent the part's name, which kept both placements' copies.
#[test]
fn editing_a_pattern_of_two_placements_of_one_part_by_its_picks_removes_or_swaps_one() {
    for kind in ["rectangular", "circular", "path"] {
        let (mut s, _, component, first, second) = shaft_placed_twice_one_on_a_slider();
        let third = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 300, 0]}))["occurrence"].as_u64().unwrap();
        let (command, params) = match kind {
            "rectangular" => ("solid.pattern.rectangular", json!({"dir1": [1, 0, 0], "count1": 3, "spacing1": 104})),
            "circular" => ("solid.pattern.circular", json!({"axis": "Z", "count": 3})),
            _ => {
                let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
                run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0]]}));
                run(&mut s, "sketch.finish", json!({}));
                ("solid.pattern.path", json!({"path_sketch": sk, "path": ["l1"], "count": 3, "distance": 100}))
            }
        };
        let picked = |picks: Value| {
            let mut p = params.clone();
            p["occurrences"] = picks;
            p
        };
        let mut made = picked(json!([[first], [second]]));
        made["name"] = json!("Shafts");
        let feature = run(&mut s, command, made)["feature"].as_u64().unwrap_or_else(|| panic!("{kind}: a timeline feature"));
        let listed = |s: &Session| match s.doc.feature(feature).map(|f| &f.kind) {
            Some(solidcraft_doc::FeatureKind::Pattern { components, .. }) => components.clone(),
            _ => Vec::new(),
        };
        // The placement each copy follows, block by block.
        let followed = |s: &Session| {
            let lineage = s.doc.pattern_occurrence_seeds();
            pattern_copies(&s.doc, feature).iter().map(|copy| lineage.get(copy).copied()).collect::<Vec<_>>()
        };
        let copies = pattern_copies(&s.doc, feature);
        assert_eq!(followed(&s), [Some(first), Some(first), Some(second), Some(second)], "{kind}");
        run(&mut s, "joint.as_built", json!({"type": "rigid", "a": first, "b": copies[0], "name": "Pin"}));
        let pinned = |s: &Session| s.doc.assembly.joints.iter().any(|j| j.name == "Pin");
        let redefine = |s: &mut Session, picks: Value| {
            run(s, "timeline.redefine", json!({"feature": feature, "command": command, "params": picked(picks)}));
        };

        // Both placements sent again: nothing changes.
        redefine(&mut s, json!([[first], [second]]));
        assert_eq!((listed(&s), pattern_seeds_of(&s.doc, feature)), (vec![component, component], vec![first, second]), "{kind}");
        assert_eq!(pattern_copies(&s.doc, feature), copies, "{kind}: the edit keeps the copies' ids");
        assert!(pinned(&s), "{kind}: the joint on a copy stays");

        // The second placement removed: its copies go, the first's stay with their joint.
        redefine(&mut s, json!([[first]]));
        assert_eq!(listed(&s), [component], "{kind}");
        assert_eq!(pattern_copies(&s.doc, feature), copies[..2], "{kind}: the first placement's copies stay");
        assert_eq!(followed(&s), [Some(first), Some(first)], "{kind}");
        assert!(copies[2..].iter().all(|copy| s.doc.occurrences.iter().all(|o| o.id != *copy)), "{kind}: the second's copies are gone");
        assert!(pinned(&s), "{kind}: the joint on the first's copy stays");

        // Back to both, then the second swapped for the third: the third's copies, not the second's.
        redefine(&mut s, json!([[first], [second]]));
        assert_eq!(followed(&s), [Some(first), Some(first), Some(second), Some(second)], "{kind}");
        redefine(&mut s, json!([[first], [third]]));
        assert_eq!((listed(&s), pattern_seeds_of(&s.doc, feature)), (vec![component, component], vec![first, third]), "{kind}");
        assert_eq!(followed(&s), [Some(first), Some(first), Some(third), Some(third)], "{kind}");
        let placed = s.doc.occurrences.iter().filter(|o| o.component == component).count();
        assert_eq!(placed, 3 + 4, "{kind}: three placements and four copies, none of the second's left");
        assert_eq!(pattern_copies(&s.doc, feature)[..2], copies[..2], "{kind}: the first placement's copies stay through the swap");
        assert!(pinned(&s), "{kind}: the joint on the first's copy stays through the swap");
        if kind != "circular" {
            let now = pattern_copies(&s.doc, feature);
            for (kept, new) in [(now[0], now[2]), (now[1], now[3])] {
                let (step, new_step) = (placed_x(&s, kept) - placed_x(&s, first), placed_x(&s, new) - placed_x(&s, third));
                assert!((step - new_step).abs() < 1e-9, "{kind}: the third's copies step as the first's: {step} and {new_step}");
            }
        }

        // The first swapped for the second: the third keeps its copies, now after the second's.
        let thirds = pattern_copies(&s.doc, feature)[2..].to_vec();
        redefine(&mut s, json!([[second], [third]]));
        assert_eq!(followed(&s), [Some(second), Some(second), Some(third), Some(third)], "{kind}");
        assert_eq!(pattern_copies(&s.doc, feature)[2..], thirds, "{kind}: the third's copies stay");
        assert!(!pinned(&s), "{kind}: the joint goes with the first's copies");

        // A placement added while the count changes: every copy is placed again.
        let mut more = picked(json!([[second], [third], [first]]));
        more[match kind {
            "rectangular" => "count1",
            _ => "count",
        }] = json!(4);
        run(&mut s, "timeline.redefine", json!({"feature": feature, "command": command, "params": more}));
        let seeds = [second, third, first].into_iter().flat_map(|seed| [Some(seed); 3]).collect::<Vec<_>>();
        assert_eq!(followed(&s), seeds, "{kind}");
        let placed = s.doc.occurrences.iter().filter(|o| o.component == component).count();
        assert_eq!(placed, 3 + 9, "{kind}: three placements and nine copies");
    }
}

/// #34451: a pattern of a pattern that copies two placements of one part (one grounded, one on
/// the slider) ties each chained copy to the placement its source follows: the copies of the
/// first placement and of its copy stay put with no degree of freedom, those of the second and its
/// copy have the second's one and move with it. Before, every chained copy of the part was tied
/// to the first pattern's first seed.
#[test]
fn a_pattern_of_a_pattern_of_two_placements_of_one_part_follows_each_in_the_joint_solve() {
    let (mut s, plate, _, first, second) = shaft_placed_twice_one_on_a_slider();
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": true}));
    let p = json!({"occurrences": [[first], [second]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 104, "name": "Shafts"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let shafts = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert_eq!(pattern_seeds_of(&s.doc, shafts), [first, second]);
    let p = json!({"features": ["Shafts"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 150, "name": "Rows"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let rows = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    // The first, its copy, the second and its copy, each copied once more.
    let chained = pattern_copies(&s.doc, rows);
    assert_eq!(chained.len(), 4, "{r}");
    let lineage = s.doc.pattern_occurrence_seeds();
    let followed: Vec<Option<u64>> = chained.iter().map(|c| lineage.get(c).copied()).collect();
    assert_eq!(followed, [Some(first), Some(first), Some(second), Some(second)], "{lineage:?}");

    let dofs: std::collections::BTreeMap<u64, u64> = run(&mut s, "joint.list", json!({}))["dof"]
        .as_array()
        .expect("dof array")
        .iter()
        .map(|e| (e["occurrence"].as_u64().expect("occ"), e["dof"].as_u64().expect("dof")))
        .collect();
    assert_eq!((dofs.get(&first), dofs.get(&second)), (Some(&0), Some(&1)));
    for (copy, want) in chained.iter().zip([0, 0, 1, 1]) {
        assert_eq!(dofs.get(copy), Some(&want), "chained copy {copy}: {dofs:?}");
    }

    let ids: Vec<u64> = [plate, first, second].into_iter().chain(chained.iter().copied()).collect();
    let before: Vec<f64> = ids.iter().map(|id| placed_x(&s, *id)).collect();
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 50}));
    let moved: Vec<f64> = ids.iter().zip(&before).map(|(id, b)| placed_x(&s, *id) - b).collect();
    for (got, want) in moved.iter().zip([50.0, 0.0, 50.0, 0.0, 0.0, 50.0, 50.0]) {
        assert!((got - want).abs() < 1e-6, "the plate, the second placement and its chained copies move 50 mm: {moved:?}");
    }
}

/// A pattern of first placements saves no `seeds`, so a design saved before them reads and places
/// its copies as it did: the file of a pattern of a first placement, marked as saved by a build
/// without this change, opens to the same design, with its copies in the same places.
#[test]
fn a_pattern_saved_without_seeds_opens_and_places_its_copies_as_before() {
    let (mut s, _, _, first, _) = shaft_placed_twice_one_on_a_slider();
    let r = run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[first]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 104}));
    let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert!(pattern_seeds_of(&s.doc, feature).is_empty());
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let pattern = file["features"].as_array().unwrap().iter().find(|f| f["id"] == json!(feature)).unwrap();
    assert!(pattern.get("seeds").is_none(), "{pattern}");
    if let Some(Value::Array(pending)) = file.get_mut("format_pending") {
        pending.retain(|name| name != "pattern-seed-placements");
    }
    let opened = solidcraft_doc::Document::from_json(&file.to_string()).expect("older design");
    assert!(opened.newer_file.is_none());
    let kinds = |doc: &solidcraft_doc::Document| doc.features.iter().map(|f| (f.id, f.name.clone(), f.kind.clone())).collect::<Vec<_>>();
    assert_eq!(kinds(&opened), kinds(&s.doc));
    let reopened = Session::new(opened);
    let placed = |s: &Session| s.doc.occurrences.iter().map(|o| (o.id, o.component, o.parent, o.transform)).collect::<Vec<_>>();
    assert_eq!(placed(&reopened), placed(&s));
}

/// Deleting the placement a pattern copies a part from (its seed, a later placement) takes that
/// part out of the pattern, as deleting the part does (#31141): a pattern of that part alone goes
/// with its copies, and a pattern of it and another part keeps placing the other one. The part's
/// first placement stays.
#[test]
fn deleting_the_placement_a_pattern_copies_takes_it_out_of_the_pattern() {
    let mut s = Session::default();
    placed_box_component(&mut s, "Screw");
    placed_box_component(&mut s, "Washer");
    let id_of = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).expect("component");
    let (screw, washer) = (id_of(&s, "Screw"), id_of(&s, "Washer"));
    let (screw_first, washer_first) = (s.doc.occurrence_of(screw).unwrap().id, s.doc.occurrence_of(washer).unwrap().id);
    let second = run(&mut s, "occurrence.copy", json!({"component": screw, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    let alone =
        run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[second]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "Row"}));
    let alone = alone["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {alone}"));
    let p = json!({"occurrences": [[second], [washer_first]], "dir1": [0, 0, 1], "count1": 2, "spacing1": 30, "name": "Pair"});
    let both = run(&mut s, "solid.pattern.rectangular", p);
    let both = both["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {both}"));
    assert_eq!(pattern_seeds_of(&s.doc, both), [second]);
    let row_copies = pattern_copies(&s.doc, alone);
    assert_eq!((row_copies.len(), pattern_copies(&s.doc, both).len()), (2, 2));
    let washer_copy = pattern_copies(&s.doc, both)[1];
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == washer_copy).map(|o| o.component), Some(washer));

    let r = run(&mut s, "selection.delete", json!({"occurrences": [second]}));
    assert!(s.doc.feature(alone).is_none(), "the pattern of the deleted placement alone goes: {r}");
    assert!(r["deleted"].as_array().is_some_and(|d| d.contains(&json!("Row"))), "{r}");
    match s.doc.feature(both).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { components, seeds, occurrences, .. }) => {
            assert_eq!(components, &[washer]);
            assert!(seeds.is_empty(), "{seeds:?}");
            assert_eq!(occurrences, &[washer_copy]);
        }
        other => panic!("the pattern of two parts stays: {other:?}"),
    }
    assert_eq!((placements_of(&s, "Screw"), placements_of(&s, "Washer")), (1, 2));
    assert!(row_copies.iter().all(|id| s.doc.occurrences.iter().all(|o| o.id != *id)), "the copies go with their pattern");
    assert_eq!(s.doc.occurrence_of(screw).map(|o| o.id), Some(screw_first));
}

/// Combine making a later placement independent (a root body joined with it) takes that placement
/// out of a pattern that copies its part from it, as deleting the placement does: a pattern of that
/// part alone goes with its copies, a pattern of it and another part keeps placing the other one,
/// and no copy moves to the part's first placement. Before, the pattern kept naming the placement
/// that was gone and copied the first placement instead.
#[test]
fn combining_the_placement_a_pattern_copies_takes_it_out_of_the_pattern() {
    let mut s = Session::default();
    placed_box_component(&mut s, "Screw");
    placed_box_component(&mut s, "Washer");
    let id_of = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).expect("component");
    let (screw, washer) = (id_of(&s, "Screw"), id_of(&s, "Washer"));
    let (screw_first, washer_first) = (s.doc.occurrence_of(screw).unwrap().id, s.doc.occurrence_of(washer).unwrap().id);
    let first_at = s.doc.occurrences.iter().find(|o| o.id == screw_first).unwrap().transform;
    let second = run(&mut s, "occurrence.copy", json!({"component": screw, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    let alone =
        run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[second]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "Row"}));
    let alone = alone["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {alone}"));
    let p = json!({"occurrences": [[second], [washer_first]], "dir1": [0, 0, 1], "count1": 2, "spacing1": 30, "name": "Pair"});
    let both = run(&mut s, "solid.pattern.rectangular", p);
    let both = both["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {both}"));
    assert_eq!((pattern_seeds_of(&s.doc, alone), pattern_seeds_of(&s.doc, both)), (vec![second], vec![second]));
    let row_copies = pattern_copies(&s.doc, alone);
    assert_eq!((row_copies.len(), pattern_copies(&s.doc, both).len()), (2, 2));
    let washer_copy = pattern_copies(&s.doc, both)[1];
    // A root body overlapping the second placement only, joined with that placement's body.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 45, 0], "body_name": "Base", "operation": "new"}));
    let tool = super::combine_frames(&s).into_iter().find(|f| f.2 == screw && f.3 == [second]).map(|f| f.0).expect("the second placement's body");
    let r = run(&mut s, "solid.combine", json!({"target": "Base", "tools": [tool], "operation": "join"}));
    assert_eq!(s.doc.notes.len(), 1, "the second placement was made independent: {r}");
    assert!(s.doc.occurrences.iter().all(|o| o.id != second));

    assert!(s.doc.feature(alone).is_none(), "the pattern of that placement alone goes");
    match s.doc.feature(both).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { components, seeds, occurrences, .. }) => {
            assert_eq!(components, &[washer]);
            assert!(seeds.is_empty(), "{seeds:?}");
            assert_eq!(occurrences, &[washer_copy]);
        }
        other => panic!("the pattern of two parts stays: {other:?}"),
    }
    assert!(row_copies.iter().all(|id| s.doc.occurrences.iter().all(|o| o.id != *id)), "the copies go with their pattern");
    // The part keeps its first placement alone, where it was: no copy was moved onto it.
    let screws: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == screw).map(|o| o.id).collect();
    assert_eq!(screws, [screw_first]);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == screw_first).map(|o| o.transform), Some(first_at));
}

/// A pattern's copies are not other placements of the part they copy: with a pattern from the
/// part's second placement and the first placement deleted, deleting the second deletes the part,
/// as deleting the last placement of a part does, with the pattern and its copies. Before, the
/// copies counted as other placements, so the second went alone and left the part placed nowhere.
#[test]
fn deleting_the_last_placement_of_a_patterned_part_deletes_the_part() {
    let mut s = Session::default();
    placed_box_component(&mut s, "Screw");
    let screw = s.doc.components.iter().find(|c| c.name == "Screw").map(|c| c.id).expect("Screw");
    let first = s.doc.occurrence_of(screw).unwrap().id;
    let second = run(&mut s, "occurrence.copy", json!({"component": screw, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    let row =
        run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[second]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "Row"}));
    let row = row["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {row}"));
    let copies = pattern_copies(&s.doc, row);
    assert_eq!(copies.len(), 2);

    run(&mut s, "selection.delete", json!({"occurrences": [first]}));
    assert!(s.doc.components.iter().any(|c| c.id == screw), "the second placement still places the part");
    assert_eq!(pattern_seeds_of(&s.doc, row), [second]);

    let r = run(&mut s, "selection.delete", json!({"occurrences": [second]}));
    assert!(s.doc.components.iter().all(|c| c.id != screw), "the part goes with its last placement: {r}");
    assert!(s.doc.feature(row).is_none(), "{r}");
    assert!(s.doc.occurrences.iter().all(|o| o.component != screw && !copies.contains(&o.id)), "{r}");
    let went: Vec<u64> = r["deleted_occurrences"].as_array().into_iter().flatten().filter_map(|o| o["occurrence"].as_u64()).collect();
    assert!(went.contains(&second) && copies.iter().all(|c| went.contains(c)), "{r}");
}

/// Deleting a pattern's seed placement with one of its copies picked too deletes both: the copy
/// that went with its pattern is not refused as unknown. The joints on the copies that go (of a
/// pattern that goes, and of a pattern that keeps placing another part) are reported with the
/// others. Before, the copy picked after its seed was `no occurrence` and nothing was deleted.
#[test]
fn deleting_a_seed_with_its_copy_picked_too_deletes_both_and_reports_the_copies_joints() {
    let mut s = Session::default();
    placed_box_component(&mut s, "Screw");
    placed_box_component(&mut s, "Washer");
    let id_of = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).expect("component");
    let (screw, washer) = (id_of(&s, "Screw"), id_of(&s, "Washer"));
    let (screw_first, washer_first) = (s.doc.occurrence_of(screw).unwrap().id, s.doc.occurrence_of(washer).unwrap().id);
    let second = run(&mut s, "occurrence.copy", json!({"component": screw, "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    let row =
        run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[second]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "Row"}));
    let row = row["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {row}"));
    let p = json!({"occurrences": [[second], [washer_first]], "dir1": [0, 0, 1], "count1": 2, "spacing1": 30, "name": "Pair"});
    let pair = run(&mut s, "solid.pattern.rectangular", p);
    let pair = pair["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {pair}"));
    let (row_copies, pair_copies) = (pattern_copies(&s.doc, row), pattern_copies(&s.doc, pair));
    assert_eq!((row_copies.len(), pair_copies.len()), (2, 2));
    // A part held by a joint on a copy of each pattern.
    let mut held = Vec::new();
    for (name, copy) in [("Cap", row_copies[0]), ("Nut", pair_copies[0])] {
        let part = run(&mut s, "component.create", json!({"name": name, "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 10]}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let joint = run(&mut s, "joint.as_built", json!({"type": "rigid", "a": copy, "b": part, "name": format!("{name} mount")}));
        held.push(joint["joint"].as_u64().unwrap_or_else(|| panic!("a joint on the copy: {joint}")));
    }
    // The delete takes the picks in the order of their ids as text: the seed first.
    let copy = *row_copies.iter().find(|c| c.to_string() > second.to_string()).expect("a copy taken after its seed");

    let r = run(&mut s, "selection.delete", json!({"occurrences": [second, copy]}));
    assert!(s.doc.feature(row).is_none(), "{r}");
    assert_eq!(pattern_copies(&s.doc, pair), [pair_copies[1]], "the pattern keeps placing the washer: {r}");
    let screws: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == screw).map(|o| o.id).collect();
    assert_eq!(screws, [screw_first], "{r}");
    let went: Vec<u64> = r["deleted_occurrences"].as_array().into_iter().flatten().filter_map(|o| o["occurrence"].as_u64()).collect();
    assert!(went.contains(&second) && went.contains(&copy), "{r}");
    let joints: Vec<u64> = r["deleted_joints"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    assert!(held.iter().all(|j| joints.contains(j)), "the joints on the copies that went: {held:?} in {r}");
    assert!(s.doc.assembly.joints.iter().all(|j| !held.contains(&j.id)));
}

/// Editing a component pattern to change its component list keeps every old seed whose component
/// remains in the pattern: dropping another part leaves the surviving part's copies on its later
/// placement and following it when a joint moves it, while dropping the seeded part clears its
/// seed.
#[test]
fn redefining_a_seeded_pattern_to_drop_another_part_keeps_its_seed_and_follows_it() {
    let (mut s, plate, shaft, first, second) = shaft_placed_twice_one_on_a_slider();
    placed_box_component(&mut s, "Washer");
    let washer = s.doc.components.iter().find(|c| c.name == "Washer").map(|c| c.id).expect("Washer");
    let washer_first = s.doc.occurrence_of(washer).unwrap().id;
    let p = json!({"occurrences": [[second], [washer_first]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 104, "name": "Pair"});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let feature = r["feature"].as_u64().unwrap_or_else(|| panic!("a timeline feature: {r}"));
    assert_eq!(pattern_seeds_of(&s.doc, feature), [second]);
    assert_eq!(pattern_copies(&s.doc, feature).len(), 4);

    // Edit the pattern to drop Washer (sending components by name, as the Pattern dialog does).
    run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": feature,
            "command": "solid.pattern.rectangular",
            "params": {"components": ["Shaft"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 104}
        }),
    );
    assert_eq!(pattern_seeds_of(&s.doc, feature), [second]);
    let copies = pattern_copies(&s.doc, feature);
    assert_eq!(copies.len(), 2, "{copies:?}");
    assert_eq!(placements_of(&s, "Washer"), 1);
    let seed = s.doc.occurrences.iter().find(|o| o.id == second).unwrap();
    for (i, &copy) in copies.iter().enumerate() {
        let o = s.doc.occurrences.iter().find(|o| o.id == copy).unwrap();
        assert_eq!((o.component, o.parent), (shaft, 0));
        let shift = 104.0 * (i + 1) as f64;
        for (k, (got, want)) in o.transform.iter().flatten().zip(seed.transform.iter().flatten()).enumerate() {
            let want = if k == 12 { want + shift } else { *want };
            assert!((got - want).abs() < 1e-9, "copy {i} stays on the second placement: {:?}", o.transform);
        }
    }
    let ids = [plate, first, second, copies[0], copies[1]];
    let before: Vec<f64> = ids.iter().map(|id| placed_x(&s, *id)).collect();
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 50}));
    let moved: Vec<f64> = ids.iter().zip(&before).map(|(id, b)| placed_x(&s, *id) - b).collect();
    for (got, want) in moved.iter().zip([50.0, 0.0, 50.0, 50.0, 50.0]) {
        assert!((got - want).abs() < 1e-6, "plate, second placement and surviving copies move 50 mm while first stays: {moved:?}");
    }

    // Dropping the seeded part itself does not leave its seed behind.
    run(
        &mut s,
        "timeline.redefine",
        json!({
            "feature": feature,
            "command": "solid.pattern.rectangular",
            "params": {"components": ["Washer"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 104}
        }),
    );
    assert!(pattern_seeds_of(&s.doc, feature).is_empty());
}

/// #31010: the copies of a Surface Loft or a Boundary Surface in a moved component are made
/// where the copy puts the sheet as it is shown. The strip of [`block_and_a_sheet`], 15 nearer
/// the origin (x = 10 to 15), is built in a component `Part` moved 100 along X: mirrored across
/// the design's YZ plane it lands at x = -115 to -110, a circular pattern of 4 about the
/// design's Z turns it about that axis, a rectangular one moves it 20 along Y, and a mirror made
/// in `Part` across `Part`'s own YZ plane (x = 100 in the design) lands at x = 85 to 90. The
/// copies stay in `Part`. Reopened, the mirror is where it was.
#[test]
fn copies_of_a_sheet_in_a_moved_component_land_where_it_is_shown() {
    let strip = |x0: f64, y0: f64| [[x0, y0, 2.0], [x0 + 5.0, y0 + 10.0, 8.0]];
    let turned = |x0: f64, y0: f64| [[x0, y0, 2.0], [x0 + 10.0, y0 + 5.0, 8.0]];
    for boundary in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "sketch.create3d", json!({"name": "L3"}));
        run(&mut s, "sketch.line3d", json!({"points": [[10, -5, 2], [10, 5, 2]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[15, -5, 8], [15, 5, 8]]}));
        run(&mut s, "sketch.finish", json!({}));
        if boundary {
            run(&mut s, "surface.boundary", json!({"sketch": "L3", "u": ["w1", "w2"], "name": "F", "body_name": "Sheet"}));
        } else {
            let sections = json!([{"sketch": "L3", "curves": ["w1"]}, {"sketch": "L3", "curves": ["w2"]}]);
            run(&mut s, "surface.loft", json!({"sections": sections, "name": "F", "body_name": "Sheet"}));
        }
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
        let _ = s.execute("component.activate", &json!({"component": "Root"}));
        let source = strip(110.0, -5.0);
        let boxes = |s: &mut Session, want: &[[[f64; 3]; 2]], what: &str| {
            let got = body_boxes(s);
            assert_eq!(got.len(), want.len(), "{what} (boundary: {boundary}): {got:?}");
            for (g, w) in got.iter().zip(want) {
                assert_box(g, *w);
            }
        };
        let mirror = run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": "YZ"}));
        assert!(mirror["error"].is_null() && mirror["warning"].is_null(), "{mirror}");
        boxes(&mut s, &[strip(-115.0, -5.0), source], "mirror");
        let part = s.doc.components.iter().find(|c| c.name == "Part").map(|c| c.id).unwrap();
        assert!(s.model.state().bodies.iter().all(|b| b.component == part), "the copies stay in Part");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        boxes(&mut reopened, &[strip(-115.0, -5.0), source], "mirror reopened");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "solid.pattern.circular", json!({"features": ["F"], "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4}));
        boxes(&mut s, &[strip(-115.0, -5.0), turned(-5.0, -115.0), turned(-5.0, 110.0), source], "circular");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["F"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20}));
        boxes(&mut s, &[source, strip(110.0, 15.0)], "rectangular");
        run(&mut s, "edit.undo", json!({}));
        let _ = s.execute("component.activate", &json!({"component": "Part"}));
        run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": "YZ"}));
        boxes(&mut s, &[strip(85.0, -5.0), source], "mirror in Part");
    }
}

/// A ring of four circles of radius 3, 20 from the Z axis in the planes x = 20, y = 20, x = -20
/// and y = -20, lofted round and back to the first (`F`, body `Ring`): a closed shell that stays
/// a surface body (#21969).
fn a_closed_surface_loft() -> Session {
    let mut s = Session::default();
    let planes = [
        ("A", json!({"origin": [20, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]})),
        ("B", json!({"origin": [0, 20, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]})),
        ("C", json!({"origin": [-20, 0, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]})),
        ("D", json!({"origin": [0, -20, 0], "x_dir": [0, -1, 0], "y_dir": [0, 0, 1]})),
    ];
    for (name, plane) in planes {
        run(&mut s, "sketch.create", json!({"name": name, "plane": plane}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections: Vec<Value> = ["A", "B", "C", "D", "A"].iter().map(|k| json!({"sketch": k, "profiles": [0]})).collect();
    run(&mut s, "surface.loft", json!({"sections": sections, "name": "F", "body_name": "Ring"}));
    s
}

/// #31010: the copies of a Surface Loft whose closed result stays a surface body stay surface
/// bodies, as its own: a rectangular pattern 20 up Z and a mirror across the plane z = 10 of
/// [`a_closed_surface_loft`] each make one more closed surface body 20 up Z, with no open edge
/// and no volume, not a solid. Undo and redo, and a reopened design, give the same.
#[test]
fn copies_of_a_closed_surface_loft_stay_surface_bodies() {
    for (copy, params) in [
        ("solid.pattern.rectangular", json!({"features": ["F"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 20})),
        ("solid.mirror", json!({"features": ["F"], "plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}})),
    ] {
        let mut s = a_closed_surface_loft();
        let kinds = |s: &Session| {
            let st = s.world_state().unwrap();
            st.bodies.iter().map(|b| (b.is_surface(), b.is_closed(), b.body.open_edge_count().unwrap())).collect::<Vec<_>>()
        };
        assert_eq!(kinds(&s), [(true, false, 0)], "the source");
        let r = run(&mut s, copy, params.clone());
        assert!(r["error"].is_null() && r["warning"].is_null(), "{copy}: {r}");
        let check = |s: &mut Session, when: &str| {
            assert_eq!(kinds(s), [(true, false, 0); 2], "{copy} {when}");
            let m = run(s, "inspect.measure", json!({}));
            assert!(m["bodies"].as_array().unwrap().iter().all(|b| b["volume_mm3"].is_null()), "{copy} {when}: {m}");
            let mut b = body_boxes(s);
            b.sort_by(|p, q| p[0][2].total_cmp(&q[0][2]));
            let [low, high] = [b[0], b[1]];
            assert_box(&high, low.map(|c| [c[0], c[1], c[2] + 20.0]));
        };
        check(&mut s, "made");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(kinds(&s), [(true, false, 0)], "{copy} undone");
        run(&mut s, "edit.redo", json!({}));
        check(&mut s, "redone");
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        check(&mut reopened, "reopened");
    }
}

/// A 120 x 120 x 10 plate (144000 mm³, 6 faces), the start of the face pattern tests (#32080).
fn a_face_pattern_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
    s
}

/// The plate with a 20 x 10 pocket 4 deep at (40, 0): 143200 mm³, 11 faces.
fn a_plate_with_a_pocket() -> Session {
    let mut s = a_face_pattern_plate();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [40, 0], "corner": [50, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 4, "direction": "reverse", "operation": "cut", "name": "Pocket"}));
    s
}

/// The plate with a 10 x 10 x 5 boss at (40, 0): 144500 mm³, 11 faces.
fn a_plate_with_a_boss() -> Session {
    let mut s = a_face_pattern_plate();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [35, -5, 10], "operation": "join", "name": "Boss"}));
    s
}

/// The pocket's floor, then its four walls.
fn pocket_faces() -> Value {
    json!([[40, 0, 6], [30, 0, 8], [50, 0, 8], [40, -5, 8], [40, 5, 8]])
}

/// The boss's top, then its four sides.
fn boss_faces() -> Value {
    json!([[40, 0, 15], [35, 0, 12.5], [45, 0, 12.5], [40, -5, 12.5], [40, 5, 12.5]])
}

/// The bodies, faces and volume of the design.
fn assert_solid(s: &mut Session, faces: Option<u64>, expected: f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"].as_array().unwrap().len(), 1, "{m}");
    if let Some(faces) = faces {
        assert_eq!(m["total"]["faces"].as_u64(), Some(faces), "{m}");
    }
    assert!(rel(volume(s), expected) < 1e-6, "{} != {expected}", volume(s));
}

#[test]
fn circular_pattern_of_a_pockets_faces_cuts_it_at_every_copy() {
    let mut s = a_plate_with_a_pocket();
    let r = run(&mut s, "solid.pattern.circular", json!({"faces": pocket_faces(), "axis": "Z", "count": 6}));
    assert!(r["warning"].is_null(), "{r}");
    assert_solid(&mut s, Some(36), 144000.0 - 6.0 * 800.0);
}

#[test]
fn rectangular_pattern_of_a_pockets_faces_cuts_it_at_every_copy() {
    let mut s = a_plate_with_a_pocket();
    let p = json!({"faces": pocket_faces(), "dir1": [-1, 0, 0], "count1": 3, "spacing1": 30});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    assert!(r["warning"].is_null(), "{r}");
    assert_solid(&mut s, Some(21), 144000.0 - 3.0 * 800.0);
}

#[test]
fn a_pattern_of_a_pocket_floor_alone_takes_the_walls_and_says_so() {
    let mut s = a_plate_with_a_pocket();
    let r = run(&mut s, "solid.pattern.circular", json!({"faces": [[40, 0, 6]], "axis": "Z", "count": 6}));
    let warning = r["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("also copied 4 more faces"), "{r}");
    assert_solid(&mut s, Some(36), 144000.0 - 6.0 * 800.0);
}

#[test]
fn circular_pattern_of_a_boss_faces_joins_it_at_every_copy() {
    let mut s = a_plate_with_a_boss();
    let r = run(&mut s, "solid.pattern.circular", json!({"faces": boss_faces(), "axis": "Z", "count": 4}));
    assert!(r["warning"].is_null(), "{r}");
    assert_solid(&mut s, Some(26), 144000.0 + 4.0 * 500.0);
}

#[test]
fn a_pattern_of_a_round_boss_wall_copies_the_whole_boss() {
    let mut s = a_face_pattern_plate();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 5, "base": [40, 0, 10], "operation": "join"}));
    run(&mut s, "solid.pattern.circular", json!({"faces": [[45, 0, 12.5]], "axis": "Z", "count": 6}));
    assert_solid(&mut s, None, 144000.0 + 6.0 * 125.0 * PI);
}

#[test]
fn a_pattern_of_a_blind_hole_wall_copies_the_hole() {
    let mut s = a_face_pattern_plate();
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 4, "base": [40, 0, 6], "operation": "cut"}));
    run(&mut s, "solid.pattern.circular", json!({"faces": [[43, 0, 8]], "axis": "Z", "count": 6}));
    assert_solid(&mut s, None, 144000.0 - 6.0 * 36.0 * PI);
}

#[test]
fn a_face_pattern_follows_its_pocket_when_the_depth_changes() {
    let mut s = a_plate_with_a_pocket();
    run(&mut s, "solid.pattern.circular", json!({"faces": pocket_faces(), "axis": "Z", "count": 6}));
    run(&mut s, "timeline.edit", json!({"feature": "Pocket", "set": {"extent.distance": 6}}));
    assert_solid(&mut s, Some(36), 144000.0 - 6.0 * 1200.0);
}

#[test]
fn a_face_pattern_saves_reopens_and_rebuilds_the_same() {
    let mut s = a_plate_with_a_pocket();
    run(&mut s, "solid.pattern.circular", json!({"faces": pocket_faces(), "axis": "Z", "count": 6}));
    let saved = s.doc.to_json();
    assert!(saved.contains("faces_body"), "{saved}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(reopened.doc.to_json(), saved);
    assert_solid(&mut reopened, Some(36), 144000.0 - 6.0 * 800.0);
}

/// Each refusal says what to do and leaves the design as it was.
#[test]
fn a_face_pattern_refuses_what_it_cannot_copy_atomically() {
    let mut s = a_plate_with_a_pocket();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new_body", "body_name": "Other"}));
    let circular = |extra: Value| {
        let mut p = json!({"faces": pocket_faces(), "axis": "Z", "count": 6});
        for (k, v) in extra.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        p
    };
    for (command, p, expected) in [
        ("solid.pattern.circular", circular(json!({"faces": [[0, 0, 10]]})), "the picked faces do not close into a pocket or a boss ("),
        ("solid.pattern.circular", circular(json!({"features": ["Pocket"]})), "give `faces`, or `features`, `bodies` or `components`, not both"),
        ("solid.pattern.circular", circular(json!({"faces": [[40, 0, 6], [105, 5, 10]]})), "pick faces of one body, or make one pattern per body"),
        ("solid.pattern.circular", circular(json!({"join": true})), "`join` is for copied bodies"),
        ("solid.pattern.circular", circular(json!({"skip": [2]})), "skipping instances is available for features and bodies"),
        (
            "solid.pattern.path",
            json!({"faces": pocket_faces(), "path_sketch": "Path", "path": ["l1"], "count": 3, "spacing": 20}),
            "for faces use Rectangular or Circular Pattern",
        ),
    ] {
        let before = s.doc.to_json();
        let error = s.execute(command, &p).unwrap_err().to_string();
        assert!(error.contains(expected), "{command} {p}: {error}");
        assert_eq!(s.doc.to_json(), before, "{command} {p}");
    }
}

#[test]
fn a_boss_copy_that_misses_the_body_is_refused() {
    let mut s = a_plate_with_a_boss();
    let before = s.doc.to_json();
    let p = json!({"faces": boss_faces(), "dir1": [1, 0, 0], "count1": 2, "spacing1": 40});
    let error = s.execute("solid.pattern.rectangular", &p).unwrap_err().to_string();
    assert!(error.contains("copy 1 of the picked shape does not touch Plate"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_solid(&mut s, Some(11), 144500.0);
}

#[test]
fn a_pocket_copy_that_misses_the_body_warns() {
    let mut s = a_plate_with_a_pocket();
    let p = json!({"faces": pocket_faces(), "dir1": [1, 0, 0], "count1": 2, "spacing1": 40});
    let r = run(&mut s, "solid.pattern.rectangular", p);
    let warning = r["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("1 of 1 copies fall outside Plate and change nothing"), "{r}");
    assert_solid(&mut s, Some(11), 143200.0);
}

#[test]
fn a_pattern_cannot_copy_a_pattern_of_faces() {
    let mut s = a_plate_with_a_pocket();
    run(&mut s, "solid.pattern.circular", json!({"faces": pocket_faces(), "axis": "Z", "count": 6, "name": "Pockets"}));
    for (command, p) in [
        ("solid.pattern.rectangular", json!({"features": ["Pockets"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20})),
        ("solid.mirror", json!({"features": ["Pockets"], "plane": "XZ"})),
    ] {
        let before = s.doc.to_json();
        let error = s.execute(command, &p).unwrap_err().to_string();
        assert!(error.contains("Pockets is a pattern of faces, which cannot be copied again yet"), "{command}: {error}");
        assert_eq!(s.doc.to_json(), before, "{command}");
    }
}

/// Faces picked on a body of a moved component, with that component or the root active.
#[test]
fn a_face_pattern_copies_faces_of_a_body_in_a_moved_component() {
    for active in ["Part", "root"] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "center": [0, 0, 5], "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
        run(&mut s, "sketch.rectangle.center", json!({"center": [40, 0], "corner": [50, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 4, "direction": "reverse", "operation": "cut", "name": "Pocket"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [200, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": active}));
        let faces = json!([[240, 0, 6], [230, 0, 8], [250, 0, 8], [240, -5, 8], [240, 5, 8]]);
        let r = run(&mut s, "solid.pattern.rectangular", json!({"faces": faces, "dir1": [-1, 0, 0], "count1": 3, "spacing1": 30}));
        assert!(r["warning"].is_null(), "{active}: {r}");
        assert_solid(&mut s, Some(21), 144000.0 - 3.0 * 800.0);
        // Edit Feature picks the faces where they are shown, as the new feature did.
        let id = s.doc.features.last().unwrap().id;
        let params = json!({"faces": faces, "dir1": [-1, 0, 0], "count1": 2, "spacing1": 40});
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.pattern.rectangular", "params": params}));
        assert_solid(&mut s, Some(16), 144000.0 - 2.0 * 800.0);
    }
}

/// A 120 x 120 x 10 plate with a 20 x 10 pocket 4 deep at (40, 0) in a new component, left
/// active; the root is active again after.
fn a_part_with_a_pocket(s: &mut Session, part: &str, plate: &str, pocket: &str) {
    run(s, "component.create", json!({"name": part, "grounded": false}));
    run(s, "solid.box", json!({"length": 120, "width": 120, "height": 10, "center": [0, 0, 5], "body_name": plate}));
    run(s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(s, "sketch.rectangle.center", json!({"center": [40, 0], "corner": [50, 5]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 4, "direction": "reverse", "operation": "cut", "name": pocket}));
    run(s, "component.activate", json!({"component": "root"}));
}

/// The volume of the body called `name`.
fn body_volume(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().and_then(|bodies| bodies.iter().find(|b| b["name"] == name)).and_then(|b| b["volume_mm3"].as_f64()).unwrap_or(f64::NAN)
}

/// A face pattern follows the placement of the component its body is in, made in that component
/// or in the root. Turned a quarter about its middle, the pocket at (240, 0) is at (200, 40): the
/// pattern made in the root still copies along the world's -X, so its third copy, 80 mm from the
/// pocket, is off the plate and changes nothing, where one made in the part turns with it. Before,
/// the root's pattern was served as built before the turn, with all three copies.
#[test]
fn a_face_pattern_is_built_again_when_the_component_of_its_body_is_turned() {
    for active in ["Part", "root"] {
        let mut s = Session::default();
        a_part_with_a_pocket(&mut s, "Part", "Plate", "Pocket");
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [200, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": active}));
        let faces = json!([[240, 0, 6], [230, 0, 8], [250, 0, 8], [240, -5, 8], [240, 5, 8]]);
        let p = json!({"faces": faces, "dir1": [-1, 0, 0], "count1": 3, "spacing1": 40});
        let r = run(&mut s, "solid.pattern.rectangular", p);
        assert!(r["warning"].is_null(), "{active}: {r}");
        assert_solid(&mut s, Some(21), 144000.0 - 3.0 * 800.0);

        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence": "Part:1", "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [200, 0, 0]}),
        );
        if active == "root" {
            assert_solid(&mut s, Some(16), 144000.0 - 2.0 * 800.0);
        } else {
            assert_solid(&mut s, Some(21), 144000.0 - 3.0 * 800.0);
        }
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(rel(volume(&mut reopened), volume(&mut s)) < 1e-9, "{active}: a reopened design builds the same");

        // Edit Feature picks the faces where they are shown now.
        let id = s.doc.features.last().unwrap().id;
        let faces = json!([[200, 40, 6], [200, 30, 8], [200, 50, 8], [195, 40, 8], [205, 40, 8]]);
        let params = json!({"faces": faces, "dir1": [-1, 0, 0], "count1": 2, "spacing1": 40});
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.pattern.rectangular", "params": params}));
        assert_solid(&mut s, Some(16), 144000.0 - 2.0 * 800.0);
    }
}

/// Two picks on bodies of different components can be one point in their own frames: (40, 0, 6)
/// is the pocket floor of both plates, picked at (40, 0, 6) and (240, 0, 6). They are two bodies.
#[test]
fn a_face_pattern_refuses_picks_on_two_bodies_that_are_one_point_in_their_own_frames() {
    let mut s = Session::default();
    a_part_with_a_pocket(&mut s, "A", "PlateA", "PocketA");
    a_part_with_a_pocket(&mut s, "B", "PlateB", "PocketB");
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [200, 0, 0]}));
    let before = s.doc.to_json();
    for command in ["solid.pattern.circular", "solid.pattern.rectangular"] {
        let faces = json!([[40, 0, 6], [240, 0, 6]]);
        let p = if command == "solid.pattern.circular" {
            json!({"faces": faces, "axis": "Z", "count": 3})
        } else {
            json!({"faces": faces, "dir1": [0, 1, 0], "count1": 2, "spacing1": 30})
        };
        let error = s.execute(command, &p).unwrap_err().to_string();
        assert!(error.contains("the picked faces are on PlateA and PlateB: pick faces of one body"), "{command}: {error}");
        assert_eq!(s.doc.to_json(), before, "{command}");
    }
    // The same picks twice, on the one body, are one body.
    let faces = json!([[240, 0, 6], [240, 0, 6], [230, 0, 8], [250, 0, 8], [240, -5, 8], [240, 5, 8]]);
    run(&mut s, "solid.pattern.rectangular", json!({"faces": faces, "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
    assert!(rel(body_volume(&mut s, "PlateB"), 144000.0 - 2.0 * 800.0) < 1e-9, "{}", body_volume(&mut s, "PlateB"));
    assert!(rel(body_volume(&mut s, "PlateA"), 144000.0 - 800.0) < 1e-9, "{}", body_volume(&mut s, "PlateA"));
}

/// A face picked by name is on the body that name finds: the pattern keeps that body and copies
/// its pocket, not the pocket of the plate of the same shape, and names from two plates are refused.
#[test]
fn a_face_pattern_by_name_is_on_the_body_the_name_finds() {
    let mut s = Session::default();
    a_part_with_a_pocket(&mut s, "A", "PlateA", "PocketA");
    a_part_with_a_pocket(&mut s, "B", "PlateB", "PocketB");
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [200, 0, 0]}));
    let pocket_names = |s: &mut Session, body: &str| -> Vec<String> {
        let listed = run(s, "model.faces", json!({"body": body}));
        // The pocket's floor and walls are the faces with their middles between the plate's faces.
        let middle = |face: &Value| face["centroid"][2].as_f64().unwrap();
        listed["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| middle(f) > 5.5 && middle(f) < 9.5)
            .map(|f| f["name"].as_str().unwrap().to_string())
            .collect()
    };
    let (names_a, names_b) = (pocket_names(&mut s, "PlateA"), pocket_names(&mut s, "PlateB"));
    assert_eq!((names_a.len(), names_b.len()), (5, 5), "{names_a:?} {names_b:?}");
    let mixed = json!({"faces": [names_a[0], names_b[1]], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30});
    let before = s.doc.to_json();
    let error = s.execute("solid.pattern.rectangular", &mixed).unwrap_err().to_string();
    assert!(error.contains("pick faces of one body, or make one pattern per body"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    run(&mut s, "solid.pattern.rectangular", json!({"faces": names_b, "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
    let Some(solidcraft_doc::FeatureKind::Pattern { faces_body, .. }) = s.doc.features.last().map(|f| &f.kind) else { panic!("no pattern") };
    assert_eq!(faces_body.as_deref(), Some("PlateB"));
    assert!(rel(body_volume(&mut s, "PlateB"), 144000.0 - 2.0 * 800.0) < 1e-9, "{}", body_volume(&mut s, "PlateB"));
    assert!(rel(body_volume(&mut s, "PlateA"), 144000.0 - 800.0) < 1e-9, "{}", body_volume(&mut s, "PlateA"));
}

/// A pick is read by the kernel's exact distance to a face: one far from every face of the body
/// finds none and says so, and one a little off the pocket's floor is still the floor.
#[test]
fn a_face_pattern_pick_far_from_every_face_finds_none() {
    let mut s = a_plate_with_a_pocket();
    let before = s.doc.to_json();
    let far = json!([[40, 0, 6], [30, 0, 8], [50, 0, 8], [40, -5, 8], [40, 5, 8], [40, 0, 80]]);
    let error = s.execute("solid.pattern.circular", &json!({"faces": far, "axis": "Z", "count": 6})).unwrap_err().to_string();
    assert!(error.contains("no face of Plate at"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    let near = json!([[40, 0, 6.05], [30.05, 0, 8], [49.95, 0, 8], [40, -4.95, 8], [40, 4.95, 8]]);
    run(&mut s, "solid.pattern.circular", json!({"faces": near, "axis": "Z", "count": 6}));
    assert_solid(&mut s, Some(36), 144000.0 - 6.0 * 800.0);
}

/// A pick on a round boss's wall 0.001 mm above the plate is the wall, at every angle round it.
/// The display mesh of the wall lies inside the cylinder by up to a fifth of a millimetre, so
/// there the plate's top is the nearer face by the mesh, and picking it would not copy the boss.
#[test]
fn a_face_pattern_pick_on_a_curved_wall_beside_a_flat_face_is_the_wall() {
    for degrees in [3.0_f64, 11.0, 19.0, 27.0, 33.0, 41.0, 58.0, 97.0, 143.0, 211.0] {
        let mut s = a_face_pattern_plate();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 5, "base": [40, 0, 10], "operation": "join"}));
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        let pick = json!([[40.0 + 5.0 * cos, 5.0 * sin, 10.001]]);
        run(&mut s, "solid.pattern.circular", json!({"faces": pick, "axis": "Z", "count": 6}));
        assert_solid(&mut s, None, 144000.0 + 6.0 * 125.0 * PI);
    }
}

/// #3612: a line contact separates the hub but must keep every patterned spoke.
#[test]
fn circular_pattern_of_spoke_tangent_to_hub() {
    let mut s = Session::default();
    let recipe: Value =
        serde_json::from_str(include_str!("../../../../tests/kernel-cases/booleans/3612-circular-pattern-of-spoke-tangent-to-hub/recipe.json"))
            .unwrap();
    for command in recipe["commands"].as_array().unwrap() {
        run(&mut s, command["command"].as_str().unwrap(), command["params"].clone());
    }
    // The rig derives 6279.4538 mm³ from the annulus, hub, and five disjoint spokes.
    assert!(rel(volume(&mut s), 6279.4538) < 1e-3, "{}", volume(&mut s));
}

#[test]
fn circular_pattern_join_follows_split_target_and_leaves_neighbour() {
    for neighbour in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":66,"height":3,"axis":"Y","body_name":"Wheel"}));
        run(&mut s, "solid.cylinder", json!({"radius":63,"height":3,"axis":"Y","operation":"cut","targets":["Wheel"]}));
        run(&mut s, "solid.box", json!({"corner":[-12,0,-12],"length":24,"width":3,"height":24,"operation":"join","targets":["Wheel"]}));
        run(&mut s, "solid.box", json!({"corner":[12,0.5,12],"length":52,"width":2,"height":2.5,"operation":"join","targets":["Wheel"]}));
        if neighbour {
            // Inside a future spoke: joining this unrelated body would consume it.
            run(&mut s, "solid.box", json!({"corner":[-40,0.75,-14],"length":2,"width":1,"height":1,"body_name":"Neighbour"}));
        }
        run(&mut s, "solid.pattern.circular", json!({"features":["Box2"],"axis":"Y","count":4,"angle":"360 deg"}));
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], if neighbour { 3 } else { 2 }, "{m}");
        assert!(m["bodies"].as_array().unwrap().iter().all(|b| b["closed"] == true), "{m}");
        for body in &s.model.state().bodies {
            assert!(solidcraft_kernel::validity(&body.body).ok());
        }
        // Annulus = pi*(66²-63²)*3 = 1161*pi; hub = 24*24*3 = 1728.
        // Four spokes = 4*52*2*2.5. Each overlaps the rim by
        // 2*integral[12,14.5](64-sqrt(63²-z²)) dz = 12.067680313447454.
        // The square hub and spokes share only a line, hence no volume subtraction.
        let expected = 6367.11834956396 + if neighbour { 2.0 } else { 0.0 };
        assert!((volume(&mut s) - expected).abs() < 0.01, "{m}");
        if neighbour {
            assert!(s.model.state().body("Neighbour").is_some());
        }
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((volume(&mut reopened) - expected).abs() < 0.01);
    }
}

#[test]
fn pattern_join_does_not_target_an_earlier_cut_piece() {
    pattern_join_leaves_earlier_piece(false);
}

#[test]
fn pattern_join_does_not_target_an_earlier_touching_piece() {
    pattern_join_leaves_earlier_piece(true);
}

fn pattern_join_leaves_earlier_piece(touching: bool) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":if touching {4} else {10},"width":4,"height":4,"body_name":"A"}));
    if touching {
        run(&mut s, "solid.box", json!({"corner":[4,4,0],"length":4,"width":4,"height":4,"operation":"join","targets":["A"]}));
    } else {
        run(&mut s, "solid.box", json!({"corner":[4,-1,-1],"length":2,"width":6,"height":6,"operation":"cut","targets":["A"]}));
    }
    run(&mut s, "solid.box", json!({"corner":[1,4,1],"length":2,"width":2,"height":2,"operation":"join","targets":["A"],"name":"Boss"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features":["Boss"],"dir1":[1,0,0],"count1":2,"spacing1":if touching {4} else {6}}));
    // Each original piece is a 4³ = 64 mm³ cube. The boss and its copy
    // are 2³ = 8 mm³ each. The copy must not join the earlier separated cube,
    // even where it shares a face (cut) or overlaps its interior (touching).
    let piece = run(&mut s, "inspect.measure", json!({"bodies":["A (1)"]}));
    assert!((piece["total"]["volume_mm3"].as_f64().unwrap() - 64.0).abs() < 1e-6, "{piece}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 3, "{m}");
    assert!((volume(&mut s) - 144.0).abs() < 1e-6, "{m}");
    assert!(m["bodies"].as_array().unwrap().iter().all(|b| b["closed"] == true));
    for body in &s.model.state().bodies {
        assert!(solidcraft_kernel::validity(&body.body).ok());
    }
}

/// Scale changes the measured width from 10 to 20: pitch changes from 24.87 to
/// 19.87, so the far face remains at 59.74 from the seed's near face.
#[test]
fn rectangular_pattern_total_length_follows_intervening_scale() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "factor", "expression": "1", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Seed"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Seed"], "factor": "factor", "origin": [0, 0, 0]}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1,0,0], "distance1": "count_total", "count1": 3, "extent1": 59.74}));
    for factor in [1, 2] {
        run(&mut s, "parameters.change", json!({"name": "factor", "expression": factor.to_string()}));
        let boxes = body_boxes(&mut s);
        assert_eq!(boxes.len(), 3);
        let near = boxes.iter().map(|b| b[0][0]).fold(f64::INFINITY, f64::min);
        let far = boxes.iter().map(|b| b[1][0]).fold(f64::NEG_INFINITY, f64::max);
        assert!((far - near - 59.74).abs() < 1e-6, "{boxes:?}");
    }
}

/// A joined 10 mm boss is the replayed tool; the 100 mm panel is not its width.
#[test]
fn rectangular_pattern_total_length_measures_joined_boss_tool() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 20, "height": 2, "body_name": "Panel"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0,0,2], "operation": "join", "name": "Boss"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Boss"], "dir1": [1,0,0], "distance1": "count_total", "count1": 3, "extent1": 59.74}),
    );
    let f = s.doc.features.last().unwrap();
    let matrices = solidcraft_doc::feature_pattern_matrices(&s.doc, &s.model.state(), f).unwrap();
    for (m, x) in matrices.iter().zip([24.87, 49.74]) {
        assert!((m[3][0] - x).abs() < 1e-6, "{m:?}");
    }
    assert_eq!(matrices.len(), 2);
}

/// Missing second-direction values leave one row; suppressing a second seed
/// leaves the surviving 10 mm seed at pitch (59.74 - 10) / 2 = 24.87.
#[test]
fn rectangular_pattern_total_length_omits_missing_seeds_and_incomplete_rows() {
    for second in [json!({"distance2":"count_total", "count2":2, "dir2":[0,1,0]}), json!({"distance2":"count_total", "count2":2, "extent2":40})] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A","name":"SeedA"}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,20,0],"operation":"new_body","body_name":"B","name":"SeedB"}));
        let mut p = json!({"bodies":["A","B"],"dir1":[1,0,0],"distance1":"count_total","count1":3,"extent1":59.74});
        p.as_object_mut().unwrap().extend(second.as_object().unwrap().clone());
        run(&mut s, "solid.pattern.rectangular", p);
        run(&mut s, "timeline.suppress", json!({"feature":"SeedB","suppressed":true}));
        let boxes = body_boxes(&mut s);
        assert_eq!(boxes.len(), 3, "{boxes:?}");
        for (bb, x) in boxes.iter().zip([0.0, 24.87, 49.74]) {
            assert!((bb[0][0] - x).abs() < 1e-6, "{boxes:?}");
        }
        assert!(s.model.result(s.doc.features.last().unwrap().id).unwrap().warning.is_some());
    }
}

#[test]
fn rectangular_pattern_total_length_refuses_component_selectors() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
    run(&mut s, "component.activate", json!({"component":"Root"}));
    let before = body_boxes(&mut s);
    let err = s
        .execute(
            "solid.pattern.rectangular",
            &json!({
                "components":["Part"],"dir1":[1,0,0],"distance1":"count_total","count1":3,"extent1":59.74
            }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("Total Length"), "{err}");
    assert_eq!(body_boxes(&mut s), before);
}

/// An invalid legacy component pattern must not prevent a later pattern placing its copies.
#[test]
fn rectangular_pattern_total_length_invalid_component_does_not_block_others() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
    run(&mut s, "component.activate", json!({"component":"Root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components":["Part"],"dir1":[1,0,0],"count1":2,"spacing1":20}));
    let bad_id = s.doc.features.last().unwrap().id;
    run(&mut s, "solid.pattern.rectangular", json!({"components":["Part"],"dir1":[1,0,0],"count1":3,"spacing1":30}));
    if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Rectangular { distance1, extent1, .. }, .. } =
        &mut Arc::make_mut(&mut s.doc).features.iter_mut().find(|f| f.id == bad_id).unwrap().kind
    {
        *distance1 = solidcraft_doc::PatternDistance::CountTotal;
        *extent1 = Some("59.74 mm".into());
    }
    // Through the app's own refresh: the next pattern places its copy at y = 50, and the design
    // keeps the seed, the failed pattern's copy at x = 20 and the sound one's at 30 and 60.
    let reply = run(&mut s, "solid.pattern.rectangular", json!({"components":["Part"],"dir1":[0,1,0],"count1":2,"spacing1":50}));
    assert_eq!(reply["occurrences"].as_array().map(Vec::len), Some(1), "{reply}");
    let corners: Vec<[f64; 2]> = body_boxes(&mut s).iter().map(|b| [b[0][0], b[0][1]]).collect();
    let want = [[0.0, 0.0], [0.0, 50.0], [20.0, 0.0], [30.0, 0.0], [60.0, 0.0]];
    assert_eq!(corners.len(), want.len(), "{corners:?}");
    for (got, want) in corners.iter().zip(want) {
        assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "{corners:?}");
    }
}

/// Failed transforms must reach the command reply, including for the pre-existing
/// Quantity and Extent mode. The zero extent is invalid independently of seed size.
#[test]
fn invalid_component_pattern_reports_transform_reason() {
    let mut s = Session::default();
    placed_box_component(&mut s, "Part");
    let pattern = run(&mut s, "solid.pattern.rectangular", json!({"components":["Part"],"dir1":[1,0,0],"count1":2,"spacing1":20}));
    let id = pattern["feature"].as_u64().unwrap();
    let feature = Arc::make_mut(&mut s.doc).features.iter_mut().find(|f| f.id == id).unwrap();
    if let solidcraft_doc::FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Rectangular { distance1, extent1, .. }, .. } =
        &mut feature.kind
    {
        *distance1 = solidcraft_doc::PatternDistance::CountExtent;
        *extent1 = Some("0 mm".into());
    } else {
        panic!("expected rectangular pattern");
    }
    // A one-instance pattern places no copies, so the command asks reconciliation
    // for the reason and includes the failed pattern's diagnostic in its reply.
    let reply = run(&mut s, "solid.pattern.rectangular", json!({"components":["Part"],"dir1":[0,1,0],"count1":1,"spacing1":30}));
    let warning = reply["warning"].as_str().expect("placement warning");
    assert!(warning.contains("no copy was placed:"), "{reply}");
    assert!(warning.contains(&format!("component pattern {id}:")), "{reply}");
    assert!(warning.contains("the pattern's extent must be greater than zero"), "{reply}");
}

/// A round side (r 20, 10 high) with 18 round pockets (r 2.5) cut through it 20° apart by a
/// circular pattern whose count is a parameter; Offset Faces moves every strip of the side left
/// between the pockets, and the top, 0.3 mm in: a cylinder r 19.7, 9.7 high, less the 18 pockets.
/// With a count of 16 the strips round copies 16 and 17 are gone; the strips that are left should
/// still be offset rather than the feature asking for the gone ones to be picked again.
#[test]
fn offset_faces_on_strips_between_pattern_copies_follow_a_lower_count() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "18", "unit": "none"}));
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Ring"}));
    let (c, sn) = (10f64.to_radians().det_cos(), 10f64.to_radians().det_sin());
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2.5, "height": 12, "base": [20.0 * c, 20.0 * sn, -1], "operation": "cut", "targets": ["Ring"], "name": "Pocket"}),
    );
    run(&mut s, "solid.pattern.circular", json!({"features": ["Pocket"], "axis": "Z", "count": "n", "angle": "20 deg * (n - 1)", "name": "Pockets"}));
    let mut faces: Vec<Value> = (0..18)
        .map(|k| {
            let a = (20.0 + 20.0 * f64::from(k)).to_radians();
            json!([20.0 * a.det_cos(), 20.0 * a.det_sin(), 5])
        })
        .collect();
    faces.push(json!([0, 0, 10]));
    run(&mut s, "solid.offset_face", json!({"faces": faces, "distance": -0.3, "name": "Skin"}));
    // The area a disk r 2.5 centred on the circle r 20 cuts from a disk of radius r about the axis.
    let lens = |r: f64| {
        let (p, d) = (2.5f64, 20.0f64);
        p * p * ((d * d + p * p - r * r) / (2.0 * d * p)).det_acos() + r * r * ((d * d + r * r - p * p) / (2.0 * d * r)).det_acos()
            - 0.5 * ((-d + p + r) * (d + p - r) * (d - p + r) * (d + p + r)).sqrt()
    };
    // Every strip and the top moved 0.3 mm in: a cylinder r 19.7, 9.7 high, less `count` pockets.
    let skinned = |count: f64| 9.7 * (PI * 19.7 * 19.7 - count * lens(19.7));
    assert!(rel(volume(&mut s), skinned(18.0)) < 1e-6, "{} mm³, expected {} mm³", volume(&mut s), skinned(18.0));
    for count in [16, 12, 18] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": count.to_string()}));
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "count {count}: {errors:?}");
        let want = skinned(f64::from(count));
        assert!(rel(volume(&mut s), want) < 1e-6, "count {count}: {} mm³, expected {want} mm³", volume(&mut s));
    }
}

/// As above, with one strip left out of Offset Faces: the list is not every piece of the side, so
/// it keeps naming each strip, and a lower count still asks for the strips that are gone.
#[test]
fn offset_faces_on_some_strips_between_pattern_copies_still_ask_after_a_lower_count() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "18", "unit": "none"}));
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Ring"}));
    let (c, sn) = (10f64.to_radians().det_cos(), 10f64.to_radians().det_sin());
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2.5, "height": 12, "base": [20.0 * c, 20.0 * sn, -1], "operation": "cut", "targets": ["Ring"], "name": "Pocket"}),
    );
    run(&mut s, "solid.pattern.circular", json!({"features": ["Pocket"], "axis": "Z", "count": "n", "angle": "20 deg * (n - 1)", "name": "Pockets"}));
    let faces: Vec<Value> = (0..17)
        .map(|k| {
            let a = (20.0 + 20.0 * f64::from(k)).to_radians();
            json!([20.0 * a.det_cos(), 20.0 * a.det_sin(), 5])
        })
        .collect();
    run(&mut s, "solid.offset_face", json!({"faces": faces, "distance": -0.3, "name": "Skin"}));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "16"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.iter().any(|e| e.contains("Skin") && e.contains("no longer exists as it was picked")), "{errors:?}");
}

/// The ring of the tests above: r 20, 10 high, with `count` (parameter `n`) pockets r 2.5 cut
/// through its side 20° apart, the first at 10°.
fn ring_of_pockets(s: &mut Session, count: u32) {
    run(s, "parameters.add", json!({"name": "n", "expression": count.to_string(), "unit": "none"}));
    run(s, "solid.cylinder", json!({"radius": 20, "height": 10, "body_name": "Ring", "name": "RingF"}));
    let (c, sn) = (10f64.to_radians().det_cos(), 10f64.to_radians().det_sin());
    run(s, "solid.cylinder", json!({"radius": 2.5, "height": 12, "base": [20.0 * c, 20.0 * sn, -1], "operation": "cut", "name": "Pocket"}));
    run(s, "solid.pattern.circular", json!({"features": ["Pocket"], "axis": "Z", "count": "n", "angle": "20 deg * (n - 1)", "name": "Pockets"}));
}

/// A point on each of the first `strips` strips between the pockets of a ring centred at x =
/// `centre`, then one on its top.
fn offset_picks(centre: f64, strips: u32) -> Vec<Value> {
    let mut faces: Vec<Value> = (0..strips)
        .map(|k| {
            let a = (20.0 + 20.0 * f64::from(k)).to_radians();
            json!([centre + 20.0 * a.det_cos(), 20.0 * a.det_sin(), 5])
        })
        .collect();
    faces.push(json!([centre, 0, 10]));
    faces
}

/// A ring r 20, `h` high, cut by `count` pockets r 2.5 centred on the circle r 20, with its side
/// moved in to radius `r` (`h` = 10 and `r` = 20 when nothing is offset).
fn ring_volume(r: f64, h: f64, count: u32) -> f64 {
    let (p, d) = (2.5f64, 20.0f64);
    let lens = p * p * ((d * d + p * p - r * r) / (2.0 * d * p)).det_acos() + r * r * ((d * d + r * r - p * p) / (2.0 * d * r)).det_acos()
        - 0.5 * ((-d + p + r) * (d + p - r) * (d - p + r) * (d + p + r)).sqrt();
    h * (PI * r * r - f64::from(count) * lens)
}

/// A pattern and a mirror of the ring with its pockets and its Offset Faces on every strip: when the
/// count grows from 16 to 18, each copy offsets the two new strips too, as the ring does.
#[test]
fn copies_of_offset_faces_on_every_strip_follow_a_higher_count() {
    for mirror in [false, true] {
        let mut s = Session::default();
        ring_of_pockets(&mut s, 16);
        run(&mut s, "solid.offset_face", json!({"faces": offset_picks(0.0, 16), "distance": -2, "name": "Skin"}));
        let features = json!(["RingF", "Pocket", "Pockets", "Skin"]);
        if mirror {
            run(&mut s, "solid.mirror", json!({"features": features, "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}, "name": "Twin"}));
        } else {
            run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [1, 0, 0], "count1": 2, "spacing1": 50, "name": "Copies"}));
        }
        for count in [16, 18] {
            run(&mut s, "parameters.change", json!({"name": "n", "expression": count.to_string()}));
            let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
            assert!(errors.is_empty(), "mirror {mirror}, count {count}: {errors:?}");
            let want = 2.0 * ring_volume(18.0, 8.0, count);
            assert!(rel(volume(&mut s), want) < 1e-6, "mirror {mirror}, count {count}: {} mm³, expected {want} mm³", volume(&mut s));
        }
    }
}

/// Offset Faces on every strip of a ring's copy (a body pattern): the copy's strips are named with
/// the copy's instance, and the pick still follows a lower count.
#[test]
fn offset_faces_on_every_strip_of_a_copied_ring_follow_a_lower_count() {
    let mut s = Session::default();
    ring_of_pockets(&mut s, 18);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Ring"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50, "name": "Copies"}));
    run(&mut s, "solid.offset_face", json!({"faces": offset_picks(50.0, 18), "distance": -2, "name": "Skin"}));
    for count in [18, 16] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": count.to_string()}));
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "count {count}: {errors:?}");
        let want = ring_volume(20.0, 10.0, count) + ring_volume(18.0, 8.0, count);
        assert!(rel(volume(&mut s), want) < 1e-6, "count {count}: {} mm³, expected {want} mm³", volume(&mut s));
    }
}

/// Each body's name, the least x of its bounds, and its volume (whole mm and mm³), in the order of
/// their places.
fn bodies_by_place(s: &Session) -> Vec<(i64, String, i64)> {
    let round = |v: f64| v.round() as i64;
    let mut found: Vec<_> = s
        .model
        .state()
        .bodies
        .iter()
        .map(|b| (round(b.body.exact_bounds().unwrap().min.x), b.name.clone(), round(b.measure().unwrap().volume)))
        .collect();
    found.sort();
    found
}

/// A 40 × 40 × 5 plate (`PlateBox`) and a 6 × 7 post through it with a 2 × 2 hole (`PegCut`).
fn plate_and_hollow_post(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "body_name": "Plate", "name": "PlateBox"}));
    run(
        s,
        "solid.box",
        json!({"corner": [22, 21, -5], "length": 6, "width": 7, "height": 20, "operation": "new_body", "body_name": "Peg", "name": "PegF"}),
    );
    run(
        s,
        "solid.box",
        json!({"corner": [24, 24, -6], "length": 2, "width": 2, "height": 40, "operation": "cut", "targets": ["Peg"], "name": "PegCut"}),
    );
}

/// [`plate_and_hollow_post`] with the post cut out of the plate by a Combine (`C1`): the material
/// in the post's hole stays as a loose block.
fn plate_with_a_loose_block(s: &mut Session) {
    plate_and_hollow_post(s);
    cut_the_post(s);
}

fn cut_the_post(s: &mut Session) {
    run(s, "solid.combine", json!({"target": "Plate", "tools": ["Peg"], "operation": "cut", "keep_tools": false, "name": "C1"}));
}

fn row_of_plates(s: &mut Session, count: &str) {
    run(
        s,
        "solid.pattern.rectangular",
        json!({"features": ["PlateBox", "C1"], "dir1": [1, 0, 0], "count1": count, "spacing1": 100, "join": false, "name": "Row"}),
    );
}

/// The bodies of [`row_of_plates`] with `count` plates: each plate is 40 · 40 · 5 = 8000 less the
/// post's 6 · 7 · 5 = 210, so 7790 mm³, and its loose block, 24 from the plate's side, 2 · 2 · 5 =
/// 20 mm³.
fn plates_in_a_row(count: i64) -> Vec<(i64, String, i64)> {
    (0..count)
        .flat_map(|k| {
            let plate = if k == 0 { "Plate".to_string() } else { format!("Plate ({})", k + 1) };
            let block = format!("{plate} (1)");
            [(100 * k, plate, 7790), (100 * k + 24, block, 20)]
        })
        .collect()
}

fn no_errors(s: &Session, when: &str) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (r.name.clone(), e.clone()))).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
}

fn reopened(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// #38529: with two copies or more, a rebuild handed the second copy of the plate the name of the
/// first copy's loose block. Every piece keeps the name it had when the pattern was made, through
/// Compute All, a save, and a step that changes the third plate: a 5 × 5 hole through its 5 mm
/// leaves 7790 - 125 = 7665 mm³.
#[test]
fn copies_of_a_combine_that_leaves_two_pieces_keep_their_names_through_a_rebuild() {
    for count in [2, 3, 4] {
        let mut s = Session::default();
        plate_with_a_loose_block(&mut s);
        row_of_plates(&mut s, &count.to_string());
        let mut want = plates_in_a_row(count);
        assert_eq!(bodies_by_place(&s), want, "{count} plates, made");
        for pass in ["computed", "computed again"] {
            run(&mut s, "timeline.compute_all", json!({}));
            assert_eq!(bodies_by_place(&s), want, "{count} plates, {pass}");
        }
        assert_eq!(bodies_by_place(&reopened(&s)), want, "{count} plates, reopened");
        if count < 3 {
            continue;
        }
        run(
            &mut s,
            "solid.box",
            json!({"corner": [205, 5, -1], "length": 5, "width": 5, "height": 10, "operation": "cut", "targets": ["Plate (3)"], "name": "Hole3"}),
        );
        want[4].2 = 7665;
        assert_eq!(bodies_by_place(&s), want, "{count} plates, the third with a hole");
        run(&mut s, "timeline.compute_all", json!({}));
        no_errors(&s, "the hole, computed");
        assert_eq!(bodies_by_place(&s), want, "{count} plates, the third with a hole, computed");
        let again = reopened(&s);
        no_errors(&again, "the hole, reopened");
        assert_eq!(bodies_by_place(&again), want, "{count} plates, the third with a hole, reopened");
    }
}

/// The names of [`row_of_plates`] while the pattern changes: a higher count leaves the plates there
/// were alone and numbers the new one on, a renamed loose block keeps its new name, and names
/// stored while the Combine still left one piece stay on the plates once it leaves two.
#[test]
fn copies_of_a_combine_keep_their_names_when_the_count_or_the_pieces_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
    plate_with_a_loose_block(&mut s);
    row_of_plates(&mut s, "n");
    assert_eq!(bodies_by_place(&s), plates_in_a_row(2), "made");
    for count in [3, 4] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": count.to_string()}));
        assert_eq!(bodies_by_place(&s), plates_in_a_row(count), "raised to {count}");
    }
    run(&mut s, "body.rename", json!({"body": "Plate (2) (1)", "name": "Chip"}));
    let mut want = plates_in_a_row(4);
    want[3].1 = "Chip".to_string();
    assert_eq!(bodies_by_place(&s), want, "renamed");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), want, "renamed, computed");

    // With the post solid the Combine leaves the plate alone, and the pattern stores two names.
    let mut s = Session::default();
    plate_with_a_loose_block(&mut s);
    run(&mut s, "timeline.suppress", json!({"feature": "PegCut", "suppressed": true}));
    row_of_plates(&mut s, "3");
    let whole: Vec<_> = plates_in_a_row(3).into_iter().step_by(2).collect();
    assert_eq!(bodies_by_place(&s), whole, "one piece each");
    run(&mut s, "timeline.suppress", json!({"feature": "PegCut", "suppressed": false}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "two pieces each");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "two pieces each, computed");
}

/// A mirror makes one copy of each source, but its sources can be several: the copy of a second
/// body took the name of the first copy's loose block. Mirrored across x = -10, the plate at
/// 0..40 lands at -60..-20, its block at 24..26 at -46..-44, and the slab at 60..70 (10 · 10 · 5 =
/// 500 mm³) at -90..-80.
#[test]
fn mirrored_copies_of_a_split_plate_and_a_second_body_keep_their_names() {
    let mut s = Session::default();
    plate_and_hollow_post(&mut s);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [60, 0, 0], "length": 10, "width": 10, "height": 5, "operation": "new_body", "body_name": "Slab", "name": "SlabBox"}),
    );
    cut_the_post(&mut s);
    run(
        &mut s,
        "solid.mirror",
        json!({"features": ["PlateBox", "SlabBox", "C1"], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}, "name": "Twin"}),
    );
    let made = bodies_by_place(&s);
    let places: Vec<_> = made.iter().map(|(x, _, volume)| (*x, *volume)).collect();
    assert_eq!(places, [(-90, 500), (-60, 7790), (-46, 20), (0, 7790), (24, 20), (60, 500)], "{made:?}");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), made, "computed");
    assert_eq!(bodies_by_place(&reopened(&s)), made, "reopened");
}

/// `pattern-of-a-splitting-combine-0.69.0.sc`, saved by the 0.69.0 release CLI, holds
/// [`plate_with_a_loose_block`] and [`row_of_plates`] with three plates (#38529). It opened with
/// a seventh body, a second loose block at x = 124, and said that `Plate (2) (1)` came out
/// differently and `Plate (3)` is no longer built. It opens as saved, with nothing said.
#[test]
fn a_pattern_of_a_splitting_combine_saved_by_0_69_0_opens_with_its_six_bodies() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-of-a-splitting-combine-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    no_errors(&s, "rebuilt on open");
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "rebuilt on open");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), plates_in_a_row(3), "computed");
}

/// [`plate_with_a_loose_block`] with a second hollow post cut out by a Combine of its own (`C2`),
/// so the plate has two loose blocks, and a row of `count` of them.
fn row_of_plates_with_two_loose_blocks(s: &mut Session, count: &str) {
    plate_with_a_loose_block(s);
    run(
        s,
        "solid.box",
        json!({"corner": [8, 6, -5], "length": 6, "width": 7, "height": 20, "operation": "new_body", "body_name": "Peg2", "name": "Peg2F"}),
    );
    run(
        s,
        "solid.box",
        json!({"corner": [10, 9, -6], "length": 2, "width": 2, "height": 40, "operation": "cut", "targets": ["Peg2"], "name": "PegC2"}),
    );
    run(s, "solid.combine", json!({"target": "Plate", "tools": ["Peg2"], "operation": "cut", "keep_tools": false, "name": "C2"}));
    run(
        s,
        "solid.pattern.rectangular",
        json!({"features": ["PlateBox", "C1", "C2"], "dir1": [1, 0, 0], "count1": count, "spacing1": 100, "join": false, "name": "Row"}),
    );
}

/// The bodies of [`row_of_plates_with_two_loose_blocks`]: each plate is 8000 less two posts of
/// 210, so 7580 mm³. The block of the second post (20 mm³, 10 from the plate's side) is number 2,
/// that of the first (24 from it) number 1. The first plate's blocks are `Plate (1)` and
/// `Plate (2)`, so its copies are numbered from 3 on.
fn plates_with_two_blocks_in_a_row(count: i64) -> Vec<(i64, String, i64)> {
    (0..count)
        .flat_map(|k| {
            let plate = if k == 0 { "Plate".to_string() } else { format!("Plate ({})", k + 2) };
            let (first, second) = (format!("{plate} (1)"), format!("{plate} (2)"));
            [(100 * k, plate, 7580), (100 * k + 10, second, 20), (100 * k + 24, first, 20)]
        })
        .collect()
}

/// #38720: the model lists the block of the second Combine before that of the first, and the names
/// stored in that order were taken for older ones, so a rebuild gave the third plate the name of the
/// second one's block. Every piece keeps its name through Compute All and a save, a higher count
/// names the new pieces as a new pattern does, and a renamed block keeps its new name.
#[test]
fn copies_of_a_plate_two_combines_split_keep_their_names_through_a_rebuild() {
    for count in [2, 3, 4] {
        let mut s = Session::default();
        row_of_plates_with_two_loose_blocks(&mut s, &count.to_string());
        let want = plates_with_two_blocks_in_a_row(count);
        assert_eq!(bodies_by_place(&s), want, "{count} plates, made");
        for pass in ["computed", "computed again"] {
            run(&mut s, "timeline.compute_all", json!({}));
            assert_eq!(bodies_by_place(&s), want, "{count} plates, {pass}");
        }
        assert_eq!(bodies_by_place(&reopened(&s)), want, "{count} plates, reopened");
    }

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": "none"}));
    row_of_plates_with_two_loose_blocks(&mut s, "n");
    run(&mut s, "body.rename", json!({"body": "Plate (3) (1)", "name": "Chip"}));
    let renamed = |count: i64| {
        let mut want = plates_with_two_blocks_in_a_row(count);
        want[5].1 = "Chip".to_string();
        want
    };
    assert_eq!(bodies_by_place(&s), renamed(2), "renamed");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(bodies_by_place(&s), renamed(2), "renamed, computed");
    for count in [3, 7] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": count.to_string()}));
        assert_eq!(bodies_by_place(&s), renamed(count), "raised to {count}");
        run(&mut s, "timeline.compute_all", json!({}));
        assert_eq!(bodies_by_place(&s), renamed(count), "raised to {count}, computed");
    }
}

/// `pattern-of-two-splitting-combines-0.70.0.sc`, saved by the 0.70.0 release CLI, holds
/// [`row_of_plates_with_two_loose_blocks`] with three plates (#38720). It opened with a tenth body
/// and said that `Plate (3) (2)` came out differently and `Plate (4)` is no longer built. It opens as
/// saved, with nothing said.
#[test]
fn a_pattern_of_two_splitting_combines_saved_by_0_70_0_opens_with_its_nine_bodies() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-of-two-splitting-combines-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(bodies_by_place(&s), plates_with_two_blocks_in_a_row(3), "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    no_errors(&s, "rebuilt on open");
    assert_eq!(bodies_by_place(&s), plates_with_two_blocks_in_a_row(3), "rebuilt on open");
}

/// Where each body's centre of mass is, by name.
fn centres(s: &mut Session) -> BTreeMap<String, String> {
    let measured = run(s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    bodies
        .iter()
        .map(|b| {
            let at = |k: usize| b["center_of_mass"][k].as_f64().unwrap().round();
            (b["name"].as_str().unwrap().to_string(), format!("{} {} {}", at(0), at(1), at(2)))
        })
        .collect()
}

/// A 5 x 5 x 40 post, patterned 4 along X at 20, and all four patterned 3 along Y at 30.
fn railing(s: &mut Session) -> Value {
    run(s, "solid.box", json!({"length": 5, "width": 5, "height": 40, "corner": [0, 0, 0], "body_name": "Post"}));
    run(s, "solid.pattern.rectangular", json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20}));
    let second = json!({"bodies": ["Post", "Post (2)", "Post (3)", "Post (4)"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 30});
    run(s, "solid.pattern.rectangular", second.clone());
    second
}

fn redefine_pattern(s: &mut Session, feature: &str, params: &Value) -> Result<Value, String> {
    let p = json!({"feature": feature, "command": "solid.pattern.rectangular", "params": params});
    s.execute("timeline.redefine", &p).map_err(|e| e.to_string())
}

fn errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.clone()).collect()
}

/// A later pattern leaves out a body that is missing because an earlier one skips that instance,
/// says so, and takes it back with the instance (#37850). Every other body keeps its name and
/// place. Each post is 5 x 5 x 40 = 1000 mm³: 4 x 3 = 12 of them, and 3 x 3 = 9 with one skipped.
#[test]
fn a_pattern_of_a_pattern_leaves_out_a_skipped_instance_and_takes_it_back() {
    let mut s = Session::default();
    let second = railing(&mut s);
    // A third pattern of one of the second's copies of the instance to be skipped.
    let third = json!({"bodies": ["Post", "Post (3) (2)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 100});
    run(&mut s, "solid.pattern.rectangular", third);
    let all = centres(&mut s);
    assert_eq!(all.len(), 14, "{all:?}");
    assert!(rel(volume(&mut s), 14_000.0) < 1e-9);

    let mut first = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "skip": [3]});
    redefine_pattern(&mut s, "RectangularPattern1", &first).unwrap();
    // What OK sends for the second pattern: the objects it has, the missing one among them.
    for again in [false, true] {
        if again {
            redefine_pattern(&mut s, "RectangularPattern2", &second).unwrap();
        }
        assert_eq!(errors(&s), Vec::<String>::new());
        let warnings: Vec<&str> = s.model.results.iter().filter_map(|r| r.warning.as_deref()).collect();
        assert!(warnings.iter().any(|w| w.contains("`Post (3)` is skipped in RectangularPattern1")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("`Post (3) (2)` is skipped in RectangularPattern1")), "{warnings:?}");
        let left = centres(&mut s);
        assert_eq!(left.len(), 10, "{left:?}");
        assert!(left.iter().all(|(name, at)| all.get(name) == Some(at)), "{left:?} of {all:?}");
        assert!(rel(volume(&mut s), 10_000.0) < 1e-9);
    }

    first["skip"] = json!([]);
    redefine_pattern(&mut s, "RectangularPattern1", &first).unwrap();
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_eq!(centres(&mut s), all);
}

/// A body that is missing for another reason still fails the later pattern (#22822), and so does
/// one whose objects are all skipped.
#[test]
fn a_pattern_of_a_pattern_still_fails_for_a_lower_count_or_nothing_left() {
    let mut s = Session::default();
    railing(&mut s);
    let fewer = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
    redefine_pattern(&mut s, "RectangularPattern1", &fewer).unwrap();
    let failed = errors(&s).join(" ");
    assert!(failed.contains("unknown body `Post (4)`"), "{failed}");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 40, "corner": [0, 0, 0], "body_name": "Post"}));
    let mut first = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20});
    run(&mut s, "solid.pattern.rectangular", first.clone());
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Post (3)"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}));
    first["skip"] = json!([3]);
    redefine_pattern(&mut s, "RectangularPattern1", &first).unwrap();
    let failed = errors(&s).join(" ");
    assert!(failed.contains("`Post (3)` is skipped in RectangularPattern1"), "{failed}");
}

/// `pattern-of-pattern-skipped-source-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli
/// run`): a 5 x 5 x 40 post, patterned 4 along X at 20 with the third instance skipped
/// afterwards, and the four posts patterned 2 along Y at 3 and joined. 0.69.0 refused the second
/// pattern over the missing post, so it saved the three posts of the first, 3000 mm³. Now each is
/// joined with its copy, which overlaps it by 2: three of 5 x 8 x 40 = 1600, 4800 mm³.
#[test]
fn a_pattern_over_a_skipped_instance_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pattern-of-pattern-skipped-source-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 3000.0) < 1e-9, "shown as 0.69.0 saved it at first");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Post came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(centres(&mut s).len(), 3);
    assert!(rel(volume(&mut s), 4800.0) < 1e-9, "rebuilt: {}", volume(&mut s));
}

/// A source an earlier pattern skips records how many copies this one makes of each now: a copy
/// that a lower count removed is missing, not skipped, though its name was stored for the higher
/// count. Three posts of the first (1000 mm³ each), one copy of each, and the fourth pattern's
/// copy of `Post`: 7000 mm³.
#[test]
fn a_copy_removed_by_a_lower_count_is_not_taken_for_a_skipped_one() {
    let mut s = Session::default();
    let mut second = railing(&mut s);
    let removed = json!({"bodies": ["Post", "Post (3) (3)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 100});
    run(&mut s, "solid.pattern.rectangular", removed);
    let kept = json!({"bodies": ["Post", "Post (3) (2)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 200});
    run(&mut s, "solid.pattern.rectangular", kept);
    let first = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "skip": [3]});
    redefine_pattern(&mut s, "RectangularPattern1", &first).unwrap();
    assert_eq!(errors(&s), Vec::<String>::new());
    second["count1"] = json!(2);
    redefine_pattern(&mut s, "RectangularPattern2", &second).unwrap();
    let failed = errors(&s);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(failed[0].contains("unknown body `Post (3) (3)`"), "{failed:?}");
    assert!(rel(volume(&mut s), 7000.0) < 1e-9, "{}", volume(&mut s));
}

/// A later body given the name of a skipped copy is that body: removed before the pattern that
/// copies it, the pattern fails instead of taking it for the skipped copy. Three posts of
/// 1000 mm³ are left.
#[test]
fn a_later_body_with_a_skipped_copys_name_is_not_taken_for_the_copy() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 40, "corner": [0, 0, 0], "body_name": "Post"}));
    let mut first = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20});
    run(&mut s, "solid.pattern.rectangular", first.clone());
    first["skip"] = json!([3]);
    redefine_pattern(&mut s, "RectangularPattern1", &first).unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 40, "corner": [200, 0, 0], "body_name": "Post (3)"}));
    assert!(centres(&mut s).contains_key("Post (3)"));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Post", "Post (3)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 100}));
    // Before the last pattern: the two boxes and the first pattern come first.
    run(&mut s, "timeline.rollback", json!({"position": 3}));
    run(&mut s, "solid.remove", json!({"bodies": ["Post (3)"]}));
    run(&mut s, "timeline.rollback", json!({}));
    let failed = errors(&s).join(" ");
    assert!(failed.contains("unknown body `Post (3)`"), "{failed}");
    assert!(rel(volume(&mut s), 3000.0) < 1e-9, "{}", volume(&mut s));
}

/// The preview of an edited pattern shows the copies of the objects that are there, as the edit
/// takes its list (#37850). The posts at x 0, 20 and 60 have their centres at x 2.5, 22.5 and
/// 62.5, y 2.5, and their two copies each at y 32.5 and 62.5: six markers. A new pattern of the
/// same list is still refused.
#[test]
fn the_preview_of_an_edited_pattern_leaves_out_a_skipped_instance() {
    let mut s = Session::default();
    let second = railing(&mut s);
    let first = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "skip": [3]});
    redefine_pattern(&mut s, "RectangularPattern1", &first).unwrap();
    let id = s.doc.features.iter().find(|f| f.name == "RectangularPattern2").unwrap().id;
    let info = s.pattern_marker_info_for_edit("solid.pattern.rectangular", &second, Some(id)).unwrap();
    let mut at: Vec<[i64; 2]> = info.markers.iter().map(|m| [m.positions[0].x, m.positions[0].y].map(|c| (c * 10.0).round() as i64)).collect();
    at.sort_unstable();
    assert_eq!(at, [[25, 325], [25, 625], [225, 325], [225, 625], [625, 325], [625, 625]]);
    let refused = s.pattern_markers("solid.pattern.rectangular", &second).unwrap_err().to_string();
    assert!(refused.contains("no body `Post (3)`"), "{refused}");
}

/// An edit that takes one object out of a list with a skipped one in it keeps where the others
/// were picked: `Rail` stays at the second placement of its part.
#[test]
fn a_changed_list_with_a_skipped_instance_keeps_the_saved_placements() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Rail"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 100, 0]}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 40, "corner": [40, 0, 0], "body_name": "Post"}));
    let mut first = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20});
    run(&mut s, "solid.pattern.rectangular", first.clone());
    let list = json!({"bodies": ["Rail (Part:2)", "Post", "Post (3)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50});
    run(&mut s, "solid.pattern.rectangular", list);
    let saved = |s: &Session| match s.doc.features.iter().find(|f| f.name == "RectangularPattern2").map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Pattern { placements, .. }) => placements.clone(),
        other => panic!("{other:?}"),
    };
    let before = saved(&s);
    assert_eq!(before.len(), 3, "{before:?}");
    first["skip"] = json!([3]);
    redefine_pattern(&mut s, "RectangularPattern1", &first).unwrap();
    let fewer = json!({"bodies": ["Rail", "Post (3)"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 50});
    redefine_pattern(&mut s, "RectangularPattern2", &fewer).unwrap();
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_eq!(saved(&s), [before[0].clone(), before[2].clone()]);
}

/// A 4 x 4 x 62.5 post (1000 mm³) from Y 1 to 5, patterned 4 along X at 20 (centres X 2, 22, 42,
/// and 62, Y 3), and all four mirrored across XZ (Y -3).
fn mirrored_posts(s: &mut Session) -> Value {
    run(s, "solid.box", json!({"length": 4, "width": 4, "height": 62.5, "corner": [0, 1, 0], "body_name": "Post"}));
    run(s, "solid.pattern.rectangular", json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20}));
    let mirror = json!({"bodies": ["Post", "Post (2)", "Post (3)", "Post (4)"], "plane": "XZ"});
    run(s, "solid.mirror", mirror.clone());
    mirror
}

fn redefine_mirror(s: &mut Session, params: &Value) -> Result<Value, String> {
    let p = json!({"feature": "Mirror1", "command": "solid.mirror", "params": params});
    s.execute("timeline.redefine", &p).map_err(|e| e.to_string())
}

fn warnings(s: &Session) -> String {
    s.model.results.iter().filter_map(|r| r.warning.clone()).collect::<Vec<_>>().join(" ")
}

/// The name of the body whose centre is `at`.
fn named_at(centres: &BTreeMap<String, String>, at: &str) -> String {
    centres.iter().find(|(_, c)| c.as_str() == at).map(|(name, _)| name.clone()).unwrap_or_else(|| panic!("nothing at {at}: {centres:?}"))
}

/// A Mirror leaves out a body an earlier pattern skips, says so, and takes it back with the
/// instance, and so does a pattern of the image that is missing with it (#37850). Each post is
/// 1000 mm³: 4 posts, 4 images, and a copy of the first's and of the third's image make 10, and
/// without the third post, its image, and that one's copy 7.
#[test]
fn a_mirror_of_a_pattern_leaves_out_a_skipped_instance_and_takes_it_back() {
    let mut s = Session::default();
    let mirror = mirrored_posts(&mut s);
    let third = named_at(&centres(&mut s), "42 -3 31");
    let first = named_at(&centres(&mut s), "2 -3 31");
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": [first, third], "dir1": [0, 0, 1], "count1": 2, "spacing1": 100}));
    let all = centres(&mut s);
    assert_eq!(all.len(), 10, "{all:?}");

    let mut pattern = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20});
    pattern["skip"] = json!([3]);
    redefine_pattern(&mut s, "RectangularPattern1", &pattern).unwrap();
    // What OK sends for the mirror: the objects it has, the missing one among them.
    for again in [false, true] {
        if again {
            redefine_mirror(&mut s, &mirror).unwrap();
        }
        assert_eq!(errors(&s), Vec::<String>::new());
        let said = warnings(&s);
        assert!(said.contains("`Post (3)` is skipped in RectangularPattern1"), "{said}");
        assert!(said.contains(&format!("`{third}` is skipped in RectangularPattern1")), "{said}");
        // Three posts, their three mirror images, and the first image's copy.
        let left = centres(&mut s);
        assert_eq!(left.len(), 7, "{left:?}");
        assert!(left.iter().all(|(name, at)| all.get(name) == Some(at)), "{left:?} of {all:?}");
        assert!(rel(volume(&mut s), 7000.0) < 1e-9);
    }

    pattern["skip"] = json!([]);
    redefine_pattern(&mut s, "RectangularPattern1", &pattern).unwrap();
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_eq!(centres(&mut s), all);
}

/// A Mirror still fails for a body that is gone for another reason, also when the bodies before
/// it are the same as while it was skipped (4 with the last skipped, then 3), so that a kept
/// result is not shown again. A Mirror that joins its copies can't leave one out, and says why.
#[test]
fn a_mirror_of_a_pattern_fails_for_a_deleted_body_and_a_joined_one_for_a_skipped_one() {
    let mut s = Session::default();
    mirrored_posts(&mut s);
    let last_skipped = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "skip": [4]});
    let fewer = json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
    for _ in 0..2 {
        redefine_pattern(&mut s, "RectangularPattern1", &last_skipped).unwrap();
        assert_eq!(errors(&s), Vec::<String>::new());
        // Three posts and their three mirror images.
        assert!(rel(volume(&mut s), 6000.0) < 1e-9);
        redefine_pattern(&mut s, "RectangularPattern1", &fewer).unwrap();
        let failed = errors(&s).join(" ");
        assert!(failed.contains("unknown body `Post (4)`"), "{failed}");
        assert!(rel(volume(&mut s), 3000.0) < 1e-9);
    }

    let mut s = Session::default();
    let mut mirror = mirrored_posts(&mut s);
    mirror["combine"] = json!(true);
    redefine_mirror(&mut s, &mirror).unwrap();
    redefine_pattern(&mut s, "RectangularPattern1", &last_skipped).unwrap();
    let failed = errors(&s).join(" ");
    assert!(failed.contains("`Post (4)` is skipped in RectangularPattern1"), "{failed}");
}

/// Taking one body out of a Mirror's list leaves the names of the other copies (#37850): the
/// fourth's copy does not take the name of the third's. Four posts and three images: 7000 mm³.
#[test]
fn taking_a_body_out_of_a_mirror_keeps_the_other_copies_names() {
    let mut s = Session::default();
    let mut mirror = mirrored_posts(&mut s);
    let all = centres(&mut s);
    mirror["bodies"] = json!(["Post", "Post (2)", "Post (4)"]);
    redefine_mirror(&mut s, &mirror).unwrap();
    let left = centres(&mut s);
    assert_eq!(left.len(), 7, "{left:?}");
    assert!(left.iter().all(|(name, at)| all.get(name) == Some(at)), "{left:?} of {all:?}");
    assert!(rel(volume(&mut s), 7000.0) < 1e-9);
}

/// `mirror-of-pattern-skipped-source-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli
/// run`): the design of `mirrored_posts` with 5 x 5 x 40 posts, the third skipped afterwards. 0.69.0 refused
/// the mirror over the missing post, so it saved the three posts left, 3000 mm³. Now each has its
/// mirror image: 6000 mm³.
#[test]
fn a_mirror_over_a_skipped_instance_saved_by_0_69_0_is_built() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirror-of-pattern-skipped-source-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 3000.0) < 1e-9, "shown as 0.69.0 saved it at first");
    // The posts it saved are the same: the images are only added, so there is nothing to undo.
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(errors(&s), Vec::<String>::new());
    assert_eq!(centres(&mut s).len(), 6);
    assert!(rel(volume(&mut s), 6000.0) < 1e-9, "rebuilt: {}", volume(&mut s));
}
