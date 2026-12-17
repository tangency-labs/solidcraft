use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_cam::{Move, Toolpath};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} is not within {tol} of {b}");
}

/// A 40 × 30 rectangle sketched on XY at `offset`, a 6 mm end mill and a setup.
fn pocket_job(offset: f64, setup: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": offset, "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", setup);
    s
}

fn pocket_op() -> Value {
    json!({"sketch": "Pocket", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 2.5, "stepover": 2.5})
}

#[test]
fn disabled_cam_operations_are_excluded_from_the_program() {
    let mut s = pocket_job(0.0, json!({}));
    let first = run(&mut s, "cam.op.pocket", pocket_op());
    let mut deep = pocket_op();
    deep["bottom"] = json!(-10);
    let second = run(&mut s, "cam.op.pocket", deep);
    let id = "cam.op.set_enabled";
    s.param_check = crate::schema::ParamCheck::Strict;
    let disabled = run(&mut s, id, json!({"setup": "Setup1", "op": "Pocket2", "enabled": false}));
    assert_eq!(disabled, json!({"operation": second["operation"], "name": "Pocket2", "enabled": false}));
    assert!(matches!(s.execute(id, &json!({"op": "Pocket2", "enabled": true, "typo": 0})), Err(crate::EngineError::BadParams { .. })));
    s.param_check = crate::schema::ParamCheck::Off;
    for bad in [json!({"op": "Pocket2", "enabled": "true"}), json!({"op": "Pocket2", "enabled": null}), json!({"op": "Pocket2"})] {
        assert!(matches!(s.execute(id, &bad), Err(crate::EngineError::BadParams { .. })), "{bad}");
    }

    assert_eq!(run(&mut s, "cam.list", json!({}))["setups"][0]["operations"][1]["disabled"], true);
    let paths = run(&mut s, "cam.toolpath", json!({"points": false}));
    assert_eq!(paths["operations"].as_array().unwrap().len(), 1);
    assert_eq!(paths["operations"][0]["id"], first["operation"]);
    assert_eq!(run(&mut s, "cam.toolpath", json!({"op": "Pocket2", "points": false}))["operations"][0]["disabled"], true);
    let gcode = run(&mut s, "cam.post", json!({}));
    let points = cuts(gcode["gcode"].as_str().unwrap());
    assert!(points.iter().any(|p| p.z == -5.0) && points.iter().all(|p| p.z >= -5.0));
    assert!(s.execute("cam.post", &json!({"op": "Pocket2"})).unwrap_err().to_string().contains("operation `Pocket2` is disabled"));
    let stock = json!({"stock": {"min": [0, 0, -10], "max": [40, 30, 0]}, "cell": 1});
    let sim = run(&mut s, "cam.simulate", stock.clone());
    assert_eq!(sim["operations"].as_array().unwrap().len(), 1);
    assert_eq!(sim["operations"][0]["id"], first["operation"]);
    run(&mut s, id, json!({"op": first["operation"], "enabled": false}));
    for cmd in ["cam.post", "cam.simulate"] {
        assert!(s.execute(cmd, &json!({})).unwrap_err().to_string().contains("setup `Setup1` has no enabled operation"));
    }
    for op in [first, second] {
        run(&mut s, id, json!({"op": op["operation"], "enabled": true}));
    }
    let gcode = run(&mut s, "cam.post", json!({}));
    assert!(cuts(gcode["gcode"].as_str().unwrap()).iter().any(|p| p.z == -10.0));
    assert_eq!(run(&mut s, "cam.simulate", stock)["operations"].as_array().unwrap().len(), 2);
}

/// The cutting moves of a program, read back from its text.
fn cuts(gcode: &str) -> Vec<cad_values::Vec3> {
    let moves = solidcraft_cam::parse(gcode).unwrap();
    Toolpath { moves }.points(0.01).into_iter().filter(|(_, cutting)| *cutting).map(|(p, _)| p).collect()
}

#[test]
fn an_operation_copy_goes_after_it_with_a_new_id_and_name() {
    let mut s = pocket_job(0.0, json!({}));
    let first = run(&mut s, "cam.op.pocket", pocket_op());
    let copy = run(&mut s, "cam.op.copy", json!({"op": first["operation"]}));
    assert_ne!(copy["operation"], first["operation"]);
    assert_eq!(copy["name"], "Pocket1 copy");
    let listed = run(&mut s, "cam.list", json!({}));
    let ops = listed["setups"][0]["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[1]["name"], "Pocket1 copy");
    assert_eq!(ops[1]["toolpath"]["cut_length"], copy["cut_length"]);
    // A further copy gets its own name (`copy`, then `copy 1`, `copy 2`…), and one can be
    // given; an existing name is refused.
    assert_eq!(run(&mut s, "cam.op.copy", json!({"op": "Pocket1"}))["name"], "Pocket1 copy 1");
    assert_eq!(run(&mut s, "cam.op.copy", json!({"op": "Pocket1"}))["name"], "Pocket1 copy 2");
    assert_eq!(run(&mut s, "cam.op.copy", json!({"op": "Pocket1", "name": "Rough"}))["name"], "Rough");
    assert!(s.execute("cam.op.copy", &json!({"op": "Pocket1", "name": "Rough"})).is_err());
}

#[test]
fn pocket_from_a_sketch_to_gcode() {
    let mut s = pocket_job(0.0, json!({}));
    let op = run(&mut s, "cam.op.pocket", pocket_op());
    assert_eq!(op["name"], "Pocket1");
    assert_eq!(op["lowest_z"], -5.0);
    let listed = run(&mut s, "cam.list", json!({}));
    let first = &listed["setups"][0]["operations"][0];
    assert_eq!(first["kind"], "pocket");
    // Heights left out are not stored: they follow the sketch plane (top 0, retract 2, clearance 10).
    assert!(first.get("top").is_none() && first.get("retract").is_none() && first["bottom"] == "-5");
    assert_eq!(first["toolpath"]["cut_length"], op["cut_length"]);
    // The resolved heights travel with the operation, for the window's height planes.
    assert_eq!(first["heights"], json!({"clearance": 10.0, "retract": 2.0, "top": 0.0, "bottom": -5.0}));

    let posted = run(&mut s, "cam.post", json!({}));
    let gcode = posted["gcode"].as_str().unwrap();
    assert!(
        gcode.starts_with("(Untitled Setup1)\nG17 G21 G40 G49 G54 G80 G90 G94\n(Pocket1: T1 D6 flat end mill)\nM5\nT1 M6\nG43 H1\nS12000 M3\n"),
        "{gcode}"
    );
    assert!(gcode.ends_with("M5\nM30\n"));
    let pts = cuts(gcode);
    // The 6 mm tool stays 3 mm inside the 40 × 30 walls and reaches −5 in two passes.
    for p in pts.iter().filter(|p| p.z < 0.0) {
        assert!(p.x >= 3.0 - 1e-4 && p.x <= 37.0 + 1e-4 && p.y >= 3.0 - 1e-4 && p.y <= 27.0 + 1e-4, "gouge at {p:?}");
    }
    let lowest = pts.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    close(lowest, -5.0, 1e-9);
    assert!(pts.iter().any(|p| (p.z + 2.5).abs() < 1e-9));
    // The tool ramps in: straight-down feeds only go through air, to the top of the material
    // and then to the depth the pass before cleared, never to a new depth.
    let moves = solidcraft_cam::parse(gcode).unwrap();
    let mut at = cad_values::Vec3::ZERO;
    for m in &moves {
        let Some(to) = m.target() else { continue };
        if matches!(m, Move::Feed { .. }) && to.x == at.x && to.y == at.y {
            assert!(to.z >= -2.5 - 1e-9, "plunge to {to:?}");
        }
        at = to;
    }
    // Written to a file with Grbl's post, the program has no tool change.
    let path = std::env::temp_dir().join(format!("solidcraft-cam-{}.nc", std::process::id()));
    let written = run(&mut s, "cam.post", json!({"post": "grbl", "path": path.to_string_lossy()}));
    assert_eq!(written["extension"], "nc");
    let text = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(text.lines().count() as u64, written["lines"].as_u64().unwrap());
    assert!(!text.contains("M6") && text.contains("S12000 M3"));
}

#[test]
fn toolpaths_follow_parameters_the_work_origin_and_the_sketch_height() {
    let mut s = pocket_job(10.0, json!({"name": "Top", "origin": [5, -5, 4]}));
    run(&mut s, "parameters.add", json!({"name": "depth", "expression": "3 mm"}));
    let mut op = pocket_op();
    op["bottom"] = json!("6 mm - depth");
    op["stepdown"] = json!(10);
    let made = run(&mut s, "cam.op.pocket", op);
    // The sketch is at world Z 10, the work origin at Z 4: the top is 6 in work coordinates.
    assert_eq!(made["lowest_z"], 3.0);
    // World points are back at the sketch; work coordinates are shifted by the origin.
    let world = run(&mut s, "cam.toolpath", json!({"setup": "Top"}));
    let pts = world["operations"][0]["points"].as_array().unwrap();
    let low = pts
        .iter()
        .filter(|p| p[3] == true)
        .map(|p| (p[0].as_f64().unwrap(), p[2].as_f64().unwrap()))
        .fold((f64::INFINITY, f64::INFINITY), |a, b| (a.0.min(b.0), a.1.min(b.1)));
    close(low.0, 3.0, 1e-6);
    close(low.1, 7.0, 1e-9);
    let gcode = run(&mut s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    let min_x = cuts(&gcode).iter().filter(|p| p.z < 6.0).map(|p| p.x).fold(f64::INFINITY, f64::min);
    close(min_x, 3.0 - 5.0, 1e-4);

    run(&mut s, "parameters.change", json!({"name": "depth", "expression": "5 mm"}));
    assert_eq!(run(&mut s, "cam.toolpath", json!({"points": false}))["operations"][0]["lowest_z"], 1.0);
}

#[test]
fn contour_face_and_drill_from_sketches() {
    let mut s = pocket_job(0.0, json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 2.5}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 2.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 2, "kind": "drill", "diameter": 5, "description": "5 mm drill"}));
    let common = json!({"sketch": "Pocket", "tool": 1, "spindle_rpm": 10000, "feed": 600, "plunge_feed": 200});
    let with = |extra: Value| {
        let mut v = common.clone();
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    // One level 1 mm down, over the sketch's box by the tool's radius: 30/5 + 1 = 7 passes 5 apart, each 40 + 2 × 3 long, six 5 mm steps and the 3 mm plunge.
    let face = run(&mut s, "cam.op.face", with(json!({"top": 1, "bottom": 0, "stepover": 5, "stepdown": 1, "retract": 3})));
    close(face["cut_length"].as_f64().unwrap(), 7.0 * 46.0 + 6.0 * 5.0 + 3.0, 1e-9);
    // Two passes round the part 3 mm outside it, and 8 mm of plunging (see the cam crate's test).
    let contour = run(&mut s, "cam.op.contour", with(json!({"bottom": -6, "stepdown": 3, "ramp_angle": 0})));
    close(contour["cut_length"].as_f64().unwrap(), 2.0 * (140.0 + 6.0 * std::f64::consts::PI) + 8.0, 1e-6);
    close(contour["cut_minutes"].as_f64().unwrap(), 2.0 * (140.0 + 6.0 * std::f64::consts::PI) / 600.0 + 8.0 / 200.0, 1e-9);
    // Two holes, 2 → −10 each.
    let drill =
        run(&mut s, "cam.op.drill", json!({"sketch": "Holes", "tool": 2, "spindle_rpm": 3000, "feed": 150, "plunge_feed": 150, "bottom": -10}));
    close(drill["cut_length"].as_f64().unwrap(), 24.0, 1e-9);
    let gcode = run(&mut s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    assert_eq!(gcode.matches(" M6\n").count(), 2, "T1 for face and contour, then T2:\n{gcode}");
    assert!(gcode.contains("G0 X10 Y10\n") && gcode.contains("G0 X30 Y20\n"), "{gcode}");
    let moves = solidcraft_cam::parse(&gcode).unwrap();
    assert!(moves.iter().any(|m| matches!(m, Move::Arc { .. })), "the contour's corners are arcs");

    // Operations are cut in the setup's order, which can be changed.
    assert_eq!(run(&mut s, "cam.op.move", json!({"op": "Drill1", "to": 0}))["order"], json!(["Drill1", "Face1", "Contour1"]));
    let reordered = run(&mut s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    assert!(reordered.find("(Drill1").unwrap() < reordered.find("(Face1").unwrap());
    assert_eq!(run(&mut s, "cam.op.move", json!({"op": "Drill1", "by": 1}))["order"], json!(["Face1", "Drill1", "Contour1"]));
    assert_eq!(run(&mut s, "cam.op.move", json!({"op": "Drill1", "by": 99}))["order"], json!(["Face1", "Contour1", "Drill1"]));
    assert_eq!(run(&mut s, "cam.op.move", json!({"op": "Face1", "to": -5}))["order"], json!(["Face1", "Contour1", "Drill1"]));
    assert!(
        s.execute("cam.op.move", &json!({"op": "Face1"})).is_err() && s.execute("cam.op.move", &json!({"op": "Face1", "to": 0, "by": 1})).is_err()
    );
    // A tool in use stays; an unused one goes.
    assert!(s.execute("cam.tool.remove", &json!({"number": 2})).is_err());
    run(&mut s, "cam.op.remove", json!({"op": "Drill1"}));
    run(&mut s, "cam.tool.remove", json!({"number": 2}));
    assert_eq!(run(&mut s, "cam.list", json!({}))["setups"][0]["operations"].as_array().unwrap().len(), 2);
}

#[test]
fn contour_profiles_cut_only_the_selected_sketch_profile() {
    let mut s = pocket_job(0.0, json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Circles"}));
    run(&mut s, "sketch.circle.center", json!({"center": [8, 10], "radius": 4}));
    run(&mut s, "sketch.circle.center", json!({"center": [32, 10], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));

    for (index, center, other) in [(0, 8.0, 32.0), (1, 32.0, 8.0)] {
        let op = run(
            &mut s,
            "cam.op.contour",
            json!({
                "sketch": "Circles",
                "profiles": [index],
                "tool": 1,
                "spindle_rpm": 12000,
                "feed": 600,
                "bottom": -3,
                "stepdown": 3,
                "ramp_angle": 0
            }),
        );
        let listed = run(&mut s, "cam.list", json!({}));
        let geometry = &listed["setups"][0]["operations"][index]["geometry"];
        assert_eq!(geometry["profiles"], json!({"type": "indices", "indices": [index]}));

        let world = run(&mut s, "cam.toolpath", json!({"op": op["name"]}));
        let points = world["operations"][0]["points"].as_array().unwrap();
        let cuts: Vec<(f64, f64)> = points.iter().filter(|p| p[3] == true).map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect();
        assert!(!cuts.is_empty());
        for (x, y) in &cuts {
            assert!((x - center).det_hypot(y - 10.0) <= 7.05, "cut point ({x}, {y}) is outside selected profile {index}");
            assert!((x - other).det_hypot(y - 10.0) > 16.9, "cut point ({x}, {y}) is near the other profile");
        }
    }
}

/// A 60 × 40 × 10 plate (top at Z 0) with a 40 × 20 pocket `depth` deep and a 4 mm hole through it.
fn machined_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "depth", "expression": "4 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 10, "direction": "negative"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "PocketSketch", "distance": "depth", "direction": "negative", "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "HoleSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 35], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "HoleSketch", "distance": 10, "direction": "negative", "operation": "cut"}));
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], 1);
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.tool.define", json!({"number": 2, "kind": "drill", "diameter": 4}));
    run(&mut s, "cam.setup.create", json!({}));
    s
}

#[test]
fn operations_from_picked_faces_take_their_heights_from_the_model() {
    let mut s = machined_plate();
    let common = json!({"tool": 1, "spindle_rpm": 10000, "feed": 600, "plunge_feed": 200, "ramp_angle": 0});
    let with = |extra: Value| {
        let mut v = common.clone();
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    // The pocket's floor: cut from the top of the plate (0) down to the floor (−4), 3 mm inside its walls.
    let pocket = run(&mut s, "cam.op.pocket", with(json!({"faces": [{"point": [30, 20, -4]}]})));
    assert_eq!(pocket["lowest_z"], -4.0);
    let world = run(&mut s, "cam.toolpath", json!({"op": "Pocket1"}));
    let pts: Vec<[f64; 3]> = world["operations"][0]["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p[3] == true && p[2].as_f64().unwrap() < 0.0)
        .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap()])
        .collect();
    assert!(!pts.is_empty());
    for p in &pts {
        assert!(p[0] >= 13.0 - 1e-4 && p[0] <= 47.0 + 1e-4 && p[1] >= 13.0 - 1e-4 && p[1] <= 27.0 + 1e-4, "gouge at {p:?}");
    }
    // The plate's top: round the 60 × 40 outline (not its pocket or hole) down to the bottom
    // of the plate in 10/3 mm passes: four laps of 200 + 6π, and 2 + 10 mm of plunging.
    let contour = run(&mut s, "cam.op.contour", with(json!({"faces": [{"body": "Body1", "point": [5, 5, 0]}], "stepdown": 3})));
    close(contour["lowest_z"].as_f64().unwrap(), -10.0, 1e-9);
    close(contour["cut_length"].as_f64().unwrap(), 4.0 * (200.0 + 6.0 * std::f64::consts::PI) + 12.0, 1e-3);
    // A round opening too big for the drill is a pocket's, not a hole: a 16 mm counterbore in the top face.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [52, 30], "radius": 8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": 2, "direction": "negative", "operation": "cut"}));
    // Its one round hole is drilled from the top through the plate: 2 → −10.
    let drill = run(&mut s, "cam.op.drill", json!({"faces": [{"point": [5, 5, 0]}], "tool": 2, "spindle_rpm": 3000, "feed": 150}));
    close(drill["cut_length"].as_f64().unwrap(), 12.0, 1e-9);
    let big = json!({"number": 3, "kind": "drill", "diameter": 3});
    run(&mut s, "cam.tool.define", big);
    let small = s.execute("cam.op.drill", &json!({"faces": [{"point": [5, 5, 0]}], "tool": 3, "spindle_rpm": 3000, "feed": 150}));
    assert!(small.unwrap_err().to_string().contains("no round holes a 3 mm drill can make"));
    let gcode = run(&mut s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    assert!(gcode.contains("G0 X5 Y35\n"), "{gcode}");

    // A deeper pocket in the design is a deeper pocket in the toolpath: the face is found again by name.
    run(&mut s, "parameters.change", json!({"name": "depth", "expression": "7 mm"}));
    assert_eq!(run(&mut s, "cam.toolpath", json!({"op": "Pocket1", "points": false}))["operations"][0]["lowest_z"], -7.0);
    let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(saved.manufacture, s.doc.manufacture);

    // Faces the tool cannot reach from above, and points that are on no face.
    let refused =
        |s: &mut Session, p: Value| s.execute("cam.op.pocket", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} was accepted"));
    assert!(refused(&mut s, with(json!({"faces": [{"point": [0, 20, -5]}]}))).contains("not supported yet"));
    assert!(refused(&mut s, with(json!({"faces": [{"point": [500, 500, 500]}]}))).contains("no face at"));
    assert!(refused(&mut s, with(json!({"faces": [{"point": [30, 20, -7]}], "sketch": "Plate"}))).contains("not both"));
    assert!(refused(&mut s, with(json!({"faces": [{"point": [30, 20, -7]}, {"point": [5, 5, 0]}]}))).contains("different heights"));
    // A sketch gives no bottom.
    assert!(refused(&mut s, with(json!({"sketch": "PocketSketch"}))).contains("`bottom` is required"));
}

#[test]
fn simulation_checks_the_program_against_the_model() {
    let mut s = machined_plate();
    let pocket = json!({"faces": [{"point": [30, 20, -4]}], "tool": 1, "spindle_rpm": 10000, "feed": 600});
    run(&mut s, "cam.op.pocket", pocket.clone());
    let sim = run(&mut s, "cam.simulate", json!({}));
    // The 40 × 20 × 4 pocket less the four corners a 6 mm tool leaves: (4 − π) × 9 mm² each way round.
    let swept = (800.0 - (4.0 - std::f64::consts::PI) * 9.0) * 4.0;
    close(sim["removed_volume"].as_f64().unwrap(), swept, swept * 0.02);
    assert_eq!((sim["max_gouge"].as_f64(), sim["operations"][0]["rapid_collisions"].as_u64()), (Some(0.0), Some(0)));
    assert_eq!(sim["warnings"], json!([]));
    // 4 mm in two passes of 2.
    close(sim["operations"][0]["max_engagement"].as_f64().unwrap(), 2.0, 1e-6);
    // The hole through the plate has not been drilled: 10 mm of material stands where the model has none.
    close(sim["max_leftover"].as_f64().unwrap(), 10.0, 1e-6);
    run(&mut s, "cam.op.drill", json!({"faces": [{"point": [5, 5, 0]}], "tool": 2, "spindle_rpm": 3000, "feed": 150}));
    let sim = run(&mut s, "cam.simulate", json!({}));
    // Now the most left anywhere is the pocket's corners, at its full depth.
    close(sim["max_leftover"].as_f64().unwrap(), 4.0, 1e-6);
    assert_eq!((sim["max_gouge"].as_f64(), sim["warnings"].clone()), (Some(0.0), json!([])));

    // Cut 1 mm deeper than the model's pocket, the program gouges its floor by 1 mm.
    run(&mut s, "cam.op.edit", json!({"op": "Pocket1", "bottom": -5}));
    let sim = run(&mut s, "cam.simulate", json!({}));
    close(sim["max_gouge"].as_f64().unwrap(), 1.0, 1e-6);
    assert!(sim["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("cuts up to 1.000 mm into the part")), "{sim}");
    run(&mut s, "cam.op.edit", json!({"op": "Pocket1", "bottom": null}));

    // A tool with flutes shorter than a pass is deep, and a clearance height inside the stock, are warned about.
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6, "flute_length": 1}));
    let sim = run(&mut s, "cam.simulate", json!({}));
    assert!(sim["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("flutes are 1.00 mm long")), "{sim}");
    let tall = json!({"min": [0, 0, -10], "max": [60, 40, 30]});
    let sim = run(&mut s, "cam.simulate", json!({"stock": tall, "cell": 0.5}));
    assert!(sim["operations"][0]["rapid_collisions"].as_u64().unwrap() > 0, "{sim}");
    assert!(sim["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("rapid move(s) run into material")));
    assert_eq!(sim["columns"], json!([120, 80]));

    // The cut stock itself, for drawing: one height and one deviation per column, in world coordinates.
    let field = &run(&mut s, "cam.simulate", json!({"field": true, "cell": 1}))["field"];
    let sizes = (field["nx"].as_u64(), field["ny"].as_u64(), field["z"].as_array().map(Vec::len), field["deviation"].as_array().map(Vec::len));
    assert_eq!(sizes, (Some(60), Some(40), Some(2400), Some(2400)));
    let column = |x: usize, y: usize, k: &str| field[k][y * 60 + x].as_f64().unwrap();
    // The middle of the pocket is at its floor; the plate beside it is untouched.
    assert_eq!((column(30, 20, "z"), column(30, 20, "deviation"), column(2, 2, "z"), column(2, 2, "deviation")), (-4.0, 0.0, 0.0, 0.0));
    assert!(run(&mut s, "cam.simulate", json!({})).get("field").is_none());

    for bad in
        [json!({"cell": 0}), json!({"cell": 1e-9}), json!({"stock": {"min": [0, 0, 0]}}), json!({"stock": {"min": [0, 0, 0], "max": [0, 0, 0]}})]
    {
        assert!(s.execute("cam.simulate", &bad).is_err(), "{bad}");
    }
}

fn work_frame(s: &mut Session) -> Value {
    run(s, "cam.list", json!({}))["setups"][0].clone()
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn xyz(v: &Value) -> [f64; 3] {
    let p = crate::params::vec3(v).unwrap_or_else(|| panic!("not a point: {v}"));
    [p.x, p.y, p.z]
}

/// The world box round the cutting moves of `op` in `setup`.
fn world_box(s: &mut Session, setup: &str, op: &str) -> ([f64; 3], [f64; 3]) {
    let v = run(s, "cam.toolpath", json!({"setup": setup, "op": op}));
    let mut b = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in v["operations"][0]["points"].as_array().unwrap().iter().filter(|p| p[3] == true) {
        for k in 0..3 {
            let c = p[k].as_f64().unwrap();
            (b.0[k], b.1[k]) = (b.0[k].min(c), b.1[k].max(c));
        }
    }
    b
}

fn lowest(s: &mut Session, op: &str) -> f64 {
    run(s, "cam.toolpath", json!({"op": op, "points": false}))["operations"][0]["lowest_z"].as_f64().unwrap()
}

#[test]
fn stock_offsets_and_an_origin_on_the_stock_or_part_box() {
    let mut s = machined_plate();
    // The plate is 60 × 40 × 10 with its top at world Z 0. Stock: 5 mm round it and 2 mm on top;
    // origin: the stock's top at its lowest X and Y, which is world (−5, −5, 2).
    run(&mut s, "cam.setup.edit", json!({"setup": "Setup1", "stock": {"side": 5, "top": 2}, "origin": {}}));
    let setup = work_frame(&mut s);
    assert!(near(xyz(&setup["frame"]["origin"]), [-5.0, -5.0, 2.0]), "{setup}");
    assert!(near(xyz(&setup["stock_box"]["min"]), [0.0, 0.0, -12.0]) && near(xyz(&setup["stock_box"]["max"]), [70.0, 50.0, 0.0]), "{setup}");
    assert!(near(xyz(&setup["part_box"]["min"]), [5.0, 5.0, -12.0]) && near(xyz(&setup["part_box"]["max"]), [65.0, 45.0, -2.0]), "{setup}");
    // Facing with nothing picked covers the stock, from its top (0) down to the part's top (−2).
    let face = run(&mut s, "cam.op.face", json!({"tool": 1, "spindle_rpm": 10000, "feed": 800, "stepover": 5, "stepdown": 1}));
    close(face["lowest_z"].as_f64().unwrap(), -2.0, 1e-9);
    // The pocket's floor, world Z −4, is at −6 in work coordinates; its walls start 13 mm in from the part: 18 from the stock.
    let pocket = json!({"faces": [{"point": [30, 20, -4]}], "tool": 1, "spindle_rpm": 10000, "feed": 600, "ramp_angle": 0});
    close(run(&mut s, "cam.op.pocket", pocket)["lowest_z"].as_f64().unwrap(), -6.0, 1e-9);
    let gcode = run(&mut s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    let pts = cuts(&gcode);
    close(pts.iter().filter(|p| p.z < -2.5).map(|p| p.x).fold(f64::INFINITY, f64::min), 18.0, 1e-4);
    // The faced area is the stock's, over it by the tool's radius: the centre runs from X −3 to 70 + 3.
    let faced = pts.iter().filter(|p| p.z > -2.5 && p.z < 0.5);
    let (lo, hi) = faced.fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p.x), m.1.max(p.x)));
    close(lo, -3.0, 1e-6);
    close(hi, 73.0, 1e-6);
    // Facing the part instead, 1 mm inside its outline: the 6 mm tool's centre stays 4 mm in from the 60 × 40 part (5 mm from the stock's edge).
    run(&mut s, "cam.op.edit", json!({"op": "Face1", "boundary": "part", "limit": "inside", "margin": 1}));
    let b = world_box(&mut s, "Setup1", "Face1");
    assert!(near([b.0[0], b.0[1], 0.0], [4.0, 4.0, 0.0]) && near([b.1[0], b.1[1], 0.0], [56.0, 36.0, 0.0]), "{b:?}");
    // And over it by 2 mm, as a new operation would: passes from 2 mm before the part to 2 mm past it.
    run(&mut s, "cam.op.edit", json!({"op": "Face1", "limit": "over", "margin": 2}));
    let b = world_box(&mut s, "Setup1", "Face1");
    assert!(near([b.0[0], b.0[1], 0.0], [-2.0, 1.0, 0.0]) && near([b.1[0], b.1[1], 0.0], [62.0, 39.0, 0.0]), "{b:?}");
    for bad in [json!({"limit": "beside"}), json!({"margin": -1}), json!({"boundary": "table"})] {
        let mut p = bad.clone();
        p["op"] = json!("Face1");
        assert!(s.execute("cam.op.edit", &p).is_err(), "{bad}");
    }
    assert!(s.execute("cam.op.edit", &json!({"op": "Pocket1", "boundary": "part"})).unwrap_err().to_string().contains("no `boundary`"));
    run(&mut s, "cam.op.edit", json!({"op": "Face1", "boundary": "stock", "margin": null}));
    // One operation posts on its own; the setup posts them all.
    let alone = run(&mut s, "cam.post", json!({"op": "Pocket1"}))["gcode"].as_str().unwrap().to_string();
    assert!(
        alone.starts_with("(Untitled Setup1 Pocket1)") && alone.contains("(Pocket1:") && !alone.contains("(Face1:") && alone.ends_with("M30\n"),
        "{alone}"
    );
    assert!(gcode.contains("(Face1:") && gcode.contains("(Pocket1:"));
    assert!(s.execute("cam.post", &json!({"op": "Nope"})).is_err());
    // In the world the toolpath is where the part is.
    close(world_box(&mut s, "Setup1", "Pocket1").0[2], -4.0, 1e-9);
    // The simulation uses the setup's stock: the facing takes its top 2 mm off.
    let sim = run(&mut s, "cam.simulate", json!({}));
    close(sim["operations"][0]["removed_volume"].as_f64().unwrap(), 7000.0, 140.0);
    // (the faced area is back to the stock's)
    assert_eq!(sim["max_gouge"], 0.0);

    // More stock on top lifts the origin with it: the same floor is deeper in work coordinates.
    run(&mut s, "cam.setup.edit", json!({"setup": "Setup1", "stock": {"top": "2 mm + depth"}}));
    assert!(near(xyz(&work_frame(&mut s)["frame"]["origin"]), [-5.0, -5.0, 6.0]));
    close(lowest(&mut s, "Pocket1"), -10.0, 1e-9);
    // The middle of the part's top face, and the middle of the bottom of the stock.
    run(&mut s, "cam.setup.edit", json!({"setup": "Setup1", "origin": {"of": "part", "x": "center", "y": "center", "z": "max"}}));
    assert!(near(xyz(&work_frame(&mut s)["frame"]["origin"]), [30.0, 20.0, 0.0]));
    run(&mut s, "cam.setup.edit", json!({"setup": "Setup1", "origin": {"x": "center", "y": "center", "z": "min"}}));
    assert!(near(xyz(&work_frame(&mut s)["frame"]["origin"]), [30.0, 20.0, -10.0]));
    // A fixed world point still works, and what was not named was kept.
    run(&mut s, "cam.setup.edit", json!({"setup": "Setup1", "origin": [1, 2, 3], "name": "Top", "post": "lnc_atc"}));
    let setup = work_frame(&mut s);
    assert!(near(xyz(&setup["frame"]["origin"]), [1.0, 2.0, 3.0]));
    assert_eq!((setup["name"].as_str(), setup["post"].as_str(), setup["stock"]["side"].as_str()), (Some("Top"), Some("lnc_atc"), Some("5")));

    let before = s.doc.manufacture.clone();
    for bad in [
        json!({"axis": "q"}),
        json!({"axis": [0, 0, 0]}),
        json!({"origin": {"of": "table"}}),
        json!({"origin": {"x": "left"}}),
        json!({"origin": {"corner": 1}}),
        json!({"origin": "top"}),
        json!({"stock": {"side": -1}}),
        json!({"stock": 5}),
        json!({"post": "fanuc"}),
        json!({"name": "Top", "setup": "Nope"}),
    ] {
        let mut p = bad.clone();
        if p.get("setup").is_none() {
            p["setup"] = json!("Top");
        }
        assert!(s.execute("cam.setup.edit", &p).is_err(), "{bad}");
    }
    assert_eq!(s.doc.manufacture, before);
    // An origin on the box needs a body to put a box round.
    let mut empty = Session::default();
    assert!(empty.execute("cam.setup.create", &json!({"origin": {"of": "stock"}})).unwrap_err().to_string().contains("there is no body"));
}

#[test]
fn tool_axis_turns_the_setup() {
    let mut s = machined_plate();
    let contour = |setup: &str, point: [f64; 3]| json!({"setup": setup, "faces": [{"point": point}], "tool": 1, "spindle_rpm": 10000, "feed": 600, "ramp_angle": 0});
    // From below: the setup's +Z is world −Z, its X world X and its Y world −Y.
    run(&mut s, "cam.setup.create", json!({"name": "Bottom", "axis": "-z"}));
    let f = run(&mut s, "cam.list", json!({}))["setups"][1]["frame"].clone();
    assert!(near(xyz(&f["x"]), [1.0, 0.0, 0.0]) && near(xyz(&f["y"]), [0.0, -1.0, 0.0]) && near(xyz(&f["z"]), [0.0, 0.0, -1.0]), "{f}");
    // The plate's underside (world Z −10) is the top of this setup: 10 in work coordinates, cut down to 0.
    let made = run(&mut s, "cam.op.contour", contour("Bottom", [5.0, 5.0, -10.0]));
    close(made["lowest_z"].as_f64().unwrap(), 0.0, 1e-9);
    // In the world it runs round the plate 3 mm out, between its underside and its top.
    let b = world_box(&mut s, "Bottom", "Contour1");
    assert!(near(b.0, [-3.0, -3.0, -10.0]) && near(b.1, [63.0, 43.0, 0.0]), "{b:?}");
    // The pocket opens upwards: from below its floor points away, and only a contour may use such a face.
    assert!(s.execute("cam.op.pocket", &contour("Bottom", [30.0, 20.0, -4.0])).unwrap_err().to_string().contains("points away from the tool"));
    // A face on the side cannot be cut from above or below.
    assert!(s.execute("cam.op.contour", &contour("Bottom", [60.0, 20.0, -5.0])).unwrap_err().to_string().contains("not supported yet"));

    // From the side: +X is the tool axis, work X is world Y and work Y world Z.
    run(&mut s, "cam.setup.edit", json!({"setup": "Bottom", "axis": "+x", "name": "Side"}));
    let listed = run(&mut s, "cam.list", json!({}));
    assert!(
        listed["setups"][1]["operations"][0]["error"].as_str().unwrap().contains("not supported yet"),
        "the old operation no longer faces the tool"
    );
    run(&mut s, "cam.op.remove", json!({"setup": "Side", "op": "Contour1"}));
    run(&mut s, "cam.op.contour", contour("Side", [60.0, 20.0, -5.0]));
    // Round the 40 × 10 end face, 3 mm out, from X 60 back through the plate's length to X 0.
    let b = world_box(&mut s, "Side", "Contour1");
    assert!(near(b.0, [0.0, -3.0, -13.0]) && near(b.1, [60.0, 43.0, 3.0]), "{b:?}");
    // Any direction will do; a tilted one keeps work X level.
    run(&mut s, "cam.setup.edit", json!({"setup": "Side", "axis": [1, 0, 1]}));
    let f = run(&mut s, "cam.list", json!({}))["setups"][1]["frame"].clone();
    let (x, z) = (xyz(&f["x"]), xyz(&f["z"]));
    assert!(x[2].abs() < 1e-12 && near(z, [0.5f64.sqrt(), 0.0, 0.5f64.sqrt()]), "{f}");
}

#[test]
fn manufacture_is_saved_undone_and_reported_when_it_breaks() {
    let mut s = pocket_job(0.0, json!({}));
    run(&mut s, "cam.op.pocket", pocket_op());
    let length = run(&mut s, "cam.toolpath", json!({"points": false}))["operations"][0]["cut_length"].clone();

    let text = s.doc.to_json();
    assert!(text.contains(&format!("\"solidcraft/{}\"", solidcraft_doc::format::FORMAT)) && text.contains("\"manufacture\""));
    let reopened = solidcraft_doc::Document::from_json(&text).unwrap();
    assert_eq!(reopened.manufacture, s.doc.manufacture);
    let mut again = Session::new(reopened);
    assert_eq!(run(&mut again, "cam.toolpath", json!({"points": false}))["operations"][0]["cut_length"], length);
    // A design without manufacturing data does not mention it.
    assert!(!Session::default().doc.to_json().contains("manufacture"));

    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.manufacture.setups[0].operations.is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.manufacture.setups[0].operations.len(), 1);

    // An operation whose sketch is gone says so; it is not dropped and nothing panics.
    run(&mut s, "timeline.delete", json!({"feature": "Pocket"}));
    let listed = run(&mut s, "cam.list", json!({}));
    assert!(listed["setups"][0]["operations"][0]["error"].as_str().unwrap().contains("sketch"), "{listed}");
    assert!(s.execute("cam.post", &json!({})).is_err());
}

#[test]
fn operations_are_edited_in_place() {
    let mut s = pocket_job(0.0, json!({}));
    let made = run(&mut s, "cam.op.pocket", pocket_op());
    run(&mut s, "cam.tool.define", json!({"number": 2, "kind": "flat", "diameter": 4}));
    // Deeper, with the smaller tool, renamed; what is not named stays.
    let edited = run(&mut s, "cam.op.edit", json!({"op": "Pocket1", "bottom": -8, "tool": 2, "stepover": 1.5, "name": "Rough", "coolant": true}));
    assert_eq!((edited["operation"].clone(), edited["lowest_z"].clone()), (made["operation"].clone(), json!(-8.0)));
    let listed = run(&mut s, "cam.list", json!({}));
    let op = &listed["setups"][0]["operations"][0];
    assert_eq!(
        (op["name"].as_str(), op["tool"].as_u64(), op["spindle_rpm"].as_f64(), op["coolant"].as_bool()),
        (Some("Rough"), Some(2), Some(12000.0), Some(true))
    );
    assert_eq!((op["kind"].as_str(), op["inputs"]["stepover"].as_str(), op["inputs"]["climb"].as_bool()), (Some("pocket"), Some("1.5"), Some(true)));
    // The 4 mm tool runs 2 mm inside the walls.
    let world = run(&mut s, "cam.toolpath", json!({}));
    let min_x = world["operations"][0]["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p[3] == true)
        .map(|p| p[0].as_f64().unwrap())
        .fold(f64::INFINITY, f64::min);
    close(min_x, 2.0, 1e-6);
    // A height given as null follows the geometry again; here the sketch gives no bottom, so the edit is refused and nothing changes.
    let before = s.doc.manufacture.clone();
    let refused = |s: &mut Session, p: Value| s.execute("cam.op.edit", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} was accepted"));
    assert!(refused(&mut s, json!({"op": "Rough", "bottom": null})).contains("`bottom` is required"));
    assert!(refused(&mut s, json!({"op": "Rough", "tool": 9})).contains("no tool 9"));
    assert!(refused(&mut s, json!({"op": "Rough", "peck": 2})).contains("a pocket operation has no `peck`"));
    assert!(refused(&mut s, json!({"op": "Rough", "stepover": 5})).contains("stepover"));
    assert!(refused(&mut s, json!({"op": "Nope", "bottom": -1})).contains("no operation"));
    assert_eq!(s.doc.manufacture, before);
    run(&mut s, "cam.op.edit", json!({"op": "Rough", "top": 1, "retract": null}));
    assert_eq!(s.doc.manufacture.setups[0].operations[0].top.as_deref(), Some("1"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.manufacture, before);
}

#[test]
fn tools_carry_cutting_data_and_libraries_move_between_designs() {
    let mut s = pocket_job(0.0, json!({}));
    // A tool with its own speed and feeds: operations need not repeat them.
    run(
        &mut s,
        "cam.tool.define",
        json!({"number": 5, "kind": "flat", "diameter": 6, "flutes": 3, "spindle_rpm": 18000, "feed": 1500, "plunge_feed": 400, "description": "3-flute"}),
    );
    run(&mut s, "cam.op.pocket", json!({"sketch": "Pocket", "tool": 5, "bottom": -2}));
    let op = &s.doc.manufacture.setups[0].operations[0];
    assert_eq!((op.spindle_rpm, op.cut_feed, op.plunge_feed), (18000.0, 1500.0, 400.0));
    // Given values win; a tool without data needs them.
    run(&mut s, "cam.op.pocket", json!({"sketch": "Pocket", "tool": 5, "bottom": -2, "feed": 900}));
    let op = &s.doc.manufacture.setups[0].operations[1];
    assert_eq!((op.spindle_rpm, op.cut_feed, op.plunge_feed), (18000.0, 900.0, 400.0));
    let refused = s.execute("cam.op.pocket", &json!({"sketch": "Pocket", "tool": 1, "bottom": -2, "feed": 600})).unwrap_err().to_string();
    assert!(refused.contains("`spindle_rpm` is required: tool 1 has none of its own"), "{refused}");
    // Redefining a tool keeps the data that is not named; null clears it.
    run(&mut s, "cam.tool.define", json!({"number": 5, "kind": "flat", "diameter": 6, "feed": 1200, "plunge_feed": null}));
    let t = s.doc.manufacture.tool(5).unwrap().clone();
    assert_eq!((t.flutes, t.spindle_rpm, t.feed, t.plunge_feed), (3, Some(18000.0), Some(1200.0), None));
    // Chip load ties feed to speed and flutes: 18000 rev/min × 3 flutes × 0.02 mm = 1080 mm/min.
    let made =
        run(&mut s, "cam.tool.define", json!({"number": 8, "kind": "flat", "diameter": 6, "flutes": 3, "spindle_rpm": 18000, "chip_load": 0.02}));
    close(made["tool"]["feed"].as_f64().unwrap(), 1080.0, 1e-6);
    close(made["tool"]["chip_load"].as_f64().unwrap(), 0.02, 1e-9);
    // A listing works it out from what the tool has: tool 5 runs 1200 mm/min at 18000 with 3 flutes.
    let listed = run(&mut s, "cam.list", json!({}));
    let five = listed["tools"].as_array().unwrap().iter().find(|t| t["number"] == 5).unwrap();
    close(five["chip_load"].as_f64().unwrap(), 1200.0 / 54000.0, 1e-12);
    assert!(listed["tools"][0].get("chip_load").is_none(), "tool 1 has no speed or feed");
    // More flutes at the same chip load feed faster; a feed that contradicts the chip load is refused.
    let made = run(&mut s, "cam.tool.define", json!({"number": 8, "kind": "flat", "diameter": 6, "flutes": 4, "chip_load": 0.02}));
    close(made["tool"]["feed"].as_f64().unwrap(), 1440.0, 1e-6);
    let p = json!({"number": 8, "kind": "flat", "diameter": 6, "chip_load": 0.02, "feed": 900});
    assert!(s.execute("cam.tool.define", &p).unwrap_err().to_string().contains("disagree"));
    run(&mut s, "cam.tool.define", json!({"number": 8, "kind": "flat", "diameter": 6, "chip_load": 0.02, "feed": 1440}));
    assert!(
        s.execute("cam.tool.define", &json!({"number": 9, "kind": "flat", "diameter": 6, "chip_load": 0.02}))
            .unwrap_err()
            .to_string()
            .contains("needs a `spindle_rpm`")
    );
    run(&mut s, "cam.tool.remove", json!({"number": 8}));
    for bad in [
        json!({"flutes": 0}),
        json!({"flutes": 2.5}),
        json!({"feed": -1}),
        json!({"spindle_rpm": "fast"}),
        json!({"chip_load": 0, "spindle_rpm": 1000}),
    ] {
        let mut p = json!({"number": 6, "kind": "flat", "diameter": 6});
        for (k, v) in bad.as_object().unwrap() {
            p[k] = v.clone();
        }
        assert!(s.execute("cam.tool.define", &p).is_err(), "{bad}");
    }

    // The library goes to a file and into another design.
    let path = std::env::temp_dir().join(format!("solidcraft-tools-{}.json", std::process::id()));
    let path = path.to_string_lossy().to_string();
    assert_eq!(run(&mut s, "cam.tool.export", json!({"path": path}))["tools"], 2);
    let mut other = Session::default();
    run(&mut other, "cam.tool.define", json!({"number": 5, "kind": "drill", "diameter": 3}));
    let merged = run(&mut other, "cam.tool.import", json!({"path": path}));
    assert_eq!((merged["added"].clone(), merged["skipped"].clone()), (json!([1]), json!([5])));
    assert_eq!(other.doc.manufacture.tool(5).unwrap().diameter, 3.0);
    let merged = run(&mut other, "cam.tool.import", json!({"path": path, "replace": true}));
    assert_eq!(merged["replaced"], json!([1, 5]));
    assert_eq!(other.doc.manufacture.tools, s.doc.manufacture.tools);
    run(&mut other, "edit.undo", json!({}));
    assert_eq!(other.doc.manufacture.tool(5).unwrap().diameter, 3.0);
    // Files that are not tool libraries, or hold tools that cannot exist, are refused whole.
    for text in [
        "{}",
        "not json",
        r#"{"format": "solidcraft-tools/1", "tools": [{"number": 1, "kind": "flat_endmill", "diameter": -6, "flute_length": 10}]}"#,
    ] {
        std::fs::write(&path, text).unwrap();
        let before = other.doc.manufacture.clone();
        assert!(other.execute("cam.tool.import", &json!({"path": path})).is_err(), "{text}");
        assert_eq!(other.doc.manufacture, before);
    }
    let _ = std::fs::remove_file(&path);
}

/// A library file of this test's own.
fn library_file(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("solidcraft-lib-{name}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path.to_string_lossy().to_string()
}

#[test]
fn machine_library_tools_are_used_by_any_design_which_keeps_its_own_copy() {
    let lib = library_file("machine");
    let mut s = pocket_job(0.0, json!({}));
    // A library that does not exist yet is empty; the design's own tool is the only one about.
    let listed = run(&mut s, "cam.library.list", json!({"library": lib}));
    assert_eq!((listed["tools"].clone(), listed["only_in_design"][0]["number"].clone()), (json!([]), json!(1)));
    // A tool with everything an operation starts from.
    let rougher = json!({"library": lib, "number": 7, "kind": "flat", "diameter": 6, "description": "Rougher", "flutes": 3,
        "spindle_rpm": 16000, "feed": 1400, "plunge_feed": 350, "stepdown": 1.5, "stepover": 2});
    run(&mut s, "cam.library.define", rougher);
    assert!(s.doc.manufacture.tool(7).is_none(), "defining a library tool does not touch the design");
    assert_eq!(run(&mut s, "cam.library.list", json!({"library": lib}))["tools"][0]["design"], "absent");

    // An operation names only the tool: speed, feeds, stepdown and stepover are the tool's.
    run(&mut s, "cam.op.pocket", json!({"library": lib, "sketch": "Pocket", "tool": 7, "bottom": -3}));
    let op = s.doc.manufacture.setups[0].operations[0].clone();
    assert_eq!((op.spindle_rpm, op.cut_feed, op.plunge_feed, op.stepdown.as_str()), (16000.0, 1400.0, 350.0, "1.5 mm"));
    assert!(matches!(&op.kind, solidcraft_doc::manufacture::CamOperationKind::Pocket { stepover, .. } if stepover == "2 mm"));
    // The design now has its own copy of the tool, the same as the library's.
    assert_eq!(s.doc.manufacture.tool(7).map(|t| (t.diameter, t.flutes)), Some((6.0, 3)));
    assert_eq!(run(&mut s, "cam.library.list", json!({"library": lib}))["tools"][0]["design"], "same");
    // Each operation's values are its own: changed on one, they change nothing else.
    run(&mut s, "cam.op.edit", json!({"op": "Pocket1", "feed": 900, "spindle_rpm": 12000, "stepdown": 3}));
    run(&mut s, "cam.op.pocket", json!({"library": lib, "sketch": "Pocket", "tool": 7, "bottom": -3, "plunge_feed": 100}));
    let ops = &s.doc.manufacture.setups[0].operations;
    assert_eq!((ops[0].cut_feed, ops[0].spindle_rpm, ops[0].stepdown.as_str()), (900.0, 12000.0, "3"));
    assert_eq!((ops[1].cut_feed, ops[1].spindle_rpm, ops[1].plunge_feed), (1400.0, 16000.0, 100.0));
    assert_eq!(s.doc.manufacture.tool(7).and_then(|t| t.feed), Some(1400.0), "nor the tool");

    // The library's tool becomes 8 mm: this design cuts as before until its copy is updated.
    let before = lowest_x(&mut s);
    close(before, 3.0, 1e-6);
    run(&mut s, "cam.library.define", json!({"library": lib, "number": 7, "kind": "flat", "diameter": 8}));
    assert_eq!(run(&mut s, "cam.library.list", json!({"library": lib}))["tools"][0]["design"], "differs");
    close(lowest_x(&mut s), 3.0, 1e-6);
    assert_eq!(run(&mut s, "cam.tool.update", json!({"library": lib}))["updated"], json!([7]));
    close(lowest_x(&mut s), 4.0, 1e-6);
    assert_eq!(run(&mut s, "cam.tool.update", json!({"library": lib}))["updated"], json!([]));
    // The redefinition kept what it did not name: cutting data, description, flute length.
    let t = s.doc.manufacture.tool(7).cloned().unwrap();
    assert_eq!((t.spindle_rpm, t.stepover, t.description.as_str(), t.flute_length), (Some(16000.0), Some(2.0), "Rougher", 18.0));
    run(&mut s, "edit.undo", json!({}));
    close(lowest_x(&mut s), 3.0, 1e-6);

    // Another design on this machine sees the same library.
    let mut other = pocket_job(0.0, json!({}));
    run(&mut other, "cam.op.pocket", json!({"library": lib, "sketch": "Pocket", "tool": 7, "bottom": -3}));
    assert_eq!(other.doc.manufacture.tool(7).map(|t| t.diameter), Some(8.0));
    // A tool that cannot cut the pocket is not copied in on the way to finding that out.
    run(&mut other, "cam.library.define", json!({"library": lib, "number": 9, "kind": "flat", "diameter": 50, "spindle_rpm": 1000, "feed": 100}));
    assert!(
        other
            .execute("cam.op.pocket", &json!({"library": lib, "sketch": "Pocket", "tool": 9, "bottom": -3}))
            .unwrap_err()
            .to_string()
            .contains("does not fit")
    );
    assert!(other.doc.manufacture.tool(9).is_none());

    // A design's own tool goes into the library; library files move between machines.
    assert_eq!(run(&mut s, "cam.library.add", json!({"library": lib, "number": 1}))["added"], json!([1]));
    let file = library_file("exported");
    assert_eq!(run(&mut s, "cam.library.export", json!({"library": lib, "path": file}))["tools"], 3);
    let elsewhere = library_file("elsewhere");
    run(&mut s, "cam.library.define", json!({"library": elsewhere, "number": 7, "kind": "drill", "diameter": 3}));
    let merged = run(&mut s, "cam.library.import", json!({"library": elsewhere, "path": file}));
    assert_eq!((merged["added"].clone(), merged["skipped"].clone()), (json!([1, 9]), json!([7])));
    run(&mut s, "cam.library.remove", json!({"library": elsewhere, "number": 9}));
    let numbers: Vec<u64> = run(&mut s, "cam.library.list", json!({"library": elsewhere}))["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [1, 7]);
    assert!(s.execute("cam.library.remove", &json!({"library": elsewhere, "number": 9})).is_err());
    // A damaged library is reported, never read as empty and written over.
    std::fs::write(&elsewhere, "{ not a library").unwrap();
    for (cmd, p) in [
        ("cam.library.list", json!({})),
        ("cam.library.define", json!({"number": 2, "kind": "flat", "diameter": 3})),
        ("cam.library.add", json!({"all": true})),
    ] {
        let mut p = p;
        p["library"] = json!(elsewhere);
        assert!(s.execute(cmd, &p).unwrap_err().to_string().contains("not a tool library"), "{cmd}");
    }
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "{ not a library");
    for f in [lib, file, elsewhere] {
        let _ = std::fs::remove_file(f);
    }
}

/// Lowest X the first operation cuts at, in the world.
fn lowest_x(s: &mut Session) -> f64 {
    let v = run(s, "cam.toolpath", json!({}));
    v["operations"][0]["points"].as_array().unwrap().iter().filter(|p| p[3] == true).map(|p| p[0].as_f64().unwrap()).fold(f64::INFINITY, f64::min)
}

#[test]
fn what_cannot_be_cut_is_refused() {
    let mut s = pocket_job(0.0, json!({}));
    let refused =
        |s: &mut Session, id: &str, p: Value| s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{id} {p} was accepted"));
    let with = |k: &str, v: Value| {
        let mut p = pocket_op();
        p[k] = v;
        p
    };
    assert!(refused(&mut s, "cam.op.pocket", with("tool", json!(7))).contains("no tool 7"));
    assert!(refused(&mut s, "cam.op.pocket", with("stepover", json!(7))).contains("stepover"));
    assert!(refused(&mut s, "cam.op.pocket", with("bottom", json!(5))).contains("heights"));
    assert!(refused(&mut s, "cam.op.pocket", with("sketch", json!("Nope"))).contains("no sketch"));
    assert!(refused(&mut s, "cam.op.pocket", with("setup", json!("Nope"))).contains("no setup"));
    run(&mut s, "cam.tool.define", json!({"number": 9, "kind": "flat", "diameter": 50}));
    assert!(refused(&mut s, "cam.op.pocket", with("tool", json!(9))).contains("does not fit"));
    assert!(refused(&mut s, "cam.setup.create", json!({"post": "fanuc"})).contains("unknown post"));
    assert!(refused(&mut s, "cam.post", json!({})).contains("no enabled operation"));
    // A sketch that does not face the tool.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(refused(&mut s, "cam.op.pocket", with("sketch", json!("Side"))).contains("not supported yet"));
    assert!(s.doc.manufacture.setups[0].operations.is_empty(), "nothing refused was added");
    // A post definition with a template the writer does not know.
    run(&mut s, "cam.op.pocket", pocket_op());
    let mut custom = serde_json::to_value(solidcraft_cam::Post::grbl()).unwrap();
    custom["header"] = json!(["G21", "{password}"]);
    assert!(refused(&mut s, "cam.post", json!({"post": custom})).contains("placeholder"));
}

#[test]
fn hostile_cam_params_never_panic() {
    let lib = library_file("hostile");
    let mut s = pocket_job(0.0, json!({}));
    run(&mut s, "cam.op.pocket", pocket_op());
    let hostile = [
        json!(null),
        json!(-1),
        json!(0),
        json!(1e308),
        json!(-1e308),
        json!(1e-308),
        json!("NaN"),
        json!("1/0"),
        json!(""),
        json!("x".repeat(5000)),
        json!([]),
        json!({}),
        json!([1e308, -1e308, 1e308]),
        json!(true),
        json!(18446744073709551615u64),
    ];
    let commands = [
        "cam.op.edit",
        "cam.op.move",
        "cam.simulate",
        "cam.setup.edit",
        "cam.tool.import",
        "cam.tool.export",
        "cam.tool.update",
        "cam.library.list",
        "cam.library.define",
        "cam.library.remove",
        "cam.library.add",
        "cam.library.import",
        "cam.library.export",
        "cam.tool.define",
        "cam.tool.remove",
        "cam.setup.create",
        "cam.op.face",
        "cam.op.contour",
        "cam.op.pocket",
        "cam.op.drill",
        "cam.op.remove",
        "cam.op.set_enabled",
        "cam.toolpath",
        "cam.post",
        "cam.list",
    ];
    let keys = [
        "number",
        "kind",
        "diameter",
        "flute_length",
        "origin",
        "post",
        "setup",
        "sketch",
        "profiles",
        "tool",
        "spindle_rpm",
        "feed",
        "plunge_feed",
        "bottom",
        "top",
        "retract",
        "clearance",
        "stepdown",
        "stepover",
        "stock_to_leave",
        "ramp_angle",
        "faces",
        "to",
        "by",
        "limit",
        "margin",
        "boundary",
        "cell",
        "stock",
        "axis",
        "side",
        "peck",
        "dwell",
        "op",
        "name",
        "points",
    ];
    for cmd in commands {
        for key in keys {
            for value in &hostile {
                let mut p = pocket_op();
                p["number"] = json!(3);
                p["kind"] = json!("flat");
                p["op"] = json!("Pocket1");
                p["library"] = json!(lib);
                p["diameter"] = json!(4);
                p[key] = value.clone();
                if let Err(e) = s.execute(cmd, &p) {
                    assert!(!matches!(e, crate::EngineError::Internal(..)), "{cmd} {key}={value}: {e}");
                }
            }
        }
    }
}

#[test]
fn vcarve_from_a_sketch_posts_varying_z_and_clears_the_middle() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "v", "diameter": 6, "included_angle": 90}));
    // A new V bit derives the longest flute its cone allows: 3 mm for a 6 mm 90° bit.
    let tool = s.doc.manufacture.tool(1).cloned().unwrap();
    assert_eq!((tool.kind, tool.included_angle, tool.tip_diameter), (solidcraft_cam::ToolKind::VBit, Some(90.0), Some(0.0)));
    close(tool.flute_length, 3.0, 1e-9);
    run(&mut s, "cam.setup.create", json!({}));

    let made = run(&mut s, "cam.op.vcarve", json!({"sketch": "Plate", "tool": 1, "spindle_rpm": 12000, "feed": 600, "depth_limit": 3}));
    assert_eq!(made["name"], "V-Carve1");
    close(made["lowest_z"].as_f64().unwrap(), -3.0, 1e-9);
    let listed = run(&mut s, "cam.list", json!({}));
    let op = &listed["setups"][0]["operations"][0];
    assert_eq!(op["kind"], "v-carve");
    assert_eq!(op["inputs"]["depth_limit"], "3");
    // Nothing warning: the rings reach the middle, which is cleared flat at the limit.
    assert_eq!(op.get("warnings"), None);
    // cam.toolpath reports the same warnings, as lines, for a v-carve too.
    let shown = run(&mut s, "cam.toolpath", json!({"points": false}));
    assert_eq!(shown["operations"][0].get("warnings"), None);

    // The G-code follows the rings with a varying Z, down to the middle at the depth limit.
    let posted = run(&mut s, "cam.post", json!({}));
    assert_eq!(posted.get("warnings"), None);
    let gcode = posted["gcode"].as_str().unwrap();
    let pts = cuts(gcode);
    let zs: std::collections::BTreeSet<i64> = pts.iter().map(|p| (p.z * 1000.0).round() as i64).collect();
    assert!(zs.len() > 3, "expected varying Z, got {zs:?}");
    let lowest = pts.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    close(lowest, -3.0, 1e-6);
    let at_the_limit: Vec<_> = pts.iter().filter(|p| (p.z + 3.0).abs() < 1e-6).collect();
    // 6 mm 90° bit, 3 mm of it, leaves 6 mm of flat middle: the rings cover the middle at the
    // limit instead of stopping at the wall the bit reaches, so points at −3 straddle its centre
    // (the sample keeps segment ends, not the middles of its long sides).
    assert!(
        at_the_limit.iter().any(|p| (p.y - 15.0).abs() < 0.5 && p.x < 20.0) && at_the_limit.iter().any(|p| (p.y - 15.0).abs() < 0.5 && p.x > 20.0),
        "the middle is not cleared at the depth limit"
    );

    // A missing, non-positive, over-long, or disagreeing depth limit is refused.
    assert!(s.execute("cam.op.vcarve", &json!({"sketch": "Plate", "tool": 1})).is_err());
    assert!(s.execute("cam.op.vcarve", &json!({"sketch": "Plate", "tool": 1, "depth_limit": 0})).is_err());
    assert!(s.execute("cam.op.vcarve", &json!({"sketch": "Plate", "tool": 1, "spindle_rpm": 12000, "feed": 600, "depth_limit": 4})).is_err());
    assert!(
        s.execute("cam.op.vcarve", &json!({"sketch": "Plate", "tool": 1, "spindle_rpm": 12000, "feed": 600, "depth_limit": 2, "bottom": -1}))
            .is_err()
    );
}

#[test]
fn engagement_measures_a_pocket_path_and_says_what_it_cannot_measure() {
    let mut s = pocket_job(0.0, json!({}));
    run(&mut s, "cam.op.pocket", pocket_op());
    let r = run(&mut s, "cam.engagement", json!({}));
    assert_eq!(r["checked"], "engagement-checked");
    assert_eq!(r["limit_deg"], 90.0);
    let op = &r["operations"][0];
    assert_eq!(op["name"], "Pocket1");
    assert_eq!(op["kind"], "pocket");
    assert_eq!(op["tool"], 1);
    // The 6 mm tool runs rings inside the walls: a pass through the middle ploughs a full slot.
    let moves = op["moves"].as_array().unwrap();
    let cut = moves.iter().filter(|m| m["kind"] == "cut").filter_map(|m| m["max_arc_deg"].as_f64()).fold(0.0, f64::max);
    close(cut, 180.0, 1.0);
    // Going straight down in virgin material is the worst of all: the whole rim cuts, so it is
    // the operation's own maximum and the depth a full diameter.
    let plunge = moves.iter().find(|m| m["kind"] == "plunge").unwrap_or_else(|| panic!("no plunge in {op}"));
    close(plunge["max_arc_deg"].as_f64().unwrap(), 360.0, 1.0);
    close(op["max_arc_deg"].as_f64().unwrap(), 360.0, 1.0);
    close(op["max_depth"].as_f64().unwrap(), 6.0, 0.2);
    assert!(op["over_limit"].as_u64().unwrap() > 0, "{op}");
    // Every move has a sample and a place in the world.
    for m in moves {
        assert!(m["samples"].as_u64().unwrap() >= 1, "{m}");
        assert_eq!(m["at"].as_array().map(Vec::len), Some(3), "{m}");
    }
    // Nothing is over a limit of a full turn, and one operation can be asked for alone.
    let loose = run(&mut s, "cam.engagement", json!({"limit": "360 deg", "op": "Pocket1"}));
    assert_eq!(loose["operations"].as_array().map(Vec::len), Some(1));
    assert_eq!(loose["operations"][0]["over_limit"], 0);
    assert_eq!(loose["limit_deg"], 360.0);
    // A contour outside its profiles cuts the material around them, which this does not model.
    run(
        &mut s,
        "cam.op.contour",
        json!({"sketch": "Pocket", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 5, "side": "outside"}),
    );
    let refused = s.execute("cam.engagement", &json!({"op": "Contour1"})).unwrap_err().to_string();
    assert!(refused.contains("outside"), "{refused}");
    // And an operation that is not there is named.
    let missing = s.execute("cam.engagement", &json!({"op": "Nope"})).unwrap_err().to_string();
    assert!(missing.contains("no operation `Nope`"), "{missing}");
}

/// A 40 × 30 rectangle with a 5 mm circle at its centre: the circle is a profile of its own
/// and one of the rectangle's holes. A 6 mm end mill and a setup.
fn island_job() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Island"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    s
}

/// The closest cutting move comes to `centre` in the plane.
fn closest_cut(pts: &[cad_values::Vec3], centre: [f64; 2]) -> f64 {
    pts.iter().map(|p| ((p.x - centre[0]).det_powi(2) + (p.y - centre[1]).det_powi(2)).sqrt()).fold(f64::INFINITY, f64::min)
}

/// The cuts of the only operation of a one-setup design.
fn only_cuts(s: &mut Session) -> Vec<cad_values::Vec3> {
    let gcode = run(s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    cuts(&gcode)
}

#[test]
fn a_profile_inside_another_selected_profile_is_an_island() {
    const CENTRE: [f64; 2] = [20.0, 15.0];
    let mut s = island_job();
    let all = run(
        &mut s,
        "cam.op.pocket",
        json!({"sketch": "Island", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 2.5, "stepover": 2.5}),
    );
    // The 6 mm tool keeps its radius clear of the 5 mm island: at least 8 mm from its centre.
    // Filling the circle in (the rectangle's hole) puts a pass 2 mm from the centre.
    let near = closest_cut(&only_cuts(&mut s), CENTRE);
    assert!(near >= 8.0 - 1e-6, "a cutting move {near} mm from the island's centre cuts through it");
    // The rectangle alone already carries the circle as a hole: the same area, the same path.
    run(&mut s, "cam.op.remove", json!({"op": "Pocket1"}));
    let one = run(
        &mut s,
        "cam.op.pocket",
        json!({"sketch": "Island", "profiles": [0], "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 2.5, "stepover": 2.5}),
    );
    close(one["cut_length"].as_f64().unwrap(), all["cut_length"].as_f64().unwrap(), 1e-6);
    // Selecting the rectangle alone leaves the island where it was: 8 mm from the centre.
    close(closest_cut(&only_cuts(&mut s), CENTRE), 8.0, 1e-4);
}

#[test]
fn disjoint_selected_profiles_are_both_cut() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Two"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 0], "p1": [50, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    run(
        &mut s,
        "cam.op.pocket",
        json!({"sketch": "Two", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 2.5, "stepover": 2.5}),
    );
    let pts = only_cuts(&mut s);
    // 3 mm inside both 20 × 10 rectangles: one pass each at x 3…17 and x 33…47, y 3…7.
    let inside = |p: &cad_values::Vec3, x0: f64, x1: f64| p.x >= x0 - 1e-4 && p.x <= x1 + 1e-4 && p.y >= 3.0 - 1e-4 && p.y <= 7.0 + 1e-4;
    assert!(pts.iter().any(|p| inside(p, 3.0, 17.0)), "the left profile is not cut: {pts:?}");
    assert!(pts.iter().any(|p| inside(p, 33.0, 47.0)), "the right profile is not cut: {pts:?}");
}

#[test]
fn a_profile_a_kept_region_carries_as_a_hole_is_not_a_second_area() {
    use cad_values::{Loop2, Region2, Vec2};
    use solidcraft_geom::prelude::*;
    let rect = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 30.0), Vec2::new(0.0, 30.0)]);
    let circle = Loop2::circle(Vec2::new(20.0, 15.0), 5.0);
    // The rectangle carries the circle as its hole: that hole is where the operation leaves the
    // island uncut, so the circle is not a second area.
    let out = super::cut_regions(vec![
        Region2 { outer: rect.clone(), holes: vec![circle.reversed()] },
        Region2 { outer: circle.clone(), holes: Vec::new() },
    ]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].holes.len(), 1);
    // A profile the other one does not carry as a hole is an area of its own: nothing is added
    // (the doc crate cannot make such a sketch, so the pair is handed in directly).
    let both = super::cut_regions(vec![Region2 { outer: rect, holes: Vec::new() }, Region2 { outer: circle.clone(), holes: Vec::new() }]);
    assert_eq!(both.len(), 2);
    assert!(both.iter().all(|r| r.holes.is_empty()), "no hole is added");
    // A washer in a plate's hole: the plate carries the r = 10 as its hole, the r = 10 region
    // carries the r = 5, and the r = 5 disc is still material — it is the hole of a region that
    // is itself dropped, not a hole of the plate.
    let plate = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(60.0, 0.0), Vec2::new(60.0, 40.0), Vec2::new(0.0, 40.0)]);
    let hole = Loop2::circle(Vec2::new(20.0, 15.0), 10.0);
    let washer = Loop2::circle(Vec2::new(20.0, 15.0), 5.0);
    let kept = super::cut_regions(vec![
        Region2 { outer: plate, holes: vec![hole.reversed()] },
        Region2 { outer: hole, holes: vec![washer.reversed()] },
        Region2 { outer: washer, holes: Vec::new() },
    ]);
    assert_eq!(kept.len(), 2, "the plate and the washer");
    let areas: Vec<f64> = kept.iter().map(|r| r.area()).collect();
    // The plate is its hole taken out (60 × 40 − π · 10²) and the washer is whole (π · 5²):
    // no hole inside a hole.
    assert!((areas[0] - 2085.8407).abs() < 1e-3, "plate area {areas:?}");
    assert!((areas[1] - 78.5398).abs() < 1e-3, "washer area {areas:?}");
    assert_eq!(kept[0].holes.len(), 1);
}

/// A 60 × 40 plate with an r = 10 hole and an r = 5 washer in it, both at (20, 15).
fn washer_job() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Washer"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 10}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    s
}

/// A 80 × 60 plate with an r = 15 hole and an r = 7 island in the hole, both at (40, 30).
fn three_level_job() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Three"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 60]}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 30], "radius": 15}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 30], "radius": 7}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    s
}

/// A 40 × 30 rectangle with two r = 3 holes at (34, 15) and (27, 15): 14 and 7 mm from the
/// rectangle's centre (20, 15). A 5 mm drill (the holes are 6 mm).
fn two_holes_job() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.circle.center", json!({"center": [34, 15], "radius": 3}));
    run(&mut s, "sketch.circle.center", json!({"center": [27, 15], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.tool.define", json!({"number": 2, "kind": "drill", "diameter": 5}));
    run(&mut s, "cam.setup.create", json!({}));
    s
}

/// A pocket of `sketch` (all profiles unless `profiles` is null) on the 6 mm tool 1.
fn sketch_pocket(s: &mut Session, sketch: &str, profiles: Value) -> Value {
    let mut p = json!({"sketch": sketch, "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 2.5, "stepover": 2.5});
    if !profiles.is_null() {
        p["profiles"] = profiles;
    }
    run(s, "cam.op.pocket", p)
}

#[test]
fn a_washer_inside_a_plate_hole_is_still_cut() {
    let from = |q: &cad_values::Vec3| ((q.x - 20.0).det_powi(2) + (q.y - 15.0).det_powi(2)).sqrt();
    let mut s = washer_job();
    let all = sketch_pocket(&mut s, "Washer", Value::Null);
    let pts = only_cuts(&mut s);
    // The washer is material inside the plate's hole: it is cut, with its own rings a tool
    // radius inside its edge (nearest 2.0 mm from its centre). It was dropped before, leaving
    // the plate's path alone.
    let inside = pts.iter().filter(|q| from(q) < 5.0 - 1e-9).count();
    assert!(inside > 300, "the washer is not cut: {inside} cutting points inside it");
    // Nothing outside it comes closer than a tool radius to its edge: the plate's hole wall
    // keeps the plate's rings at 13 mm from the centre (R + the hole's radius).
    assert!(pts.iter().all(|q| from(q) < 5.0 - 1e-9 || from(q) >= 13.0 - 1e-6), "a cut between the washer and the hole wall");
    close(all["cut_length"].as_f64().unwrap(), 1791.3444, 1e-3);
    // The washer alone and the plate alone add up to the whole selection, and selecting both
    // profiles gives exactly the default selection's path.
    run(&mut s, "cam.op.remove", json!({"op": "Pocket1"}));
    let plate = sketch_pocket(&mut s, "Washer", json!([0]));
    close(plate["cut_length"].as_f64().unwrap(), 1659.0565, 1e-3);
    assert!(only_cuts(&mut s).iter().all(|q| from(q) >= 13.0 - 1e-6), "the plate alone cuts the washer");
    run(&mut s, "cam.op.remove", json!({"op": "Pocket1"}));
    let disc = sketch_pocket(&mut s, "Washer", json!([2]));
    close(disc["cut_length"].as_f64().unwrap(), 132.2880, 1e-3);
    close(plate["cut_length"].as_f64().unwrap() + disc["cut_length"].as_f64().unwrap(), all["cut_length"].as_f64().unwrap(), 1e-3);
    run(&mut s, "cam.op.remove", json!({"op": "Pocket1"}));
    let pair = sketch_pocket(&mut s, "Washer", json!([0, 2]));
    close(pair["cut_length"].as_f64().unwrap(), all["cut_length"].as_f64().unwrap(), 1e-9);
}

#[test]
fn an_island_inside_a_hole_is_still_cut() {
    let from = |q: &cad_values::Vec3| ((q.x - 40.0).det_powi(2) + (q.y - 30.0).det_powi(2)).sqrt();
    let mut s = three_level_job();
    let all = sketch_pocket(&mut s, "Three", Value::Null);
    let pts = only_cuts(&mut s);
    // A (80 × 60) minus its r = 15 hole B, plus the r = 7 island C inside B, which is material
    // of its own. The annulus between B and C is not selected as material and is not cut.
    assert!(pts.iter().filter(|q| from(q) < 7.0 - 1e-9).count() > 300, "C is not cut");
    assert_eq!(pts.iter().filter(|q| (7.0..15.0).contains(&from(q))).count(), 0, "the annulus is cut");
    assert!(pts.iter().any(|q| from(q) >= 15.0), "A is not cut");
    close(all["cut_length"].as_f64().unwrap(), 4234.9909, 1e-3);
    run(&mut s, "cam.op.remove", json!({"op": "Pocket1"}));
    let pair = sketch_pocket(&mut s, "Three", json!([0, 2]));
    close(pair["cut_length"].as_f64().unwrap(), all["cut_length"].as_f64().unwrap(), 1e-9);
}

#[test]
fn a_drill_takes_every_selected_profile() {
    let mut s = two_holes_job();
    run(&mut s, "cam.op.drill", json!({"sketch": "Holes", "tool": 2, "spindle_rpm": 3000, "feed": 150, "plunge_feed": 150, "bottom": -10}));
    let gcode = run(&mut s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    let mut at: Vec<(f64, f64)> = Vec::new();
    for m in solidcraft_cam::parse(&gcode).unwrap() {
        let Some(to) = m.target() else { continue };
        if matches!(m, Move::Feed { .. }) && to.z < -5.0 && !at.iter().any(|(x, y)| (*x - to.x).abs() < 1e-6 && (*y - to.y).abs() < 1e-6) {
            at.push((to.x, to.y));
        }
    }
    let mut from: Vec<f64> = at.iter().map(|(x, y)| ((x - 20.0).det_powi(2) + (y - 15.0).det_powi(2)).sqrt()).collect();
    from.sort_by(f64::total_cmp);
    // The rectangle's own centre, then the two holes 7 and 14 mm from it: a drill still takes
    // every selected profile, including the ones the pocket now leaves as islands.
    assert_eq!(from.len(), 3, "drilled at {at:?}");
    for (got, want) in from.iter().zip([0.0, 7.0, 14.0]) {
        close(*got, want, 1e-6);
    }
}

#[test]
fn a_contour_outside_the_plate_never_enters_its_hole() {
    let mut s = washer_job();
    run(
        &mut s,
        "cam.op.contour",
        json!({"sketch": "Washer", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 5, "side": "outside", "ramp_angle": 0}),
    );
    let pts = only_cuts(&mut s);
    let from = |q: &cad_values::Vec3| ((q.x - 20.0).det_powi(2) + (q.y - 15.0).det_powi(2)).sqrt();
    // Round the plate only. The plate's r = 10 hole leaves a 5 mm gap to the washer's edge and
    // the tool is 6 mm, so the pass that would run round the hole from inside (at 7 mm, two tool
    // radii short of 13) is not kept: it would gouge the washer. An island that is the plate's
    // hole is not a separate part for the plate's outside contour; the washer is a part, but the
    // plate's hole leaves no room for a pass round it either. Nothing is cut inside the hole.
    assert!(pts.iter().all(|q| from(q) > 10.0), "a cut inside the plate's hole");
    close(run(&mut s, "cam.list", json!({}))["setups"][0]["operations"][0]["toolpath"]["cut_length"].as_f64().unwrap(), 225.8496, 1e-3);
}
/// A 24 × 18 rectangle sketched on XY, a 6 mm end mill and a setup: small enough that an
/// engagement-driven plan stays quick in the test profile.
fn engagement_job() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [24, 18]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    s
}

/// One 2 mm deep level, with the defaults for every engagement parameter.
fn engagement_op() -> Value {
    json!({"sketch": "Pocket", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -2, "stepdown": 2})
}

#[test]
fn an_engagement_driven_operation_is_created_posted_and_verified() {
    let mut s = engagement_job();
    let made = run(&mut s, "cam.op.engagement_driven", engagement_op());
    assert_eq!(made["name"], "Engagement1");
    assert!(made["operation"].as_u64().is_some());
    // Creating checks and stores; it does not work out the path, so there are no path stats.
    assert!(made.get("cut_length").is_none() && made.get("moves").is_none() && made.get("rest_area").is_none(), "{made}");
    assert!(made.get("warnings").is_none(), "{made}");
    // The parameters are saved; the path is not.
    let op = &s.doc.manufacture.setups[0].operations[0];
    let solidcraft_doc::manufacture::CamOperationKind::EngagementDriven { max_arc, climb, max_steps, .. } = &op.kind else {
        panic!("not an engagement-driven operation");
    };
    assert_eq!((max_arc.as_str(), *climb, max_steps.as_str()), ("90 deg", true, "5000"));
    let saved = s.doc.to_json();
    assert!(saved.contains("\"engagement_driven\""), "{saved}");
    // The reads work out the path: listed with its kind, its toolpath's lengths and the rest.
    let listed = run(&mut s, "cam.list", json!({}));
    let first = &listed["setups"][0]["operations"][0];
    assert_eq!(first["kind"], "engagement-driven");
    assert!(first["toolpath"]["cut_length"].as_f64().is_some_and(|v| v > 0.0), "{listed}");
    assert!(first["rest_area"].as_f64().is_some_and(|v| v > 0.0), "{listed}");
    // Every kind reports its warnings the same way: a list of lines, beside the rest.
    let warnings = first["warnings"].as_array().unwrap_or_else(|| panic!("no warnings in {listed}"));
    assert!(!warnings.is_empty() && warnings.iter().all(|w| w.as_str().is_some_and(|w| w.contains("cannot reach"))), "{listed}");
    // cam.toolpath reports the same path, the same rest and the same warnings.
    let shown = run(&mut s, "cam.toolpath", json!({"points": false}));
    assert_eq!(shown["operations"][0]["cut_length"], first["toolpath"]["cut_length"]);
    assert_eq!(shown["operations"][0]["rest_area"], first["rest_area"]);
    assert_eq!(shown["operations"][0]["warnings"], first["warnings"]);
    // Posting writes the program, it reads back, and the path is safe by the reader's rules.
    let gcode = run(&mut s, "cam.post", json!({}))["gcode"].as_str().unwrap().to_string();
    assert!(gcode.contains("Engagement1: T1 D6 flat end mill"), "{gcode}");
    let moves = solidcraft_cam::parse(&gcode).unwrap();
    let heights = solidcraft_cam::Heights { clearance: 10.0, retract: 2.0, top: 0.0, bottom: -2.0 };
    solidcraft_cam::verify(&Toolpath { moves }, &heights).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn engagement_driven_rest_is_reported_where_the_tool_cannot_reach() {
    // A round pocket is reached everywhere: nothing is left.
    let mut round = Session::default();
    run(&mut round, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut round, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut round, "sketch.finish", json!({}));
    run(&mut round, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut round, "cam.setup.create", json!({}));
    run(&mut round, "cam.op.engagement_driven", engagement_op());
    // What an exactly reached pocket still reports is the exact offset's own hairline rim, a
    // fraction of a square millimetre — not material the cutter could have taken.
    let listed = run(&mut round, "cam.list", json!({}));
    let rim = listed["setups"][0]["operations"][0]["rest_area"].as_f64().unwrap_or_else(|| panic!("no rest_area in {listed}"));
    assert!(rim < 0.5, "{listed}");
    // A rectangle's four sharp corners are outside the cutter's reach: the rest is exactly those
    // corners, (4 − π)·R² for the 3 mm radius, with the warning that names them.
    let mut s = engagement_job();
    run(&mut s, "cam.op.engagement_driven", engagement_op());
    let listed = run(&mut s, "cam.list", json!({}));
    let op = &listed["setups"][0]["operations"][0];
    let rest = op["rest_area"].as_f64().unwrap_or_else(|| panic!("no rest_area in {listed}"));
    close(rest, (4.0 - std::f64::consts::PI) * 9.0, 0.05);
    assert!(rest > rim * 20.0, "the round pocket leaves {rim} and the rectangle {rest}");
    assert!(op["warnings"].as_array().is_some_and(|w| !w.is_empty()), "{listed}");
    assert!(op["warnings"][0].as_str().is_some_and(|w| w.contains("cannot reach")), "{listed}");
}

#[test]
fn an_engagement_driven_clearing_passes_a_selected_island_through() {
    // A 40 x 30 pocket with a 5 mm radius round island in it. With the default `profiles: all` a
    // profile inside another selected profile is an island (#15): the rectangle carries the circle
    // as its hole, no cutting move enters it, and the path is exactly the one selecting the
    // rectangle alone gives.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    run(&mut s, "cam.op.engagement_driven", engagement_op());
    let listed = run(&mut s, "cam.list", json!({}));
    let op = &listed["setups"][0]["operations"][0];
    // The corner rest remains; the island is not cut into.
    close(op["rest_area"].as_f64().unwrap_or_else(|| panic!("no rest_area in {listed}")), (4.0 - std::f64::consts::PI) * 9.0, 0.05);
    let all = run(&mut s, "cam.toolpath", json!({}));
    let all_points = all["operations"][0]["points"].as_array().unwrap_or_else(|| panic!("no points in {all}")).clone();
    let nearest = all_points
        .iter()
        .filter(|q| q[3] == true)
        .map(|q| {
            let (x, y) = (q[0].as_f64().unwrap() - 20.0, q[1].as_f64().unwrap() - 15.0);
            (x * x + y * y).sqrt()
        })
        .fold(f64::INFINITY, f64::min);
    // The cutter centre stays a tool radius (3 mm) outside the island's 5 mm radius.
    assert!(nearest >= 8.0 - 0.01, "the path comes {nearest:.3} mm from the island centre");
    // The same path as selecting the rectangle alone.
    let mut one = engagement_op();
    one["profiles"] = json!([0]);
    run(&mut s, "cam.op.engagement_driven", one);
    let both = run(&mut s, "cam.toolpath", json!({}));
    assert_eq!(both["operations"][0]["points"], both["operations"][1]["points"], "the default selection and profiles: [0] give different paths");
}

#[test]
fn engagement_driven_rest_adds_up_over_depth_levels() {
    let mut s = engagement_job();
    let mut p = engagement_op();
    p["bottom"] = json!(-4);
    run(&mut s, "cam.op.engagement_driven", p);
    let listed = run(&mut s, "cam.list", json!({}));
    let op = &listed["setups"][0]["operations"][0];
    // Two 2 mm levels, each leaving the four sharp corners: 2 x (4 - pi) x 3^2.
    close(op["rest_area"].as_f64().unwrap_or_else(|| panic!("no rest_area in {listed}")), 2.0 * (4.0 - std::f64::consts::PI) * 9.0, 0.1);
    let warnings = op["warnings"].as_array().unwrap_or_else(|| panic!("no warnings in {listed}"));
    assert_eq!(warnings.len(), 2, "{listed}");
    assert!(warnings[0].as_str().is_some_and(|w| w.contains("at Z -2.00 mm")), "{listed}");
    assert!(warnings[1].as_str().is_some_and(|w| w.contains("at Z -4.00 mm")), "{listed}");
    assert_eq!(op["toolpath"]["lowest_z"].as_f64(), Some(-4.0), "{listed}");
}

#[test]
fn an_engagement_driven_operation_refuses_bad_parameters_and_a_tool_that_does_not_fit() {
    let mut s = engagement_job();
    let refused = |s: &mut Session, p: Value| {
        s.execute("cam.op.engagement_driven", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p} was accepted"))
    };
    let with = |k: &str, v: Value| {
        let mut p = engagement_op();
        p[k] = v;
        p
    };
    assert!(refused(&mut s, with("max_arc", json!("0 deg"))).contains("max_arc"));
    assert!(refused(&mut s, with("max_arc", json!("400 deg"))).contains("max_arc"));
    assert!(refused(&mut s, with("max_steps", json!(0))).contains("max_steps"));
    assert!(refused(&mut s, with("max_steps", json!(2.5))).contains("max_steps"));
    assert!(refused(&mut s, with("max_steps", json!(20001))).contains("max_steps"));
    assert!(refused(&mut s, with("min_cut", json!(0))).contains("min_cut"));
    assert!(refused(&mut s, with("max_feed", json!(0))).contains("max_feed"));
    // A 50 mm tool fits nowhere in a 24 × 18 pocket: the refusal blames the tool.
    run(&mut s, "cam.tool.define", json!({"number": 2, "kind": "flat", "diameter": 50}));
    let too_big = refused(&mut s, with("tool", json!(2)));
    assert!(too_big.contains("the tool does not fit the profile"), "{too_big}");
    assert!(!too_big.contains("wall allowance"), "{too_big}");
    assert!(s.doc.manufacture.setups[0].operations.is_empty());
}

#[test]
fn a_wall_allowance_that_leaves_no_room_is_named_as_such() {
    // The 6 mm tool fits, but a 10 mm wall allowance would leave nothing of a 24 × 18 pocket.
    // The refusal names the allowance, not the tool.
    let mut s = engagement_job();
    let mut p = engagement_op();
    p["wall_allowance"] = json!(10);
    let refused = s.execute("cam.op.engagement_driven", &p).unwrap_err().to_string();
    assert!(refused.contains("the wall allowance leaves no room to cut"), "{refused}");
    assert!(!refused.contains("the tool does not fit"), "{refused}");
    assert!(s.doc.manufacture.setups[0].operations.is_empty());
}

#[test]
fn an_engagement_driven_operation_is_an_undoable_design_change() {
    let mut s = engagement_job();
    let made = run(&mut s, "cam.op.engagement_driven", engagement_op());
    assert_eq!(s.doc.manufacture.setups[0].operations.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.manufacture.setups[0].operations.is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.manufacture.setups[0].operations[0].id, made["operation"].as_u64().unwrap());
}

#[test]
fn an_engagement_driven_operation_takes_parameter_changes() {
    let mut s = engagement_job();
    run(&mut s, "cam.op.engagement_driven", engagement_op());
    let edited = run(&mut s, "cam.op.edit", json!({"op": "Engagement1", "max_arc": "120 deg", "climb": false, "min_cut": 0.4}));
    assert!(edited["operation"].as_u64().is_some(), "{edited}");
    let solidcraft_doc::manufacture::CamOperationKind::EngagementDriven { max_arc, climb, min_cut, .. } =
        &s.doc.manufacture.setups[0].operations[0].kind
    else {
        panic!("not an engagement-driven operation");
    };
    assert_eq!((max_arc.as_str(), *climb, min_cut.as_str()), ("120 deg", false, "0.4"));
    // A value the plan cannot accept is refused and nothing changes, and the message names the
    // input rather than the generator's internal wording.
    let refused = s.execute("cam.op.edit", &json!({"op": "Engagement1", "max_steps": 1.5})).unwrap_err().to_string();
    assert!(refused.contains("max_steps"), "{refused}");
    let refused = s.execute("cam.op.edit", &json!({"op": "Engagement1", "max_arc": "0 deg"})).unwrap_err().to_string();
    assert!(refused.contains("max_arc"), "{refused}");
    assert_eq!(s.doc.manufacture.setups[0].operations[0].kind.label(), "engagement-driven");
}

/// A part-sized L sketched on XY: the shape whose engagement-driven plan takes the generator
/// tens of seconds, so creating it must not plan.
fn engagement_l_job() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 20], [20, 20], [20, 50], [0, 50]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    s
}

#[test]
fn creating_an_engagement_driven_operation_does_not_plan_it() {
    let mut s = engagement_l_job();
    let started = std::time::Instant::now();
    let made = run(&mut s, "cam.op.engagement_driven", engagement_op());
    let elapsed = started.elapsed();
    // No path stats — and none of the plan's cost, which is 60-80 s for this L.
    assert!(made.get("cut_length").is_none() && made.get("moves").is_none() && made.get("rest_area").is_none(), "{made}");
    assert_eq!(made["name"], "Engagement1");
    assert!(elapsed < std::time::Duration::from_secs(20), "creating took {elapsed:?}");
}

#[test]
fn a_plan_that_cannot_finish_is_refused_by_the_read() {
    // One pass is not enough for the pocket. Creating checks the parameters, the tool and the
    // tool fit and stores the operation, so it succeeds; the read runs the plan and reports the
    // refusal it measures.
    let mut s = engagement_job();
    let mut p = engagement_op();
    p["max_steps"] = json!(1);
    let made = run(&mut s, "cam.op.engagement_driven", p);
    assert!(made.get("error").is_none() && made.get("cut_length").is_none(), "{made}");
    let listed = run(&mut s, "cam.list", json!({}));
    let refusal = listed["setups"][0]["operations"][0]["error"].as_str().unwrap_or_else(|| panic!("no refusal in {listed}"));
    assert!(refusal.contains("more than 1 steps"), "{refusal}");

    // A 50 mm tool cannot enter a 24 x 18 pocket at all: that is refused while creating,
    // without a plan.
    let mut s = engagement_job();
    run(&mut s, "cam.tool.define", json!({"number": 2, "kind": "flat", "diameter": 50}));
    let mut p = engagement_op();
    p["tool"] = json!(2);
    let refused = s.execute("cam.op.engagement_driven", &p).unwrap_err().to_string();
    assert!(refused.contains("does not fit"), "{refused}");
    assert!(s.doc.manufacture.setups[0].operations.is_empty());
}
