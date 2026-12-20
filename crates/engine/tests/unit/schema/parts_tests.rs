use serde_json::Value;
use solidcraft_derive::json;

use super::{InsertedPart, PartsHoleSize, PartsHoleSizeParams, PartsInsertParams, PartsLibrary, PartsLibraryParams, PartsResizeParams, ResizedPart};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A 40 x 30 x 10 plate with two 6.4 mm holes through its top face, as in the command's tests:
/// a point on each hole's rim.
fn plate(s: &mut Session) -> [[f64; 3]; 2] {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(s, "solid.hole", json!({"position": [10, 15, 10], "diameter": 6.4}));
    run(s, "solid.hole", json!({"position": [30, 15, 10], "diameter": 6.4}));
    [[13.2, 15.0, 10.0], [33.2, 15.0, 10.0]]
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<PartsLibraryParams>(), &["family"]);
    assert_keys(
        input_schema_for::<PartsInsertParams>(),
        &[
            "at",
            "auto_length",
            "direction",
            "family",
            "flip",
            "grade",
            "hardness_class",
            "length",
            "material",
            "min_engagement_d",
            "name",
            "parent",
            "picks",
            "placements",
            "point",
            "property_class",
            "size",
            "thread",
            "through_bolt",
            "washer_thickness_mm",
        ],
    );
    assert_keys(input_schema_for::<PartsResizeParams>(), &["component", "length", "size", "thread"]);
    assert_keys(input_schema_for::<PartsHoleSizeParams>(), &["family", "picks"]);
}

/// #27506: the size a hole was made for answers as its output schema says, with the diameter and
/// what the hole's own feature taps it with, and left out where no size fits it.
#[test]
fn a_hole_size_answers_with_its_schema() {
    let schema = output_schema_for::<PartsHoleSize>();
    let matches = |r: &Value| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
    };
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "thread": "M6"}));
    // The bore wall, picked by its face.
    let st = s.model.state();
    let b = &st.body("Plate").expect("the plate").body;
    let face =
        (0..b.face_count()).find(|&face| matches!(solidcraft_kernel::cylinder_between_rims(b, face), Some(c) if c.internal)).expect("the bore");
    let pick = json!({"type": "face", "body": "Plate", "index": face, "point": [20.0 + 2.5, 15.0, 5.0]});
    let r = run(&mut s, "parts.hole_size", json!({"family": "socket_head_cap_screw", "picks": [pick]}));
    matches(&r);
    assert_eq!((r["size"].as_str(), r["thread"].as_str(), r["diameter"].as_f64()), (Some("M6"), Some("M6"), Some(5.0)), "{r}");
    // A family with no diameter to go in a hole with has no size, and says so by leaving it out.
    let r = run(&mut s, "parts.hole_size", json!({"family": "bearing", "picks": [pick]}));
    matches(&r);
    assert!(r.get("size").is_none() && r["diameter"].is_number(), "{r}");
    // A misspelt key is warned about, in the warn mode.
    let r = run(&mut s, "parts.hole_size", json!({"family": "washer", "picks": [pick], "famly": "washer"}));
    assert!(r.get("param_warnings").is_some(), "{r}");
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("parts.library", json!({"family": "nope"})),
        ("parts.resize", json!({"component": true})),
        ("parts.resize", json!({"component": "Nope"})),
    ]);
}

/// The insert names itself `parts.insert (Insert Fastener)` in its messages, under either id,
/// where strict names the id called; the message after the name is the same.
#[test]
fn the_insert_keeps_its_messages_in_strict() {
    let many = vec![[0, 0, 0]; 1001];
    let message = |s: &mut Session, id: &str, p: &Value| s.execute(id, p).err().map(|e| e.to_string().split_once("`: ").map(|m| m.1.to_string()));
    for p in [
        json!({"family": 5, "size": "M6"}),
        json!({"family": "washer"}),
        json!({"family": "washer", "size": 6}),
        json!({"family": "nope", "size": "M6"}),
        json!({"family": "socket_head_cap_screw", "size": "M6", "length": 0}),
        json!({"family": "socket_head_cap_screw", "size": "M6", "length": "x"}),
        json!({"family": "socket_head_cap_screw", "size": "M6", "length": 3000}),
        json!({"family": "washer", "size": "M6", "at": "x"}),
        json!({"family": "washer", "size": "M6", "at": [[1, 2]]}),
        json!({"family": "washer", "size": "M6", "at": many}),
    ] {
        for id in ["parts.insert", "parts.fastener"] {
            let off = message(&mut crate::session(), id, &p);
            assert!(off.as_ref().is_some_and(Option::is_some), "{id} {p} should fail today");
            let strict = message(&mut crate::schema::tests::session_at(ParamCheck::Strict), id, &p);
            assert_eq!(strict, off, "{id} {p}");
        }
    }
    // A resize's length is read once the part is found.
    let error = |level: ParamCheck| {
        let mut s = crate::schema::tests::session_at(level);
        let c = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6"}))["component"].clone();
        s.execute("parts.resize", &json!({"component": c, "length": 0})).err().map(|e| e.to_string())
    };
    let off = error(ParamCheck::Off);
    assert!(off.is_some());
    assert_eq!(error(ParamCheck::Strict), off);
}

/// #11003: the library, an insert and a resize reply as their output schemas say, in Warn
/// without warnings for good calls and with them for a misspelt key: every family and one, a
/// part at a point turned to a direction, one seated in two holes under the dialog's id, and a
/// resize.
#[test]
fn part_commands_reply_with_their_schemas() {
    let (library, inserted, resized) = (output_schema_for::<PartsLibrary>(), output_schema_for::<InsertedPart>(), output_schema_for::<ResizedPart>());
    let matches = |schema: &schemars::Schema, r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let r = run(&mut s, "parts.library", json!({}));
    matches(&library, &r, false);
    assert!(r["families"].as_array().is_some_and(|f| f.len() > 5) && r.get("family").is_none(), "{r}");
    let r = run(&mut s, "parts.library", json!({"family": "socket_head_cap_screw"}));
    matches(&library, &r, false);
    assert!(r["family"] == "socket_head_cap_screw" && r["lengths"].is_array() && r.get("families").is_none(), "{r}");
    matches(&library, &run(&mut s, "parts.library", json!({"family": "bearing"})), false);

    let holes = plate(&mut s);
    let r = run(
        &mut s,
        "parts.insert",
        json!({"family": "hex_nut", "size": "M6", "point": [60, 0, 0], "direction": {"x": 1, "y": 0, "z": 0}, "name": "Nut"}),
    );
    matches(&inserted, &r, false);
    assert!(r.get("joint").is_none() && r["name"] == "Nut", "{r}");
    let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": holes}));
    matches(&inserted, &r, false);
    assert_eq!((r["occurrences"].as_array().map(Vec::len), r["joints"].as_array().map(Vec::len)), (Some(2), Some(2)), "{r}");
    let screw = r["component"].clone();
    let r = run(&mut s, "parts.resize", json!({"component": screw, "size": "M8", "length": 25}));
    matches(&resized, &r, false);
    assert_eq!((r["size"].as_str(), r["length"].as_f64()), (Some("M8"), Some(25.0)), "{r}");

    matches(&library, &run(&mut s, "parts.library", json!({"familly": "washer"})), true);
    matches(&inserted, &run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "lenght": 3})), true);
    matches(&resized, &run(&mut s, "parts.resize", json!({"component": screw, "sise": "M6"})), true);
}

/// #24115: an insert with `auto_length` replies as the output schema says, with the length it
/// chose or the warning that kept it from one, and its options are in the input schema.
#[test]
fn an_auto_length_insert_replies_with_its_schema() {
    let inserted = output_schema_for::<InsertedPart>();
    let inserted = inserted.as_value();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let holes = plate(&mut s);
    // A single plate has no thread: no length, and the warning says to pass `through_bolt`.
    let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "at": holes[0], "auto_length": true}));
    assert!(conforms(inserted, inserted, &r), "{r} doesn't match {inserted}");
    assert!(r.get("length_mm").is_none() && r["warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    // Through a 10 mm plate for a nut: 10 + 5.2 + 2 = 17.2 mm, the 20 mm screw.
    let r = run(
        &mut s,
        "parts.fastener",
        json!({"family": "socket_head_cap_screw", "size": "M6", "at": holes[1], "auto_length": true, "through_bolt": true, "min_engagement_d": 1.5, "washer_thickness_mm": 0}),
    );
    assert!(conforms(inserted, inserted, &r), "{r} doesn't match {inserted}");
    assert_eq!(r["length_mm"].as_f64(), Some(20.0), "{r}");
    assert!(r.get("warnings").is_none() && r.get("param_warnings").is_none(), "{r}");
    let root = serde_json::to_value(input_schema_for::<PartsInsertParams>()).unwrap();
    let ok = |key: &str, v: Value| conforms(&root, &root["properties"][key], &v);
    assert!(ok("auto_length", json!(true)) && !ok("auto_length", json!("auto")));
    assert!(ok("min_engagement_d", json!(1.5)) && !ok("min_engagement_d", json!(11)));
    assert!(ok("washer_thickness_mm", json!(2)) && !ok("washer_thickness_mm", json!(-1)));
}

/// A list of hole picks starts with a point (a list of three numbers), not an object and not a
/// shorter list; a single point or a list of points is fine.
#[test]
fn hole_picks_schema_requires_a_first_point() {
    let root = serde_json::to_value(input_schema_for::<PartsInsertParams>()).unwrap();
    let at = &root["properties"]["at"];
    let ok = |v: Value| conforms(&root, at, &v);
    assert!(ok(json!([[1, 2, 3]])));
    assert!(ok(json!([1, 2, 3])));
    assert!(ok(json!([[1, 2, 3], [4, 5, 6]])));
    assert!(!ok(json!([[1, 2]])));
    assert!(!ok(json!([[1, 2, 3], [1, 2]])));
    assert!(!ok(json!([{"x": 1}])));
}

/// #30194: a hole drilled into a curved surface takes a fastener from its wall, the head resting
/// on the outermost points of its mouth; a through hole seats it at the end nearer the pick.
#[test]
fn a_fastener_goes_into_a_hole_drilled_into_a_curved_surface() {
    use solidcraft_engine::geom::prelude::*;
    for (depth, pick_z, head_up) in [(Some(20.0), 6.0, true), (None, 20.0, true), (None, -20.0, false)] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 60, "axis": "Y"}));
        let mut hole = json!({"position": [0, 30, 25], "diameter": 6});
        if let Some(d) = depth {
            hole["depth"] = json!(d);
        }
        run(&mut s, "solid.hole", hole);
        let world = s.world_state().unwrap();
        let body = &world.bodies[0];
        let face = (0..64)
            .find(|f| matches!(solidcraft_kernel::face_surface(&body.body, *f), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if radius < 4.0))
            .unwrap();
        let pick = json!({"body": body.name, "type": "face", "index": face, "point": [3, 30, pick_z]});
        run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16, "picks": [pick]}));
        let world = s.world_state().unwrap();
        let screw = world.bodies.iter().find(|b| b.name != world.bodies[0].name).unwrap().mesh().bounds();
        // The head is 5 mm high and the shank 16 mm long, from the mouth at 25 mm from the axis.
        let want = if head_up { [9.0, 30.0] } else { [-30.0, -9.0] };
        assert!((screw.min.z - want[0]).abs() < 0.05 && (screw.max.z - want[1]).abs() < 0.05, "{depth:?} {pick_z}: {screw:?}");
    }
}

/// #30194: a drill point is not a mouth, however near the pick is to it, and a wall opened along
/// its length is no hole.
#[test]
fn a_fastener_keeps_out_of_a_drill_point_and_an_opened_wall() {
    let drilled = || {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 60, "axis": "Y"}));
        run(&mut s, "solid.hole", json!({"position": [0, 30, 25], "diameter": 6, "depth": 20}));
        s
    };
    let wall = |s: &Session| {
        let world = s.world_state().unwrap();
        let body = &world.bodies[0];
        let face = (0..64)
            .find(|f| matches!(solidcraft_kernel::face_surface(&body.body, *f), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if radius > 2.0 && radius < 4.0))
            .unwrap();
        (body.name.clone(), face)
    };
    let screw = json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16});
    let mut s = drilled();
    run(&mut s, "solid.cone", json!({"radius": 0.01, "top_radius": 3, "height": 1.8, "base": [0, 30, 3.2], "operation": "cut"}));
    let (body, face) = wall(&s);
    let mut p = screw.clone();
    p["picks"] = json!([{"body": body, "type": "face", "index": face, "point": [3, 30, 5.5]}]);
    run(&mut s, "parts.fastener", p);
    let world = s.world_state().unwrap();
    let placed = world.bodies.iter().find(|b| b.name != body).unwrap();
    use solidcraft_engine::geom::prelude::*;
    let bounds = placed.mesh().bounds();
    assert!((bounds.max.z - 30.0).abs() < 0.05, "the head is at the mouth: {bounds:?}");

    let mut s = drilled();
    // A narrow groove along the wall, between the four quarters.
    run(&mut s, "solid.cylinder", json!({"radius": 0.3, "height": 40, "base": [2.121, 32.121, 0], "operation": "cut"}));
    let (body, face) = wall(&s);
    let mut p = screw.clone();
    p["picks"] = json!([{"body": body, "type": "face", "index": face, "point": [-3, 30, 10]}]);
    let refused = s.execute("parts.fastener", &p).unwrap_err().to_string();
    assert!(refused.contains("must be on a cylindrical face"), "{refused}");
}

/// #30194: a drilled hole keeps the head out of its point, and the entry edge and the floor rim
/// seat the head at the mouth as the wall does.
#[test]
fn every_pick_of_a_curved_mouth_seats_the_head_at_the_mouth() {
    use solidcraft_engine::geom::prelude::*;
    let screw = json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16});
    {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 60, "axis": "Y"}));
        run(&mut s, "solid.hole", json!({"position": [0, 30, 25], "diameter": 6, "depth": 20, "type": "drilled"}));
        let world = s.world_state().unwrap();
        let body = world.bodies[0].name.clone();
        let face = (0..64)
            .find(|f| matches!(solidcraft_kernel::face_surface(&world.bodies[0].body, *f), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 3.0).abs() < 1e-6))
            .unwrap();
        let mut picked = screw.clone();
        picked["picks"] = json!([{"body": body, "type": "face", "index": face, "point": [3, 30, 7]}]);
        run(&mut s, "parts.fastener", picked);
        let world = s.world_state().unwrap();
        let bounds = world.bodies.iter().find(|b| b.name != body).unwrap().mesh().bounds();
        assert!((bounds.min.z - 9.0).abs() < 0.05 && (bounds.max.z - 30.0).abs() < 0.05, "drilled: {bounds:?}");
    }
    // The saddle round the mouth and the circle round the floor.
    for rim in ["mouth", "floor"] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 60, "axis": "Y"}));
        run(&mut s, "solid.hole", json!({"position": [0, 30, 25], "diameter": 6, "depth": 20}));
        let world = s.world_state().unwrap();
        let body = world.bodies[0].name.clone();
        let query = solidcraft_kernel::query::Query::of(&world.bodies[0].body);
        let (edge, at) = (0..64)
            .find_map(|e| {
                let points = query.edge_points(e, 1e-3)?;
                let (_, p) = *points.first()?;
                let near_axis = ((p.x * p.x + (p.y - 30.0) * (p.y - 30.0)).sqrt() - 3.0).abs() < 1e-3;
                (near_axis && if rim == "floor" { p.z < 10.0 } else { p.z > 20.0 }).then_some((e, p))
            })
            .unwrap();
        let mut picked = screw.clone();
        picked["picks"] = json!([{"body": body, "type": "edge", "index": edge, "point": [at.x, at.y, at.z]}]);
        run(&mut s, "parts.fastener", picked);
        let world = s.world_state().unwrap();
        let bounds = world.bodies.iter().find(|b| b.name != body).unwrap().mesh().bounds();
        assert!((bounds.min.z - 9.0).abs() < 0.05 && (bounds.max.z - 30.0).abs() < 0.05, "{rim}: {bounds:?}");
    }
}

/// #35664: a screw is not put into a boss or into the outside of a solid cylinder, picked as a
/// face or as a point, and a blind hole's floor rim seats its head on the hole's mouth, not on the
/// floor with the head in the material. A washer still goes onto the boss.
#[test]
fn a_screw_keeps_out_of_a_boss_and_seats_on_a_blind_holes_mouth_from_its_floor() {
    use solidcraft_engine::geom::prelude::*;
    let screw = |picks: Value| json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16, "picks": picks});
    let screw_at = |at: [f64; 3]| json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16, "at": [at]});
    let cylinder_face = |s: &Session, radius_below: f64| {
        let world = s.world_state().unwrap();
        let body = &world.bodies[0];
        let face = (0..64)
            .find(|f| matches!(solidcraft_kernel::face_surface(&body.body, *f), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if radius < radius_below))
            .unwrap();
        (body.name.clone(), face)
    };
    let refused = |s: &mut Session, p: Value| {
        let error = s.execute("parts.fastener", &p).unwrap_err().to_string();
        assert!(error.contains("is on a boss or a shaft"), "{p}: {error}");
    };

    // A Ø6 boss 10 high on a 10 mm plate.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 10], "radius": 3, "height": 10, "axis": "Z", "operation": "join"}));
    let (body, face) = cylinder_face(&s, 4.0);
    refused(&mut s, screw(json!([{"body": body, "type": "face", "index": face, "point": [3, 0, 15]}])));
    refused(&mut s, screw_at([3.0, 0.0, 15.0]));
    let washer = run(
        &mut s,
        "parts.fastener",
        json!({"family": "washer", "size": "M6", "picks": [{"body": body, "type": "face", "index": face, "point": [3, 0, 15]}]}),
    );
    assert!(washer["joint"].is_u64(), "{washer}");

    // The outside of a solid cylinder R 25 along Y.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 25, "height": 60, "axis": "Y"}));
    let (body, face) = cylinder_face(&s, 30.0);
    refused(&mut s, screw(json!([{"body": body, "type": "face", "index": face, "point": [25, 30, 0]}])));

    // A Ø6 x 20 blind hole from the top of a 30 mm block: the floor at z = 10, the mouth at 30.
    let block = || {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 30}));
        run(&mut s, "solid.hole", json!({"position": [0, 0, 30], "diameter": 6, "depth": 20}));
        s
    };
    let floor_rim = |s: &Session| {
        let world = s.world_state().unwrap();
        let body = &world.bodies[0];
        let edge = (0..64).find(|e| solidcraft_kernel::edge_circle(&body.body, *e).is_some_and(|c| (c.center.z - 10.0).abs() < 1e-6)).unwrap();
        (body.name.clone(), edge)
    };
    let mut picked = block();
    let (body, edge) = floor_rim(&picked);
    run(&mut picked, "parts.fastener", screw(json!([{"body": body, "type": "edge", "index": edge, "point": [3, 0, 10]}])));
    let mut at = block();
    run(&mut at, "parts.fastener", screw_at([3.0, 0.0, 10.0]));
    for s in [&picked, &at] {
        let world = s.world_state().unwrap();
        let placed = world.bodies.iter().find(|b| b.name != body).unwrap().mesh().bounds();
        // The head is 5 mm high and the shank 16 mm long, from the mouth at z = 30.
        assert!((placed.min.z - 14.0).abs() < 0.05 && (placed.max.z - 35.0).abs() < 0.05, "{placed:?}");
    }
}
