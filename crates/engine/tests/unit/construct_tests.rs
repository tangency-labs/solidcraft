//! Construction axes, points and planes (SOLID ▸ CONSTRUCT), one test per type, against a
//! 40 × 30 × 20 box at the origin, a cylinder, a sphere and a torus.

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec3};
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;
use crate::view::{construction_axes, construction_planes, construction_points};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn part() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"base": [60, 0, 0], "radius": 5, "height": 10, "body_name": "Cyl"}));
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 60], "radius": 5, "body_name": "Ball"}));
    run(&mut s, "solid.torus", json!({"center": [0, 60, 0], "major": 10, "minor": 2, "body_name": "Ring"}));
    s
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-3
}

fn parallel(a: Vec3, b: Vec3) -> bool {
    a.normalized().zip(b.normalized()).is_some_and(|(a, b)| a.cross(b).len() < 1e-6)
}

fn axis(s: &Session, name: &str) -> (Vec3, Vec3) {
    construction_axes(s).into_iter().find(|a| a.1 == name).map(|a| (a.2, a.3)).unwrap_or_else(|| panic!("no axis {name}"))
}

fn point(s: &Session, name: &str) -> Vec3 {
    construction_points(s).into_iter().find(|p| p.1 == name).map(|p| p.2).unwrap_or_else(|| panic!("no point {name}"))
}

fn plane(s: &Session, name: &str) -> Plane {
    construction_planes(s).into_iter().find(|p| p.1 == name).map(|p| p.2).unwrap_or_else(|| panic!("no plane {name}"))
}

#[test]
fn shared_attachment_follows_its_points_and_drives_a_sketch_after_reopen() {
    let mut s = crate::session();
    s.param_check = crate::schema::ParamCheck::Strict;
    run(&mut s, "parameters.add", json!({"name":"gap","expression":"2 mm"}));
    run(&mut s, "construct.point.vertex", json!({"point":{"point":[4,5,80]},"name":"Pin"}));
    run(&mut s, "construct.point.vertex", json!({"point":{"point":[4,8,-2]},"name":"Aim"}));
    run(
        &mut s,
        "construct.plane.offset",
        json!({
            "name":"Bracket","base":"XY","offset":10,
            "attachment":{"origin":{"construct_point":"Pin"},"toward":{"construct_point":"Aim"},"offset":["gap",1,3]}
        }),
    );
    let bracket = &s.doc.find_feature("Bracket").unwrap().kind;
    for name in ["Pin", "Aim"] {
        assert!(bracket.names_feature(s.doc.find_feature(name).unwrap().id, name));
    }
    let id = run(&mut s, "sketch.create", json!({"plane":"Bracket"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let check = |s: &Session, origin: Vec3, x: Vec3| {
        let pl = plane(s, "Bracket");
        assert!(near(pl.origin, origin) && near(pl.x, x) && near(pl.normal(), Vec3::Z), "{pl:?}");
        assert_eq!(s.model.state().sketch(id).unwrap().plane, pl);
    };
    check(&s, Vec3::new(3., 7., 13.), Vec3::Y);
    run(&mut s, "timeline.rename", json!({"feature":"Aim","name":"Target"}));
    run(&mut s, "timeline.edit", json!({"feature":"Target","set":{"def.point":{"type":"point","p":[8,5,6]}}}));
    check(&s, Vec3::new(6., 6., 13.), Vec3::X);
    run(&mut s, "edit.undo", json!({}));
    check(&s, Vec3::new(3., 7., 13.), Vec3::Y);
    run(&mut s, "edit.redo", json!({}));
    let mut cold = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    cold.refresh();
    check(&cold, Vec3::new(6., 6., 13.), Vec3::X);
    run(&mut cold, "parameters.change", json!({"name":"gap","expression":"4 mm"}));
    check(&cold, Vec3::new(8., 6., 13.), Vec3::X);
    run(&mut cold, "timeline.edit", json!({"feature":"Pin","set":{"def.point":{"type":"point","p":[2,5,9]}}}));
    check(&cold, Vec3::new(6., 6., 13.), Vec3::X);
    run(
        &mut cold,
        "timeline.redefine",
        json!({
            "feature":"Bracket","command":"construct.plane.offset","params":{"base":"XY","offset":12}
        }),
    );
    check(&cold, Vec3::new(6., 6., 15.), Vec3::X);
}

#[test]
fn shared_attachment_rotates_a_pad_about_its_first_hole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":60,"width":44,"height":4,"body_name":"Plate"}));
    run(&mut s, "construct.point.vertex", json!({"point":{"point":[14,12,4]},"name":"Pin"}));
    run(&mut s, "construct.point.vertex", json!({"point":{"point":[44,12,4]},"name":"Aim"}));
    run(
        &mut s,
        "sketch.create",
        json!({
            "name":"Pad","plane":{"face":[30,22,4]},"project_edges":false,
            "attachment":{"origin":{"construct_point":"Pin"},"toward":{"construct_point":"Aim"}}
        }),
    );
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-4,-4],"p1":[34,4]}));
    for x in [0, 30] {
        run(&mut s, "sketch.circle.center", json!({"center":[x,0],"radius":2.5}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Pad","distance":7,"profiles":[0],"operation":"new","body_name":"Rib"}));
    let check = |s: &mut Session, min: Vec3, max: Vec3| {
        let measured = run(s, "inspect.measure", json!({}));
        let body = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Rib").unwrap();
        let bounds = |key: &str| serde_json::from_value::<Vec3>(body["bbox"][key].clone()).unwrap();
        assert!(near(bounds("min"), min) && near(bounds("max"), max), "{body}");
    };
    check(&mut s, Vec3::new(10., 8., 4.), Vec3::new(48., 16., 11.));
    // Move the second hole by turning the 30 mm centre line to (24, 18). The four
    // corners of the pad turn about the first hole by the same angle.
    run(&mut s, "timeline.edit", json!({"feature":"Aim","set":{"def.point":{"type":"point","p":[38,30,4]}}}));
    check(&mut s, Vec3::new(8.4, 6.4, 4.), Vec3::new(43.6, 35.6, 11.));
}

#[test]
fn shared_attachment_on_face_redefines_preserves_and_clears_the_local_frame() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name":"height","expression":"20 mm"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":"height","body_name":"Box"}));
    let created = run(
        &mut s,
        "sketch.create",
        json!({
            "plane":{"face":[20,15,20]},"project_edges":false,
            "attachment":{"origin":{"vertex":[40,30,0]},"along":{"axis":"X"},"axis":"y"}
        }),
    );
    let id = created["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let frame = |s: &Session| s.model.state().sketch(id).unwrap().plane;
    assert!(near(frame(&s).origin, Vec3::new(40., 30., 20.)));
    assert!(near(frame(&s).y, Vec3::X) && near(frame(&s).x, -Vec3::Y));
    run(&mut s, "parameters.change", json!({"name":"height","expression":"25 mm"}));
    assert!(near(frame(&s).origin, Vec3::new(40., 30., 25.)), "{:?}", frame(&s));
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":"XY","offset":3}));
    assert!(near(frame(&s).origin, Vec3::new(40., 30., 3.)) && near(frame(&s).y, Vec3::X));
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":"XY","attachment":{"origin":{"point":[5,7,9]},"rotation":[0,0,90]}}));
    assert!(near(frame(&s).origin, Vec3::new(5., 7., 0.)) && near(frame(&s).x, Vec3::Y));
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":"XY","attachment":null}));
    assert!(near(frame(&s).origin, Vec3::ZERO) && near(frame(&s).x, Vec3::X));
}

#[test]
fn shared_attachment_edits_keep_the_support_offset_and_flip() {
    let mut s = crate::session();
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","offset":4,"flip":"x"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let frame = |s: &Session| s.model.state().sketch(id).unwrap().plane;
    let support = frame(&s);
    assert!(near(support.normal(), -Vec3::Z));
    run(&mut s, "sketch.redefine", json!({"sketch":id,"attachment":{"offset":[3,0,0],"rotation":[0,0,90]}}));
    assert!(near(frame(&s).origin, support.origin + support.x * 3.) && near(frame(&s).x, support.y));
    let before = s.doc.to_json();
    for change in [json!({"offset":2}), json!({"frame":"world"}), json!({"flip":false})] {
        let mut params = json!({"sketch":id,"attachment":null});
        params.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        assert!(s.execute("sketch.redefine", &params).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
    run(&mut s, "sketch.redefine", json!({"sketch":id,"attachment":null}));
    assert!(near(frame(&s).origin, support.origin) && near(frame(&s).x, support.x) && near(frame(&s).y, support.y));
}

#[test]
fn shared_attachment_redefine_keeps_the_facing_of_the_rotated_sketch() {
    let mut s = crate::session();
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","attachment":{"rotation":[180,0,0]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let before = s.model.state().sketch(id).unwrap().plane;
    assert!(near(before.normal(), -Vec3::Z));
    let out = run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":"XY"}));
    let after = s.model.state().sketch(id).unwrap().plane;
    assert!(out["flip"].is_null() && near(after.x, before.x) && near(after.y, before.y), "{out} {after:?}");
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":"XY","attachment":null}));
    assert!(near(s.model.state().sketch(id).unwrap().plane.normal(), Vec3::Z));
}

/// A plane made from only an axis starts from the world XY of when it was made. About world X that
/// is (0, -sin, cos) of the angle, in a part turned 90 degrees about X as well: started from the
/// part's own XY, 60 degrees would face (0, -cos, -sin) instead.
#[test]
fn shared_attachment_redefine_keeps_the_start_of_a_plane_from_only_an_axis() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","axis":[1,0,0],"angle":"90 deg","translate":[0,0,0]}));
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[20,0,0]},"name":"Hinge"}));
    let params = json!({"axis":"Hinge","angle":"30 deg","name":"Mount","attachment":{"offset":[1,2,3]}});
    let id = run(&mut s, "construct.plane.at_angle", params)["feature"].clone();
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    let made = plane(&s, "Mount");
    assert!(near(made.normal(), Vec3::new(0., -sin, cos)), "{made:?}");
    for (angle, normal) in [("60 deg", Vec3::new(0., -cos, sin)), ("30 deg", Vec3::new(0., -sin, cos))] {
        let params = json!({"axis":"Hinge","angle":angle});
        run(&mut s, "timeline.redefine", json!({"feature":id,"command":"construct.plane.at_angle","params":params}));
        assert!(near(plane(&s, "Mount").normal(), normal), "{angle}: {:?}", plane(&s, "Mount"));
    }
    assert!(near(plane(&s, "Mount").origin, made.origin), "the attachment stays: {:?}, not {made:?}", plane(&s, "Mount"));
}

#[test]
fn shared_attachment_translates_before_intrinsic_rotations_and_rebuilds() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name":"turn","expression":"90 deg"}));
    let id = run(
        &mut s,
        "sketch.create",
        json!({
            "plane":"XY","attachment":{"offset":[1,2,3],"rotation":[90,"turn",0]}
        }),
    )["sketch"]
        .as_u64()
        .unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let pl = s.model.state().sketch(id).unwrap().plane;
    assert!(near(pl.origin, Vec3::new(1., 2., 3.)) && near(pl.x, Vec3::Y) && near(pl.normal(), Vec3::X), "{pl:?}");
    run(&mut s, "parameters.change", json!({"name":"turn","expression":"0 deg"}));
    let pl = s.model.state().sketch(id).unwrap().plane;
    assert!(near(pl.normal(), -Vec3::Y) && near(pl.x, Vec3::X), "{pl:?}");
}

#[test]
fn shared_attachment_maps_world_picks_once_in_a_moved_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,0]}));
    let attachment = json!({"origin":{"point":[52,3,7]},"toward":{"point":[52,4,0]}});
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","attachment":attachment}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let local = s.model.state().sketch(id).unwrap().plane;
    assert!(near(local.origin, Vec3::new(2., 3., 0.)) && near(local.x, Vec3::Y), "{local:?}");
    run(
        &mut s,
        "construct.plane.three_points",
        json!({
            "a":{"point":[50,0,0]},"b":{"point":[55,0,0]},"c":{"point":[50,5,0]},"name":"Mount","attachment":attachment
        }),
    );
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[0,20,0]}));
    let world = plane(&s, "Mount");
    assert!(near(world.origin, Vec3::new(52., 23., 0.)) && near(world.x, Vec3::Y), "{world:?}");
}

#[test]
fn shared_attachment_from_another_component_follows_that_placement() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "construct.point.vertex", json!({"point":{"point":[4,3,7]},"name":"Pin"}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    let attachment = json!({"origin":{"construct_point":"Pin"}});
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","attachment":attachment}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"point":"Pin"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"name":"Mount","base":"XY","offset":0,"attachment":attachment}));
    let check = |s: &Session, y| {
        let expected = Vec3::new(54., y, 0.);
        let state = s.model.state();
        let resolved = state.sketch(id).unwrap();
        assert!(near(resolved.plane.origin, expected));
        let sk = &resolved.sketch;
        let link = &sk.links[0];
        let pin = sk.points.get(sk.link_points(&link.id)[0]).unwrap().pos;
        assert!(!link.lost && pin.x.abs() < 1e-9 && pin.y.abs() < 1e-9, "{pin:?}");
        assert!(near(plane(s, "Mount").origin, expected));
    };
    check(&s, 3.);
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[0,20,0]}));
    check(&s, 23.);
}

#[test]
fn shared_attachment_keeps_its_world_position_when_moved_to_its_part() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name":"shift","expression":"1 mm"}));
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    let id = run(
        &mut s,
        "sketch.create",
        json!({
            "plane":{"face":[55,5,10]},"project_edges":false,
            "attachment":{"origin":{"point":[52,3,7]},"toward":{"point":[52,4,0]},"offset":["shift",0,0],"rotation":[0,0,90]}
        }),
    )["sketch"]
        .as_u64()
        .unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let before = s.world_state().unwrap().sketch(id).unwrap().plane;
    let out = run(&mut s, "component.move_sketches.to_parts", json!({}));
    assert_eq!(out["moved"], 1, "{out}");
    let after = s.world_state().unwrap().sketch(id).unwrap().plane;
    assert!(near(before.origin, after.origin) && near(before.x, after.x), "{before:?} {after:?}");
    run(&mut s, "parameters.change", json!({"name":"shift","expression":"2 mm"}));
    let local = s.model.state().sketch(id).unwrap().plane;
    assert!(near(local.origin, Vec3::new(2., 5., 10.)) && near(local.x, -Vec3::X), "{local:?}");
}

#[test]
fn shared_attachment_pasted_with_an_offset_moves_once_with_its_copied_points() {
    let mut s = crate::session();
    let feature = |s: &Session| s.doc.features.last().unwrap().id;
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"}));
    let block = feature(&s);
    run(&mut s, "construct.plane.offset", json!({"name":"Mount","base":"XY","offset":50}));
    let mut sketch = |attachment: Value| {
        let id = run(&mut s, "sketch.create", json!({"plane":"Mount","attachment":attachment}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        id
    };
    // One sketch starts at a corner of the box, the other one only points toward it.
    let corner = sketch(json!({"origin":{"vertex":[40,30,20]},"toward":{"vertex":[40,0,20]}}));
    let aimed = sketch(json!({"toward":{"vertex":[40,30,20]}}));
    let mut paste = |features: Value| {
        run(&mut s, "timeline.copy", json!({"features":features}));
        let pasted = run(&mut s, "timeline.paste", json!({"translate":[100,10,5]}));
        pasted["pasted"].as_array().unwrap().iter().map(|f| f["id"].as_u64().unwrap()).collect::<Vec<_>>()
    };
    // Mount stays behind each time. With the box, both copies move by the offset and no further.
    let with_box = paste(json!([block, corner, aimed]));
    // Without it, the copy keeps the original's corner as its origin, on a support 5 mm higher.
    let alone = paste(json!([corner]));
    let expected = [
        (corner, Vec3::new(40., 30., 50.), -Vec3::Y),
        (aimed, Vec3::new(0., 0., 50.), Vec3::new(0.8, 0.6, 0.)),
        (with_box[1], Vec3::new(140., 40., 55.), -Vec3::Y),
        (with_box[2], Vec3::new(100., 10., 55.), Vec3::new(0.8, 0.6, 0.)),
        (alone[0], Vec3::new(40., 30., 55.), -Vec3::Y),
    ];
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    reopened.refresh();
    for s in [&s, &reopened] {
        for (id, origin, x) in expected {
            let pl = s.model.state().sketch(id).unwrap().plane;
            assert!(near(pl.origin, origin) && near(pl.x, x) && near(pl.normal(), Vec3::Z), "sketch {id}: {pl:?}");
        }
    }
}

/// A sketch right on an origin plane moves with the paste too: its support becomes a plane of its own.
#[test]
fn shared_attachment_on_an_origin_plane_moves_with_the_paste() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"}));
    let block = s.doc.features.last().unwrap().id;
    let aimed = run(&mut s, "sketch.create", json!({"plane":"XY","attachment":{"toward":{"vertex":[40,30,20]}}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.copy", json!({"features":[block, aimed]}));
    let pasted = run(&mut s, "timeline.paste", json!({"translate":[100,10,5]}));
    let copy = pasted["pasted"][1]["id"].as_u64().unwrap();
    for (id, origin) in [(aimed, Vec3::ZERO), (copy, Vec3::new(100., 10., 5.))] {
        let pl = s.model.state().sketch(id).unwrap().plane;
        assert!(near(pl.origin, origin) && near(pl.x, Vec3::new(0.8, 0.6, 0.)) && near(pl.normal(), Vec3::Z), "sketch {id}: {pl:?}");
    }
}

#[test]
fn shared_attachment_datum_follows_a_reparented_occurrence() {
    let mut s = crate::session();
    let parent = run(&mut s, "component.create", json!({"name":"Parent","grounded":false}));
    let child = run(&mut s, "component.create", json!({"name":"Pin","parent":0,"grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":child,"translate":[10,0,0]}));
    run(&mut s, "component.activate", json!({"component":0}));
    let attachment = json!({"origin":format!("o:{child}/origin/O")});
    let id = run(&mut s, "sketch.create", json!({"plane":"XY","attachment":attachment}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"name":"Mount","base":"XY","offset":0,"attachment":attachment}));
    run(&mut s, "occurrence.reparent", json!({"occurrence":child,"parent":parent["component"]}));
    run(&mut s, "occurrence.move", json!({"occurrence":parent["occurrence"],"translate":[0,20,0]}));
    let expected = Vec3::new(10., 20., 0.);
    assert!(near(s.model.state().sketch(id).unwrap().plane.origin, expected));
    assert!(near(plane(&s, "Mount").origin, expected));
}

#[test]
fn shared_attachment_rejects_missing_ambiguous_or_undefined_references_atomically() {
    let mut s = crate::session();
    let before = s.doc.to_json();
    for a in [
        json!({"along":{"axis":"Z"}}),
        json!({"origin":{"point":[2,3,7]},"toward":{"point":[2,3,-4]}}),
        json!({"origin":{"construct_point":"Missing"}}),
        json!({"along":{"axis":"X"},"toward":{"point":[1,0,0]}}),
        json!({"axis":"y"}),
        json!({"offset":[1,2]}),
        json!({"rotation":[1,2,"unknownAngle"]}),
        json!({"direction":{"axis":"X"}}),
    ] {
        for (command, p) in
            [("sketch.create", json!({"plane":"XY","attachment":a})), ("construct.plane.offset", json!({"base":"XY","offset":0,"attachment":a}))]
        {
            assert!(s.execute(command, &p).is_err(), "{command} {p}");
            assert_eq!(before, s.doc.to_json(), "{command} {p}");
        }
    }
}

#[test]
fn construction_plane_names_cannot_be_reused_by_new_features() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "body_name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}));
    let before = s.doc.clone();
    for (command, params) in [
        ("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Mid"})),
        ("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": " Mid "})),
        ("sketch.create", json!({"plane": "XY", "name": "Mid"})),
        ("solid.box", json!({"length": 1, "width": 1, "height": 1, "name": "Mid"})),
        ("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Box1"})),
    ] {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("another feature is called"), "{command}: {error}");
        assert_eq!(s.doc, before, "{command}: a refused creation changes nothing");
    }
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "Upper"}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let mirrored = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Block (2)").unwrap();
    assert_eq!(mirrored["bbox"]["min"][2], 35.0);
    assert_eq!(mirrored["bbox"]["max"][2], 40.0);
}

#[test]
fn redefining_a_construction_plane_keeps_its_existing_name() {
    let mut s = crate::session();
    let id = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}))["feature"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "Mid", "name": "Profile"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "construct.plane.offset", "params": {"base": "XY", "offset": 20, "name": "Mid"}}),
    );
    assert_eq!(s.doc.feature(id).unwrap().name, "Mid");
    assert_eq!(s.doc.features.len(), 2);
    assert!(near(plane(&s, "Mid").origin, Vec3::new(0.0, 0.0, 20.0)));
    run(&mut s, "edit.undo", json!({}));
    assert!(near(plane(&s, "Mid").origin, Vec3::new(0.0, 0.0, 10.0)));
    run(&mut s, "edit.redo", json!({}));
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    assert_eq!(reopened.doc.feature(id).unwrap().name, "Mid");
    assert!(near(plane(&reopened, "Mid").origin, Vec3::new(0.0, 0.0, 20.0)));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
}

#[test]
fn renamed_construction_references_survive_edits_and_reopening() {
    let mut s = crate::session();
    let spine = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": "Spine"}, "name": "Fence"}));
    let pin = run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "Pin"}, "b": {"point": [30, 30, 30]}, "name": "Brace"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"construct_point": "Pin"}, "name": "Copy"}));
    let before = (*s.doc).clone();
    run(&mut s, "timeline.rename", json!({"feature": "Spine", "name": "Mast"}));
    run(&mut s, "timeline.rename", json!({"feature": "Pin", "name": "Peg"}));
    let fence = run(&mut s, "timeline.inspect", json!({"feature": "Fence"}));
    assert_eq!(fence["definition"]["plane"]["line"]["feature"], spine);
    let brace = run(&mut s, "timeline.inspect", json!({"feature": "Brace"}));
    assert_eq!(brace["definition"]["def"]["a"]["feature"], pin);
    let renamed = (*s.doc).clone();
    for _ in 0..2 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(*s.doc, before);
    for _ in 0..2 {
        run(&mut s, "edit.redo", json!({}));
    }
    assert_eq!(*s.doc, renamed);
    // An edit may still name a construction point or axis: it is kept by its id.
    run(&mut s, "timeline.edit", json!({"feature": "Brace", "set": {"def.a": {"type": "construct_point", "name": "Peg"}}}));
    run(&mut s, "timeline.edit", json!({"feature": "Fence", "set": {"plane.line": {"type": "axis", "name": "mast"}}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Brace"}))["definition"]["def"]["a"]["feature"], pin);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], spine);
    // So may an edit of just the name: `plane.line.name` is read as the stored reference's.
    run(&mut s, "timeline.edit", json!({"feature": "Brace", "set": {"def.a.name": "Peg"}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Brace"}))["definition"]["def"]["a"]["feature"], pin);
    run(&mut s, "timeline.edit", json!({"feature": "Fence", "set": {"plane.line.name": "Mast"}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], spine);
    run(&mut s, "timeline.edit", json!({"feature": "Mast", "set": {"def.b": {"type": "plane", "plane": {"type": "origin", "name": "XY"}}}}));
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    for session in [&s, &reopened] {
        assert!(session.model.results.iter().all(|r| r.error.is_none()), "{:?}", session.model.results);
        assert!(parallel(plane(session, "Fence").normal(), Vec3::Z));
        assert!(parallel(axis(session, "Brace").1, Vec3::new(1.0, 1.0, 1.0)));
        assert!(near(point(session, "Copy"), Vec3::ZERO));
    }
}

/// A construction pick given by its id, or by its name in another letter case, is kept by the
/// feature's id: a rename leaves it alone and the rebuild finds it, also after reopening (#28984,
/// #28953).
#[test]
fn construction_picks_by_id_or_letter_case_keep_the_features_id() {
    let mut s = part();
    let spine = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    let pin = run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}))["feature"].as_u64().unwrap();
    let wall = run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "Wall"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": spine.to_string()}, "name": "Fence"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "pin"}, "b": {"point": [30, 30, 30]}, "name": "Brace"}));
    let ring = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cyl"], "axis": "spine", "count": 3}))["feature"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Trace"}));
    run(&mut s, "sketch.project", json!({"refs": [{"plane": wall.to_string()}]}));
    run(&mut s, "sketch.finish", json!({}));
    let kept = |s: &Session, feature: &str| serde_json::to_string(s.doc.find_feature(feature).unwrap()).unwrap();
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], spine);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Brace"}))["definition"]["def"]["a"]["feature"], pin);
    let axis_kept = format!("\"axis_feature\":{spine}");
    let plane_kept = format!("{{\"type\":\"construction_plane\",\"feature\":{wall}}}");
    assert!(kept(&s, &ring.to_string()).contains(&axis_kept), "{}", kept(&s, &ring.to_string()));
    assert!(kept(&s, "Trace").contains(&plane_kept), "{}", kept(&s, "Trace"));
    run(&mut s, "timeline.rename", json!({"feature": "Spine", "name": "Mast"}));
    run(&mut s, "timeline.rename", json!({"feature": "Pin", "name": "Peg"}));
    run(&mut s, "timeline.rename", json!({"feature": "Wall", "name": "Side"}));
    assert!(kept(&s, &ring.to_string()).contains(&axis_kept));
    assert!(kept(&s, "Trace").contains(&plane_kept));
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    for session in [&s, &reopened] {
        assert!(session.model.results.iter().all(|r| r.error.is_none()), "{:?}", session.model.results);
        assert!(parallel(axis(session, "Brace").1, Vec3::new(1.0, 1.0, 1.0)));
        assert_eq!(session.model.state().bodies.iter().filter(|b| b.name.starts_with("Cyl")).count(), 3);
    }
}

/// A construction axis is kept by its id (#28953). Two axes may share a name: the name alone is
/// refused, listing both ids, and an id picks one. Deleted, the axis is named in the error of the
/// feature built on it, also after reopening.
#[test]
fn construction_axes_sharing_a_name_are_told_apart_by_id_and_named_when_deleted() {
    let mut s = crate::session();
    let first = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    let second = run(&mut s, "construct.axis.two_planes", json!({"a": "XY", "b": "XZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    let error =
        s.execute("construct.plane.perpendicular", &json!({"plane": "XZ", "line": {"axis": "Spine"}, "name": "Fence"})).unwrap_err().to_string();
    assert!(error.contains(&format!("ids {first}, {second}")), "{error}");
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": first.to_string()}, "name": "Fence"}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], first);
    run(&mut s, "timeline.delete", json!({"feature": first}));
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    for session in [&s, &reopened] {
        let fence = session.doc.find_feature("Fence").unwrap().id;
        let error = session.model.results.iter().find(|r| r.id == fence).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains("Spine"), "the deleted axis is named: {error}");
    }
}

/// A construction plane, axis or point that was deleted is named as deleted in the error of the
/// feature built on it, which asks for another (#44700): a sketch on the plane, a pattern about
/// the axis, and planes through the axis or the point. Before, the plane was given by its id, and
/// the axis and the point as ones that must come earlier in the timeline. Each feature built on
/// it is called `User`.
#[test]
fn a_deleted_construction_plane_axis_or_point_is_named_as_deleted_where_it_is_used() {
    fn spin(s: &mut Session) {
        run(s, "construct.axis.two_points", json!({"a": {"point": [30, 5, 0]}, "b": {"point": [30, 5, 10]}, "name": "Spin"}));
    }
    fn sketch_on_plane(s: &mut Session) {
        run(s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Shelf"}));
        run(s, "sketch.create", json!({"plane": "Shelf", "name": "User"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
        run(s, "sketch.finish", json!({}));
    }
    fn pattern_about_axis(s: &mut Session) {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
        spin(s);
        run(s, "solid.pattern.circular", json!({"bodies": ["Box"], "axis": "Spin", "count": 3, "name": "User"}));
    }
    fn plane_through_axis(s: &mut Session) {
        spin(s);
        run(s, "construct.plane.axis_point", json!({"axis": {"axis": "Spin"}, "point": {"point": [0, 0, 0]}, "name": "User"}));
    }
    fn plane_through_point(s: &mut Session) {
        run(s, "construct.point.vertex", json!({"point": {"point": [0, 0, 7]}, "name": "Pin"}));
        let corners = json!({"a": {"construct_point": "Pin"}, "b": {"point": [10, 0, 7]}, "c": {"point": [0, 10, 7]}, "name": "User"});
        run(s, "construct.plane.three_points", corners);
    }
    let cases: [(fn(&mut Session), &str, &str); 4] = [
        (sketch_on_plane, "Shelf", "the construction plane `Shelf` was deleted; pick another plane"),
        (pattern_about_axis, "Spin", "the construction axis `Spin` was deleted; pick another axis"),
        (plane_through_axis, "Spin", "the construction axis `Spin` was deleted; pick another axis"),
        (plane_through_point, "Pin", "the construction point `Pin` was deleted; pick another point"),
    ];
    for (make, gone, want) in cases {
        let mut s = crate::session();
        make(&mut s);
        let deleted = run(&mut s, "timeline.delete", json!({"feature": gone}));
        assert_eq!(deleted["failing"], json!([{"feature": "User", "error": want}]), "{gone}");
    }
}

#[test]
fn renamed_hidden_axes_and_points_stay_hidden_through_undo_redo() {
    let mut s = crate::session();
    run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}));
    run(&mut s, "browser.visibility", json!({"items": ["Spine", "Pin", "XY"], "visible": false}));
    for (old, new) in [("Spine", "Mast"), ("Pin", "Peg")] {
        run(&mut s, "timeline.rename", json!({"feature": old, "name": new}));
        assert!(!s.construction_visible(new));
        assert!(!s.visibility.hidden_origin.iter().any(|n| n == old));
        run(&mut s, "edit.undo", json!({}));
        assert!(!s.construction_visible(old));
        assert!(!s.visibility.hidden_origin.iter().any(|n| n == new));
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.construction_visible(new));
    }
    assert!(!s.construction_visible("XY"));
}

/// The line through `o` along `d` contains `p`.
fn on_line(o: Vec3, d: Vec3, p: Vec3) -> bool {
    let d = d.normalized().unwrap_or(Vec3::Z);
    (p - o - d * (p - o).dot(d)).len() < 1e-3
}

fn on_plane(pl: &Plane, p: Vec3) -> bool {
    (p - pl.origin).dot(pl.normal()).abs() < 1e-3
}

#[test]
fn plane_through_axis_and_point_contains_both_and_rejects_an_on_axis_point() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.axis_point", json!({"axis": {"axis": "Z"}, "point": {"point": [10, 20, 30]}, "name": "Fence"}));
    let pl = plane(&s, "Fence");
    for p in [Vec3::ZERO, Vec3::Z * 100.0, Vec3::new(10.0, 20.0, 30.0)] {
        assert!(on_plane(&pl, p), "{p:?} is on {pl:?}");
    }
    assert!(parallel(pl.normal(), Vec3::new(-20.0, 10.0, 0.0)));
    let before = s.doc.to_json();
    let error = s.execute("construct.plane.axis_point", &json!({"axis": {"axis": "Z"}, "point": {"point": [0, 0, 50]}})).unwrap_err();
    assert!(error.to_string().contains("point is on the axis"), "{error}");
    assert_eq!(s.doc.to_json(), before, "a degenerate plane leaves the design unchanged");
}

#[test]
fn plane_through_axis_and_point_follows_renamed_sources_edits_undo_and_reopen() {
    let mut s = crate::session();
    let spine =
        run(&mut s, "construct.axis.two_points", json!({"a":{"point":[5,6,7]},"b":{"point":[5,6,17]},"name":"Spine"}))["feature"].as_u64().unwrap();
    let pin = run(&mut s, "construct.point.vertex", json!({"point":{"point":[15,6,7]},"name":"Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"axis":"Spine"},"point":{"construct_point":"Pin"},"name":"Fence"}));
    assert!(parallel(plane(&s, "Fence").normal(), Vec3::Y));
    run(&mut s, "timeline.rename", json!({"feature":"Spine","name":"Mast"}));
    run(&mut s, "timeline.rename", json!({"feature":"Pin","name":"Peg"}));
    let definition = run(&mut s, "timeline.inspect", json!({"feature":"Fence"}));
    assert_eq!(definition["definition"]["plane"]["axis"]["feature"], spine);
    assert_eq!(definition["definition"]["plane"]["point"]["feature"], pin);
    run(&mut s, "timeline.edit", json!({"feature":"Peg","set":{"def.point":{"type":"point","p":[5,16,7]}}}));
    assert!(parallel(plane(&s, "Fence").normal(), Vec3::X), "point edit rotates the dependent plane");
    run(&mut s, "edit.undo", json!({}));
    assert!(parallel(plane(&s, "Fence").normal(), Vec3::Y));
    run(&mut s, "edit.redo", json!({}));
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    assert!(cold.model.results.iter().all(|r| r.error.is_none()), "{:?}", cold.model.results);
    let pl = plane(&cold, "Fence");
    assert!(parallel(pl.normal(), Vec3::X));
    assert!(on_plane(&pl, Vec3::new(5.0, 16.0, 7.0)));
    run(&mut cold, "sketch.create", json!({"plane":"Fence"}));
}

#[test]
fn plane_through_axis_and_point_accepts_straight_model_and_sketch_lines() {
    let mut s = part();
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"edge":[20,0,0]},"point":{"vertex":[40,30,0]},"name":"Base"}));
    assert!(parallel(plane(&s, "Base").normal(), Vec3::Z));
    let sk = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    let line = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    let curve = line["curves"][0].as_str().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"sketch":sk,"curve":curve},"point":{"point":[0,0,10]},"name":"Side"}));
    assert!(parallel(plane(&s, "Side").normal(), Vec3::Y));
}

#[test]
fn plane_through_point_square_to_line_takes_a_point_on_or_off_the_line() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Z"}, "point": {"point": [0, 0, 5]}, "name": "Cap"}));
    let pl = plane(&s, "Cap");
    assert!(parallel(pl.normal(), Vec3::Z), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(0.0, 0.0, 5.0)));
    assert!(!on_plane(&pl, Vec3::new(0.0, 0.0, 6.0)));
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Z"}, "point": {"point": [10, 20, 30]}, "name": "Wall"}));
    let pl = plane(&s, "Wall");
    assert!(parallel(pl.normal(), Vec3::Z), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(10.0, 20.0, 30.0)));
    assert!(!on_plane(&pl, Vec3::new(10.0, 20.0, 31.0)));
    // An edge and its end vertex, the picks of #15334, make the plane square to the edge there.
    let mut p = part();
    run(&mut p, "construct.plane.square_to_line", json!({"line": {"edge": [20, 0, 0]}, "point": {"vertex": [40, 30, 0]}, "name": "End"}));
    let pl = plane(&p, "End");
    assert!(parallel(pl.normal(), Vec3::X), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(40.0, 30.0, 0.0)));
    assert!(on_plane(&pl, Vec3::new(40.0, 0.0, 20.0)));
}

/// #14695: a distance moves a plane square to a line from its point along the line, and one along a
/// path from its position along the path, either way; it follows a parameter and is saved.
#[test]
fn a_plane_along_a_path_or_square_to_a_line_goes_on_by_a_distance() {
    let mut s = part();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "-25 mm"}));
    // The edge along X at the front of the 40 long box, from a corner of it that is not on the edge.
    let (edge, corner) = (json!({"edge": [20, 0, 0]}), json!({"vertex": [40, 30, 0]}));
    run(&mut s, "construct.plane.square_to_line", json!({"line": edge, "point": corner, "distance": "gap", "name": "From corner"}));
    let runs = plane(&s, "From corner").normal();
    assert!(parallel(runs, Vec3::X));
    // The way the line runs decides the side.
    let x = |s: &Session, name: &str| plane(s, name).origin.x;
    assert!((x(&s, "From corner") - (40.0 - 25.0 * runs.x)).abs() < 1e-9);
    for (name, more, along) in [
        ("Start", json!({"t": 0, "distance": 12}), 12.0),
        ("End", json!({"t": 1, "distance": "gap"}), 15.0),
        ("Middle", json!({"distance": "1 cm"}), 30.0),
        ("Whole", json!({"t": 0, "distance": 40}), 40.0),
        ("Plain", json!({"t": 0.25}), 10.0),
    ] {
        let mut p = json!({"path": edge, "name": name});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(&mut s, "construct.plane.along_path", p);
        let from_start = if plane(&s, name).normal().x > 0.0 { x(&s, name) } else { 40.0 - x(&s, name) };
        assert!((from_start - along).abs() < 1e-9, "{name}: {from_start}, not {along}");
    }
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "-5 mm"}));
    assert!((x(&s, "From corner") - (40.0 - 5.0 * runs.x)).abs() < 1e-9);

    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    for name in ["From corner", "Start", "End", "Middle", "Plain"] {
        assert!((x(&s, name) - x(&cold, name)).abs() < 1e-9, "{name} after saving");
    }
    let plain = serde_json::to_value(&s.doc.find_feature("Plain").unwrap().kind).unwrap();
    assert!(plain["plane"].get("distance").is_none(), "nothing is saved without a distance: {plain}");
}

/// #14695: in an inch design with `gap` at 0.25 in, a distance of `1 - gap` is 0.75 in (19.05 mm) when
/// the plane is built, as when it is checked, for both planes and on the saved design.
#[test]
fn a_distance_beside_a_parameter_is_in_the_designs_unit() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "0.25 in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    let line = json!({"sketch": "Path", "curve": "l"});
    run(&mut s, "construct.plane.along_path", json!({"path": line, "t": 0, "distance": "1 - gap", "name": "Along"}));
    run(&mut s, "construct.plane.square_to_line", json!({"line": line, "point": {"point": [0, 0, 0]}, "distance": "1 - gap", "name": "Square"}));
    let cold = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for s in [&s, &cold] {
        for name in ["Along", "Square"] {
            let at = plane(s, name);
            let along = at.origin.x * at.normal().x.signum();
            assert!((along - 19.05).abs() < 1e-9, "{name}: {at:?}");
        }
    }
}

/// #14695: the distance is measured along a curved path and along a whole tangent chain, not
/// straight; past an end of the path, and as anything but a length, it is refused.
#[test]
fn a_distance_along_a_path_is_measured_on_its_curves_and_stays_on_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    // 30 straight, then a quarter turn of radius 20 up to (50, 20).
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["flat"]}));
    let mid = [30.0 + 20.0 * 0.5f64.sqrt(), 20.0 - 20.0 * 0.5f64.sqrt()];
    run(&mut s, "sketch.arc.three_point", json!({"start": [30, 0], "through": mid, "end": [50, 20], "id": "turn"}));
    run(&mut s, "sketch.finish", json!({}));
    let quarter = 10.0 * std::f64::consts::PI;
    // Half the turn along the arc alone, and along the chain from its start.
    run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "Slot", "curve": "turn"}, "t": 0, "distance": quarter / 2.0, "name": "Arc"}));
    run(
        &mut s,
        "construct.plane.along_path",
        json!({"path": {"sketch": "Slot", "curve": "flat"}, "chain": true, "t": 0, "distance": 30.0 + quarter / 2.0, "name": "Chain"}),
    );
    for name in ["Arc", "Chain"] {
        let at = plane(&s, name);
        assert!(near(at.origin, Vec3::new(mid[0], mid[1], 0.0)), "{name}: {at:?}");
        assert!(parallel(at.normal(), Vec3::new(1.0, 1.0, 0.0)), "{name}: {at:?}");
    }
    let count = s.doc.features.len();
    for (more, says) in [
        (json!({"t": 1, "distance": 5}), "5.000 mm past the end of the path, which is 30.000 mm long"),
        (json!({"t": 0.5, "distance": -20}), "5.000 mm past the start"),
        (json!({"distance": "30 deg"}), "distance"),
        (json!({"distance": true}), "distance"),
        (json!({"t": 2, "distance": 1}), "0 (its start) to 1"),
    ] {
        let mut p = json!({"path": {"sketch": "Slot", "curve": "flat"}});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let e = s.execute("construct.plane.along_path", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{more}: {e}");
        assert_eq!(s.doc.features.len(), count, "{more} leaves nothing behind");
    }
}

#[test]
fn plane_through_point_square_to_line_accepts_a_model_edge_a_face_axis_and_a_sketch_line() {
    let mut s = part();
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let curve = line["curves"][0].as_str().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"sketch": sk, "curve": curve}, "point": {"point": [0, 0, 10]}, "name": "Side"}));
    let pl = plane(&s, "Side");
    assert!(parallel(pl.normal(), Vec3::X), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(0.0, 0.0, 10.0)));
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"face": [65, 0, 5]}, "point": {"point": [0, 0, 3]}, "name": "Bore"}));
    assert!(parallel(plane(&s, "Bore").normal(), Vec3::Z), "a cylinder face gives its axis");
}

#[test]
fn plane_through_point_square_to_line_follows_renamed_sources_edits_undo_and_reopen() {
    let mut s = crate::session();
    let spine = run(&mut s, "construct.axis.two_points", json!({"a": {"point": [5, 6, 7]}, "b": {"point": [5, 6, 17]}, "name": "Spine"}))["feature"]
        .as_u64()
        .unwrap();
    let pin = run(&mut s, "construct.point.vertex", json!({"point": {"point": [15, 6, 7]}, "name": "Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Spine"}, "point": {"construct_point": "Pin"}, "name": "Ward"}));
    assert!(parallel(plane(&s, "Ward").normal(), Vec3::Z));
    run(&mut s, "timeline.rename", json!({"feature": "Spine", "name": "Mast"}));
    run(&mut s, "timeline.rename", json!({"feature": "Pin", "name": "Peg"}));
    let definition = run(&mut s, "timeline.inspect", json!({"feature": "Ward"}));
    assert_eq!(definition["definition"]["plane"]["line"]["feature"], spine);
    assert_eq!(definition["definition"]["plane"]["point"]["feature"], pin);
    run(&mut s, "timeline.edit", json!({"feature": "Peg", "set": {"def.point": {"type": "point", "p": [5, 16, 17]}}}));
    let pl = plane(&s, "Ward");
    assert!(parallel(pl.normal(), Vec3::Z), "the plane stays square to the axis when the point moves");
    // The new point leaves the plane of the old one (Z 7 → 17), so a plane that never follows the
    // edit fails the assertions on both sides.
    assert!(on_plane(&pl, Vec3::new(5.0, 16.0, 17.0)));
    assert!(!on_plane(&pl, Vec3::new(15.0, 6.0, 7.0)), "the plane left the old point behind");
    run(&mut s, "edit.undo", json!({}));
    let pl = plane(&s, "Ward");
    assert!(on_plane(&pl, Vec3::new(15.0, 6.0, 7.0)), "undo puts the point back");
    assert!(!on_plane(&pl, Vec3::new(5.0, 16.0, 17.0)), "undo puts the plane back too");
    run(&mut s, "edit.redo", json!({}));
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    assert!(cold.model.results.iter().all(|r| r.error.is_none()), "{:?}", cold.model.results);
    let pl = plane(&cold, "Ward");
    assert!(parallel(pl.normal(), Vec3::Z));
    assert!(on_plane(&pl, Vec3::new(5.0, 16.0, 17.0)));
    run(&mut cold, "sketch.create", json!({"plane": "Ward"}));
}

/// Issue #12851: construct.plane.axis_point with an edge pick whose circle centre lies on the
/// axis (e.g. rim of a cylinder or revolved torus). The centre is on the axis, so resolving the
/// edge pick to the centre would refuse with "the point is on the axis". Instead, resolve to the
/// picked point on the edge, supporting picks at any angle around the rim.
#[test]
fn plane_through_axis_and_circular_edge_centered_on_axis_succeeds() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 1, 0], "radius": 15, "height": 30, "body_name": "Cyl"}));
    // Edge at 0 degrees round the rim (x = 15, y = 30, z = 0).
    run(
        &mut s,
        "construct.plane.axis_point",
        json!({
            "axis": {"axis": "Y"},
            "point": {"edge": [15, 30, 0]},
            "name": "PlaneAt0Deg"
        }),
    );
    let pl0 = plane(&s, "PlaneAt0Deg");
    assert!(parallel(pl0.normal(), Vec3::Z), "normal is {:?}", pl0.normal());
    assert!(on_plane(&pl0, Vec3::new(15.0, 30.0, 0.0)));
    assert!(on_plane(&pl0, Vec3::new(0.0, 0.0, 0.0)));

    // Edge pick at 90 degrees round the rim (x = 0, y = 30, z = 15).
    run(
        &mut s,
        "construct.plane.axis_point",
        json!({
            "axis": {"axis": "Y"},
            "point": {"edge": [0, 30, 15]},
            "name": "PlaneAt90Deg"
        }),
    );
    let pl90 = plane(&s, "PlaneAt90Deg");
    assert!(parallel(pl90.normal(), Vec3::X), "normal is {:?}", pl90.normal());
    assert!(on_plane(&pl90, Vec3::new(0.0, 30.0, 15.0)));
}

#[test]
fn plane_through_axis_and_point_in_a_moved_component_keeps_its_world_picks() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,0]}));
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[50,0,0]},"b":{"point":[50,0,10]},"name":"Mast"}));
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"axis":"Mast"},"point":{"point":[60,0,0]},"name":"Fence"}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[0,20,0]}));
    let pl = plane(&s, "Fence");
    assert!(parallel(pl.normal(), Vec3::Y));
    for p in [Vec3::new(50.0, 20.0, 0.0), Vec3::new(50.0, 20.0, 10.0), Vec3::new(60.0, 20.0, 0.0)] {
        assert!(on_plane(&pl, p), "{p:?} on {pl:?}");
    }
    run(&mut s, "component.activate", json!({"component":0}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Fence","command":"construct.plane.axis_point","params":{"axis":{"axis":"Mast"},"point":{"point":[70,20,0]}}}),
    );
    let definition = run(&mut s, "timeline.inspect", json!({"feature":"Fence"}));
    assert_eq!(
        definition["definition"]["plane"]["point"],
        json!({"type":"point","p":[20.,0.,0.]}),
        "redefine uses the feature's authoring frame, not the active root"
    );
}

#[test]
fn axis_through_cylinder_cone_or_torus() {
    let mut s = part();
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [65, 0, 5]}, "name": "A"}));
    let (o, d) = axis(&s, "A");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(60.0, 0.0, 0.0)), "{o:?} {d:?}");
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [12, 60, 0]}, "name": "T"}));
    let (o, d) = axis(&s, "T");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(0.0, 60.0, 0.0)), "{o:?} {d:?}");
    // A flat face has no axis.
    assert!(s.execute("construct.axis.through_cylinder", &json!({"face": {"face": [20, 15, 20]}})).is_err());
}

#[test]
fn axis_perpendicular_to_a_face_at_a_point() {
    let mut s = part();
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"face": [10, 10, 20]}, "point": {"point": [10, 10, 25]}, "name": "N"}));
    let (o, d) = axis(&s, "N");
    assert!(near(o, Vec3::new(10.0, 10.0, 20.0)) && parallel(d, Vec3::Z), "{o:?} {d:?}");
    // On the cylinder: radial through the point.
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"face": [65, 0, 5]}, "point": {"point": [70, 0, 5]}, "name": "R"}));
    let (o, d) = axis(&s, "R");
    assert!(near(o, Vec3::new(65.0, 0.0, 5.0)) && parallel(d, Vec3::X), "{o:?} {d:?}");
    // An origin plane or a construction plane in place of a face (#23006): square to it,
    // from the point's foot on it.
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"plane": "XZ"}, "point": {"point": [10, 10, 25]}, "name": "P"}));
    let (o, d) = axis(&s, "P");
    assert!(near(o, Vec3::new(10.0, 0.0, 25.0)) && parallel(d, Vec3::Y), "{o:?} {d:?}");
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 7, "name": "Shelf"}));
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"plane": "Shelf"}, "point": {"point": [3, 4, 50]}, "name": "S"}));
    let (o, d) = axis(&s, "S");
    assert!(near(o, Vec3::new(3.0, 4.0, 7.0)) && parallel(d, Vec3::Z), "{o:?} {d:?}");
}

/// #11065: with no point the axis goes through the middle of a flat face, its holes left out, and
/// follows it. A round face or a plane has no middle, so the point is asked for.
#[test]
fn axis_through_the_middle_of_a_flat_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "name": "Box"}));
    let id = run(&mut s, "construct.axis.normal_to_face", json!({"face": {"face": [3, 4, 10]}, "name": "M"}))["feature"].as_u64().unwrap();
    let (o, d) = axis(&s, "M");
    assert!(near(o, Vec3::new(20.0, 10.0, 10.0)) && parallel(d, Vec3::Z), "{o:?} {d:?}");
    // Edit Feature shows its face alone, and the same parameters make it again.
    let solidcraft_doc::FeatureKind::ConstructionAxis { def, .. } = &s.doc.feature(id).unwrap().kind else { panic!("no axis") };
    let (command, refs) = crate::cmd::picked_axis_refs(def);
    assert_eq!((command, refs.iter().map(|r| r.0).collect::<Vec<_>>()), ("construct.axis.normal_to_face", vec!["face"]));
    let face = serde_json::to_value(refs[0].1).unwrap();
    run(&mut s, "timeline.redefine", json!({"feature": "M", "command": command, "params": {"face": face}}));
    // A longer and higher box: still its middle, also in the saved design opened again.
    run(&mut s, "timeline.edit", json!({"feature": "Box", "set": {"length": "60", "height": "15"}}));
    let mut reopened = crate::session_new(serde_json::from_slice(&serde_json::to_vec(&*s.doc).unwrap()).unwrap());
    reopened.refresh();
    for session in [&s, &reopened] {
        let (o, d) = axis(session, "M");
        assert!(near(o, Vec3::new(30.0, 10.0, 15.0)) && parallel(d, Vec3::Z), "{o:?} {d:?}");
    }
    // A 10 by 10 hole with its middle at x = 50: (1200 * 30 - 100 * 50) / 1100.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 30, "corner": [45, 5, -5], "operation": "cut"}));
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"face": [3, 4, 15]}, "name": "H"}));
    let (o, _) = axis(&s, "H");
    assert!(near(o, Vec3::new(31000.0 / 1100.0, 10.0, 15.0)), "{o:?}");

    let mut s = part();
    let why = s.execute("construct.axis.normal_to_face", &json!({"face": {"face": [65, 0, 5]}})).unwrap_err().to_string();
    assert!(why.contains("only a flat face of a body has a middle"), "{why}");
    let why = s.execute("construct.axis.normal_to_face", &json!({"face": {"plane": "XZ"}})).unwrap_err().to_string();
    assert!(why.contains("only a flat face of a body has a middle"), "{why}");
    // The report's own command says which one does it.
    let why = s.execute("construct.axis.through_cylinder", &json!({"face": {"face": [20, 15, 20]}})).unwrap_err().to_string();
    assert!(why.contains("the face is not a cylinder, cone or torus") && why.contains("Axis Perpendicular To Face or Plane"), "{why}");
}

#[test]
fn axis_through_two_planes() {
    let mut s = part();
    run(&mut s, "construct.axis.two_planes", json!({"a": {"plane": "XZ"}, "b": {"face": [40, 15, 10]}, "name": "L"}));
    let (o, d) = axis(&s, "L");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(40.0, 0.0, 0.0)), "{o:?} {d:?}");
    assert!(s.execute("construct.axis.two_planes", &json!({"a": "XY", "b": {"face": [20, 15, 20]}})).is_err(), "parallel");
}

#[test]
fn axis_through_two_points() {
    let mut s = part();
    run(&mut s, "construct.axis.two_points", json!({"a": {"vertex": [0.5, 0.5, 0.5]}, "b": {"vertex": [39, 29, 19]}, "name": "D"}));
    let (o, d) = axis(&s, "D");
    assert!(on_line(o, d, Vec3::ZERO) && parallel(d, Vec3::new(40.0, 30.0, 20.0)), "{o:?} {d:?}");
}

#[test]
fn axis_through_an_edge() {
    let mut s = part();
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [20, 0, 0]}, "name": "E"}));
    let (o, d) = axis(&s, "E");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::ZERO), "{o:?} {d:?}");
    // A circular edge is not straight.
    assert!(s.execute("construct.axis.edge", &json!({"edge": {"edge": [65, 0, 10]}})).is_err());
}

/// Every axis reports the command that made it and the parameter each of its saved references
/// belongs under (`picked_axis_refs`), which is what Edit Feature fills the command's form from.
#[test]
fn every_axis_kind_reports_its_command_and_reference_parameters() {
    use solidcraft_doc::construct::{AxisDef, GeoRef};
    let mut s = part();
    for (command, params) in [
        ("construct.axis.through_cylinder", json!({"face": {"face": [65, 0, 5]}})),
        ("construct.axis.normal_to_face", json!({"face": {"face": [10, 10, 20]}, "point": {"point": [10, 10, 25]}})),
        ("construct.axis.two_planes", json!({"a": {"plane": "XZ"}, "b": {"plane": "YZ"}})),
        ("construct.axis.two_points", json!({"a": {"vertex": [0.5, 0.5, 0.5]}, "b": {"point": [30, 30, 30]}})),
        ("construct.axis.edge", json!({"edge": {"edge": [20, 0, 0]}})),
    ] {
        let id = run(&mut s, command, params)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::ConstructionAxis { def, .. } = &s.doc.feature(id).unwrap().kind else {
            panic!("{command}: not a construction axis");
        };
        let (found, refs) = crate::cmd::picked_axis_refs(def);
        assert_eq!(found, command);
        let (keys, saved): (&[&str], &[&GeoRef]) = match def {
            AxisDef::ThroughFace { face } => (&["face"], &[face]),
            AxisDef::NormalToFace { face, point } => (&["face", "point"], &[face, point]),
            AxisDef::TwoPlanes { a, b } => (&["a", "b"], &[a, b]),
            AxisDef::TwoPoints { a, b } => (&["a", "b"], &[a, b]),
            AxisDef::Edge { edge } => (&["edge"], &[edge]),
        };
        assert_eq!(refs.iter().map(|(key, _)| *key).collect::<Vec<_>>(), keys, "{command}");
        assert!(refs.iter().zip(saved).all(|((_, reference), saved)| reference == saved), "{command}: {refs:?}");
    }
}

#[test]
fn every_point_kind_reports_its_command_and_reference_parameters() {
    use solidcraft_doc::construct::{GeoRef, PointDef};
    let mut s = part();
    for (command, params) in [
        ("construct.point.vertex", json!({"point": {"vertex": [39, 29, 19]}})),
        ("construct.point.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [40, 15, 0]}})),
        ("construct.point.three_planes", json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "c": {"face": [20, 15, 20]}})),
        ("construct.point.center", json!({"of": {"edge": [65, 0, 10]}})),
        ("construct.point.edge_plane", json!({"edge": {"edge": [20, 0, 0]}, "plane": {"plane": "YZ"}})),
        ("construct.point.average", json!({"points": [{"vertex": [0.5, 0.5, 0.5]}, {"point": [30, 30, 30]}, {"vertex": [39, 29, 19]}]})),
    ] {
        let id = run(&mut s, command, params)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::ConstructionPoint { def } = &s.doc.feature(id).unwrap().kind else {
            panic!("{command}: not a construction point");
        };
        let (found, refs) = crate::cmd::picked_point_refs(def).unwrap();
        assert_eq!(found, command);
        let (keys, saved): (Vec<&str>, Vec<&GeoRef>) = match def {
            PointDef::At { point } => (vec!["point"], vec![point]),
            PointDef::TwoEdges { a, b } => (vec!["a", "b"], vec![a, b]),
            PointDef::ThreePlanes { a, b, c } => (vec!["a", "b", "c"], vec![a, b, c]),
            PointDef::Center { of } => (vec!["of"], vec![of]),
            PointDef::EdgeAndPlane { edge, plane, .. } => (vec!["edge", "plane"], vec![edge, plane]),
            PointDef::Average { points } => (vec!["points"; 3], points.iter().collect()),
            PointDef::AlongPath { .. } => panic!("{command}: a point along a path"),
        };
        assert_eq!(refs.iter().map(|(key, _)| *key).collect::<Vec<_>>(), keys, "{command}");
        assert!(refs.iter().zip(&saved).all(|((_, reference), saved)| reference == saved), "{command}: {refs:?}");
    }
    // A point along a path has its own form, with its position.
    let along = run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 0]}, "t": 0.25}))["feature"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPoint { def } = &s.doc.feature(along).unwrap().kind else { panic!("not a point") };
    assert!(crate::cmd::picked_point_refs(def).is_none());
}

/// In a moved component, an edit of a point names the edge it is given where the component
/// shows it, not on another body's edge that would be there unmoved: the point moves to the
/// first cylinder's centre, not the second's.
#[test]
fn point_edit_in_a_moved_component_names_the_edge_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    // Seen from the component, the first cylinder is at x = 10, the second at x = 110: the
    // second's rim lies where the first's is shown.
    run(&mut s, "solid.cylinder", json!({"base": [110, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [210, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 50, 0], "radius": 3, "height": 10}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [53, 50, 10]}, "name": "Hub"}));
    assert!(near(point(&s, "Hub"), Vec3::new(50.0, 50.0, 10.0)), "made: {:?}", point(&s, "Hub"));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "timeline.redefine", json!({"feature": "Hub", "command": "construct.point.center", "params": {"of": {"edge": [115, 0, 10]}}}));
    assert!(near(point(&s, "Hub"), Vec3::new(110.0, 0.0, 10.0)), "edited: {:?}", point(&s, "Hub"));
}

/// tangency-labs/solidcore#3641: an edge pick beside another body names the nearest body's edge
/// instead of the first body whose edge lies within 1% of its size, and honours an explicit `body`
/// when edges meet.
#[test]
fn a_round_edge_beside_another_body_keeps_its_own_centre() {
    // 1. Plate then cylinder: pick on the cylinder rim, 0.5 mm from the plate's straight edge.
    //    Both body creation orders must name the cylinder rim and place the centre at base + height.
    for cylinder_first in [false, true] {
        let mut s = crate::session();
        if cylinder_first {
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [105.5, 50, 0]}));
            run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
        } else {
            run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [105.5, 50, 0]}));
        }
        let pick = json!({"edge": [100.5, 50, 10]});
        run(&mut s, "construct.point.center", json!({"of": pick, "name": "Hub"}));
        let want = Vec3::new(105.5, 50.0, 10.0);
        assert!(near(point(&s, "Hub"), want), "cylinder_first={cylinder_first}: {:?}", point(&s, "Hub"));
        let cyl_prefix = if cylinder_first { "\"name\":\"F1:" } else { "\"name\":\"F2:" };
        let def = run(&mut s, "timeline.inspect", json!({"feature": "Hub"}))["definition"].to_string();
        assert!(def.contains(cyl_prefix), "cylinder_first={cylinder_first}: {def}");

        if !cylinder_first {
            // Undo/redo actually removes and restores `Hub` itself, and save/reopen preserves it.
            run(&mut s, "edit.undo", json!({}));
            assert!(construction_points(&s).iter().all(|p| p.1 != "Hub"), "undo must remove Hub");
            run(&mut s, "edit.redo", json!({}));
            assert!(near(point(&s, "Hub"), want), "redo: {:?}", point(&s, "Hub"));
            let saved = s.doc.to_json();
            let mut reopened = crate::session();
            reopened.doc = solidcraft_doc::Document::from_json(&saved).unwrap().into();
            reopened.refresh();
            assert!(near(point(&reopened, "Hub"), want), "reopened: {:?}", point(&reopened, "Hub"));
        }

        // Along-path on the same pick stays on the cylinder rim (radius 5 around `want`), and
        // Axis Through Edge refuses the circular edge instead of taking the plate's straight edge.
        run(&mut s, "construct.point.along_path", json!({"path": pick, "t": 0.5, "name": "OnRim"}));
        let on_rim = point(&s, "OnRim");
        assert!((on_rim.z - 10.0).abs() < 1e-3 && (on_rim.dist(want) - 5.0).abs() < 1e-3, "cylinder_first={cylinder_first}: {on_rim:?}");
        let err = s.execute("construct.axis.edge", &json!({"edge": pick, "name": "NotStraight"})).unwrap_err().to_string();
        assert!(err.contains("not straight"), "cylinder_first={cylinder_first}: {err}");
    }

    // 2. Two cylinders (r=40, then r=5): a pick on the smaller rim 0.5 mm from the larger rim
    //    must not silently name the larger cylinder's rim and return (0, 0, 10).
    for small_first in [false, true] {
        let mut s = crate::session();
        if small_first {
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [45.5, 0, 0]}));
            run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 10, "base": [0, 0, 0]}));
        } else {
            run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 10, "base": [0, 0, 0]}));
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [45.5, 0, 0]}));
        }
        run(&mut s, "construct.point.center", json!({"of": {"edge": [40.5, 0, 10]}, "name": "SmallHub"}));
        assert!(near(point(&s, "SmallHub"), Vec3::new(45.5, 0.0, 10.0)), "small_first={small_first}: {:?}", point(&s, "SmallHub"));
    }

    // 3. Coincident point on two tangent rims: `body` chooses which rim is named; an exact tie
    //    with no `body` keeps the first body; a `body` with no edge there falls back to the nearest.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 0, 0], "body_name": "Left"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [10, 0, 0], "body_name": "Right"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [100, 0, 0], "body_name": "Far"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 10], "body": "Left"}, "name": "OnLeft"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 10], "body": "Right"}, "name": "OnRight"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 10]}, "name": "Tie"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [15, 0, 10], "body": "Far"}, "name": "Fallback"}));
    assert!(near(point(&s, "OnLeft"), Vec3::new(0.0, 0.0, 10.0)), "OnLeft: {:?}", point(&s, "OnLeft"));
    assert!(near(point(&s, "OnRight"), Vec3::new(10.0, 0.0, 10.0)), "OnRight: {:?}", point(&s, "OnRight"));
    assert!(near(point(&s, "Tie"), Vec3::new(0.0, 0.0, 10.0)), "Tie: {:?}", point(&s, "Tie"));
    assert!(near(point(&s, "Fallback"), Vec3::new(10.0, 0.0, 10.0)), "Fallback: {:?}", point(&s, "Fallback"));

    // 4. Curved rim very close to a straight edge: exact curve distance (0) beats a nearby straight
    //    edge (0.145 mm) even when the cylinder's display polyline has a larger chord error.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 100, "height": 10, "base": [200.02, 50, 0]}));
    let theta = std::f64::consts::PI + 0.05;
    let at = [200.02 + 100.0 * theta.det_cos(), 50.0 + 100.0 * theta.det_sin(), 10.0];
    run(&mut s, "construct.point.center", json!({"of": {"edge": at}, "name": "LargeRim"}));
    assert!(near(point(&s, "LargeRim"), Vec3::new(200.02, 50.0, 10.0)), "LargeRim: {:?}", point(&s, "LargeRim"));

    // 5. Editing an earlier feature moves the cylinder and the named centre follows it.
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "10"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": "H", "base": [105.5, 50, 0]}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [100.5, 50, 10]}, "name": "Follow"}));
    assert!(near(point(&s, "Follow"), Vec3::new(105.5, 50.0, 10.0)), "before edit: {:?}", point(&s, "Follow"));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "25"}));
    assert!(near(point(&s, "Follow"), Vec3::new(105.5, 50.0, 25.0)), "after edit: {:?}", point(&s, "Follow"));

    // 6. Three bodies: a farther earlier body (1.8 * tol) must not mask a second body (0.9 * tol)
    //    that ties the global nearest (0) within body tolerance.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 0, 0]}));
    let tol = s.model.state().bodies[0].body.tolerance().max(1e-7);
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [-5.0 - 1.8 * tol, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 5.0 + 0.9 * tol, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [5.0, 0, 0]}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [0, 0, 10]}, "name": "GlobalTie"}));
    assert!(near(point(&s, "GlobalTie"), Vec3::new(0.0, 5.0, 10.0)), "GlobalTie: {:?}", point(&s, "GlobalTie"));
}

/// In a moved component, an edit of a point along a path takes the new edge where it is shown.
#[test]
fn point_along_a_path_edit_in_a_moved_component_takes_the_edge_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [100, 0, 0]}));
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [120, 0, 0]}, "t": 0.5, "name": "Mark"}));
    assert!(near(point(&s, "Mark"), Vec3::new(120.0, 0.0, 0.0)), "made: {:?}", point(&s, "Mark"));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Mark", "command": "construct.point.along_path", "params": {"path": {"edge": [140, 15, 0]}, "t": 0.5}}),
    );
    assert!(near(point(&s, "Mark"), Vec3::new(140.0, 15.0, 0.0)), "edited: {:?}", point(&s, "Mark"));
}

/// A component moved by (100, 0, 0) with two cylinders 100 mm apart: seen from the component,
/// the second one stands where the first one is shown (#30211).
fn two_cylinders_in_a_moved_component() -> Session {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": [110, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [210, 0, 0], "radius": 5, "height": 10}));
    s
}

/// #30211: a point, an axis and a plane made in a moved component from picks on the first
/// cylinder are on the first cylinder, not on the second one that would be there unmoved.
#[test]
fn construction_in_a_moved_component_names_its_picks_where_they_are_shown() {
    let mut s = two_cylinders_in_a_moved_component();
    run(&mut s, "construct.point.center", json!({"of": {"edge": [115, 0, 10]}, "name": "Hub"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [115, 0, 5]}, "name": "Spine"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [115, 0, 5]}, "name": "Touch"}));
    assert!(near(point(&s, "Hub"), Vec3::new(110.0, 0.0, 10.0)), "{:?}", point(&s, "Hub"));
    let (o, d) = axis(&s, "Spine");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(110.0, 0.0, 0.0)), "{o:?} {d:?}");
    let pl = plane(&s, "Touch");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(115.0, 0.0, 5.0)), "{pl:?}");
    // Each pick keeps the first cylinder's name: the feature follows that cylinder.
    for name in ["Hub", "Spine", "Touch"] {
        let definition = run(&mut s, "timeline.inspect", json!({"feature": name}))["definition"].to_string();
        assert!(definition.contains("\"name\":\"F3:"), "{name}: {definition}");
    }
}

/// #30211: an edit of an axis in a moved component names its new pick where it is shown.
#[test]
fn axis_edit_in_a_moved_component_names_its_pick_where_it_is_shown() {
    let mut s = two_cylinders_in_a_moved_component();
    run(&mut s, "solid.cylinder", json!({"base": [50, 50, 0], "radius": 3, "height": 10}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [53, 50, 5]}, "name": "Spine"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Spine", "command": "construct.axis.through_cylinder", "params": {"face": {"face": [115, 0, 5]}}}),
    );
    let (o, d) = axis(&s, "Spine");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(110.0, 0.0, 0.0)), "{o:?} {d:?}");
}

/// #30211: a root cylinder where a moved component's cylinder is modelled, unmoved, does not take
/// a pick on the component's cylinder, on creation or in an edit.
#[test]
fn construction_in_a_moved_component_is_not_named_after_a_root_body_under_its_unmoved_picks() {
    let mut s = crate::session();
    // Its side and top rim pass through (15, 0, z), where the component's cylinder lies unmoved,
    // but its centre is at x = 9.
    run(&mut s, "solid.cylinder", json!({"base": [9, 0, 0], "radius": 6, "height": 10}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": [110, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [150, 50, 0], "radius": 3, "height": 10}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [115, 0, 10]}, "name": "Hub"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [153, 50, 5]}, "name": "Spine"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let params = json!({"face": {"face": [115, 0, 5]}});
    run(&mut s, "timeline.redefine", json!({"feature": "Spine", "command": "construct.axis.through_cylinder", "params": params}));
    assert!(near(point(&s, "Hub"), Vec3::new(110.0, 0.0, 10.0)), "{:?}", point(&s, "Hub"));
    let (o, d) = axis(&s, "Spine");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(110.0, 0.0, 0.0)), "{o:?} {d:?}");
}

/// #30211: an offset plane through a corner, and a plane at an angle turned about a corner, made
/// in a moved component, go through the corner where it is shown, not the corner of the other
/// box that would be there unmoved.
#[test]
fn planes_through_a_corner_in_a_moved_component_take_the_corner_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0]}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "through": {"vertex": [110, 10, 10]}, "name": "Wall"}));
    let pl = plane(&s, "Wall");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    let tilted = json!({"base": "XY", "axis": "Y", "angle": "10 deg", "direction_only": true, "pivot": {"vertex": [110, 10, 10]}, "name": "Ramp"});
    run(&mut s, "construct.plane.at_angle", tilted);
    // It turns about the line along Y in the base plane under the corner.
    let pl = plane(&s, "Ramp");
    assert!(on_plane(&pl, Vec3::new(110.0, 0.0, 0.0)) && on_plane(&pl, Vec3::new(110.0, 10.0, 0.0)), "{pl:?}");
    // On the first box's side face rather than a base plane.
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [100, 5, 5]}, "through": {"vertex": [110, 10, 10]}, "name": "Facing"}));
    let pl = plane(&s, "Facing");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    let tilted = json!({"base": {"face": [105, 5, 10]}, "axis": "Y", "angle": "10 deg", "direction_only": true, "pivot": {"vertex": [110, 10, 10]}, "name": "Lean"});
    run(&mut s, "construct.plane.at_angle", tilted);
    let pl = plane(&s, "Lean");
    assert!(on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"edge": [110, 5, 10]}, "angle": "10 deg", "name": "Hinge"}));
    let pl = plane(&s, "Hinge");
    assert!(on_plane(&pl, Vec3::new(110.0, 0.0, 10.0)) && on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    // An edit from the root takes the new corner where it is shown too.
    run(&mut s, "component.activate", json!({"component": 0}));
    let params = json!({"base": "YZ", "through": {"vertex": [100, 10, 10]}});
    run(&mut s, "timeline.redefine", json!({"feature": "Wall", "command": "construct.plane.offset", "params": params}));
    let pl = plane(&s, "Wall");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(100.0, 10.0, 10.0)), "{pl:?}");
}

/// #36438: a point added to a tangent plane where it already touches changes nothing, the way the
/// plane faces included: in a hole as on a shaft, it faces as the surface without the point does
/// (away from the axis), so a sketch on it extrudes to the same side.
#[test]
fn a_point_added_where_a_tangent_plane_touches_leaves_it_as_it_was() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "center": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, -20], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [50, 0, 0], "operation": "new"}));
    for (name, at) in [("Hole", [0.0, 10.0, 5.0]), ("Shaft", [50.0, 5.0, 5.0])] {
        let params = json!({"face": {"face": at}, "at": at, "name": name});
        run(&mut s, "construct.plane.tangent", params);
        let before = plane(&s, name);
        let with_point = json!({"face": {"face": at}, "at": at, "point": {"point": at}});
        run(&mut s, "timeline.redefine", json!({"feature": name, "command": "construct.plane.tangent", "params": with_point}));
        let after = plane(&s, name);
        assert!(near(after.origin, before.origin) && after.normal().dot(before.normal()) > 0.999, "{name}: {before:?} became {after:?}");
        assert!(after.normal().dot(Vec3::Y) > 0.999, "{name}: faces away from the axis: {after:?}");
    }
}

/// #36438: a point that leaves a hole's wall for the round on its rim keeps the plane facing the
/// way it faced on the wall (away from the axis), so the plane does not turn over at the seam.
#[test]
fn a_tangent_plane_at_a_point_keeps_its_side_round_a_hole_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "center": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, -20], "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 10, 10]], "radius": 2}));
    // On the round 10 degrees from the wall: the round's tube is about (0, 12, 8), radius 2.
    let t = 10.0_f64.to_radians();
    let on_round = [0.0, 12.0 - 2.0 * t.det_cos(), 8.0 + 2.0 * t.det_sin()];
    for (name, at) in [("Wall", [0.0, 10.0, 0.0]), ("Round", on_round)] {
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 10, 0]}, "point": {"point": at}, "name": name}));
    }
    let (wall, round) = (plane(&s, "Wall"), plane(&s, "Round"));
    assert!(wall.normal().dot(Vec3::Y) > 0.999, "{wall:?}");
    assert!(round.normal().dot(wall.normal()) > 0.9, "the plane turned over at the seam: {round:?}");
}

/// #26900: a tangent plane placed at a corner in a moved component touches at the corner where it is
/// shown, not at the corner of the other box that would be there unmoved.
#[test]
fn a_tangent_plane_at_a_corner_in_a_moved_component_takes_the_corner_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0]}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [110, 5, 5]}, "point": {"vertex": [110, 10, 10]}, "name": "T"}));
    let pl = plane(&s, "T");
    assert!(parallel(pl.normal(), Vec3::X) && near(pl.origin, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
}

#[test]
fn axis_through_an_edge_of_one_of_several_bodies_sharing_its_name() {
    // A bar along X and a wall along Y, members of one Frame Member feature, so their edges share names. An axis
    // through the wall's top near edge (along Y) is that edge, found again by its name where it was picked, not the
    // same-named edge of the bar, which runs along X.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[222.5, -200, 0], [222.5, 200, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Frame"}));
    let wall = s.model.state().bodies.iter().map(|b| b.body.exact_bounds().unwrap()).find(|b| b.min.x > 150.0).unwrap();
    let at = Vec3::new(wall.min.x, 0.0, wall.max.z);
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [at.x, at.y, at.z]}, "name": "E"}));
    let (o, d) = axis(&s, "E");
    assert!(parallel(d, Vec3::Y) && on_line(o, d, at), "{o:?} {d:?}");

    let mut state = (*s.model.state()).clone();
    let wall_body = state.bodies.iter().find(|b| b.body.exact_bounds().unwrap().min.x > 150.0).unwrap();
    let name = solidcraft_doc::naming::edge_names_at(wall_body, &[at]).remove(0);
    let expected = wall_body.name.clone();
    // Raising the pick 100 mm puts it beyond both members' reach. The wall's edge
    // midpoint remains nearer than the bar's: their horizontal separation exceeds 100 mm.
    let stale = at + Vec3::new(0.0, 0.0, 100.0);
    for _ in 0..2 {
        let (body, _, _) = solidcraft_doc::construct::named_edge_pick(&state, stale, &name).unwrap();
        assert_eq!(body, expected, "a stale pick chooses the nearer member in either body order");
        state.bodies.reverse();
    }
}

#[test]
fn point_at_a_vertex() {
    let mut s = part();
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [39, 29, 19]}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(40.0, 30.0, 20.0)));
}

/// A vertex named by its edges is where every one of them ends. The bottom front edge and the
/// uprights at both its ends don't all meet anywhere, so their names give no vertex and the pick
/// decides: the top front corner, not an end of the first edge.
#[test]
fn a_vertex_is_where_every_named_edge_ends() {
    let mut s = part();
    let state = s.model.state();
    let b = state.body("Box").unwrap_or_else(|| panic!("no Box"));
    let at = [Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0)];
    let edges = solidcraft_doc::naming::edge_names_at(b, &at);
    assert!(edges.iter().all(|n| !n.is_empty()), "{edges:?}");
    run(&mut s, "construct.point.vertex", json!({"point": {"type": "vertex", "at": [0, 0, 20], "edges": edges}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(0.0, 0.0, 20.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_through_two_edges() {
    let mut s = part();
    run(&mut s, "construct.point.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [40, 15, 0]}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(40.0, 0.0, 0.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_at_the_average_of_points_takes_any_number_in_any_order_and_follows_them() {
    let mut s = part();
    // two vertices: halfway between them
    run(&mut s, "construct.point.average", json!({"points": [{"vertex": [0.5, 0.5, 0.5]}, {"vertex": [39, 29, 19]}], "name": "M"}));
    assert!(near(point(&s, "M"), Vec3::new(20.0, 15.0, 10.0)), "{:?}", point(&s, "M"));
    // three points, given in either order: their centroid
    let corners = [json!({"vertex": [0.5, 0.5, 0.5]}), json!({"vertex": [39, 0.5, 0.5]}), json!({"vertex": [0.5, 29, 0.5]})];
    run(&mut s, "construct.point.average", json!({"points": corners, "name": "C"}));
    let reversed: Vec<Value> = corners.iter().rev().cloned().collect();
    run(&mut s, "construct.point.average", json!({"points": reversed, "name": "R"}));
    let centroid = Vec3::new(40.0 / 3.0, 10.0, 0.0);
    assert!(near(point(&s, "C"), centroid), "{:?}", point(&s, "C"));
    assert!(near(point(&s, "R"), centroid), "{:?}", point(&s, "R"));
    // four points, one a construction point that moves: the average follows it
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [0, 0, 0]}, "name": "A"}));
    let points = json!([{"construct_point": "A"}, {"point": [10, 20, 30]}, {"point": [10, 0, 0]}, {"point": [0, 20, 30]}]);
    run(&mut s, "construct.point.average", json!({"points": points, "name": "N"}));
    assert!(near(point(&s, "N"), Vec3::new(5.0, 10.0, 15.0)), "{:?}", point(&s, "N"));
    run(&mut s, "timeline.redefine", json!({"feature": "A", "command": "construct.point.vertex", "params": {"point": {"point": [-20, 0, 0]}}}));
    assert!(near(point(&s, "N"), Vec3::new(0.0, 10.0, 15.0)), "{:?}", point(&s, "N"));
    // saved as `{type: "average", points}`, and reopened where it was
    let saved = s.doc.to_json();
    assert!(saved.contains(r#""type":"average""#) || saved.contains(r#""type": "average""#), "{saved}");
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let reopened = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert!(near(point(&reopened, "N"), Vec3::new(0.0, 10.0, 15.0)), "{:?}", point(&reopened, "N"));
    // fewer than two points, or no list, is refused and adds nothing
    let features = s.doc.features.len();
    for params in [json!({}), json!({"points": []}), json!({"points": [{"point": [1, 2, 3]}]}), json!({"points": {"point": [1, 2, 3]}})] {
        assert!(s.execute("construct.point.average", &params).is_err(), "{params}");
    }
    assert_eq!(s.doc.features.len(), features);
}

#[test]
fn point_through_three_planes() {
    let mut s = part();
    run(
        &mut s,
        "construct.point.three_planes",
        json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "c": {"face": [20, 15, 20]}, "name": "P"}),
    );
    assert!(near(point(&s, "P"), Vec3::new(40.0, 30.0, 20.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_at_the_centre_of_a_circle_sphere_or_torus() {
    let mut s = part();
    run(&mut s, "construct.point.center", json!({"of": {"edge": [65, 0, 10]}, "name": "C"}));
    assert!(near(point(&s, "C"), Vec3::new(60.0, 0.0, 10.0)), "{:?}", point(&s, "C"));
    run(&mut s, "construct.point.center", json!({"of": {"face": [5, 0, 60]}, "name": "S"}));
    assert!(near(point(&s, "S"), Vec3::new(0.0, 0.0, 60.0)), "{:?}", point(&s, "S"));
    run(&mut s, "construct.point.center", json!({"of": {"face": [12, 60, 0]}, "name": "T"}));
    assert!(near(point(&s, "T"), Vec3::new(0.0, 60.0, 0.0)), "{:?}", point(&s, "T"));
}

/// The two points are `a` and `b`, in either order.
fn assert_two_sides(points: [Vec3; 2], a: Vec3, b: Vec3) {
    let [p, q] = points;
    assert!(near(p, a) && near(q, b) || near(p, b) && near(q, a), "{p:?} and {q:?}, not {a:?} and {b:?}");
}

/// #33741: a circular edge whose axis is parallel to the plane crosses it itself, at two points.
/// `other_side` takes the other one, and the choice holds when the model changes or is reopened.
#[test]
fn point_where_a_round_edge_crosses_a_plane() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "23 mm"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": "r", "height": 20, "body_name": "Cyl"}));
    let top = json!({"edge": [23, 0, 20]});
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "YZ", "name": "P"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "YZ", "other_side": true, "name": "Q"}));
    assert_two_sides([point(&s, "P"), point(&s, "Q")], Vec3::new(0.0, 23.0, 20.0), Vec3::new(0.0, -23.0, 20.0));
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "XZ", "name": "R"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "XZ", "other_side": true, "name": "S"}));
    assert_two_sides([point(&s, "R"), point(&s, "S")], Vec3::new(23.0, 0.0, 20.0), Vec3::new(-23.0, 0.0, 20.0));

    // A bigger cylinder keeps each point on its side, and so does the saved design.
    let sides = |s: &Session| ["P", "Q", "R", "S"].map(|name| point(s, name));
    let before = sides(&s);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "30 mm"}));
    for (now, then) in sides(&s).into_iter().zip(before) {
        assert!(near(now, Vec3::new(then.x * 30.0 / 23.0, then.y * 30.0 / 23.0, 20.0)), "{then:?} went to {now:?}");
    }
    let json = s.doc.to_json();
    assert_eq!(json.matches("\"other_side\"").count(), 2, "saved only where it is chosen");
    let saved = solidcraft_doc::Document::from_json(&json).unwrap();
    assert_eq!(saved.to_json(), json);

    // Touching the plane is one point, with or without `other_side`; missing it says so.
    let x = |at: f64| json!({"plane": {"origin": [at, 0, 0], "normal": [1, 0, 0]}});
    let top = json!({"edge": [30, 0, 20]});
    for (name, other) in [("T", false), ("U", true)] {
        run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": x(30.0), "other_side": other, "name": name}));
        assert!(near(point(&s, name), Vec3::new(30.0, 0.0, 20.0)), "{:?}", point(&s, name));
    }
    let missed = s.execute("construct.point.edge_plane", &json!({"edge": top, "plane": x(40.0)})).unwrap_err().to_string();
    assert!(missed.contains("does not cross the plane"), "{missed}");
    // A plane the axis does meet still takes the axis's point, and a straight edge stays refused.
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "XY", "name": "A"}));
    assert!(near(point(&s, "A"), Vec3::ZERO), "{:?}", point(&s, "A"));
    let mut s = part();
    let straight = s.execute("construct.point.edge_plane", &json!({"edge": {"edge": [20, 0, 0]}, "plane": "XZ"})).unwrap_err().to_string();
    assert!(straight.contains("parallel") || straight.contains("in the plane"), "{straight}");
}

/// In a moved component YZ is the component's own plane: the check for a second point reads the
/// picks where the point is made, so it agrees with the points, whichever component is active.
#[test]
fn point_where_a_round_edge_crosses_a_plane_in_a_moved_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "radius": 23, "height": 20}));
    let part = s.active_component;
    let picks = json!({"edge": {"edge": [123, 0, 20]}, "plane": "YZ"});
    run(&mut s, "construct.point.edge_plane", json!({"edge": picks["edge"], "plane": "YZ", "name": "P"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": picks["edge"], "plane": "YZ", "other_side": true, "name": "Q"}));
    assert_two_sides([point(&s, "P"), point(&s, "Q")], Vec3::new(100.0, 23.0, 20.0), Vec3::new(100.0, -23.0, 20.0));
    let twice = |s: &Session, component: u64| crate::cmd::point_has_other_side(s, &picks, component);
    assert!(twice(&s, part), "made in the component");
    run(&mut s, "component.activate", json!({"component": 0}));
    assert!(twice(&s, part), "edited from the root");
    assert!(!twice(&s, 0), "the root's YZ is 100 mm away");
}

/// An arc edge that crosses the plane once gives that point (#33741).
#[test]
fn point_where_an_arc_edge_crosses_a_plane_once() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 5}));
    let middle = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let x = json!({"plane": {"origin": [2, 0, 0], "normal": [1, 0, 0]}});
    run(&mut s, "construct.point.edge_plane", json!({"edge": {"edge": [middle, middle, 20]}, "plane": x, "name": "P"}));
    // On the round about (5, 5): 3 mm left of its centre, so 4 mm in front of it.
    assert!(near(point(&s, "P"), Vec3::new(2.0, 1.0, 20.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_at_edge_and_plane() {
    let mut s = part();
    run(
        &mut s,
        "construct.point.edge_plane",
        json!({"edge": {"edge": [20, 0, 0]}, "plane": {"plane": {"origin": [12, 0, 0], "normal": [1, 0, 0]}}, "name": "P"}),
    );
    assert!(near(point(&s, "P"), Vec3::new(12.0, 0.0, 0.0)), "{:?}", point(&s, "P"));
}

/// #25365: a sketch curve that crosses the plane once gives the point where it does.
#[test]
fn point_where_a_sketch_curve_crosses_a_plane() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 8], [20, -3], [30, 5]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let x = |at: f64| json!({"plane": {"origin": [at, 0, 0], "normal": [1, 0, 0]}});
    let sketch = s.doc.features.first().unwrap().id;
    let curve = |id: &str| json!({"sketch": sketch, "curve": id});
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("s1"), "plane": x(15.0), "name": "P"}));
    let p = point(&s, "P");
    // The spline is the cubic Bézier of its four poles; x runs evenly along it, so x = 15 is
    // half way, where y is (0 + 3·8 + 3·(-3) + 5) / 8.
    assert!(near(p, Vec3::new(15.0, 2.5, 0.0)), "{p:?}");
    let refused = |s: &mut Session, edge: Value, plane: Value| {
        s.execute("construct.point.edge_plane", &json!({"edge": edge, "plane": plane})).map_or_else(|e| e.to_string(), |v| v.to_string())
    };
    // A circle crosses the plane at two points: one, or with `other_side` the other (#33741).
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("c1"), "plane": x(50.0), "name": "C"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("c1"), "plane": x(50.0), "other_side": true, "name": "D"}));
    assert_two_sides([point(&s, "C"), point(&s, "D")], Vec3::new(50.0, 5.0, 0.0), Vec3::new(50.0, -5.0, 0.0));
    let none = refused(&mut s, curve("s1"), x(100.0));
    assert!(none.contains("does not cross"), "{none}");
    // Two of three crossings close together are still counted.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, -2.925], [10, 8.25], [20, -18.7416666666667], [30, 16.1]]}));
    run(&mut s, "sketch.finish", json!({}));
    let second = s.doc.features.last().unwrap().id;
    let thrice = refused(&mut s, json!({"sketch": second, "curve": "s1"}), json!({"plane": {"origin": [0, 0, 0], "normal": [0, 1, 0]}}));
    assert!(thrice.contains("more than twice"), "{thrice}");
    // A circle touching the plane meets it at one point.
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("c1"), "plane": x(55.0), "name": "T"}));
    assert!(near(point(&s, "T"), Vec3::new(55.0, 0.0, 0.0)), "{:?}", point(&s, "T"));
}

#[test]
fn point_along_a_path() {
    let mut s = part();
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 0]}, "t": 0.25, "name": "P"}));
    let p = point(&s, "P");
    assert!(near(p, Vec3::new(10.0, 0.0, 0.0)) || near(p, Vec3::new(30.0, 0.0, 0.0)), "{p:?}");
    // On an arc it is the arc's own point by arc length, to rounding: a third of a quarter turn
    // of radius 10 is 30° round. A t past either end is refused, not moved onto it.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch": "Round", "curve": arc});
    run(&mut s, "construct.point.along_path", json!({"path": path, "t": "1/3", "name": "Third"}));
    let third = point(&s, "Third");
    let want = Vec3::new(10.0 * (std::f64::consts::PI / 6.0).det_cos(), 5.0, 0.0);
    assert!(third.dist(want) < 1e-12, "{third:?} is {:e} off", third.dist(want));
    for t in [json!(1.5), json!(-0.25), json!("2")] {
        let e = s.execute("construct.point.along_path", &json!({"path": path, "t": t})).unwrap_err();
        assert!(e.to_string().contains("0 (its start) to 1 (its end)"), "t {t}: {e}");
        assert!(s.execute("construct.plane.along_path", &json!({"path": path, "t": t})).is_err(), "plane at t {t}");
    }
}

#[test]
fn midplane_between_parallel_and_meeting_faces() {
    let mut s = part();
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": {"face": [20, 15, 20]}, "name": "M"}));
    let m = plane(&s, "M");
    assert!(parallel(m.normal(), Vec3::Z) && on_plane(&m, Vec3::new(5.0, 5.0, 10.0)), "{m:?}");
    // Two sides meeting at the corner (40, 30): the diagonal plane through it.
    run(&mut s, "construct.plane.midplane", json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "name": "Q"}));
    let q = plane(&s, "Q");
    assert!(on_plane(&q, Vec3::new(40.0, 30.0, 0.0)) && on_plane(&q, Vec3::new(41.0, 31.0, 5.0)), "{q:?}");
}

/// #36621: planes that meet have two bisectors. XY and a plane 60° to it: the usual midplane halves
/// the 60°, the other one the 120°. Both hold the line the planes meet along, and the choice
/// follows the angle, survives saving, and is refused where the planes are parallel.
#[test]
fn midplane_can_take_the_other_bisector_of_planes_that_meet() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "60 deg"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "tilt", "name": "Slope"}));
    let slope = plane(&s, "Slope").normal();
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": "Slope", "name": "Near"}));
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": "Slope", "other_bisector": true, "name": "Far"}));
    let to_xy = |s: &Session, name: &str| {
        let m = plane(s, name);
        assert!(on_plane(&m, Vec3::ZERO) && on_plane(&m, Vec3::new(25.0, 0.0, 0.0)), "{name} holds the X axis: {m:?}");
        m.normal().dot(Vec3::Z).abs().clamp(0.0, 1.0).det_acos().to_degrees()
    };
    assert!((slope.dot(Vec3::Z).abs() - 0.5).abs() < 1e-9, "60° apart: {slope:?}");
    assert!((to_xy(&s, "Near") - 30.0).abs() < 1e-6 && (to_xy(&s, "Far") - 60.0).abs() < 1e-6);
    assert!(parallel(plane(&s, "Near").x, Vec3::X) && plane(&s, "Near").normal().dot(plane(&s, "Far").normal()).abs() < 1e-9);

    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "40 deg"}));
    assert!((to_xy(&s, "Near") - 20.0).abs() < 1e-6 && (to_xy(&s, "Far") - 70.0).abs() < 1e-6);
    let opened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(opened.find_feature("Far").unwrap().kind, s.doc.find_feature("Far").unwrap().kind, "saved with the feature");
    assert!(!serde_json::to_string(&opened.find_feature("Near").unwrap().kind).unwrap().contains("other_bisector"), "the usual one, not written");

    let before = s.doc.to_json();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Shelf"}));
    let error = s.execute("construct.plane.midplane", &json!({"a": "XY", "b": "Shelf", "other_bisector": true})).unwrap_err().to_string();
    assert!(error.contains("only one midplane"), "{error}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "the refusal left nothing behind");
}

#[test]
fn plane_through_two_edges() {
    let mut s = part();
    run(&mut s, "construct.plane.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [20, 30, 20]}, "name": "E"}));
    let e = plane(&s, "E");
    // The front-bottom and back-top edges: the slanted plane through both.
    assert!(on_plane(&e, Vec3::new(5.0, 0.0, 0.0)) && on_plane(&e, Vec3::new(5.0, 30.0, 20.0)), "{e:?}");
    assert!(s.execute("construct.plane.two_edges", &json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [40, 15, 20]}})).is_err(), "skew");
}

#[test]
fn plane_through_three_points() {
    let mut s = part();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 0]}, "name": "T"}),
    );
    let t = plane(&s, "T");
    assert!(on_plane(&t, Vec3::new(0.0, 0.0, 20.0)) && on_plane(&t, Vec3::new(40.0, 30.0, 0.0)) && on_plane(&t, Vec3::new(0.0, 30.0, 0.0)), "{t:?}");
}

#[test]
fn plane_tangent_to_an_extruded_circle() {
    // Refs #3674: use the reported sketch + extrude path, rather than a cylinder primitive.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "25.4 in", "operation": "new"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"body": "Body1", "face": [10, 0, 300]}, "name": "Tangent"}));
    let t = plane(&s, "Tangent");
    // The radius-10 circle extruded along Z has tangent plane x = 10 at this pick.
    assert!(parallel(t.normal(), Vec3::X) && on_plane(&t, Vec3::new(10.0, 0.0, 300.0)), "{t:?}");
    assert!(on_plane(&t, Vec3::new(10.0, 5.0, 400.0)), "{t:?}");
}

#[test]
fn plane_tangent_to_a_cylinder() {
    let mut s = part();
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [65, 0, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::X) && on_plane(&t, Vec3::new(65.0, 3.0, 9.0)), "{t:?}");
    // And to the sphere, where the pick lies over it.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 0, 65]}, "name": "U"}));
    let u = plane(&s, "U");
    assert!(parallel(u.normal(), Vec3::Z) && on_plane(&u, Vec3::new(3.0, 3.0, 65.0)), "{u:?}");
}

/// Both halves of a split keep the cut face under one name, so a pick on it is on two bodies'
/// faces, on one plane: the tangent plane is that plane, x = 10 (#31138). It was refused, saying
/// the face "no longer exists as it was picked", though it was picked a moment before.
#[test]
fn plane_tangent_to_the_cut_face_of_a_split() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [10, 17.5, 5.5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::X) && on_plane(&t, Vec3::new(10.0, 3.0, 2.0)) && on_plane(&t, Vec3::new(10.0, 30.0, 9.0)), "{t:?}");
    // With a point on it too (#26900).
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [10, 17.5, 5.5]}, "point": {"point": [10, 30, 9]}, "name": "P"}));
    let t = plane(&s, "P");
    assert!(parallel(t.normal(), Vec3::X) && near(t.origin, Vec3::new(10.0, 30.0, 9.0)), "{t:?}");
}

/// A box 30 x `W` x 10, `W` = 40, split at x = 10: both halves have side faces `F1:-y` and
/// `F1:+y`. The halves' names: the one from x = 0 to 10, then the one from 10 to 30.
fn split_with_a_width() -> (Session, [String; 2]) {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": "W", "height": 10, "operation": "new"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    let state = s.model.state();
    let of = |volume: f64| state.bodies.iter().find(|b| (b.measure().unwrap().volume - volume).abs() < 1e-6).unwrap().name.clone();
    let halves = [of(4000.0), of(8000.0)];
    drop(state);
    (s, halves)
}

/// #33219: a midplane between the side faces of one half of a split body was lost when a parameter
/// moved a face, because both halves' faces have the same name. The plane is at half the width for
/// either half, also when the pick gives no body, or gives the half that is not at the point.
#[test]
fn a_midplane_on_a_split_body_follows_its_width() {
    let (mut s, [near_half, far_half]) = split_with_a_width();
    let picks = [
        (5, Some(&near_half), &near_half),
        (20, Some(&far_half), &far_half),
        (5, None, &near_half),
        (20, None, &far_half),
        (5, Some(&far_half), &near_half),
    ];
    for (i, (x, given, _)) in picks.iter().enumerate() {
        let pick = |y: i32| match given {
            Some(body) => json!({"body": body, "face": [x, y, 5]}),
            None => json!({"face": [x, y, 5]}),
        };
        run(&mut s, "construct.plane.midplane", json!({"a": pick(0), "b": pick(40), "name": format!("M{i}")}));
    }
    // Each pick is saved with the half it lies on.
    for (i, (_, _, held)) in picks.iter().enumerate() {
        let name = format!("M{i}");
        let feature = s.doc.features.iter().find(|f| f.name == name).unwrap();
        let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Midplane { a, b, .. } } = &feature.kind else {
            panic!("{name}: a midplane")
        };
        for side in [a, b] {
            assert!(
                matches!(&**side, solidcraft_doc::construct::GeoRef::Face { body: Some(on), name: Some(_), .. } if *on == **held),
                "{name}: {side:?}"
            );
        }
    }
    for width in [50.0, 30.0, 40.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": width.to_string()}));
        for i in 0..picks.len() {
            let m = plane(&s, &format!("M{i}"));
            assert!(parallel(m.normal(), Vec3::Y) && on_plane(&m, Vec3::new(3.0, width / 2.0, 7.0)), "width {width}, M{i}: {m:?}");
        }
    }
}

/// #33219: a design saved before the half was kept has only the face's name and the point. Both
/// halves' side faces lie on one plane and face the same way, so the plane read from them follows
/// the width. The cut faces face each other: a plane read from one is still refused, not guessed.
#[test]
fn a_plane_saved_without_its_half_follows_the_width() {
    let (mut s, [near_half, _]) = split_with_a_width();
    let side = |y: i32| json!({"body": near_half, "face": [5, y, 5]});
    run(&mut s, "construct.plane.midplane", json!({"a": side(0), "b": side(40), "name": "M"}));
    run(&mut s, "construct.plane.tangent", json!({"face": side(40), "name": "T"}));
    let cut = json!({"body": near_half, "face": [10, 20, 5]});
    run(&mut s, "construct.plane.midplane", json!({"a": cut, "b": {"body": near_half, "face": [0, 20, 5]}, "name": "Cut"}));
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    fn forget_bodies(v: &mut Value) -> usize {
        match v {
            Value::Object(o) => {
                let held = o.get("type") == Some(&json!("face")) && o.remove("body").is_some();
                usize::from(held) + o.values_mut().map(forget_bodies).sum::<usize>()
            }
            Value::Array(a) => a.iter_mut().map(forget_bodies).sum(),
            _ => 0,
        }
    }
    assert_eq!(forget_bodies(&mut doc), 4, "both sides of M, T and the cut face");
    let mut old = crate::session();
    old.doc = solidcraft_doc::Document::from_json(&doc.to_string()).unwrap().into();
    old.refresh();
    run(&mut old, "parameters.change", json!({"name": "W", "expression": "50"}));
    let m = plane(&old, "M");
    assert!(parallel(m.normal(), Vec3::Y) && on_plane(&m, Vec3::new(3.0, 25.0, 7.0)), "{m:?}");
    let t = plane(&old, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(3.0, 50.0, 7.0)), "{t:?}");
    assert!(construction_planes(&old).iter().all(|p| p.1 != "Cut"), "a cut face is not guessed");
}

/// #26900: an `at` the command cannot read is refused, not dropped. `at` takes a point in
/// space today, and reading it with `and_then(vec3)` made anything else — a `{"construct_point":
/// "P"}` reference, a name, two numbers — mean "no `at`", so the plane was built at the face's
/// own pick and nothing said why. The entry points disagreed about it: MCP's `call_command` and
/// `batch` check the contract whatever the level, so only `execute`, the CLI and a direct engine
/// call reached that fallback. Checking is off by default, so the handler refuses them itself.
/// Taking a reference there is this issue's next part.
#[test]
fn a_tangent_plane_refuses_an_at_it_cannot_read() {
    let mut s = part();
    // The handler's own refusal, not the contract's: nothing checks this session's parameters.
    assert_eq!(s.param_check, solidcraft_engine::schema::ParamCheck::Off);
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [65, 0, 10]}, "t": 0, "name": "P"}));
    let count = construction_planes(&s).len();
    for (p, why) in [
        (json!({"face": {"face": [65, 0, 5]}, "at": {"construct_point": "P"}}), "a construction point"),
        (json!({"face": {"face": [65, 0, 5]}, "at": "P"}), "a name"),
        (json!({"face": {"face": [65, 0, 5]}, "at": [65, 0]}), "two numbers"),
    ] {
        let e = s.execute("construct.plane.tangent", &p).err().map(|e| e.to_string());
        let e = e.unwrap_or_else(|| panic!("{why} should be refused"));
        assert!(e.contains("`at` must be a point"), "{why}: {e}");
    }
    assert_eq!(construction_planes(&s).len(), count, "a refused `at` adds no plane");
    // Left out or null still means "where the face was picked", so the plane touches there: on a
    // cylinder every `at` up one ruling gives the same plane, so pin the foot, not a point on it.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [65, 0, 5]}, "at": null, "name": "T"}));
    assert!(near(plane(&s, "T").origin, Vec3::new(65.0, 0.0, 5.0)), "a null `at` falls back to the pick: {:?}", plane(&s, "T"));
    // `{x, y, z}` is a point too, and touches the side at that height.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [65, 0, 5]}, "at": {"x": 65, "y": 0, "z": 9}, "name": "O"}));
    assert!(near(plane(&s, "O").origin, Vec3::new(65.0, 0.0, 9.0)), "an x/y/z `at`: {:?}", plane(&s, "O"));
}

/// #8822: with a reference plane or planar face, the plane touches where the face turns towards
/// the reference (parallel to it, on the side of the pick), turned by an angle about the axis,
/// and follows the reference when it moves.
#[test]
fn plane_tangent_lined_up_with_a_reference() {
    let mut s = part();
    // Picked 60° round the cylinder (axis Z through (60, 0)); the XZ plane faces ±Y.
    let pick = json!([62.5, 4.330127, 5]);
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"plane": "XZ"}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(60.0, 5.0, 9.0)), "{t:?}");
    // Turned 30° about the axis: still on the pick's side.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"plane": "XZ"}, "angle": "30 deg", "name": "A"}));
    let a = plane(&s, "A");
    let d = Vec3::new(-0.5, 3f64.sqrt() / 2.0, 0.0);
    assert!(parallel(a.normal(), d) && on_plane(&a, Vec3::new(60.0, 0.0, 2.0) + d * 5.0), "{a:?}");
    // A planar face of the box (x = 40, facing X) as the reference.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"face": [40, 15, 10]}, "name": "F"}));
    let f = plane(&s, "F");
    assert!(parallel(f.normal(), Vec3::X) && on_plane(&f, Vec3::new(65.0, 1.0, 1.0)), "{f:?}");
    // The torus (axis Z through (0, 60)): on its outer equator.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 72, 0]}, "reference": {"plane": "XZ"}, "name": "R"}));
    let r = plane(&s, "R");
    assert!(parallel(r.normal(), Vec3::Y) && on_plane(&r, Vec3::new(3.0, 72.0, 1.0)), "{r:?}");
    // The sphere (centre (0, 0, 60)), picked below its middle: under it, parallel to XY.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [3, 0, 56]}, "reference": {"plane": "XY"}, "name": "U"}));
    let u = plane(&s, "U");
    assert!(parallel(u.normal(), Vec3::Z) && on_plane(&u, Vec3::new(1.0, 1.0, 55.0)), "{u:?}");

    // A reference built on a parameter: the tangent plane follows it.
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "turn", "name": "Ref"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"plane": "Ref"}, "name": "M"}));
    assert!(on_plane(&plane(&s, "M"), Vec3::new(60.0, 5.0, 1.0)));
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "-90 deg"}));
    let m = plane(&s, "M");
    assert!(parallel(m.normal(), Vec3::X) && on_plane(&m, Vec3::new(65.0, 2.0, 1.0)), "{m:?}");

    // What has no answer is refused and adds nothing.
    let count = construction_planes(&s).len();
    for (p, why) in [
        (json!({"face": {"face": pick}, "reference": {"plane": "XY"}}), "a reference square to the axis"),
        (json!({"face": {"face": [3, 0, 56]}, "reference": {"plane": "XY"}, "angle": "10 deg"}), "an angle on a sphere"),
        (json!({"face": {"face": pick}, "angle": "10 deg"}), "an angle without a reference"),
        (json!({"face": {"face": pick}, "reference": {"plane": "XZ"}, "angle": "2 mm"}), "a length for the angle"),
    ] {
        assert!(s.execute("construct.plane.tangent", &p).is_err(), "{why}");
    }
    assert_eq!(construction_planes(&s).len(), count);
}

/// #26900: a point places a tangent plane: it touches the picked face, or a face joined smoothly
/// to it, where the point is, and follows the point. On a 40 × 30 × 20 box whose upright edges
/// are rounded (radius 5), a point along the top rim's whole chain takes the plane round every
/// side, flat and round, touching the wall where the point is and facing out of it.
#[test]
fn plane_tangent_at_a_point_follows_it_round_a_smooth_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    run(&mut s, "parameters.add", json!({"name": "pos", "expression": "0.05", "unit": ""}));
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": "pos", "chain": true, "name": "P"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [20, 0, 10]}, "point": {"construct_point": "P"}, "name": "T"}));
    // The wall's outward normal at a point of the rim: square to a flat side, else away from the
    // round's axis.
    let wall = |p: Vec3| (p - Vec3::new(p.x.clamp(5.0, 35.0), p.y.clamp(5.0, 25.0), p.z)).normalized();
    for i in 1..20 {
        let t = f64::from(i) / 20.0;
        run(&mut s, "parameters.change", json!({"name": "pos", "expression": format!("{t}")}));
        let (p, pl) = (point(&s, "P"), plane(&s, "T"));
        let n = wall(p).unwrap_or_else(|| panic!("at {t}: {p:?} is not on the rim"));
        assert!(on_plane(&pl, p) && parallel(pl.normal(), n) && pl.normal().dot(n) > 0.0, "at {t}: {p:?} {pl:?}");
    }
}

/// #26900: the plane touches the face the point is on, not the picked one, however close to the
/// seam between them it lies: here a round of 5 mm beside a flat wall, from a tenth of a degree
/// round it. A wider search than the body's own fit would keep the wall there.
#[test]
fn a_tangent_plane_at_a_point_takes_the_face_the_point_is_on_not_the_picked_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    // The x = 40, y = 0 corner is a quarter round of radius 5 about (35, 5). At `deg` round it
    // from the front wall, the surface point and its outward normal are both exact, and the
    // distance back to the front wall as trimmed is 10 * sin(deg / 2).
    for deg in [0.1_f64, 0.3, 0.6, 1.5, 5.0] {
        let a = deg.to_radians();
        let p = Vec3::new(35.0 + 5.0 * a.det_sin(), 5.0 - 5.0 * a.det_cos(), 10.0);
        let n = Vec3::new(a.det_sin(), -a.det_cos(), 0.0);
        let name = format!("T{deg}");
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": [20, 0, 10]}, "point": {"point": [p.x, p.y, p.z]}, "name": name}));
        let pl = plane(&s, &name);
        assert!(near(pl.origin, p), "at {deg} deg: touches {:?}, not the point {p:?}", pl.origin);
        assert!(parallel(pl.normal(), n) && pl.normal().dot(n) > 0.0, "at {deg} deg: {:?} is not the round's normal {n:?}", pl.normal());
    }
}

/// #26900: a point on no face is refused, not moved to the nearest one: on a thin rib that could be
/// the opposite wall, 180° off the picked one. The rib is long, so a search as wide as the chord it
/// is drawn with (1.2 mm) would reach across it.
#[test]
fn a_tangent_plane_at_a_point_refuses_a_point_that_is_off_every_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1200, "width": 2, "height": 100, "body_name": "Rib"}));
    // Both top edges rounded, so the two walls are one tangent chain: wall, round, top, round, wall.
    run(&mut s, "solid.fillet", json!({"edges": [[600, 0, 100], [600, 2, 100]], "radius": 0.9}));
    for (p, why) in [
        ([600.0, 1.0, 101.0], "a point 1 mm above the rib, nearest the rib's own top face"),
        ([600.0, 1.6, 50.0], "a point inside the rib, nearest the opposite wall"),
    ] {
        let params = json!({"face": {"face": [600, 0, 50]}, "point": {"point": p}, "name": "T"});
        let e = s.execute("construct.plane.tangent", &params).err().map(|e| e.to_string());
        let e = e.unwrap_or_else(|| panic!("{why} should be refused"));
        assert!(e.contains("not on the picked face"), "{why}: {e}");
    }
    // A point that really is on the picked wall still works, and takes that wall.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [600, 0, 50]}, "point": {"point": [600, 0, 50]}, "name": "W"}));
    let w = plane(&s, "W");
    assert!(near(w.origin, Vec3::new(600.0, 0.0, 50.0)), "on the wall: {:?}", w.origin);
    assert!(parallel(w.normal(), Vec3::new(0.0, -1.0, 0.0)), "on the wall: {:?}", w.normal());
}

/// #26900: an edge where two curved surfaces cross is a fitted curve, so a point along it lies a
/// hair off both faces. That is within the body's own fit, so the plane touches the picked face at
/// the point, here all round a hole through the side of a post.
#[test]
fn a_tangent_plane_at_a_point_along_a_crossing_edge_touches_the_picked_face() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "body_name": "Post"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 20], "radius": 9}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [0], "distance": 15, "operation": "cut", "targets": ["Post"]}));
    for t in [0.0, 0.1, 0.31, 0.5, 0.75] {
        let (at, name) = (format!("P{t}"), format!("T{t}"));
        run(&mut s, "construct.point.along_path", json!({"path": {"edge": [10, 0, 29]}, "t": t, "name": at}));
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": [-10, 0, 20]}, "point": {"construct_point": at}, "name": name}));
        let (p, pl) = (point(&s, &at), plane(&s, &name));
        let out = Vec3::new(p.x, p.y, 0.0);
        assert!(pl.origin.dist(p) < 1e-4 && pl.normal().cross(out).len() < 1e-4 && pl.normal().dot(out) > 0.0, "at {t}: {pl:?} for {p:?}");
    }
}

/// #26900: a tangent plane placed by a point is refused, adding nothing, where the point has no
/// face to touch (past a sharp edge of the picked face, off it, or gone), and with a reference.
#[test]
fn plane_tangent_at_a_point_off_its_faces_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    // The front face (y = 0) meets the top and the sides at sharp edges.
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": 0.5, "name": "Front"}));
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [40, 15, 20]}, "t": 0.5, "name": "Right"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [20, 0, 10]}, "point": {"construct_point": "Front"}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(20.0, 0.0, 20.0)) && on_plane(&t, Vec3::new(0.0, 0.0, 0.0)), "{t:?}");
    let count = construction_planes(&s).len();
    let front = json!({"face": [20, 0, 10]});
    for (p, why) in [
        (json!({"face": front, "point": {"construct_point": "Right"}}), "a point past the front face's sharp edge"),
        (json!({"face": front, "point": {"point": [20, -5, 10]}}), "a point off the face"),
        (json!({"face": front, "point": {"construct_point": "Nowhere"}}), "a point that is not there"),
        (json!({"face": front, "point": {"construct_point": "Front"}, "reference": {"plane": "XY"}}), "a point and a reference"),
    ] {
        assert!(s.execute("construct.plane.tangent", &p).is_err(), "{why}");
    }
    assert_eq!(construction_planes(&s).len(), count);
}

/// A tangent plane on a cylinder side saved as a piece of it still touches the side once an
/// edit makes the side whole again and also moves it off the saved point. A post of diameter
/// `d` (10 mm) has a round cut across its side: the cut and the cylinder's seam leave two pieces
/// that the same faces bound, so only a number tells them apart (`side:c1#1`). Another post has
/// two notches that split its side into pieces the notches' faces tell apart (`side:c1#[…]`).
/// At 7 mm neither cut reaches the side, which is one face again, and the saved point lies
/// 1.5 mm off it. Each plane touches the whole side where the saved point is nearest, at the
/// same angle round the post: (0, 3.5) and (3.5, 0) for picks at (0, 5) and (5, 0).
#[test]
fn plane_tangent_to_a_side_piece_made_whole_again_follows_the_new_radius() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "10 mm"}));
    let post = |s: &mut Session, sketch: &str, x: f64| {
        run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        let c = run(s, "sketch.circle.center", json!({"center": [x, 0], "radius": 5}))["curves"][0].as_str().unwrap_or_default().to_string();
        run(s, "sketch.dimension", json!({"entities": [c.clone()], "type": "diameter", "value": "d"}));
        if x == 0.0 {
            run(s, "sketch.constraint.coincident", json!({"a": format!("{c}.center"), "b": "origin"}));
        } else {
            run(s, "sketch.constraint.horizontal_vertical", json!({"points": ["origin", format!("{c}.center")], "mode": "horizontal"}));
            run(s, "sketch.dimension", json!({"entities": ["origin", format!("{c}.center")], "type": "horizontal", "value": x}));
        }
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": sketch, "profiles": [0], "distance": 10, "body_name": sketch, "name": sketch}));
    };
    // Round cut: centre (0, -3.08), radius 5.4, meets the 5 mm circle 10° below the seam at +x
    // and the 3.5 mm circle 20° above it (y = (5.4² - r² - 3.08²) / (2 · 3.08)).
    post(&mut s, "Round", 0.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cutter"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, -3.08], "radius": 5.4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cutter", "profiles": [0], "distance": 10, "operation": "cut", "targets": ["Round"]}));
    // Notches 1 mm wide from y = ±4 outwards: they reach the 5 mm circle, not the 3.5 mm one.
    post(&mut s, "Notched", 30.0);
    for y in [4.0, -14.0] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 1, "width": 10, "height": 12, "corner": [29.5, y, -1], "operation": "cut", "targets": ["Notched"]}),
        );
    }
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 5, 5]}, "name": "T"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [35, 0, 5]}, "name": "N"}));
    let saved = s.doc.to_json();
    assert!(saved.contains(":side:c1#1\""), "the round post's side is a numbered piece: {saved}");
    assert!(saved.contains(":side:c1#[F"), "the notched post's side is a piece told apart by the notches: {saved}");
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(2.0, 5.0, 9.0)), "{t:?}");
    let n = plane(&s, "N");
    assert!(parallel(n.normal(), Vec3::X) && on_plane(&n, Vec3::new(35.0, 2.0, 9.0)), "{n:?}");

    run(&mut s, "parameters.change", json!({"name": "d", "expression": "7 mm"}));
    // Each plane by the point the saved pick moves to along its radius, a second point on the
    // new plane and the plane's normal.
    for (name, at, other, out) in
        [("T", Vec3::new(0.0, 3.5, 5.0), Vec3::new(2.0, 3.5, 9.0), Vec3::Y), ("N", Vec3::new(33.5, 0.0, 5.0), Vec3::new(33.5, -2.0, 9.0), Vec3::X)]
    {
        let id = s.doc.find_feature(name).map(|f| f.id).unwrap_or_else(|| panic!("no feature {name}"));
        let (warning, error) = feature_notes(&s, id);
        assert_eq!(error, None, "{name}");
        let warning = warning.unwrap_or_else(|| panic!("{name}: no warning"));
        assert!(warning.contains("found by geometry"), "{name}: {warning}");
        let pl = plane(&s, name);
        assert!(parallel(pl.normal(), out) && on_plane(&pl, at) && on_plane(&pl, other), "{name}: {pl:?}");
    }
}

#[test]
fn plane_along_a_path() {
    let mut s = part();
    run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [20, 0, 0]}, "t": 0.5, "name": "P"}));
    let p = plane(&s, "P");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, Vec3::new(20.0, 7.0, 3.0)), "{p:?}");
    // A sketch can be placed on it.
    run(&mut s, "sketch.create", json!({"plane": "P", "name": "OnPath"}));
}

#[test]
fn along_path_with_chain_runs_around_a_rounded_rim() {
    // A 40 × 30 × 20 box with its upright edges rounded (radius 5): its top rim is eight edges,
    // four lines and four quarter circles, each continuing the next tangentially (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    let rim = json!({"edge": [20, 0, 20]});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Half", 0.5)] {
        run(&mut s, "construct.point.along_path", json!({"path": rim, "t": t, "chain": true, "name": name}));
    }
    run(&mut s, "construct.point.along_path", json!({"path": rim, "t": 0.5, "name": "Alone"}));
    let (start, end, half) = (point(&s, "Start"), point(&s, "End"), point(&s, "Half"));
    // The closed chain starts at an end of the picked edge and comes back to it.
    assert!(near(start, end), "{start:?} {end:?}");
    assert!(near(start, Vec3::new(5.0, 0.0, 20.0)) || near(start, Vec3::new(35.0, 0.0, 20.0)), "{start:?}");
    // Halfway round (by length), the rim is at the point opposite through the box's middle.
    assert!(near(half, Vec3::new(40.0 - start.x, 30.0, 20.0)), "{start:?} {half:?}");
    // Without the chain, the picked edge alone is the path.
    assert!(near(point(&s, "Alone"), Vec3::new(20.0, 0.0, 20.0)), "{:?}", point(&s, "Alone"));
    // A plane along the chain there is square to the back edge.
    run(&mut s, "construct.plane.along_path", json!({"path": rim, "t": 0.5, "chain": true, "name": "Across"}));
    let p = plane(&s, "Across");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, half), "{p:?}");
    // `chain` takes only true or false.
    assert!(s.execute("construct.plane.along_path", &json!({"path": rim, "chain": "yes"})).is_err());
}

#[test]
fn along_path_with_chain_runs_from_end_to_end_of_an_open_chain() {
    // One upright edge of a 40 × 30 × 20 box rounded (radius 5): the rim's quarter circle runs on
    // smoothly into the front edge (35 long) and the left edge (25 long), and both of those meet
    // the next edges at a corner, so the chain is open (#26900). Picked on the quarter circle.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 5}));
    let h = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let arc = json!({"edge": [h, h, 20]});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Half", 0.5)] {
        run(&mut s, "construct.point.along_path", json!({"path": arc, "t": t, "chain": true, "name": name}));
    }
    let (start, end, half) = (point(&s, "Start"), point(&s, "End"), point(&s, "Half"));
    // The ends are the chain's far ends, one each.
    let (left, front) = (Vec3::new(0.0, 30.0, 20.0), Vec3::new(40.0, 0.0, 20.0));
    assert!(near(start, left) && near(end, front) || near(start, front) && near(end, left), "{start:?} {end:?}");
    // Halfway by length (60 + 2.5π long in all) is on the front edge, the same either way round.
    let total = 60.0 + 2.5 * std::f64::consts::PI;
    assert!(near(half, Vec3::new(40.0 - total / 2.0, 0.0, 20.0)), "{half:?}");
}

#[test]
fn along_path_with_chain_runs_around_a_projected_rim() {
    // The rounded box's top rim (as in the rim test above) projected into a sketch at its height:
    // eight sketch curves, each its own path, that Tangent chain walks as one loop (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Rim"}))["sketch"].as_u64().unwrap_or_default();
    let h = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let picks = [[20.0, 0.0], [40.0 - h, h], [40.0, 15.0], [40.0 - h, 30.0 - h], [20.0, 30.0], [h, 30.0 - h], [0.0, 15.0], [h, h]];
    let refs: Vec<Value> = picks.iter().map(|[x, y]| json!({"body": "Box", "edge": [x, y, 20]})).collect();
    let projected = run(&mut s, "sketch.project", json!({ "refs": refs }));
    let front = projected["links"][0]["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch": sketch, "curve": front});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Half", 0.5)] {
        run(&mut s, "construct.point.along_path", json!({"path": path, "t": t, "chain": true, "name": name}));
    }
    run(&mut s, "construct.point.along_path", json!({"path": path, "t": 0.5, "name": "Alone"}));
    let (start, end, half) = (point(&s, "Start"), point(&s, "End"), point(&s, "Half"));
    // The closed chain starts at an end of the picked curve and comes back to it.
    assert!(near(start, end), "{start:?} {end:?}");
    assert!(near(start, Vec3::new(5.0, 0.0, 20.0)) || near(start, Vec3::new(35.0, 0.0, 20.0)), "{start:?}");
    // Halfway round (by length), the rim is at the point opposite through the box's middle.
    assert!(near(half, Vec3::new(40.0 - start.x, 30.0, 20.0)), "{start:?} {half:?}");
    // Without the chain, the picked curve alone is the path.
    assert!(near(point(&s, "Alone"), Vec3::new(20.0, 0.0, 20.0)), "{:?}", point(&s, "Alone"));
    // A plane along the chain there is square to the back edge.
    run(&mut s, "construct.plane.along_path", json!({"path": path, "t": 0.5, "chain": true, "name": "Across"}));
    let p = plane(&s, "Across");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, half), "{p:?}");
    // The dialog lights up the whole loop.
    let state = s.model.state();
    assert_eq!(solidcraft_doc::construct::along_path_sketch_chain(&state, sketch, &front).len(), 8);
}

#[test]
fn along_path_with_chain_runs_along_drawn_sketch_curves_either_way_round() {
    // Two lines in a row, the second drawn back towards the first, then a corner: the chain is
    // the two lines, 30 long, and stops at the corner.
    let mut s = crate::session();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}))["sketch"].as_u64().unwrap_or_default();
    let first = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [10, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch": sketch, "curve": first});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Late", 0.75)] {
        run(&mut s, "construct.point.along_path", json!({"path": path, "t": t, "chain": true, "name": name}));
    }
    assert!(near(point(&s, "Start"), Vec3::new(0.0, 0.0, 0.0)), "{:?}", point(&s, "Start"));
    assert!(near(point(&s, "End"), Vec3::new(30.0, 0.0, 0.0)), "{:?}", point(&s, "End"));
    assert!(near(point(&s, "Late"), Vec3::new(22.5, 0.0, 0.0)), "{:?}", point(&s, "Late"));
    // On the line drawn back, a plane there is still square to the way the chain runs.
    run(&mut s, "construct.plane.along_path", json!({"path": path, "t": 0.75, "chain": true, "name": "Square"}));
    let p = plane(&s, "Square");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, Vec3::new(22.5, 5.0, 0.0)), "{p:?}");
    // The dialog lights up both lines, not the one round the corner.
    let state = s.model.state();
    assert_eq!(solidcraft_doc::construct::along_path_sketch_chain(&state, sketch, &first).len(), 2);
}

#[test]
fn along_path_with_chain_refuses_sketch_curves_that_branch() {
    // A third line leaves where the two meet, half a degree off straight on: the chain has two
    // ways on there.
    let mut s = crate::session();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Fork"}))["sketch"].as_u64().unwrap_or_default();
    let first = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0.09]]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute("construct.point.along_path", &json!({"path": {"sketch": sketch, "curve": first}, "t": 0.5, "chain": true}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(err.contains("branches"), "{err}");
}

#[test]
fn plane_along_a_path_can_lie_along_it_and_touch_the_wall() {
    // The cylinder's top rim (radius 5 about (60, 0), at z = 10): a plane along it at any
    // position touches the cylinder, its normal pointing out from the axis (#26900).
    let mut s = part();
    let rim = json!({"edge": [65, 0, 10]});
    for (name, t) in [("Quarter", 0.25), ("Half", 0.5)] {
        run(&mut s, "construct.plane.along_path", json!({"path": rim, "t": t, "orientation": "along", "name": name}));
        let p = plane(&s, name);
        let axis = Vec3::new(60.0, 0.0, 10.0);
        let n = p.normal();
        assert!(n.z.abs() < 1e-6, "{name}: {p:?}");
        assert!(((p.origin - axis).dot(n) - 5.0).abs() < 1e-3, "{name}: {p:?}");
    }
    // Across (the default) still stands square to the rim there.
    run(&mut s, "construct.plane.along_path", json!({"path": rim, "t": 0.25, "orientation": "across", "name": "Across"}));
    let across = plane(&s, "Across");
    assert!(((across.origin - Vec3::new(60.0, 0.0, 10.0)).dot(across.normal())).abs() < 1e-3, "{across:?}");
    // A straight edge spans no plane to lie in, and only the two words are taken.
    assert!(s.execute("construct.plane.along_path", &json!({"path": {"edge": [20, 0, 0]}, "orientation": "along"})).is_err());
    assert!(s.execute("construct.plane.along_path", &json!({"path": rim, "orientation": "sideways"})).is_err());
}

#[test]
fn plane_along_a_chain_lies_against_the_back_wall_at_the_back_edges_middle() {
    // The rounded box's rim as a chain, from an end of the front edge: the front edge (30), a
    // quarter circle (2.5π), a side (20), another quarter circle and half the back edge (15) on,
    // (65 + 5π) of its 100 + 10π, is the back edge's middle. A plane lying along the rim there
    // is the back wall's plane, facing +Y, out of the part, with its x axis along the edge
    // (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    let pi = std::f64::consts::PI;
    let t = (65.0 + 5.0 * pi) / (100.0 + 10.0 * pi);
    run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": t, "chain": true, "orientation": "along", "name": "Back"}));
    let p = plane(&s, "Back");
    assert!(near(p.origin, Vec3::new(20.0, 30.0, 20.0)) && parallel(p.normal(), Vec3::Y) && p.normal().y > 0.0, "{p:?}");
    assert!(parallel(p.x, Vec3::X), "{p:?}");
}

#[test]
fn plane_along_a_holes_rim_faces_out_of_the_material() {
    // A hole of radius 5 through the box at (20, 15): its top rim is a loop like a post's, but
    // the part is outside it, so a plane lying along the rim touches the hole's wall facing in,
    // towards the axis (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "profiles": [0], "distance": 20, "operation": "cut", "targets": ["Box"]}));
    for (name, t) in [("Quarter", 0.25), ("Half", 0.5)] {
        run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [25, 15, 20]}, "t": t, "orientation": "along", "name": name}));
        let p = plane(&s, name);
        let axis = Vec3::new(20.0, 15.0, 20.0);
        let n = p.normal();
        assert!(n.z.abs() < 1e-6 && ((axis - p.origin).dot(n) - 5.0).abs() < 1e-3, "{name}: {p:?}");
    }
}

#[test]
fn plane_along_a_hollow_round_faces_out_of_the_material_alone_or_in_its_chain() {
    // The U's notch corner at (40, 15), rounded (radius 4) about (36, 19) in the notch: picked
    // alone, the round turns towards the notch, but the plane along it still lies against the
    // round and faces out of the part, into the notch, as it does in the whole rim's chain.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40], [40, 40], [40, 15], [20, 15], [20, 40], [0, 40], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "U", "profiles": [0], "distance": 20, "body_name": "U"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 4}));
    let h = 4.0 * std::f64::consts::FRAC_1_SQRT_2;
    let middle = Vec3::new(36.0 + h, 19.0 - h, 20.0);
    run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [middle.x, middle.y, 20]}, "t": 0.5, "orientation": "along", "name": "Round"}));
    let p = plane(&s, "Round");
    let into_notch = Vec3::new(-1.0, 1.0, 0.0);
    assert!(near(p.origin, middle) && parallel(p.normal(), into_notch) && p.normal().dot(into_notch) > 0.0, "{p:?}");
    // In its chain, the notch's floor (16 long), the round (2π) and the notch's right wall (21),
    // halfway (18.5 + π) is on the round from either end: the plane there faces its centre.
    run(
        &mut s,
        "construct.plane.along_path",
        json!({"path": {"edge": [middle.x, middle.y, 20]}, "t": 0.5, "chain": true, "orientation": "along", "name": "Chained"}),
    );
    let p = plane(&s, "Chained");
    let centre = Vec3::new(36.0, 19.0, 20.0);
    assert!(p.normal().z.abs() < 1e-6 && ((centre - p.origin).dot(p.normal()) - 4.0).abs() < 1e-3, "{p:?}");
}

#[test]
fn plane_along_an_s_curve_lies_in_its_plane() {
    // An S (a cubic Bézier, point-symmetric about (15, 0)) bends one way and then the other as
    // much, but it still lies in one plane: a plane along it there stands square to that plane.
    // At its middle it runs along (2, -1, 0), so the plane faces along ±(1, 2, 0) (#26900).
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let curve = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "S", "curve": curve}, "t": 0.5, "orientation": "along", "name": "Mid"}));
    let p = plane(&s, "Mid");
    assert!(near(p.origin, Vec3::new(15.0, 0.0, 0.0)) && parallel(p.normal(), Vec3::new(1.0, 2.0, 0.0)), "{p:?}");
}

#[test]
fn plane_along_a_loop_faces_out_on_a_hollow_stretch_too() {
    // A U, 60 × 40 with a notch 20 wide and 25 deep, all its upright edges rounded (radius 4), so
    // its top rim is one closed chain. The notch's floor is a hollow stretch of the rim, closer
    // to the U's middle than its ends, and the plane along it there faces out of the U, into the
    // notch (+Y), not into the part (#26900). The chain starts on the picked edge (the floor, 20 - 2 × 4
    // long), so the floor's middle is at 6 of the rim's 186 + 16π.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40], [40, 40], [40, 15], [20, 15], [20, 40], [0, 40], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "U", "profiles": [0], "distance": 20, "body_name": "U"}));
    let upright = [[0, 0, 10], [60, 0, 10], [60, 40, 10], [40, 40, 10], [40, 15, 10], [20, 15, 10], [20, 40, 10], [0, 40, 10]];
    run(&mut s, "solid.fillet", json!({"edges": upright, "radius": 4}));
    let t = 6.0 / (186.0 + 16.0 * std::f64::consts::PI);
    run(
        &mut s,
        "construct.plane.along_path",
        json!({"path": {"edge": [30, 15, 20]}, "t": t, "chain": true, "orientation": "along", "name": "Floor"}),
    );
    let p = plane(&s, "Floor");
    assert!(near(p.origin, Vec3::new(30.0, 15.0, 20.0)), "{p:?}");
    assert!(parallel(p.normal(), Vec3::Y) && p.normal().y > 0.0, "{p:?}");
}

#[test]
fn construction_on_a_3d_wire_ignores_its_sketch_plane_and_follows_edits() {
    let mut s = crate::session();
    let sketch = run(&mut s, "sketch.create", json!({"plane":{"origin":[100,200,300],"x_dir":[0,1,0],"y_dir":[0,0,1]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points":[[10,20,10],[30,35,40]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch":sketch,"curve":wire});
    run(&mut s, "construct.plane.along_path", json!({"path":path,"t":0.5,"name":"BridgePlane"}));
    run(&mut s, "construct.point.along_path", json!({"path":path,"t":0.25,"name":"Quarter"}));
    let p = plane(&s, "BridgePlane");
    assert!(near(p.origin, Vec3::new(20.0, 27.5, 25.0)), "{p:?}");
    assert!(parallel(p.normal(), Vec3::new(20.0, 15.0, 30.0)));
    assert!(near(point(&s, "Quarter"), Vec3::new(15.0, 23.75, 17.5)));
    run(&mut s, "sketch.edit", json!({"sketch":sketch}));
    run(&mut s, "sketch.move3d", json!({"wire":wire,"index":1,"to":[50,35,40]}));
    run(&mut s, "sketch.finish", json!({}));
    let updated = plane(&s, "BridgePlane");
    assert!(near(updated.origin, Vec3::new(30.0, 27.5, 25.0)), "{updated:?}");
    assert!(parallel(updated.normal(), Vec3::new(40.0, 15.0, 30.0)));
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::unit::session_with_doc(restored.into());
    cold.refresh();
    assert!(near(plane(&cold, "BridgePlane").origin, updated.origin));
}

#[test]
fn plane_on_a_3d_wire_moves_with_its_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points":[[0,0,10],[0,0,40]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.along_path", json!({"path":{"sketch":sketch,"curve":wire},"t":0.5,"name":"Section"}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,20,0],"capture":true}));
    let p = plane(&s, "Section");
    assert!(near(p.origin, Vec3::new(50.0, 20.0, 25.0)), "{p:?}");
    assert!(parallel(p.normal(), Vec3::Z));
}

/// Once a design has a component, the root's constructions are built in the model placed in the
/// world. A plane through a construction axis of the root finds the axis there and follows it
/// (it failed with "unknown construction `Ax`" on every evaluation after the component came).
#[test]
fn a_plane_through_a_construction_axis_follows_it_in_a_design_with_a_component() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "10 mm"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": "d", "name": "P1"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "P2"}));
    run(&mut s, "construct.axis.two_planes", json!({"a": {"plane": "P1"}, "b": {"plane": "P2"}, "name": "Ax"}));
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XY", "line": {"axis": "Ax"}, "name": "Q"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "30 mm"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let q = plane(&s, "Q");
    assert!(on_plane(&q, Vec3::new(0.0, 30.0, 5.0)) && parallel(q.normal(), Vec3::Y), "{q:?}");
}

/// Built from model geometry, they follow when the model changes: the box gets taller.
#[test]
fn construction_follows_the_model() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    run(
        &mut s,
        "construct.point.three_planes",
        json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "c": {"face": [20, 15, 20]}, "name": "Corner"}),
    );
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [20, 30, 20]}, "name": "TopBack"}));
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": {"face": [20, 15, 20]}, "name": "Mid"}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    assert!(near(point(&s, "Corner"), Vec3::new(40.0, 30.0, 50.0)), "{:?}", point(&s, "Corner"));
    let (o, d) = axis(&s, "TopBack");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::new(0.0, 30.0, 50.0)), "{o:?} {d:?}");
    assert!(on_plane(&plane(&s, "Mid"), Vec3::new(1.0, 1.0, 25.0)));
    // Construction from construction: an axis through two construction points.
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [0, 0, 0]}, "name": "Origin"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "Origin"}, "b": {"construct_point": "Corner"}, "name": "Diag"}));
    let (o, d) = axis(&s, "Diag");
    assert!(on_line(o, d, Vec3::new(40.0, 30.0, 50.0)) && on_line(o, d, Vec3::ZERO));
}

/// #568: a plane through three vertices follows them when a parameter moves them. Two of them
/// sit on the box's end at x = 40; the box grows to 100 mm, so the vertices nearest the old
/// picks are the ones at x = 0, on a line with the first: found by the names of the edges that
/// meet there, they are the moved ones.
#[test]
fn a_plane_through_three_vertices_follows_them() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": 30, "height": 20, "body_name": "Box"}));
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 0]}, "name": "T"}),
    );
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "100 mm"}));
    let id = s.doc.features.iter().find(|f| f.name == "T").map(|f| f.id).unwrap_or_else(|| panic!("feature T"));
    let error = s.model.result(id).and_then(|r| r.error.clone());
    assert_eq!(error, None);
    let t = plane(&s, "T");
    for p in [Vec3::new(0.0, 0.0, 20.0), Vec3::new(100.0, 0.0, 20.0), Vec3::new(100.0, 30.0, 0.0)] {
        assert!(on_plane(&t, p), "{p:?} is off {t:?}");
    }
}

/// A corner of one box where another box's edge runs past it, as where a wall meets the side
/// wall it stands against (the render-studio example, #8650): the vertex stays that corner. Its
/// edges were found by name and then picked again by a point, which took the first edge through
/// the corner of any body, the side wall's, and so its end 3 mm away. Three such corners were
/// "on one line".
#[test]
fn a_vertex_where_another_bodys_edge_runs_past_stays_its_corner() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [29, -22, 4], "length": 3, "width": 44, "height": 19, "body_name": "Side"}));
    run(&mut s, "solid.box", json!({"corner": [-29, 19, 4], "length": 58, "width": 3, "height": 19, "body_name": "Back"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [29, 19, 23]}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(29.0, 19.0, 23.0)), "{:?}", point(&s, "P"));
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"vertex": [29, 22, 23]}, "b": {"vertex": [29, 22, 4]}, "c": {"vertex": [29, 19, 23]}, "name": "T"}),
    );
    let t = plane(&s, "T");
    for p in [Vec3::new(29.0, 22.0, 23.0), Vec3::new(29.0, 22.0, 4.0), Vec3::new(29.0, 19.0, 23.0)] {
        assert!(on_plane(&t, p), "{p:?} is off {t:?}");
    }
}

/// In a component moved 50 mm along X, picks given in the world land on its geometry, and the
/// axis and point move with the occurrence.
#[test]
fn construction_lives_in_the_component_frame() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Pin"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [55, 0, 5]}, "name": "PinAxis"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [55, 0, 10]}, "name": "PinTop"}));
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(50.0, 0.0, 0.0)), "{o:?} {d:?}");
    assert!(near(point(&s, "PinTop"), Vec3::new(50.0, 0.0, 10.0)), "{:?}", point(&s, "PinTop"));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 20, 0]}));
    assert!(near(point(&s, "PinTop"), Vec3::new(50.0, 20.0, 10.0)), "{:?}", point(&s, "PinTop"));
}

/// A construction plane in a moved (and turned) component sections where the viewport draws it,
/// not where the component was modelled: the plane halves the box's height, which the turn
/// about X laid along Y.
#[test]
fn a_section_on_a_construction_plane_cuts_where_the_component_stands() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 30], "axis": [1, 0, 0], "angle": "90 deg"}));
    // The box as `inspect.measure` answers it, placed in the world.
    let bbox = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    let mid_y = (bbox["min"][1].as_f64().unwrap() + bbox["max"][1].as_f64().unwrap()) / 2.0;
    assert!(mid_y.abs() > 1.0, "the turn moved the box's middle off y = 0: {bbox}");
    let r = run(&mut s, "inspect.section", json!({"plane": "Mid"}));
    let y = r["section"]["origin"][1].as_f64().unwrap();
    assert!((y - mid_y).abs() < 1e-9, "the cut halves the placed box: {r}");
    let n = &r["section"]["normal"];
    assert!((n[1].as_f64().unwrap().abs() - 1.0).abs() < 1e-9 && n[2].as_f64().unwrap().abs() < 1e-9, "the normal turned with the box: {r}");
}

#[test]
fn plane_perpendicular_to_a_plane_through_a_line() {
    let mut s = part();
    // Through the box's front bottom edge (along X), square to the bottom: the front face's plane.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": {"face": [20, 15, 0]}, "line": {"edge": [20, 0, 0]}, "name": "F"}));
    let f = plane(&s, "F");
    assert!(parallel(f.normal(), Vec3::Y) && on_plane(&f, Vec3::new(7.0, 0.0, 13.0)), "{f:?}");
    // Through the world Z axis, square to XZ: the YZ plane.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": "Z"}, "name": "G"}));
    let g = plane(&s, "G");
    assert!(parallel(g.normal(), Vec3::X) && on_plane(&g, Vec3::new(0.0, 5.0, 9.0)), "{g:?}");
    // A line square to the plane has no single answer.
    assert!(s.execute("construct.plane.perpendicular", &json!({"plane": "XY", "line": {"axis": "Z"}})).is_err());
}

#[test]
fn ambiguous_plane_aliases_refuse_without_document_or_history_changes() {
    for alias in ["Top", "Front", "Right", "XY", "XZ", "YZ"] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name":"height","expression":"19.05 mm"}));
        run(&mut s, "sketch.create", json!({"plane":alias}));
        run(&mut s, "sketch.finish", json!({}));
        let made = run(&mut s, "construct.plane.offset", json!({"base":{"origin":[0,0,0],"normal":[0,0,1]},"offset":"height","name":"Lid"}));
        let id = made["feature"].as_u64().unwrap();
        legacy_plane_name(&mut s, id, alias);
        let before = s.doc.to_json();
        let history = s.undo.len();
        for command in ["sketch.create", "inspect.section"] {
            let error = s.execute(command, &json!({"plane":format!(" {} ",alias.to_lowercase())})).unwrap_err();
            assert!(error.to_string().contains("ambiguous"), "{error}");
            assert!(error.to_string().contains(&format!("feature id {id}")), "{error}");
            let other = match alias {
                "Top" => "XY",
                "XY" => "Top",
                "Front" => "XZ",
                "XZ" => "Front",
                "Right" => "YZ",
                _ => "Right",
            };
            assert!(error.to_string().contains(&format!("use `{other}` for the origin plane")), "{error}");
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), history);
            assert!(s.section.is_empty());
        }
        run(&mut s, "sketch.create", json!({"plane":id}));
        let inspected = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(inspected["plane"]["origin"], json!([0.0, 0.0, 19.05]));
        let cut = run(&mut s, "inspect.section", json!({"plane":id}));
        assert_eq!(cut["section"]["origin"], json!([0.0, 0.0, 19.05]));
        run(&mut s, "parameters.change", json!({"name":"height","expression":"25.4 mm"}));
        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let old = run(&mut reopened, "sketch.inspect", json!({"sketch":"Sketch1"}));
        assert_eq!(old["plane"]["origin"], json!([0.0, 0.0, 0.0]), "saved origin reference is not reinterpreted");
        let linked = run(&mut reopened, "sketch.inspect", json!({"sketch":"Sketch2"}));
        assert_eq!(linked["plane"]["origin"], json!([0.0, 0.0, 25.4]), "disambiguated reference follows edits and reopen");
    }
}

#[test]
fn disambiguated_top_plane_pocket_survives_undo_and_cold_reopen() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,200]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":19.05,"name":"Plate"}));
    let top = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":19.05,"name":"Lid"}));
    legacy_plane_name(&mut s, top["feature"].as_u64().unwrap(), "Top");
    assert!(s.execute("sketch.create", &json!({"plane":"Top"})).unwrap_err().to_string().contains("ambiguous"));
    run(&mut s, "sketch.create", json!({"plane":top["feature"]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[3,3],"p1":[97,30]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    run(&mut s, "solid.extrude", json!({"distance":12.7,"direction":"negative","operation":"cut","name":"Pocket"}));
    let saved = s.doc.to_json();
    let expected = 100.0 * 200.0 * 19.05 - 94.0 * 27.0 * 12.7;
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-6, "{measured}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    let measured = run(&mut reopened, "inspect.measure", json!({}));
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-6, "{measured}");
}

/// #25221: a base plane given by its feature id, which stays when the plane is renamed.
#[test]
fn offset_plane_and_plane_at_angle_take_a_base_plane_by_feature_id_and_say_so() {
    let mut s = crate::session();
    let shelf = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Shelf"}))["feature"].as_u64().unwrap();
    // 5 above the plane at z = 10.
    run(&mut s, "construct.plane.offset", json!({"base": shelf, "offset": 5, "name": "Upper"}));
    let upper = plane(&s, "Upper");
    assert!(parallel(upper.normal(), Vec3::Z) && on_plane(&upper, Vec3::Z * 15.0), "{upper:?}");
    // The plane at z = 10 turned a quarter turn about X: its normal lies along Y.
    run(&mut s, "construct.plane.at_angle", json!({"base": shelf, "axis": "X", "angle": "90 deg", "name": "Turned"}));
    let turned = plane(&s, "Turned");
    assert!(parallel(turned.normal(), Vec3::Y), "{turned:?}");
    for id in ["construct.plane.offset", "construct.plane.at_angle"] {
        let spec = crate::cmd::find_command(id).unwrap();
        assert!(spec.params.contains("construction plane name or id"), "{id}: {}", spec.params);
    }
}

/// Plane at Angle with "use axis direction only": the axis direction is projected onto the base
/// and the plane turns about a pivot on that plane (#12041).
#[test]
fn plane_at_angle_direction_only_projects_the_axis_and_pivots() {
    let mut s = crate::session();
    // An axis that does not lie on XY: only its in-plane direction is used, about the origin.
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({
            "base": "XY",
            "axis": {"origin": [10, 0, 5], "dir": [0, 1, 1]},
            "angle": "90 deg",
            "direction_only": true,
            "name": "AboutY"
        }),
    );
    let about_y = plane(&s, "AboutY");
    assert!(near(about_y.origin, Vec3::ZERO), "{about_y:?}");
    assert!(parallel(about_y.normal(), Vec3::X), "{about_y:?}");
    assert!(on_plane(&about_y, Vec3::Y * 10.0), "{about_y:?}");

    // Same skewed axis without the option still turns about the full line (origin moves).
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({
            "base": "XY",
            "axis": {"origin": [10, 0, 5], "dir": [0, 1, 1]},
            "angle": "90 deg",
            "name": "AboutLine"
        }),
    );
    let about_line = plane(&s, "AboutLine");
    assert!(!near(about_line.origin, Vec3::ZERO), "{about_line:?}");

    // An explicit pivot: turn about Y through (5, 0, 0).
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({
            "base": "XY",
            "axis": {"origin": [10, 0, 5], "dir": [0, 1, 1]},
            "angle": "90 deg",
            "direction_only": true,
            "pivot": {"point": [5, 0, 0]},
            "name": "Pivoted"
        }),
    );
    let pivoted = plane(&s, "Pivoted");
    assert!(near(pivoted.origin, Vec3::new(5.0, 0.0, 5.0)), "{pivoted:?}");
    assert!(parallel(pivoted.normal(), Vec3::X), "{pivoted:?}");

    // A direction square to the base has no in-plane component.
    let before = s.doc.to_json();
    let error = s
        .execute("construct.plane.at_angle", &json!({"base": "XY", "axis": "Z", "angle": "30 deg", "direction_only": true}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("square to the plane") || error.contains("no direction"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // The origin is unused with the option, so a parameter in it is refused rather than kept as
    // a dependency the plane never reads.
    run(&mut s, "parameters.add", json!({"name": "unused_r", "expression": "12 mm"}));
    let before = s.doc.to_json();
    let error = s
        .execute(
            "construct.plane.at_angle",
            &json!({"base": "XY", "axis": {"origin": ["unused_r", 0, 0], "dir": [0, 1, 0]}, "angle": "10 deg", "direction_only": true}),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("direction_only") && error.contains("pivot"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // A pivot without the option is refused.
    let error = s
        .execute("construct.plane.at_angle", &json!({"base": "XY", "axis": "Y", "angle": "10 deg", "pivot": {"point": [1, 0, 0]}}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("direction_only"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // Saved fields reopen and keep the pivot.
    let saved = s.doc.to_json();
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(near(plane(&reopened, "Pivoted").origin, Vec3::new(5.0, 0.0, 5.0)));
}

/// Plane at Angle about `{origin, dir}` with length expressions in the origin: the plane is where
/// the same numbers put it, and it follows the parameters as they change, are renamed and reopen.
#[test]
fn plane_at_angle_axis_origin_expressions_follow_their_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "12 mm"}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
    let axis = |origin: Value| json!({"origin": origin, "dir": [0, 1, 0]});
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis(json!(["r", "0 mm", "h"])), "angle": "30 deg", "name": "Expr"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis(json!([12, 0, 5])), "angle": "30 deg", "name": "Numbers"}));
    let same = |a: Plane, b: Plane| near(a.origin, b.origin) && near(a.x, b.x) && near(a.y, b.y);
    assert!(same(plane(&s, "Expr"), plane(&s, "Numbers")), "{:?} {:?}", plane(&s, "Expr"), plane(&s, "Numbers"));
    // XY turned 30 deg about the line through (r, 0, h) along Y: its origin, which is (-r, 0, -h)
    // from that point, turns about the line. Worked out by hand for each (r, h) used below, with
    // cos 30 deg = 0.8660254 and sin 30 deg = 0.5: (r - r cos - h sin, 0, h + r sin - h cos).
    let at_r12_h5 = Vec3::new(-0.892_304_8, 0.0, 6.669_873_0);
    let at_r20_h5 = Vec3::new(0.179_491_9, 0.0, 10.669_873_0);
    let at_r20_h8 = Vec3::new(-1.320_508_1, 0.0, 11.071_796_8);
    assert!(near(plane(&s, "Expr").origin, at_r12_h5), "{:?}", plane(&s, "Expr"));
    // The saved origin keeps the expressions; plain numbers stay numbers.
    let saved = |s: &Session, name: &str| {
        let f = s.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
        serde_json::to_value(&f.kind).unwrap()["plane"]["axis_origin"].clone()
    };
    assert_eq!(saved(&s, "Expr"), json!(["r", "0 mm", "h"]));
    assert_eq!(saved(&s, "Numbers"), json!([12.0, 0.0, 5.0]));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "20 mm"}));
    assert!(near(plane(&s, "Expr").origin, at_r20_h5), "{:?}", plane(&s, "Expr"));
    assert!(near(plane(&s, "Numbers").origin, at_r12_h5), "{:?}", plane(&s, "Numbers"));
    run(&mut s, "parameters.rename", json!({"name": "h", "new_name": "height"}));
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "8 mm"}));
    assert!(near(plane(&s, "Expr").origin, at_r20_h8), "{:?}", plane(&s, "Expr"));
    assert_eq!(saved(&s, "Expr"), json!(["r", "0 mm", "height"]));
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(near(plane(&reopened, "Expr").origin, at_r20_h8), "{:?}", plane(&reopened, "Expr"));
}

/// A design saved before the axis origin took expressions can hold a coordinate of exactly 1e9 mm,
/// the largest number a design file allows. Such a plane rebuilds as it did then, with and
/// without `direction_only`; an origin past 1e9 mm is still refused.
#[test]
fn plane_at_angle_far_numeric_axis_origin_of_an_older_design_rebuilds() {
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let mut s = crate::session();
    let axis = |origin: Value| json!({"origin": origin, "dir": [1, 0, 0]});
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis(json!([5, 0, 0])), "angle": "90 deg", "name": "Far"}));
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({"base": "XY", "axis": axis(json!([5, 0, 0])), "angle": "90 deg", "direction_only": true, "name": "FarDirection"}),
    );
    // As the older design holds them: the origin exactly 1e9 mm along the axis.
    for name in ["Far", "FarDirection"] {
        let id = s.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}")).id;
        let FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { axis_origin, .. } } = &mut s.doc_mut().feature_mut(id).unwrap().kind else {
            panic!("{name} is not a Plane at Angle")
        };
        *axis_origin = solidcraft_doc::point_expr(Vec3::new(1e9, 0.0, 0.0));
    }
    let saved = s.doc.to_json();
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    for name in ["Far", "FarDirection"] {
        let f = reopened.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(serde_json::to_value(&f.kind).unwrap()["plane"]["axis_origin"], json!([1e9, 0.0, 0.0]), "{name}");
        // The axis is the X axis itself: XY turned a quarter turn about it stands on XZ.
        let turned = plane(&reopened, name);
        assert!(near(turned.origin, Vec3::ZERO) && parallel(turned.normal(), Vec3::Y), "{name}: {turned:?}");
    }
    // Past the largest number a design file holds, the origin is refused as before.
    let mut s = reopened;
    let before = s.doc.to_json();
    let error = s
        .execute("construct.plane.at_angle", &json!({"base": "XY", "axis": axis(json!(["1000000001 mm", 0, 0])), "angle": "90 deg"}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("out of range"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// A sketch on XY with the line `l` from (0, 0) to (30, 0), and `r` drawn the other way, from
/// (30, 10) to (0, 10): the sketch's id.
fn sketch_with_two_lines(s: &mut Session) -> u64 {
    let sketch = run(s, "sketch.create", json!({"plane": "XY", "name": "S"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l"]}));
    run(s, "sketch.line", json!({"points": [[30, 10], [0, 10]], "ids": ["r"]}));
    run(s, "sketch.finish", json!({}));
    sketch
}

/// #17274: Plane at Angle from one sketch line, with no base: through the line, square to its
/// sketch at 0 degrees, turned about the line by the angle (right hand about the line's axis,
/// which points the same way however the line was drawn).
#[test]
fn plane_at_angle_from_one_sketch_line_is_square_to_its_sketch_and_turns_about_it() {
    let mut s = crate::session();
    let sketch = sketch_with_two_lines(&mut s);
    let l = json!({"sketch": sketch, "curve": "l"});
    run(&mut s, "construct.plane.at_angle", json!({"axis": l, "angle": 0, "name": "Square"}));
    run(&mut s, "construct.plane.at_angle", json!({"axis": l, "angle": "30 deg", "name": "Turned"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": null, "axis": {"sketch": "S", "curve": "r"}, "angle": "30 deg", "name": "Back"}));
    let square = plane(&s, "Square");
    assert!(parallel(square.normal(), Vec3::Y), "square to XY through the line: {square:?}");
    // The square plane's normal, ±Y, turned 30 degrees about +X.
    let (c, n) = (30_f64.to_radians().det_cos(), 30_f64.to_radians().det_sin());
    let turned = plane(&s, "Turned");
    assert!(parallel(turned.normal(), Vec3::new(0.0, c, n)), "{turned:?}");
    for p in [Vec3::ZERO, Vec3::X * 30.0] {
        assert!(square.height(p).abs() < 1e-9 && turned.height(p).abs() < 1e-9, "the line lies on both: {p:?}");
    }
    // Drawn the other way, the line turns the plane the same way.
    let back = plane(&s, "Back");
    assert!(parallel(back.normal(), Vec3::new(0.0, c, n)), "{back:?}");
    assert!(back.height(Vec3::new(0.0, 10.0, 0.0)).abs() < 1e-9 && back.height(Vec3::new(30.0, 10.0, 0.0)).abs() < 1e-9, "{back:?}");
    // Saved: a perpendicular plane through the line, square to the sketch's plane, turned about the line.
    let f = s.doc.find_feature("Turned").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::AtAngle { base, line, .. } } = &f.kind else {
        panic!("{:?}", f.kind)
    };
    use solidcraft_doc::construct::GeoRef;
    let curve = GeoRef::SketchCurve { sketch, curve: "l".into() };
    assert_eq!(line.as_deref(), Some(&curve));
    assert!(
        matches!(base.as_ref(), solidcraft_doc::PlaneRef::Perpendicular { plane, line } if **plane == GeoRef::SketchPlane { sketch } && **line == curve),
        "{base:?}"
    );
}

/// #17274: a plane from one sketch line follows the line when it is moved, and the sketch when it
/// goes onto another plane; undo, redo, save and open keep it on the line.
#[test]
fn plane_at_angle_from_one_sketch_line_follows_the_line_its_sketch_undo_and_reopen() {
    let mut s = crate::session();
    let sketch = sketch_with_two_lines(&mut s);
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"sketch": sketch, "curve": "l"}, "angle": 0, "name": "P"}));
    // The line turned to (30, 30) in its sketch: the plane holds it and the sketch's normal, Z.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.move_point", json!({"point": "l.end", "to": [30, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let p = plane(&s, "P");
    assert!(parallel(p.normal(), Vec3::new(1.0, -1.0, 0.0)) && on_plane(&p, Vec3::new(30.0, 30.0, 0.0)), "{p:?}");
    // The sketch moved onto XZ (its y runs down Z): the line runs from the origin to (30, 0, -30),
    // and the plane holds it and the sketch's normal, Y.
    run(&mut s, "sketch.redefine", json!({"sketch": "S", "plane": "XZ"}));
    let on_xz = |s: &Session| {
        let p = plane(s, "P");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        assert!(parallel(p.normal(), Vec3::new(1.0, 0.0, 1.0)) && on_plane(&p, Vec3::new(30.0, 0.0, -30.0)) && on_plane(&p, Vec3::ZERO), "{p:?}");
    };
    on_xz(&s);
    run(&mut s, "edit.undo", json!({}));
    assert!(parallel(plane(&s, "P").normal(), Vec3::new(1.0, -1.0, 0.0)), "{:?}", plane(&s, "P"));
    run(&mut s, "edit.redo", json!({}));
    on_xz(&s);
    let mut cold = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    cold.refresh();
    on_xz(&cold);
}

/// #17274: a plane at 30 degrees from one sketch line whose direction an angle dimension drives
/// (the parameter `A`, from a fixed line along X) turns with the line when `A` changes, and stays
/// there after save and open. The line `l` runs from (10, 10) at `A` to X; the plane holds it,
/// and its normal is the square plane's, Z x l, turned 30 degrees about l:
/// (-sin A cos 30, cos A cos 30, sin 30), worked out by hand for A = 30 and 60 degrees.
#[test]
fn plane_at_angle_from_one_sketch_line_follows_a_dimension_that_turns_the_line() {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [50, 10]], "ids": ["ref"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [36, 25]], "ids": ["l"], "infer": false}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "ref.start", "b": "l.start"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["ref"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["ref", "l"], "type": "angle", "value": "A"}));
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.find_feature("S").unwrap().id;
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"sketch": sketch, "curve": "l"}, "angle": "30 deg", "name": "P"}));
    let corner = Vec3::new(10.0, 10.0, 0.0);
    let holds = |s: &Session, along: Vec3, normal: Vec3| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let p = plane(s, "P");
        assert!(on_plane(&p, corner) && on_plane(&p, corner + along * 20.0), "the plane holds the line: {p:?}");
        assert!(parallel(p.normal(), normal), "turned 30 degrees from square about the line: {p:?}");
    };
    // A = 30: l along (cos 30, sin 30, 0).
    holds(&s, Vec3::new(0.866_025_4, 0.5, 0.0), Vec3::new(-0.433_012_7, 0.75, 0.5));
    // A = 60: l along (cos 60, sin 60, 0).
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "60 deg"}));
    let turned = (Vec3::new(0.5, 0.866_025_4, 0.0), Vec3::new(-0.75, 0.433_012_7, 0.5));
    holds(&s, turned.0, turned.1);
    let mut cold = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    cold.refresh();
    holds(&cold, turned.0, turned.1);
}

/// #17274: a plane from one sketch line at a half turn is the square plane seen from its other
/// side, and at a whole turn the square plane itself; both hold the line.
#[test]
fn plane_at_angle_from_one_sketch_line_at_a_half_and_a_whole_turn_is_square_to_its_sketch() {
    let mut s = crate::session();
    let sketch = sketch_with_two_lines(&mut s);
    for (angle, name) in [("0 deg", "Square"), ("180 deg", "Half"), ("360 deg", "Whole")] {
        run(&mut s, "construct.plane.at_angle", json!({"axis": {"sketch": sketch, "curve": "l"}, "angle": angle, "name": name}));
    }
    let (square, half, whole) = (plane(&s, "Square"), plane(&s, "Half"), plane(&s, "Whole"));
    assert!(square.normal().dist(-half.normal()) < 1e-9, "a half turn reverses the normal: {square:?} {half:?}");
    assert!(square.normal().dist(whole.normal()) < 1e-9 && near(square.origin, whole.origin), "a whole turn is no turn: {square:?} {whole:?}");
    for p in [Vec3::ZERO, Vec3::X * 30.0] {
        assert!(on_plane(&half, p) && on_plane(&whole, p), "the line lies on both: {p:?}");
    }
}

/// The warning and error of the feature `id` after the last rebuild.
fn feature_notes(s: &Session, id: u64) -> (Option<String>, Option<String>) {
    let r = s.model.results.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no result for feature {id}"));
    (r.warning.clone(), r.error.clone())
}

/// `a` and `b` within the same-point tolerance, 1e-6 mm.
fn same_point(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < solidcraft_geom::LINEAR_TOL
}

/// A multi-turn angle builds the plane of its remainder after whole turns. Past a million degrees
/// the stored angle is still within 1e-9 rad of the typed one up to 1.72e8 deg
/// (`AT_ANGLE_EXACT_LIMIT`), so the plane is the remainder's to far below the same-point
/// tolerance here, and it builds without a warning.
#[test]
fn plane_at_angle_past_a_million_degrees_builds_the_plane_of_its_remainder() {
    let mut s = crate::session();
    let axis = json!({"origin": [10, 0, 5], "dir": [0, 1, 0]});
    // 1000001 = 2777 * 360 + 281, 3600000 = 10000 * 360, 1e8 = 277777 * 360 + 280,
    // 1.72e8 = 477777 * 360 + 280.
    let cases = [
        ("1000001 deg", "281 deg"),
        ("-1000001 deg", "-281 deg"),
        ("3600000 deg", "0 deg"),
        ("-3600000 deg", "0 deg"),
        ("1e6 deg", "280 deg"),
        ("1e7 deg", "280 deg"),
        ("1e8 deg", "280 deg"),
        ("1.72e8 deg", "280 deg"),
    ];
    for (idx, (angle, remainder)) in cases.into_iter().enumerate() {
        let big = run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis, "angle": angle, "name": format!("Big{idx}")}));
        run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis, "angle": remainder, "name": format!("Rem{idx}")}));
        let big_id = big["feature"].as_u64().unwrap();
        assert_eq!(feature_notes(&s, big_id), (None, None), "{angle}");
        let (got, want) = (plane(&s, &format!("Big{idx}")), plane(&s, &format!("Rem{idx}")));
        assert!(
            same_point(got.origin, want.origin) && same_point(got.x, want.x) && same_point(got.y, want.y),
            "{angle} vs {remainder}: {got:?} vs {want:?}"
        );
    }
}

/// An angle too large for its stored value to stand for the typed one (past 1.72e8 deg) builds
/// the plane it always built, as an older design holds it too, and says so with the angle. Only
/// a value that is not a finite number is refused.
#[test]
fn plane_at_angle_too_large_to_be_exact_builds_as_before_and_warns() {
    use solidcraft_doc::{Document, expr::Kind};
    let mut s = crate::session();
    let vals = std::collections::BTreeMap::new();
    // About world Y through the origin, XY's x axis turns to (cos a, 0, -sin a) and y stays Y:
    // the plane as it was built before this check, from the stored angle `a`.
    let as_before = |angle: &str| {
        let a = Document::eval_in(&vals, angle, Kind::Angle).unwrap();
        (Vec3::ZERO, Vec3::new(a.det_cos(), 0.0, -a.det_sin()), Vec3::Y)
    };
    let cases = [
        ("1e308 deg", "1.000e308 deg"),
        ("-1e308 deg", "-1.000e308 deg"),
        ("1e308 rad", "1.000e308 rad"),
        ("1e9 deg", "1.000e9 deg"),
        ("1.721e8 deg", "1.721e8 deg"),
    ];
    for (idx, (angle, shown)) in cases.into_iter().enumerate() {
        for direction_only in [false, true] {
            let name = format!("Huge{idx}{}", if direction_only { "D" } else { "" });
            let mut params = json!({"base": "XY", "axis": "Y", "angle": angle, "name": name});
            if direction_only {
                params["direction_only"] = json!(true);
            }
            let id = run(&mut s, "construct.plane.at_angle", params)["feature"].as_u64().unwrap();
            let (warning, error) = feature_notes(&s, id);
            assert_eq!(error, None, "{angle}");
            let warning = warning.unwrap_or_else(|| panic!("{angle}: no warning"));
            assert!(warning.contains("too large to be held exactly") && warning.contains(shown), "{angle}: {warning}");
            let (origin, x, y) = as_before(angle);
            let got = plane(&s, &name);
            assert!(same_point(got.origin, origin) && same_point(got.x, x) && same_point(got.y, y), "{name} {angle}: {got:?}");
        }
    }

    // A design saved with such an angle opens and rebuilds to the same planes and warnings.
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    for f in s.doc.features.iter() {
        assert_eq!(feature_notes(&reopened, f.id), feature_notes(&s, f.id), "{}", f.name);
        let (a, b) = (plane(&reopened, &f.name), plane(&s, &f.name));
        assert!(same_point(a.origin, b.origin) && same_point(a.x, b.x) && same_point(a.y, b.y), "{}: {a:?} vs {b:?}", f.name);
    }

    // A parameter edited past the limit: the edit goes through, the plane and what is built on
    // it rebuild, and the plane warns with the value the parameter now has.
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "45 deg"}));
    let tilt =
        run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "Y", "angle": "tilt", "name": "Tilt"}))["feature"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "Tilt", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Y", "angle": "360 deg", "body_name": "Turned"}));
    assert_eq!(feature_notes(&s, tilt), (None, None));
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "1e308 deg"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let warning = feature_notes(&s, tilt).0.unwrap_or_else(|| panic!("Tilt: no warning"));
    assert!(warning.contains("1.000e308 deg") && warning.contains("past 1.720e8 deg") && warning.contains("1e-9 rad"), "{warning}");

    // Not a finite number: refused, the design unchanged.
    for angle in ["1e308 rad * 10", "-1e308 rad * 10"] {
        let before = s.doc.to_json();
        let error = s.execute("construct.plane.at_angle", &json!({"base": "XY", "axis": "Y", "angle": angle})).unwrap_err().to_string();
        assert!(error.contains("finite"), "{angle}: {error}");
        assert_eq!(s.doc.to_json(), before, "{angle}");
    }
}

/// A construction plane named like an origin plane, as an older saved design can hold.
fn legacy_plane_name(s: &mut Session, id: u64, name: &str) {
    s.doc_mut().feature_mut(id).unwrap().name = name.to_string();
}

#[test]
fn construction_planes_cannot_take_origin_plane_names() {
    let mut s = crate::session();
    let made = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":5,"name":"Lid"}));
    let id = made["feature"].as_u64().unwrap();
    for alias in ["XY", "XZ", "YZ", "Top", "Front", "Right", " top ", "xz"] {
        let before = s.doc.to_json();
        let history = s.undo.len();
        let created = s.execute("construct.plane.offset", &json!({"base":"XY","offset":10,"name":alias})).unwrap_err();
        assert!(created.to_string().contains("reserved for an origin plane"), "{created}");
        let renamed = s.execute("timeline.rename", &json!({"feature":id,"name":alias})).unwrap_err();
        assert!(renamed.to_string().contains("reserved for an origin plane"), "{renamed}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), history);
    }
    // Other features may still use the names; only a plane parameter could confuse them.
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.rename", json!({"feature":"Sketch1","name":"Top"}));
    run(&mut s, "timeline.rename", json!({"feature":id,"name":"Topside"}));
}

#[test]
fn ambiguity_error_names_the_other_origin_alias() {
    for (name, other) in [("Top", "XY"), ("XY", "Top"), ("Front", "XZ"), ("XZ", "Front"), ("Right", "YZ"), ("YZ", "Right")] {
        let mut s = crate::session();
        let made = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":5,"name":"Lid"}));
        legacy_plane_name(&mut s, made["feature"].as_u64().unwrap(), name);
        let error = s.execute("sketch.create", &json!({"plane":name})).unwrap_err().to_string();
        assert!(error.contains(&format!("use `{other}` for the origin plane")), "{error}");
        // The suggested alias is unambiguous and reaches the origin plane.
        run(&mut s, "sketch.create", json!({"plane":other}));
        let inspected = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(inspected["plane"]["origin"], json!([0.0, 0.0, 0.0]));
    }
}

/// An offset plane through a point instead of at a distance: parallel to its base, through a
/// vertex, a sketch point or a construction point, and moving with the point.
#[test]
fn offset_plane_through_a_point_follows_the_point() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    // Through the box's top corner, parallel to XY: the top face's plane.
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "through": {"vertex": [40, 30, 20]}, "name": "Lid"}));
    let lid = plane(&s, "Lid");
    assert!(parallel(lid.normal(), Vec3::Z) && near(lid.origin, Vec3::new(0.0, 0.0, 20.0)), "{lid:?}");
    // Through a point of a sketch on XZ, parallel to the box's side face at x = 40.
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [70, 5], "id": "mark"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [40, 15, 10]}, "through": {"sketch": sketch, "point": "mark"}, "name": "Side"}));
    let side = plane(&s, "Side");
    assert!(parallel(side.normal(), Vec3::X) && on_plane(&side, Vec3::new(70.0, 9.0, 3.0)), "{side:?}");
    // Through a construction point, parallel to another construction plane.
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [0, 30, 20]}, "name": "Corner"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 5, "name": "Fore"}));
    run(&mut s, "construct.plane.offset", json!({"base": "Fore", "through": {"construct_point": "Corner"}, "name": "Back"}));
    let back = plane(&s, "Back");
    assert!(parallel(back.normal(), Vec3::Y) && on_plane(&back, Vec3::new(3.0, 30.0, 7.0)), "{back:?}");
    // The box gets taller: the planes through its corners follow.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    assert!(on_plane(&plane(&s, "Lid"), Vec3::new(1.0, 2.0, 50.0)), "{:?}", plane(&s, "Lid"));
    assert!(on_plane(&plane(&s, "Back"), Vec3::new(1.0, 30.0, 2.0)), "{:?}", plane(&s, "Back"));
    // Saved and opened again, the planes come back where they were.
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::unit::session_with_doc(restored.into());
    cold.refresh();
    assert!(near(plane(&cold, "Lid").origin, plane(&s, "Lid").origin));
    assert!(near(plane(&cold, "Side").origin, plane(&s, "Side").origin));
    // A distance and a point at once is refused.
    assert!(s.execute("construct.plane.offset", &json!({"base": "XY", "offset": 5, "through": {"vertex": [0, 0, 0]}})).is_err());
}

/// #39319: an offset plane through a construction point moves with that point: when the vertex the
/// point stands on moves, when the point is put elsewhere, and after saving and opening again.
#[test]
fn offset_plane_follows_its_construction_point() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    let point = run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [40, 30, 20]}, "name": "Corner"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "through": {"construct_point": "Corner"}, "name": "Lid"}));
    assert!(near(plane(&s, "Lid").origin, Vec3::new(0.0, 0.0, 20.0)), "{:?}", plane(&s, "Lid"));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    assert!(near(plane(&s, "Lid").origin, Vec3::new(0.0, 0.0, 50.0)), "{:?}", plane(&s, "Lid"));
    run(&mut s, "timeline.redefine", json!({"feature": point, "command": "construct.point.vertex", "params": {"point": {"point": [5, 5, 35]}}}));
    assert!(near(plane(&s, "Lid").origin, Vec3::new(0.0, 0.0, 35.0)), "{:?}", plane(&s, "Lid"));
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::unit::session_with_doc(restored.into());
    cold.refresh();
    run(&mut cold, "timeline.redefine", json!({"feature": point, "command": "construct.point.vertex", "params": {"point": {"point": [5, 5, 12]}}}));
    assert!(near(plane(&cold, "Lid").origin, Vec3::new(0.0, 0.0, 12.0)), "{:?}", plane(&cold, "Lid"));
}

#[test]
fn offset_plane_redefine_maps_world_geometry_into_its_owning_component() {
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"}));
    let base = json!({"origin":[0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]});
    let made = run(&mut s, "construct.plane.offset", json!({"base":base,"offset":5,"name":"Side"}));
    let id = made["feature"].as_u64().unwrap();
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base: saved, .. } } = s.doc.feature(id).unwrap().kind.clone() else {
        panic!("offset plane");
    };
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":"CONSTRUCT.PLANE.OFFSET","params":{"base":base,"offset":9}}));
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base: edited, .. } } = &s.doc.feature(id).unwrap().kind else {
        panic!("offset plane");
    };
    assert_eq!(edited, &saved, "the explicit base returns to the feature's local frame");
    assert!(near(plane(&s, "Side").origin, Vec3::X * 9.));
    assert!(near(plane(&s, "Side").normal(), Vec3::X));
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":"construct.plane.offset","params":{"base":base,"through":{"point":[17,20,30]}}}));
    assert!(near(plane(&s, "Side").origin, Vec3::X * 17.));
    assert!(near(plane(&s, "Side").normal(), Vec3::X));
    assert_eq!(s.active_component, 0);
}

/// Hiding the placement a component is shown at hides its construction geometry too, as it
/// hides its bodies and sketches.
#[test]
fn hiding_an_occurrence_hides_its_construction_geometry() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "Shelf"}));
    run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}));
    let component = s.doc.features.iter().find(|f| f.name == "Shelf").map(|f| f.component).unwrap();
    assert_ne!(component, 0);
    let path = s.doc.first_path(component);
    run(&mut s, "component.activate", json!({"component": 0}));
    for name in ["Shelf", "Spine", "Pin"] {
        assert!(s.construction_visible(name), "{name}");
    }
    run(&mut s, "browser.visibility", json!({"paths": [path], "visible": false}));
    for name in ["Shelf", "Spine", "Pin"] {
        assert!(!s.construction_visible(name), "{name} shows in a hidden placement");
    }
}

/// #10127: an axis and a point built on a component's cylinder turn with it when Move/Copy
/// turns the cylinder, as its faces do. One also pinned to a fixed point stays where it is.
#[test]
fn construction_on_a_moved_body_moves_with_it() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Pin"], "component": "Part"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [5, 0, 10]}, "name": "PinAxis"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 20]}, "name": "PinTop"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "PinTop"}, "b": {"point": [0, 50, 20]}, "name": "Tether"}));
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap();
    // A quarter turn about Y through the origin, then 10 mm along X: the top centre (0, 0, 20)
    // goes to (30, 0, 0), and the cylinder's axis lies along X.
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": [10, 0, 0], "axis": [0, 1, 0], "angle": "90 deg"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::new(30.0, 0.0, 0.0)), "{o:?} {d:?}");
    assert!(near(point(&s, "PinTop"), Vec3::new(30.0, 0.0, 0.0)), "{:?}", point(&s, "PinTop"));
    let (o, d) = axis(&s, "Tether");
    assert!(on_line(o, d, Vec3::new(0.0, 0.0, 20.0)) && on_line(o, d, Vec3::new(0.0, 50.0, 20.0)), "{o:?} {d:?}");
}

/// `view.plane_size` is one undo step saved with the design; `extent: null` undoes the size.
#[test]
fn a_construction_plane_keeps_the_size_it_is_given() {
    let mut s = part();
    let made = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":5,"name":"Lid"}));
    let id = made["feature"].as_u64().unwrap_or_else(|| s.doc.find_feature("Lid").unwrap().id);
    let undo = s.undo.len();
    run(&mut s, "view.plane_size", json!({"plane":"Lid","extent":[-5,-2,45,32]}));
    assert_eq!(s.doc.plane_extents.get(&id), Some(&[-5.0, -2.0, 45.0, 32.0]));
    assert_eq!(s.undo.len(), undo + 1);
    let saved = s.doc.to_json();
    let back = solidcraft_doc::Document::from_json(&saved).unwrap();
    assert_eq!(back.plane_extents.get(&id), Some(&[-5.0, -2.0, 45.0, 32.0]));
    assert!(near(plane(&s, "Lid").origin, Vec3::new(0.0, 0.0, 5.0)));
    for bad in [
        json!({"plane":"Lid","extent":[0,0,0,10]}),
        json!({"plane":"Lid","extent":[0,0,10]}),
        json!({"plane":"Nope","extent":[0,0,1,1]}),
        json!({"plane":"Lid","extent":[0,0,1e9,1]}),
        json!({"plane":"Lid"}),
        json!({"plane":"Lid","extent":[-5,-2,45,32]}),
    ] {
        assert!(s.execute("view.plane_size", &bad).is_err(), "{bad}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.plane_extents.is_empty());
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "view.plane_size", json!({"plane":"Lid","extent":null}));
    assert!(s.doc.plane_extents.is_empty());
    // Deleting a plane drops its size; undo brings both back.
    run(&mut s, "view.plane_size", json!({"plane":"Lid","extent":[-5,-2,45,32]}));
    run(&mut s, "timeline.delete", json!({"feature":"Lid"}));
    assert!(s.doc.plane_extents.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.plane_extents.get(&id), Some(&[-5.0, -2.0, 45.0, 32.0]));
}

/// #6074: a tangent plane on a face that is not a plane, cylinder, cone, sphere or torus, here
/// a sheet extruded from a spline. The spline's control points (0, 0), (10, 0), (20, 0),
/// (30, 30) make one cubic Bézier with x = 30t and y = 30t³, so the wall is y = x³/900 for
/// every z, its slope is x²/300 and its normal runs along (-x²/300, 1, 0).
#[test]
fn plane_tangent_to_a_spline_wall_takes_its_exact_normal() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    let cubic = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 0], [20, 0], [30, 30]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Curve", "curves": [cubic], "distance": 10, "body_name": "Wall"}));
    let wall = |x: f64| (x * x * x / 900.0, Vec3::new(-x * x / 300.0, 1.0, 0.0));
    let touches = |t: &Plane, x: f64| {
        let (y, n) = wall(x);
        // The plane's origin is the touching point: on the wall itself, not only on the plane.
        parallel(t.normal(), n) && (t.origin.x - x).abs() < 1e-6 && (t.origin.y - y).abs() < 1e-6
    };
    // At x = 15: y = 3.75 and the slope is 0.75, so the normal runs along (-0.6, 0.8, 0). The
    // plane faces the side the wall does: a Surface Extrude's wall faces its curve's direction
    // crossed with the sketch normal, (0.8, 0.6, 0) × Z = (0.6, -0.8, 0).
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [15, 3.75, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(touches(&t, 15.0) && near(t.normal(), Vec3::new(0.6, -0.8, 0.0)), "{t:?}");
    // A pick 0.02 mm off the wall along that normal, as one on the display mesh is: the same
    // plane, through the wall and not through the pick.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [15.0 - 0.012, 3.75 + 0.016, 5]}, "name": "Off"}));
    let off = plane(&s, "Off");
    assert!(touches(&off, 15.0), "{off:?}");
    // `at` moves the touching point along the face: at x = 24, y = 15.36 and the slope is 1.92.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [15, 3.75, 5]}, "at": [24, 15.36, 2], "name": "At"}));
    let at = plane(&s, "At");
    assert!(touches(&at, 24.0) && (at.origin.z - 2.0).abs() < 1e-6, "{at:?}");

    // A reference turns the plane about a round face's axis, which this face has not: refused
    // with that reason, and nothing is added.
    for extra in [json!({"reference": {"plane": "XZ"}}), json!({"reference": {"plane": "XZ"}, "angle": "30 deg"})] {
        let mut p = json!({"face": {"face": [15, 3.75, 5]}, "name": "R"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let err = s.execute("construct.plane.tangent", &p).expect_err("no axis to turn about").to_string();
        assert!(err.contains("reference") && err.contains("cylinder, cone, sphere or torus"), "{err}");
    }
    assert!(construction_planes(&s).iter().all(|p| p.1 != "R"));
}

/// #6074 on a solid: the wall of an extruded ellipse x²/400 + y²/100 = 1. Its outward normal is
/// the gradient (x/200, y/50, 0); at (12, 8), a point of the ellipse (0.36 + 0.64 = 1), that is
/// (0.06, 0.16, 0), along (3, 8, 0). The plane faces out of the material, as it does on a
/// cylinder.
#[test]
fn plane_tangent_to_an_elliptic_wall_faces_out_of_the_solid() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": 10, "body_name": "Post"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [12, 8, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    let out = Vec3::new(3.0, 8.0, 0.0);
    assert!(parallel(t.normal(), out) && t.normal().dot(out) > 0.0 && near(t.origin, Vec3::new(12.0, 8.0, 5.0)), "{t:?}");
}

/// #6074 on a loft: between the line (0, 0, 0)…(10, 0, 0) and the line (0, 0, 10)…(10, 10, 10)
/// a loft of two sections is ruled, S(u, v) = (10u, 10uv, 10v): the saddle y = xz/10. Its normal
/// runs along the gradient of xz/10 - y, (z/10, -1, x/10); at (5, 2.5, 5) that is
/// (0.5, -1, 0.5), along (1, -2, 1).
#[test]
fn plane_tangent_to_a_loft_face() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Upper"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "Upper", "name": "B"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 10]], "ids": ["b"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "A", "curves": ["a"]}, {"sketch": "B", "curves": ["b"]}], "body_name": "Saddle"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [5, 2.5, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::new(1.0, -2.0, 1.0)) && near(t.origin, Vec3::new(5.0, 2.5, 5.0)), "{t:?}");
}

/// A Move's `carry` takes along an axis held by fixed points (a Center Pole), and its `leave`
/// keeps one built on the body where it was; both survive a reopen.
#[test]
fn move_carries_and_leaves_the_constructions_it_lists() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [5, 0, 10]}, "name": "PinAxis"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 20]}, "name": "Pole"}));
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": [30, 0, 0], "carry": ["Pole"], "leave": ["PinAxis"]}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let check = |s: &Session| {
        let (o, d) = axis(s, "Pole");
        assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(30.0, 0.0, 0.0)), "the pole went with the pin: {o:?} {d:?}");
        let (o, d) = axis(s, "PinAxis");
        assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::ZERO), "the pin axis stayed: {o:?} {d:?}");
    };
    check(&s);
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    check(&cold);
    let error = s.execute("solid.move", &json!({"bodies": ["Pin"], "carry": ["Nope"]})).unwrap_err();
    assert!(error.to_string().contains("no feature `Nope`"), "{error}");
}

/// A carried axis built on a body in another frame is moved once (#16517 review): one Move of a
/// root block and a pin in a turned component is split into a move per frame, and the later
/// move, which moves the pin, leaves the axis the first one already carried.
#[test]
fn a_split_move_carries_an_axis_once() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "B", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "axis": [0, 0, 1], "angle": "90 deg", "translate": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [45, 0, 10]}, "name": "PinAxis"}));
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(40.0, 0.0, 0.0)), "{o:?} {d:?}");
    run(&mut s, "solid.move", json!({"bodies": ["Block", "Pin"], "translate": [0, 3, 0], "carry": ["PinAxis"]}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(40.0, 3.0, 0.0)), "the axis moved once, with the pin: {o:?} {d:?}");
}

/// A Move in one component that carries that component's pole along with a body of another
/// component is evaluated again when the pole's component turns (#16517 review): the carried
/// pole stands where a cold rebuild puts it, not where the cache last left it.
#[test]
fn a_carried_pole_follows_its_component_turning_as_a_cold_rebuild_does() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "B", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [20, 0, 5], "body_name": "Pin"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [0, 15, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "A", "grounded": false}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [20, 0, 0]}, "b": {"point": [20, 0, 20]}, "name": "Pole"}));
    run(&mut s, "solid.move", json!({"bodies": ["Pin"], "translate": [30, 0, 0], "carry": ["Pole"]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "A:1", "axis": [0, 0, 1], "angle": "90 deg", "translate": [5, 0, 0]}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let (o, d) = axis(&s, "Pole");
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    let (co, cd) = axis(&cold, "Pole");
    assert!(parallel(d, cd) && on_line(o, d, co), "cached {o:?} {d:?}, cold {co:?} {cd:?}");
}

/// A name in `carry` is found by its exact name before the feature id it reads as (#20139
/// review): a pole named after another pole's id is the one carried.
#[test]
fn carry_finds_a_name_before_the_id_it_reads_as() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [5, 5, 0]}, "b": {"point": [5, 5, 10]}, "name": "First"}));
    let first = s.doc.features.last().unwrap().id;
    let named = first.to_string();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [15, 15, 0]}, "b": {"point": [15, 15, 10]}, "name": named}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [30, 0, 0], "carry": [named]}));
    let (o, d) = axis(&s, &named);
    assert!(on_line(o, d, Vec3::new(45.0, 15.0, 0.0)), "the pole named {named} went with the block: {o:?} {d:?}");
    let (o, d) = axis(&s, "First");
    assert!(on_line(o, d, Vec3::new(5.0, 5.0, 0.0)), "feature {first} stayed: {o:?} {d:?}");
}

/// A carried pole's suppression reaches the Move that carries it (#20140 review): suppressed and
/// unsuppressed again, the pole stands where the Move put it, as a cold rebuild puts it, not where
/// it was drawn. Deleting the pole leaves the Move working, with nothing to carry.
#[test]
fn a_carried_pole_unsuppressed_or_deleted_keeps_the_move_right() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [10, 10, 0]}, "b": {"point": [10, 10, 10]}, "name": "Pole"}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [30, 0, 0], "carry": ["Pole"], "name": "Shift"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Pole", "suppressed": true}));
    run(&mut s, "timeline.suppress", json!({"feature": "Pole", "suppressed": false}));
    let (o, d) = axis(&s, "Pole");
    assert!(on_line(o, d, Vec3::new(40.0, 10.0, 0.0)), "the pole went with the block again: {o:?} {d:?}");
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    let (co, cd) = axis(&cold, "Pole");
    assert!(parallel(d, cd) && on_line(o, d, co), "cached {o:?} {d:?}, cold {co:?} {cd:?}");
    run(&mut s, "timeline.delete", json!({"feature": "Pole"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let block = run(&mut s, "inspect.measure", json!({"bodies": ["Block"]}))["bodies"][0]["bbox"]["min"].clone();
    assert_eq!(block, json!([30.0, 0.0, 0.0]), "the block still moves");
}

/// A copied Move carries the copied pole, not the original (#20139 review): Paste New of a
/// component remaps `carry` to the pole copied with it.
#[test]
fn a_pasted_move_carries_its_own_copy_of_the_pole() {
    use solidcraft_doc::FeatureKind;
    let mut s = crate::session();
    let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let cid = c["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "ArmBody"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [10, 10, 0]}, "b": {"point": [10, 10, 10]}, "name": "Pole"}));
    run(&mut s, "solid.move", json!({"bodies": ["ArmBody"], "translate": [30, 0, 0], "carry": ["Pole"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let pasted = run(&mut s, "component.paste_new", json!({"component": cid, "translate": [0, 50, 0]}));
    let new = pasted["component"].as_u64().expect("the pasted component");
    assert_ne!(new, cid, "{pasted}");
    let in_new = |kind: fn(&FeatureKind) -> bool| s.doc.features.iter().filter(|f| f.component == new && kind(&f.kind)).collect::<Vec<_>>();
    let poles = in_new(|k| matches!(k, FeatureKind::ConstructionAxis { .. }));
    let moves = in_new(|k| matches!(k, FeatureKind::Move { .. }));
    let carry = match &moves[0].kind {
        FeatureKind::Move { carry, .. } => carry.clone(),
        _ => Vec::new(),
    };
    assert_eq!(carry, vec![solidcraft_doc::FeatureId(poles[0].id)], "the copy carries its own pole");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// #11469: a tangent plane picked on an inserted STL said only "no face at …", as if the pick
/// had missed. A mesh body has no faces to pick; the error says the pick lies on one and what
/// gives it faces (Convert Mesh), and a pick in empty space keeps the plain message.
#[test]
fn plane_tangent_on_a_mesh_body_says_it_has_no_faces() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mesh-tangent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = crate::session();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("a mesh body");

    let on = s.execute("construct.plane.tangent", &json!({"face": {"face": [10, 10, 20]}, "name": "T"})).expect_err("a mesh has no face").to_string();
    assert!(on.contains(&mesh) && on.contains("mesh") && on.contains("Convert Mesh"), "{on}");
    let off = s.execute("construct.plane.tangent", &json!({"face": {"face": [100, 100, 100]}, "name": "T"})).expect_err("nothing there").to_string();
    assert!(off.contains("no face at") && !off.contains("Convert Mesh"), "{off}");
}

/// #11469, the converted path the report followed ("convert STL to body"): a finely tessellated
/// cylinder 200 mm tall, inserted as STL and converted, takes a tangent plane on a facet at the
/// picked point, with the facet's normal.
#[test]
fn plane_tangent_on_a_converted_mesh_facet() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mesh-converted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cyl.stl");
    let mut src = crate::session();
    run(&mut src, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 60, "height": 200, "body_name": "Cyl"}));
    run(&mut src, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let (name, mesh) =
        s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| (b.name.clone(), b.body.clone())).expect("a mesh body");
    // A side facet's centroid and normal, read from the mesh before it is converted.
    let (pos, tris) = mesh.triangle_mesh().unwrap();
    let (c, n) = tris
        .iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            let n = (b - a).cross(c - a).normalized()?;
            (n.z.abs() < 1e-6).then(|| ((a + b + c) * (1.0 / 3.0), n))
        })
        .next()
        .expect("a side facet");
    run(&mut s, "mesh.convert", json!({"body": name, "tolerance": "0.01 mm"}));
    assert!(!s.world_state().unwrap().bodies.iter().any(|b| b.body.is_mesh()), "converted");
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [c.x, c.y, c.z]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), n) && on_plane(&t, c), "{t:?} vs facet at {c:?} normal {n:?}");
}

/// A feature named exactly like a component origin item stays reachable: at every resolver that
/// takes a name the feature wins over the datum key (the #9128 mistake the plan calls out).
/// Without the feature the same pick is the component origin's, saved as its datum.
#[test]
fn feature_named_like_a_datum_key_stays_reachable() {
    let mut s = crate::session();
    let made = run(&mut s, "component.create", json!({"name": "Child", "grounded": false}));
    let child = made["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": child, "translate": [100, 0, 0]}));
    let key = crate::origins::key(&[child], "X");
    run(&mut s, "construct.axis.two_planes", json!({"a": "XY", "b": "XZ", "name": key}));
    // The name resolves the feature, not a frozen line of the origin axis it is spelled like.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XY", "line": {"axis": key}, "name": "P"}));
    let f = s.doc.features.iter().find(|f| f.name == "P").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Perpendicular { line, .. } } = &f.kind else {
        panic!("{:?}", f.kind)
    };
    let solidcraft_doc::construct::GeoRef::Axis { feature } = line.as_ref() else { panic!("{:?}", line) };
    assert_eq!(feature.0, s.doc.find_feature(&key).unwrap().id);
    // Without the feature the same pick is the component origin axis, saved as its datum: it
    // follows the placement instead of staying where it was picked.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XY", "line": {"axis": crate::origins::key(&[child], "Y")}, "name": "Q"}));
    let f = s.doc.features.iter().find(|f| f.name == "Q").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Perpendicular { line, .. } } = &f.kind else {
        panic!("{:?}", f.kind)
    };
    let solidcraft_doc::construct::GeoRef::Datum { datum } = line.as_ref() else { panic!("{:?}", line) };
    assert_eq!(datum.item, solidcraft_doc::construct::DatumItem::Y);
    assert_eq!(datum.path, vec![child]);
}

/// Plane, Axis and Point build with the first method of their family that takes the references:
/// the feature is that method's own, and the reply names it.
#[test]
fn plane_axis_and_point_build_with_the_first_method_that_takes_the_references() {
    let mut s = part();
    let top = json!({"face": [20, 15, 20]});
    let x_edge = json!({"edge": [20, 0, 0]});
    let corner = json!({"vertex": [40, 30, 20]});
    let cases = [
        ("construct.plane", json!({"refs": [top], "with": {"offset": 5, "name": "Lid"}}), "construct.plane.offset"),
        ("construct.plane", json!({"refs": [corner, {"plane": "XY"}], "with": {"name": "Corner"}}), "construct.plane.offset"),
        ("construct.plane", json!({"refs": [{"plane": "XY"}, top], "with": {"name": "Mid"}}), "construct.plane.midplane"),
        ("construct.plane", json!({"refs": [{"axis": "Z"}], "with": {"angle": "90 deg", "name": "Upright"}}), "construct.plane.at_angle"),
        (
            "construct.plane",
            json!({"refs": [{"plane": "XY"}, {"axis": "X"}], "with": {"angle": "90 deg", "name": "Turned"}}),
            "construct.plane.at_angle",
        ),
        (
            "construct.plane",
            json!({"refs": [{"point": [0, 0, 7]}, {"point": [1, 0, 7]}, {"point": [0, 1, 7]}], "with": {"name": "Three"}}),
            "construct.plane.three_points",
        ),
        ("construct.axis", json!({"refs": [{"face": [65, 0, 5]}], "with": {"name": "Bore"}}), "construct.axis.through_cylinder"),
        ("construct.axis", json!({"refs": [{"plane": "XZ"}, {"plane": "YZ"}], "with": {"name": "Meet"}}), "construct.axis.two_planes"),
        ("construct.point", json!({"refs": [corner], "with": {"name": "Tip"}}), "construct.point.vertex"),
        (
            "construct.point",
            json!({"refs": [{"plane": "XY"}, {"plane": "XZ"}, {"plane": "YZ"}], "with": {"name": "Zero"}}),
            "construct.point.three_planes",
        ),
        ("construct.point", json!({"refs": [x_edge], "with": {"t": 0.5, "name": "Half"}}), "construct.point.along_path"),
    ];
    for (id, p, method) in cases {
        let features = s.doc.features.len();
        assert_eq!(run(&mut s, id, p.clone())["method"], method, "{id} {p}");
        assert_eq!(s.doc.features.len(), features + 1, "{id} {p}: one feature, the method's own");
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let lid = plane(&s, "Lid");
    assert!(parallel(lid.normal(), Vec3::Z) && on_plane(&lid, Vec3::new(1.0, 1.0, 25.0)), "{lid:?}");
    let corner_plane = plane(&s, "Corner");
    assert!(on_plane(&corner_plane, Vec3::new(1.0, 1.0, 20.0)), "{corner_plane:?}");
    let mid = plane(&s, "Mid");
    assert!(on_plane(&mid, Vec3::new(1.0, 1.0, 10.0)), "{mid:?}");
    let turned = plane(&s, "Turned");
    assert!(parallel(turned.normal(), Vec3::Y), "{turned:?}");
    let upright = plane(&s, "Upright");
    assert!(parallel(upright.normal(), Vec3::X) && on_plane(&upright, Vec3::Z), "{upright:?}");
    let three = plane(&s, "Three");
    assert!(on_plane(&three, Vec3::new(5.0, 5.0, 7.0)), "{three:?}");
    let (o, d) = axis(&s, "Bore");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(60.0, 0.0, 3.0)), "{o:?} {d:?}");
    let (o, d) = axis(&s, "Meet");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::ZERO), "{o:?} {d:?}");
    assert!(near(point(&s, "Tip"), Vec3::new(40.0, 30.0, 20.0)));
    assert!(near(point(&s, "Zero"), Vec3::ZERO));
    assert!(near(point(&s, "Half"), Vec3::new(20.0, 0.0, 0.0)), "{:?}", point(&s, "Half"));
    // One undo step takes the feature away.
    let features = s.doc.features.len();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.len(), features - 1);
}

/// #17274: Plane with one sketch line and an angle builds a Plane at Angle through the line, square
/// to its sketch at 0 degrees. A body edge and an angle build one through the edge too (#20233).
#[test]
fn plane_at_angle_from_one_pick_builds_through_construct_plane_with_an_angle() {
    let mut s = part();
    let sketch = sketch_with_two_lines(&mut s);
    let made = run(&mut s, "construct.plane", json!({"refs": [{"sketch": sketch, "curve": "l"}], "with": {"angle": "90 deg", "name": "Flat"}}));
    assert_eq!(made["method"], "construct.plane.at_angle", "{made}");
    // A quarter turn from square to the sketch: the sketch's own plane.
    let flat = plane(&s, "Flat");
    assert!(parallel(flat.normal(), Vec3::Z) && on_plane(&flat, Vec3::new(7.0, 3.0, 0.0)), "{flat:?}");
    // The box's top front edge: the plane holds the edge.
    let made = run(&mut s, "construct.plane", json!({"refs": [{"edge": [20, 0, 20]}], "with": {"angle": 0, "name": "Fore"}}));
    assert_eq!(made["method"], "construct.plane.at_angle", "{made}");
    let fore = plane(&s, "Fore");
    assert!(on_plane(&fore, Vec3::new(5.0, 0.0, 20.0)) && on_plane(&fore, Vec3::new(35.0, 0.0, 20.0)), "{fore:?}");
    // Without an angle, one line is still a plane along the path.
    let made = run(&mut s, "construct.plane", json!({"refs": [{"sketch": sketch, "curve": "l"}], "with": {"name": "Along"}}));
    assert_eq!(made["method"], "construct.plane.along_path", "{made}");
}

/// References no method builds from, and a `with` key no method takes, are refused and leave the
/// design as it was.
#[test]
fn plane_axis_and_point_refuse_references_no_method_takes() {
    let mut s = part();
    let before = (*s.doc).clone();
    for (id, p) in [
        ("construct.plane", json!({"refs": [{"point": [0, 0, 0]}, {"point": [1, 0, 0]}]})),
        ("construct.plane", json!({"refs": [{"plane": "XY"}, {"plane": "XZ"}], "with": {"bogus": 1}})),
        ("construct.axis", json!({"refs": [{"vertex": [40, 30, 20]}]})),
        ("construct.point", json!({"refs": [{"plane": "XY"}]})),
        ("construct.plane", json!({"refs": []})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
        assert_eq!(*s.doc, before, "{id} {p}: a refusal changes nothing");
    }
}

/// #12022: a plane made of picks, made in a moved component, goes through its picks in the
/// world, whichever constructor makes it (Plane Through Axis and Point left its point unmapped).
#[test]
fn planes_made_of_picks_in_a_moved_component_go_through_their_world_picks() {
    let cases = [
        ("construct.plane.axis_point", json!({"axis":{"axis":"Mast"},"point":{"point":[60,5,7]},"name":"F"})),
        ("construct.plane.three_points", json!({"a":{"point":[50,0,0]},"b":{"point":[50,0,10]},"c":{"point":[60,5,7]},"name":"F"})),
    ];
    for (cmd, params) in cases {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
        run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,3]}));
        run(&mut s, "construct.axis.two_points", json!({"a":{"point":[50,0,0]},"b":{"point":[50,0,10]},"name":"Mast"}));
        run(&mut s, cmd, params);
        let pl = plane(&s, "F");
        for p in [Vec3::new(50.0, 0.0, 0.0), Vec3::new(50.0, 0.0, 10.0), Vec3::new(60.0, 5.0, 7.0)] {
            assert!(on_plane(&pl, p), "{cmd}: {p:?} on {pl:?}");
        }
    }
}

/// Snap points (#11228): a construction built from an edge's middle or a hole's centre keeps it
/// as a reference on that edge or face, so it follows the model.
#[test]
fn snapped_centres_and_middles_follow_the_model() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 15, -1], "radius": 4, "height": "h + 2 mm", "operation": "cut"}));
    let snap = |of: Value, kind: &str, at: [f64; 3]| json!({"type": "snap", "of": of, "kind": kind, "at": at});
    let top_front = json!({"type": "edge", "at": [10, 0, 20]});
    run(&mut s, "construct.point.vertex", json!({"point": snap(top_front, "middle", [20.0, 0.0, 20.0]), "name": "Mid"}));
    // The hole's wall: the centre of its top end, not its bottom one.
    let wall = json!({"type": "face", "at": [24, 15, 10]});
    run(&mut s, "construct.point.vertex", json!({"point": snap(wall, "centre", [20.0, 15.0, 20.0]), "name": "Top"}));
    let side = json!({"type": "edge", "at": [40, 5, 20]});
    run(&mut s, "construct.axis.two_points", json!({"a": snap(side, "middle", [40.0, 15.0, 20.0]), "b": {"vertex": [0, 0, 0]}, "name": "Diag"}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    assert!(near(point(&s, "Mid"), Vec3::new(20.0, 0.0, 50.0)), "{:?}", point(&s, "Mid"));
    assert!(near(point(&s, "Top"), Vec3::new(20.0, 15.0, 50.0)), "{:?}", point(&s, "Top"));
    let (o, d) = axis(&s, "Diag");
    assert!(on_line(o, d, Vec3::new(40.0, 15.0, 50.0)) && on_line(o, d, Vec3::ZERO), "{o:?} {d:?}");
    // A snap point of something with none of that kind is refused when it is built.
    let bad = s.execute("construct.point.vertex", &json!({"point": snap(json!({"type": "origin"}), "middle", [0.0, 0.0, 0.0])}));
    assert!(bad.is_err() || construction_points(&s).len() == 2, "{bad:?}");
}

/// #6959: a turn about a given `origin` carries the constructions built on the body about that
/// origin too, not about the world origin, so they stay on the body.
#[test]
fn construction_on_a_body_turned_about_an_origin_turns_about_it_too() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [5, 0, 10]}, "name": "PinAxis"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 20]}, "name": "PinTop"}));
    // A quarter turn about Y through the top centre (0, 0, 20): that centre stays put and the
    // axis lies along X at height 20. About the world origin the top would go to (20, 0, 0).
    run(&mut s, "solid.move", json!({"bodies": ["Pin"], "origin": [0, 0, 20], "axis": [0, 1, 0], "angle": "90 deg"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(near(point(&s, "PinTop"), Vec3::new(0.0, 0.0, 20.0)), "{:?}", point(&s, "PinTop"));
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::new(-20.0, 0.0, 20.0)), "{o:?} {d:?}");
}

/// Flat face snap points (#20677): picking the middle of an edge or the centre of a hole
/// while hovering the flat face builds construction geometry and follows the model.
#[test]
fn flat_face_edge_middle_and_hole_centre_snaps_follow_the_model() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 15, -1], "radius": 4, "height": "h + 2 mm", "operation": "cut"}));

    let snap = |of: Value, kind: &str, at: [f64; 3]| json!({"type": "snap", "of": of, "kind": kind, "at": at});
    // Top flat face of the box at Z=10
    let top_face = json!({"type": "face", "at": [5, 5, 10]});

    // 1. Hole centre snapped by picking from the flat top face:
    run(&mut s, "construct.point.vertex", json!({"point": snap(top_face.clone(), "centre", [20.0, 15.0, 10.0]), "name": "HoleCentre"}));

    // 2. Edge middle snapped by picking from the flat top face (front edge [0,0,10]-[40,0,10]):
    run(&mut s, "construct.point.vertex", json!({"point": snap(top_face.clone(), "middle", [20.0, 0.0, 10.0]), "name": "FaceEdgeMid"}));

    // 3. Plane offset through an edge middle snapped from a face (repro case from #20677):
    run(
        &mut s,
        "construct.plane.offset",
        json!({"base": "XY", "through": snap(top_face.clone(), "middle", [20.0, 0.0, 10.0]), "name": "OffsetPlane"}),
    );

    assert!(near(point(&s, "HoleCentre"), Vec3::new(20.0, 15.0, 10.0)), "{:?}", point(&s, "HoleCentre"));
    assert!(near(point(&s, "FaceEdgeMid"), Vec3::new(20.0, 0.0, 10.0)), "{:?}", point(&s, "FaceEdgeMid"));
    assert!(on_plane(&plane(&s, "OffsetPlane"), Vec3::new(20.0, 0.0, 10.0)));

    // Follows the model when parameters change:
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    assert!(near(point(&s, "HoleCentre"), Vec3::new(20.0, 15.0, 25.0)), "{:?}", point(&s, "HoleCentre"));
    assert!(near(point(&s, "FaceEdgeMid"), Vec3::new(20.0, 0.0, 25.0)), "{:?}", point(&s, "FaceEdgeMid"));
    assert!(on_plane(&plane(&s, "OffsetPlane"), Vec3::new(20.0, 0.0, 25.0)));
}

/// Snapping SnapAt::Centre on a spherical cap face returns the center of the sphere,
/// not the center of the circular boundary rim edge.
#[test]
fn spherical_cap_face_centre_snaps_to_sphere_centre_not_circular_rim_edge() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Sphere"}));
    // Cut off the bottom at Z < 6 with a box to create a spherical cap with a circular rim at Z = 6
    run(&mut s, "solid.box", json!({"corner": [-15, -15, -15], "length": 30, "width": 30, "height": 21, "operation": "cut"}));

    let snap = |of: Value, kind: &str, at: [f64; 3]| json!({"type": "snap", "of": of, "kind": kind, "at": at});
    let cap_face = json!({"type": "face", "at": [0, 0, 10]});

    // Centre snap on the spherical cap must resolve to the sphere's analytic centre (0, 0, 0),
    // NOT the rim edge circle centre (0, 0, 6).
    run(&mut s, "construct.point.vertex", json!({"point": snap(cap_face, "centre", [0.0, 0.0, 10.0]), "name": "SphereCentre"}));

    let pt = point(&s, "SphereCentre");
    assert!(near(pt, Vec3::new(0.0, 0.0, 0.0)), "expected sphere centre (0, 0, 0), got {:?}", pt);
    assert!((pt.z - 6.0).abs() > 1.0, "incorrectly snapped to rim circle centre (0, 0, 6)");
}

/// A sheet lofted with a tangent start: circles make one wall, squares four.
fn tangent_start_loft(circles: bool) -> Session {
    let mut s = Session::default();
    for (name, z, size) in [("A", 0, 4), ("B", 12, 8)] {
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        if circles {
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": size}));
        } else {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-size, -size], "p1": [size, size]}));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections = ["A", "B"].map(|sketch| json!({"sketch": sketch, "profiles": [0]}));
    run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "Sheet", "continuity": ["g1", "g0"]}));
    s
}

/// #22855: before #22436 this loft numbered its one wall (`F3:face:0`). Another number, or several
/// walls now, ask for the face again.
#[test]
fn plane_tangent_keeps_a_tangent_loft_wall_saved_by_number() {
    let saved = json!({"face": {"type": "face", "at": [4, 0, 0], "name": "F3:face:0"}, "name": "T"});
    let mut s = tangent_start_loft(true);
    run(&mut s, "construct.plane.tangent", saved.clone());
    let t = plane(&s, "T");
    // That wall faced into the loft: up it crossed with the circle's direction.
    assert!(on_plane(&t, Vec3::new(4.0, 0.0, 0.0)) && t.normal().dist(-Vec3::X) < 1e-6, "{t:?}");
    let other = json!({"face": {"type": "face", "at": [4, 0, 0], "name": "F3:face:1"}, "name": "U"});
    let refused = s.execute("construct.plane.tangent", &other).unwrap_err().to_string();
    assert!(refused.contains("`F3:face:1` no longer exists as it was picked; reselect it"), "{refused}");

    let mut s = tangent_start_loft(false);
    let refused = s.execute("construct.plane.tangent", &saved).unwrap_err().to_string();
    assert!(refused.contains("`F3:face:0` no longer exists as it was picked; reselect it"), "{refused}");
}

#[test]
fn an_axis_of_planes_a_hair_from_parallel_refuses_as_parallel() {
    let mut s = part();
    let b = json!({"plane": {"origin": [0, 0, 10], "normal": [0, 2e-9, 1]}});
    let error = s.execute("construct.axis.two_planes", &json!({"a": "XY", "b": b})).unwrap_err().to_string();
    assert!(error.contains("the planes are parallel"), "{error}");
}

/// Two planes a degree apart, facing one way, take the midplane of their normals, the one that
/// tends to their parallel midplane (not the difference of the normals, which is about -Y).
#[test]
fn a_midplane_of_planes_facing_one_way_follows_their_parallel_midplane() {
    let mut s = crate::session();
    let (sin, cos) = (1.0_f64.to_radians().det_sin(), 1.0_f64.to_radians().det_cos());
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": {"plane": {"origin": [0, 0, 10], "normal": [0, sin, cos]}}, "name": "M"}));
    let m = plane(&s, "M");
    let half = 0.5_f64.to_radians();
    assert!(parallel(m.normal(), Vec3::new(0.0, half.det_sin(), half.det_cos())), "{m:?}");
}

/// A plane turned about an axis turns its frame with it: a quarter turn about Y takes x to -Z and keeps y.
#[test]
fn a_plane_at_an_angle_keeps_turning_its_frame() {
    let mut s = crate::session();
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({"base": "XY", "axis": {"origin": [0, 0, 0], "dir": [0, 1, 0]}, "angle": "90 deg", "name": "Turned"}),
    );
    let t = plane(&s, "Turned");
    assert!(near(t.x, Vec3::new(0.0, 0.0, -1.0)) && near(t.y, Vec3::Y), "{t:?}");
}

/// A spline edge has no centre: the centre is refused as not circular, not fitted to its drawn points.
#[test]
fn the_centre_of_a_spline_edge_is_refused_not_fitted() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    let cubic = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 0], [20, 0], [30, 30]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Curve", "curves": [cubic], "distance": 10, "body_name": "Wall"}));
    // The bottom edge of the wall is the cubic itself (y = x³/900 at z = 0).
    let error =
        s.execute("construct.point.center", &json!({"of": {"edge": [15, 3.75, 0]}, "name": "C"})).expect_err("a spline has no centre").to_string();
    assert!(error.contains("the edge is not circular"), "{error}");
    assert!(construction_points(&s).iter().all(|p| p.1 != "C"));
}

/// #30164: Edit Feature can make an offset plane into a plane through three points. It stays the
/// same feature, so an offset plane and a sketch built on it follow it.
#[test]
fn an_offset_plane_redefined_through_three_points_keeps_what_is_built_on_it() {
    let mut s = part();
    let datum = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Datum"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.offset", json!({"base": "Datum", "offset": 10, "name": "Upper"}));
    run(&mut s, "sketch.create", json!({"plane": "Datum", "name": "Profile"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Datum", "command": "construct.plane.three_points", "params": {"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 20]}}}),
    );
    let f = s.doc.find_feature("Datum").unwrap();
    assert_eq!(f.id, datum, "the same feature");
    assert!(matches!(&f.kind, crate::doc::FeatureKind::ConstructionPlane { plane: crate::doc::PlaneRef::ThreePoints { .. } }), "{:?}", f.kind);
    assert!(on_plane(&plane(&s, "Datum"), Vec3::new(10.0, 10.0, 20.0)), "{:?}", plane(&s, "Datum"));
    assert!(on_plane(&plane(&s, "Upper"), Vec3::new(10.0, 10.0, 30.0)), "the offset plane follows: {:?}", plane(&s, "Upper"));
    assert!(s.doc.find_feature("Profile").is_some(), "the sketch stays");
}

/// #30164: Edit Feature can make an axis through two points into the axis where two planes meet.
/// It stays the same feature, so the plane square to it follows it.
#[test]
fn an_axis_redefined_where_two_planes_meet_keeps_what_is_built_on_it() {
    let mut s = part();
    let spine = run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 20]}, "name": "Spine"}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Spine"}, "point": {"point": [10, 0, 5]}, "name": "Ward"}));
    run(&mut s, "timeline.redefine", json!({"feature": "Spine", "command": "construct.axis.two_planes", "params": {"a": "XY", "b": "XZ"}}));
    let f = s.doc.find_feature("Spine").unwrap();
    assert_eq!(f.id, spine, "the same feature");
    assert!(
        matches!(&f.kind, crate::doc::FeatureKind::ConstructionAxis { def: solidcraft_doc::construct::AxisDef::TwoPlanes { .. }, .. }),
        "{:?}",
        f.kind
    );
    assert!(parallel(axis(&s, "Spine").1, Vec3::new(1.0, 0.0, 0.0)), "{:?}", axis(&s, "Spine"));
    let ward = plane(&s, "Ward");
    assert!(parallel(ward.normal(), Vec3::new(1.0, 0.0, 0.0)), "the plane square to it follows: {ward:?}");
    assert!(on_plane(&ward, Vec3::new(10.0, 7.0, 3.0)), "{ward:?}");
}

/// #30164: Edit Feature can make a point at a vertex into the point where three planes meet. It
/// stays the same feature, so the axis through it follows it.
#[test]
fn a_point_redefined_where_three_planes_meet_keeps_what_is_built_on_it() {
    let mut s = part();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Lid"}));
    let pin = run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [40, 30, 20]}, "name": "Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "Pin"}, "b": {"point": [40, 30, 0]}, "name": "Brace"}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Pin", "command": "construct.point.three_planes", "params": {"a": "Lid", "b": "XZ", "c": "YZ"}}),
    );
    let f = s.doc.find_feature("Pin").unwrap();
    assert_eq!(f.id, pin, "the same feature");
    assert!(
        matches!(&f.kind, crate::doc::FeatureKind::ConstructionPoint { def: solidcraft_doc::construct::PointDef::ThreePlanes { .. } }),
        "{:?}",
        f.kind
    );
    assert!(near(point(&s, "Pin"), Vec3::new(0.0, 0.0, 20.0)), "{:?}", point(&s, "Pin"));
    let (origin, dir) = axis(&s, "Brace");
    for p in [Vec3::new(0.0, 0.0, 20.0), Vec3::new(40.0, 30.0, 0.0)] {
        assert!((p - origin).cross(dir).len() / dir.len() < 1e-3, "the axis through it follows: {origin:?} {dir:?}");
    }
}

/// #9015: a plane's offset or origin like `1 - w` reads the bare 1 in the design's unit, as a
/// box's corner or an extrude's distance does. In an inch design with `w` at 0.2 in, `1 - w` is
/// 0.8 in (20.32 mm), where it was 1 mm less 5.08 mm (-4.08 mm).
#[test]
fn a_planes_offset_or_origin_beside_a_parameter_is_in_the_designs_unit() {
    let inch = || {
        let mut s = crate::session();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
        s
    };
    let mut s = inch();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "1 - w", "name": "Shelf"}));
    let z = plane(&s, "Shelf").origin.z;
    assert!((z - 20.32).abs() < 1e-9, "the offset plane is at z {z}");
    // A sketch on XY offset by `1 - w`, and one on an explicit plane whose origin is at that height.
    for plane in [json!({"plane": "XY", "offset": "1 - w"}), json!({"plane": {"origin": [0, 0, "1 - w"], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})] {
        let mut s = inch();
        run(&mut s, "sketch.create", plane.clone());
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 1}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let low = m["bodies"][0]["bbox"]["min"][2].as_f64().unwrap_or(f64::NAN);
        assert!((low - 20.32).abs() < 1e-6, "{plane}: the sketch's block starts at z {low}");
    }
}

/// #31221: a sketch on a box's top offset by `1 - w` in an inch design (`w` at 0.2 in): its face
/// attachment status gives the plane where the sketch is built, 0.8 in (20.32 mm) above the top,
/// not at the millimetre reading (-4.08 mm).
#[test]
fn a_sketch_on_a_face_offset_beside_a_parameter_reports_its_plane_in_the_designs_unit() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 1}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let corner = |i: usize, end: &str| m["bodies"][0]["bbox"][end][i].as_f64().unwrap_or(f64::NAN);
    let top = corner(2, "max");
    let at = [(corner(0, "min") + corner(0, "max")) / 2.0, (corner(1, "min") + corner(1, "max")) / 2.0, top];
    let id = run(&mut s, "sketch.create", json!({"plane": {"face": at}, "offset": "1 - w", "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let solidcraft_doc::FaceAttachmentStatus::Healthy { plane, .. } = s.placed_document().sketch_face_attachment(id, &s.model) else {
        panic!("the sketch stays on the box's top")
    };
    let above = plane.origin.z - top;
    assert!((above - 20.32).abs() < 1e-6, "the attachment's plane is {above} mm above the top");
}

/// #31221: `plane-offset-beside-parameter-0.62.0.sc`, saved by 0.62.0: an inch design with `w` at
/// 0.2 in, a plane Shelf on XY offset by `1 - w`, and a 10 mm square sketched on XY offset by
/// `1 - w`, extruded 1 in as Block. 0.62.0 read the bare 1 in millimetres: Shelf and Block's
/// bottom at z -4.08 mm. A window shows that model at once and rebuilds the design beside itself.
/// The rebuild must not keep that build's Shelf and sketch (their kernel results are numbered as
/// this build's): it builds them at the inch reading (20.32 mm), so Block came out differently,
/// the saved Block is kept and the open says so; Undo shows the rebuilt one. A script's open,
/// which rebuilds first, says the same.
#[test]
fn an_inch_design_saved_by_0_62_with_a_plane_offset_beside_a_parameter_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plane-offset-beside-parameter-0.62.0.sc");
    let low = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Block"]}))["bodies"][0]["bbox"]["min"][2].as_f64().unwrap_or(f64::NAN);
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let shown = low(&mut s);
    assert!((shown + 4.08).abs() < 1e-6, "shown as saved at once: bottom at z {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block") && said.contains("came out differently") && said.contains("Undo"), "{said}");
    let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Shelf", "Sketch1", "Extrude1", "Remove Block", "Block Saved Model"], "{said}");
    let z = plane(&s, "Shelf").origin.z;
    assert!((z - 20.32).abs() < 1e-9, "Shelf is rebuilt at the inch reading: z {z}");
    let kept = low(&mut s);
    assert!((kept + 4.08).abs() < 1e-6, "Block as saved: bottom at z {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.len(), 3);
    let rebuilt = low(&mut s);
    assert!((rebuilt - 20.32).abs() < 1e-6, "Block as rebuilt: bottom at z {rebuilt}");

    let mut scripted = crate::session();
    let reply = run(&mut scripted, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(reply["warnings"].to_string().contains("came out differently"), "{reply}");
    assert!((plane(&scripted, "Shelf").origin.z - 20.32).abs() < 1e-9);
}

/// #34710: `scale-about-cap-face-before-34710.sc`, saved with its model by a build of main from
/// before the change (da0f968e064). `Stock` is read from STEP (no make-family result before the
/// Scale): a cylinder of radius 10 from z = 0 to 5 with a through bore of radius 2 at x = 3,
/// scaled by 10 about a pick on its top cap. That build took the cap's centre from its mesh; the
/// cap's area centroid is x = -(4 pi * 3) / (96 pi) = -0.125, z = 5, so the scaled body runs from
/// x = -0.125 + 10 * (-10 + 0.125) = -98.875 to 101.125 and from z = -45 to 5. Only the salt in the
/// Scale's fingerprint has it evaluated again: the design is shown as saved at first, the rebuild
/// beside the window says `Stock` came out differently, and Undo shows it rebuilt there.
#[test]
fn a_scale_about_a_flat_face_saved_with_its_mesh_centre_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/scale-about-cap-face-before-34710.sc");
    let bounds = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Stock"]}));
        let at = |end: &str, i: usize| m["bodies"][0]["bbox"][end][i].as_f64().unwrap_or(f64::NAN);
        [at("min", 0), at("max", 0), at("min", 2), at("max", 2)]
    };
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = bounds(&mut opened);
    assert!((saved[0] + 98.875).abs() > 1e-3, "shown as saved at first, scaled about the mesh's centre: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Stock came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((bounds(&mut opened)[0] - saved[0]).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = bounds(&mut opened);
    for (got, want) in rebuilt.into_iter().zip([-98.875, 101.125, -45.0, 5.0]) {
        assert!((got - want).abs() < 1e-6, "rebuilt about the cap's area centroid: {rebuilt:?}");
    }
}

/// A pick 0.01 mm below the rim is on the seam, whose endpoints are z=0 and z=20.
#[test]
fn seam_near_rim_keeps_its_path_and_straight_axis() {
    let mut s = crate::session_new(solidcraft_doc::Document::default());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    let pick = json!({"edge": [10, 0, 19.99]});
    run(&mut s, "construct.point.along_path", json!({"path": pick, "t": 0.5, "name": "Middle"}));
    run(&mut s, "construct.axis.edge", json!({"edge": pick, "name": "Seam"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": pick, "angle": "10 deg", "name": "Hinge"}));
    let check = |s: &Session| {
        // Half the straight seam's length gives (10,0,10), not a point on either rim.
        assert!(near(point(s, "Middle"), Vec3::new(10.0, 0.0, 10.0)));
        let (origin, dir) = axis(s, "Seam");
        assert!(parallel(dir, Vec3::Z));
        assert!(on_line(origin, dir, Vec3::new(10.0, 0.0, 0.0)));
        let hinge = plane(s, "Hinge");
        assert!(on_plane(&hinge, Vec3::new(10.0, 0.0, 0.0)));
        assert!(on_plane(&hinge, Vec3::new(10.0, 0.0, 20.0)));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    };
    check(&s);
    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    cold.model.no_cache = true;
    cold.refresh();
    check(&cold);
}

#[test]
fn recovered_half_rim_centre_follows_its_moved_body() {
    let mut s = crate::session_new(solidcraft_doc::Document::default());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [10, 0, 20]}, "name": "Centre"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let centre = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Centre").unwrap();
    let old = centre["def"]["of"]["name"].as_str().unwrap().replace(":side:c1", ":side:c1#2");
    centre["def"]["of"]["name"] = json!(old);
    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    cold.model.no_cache = true;
    cold.refresh();
    assert!(near(point(&cold, "Centre"), Vec3::new(0.0, 0.0, 20.0)));
    let body = cold.model.state().bodies[0].name.clone();
    run(&mut cold, "solid.move", json!({"bodies": [body], "translate": [30, 0, 0]}));
    // Translation adds (30,0,0) to the recovered circle's centre (0,0,20).
    assert!(near(point(&cold, "Centre"), Vec3::new(30.0, 0.0, 20.0)));
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&cold.doc.to_json()).unwrap());
    reopened.refresh();
    assert!(near(point(&reopened, "Centre"), Vec3::new(30.0, 0.0, 20.0)));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
}

/// #30164: Reverse normal turns a construction plane over where it is, and what is built on it
/// follows: a sketch on it faces the other way and an offset plane from it goes to the other side.
/// Turning it back through Edit Feature puts everything back, and the plane stays the same feature.
#[test]
fn a_reversed_plane_turns_over_the_sketches_and_offset_planes_built_on_it() {
    let mut s = part();
    let datum =
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Datum", "reverse": true}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.offset", json!({"base": "Datum", "offset": 10, "name": "Upper"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "Datum", "name": "Profile"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let sketch_normal = |s: &Session| s.world_state().unwrap().sketch(sketch).map(|r| r.plane.normal()).unwrap();
    // Reversed: XY's normal +Z turned to -Z, in the same place; 10 along -Z from z = 5 is z = -5.
    let pl = plane(&s, "Datum");
    assert!(near(pl.normal(), -Vec3::Z) && on_plane(&pl, Vec3::new(3.0, 4.0, 5.0)), "{pl:?}");
    assert!(near(sketch_normal(&s), -Vec3::Z), "the sketch turns over with it");
    assert!(on_plane(&plane(&s, "Upper"), Vec3::new(1.0, 2.0, -5.0)), "{:?}", plane(&s, "Upper"));
    assert!(matches!(
        &s.doc.feature(datum).unwrap().kind,
        crate::doc::FeatureKind::ConstructionPlane { plane: crate::doc::PlaneRef::Flipped { about_y: false, .. } }
    ));
    // Edit Feature with Reverse normal off: as made without it.
    run(&mut s, "timeline.redefine", json!({"feature": "Datum", "command": "construct.plane.offset", "params": {"base": "XY", "offset": 5}}));
    let f = s.doc.find_feature("Datum").unwrap();
    assert_eq!(f.id, datum, "the same feature");
    assert!(matches!(&f.kind, crate::doc::FeatureKind::ConstructionPlane { plane: crate::doc::PlaneRef::Offset { .. } }), "{:?}", f.kind);
    assert!(near(plane(&s, "Datum").normal(), Vec3::Z));
    assert!(near(sketch_normal(&s), Vec3::Z));
    assert!(on_plane(&plane(&s, "Upper"), Vec3::new(1.0, 2.0, 15.0)), "{:?}", plane(&s, "Upper"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #30164: a reversed plane keeps Reverse normal when Edit Feature makes it another kind of plane
/// (its Type row), and when the design is saved and opened again.
#[test]
fn a_reversed_plane_stays_reversed_through_a_new_method_and_reopening() {
    let mut s = part();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Datum", "reverse": true}));
    let corners = json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 20]}, "reverse": true});
    run(&mut s, "timeline.redefine", json!({"feature": "Datum", "command": "construct.plane.three_points", "params": corners}));
    let mut plain = corners.clone();
    plain["reverse"] = json!(false);
    plain["name"] = json!("Plain");
    run(&mut s, "construct.plane.three_points", plain);
    // Through three corners of the top, facing the other way from the same plane made plainly.
    let pl = plane(&s, "Datum");
    assert!(near(pl.normal(), -plane(&s, "Plain").normal()) && parallel(pl.normal(), Vec3::Z), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(10.0, 10.0, 20.0)), "{pl:?}");
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    assert_eq!(plane(&reopened, "Datum"), pl);
}

/// #30164: Reverse direction points a construction axis the other way, and what turns about it
/// follows: a plane at an angle about it turns the other way, as do the copies of a circular
/// pattern of less than a whole turn. Off again through Edit Feature, they come back.
#[test]
fn a_reversed_axis_turns_planes_at_an_angle_and_circular_patterns_the_other_way() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [40, 0, 0], "body_name": "Cube"}));
    let up = json!({"a": {"point": [30, 0, 0]}, "b": {"point": [30, 0, 10]}});
    let mut reversed = up.clone();
    reversed["reverse"] = json!(true);
    reversed["name"] = json!("Hinge");
    let hinge = run(&mut s, "construct.axis.two_points", reversed)["feature"].as_u64().unwrap();
    assert!(near(axis(&s, "Hinge").1.normalized().unwrap(), -Vec3::Z), "{:?}", axis(&s, "Hinge"));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Hinge", "angle": "30 deg", "name": "Leaf"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cube"], "axis": "Hinge", "count": 2, "angle": "90 deg"}));
    // The copy of the cube a quarter turn about x = 30 (the cube is 10…12 from the axis along x).
    let copy_y = |s: &Session| {
        let st = s.model.state();
        let boxes: Vec<_> = st.bodies.iter().filter_map(|mb| solidcraft_kernel::measure(&mb.body).ok()).map(|m| m.bbox).collect();
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        boxes.iter().map(|b| (b.min.y + b.max.y) / 2.0).find(|y| y.abs() > 5.0).unwrap()
    };
    let (leaf, y) = (plane(&s, "Leaf").normal(), copy_y(&s));
    run(&mut s, "timeline.redefine", json!({"feature": "Hinge", "command": "construct.axis.two_points", "params": up}));
    assert_eq!(s.doc.find_feature("Hinge").unwrap().id, hinge, "the same feature");
    assert!(near(axis(&s, "Hinge").1.normalized().unwrap(), Vec3::Z));
    // A turn about -Z is the opposite turn about +Z: XZ's normal and the copy swing to the other
    // side of where they start (the normal along -Y, the cube on the x axis).
    let (leaf_up, y_up) = (plane(&s, "Leaf").normal(), copy_y(&s));
    assert!((leaf.x + leaf_up.x).abs() < 1e-9 && (leaf.y - leaf_up.y).abs() < 1e-9 && leaf.x.abs() > 0.1, "{leaf:?} vs {leaf_up:?}");
    assert!((y + y_up).abs() < 1e-6 && (y.abs() - 11.0).abs() < 1e-6, "{y} vs {y_up}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #30164: `reverse` is true or false; anything else is refused and leaves the design as it was.
#[test]
fn reverse_must_be_true_or_false() {
    let mut s = part();
    let before = (*s.doc).clone();
    for (command, params) in [
        ("construct.plane.offset", json!({"base": "XY", "offset": 5, "reverse": "yes"})),
        ("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "reverse": 1})),
    ] {
        assert!(s.execute(command, &params).is_err(), "{command} {params}");
        assert_eq!(*s.doc, before);
    }
}

/// #26900: Pattern on Path copies construction planes and points, as Fusion's Construction Geometry
/// object type does. Each copy is construction geometry of its own, named after its source and
/// instance ("T (2)"), that a sketch can stand on; the copies and what stands on them follow the
/// pattern when its spacing changes.
#[test]
fn pattern_on_path_copies_construction_geometry_that_can_be_sketched_on() {
    let mut s = Session::default();
    let quarter = std::f64::consts::PI * 5.0;
    run(&mut s, "parameters.add", json!({"name": "step", "expression": format!("{quarter} mm")}));
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "body_name": "Post"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [10, 0, 20]}, "name": "T"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [10, 0, 30]}, "name": "P"}));
    for source in ["T", "P"] {
        let params =
            json!({"features": [source], "path_body": "Post", "path_edges": [[0, 10, 40]], "count": 4, "spacing": "step", "orientation": "path"});
        run(&mut s, "solid.pattern.path", params);
    }
    let round = |p: Vec3, z: f64| ((p.x * p.x + p.y * p.y).sqrt() - 10.0).abs() < 1e-6 && (p.z - z).abs() < 1e-6;
    let mut seen = vec![plane(&s, "T").origin];
    for k in 2..=4 {
        let (t, p) = (plane(&s, &format!("T ({k})")), point(&s, &format!("P ({k})")));
        assert!(round(t.origin, 20.0) && parallel(t.normal(), Vec3::new(t.origin.x, t.origin.y, 0.0)), "T ({k}) touches the side: {t:?}");
        assert!(round(p, 30.0), "P ({k}) is on the side: {p:?}");
        assert!(seen.iter().all(|q| q.dist(t.origin) > 1.0), "T ({k}) is a copy of its own: {t:?}");
        seen.push(t.origin);
    }
    assert!(near(plane(&s, "T").origin, Vec3::new(10.0, 0.0, 20.0)), "the source stays");
    let sk = run(&mut s, "sketch.create", json!({"plane": "T (2)"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let on = |s: &Session| s.world_state().unwrap().sketch(sk).unwrap().plane.origin;
    let was = plane(&s, "T (2)").origin;
    assert!(near(on(&s), was), "the sketch stands on the copy: {:?}", on(&s));
    run(&mut s, "parameters.change", json!({"name": "step", "expression": format!("{} mm", quarter / 2.0)}));
    let now = plane(&s, "T (2)").origin;
    assert!(now.dist(was) > 1.0 && round(now, 20.0), "the copy follows the spacing: {now:?}");
    assert!(near(on(&s), now), "the sketch follows the copy: {:?}", on(&s));
    // A copy keeps its id while the count changes round it, so what stands on it stays.
    let count = |s: &mut Session, n: u32| {
        let pattern = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { .. })).unwrap().id;
        let params =
            json!({"features": ["T"], "path_body": "Post", "path_edges": [[0, 10, 40]], "count": n, "spacing": "step", "orientation": "path"});
        run(s, "timeline.redefine", json!({"feature": pattern, "command": "solid.pattern.path", "params": params}));
    };
    count(&mut s, 2);
    assert!(construction_planes(&s).iter().all(|p| p.1 != "T (3)"), "two instances leave no third copy");
    count(&mut s, 4);
    assert!(near(on(&s), plane(&s, "T (2)").origin), "the sketch is still on the copy");
    // What stands on a copy depends on its pattern.
    let pattern = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Pattern { .. })).unwrap().id;
    assert!(s.doc.feature(sk).unwrap().kind.referenced_features().contains(&pattern));
}

/// #26900: copies of construction geometry in a moved component are where the component is, as
/// their source is, and a sketch of the component on a copy is there too.
#[test]
fn a_pattern_of_construction_geometry_in_a_moved_component_is_where_the_component_is() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "base": [100, 0, 0], "body_name": "Post"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [110, 0, 20]}, "name": "T"}));
    // An eighth of the way round: the copy faces x and y both, so it is only where it is shown
    // when the part's move is taken into account.
    let quarter = std::f64::consts::PI * 2.5;
    run(
        &mut s,
        "solid.pattern.path",
        json!({"features": ["T"], "path_body": "Post", "path_edges": [[100, 10, 40]], "count": 2, "spacing": quarter, "orientation": "path"}),
    );
    let copy = plane(&s, "T (2)").origin;
    assert!((Vec3::new(copy.x - 100.0, copy.y, 0.0).len() - 10.0).abs() < 1e-6 && copy.dist(plane(&s, "T").origin) > 1.0, "{copy:?}");
    let sk = run(&mut s, "sketch.create", json!({"plane": "T (2)"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let at = s.world_state().unwrap().sketch(sk).unwrap().plane.origin;
    assert!(near(at, copy), "the sketch is on the copy where it is shown: {at:?} against {copy:?}");
    // Read from the root, the copy is where its component puts it too.
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 40, "corner": [80, -30, 0], "body_name": "Block"}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": "T (2)"}));
    let pieces = s.world_state().unwrap().bodies.iter().filter(|b| b.name.starts_with("Block")).count();
    assert_eq!(pieces, 2, "the split cuts on the copy where it is shown");
}

/// #26900: construction geometry is copied on its own. A pattern of it and of a solid feature, or
/// one asked to join its copies, is refused and adds nothing.
#[test]
fn a_pattern_of_construction_geometry_takes_nothing_else() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "body_name": "Post"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [10, 0, 20]}, "name": "T"}));
    let path = json!({"path_body": "Post", "path_edges": [[0, 10, 40]], "count": 3, "spacing": 10});
    let count = s.doc.features.len();
    for (extra, want) in [
        (json!({"features": ["T", "Cylinder1"]}), "copies one construction plane, axis or point on its own"),
        (json!({"features": ["T", "T"]}), "copies one construction plane, axis or point on its own"),
        (json!({"features": ["T"], "join": true}), "`join` is for bodies"),
        (json!({"features": ["T"], "count": 5000, "spacing": 0.001}), "at most 4094 copies"),
    ] {
        let mut params = path.clone();
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let e = s.execute("solid.pattern.path", &params).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(want), "{want}: {e}");
    }
    assert_eq!(s.doc.features.len(), count, "nothing is added");
}

/// #26900: a circular pattern copies construction geometry too, about its axis.
#[test]
fn a_circular_pattern_copies_a_construction_point_round_its_axis() {
    let mut s = Session::default();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [10, 0, 5]}, "name": "P"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["P"], "axis": "Z", "count": 3, "angle": "360 deg"}));
    let (c, d) = (120.0_f64.to_radians().det_cos() * 10.0, 120.0_f64.to_radians().det_sin() * 10.0);
    assert!(
        near(point(&s, "P (2)"), Vec3::new(c, d, 5.0)) && near(point(&s, "P (3)"), Vec3::new(c, -d, 5.0)),
        "{:?} {:?}",
        point(&s, "P (2)"),
        point(&s, "P (3)")
    );
}

/// From the root, a copy in a part is found by its name in any letter case, as a construction
/// plane there is (#11258, #26900).
#[test]
fn a_copy_in_a_part_is_found_by_name_from_the_root() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "body_name": "Post"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [10, 0, 20]}, "name": "T"}));
    let quarter = std::f64::consts::PI * 5.0;
    run(
        &mut s,
        "solid.pattern.path",
        json!({"features": ["T"], "path_body": "Post", "path_edges": [[0, 10, 40]], "count": 2, "spacing": quarter, "orientation": "path"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "t (2)"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let at = s.world_state().unwrap().sketch(sk).unwrap().plane.origin;
    assert!(near(at, plane(&s, "T (2)").origin), "{at:?}");
}

/// A copy of a reversed axis (#30164) turns a revolve the way its source does (#26900).
#[test]
fn a_revolve_about_a_copy_of_a_reversed_axis_turns_as_about_the_axis() {
    let mut s = Session::default();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 30, 0]}, "reverse": true, "name": "A"}));
    // Round the axis's own line, so the copy lies on the axis, the same way.
    run(&mut s, "solid.pattern.circular", json!({"features": ["A"], "axis": "Y", "count": 2, "angle": "360 deg"}));
    let sketch = run(&mut s, "sketch.create", json!({"name": "Profile", "plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [4, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    for convention in ["sketch_normal", "legacy_axis_start"] {
        for direction in ["positive", "symmetric"] {
            let mut bounds = Vec::new();
            for axis in ["A", "A (2)"] {
                let body = format!("{axis} {convention} {direction}");
                let params = json!({"sketch": sketch, "axis": axis, "angle": "90 deg", "direction": direction, "convention": convention, "operation": "new", "profiles": [0], "body_name": body});
                run(&mut s, "solid.revolve", params);
                let state = s.model.state();
                let b = state.bodies.iter().find(|b| b.name == body).unwrap();
                bounds.push(b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().bounds());
            }
            let same = (bounds[0].min - bounds[1].min).len() < 1e-6 && (bounds[0].max - bounds[1].max).len() < 1e-6;
            assert!(same, "{convention} {direction}: {bounds:?}");
        }
    }
}

/// A saved id past the range feature ids take is refused, not read as a pattern's copy (#26900).
#[test]
fn a_saved_id_past_the_feature_ids_range_is_refused() {
    fn set_id(v: &mut Value, name: &str, id: u64) -> bool {
        match v {
            Value::Object(o) if o.get("name").and_then(Value::as_str) == Some(name) && o.contains_key("id") => {
                o.insert("id".into(), json!(id));
                true
            }
            Value::Object(o) => o.values_mut().any(|x| set_id(x, name, id)),
            Value::Array(a) => a.iter_mut().any(|x| set_id(x, name, id)),
            _ => false,
        }
    }
    let mut s = Session::default();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [1, 0, 0]}, "name": "P"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(set_id(&mut saved, "P", (1 << 52) | (1 << 24) | 2));
    let e = solidcraft_doc::Document::from_json(&saved.to_string()).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("damaged design"), "{e}");
}

/// To Object, a rectangular pattern measures a construction from where it sits (#26900).
#[test]
fn a_rectangular_pattern_to_an_object_copies_construction_geometry() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [0, 0, 0]}, "name": "P"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 10, "name": "W"}));
    for source in ["P", "W"] {
        let params = json!({"features": [source], "dir1": [1, 0, 0], "count1": 3, "reference1": {"face": [40, 10, 5]}});
        run(&mut s, "solid.pattern.rectangular", params);
    }
    assert!(near(point(&s, "P (2)"), Vec3::new(20.0, 0.0, 0.0)) && near(point(&s, "P (3)"), Vec3::new(40.0, 0.0, 0.0)));
    assert!((plane(&s, "W (2)").origin.x - 25.0).abs() < 1e-6 && (plane(&s, "W (3)").origin.x - 40.0).abs() < 1e-6);
}

/// Body options a pattern was saved with are refused once an edit makes it copy a construction
/// (#26900), as a new pattern of one refuses them.
#[test]
fn a_pattern_edited_onto_a_construction_refuses_its_body_options() {
    for (option, value, why) in [
        ("join", json!(true), "`join` is for bodies"),
        ("body_name_template", json!("Copy {i}"), "`body_name_template` is for bodies"),
        // The edit finds no copies of a body to leave out.
        ("skip", json!([2]), "W cannot be patterned"),
    ] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "W"}));
        run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "body_name": "Post"}));
        let mut params = json!({"features": ["Cylinder1"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15, "name": "Row"});
        params[option] = value;
        run(&mut s, "solid.pattern.rectangular", params);
        let edited = s.execute("timeline.edit", &json!({"feature": "Row", "set": {"features": ["W"]}}));
        let row = s.doc.find_feature("Row").unwrap().id;
        let built = s.model.results.iter().find(|r| r.id == row).and_then(|r| r.error.clone());
        let e = edited.err().map(|e| e.to_string()).or(built).unwrap_or_default();
        assert!(e.contains(why), "{option}: {e}");
    }
}

/// A copy of the active component comes before another component's plane of its name, as a
/// construction plane does (#11258, #26900); a name two patterns' copies share asks for an id.
#[test]
fn a_copys_name_is_looked_up_together_with_the_planes() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 50, "name": "W (2)"}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "W"}));
    let row = json!({"features": ["W"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 10});
    let first = run(&mut s, "solid.pattern.rectangular", row.clone())["feature"].as_u64().unwrap();
    let sketch_on = |s: &mut Session, plane: Value| {
        let sk = run(s, "sketch.create", json!({"plane": plane}))["sketch"].as_u64().unwrap();
        run(s, "sketch.finish", json!({}));
        s.doc.feature(sk).unwrap().kind.referenced_features()
    };
    assert!(sketch_on(&mut s, json!("W (2)")).contains(&first), "the part's own copy, not the design's plane");
    let second = run(&mut s, "solid.pattern.rectangular", row)["feature"].as_u64().unwrap();
    let e = s.execute("sketch.create", &json!({"plane": "W (2)"})).unwrap_err().to_string();
    let id =
        s.model.state().construct.iter().find(|c| solidcraft_doc::construct::made_by(c.feature) == second && c.feature != second).unwrap().feature;
    assert!(e.contains(&id.to_string()), "the ids to give: {e}");
    assert!(sketch_on(&mut s, json!(id.to_string())).contains(&second));
}

/// Hiding a part hides the construction copies in it (#26900).
#[test]
fn hiding_a_component_hides_its_construction_copies() {
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "W"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["W"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let shown = |s: &Session| construction_planes(s).iter().map(|(id, name, _)| s.construct_visible(*id, name)).collect::<Vec<_>>();
    assert_eq!(shown(&s), [true, true]);
    run(&mut s, "browser.visibility", json!({"visible": false, "paths": [[part]]}));
    assert_eq!(shown(&s), [false, false]);
}

/// A pasted pattern and the sketch on its copy go together: the pasted sketch is on the pasted
/// pattern's copy (#26900).
#[test]
fn a_pasted_sketch_is_on_the_pasted_patterns_copy() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "W"}));
    let row = run(&mut s, "solid.pattern.rectangular", json!({"features": ["W"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 10}))["feature"]
        .as_u64()
        .unwrap();
    let sk = run(&mut s, "sketch.create", json!({"plane": "W (2)"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let w = s.doc.find_feature("W").unwrap().id;
    run(&mut s, "timeline.copy", json!({"features": [w, row, sk]}));
    run(&mut s, "timeline.paste", json!({}));
    let last = |sketch: bool| s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. }) == sketch).unwrap();
    let (pattern, sketch) = (last(false), last(true));
    assert!(pattern.id != row && sketch.id != sk && matches!(pattern.kind, solidcraft_doc::FeatureKind::Pattern { .. }));
    assert_eq!(sketch.kind.referenced_features(), [pattern.id]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// The ids past the feature ids are a pattern's copies': a design that used the last one takes no
/// more features, components or occurrences, and opens again (#26900).
#[test]
fn no_new_id_goes_past_the_feature_ids_range() {
    let mut s = Session::default();
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [1, 0, 0]}, "name": "P"}));
    let mut doc = (*s.doc).clone();
    let mut last = doc.find_feature("P").unwrap().clone();
    (last.id, last.name) = (solidcraft_doc::MAX_FEATURE_ID, "Last".into());
    doc.insert_feature(last, Vec::new()).unwrap();
    assert!(doc.allocate_model_id().is_err() && doc.add_component(Some("Part"), 0).is_err());
    assert!(solidcraft_doc::Document::from_json(&doc.to_json()).is_ok());
}

/// A section follows a pattern's copy of a construction plane, and an inertia is read about a copy
/// of an axis, as of any other (#26900).
#[test]
fn a_section_and_an_inertia_take_a_patterns_copy() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "step", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "W"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["W"], "dir1": [0, 0, 1], "count1": 2, "spacing1": "step"}));
    run(&mut s, "inspect.section", json!({"plane": "W (2)", "follow": true, "save": "Cut"}));
    let cut = |s: &Session| s.doc.saved_sections[0].planes[0].clone();
    assert!((cut(&s).origin.z - 15.0).abs() < 1e-9, "{:?}", cut(&s));
    assert_eq!(s.section_support_label(&cut(&s).attachment.unwrap().support), "W (2)");
    run(&mut s, "parameters.change", json!({"name": "step", "expression": "12 mm"}));
    assert!((cut(&s).origin.z - 17.0).abs() < 1e-9, "the section follows the copy: {:?}", cut(&s));

    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "A"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["A"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 7}));
    let mut about =
        |axis: Value| run(&mut s, "component.properties", json!({"component": "root", "about": {"axis": axis}}))["total"]["inertia_about"].clone();
    let (copy, line) = (about(json!("A (2)")), about(json!({"origin": [7, 0, 0], "dir": [0, 0, 1]})));
    let moment = |v: &Value| v["moment_g_mm2"].as_f64().unwrap();
    assert!((moment(&copy) - moment(&line)).abs() < 1e-6 * moment(&line), "{copy} against {line}");
}

/// A pasted revolve whose axis is kept as a pattern's copy turns about the pasted pattern's copy
/// (#26900).
#[test]
fn a_pasted_revolve_turns_about_the_pasted_patterns_copy() {
    use solidcraft_doc::{AxisRef, construct::GeoRef};
    let mut s = Session::default();
    let axis =
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 30, 0]}, "name": "A"}))["feature"].clone();
    let row = run(&mut s, "solid.pattern.rectangular", json!({"features": ["A"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 5}))["feature"].clone();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [4, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let turn =
        run(&mut s, "solid.revolve", json!({"sketch": sketch, "axis": "A (2)", "angle": "90 deg", "operation": "new", "profiles": [0]}))["feature"]
            .clone();
    let copy = s.model.state().construct.iter().find(|c| c.name == "A (2)").unwrap().feature;
    s.doc_mut().feature_mut(turn.as_u64().unwrap()).unwrap().kind.set_turning_axis(AxisRef::Model { geo: GeoRef::Axis { feature: copy.into() } });
    s.refresh();
    run(&mut s, "timeline.copy", json!({"features": [axis, row, sketch, turn]}));
    run(&mut s, "timeline.paste", json!({"translate": [0, 0, 50]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let last = |keep: fn(&solidcraft_doc::FeatureKind) -> bool| s.doc.features.iter().rev().find(|f| keep(&f.kind)).unwrap();
    let pasted = last(|k| matches!(k, solidcraft_doc::FeatureKind::Pattern { .. })).id;
    let Some(AxisRef::Model { geo: GeoRef::Axis { feature } }) = last(|k| k.turning_axis().is_some()).kind.turning_axis() else { panic!("no axis") };
    assert!(json!(pasted) != row, "the pattern was pasted");
    assert_eq!(solidcraft_doc::construct::made_by(feature.0), pasted);
}

/// A scan of a bumpy 10 mm square 5 mm up (its corners 0.1 mm off by turns), in an XYZ file, with
/// `extra` lines before them, and a stray point far off.
fn square_scan(dir: &std::path::Path, extra: &str) -> String {
    let path = dir.join("Scan.xyz");
    std::fs::write(&path, format!("{extra}0 0 5.1\n10 0 4.9\n10 10 5.1\n0 10 4.9\n40 40 40\n")).unwrap();
    path.to_string_lossy().to_string()
}

/// The best-fit plane `Fit` through the four corners, each picked a little beside its point.
fn fit_square(s: &mut Session) -> Value {
    let picks = [[0.0, 0.0, 5.0], [10.0, 0.1, 5.0], [10.0, 10.0, 5.0], [0.0, 10.0, 5.2]];
    let points: Vec<Value> = picks.iter().map(|p| json!({"cloud": "Scan", "point": p})).collect();
    run(s, "construct.plane.best_fit", json!({"points": points, "name": "Fit"}))
}

fn warning(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name).unwrap().id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.warning.clone())
}

/// #32190: a plane through picked scan points, with how well it fits, follows the scan as it is
/// moved, read again or told another unit, and through undo and reopening.
#[test]
fn a_best_fit_plane_through_scan_points_follows_the_cloud() {
    let dir = tempfile::tempdir().unwrap();
    let path = square_scan(dir.path(), "");
    let mut s = crate::session();
    run(&mut s, "pointcloud.insert", json!({"path": path}));
    let out = fit_square(&mut s);
    assert_eq!(out["points"], 4);
    for key in ["rms", "largest"] {
        assert!((out[key].as_f64().unwrap() - 0.1).abs() < 1e-6, "{key}: {out}");
    }
    let at = |s: &Session, origin: Vec3, normal: Vec3| {
        let p = plane(s, "Fit");
        assert!(p.origin.dist(origin) < 1e-5 && p.normal().dist(normal) < 1e-6, "{p:?}");
        assert_eq!(warning(s, "Fit"), None);
    };
    at(&s, Vec3::new(5.0, 5.0, 5.0), Vec3::Z);

    // The same points in another order, with others before them: the same plane.
    square_scan(dir.path(), "3 3 3\n7 1 2\n");
    run(&mut s, "pointcloud.reload", json!({"cloud": "Scan"}));
    at(&s, Vec3::new(5.0, 5.0, 5.0), Vec3::Z);

    // A quarter turn about X and a move: (x, y, z) to (x, -z, y + 100).
    let turned = json!([[1, 0, 0, 0], [0, 0, -1, 0], [0, 1, 0, 100], [0, 0, 0, 1]]);
    run(&mut s, "pointcloud.edit", json!({"cloud": "Scan", "matrix": turned}));
    at(&s, Vec3::new(5.0, -5.0, 105.0), -Vec3::Y);
    run(&mut s, "edit.undo", json!({}));
    at(&s, Vec3::new(5.0, 5.0, 5.0), Vec3::Z);

    // The file was in centimetres.
    run(&mut s, "pointcloud.edit", json!({"cloud": "Scan", "units": "cm"}));
    at(&s, Vec3::new(50.0, 50.0, 50.0), Vec3::Z);

    let design = dir.path().join("fit.solidcraft").to_string_lossy().to_string();
    run(&mut s, "file.save_as", json!({"path": design}));
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": design}));
    at(&s, Vec3::new(50.0, 50.0, 50.0), Vec3::Z);
}

/// #32190: once the scan has lost one of its points, or is deleted, the plane stays where it last
/// was, says so, and no longer follows the cloud.
#[test]
fn a_best_fit_plane_stays_where_it_was_when_the_scan_loses_a_point() {
    let dir = tempfile::tempdir().unwrap();
    let path = square_scan(dir.path(), "");
    let up = |z: f64| json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, z], [0, 0, 0, 1]]);
    let stays = |s: &Session, lost: &str| {
        let p = plane(s, "Fit");
        assert!(p.origin.dist(Vec3::new(5.0, 5.0, 25.0)) < 1e-5 && p.normal().dist(Vec3::Z) < 1e-6, "{p:?}");
        let said = warning(s, "Fit").unwrap_or_default();
        assert!(said.starts_with(lost) && said.contains("stays where it was"), "{said}");
    };
    let mut s = crate::session();
    run(&mut s, "pointcloud.insert", json!({"path": path}));
    fit_square(&mut s);
    run(&mut s, "pointcloud.edit", json!({"cloud": "Scan", "matrix": up(20.0)}));
    // Another scan of the part: one corner was measured elsewhere.
    std::fs::write(&path, "0 0 5.1\n10 0 4.9\n10 10 5.13\n0 10 4.9\n").unwrap();
    run(&mut s, "pointcloud.reload", json!({"cloud": "Scan"}));
    stays(&s, "1 of the 4");
    run(&mut s, "pointcloud.edit", json!({"cloud": "Scan", "matrix": up(70.0)}));
    stays(&s, "1 of the 4");
    run(&mut s, "pointcloud.delete", json!({"cloud": "Scan"}));
    stays(&s, "4 of the 4");
}

/// #32190: in a moved component the plane is where the scan points are in the design, also once it
/// was redefined with the points as saved, the component moved again and the cloud deleted.
#[test]
fn a_best_fit_plane_in_a_moved_component_lies_on_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    run(&mut s, "pointcloud.insert", json!({"path": square_scan(dir.path(), "")}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    let id = fit_square(&mut s)["feature"].as_u64().unwrap();
    let on_the_scan = |s: &Session| {
        let p = plane(s, "Fit");
        assert!(p.origin.dist(Vec3::new(5.0, 5.0, 5.0)) < 1e-5, "{p:?}");
    };
    on_the_scan(&s);
    let saved = |s: &Session| {
        let solidcraft_doc::FeatureKind::ConstructionPlane { plane } = &s.doc.feature(id).unwrap().kind else { panic!("a plane") };
        serde_json::to_value(plane).unwrap()["points"].clone()
    };
    let before = saved(&s);
    assert_eq!(before[0]["type"], "cloud_point");
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "construct.plane.best_fit", "params": {"points": before, "name": "Fit"}}));
    assert_eq!(saved(&s), before);
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 30, 0]}));
    on_the_scan(&s);
    run(&mut s, "pointcloud.delete", json!({"cloud": "Scan"}));
    on_the_scan(&s);
    assert!(warning(&s, "Fit").unwrap().starts_with("4 of the 4"));
}

/// #32190: a plane pasted elsewhere is there, on fixed points; one pasted in place stays on the scan.
#[test]
fn a_best_fit_plane_pasted_elsewhere_leaves_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    run(&mut s, "pointcloud.insert", json!({"path": square_scan(dir.path(), "")}));
    fit_square(&mut s);
    run(&mut s, "timeline.copy", json!({"features": ["Fit"]}));
    let mut paste = |params: Value| run(&mut s, "timeline.paste", params)["pasted"][0]["name"].as_str().unwrap().to_string();
    let (here, there) = (paste(json!({})), paste(json!({"translate": [100, 0, 0]})));
    let up = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 20], [0, 0, 0, 1]]);
    run(&mut s, "pointcloud.edit", json!({"cloud": "Scan", "matrix": up}));
    for (name, origin) in [(here, Vec3::new(5.0, 5.0, 25.0)), (there, Vec3::new(105.0, 5.0, 5.0))] {
        let p = plane(&s, &name);
        assert!(p.origin.dist(origin) < 1e-5, "{name}: {p:?}");
        assert_eq!(warning(&s, &name), None);
    }
}

/// #32190: a plane pasted in place into a component that was moved still follows the scan.
#[test]
fn a_best_fit_plane_pasted_into_a_moved_component_stays_on_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    run(&mut s, "pointcloud.insert", json!({"path": square_scan(dir.path(), "")}));
    fit_square(&mut s);
    let made = run(&mut s, "component.create", json!({"name": "Part", "grounded": false, "activate": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "timeline.copy", json!({"features": ["Fit"]}));
    let into = json!({"component": made["component"], "component_path": [made["occurrence"]]});
    let name = run(&mut s, "timeline.paste", into)["pasted"][0]["name"].as_str().unwrap().to_string();
    let up = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 20], [0, 0, 0, 1]]);
    run(&mut s, "pointcloud.edit", json!({"cloud": "Scan", "matrix": up}));
    let p = plane(&s, &name);
    assert!(p.origin.dist(Vec3::new(5.0, 5.0, 25.0)) < 1e-5, "{p:?}");
    assert_eq!(warning(&s, &name), None);
}

/// #32190: a point that comes back with another reload takes the plane along again, and the plane
/// then stays there when the cloud goes.
#[test]
fn a_best_fit_plane_whose_point_came_back_stays_where_it_was_last() {
    let dir = tempfile::tempdir().unwrap();
    let path = square_scan(dir.path(), "");
    let mut s = crate::session();
    run(&mut s, "pointcloud.insert", json!({"path": path}));
    fit_square(&mut s);
    std::fs::write(&path, "0 0 5.1\n10 0 4.9\n10 10 5.1\n").unwrap();
    run(&mut s, "pointcloud.reload", json!({"cloud": "Scan"}));
    let up = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 50], [0, 0, 0, 1]]);
    run(&mut s, "pointcloud.edit", json!({"cloud": "Scan", "matrix": up}));
    assert!((plane(&s, "Fit").origin.z - 5.0).abs() < 1e-5);
    square_scan(dir.path(), "");
    run(&mut s, "pointcloud.reload", json!({"cloud": "Scan"}));
    assert!((plane(&s, "Fit").origin.z - 55.0).abs() < 1e-5);
    run(&mut s, "pointcloud.delete", json!({"cloud": "Scan"}));
    assert!((plane(&s, "Fit").origin.z - 55.0).abs() < 1e-5);
}

/// #32190: a point far from the others does not blur which of them a pick is, and one that was
/// rounded because the file started far away is found once that far point is gone.
#[test]
fn a_scan_point_is_found_by_the_precision_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Scan.xyz").to_string_lossy().to_string();
    let mut s = crate::session();
    let near = "0 0 0\n10 0 0\n10 10 0\n0 10 0\n";
    std::fs::write(&path, format!("{near}1000000 0 0\n")).unwrap();
    run(&mut s, "pointcloud.insert", json!({"path": path}));
    let points: Vec<Value> = [[0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0]].iter().map(|p| json!({"cloud": "Scan", "point": p})).collect();
    run(&mut s, "construct.plane.best_fit", json!({"points": points, "name": "Fit"}));
    // The third point was measured 0.05 mm away: another point.
    std::fs::write(&path, "0 0 0\n10 0 0\n10 10.05 0\n0 10 0\n1000000 0 0\n").unwrap();
    run(&mut s, "pointcloud.reload", json!({"cloud": "Scan"}));
    assert!(warning(&s, "Fit").unwrap().starts_with("1 of the 4"));

    let near = "1.01 0 0\n10 10 0\n20 0 0\n10 -10 0\n";
    std::fs::write(&path, format!("1000000 0 0\n{near}")).unwrap();
    run(&mut s, "pointcloud.insert", json!({"path": path, "name": "Far"}));
    let points: Vec<Value> = [[1, 0, 0], [10, 10, 0], [20, 0, 0], [10, -10, 0]].iter().map(|p| json!({"cloud": "Far", "point": p})).collect();
    run(&mut s, "construct.plane.best_fit", json!({"points": points, "name": "Rounded"}));
    std::fs::write(&path, near).unwrap();
    run(&mut s, "pointcloud.reload", json!({"cloud": "Far"}));
    assert_eq!(warning(&s, "Rounded"), None);
}

/// #32190: what no plane can be fitted to is refused, and the design stays as it was; the other
/// construction commands take no scan point.
#[test]
fn a_best_fit_plane_refuses_a_line_too_few_points_and_an_unknown_cloud() {
    let mut s = part();
    let before = s.doc.features.len();
    let p = |x: f64, y: f64| json!({"point": [x, y, 0.0]});
    for (points, why) in [
        (json!([p(0.0, 0.0), p(1.0, 1.0), p(2.0, 2.0)]), "on one line"),
        (json!([p(0.0, 0.0), p(1.0, 0.0)]), "three or more"),
        (json!([p(0.0, 0.0), p(1.0, 0.0), {"cloud": "Scan", "point": [0, 0, 0]}]), "no point cloud"),
        (json!([p(0.0, 0.0), p(1.0, 0.0), {"cloud": "Scan"}]), "a scan point is"),
        (
            json!([p(0.0, 0.0), {"vertex": [0, 0, 0]}, {"type": "cloud_point", "cloud": 1, "at": [0, 0, 0], "seen": [0, 0, 0]}]),
            "not with points of the model",
        ),
    ] {
        let e = s.execute("construct.plane.best_fit", &json!({"points": points})).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    }
    let saved = json!({"type": "cloud_point", "cloud": 1, "at": [0, 0, 0], "seen": [0, 0, 0]});
    assert!(s.execute("construct.point.vertex", &json!({"point": saved})).is_err());
    assert_eq!(s.doc.features.len(), before);
    // Kept although it failed, it says why.
    s.set_keep_failed_features(true);
    let out = run(&mut s, "construct.plane.best_fit", json!({"points": [p(0.0, 0.0), p(1.0, 1.0), p(2.0, 2.0)]}));
    assert!(out["error"].as_str().unwrap().contains("on one line") && out.get("rms").is_none(), "{out}");
    run(&mut s, "edit.undo", json!({}));
    s.set_keep_failed_features(false);
    // Vertices and fixed points do as well.
    let out = run(&mut s, "construct.plane.best_fit", json!({"points": [p(0.0, 0.0), p(4.0, 0.0), p(0.0, 4.0)], "reverse": true, "name": "Under"}));
    assert_eq!(out["points"], 3);
    assert!(plane(&s, "Under").normal().dist(-Vec3::Z) < 1e-9);
}
