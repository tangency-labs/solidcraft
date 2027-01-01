//! Tests for `inspect.groove_insert` (#45010): shafts built with real commands, the expected
//! numbers derived by hand from each fixture's geometry.

use cad_geom::det::DetMath;
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("inspect.groove_insert", &p) {
        Ok(v) => panic!("{p}: {v}"),
        Err(e) => e.to_string(),
    }
}

/// The issue's shaft: 40 mm across and 30 mm long along Z, with a groove 3 mm wide and 38 mm
/// across the floor between the shoulders at Z = 12 and 15.
fn shaft() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "height": 12, "radius": 20, "body_name": "Shaft"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 12], "height": 3, "radius": 19, "operation": "join", "targets": ["Shaft"]}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 15], "height": 15, "radius": 20, "operation": "join", "targets": ["Shaft"]}));
    s
}

/// The check with an insert `width` wide at the groove's floor, with what `more` adds.
fn check(s: &mut Session, width: f64, more: Value) -> Value {
    let mut p = json!({"groove": [19, 0, 13.5], "insert_width": width});
    if let (Some(p), Value::Object(more)) = (p.as_object_mut(), more) {
        p.extend(more);
    }
    run(s, "inspect.groove_insert", p)
}

fn close(x: &Value, want: f64) -> bool {
    x.as_f64().is_some_and(|x| (x - want).abs() < 1e-6)
}

/// `reply` at each path of `want` is the number beside it, to a nanometre.
#[track_caller]
fn assert_numbers(reply: &Value, want: &[(&str, f64)]) {
    for (path, want) in want {
        let found = reply.pointer(path);
        assert!(found.is_some_and(|x| close(x, *want)), "{path}: {found:?}, not {want}, in {reply}");
    }
}

/// `s`'s shaft inserted from its STEP file (`name`), changed by `edit`.
fn imported(s: &mut Session, name: &str, edit: impl Fn(String) -> String) -> Session {
    let dir = std::env::temp_dir().join(format!("solidcraft-groove-insert-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shaft.step");
    run(s, "file.export", json!({"path": path, "bodies": ["Shaft"]}));
    std::fs::write(&path, edit(std::fs::read_to_string(&path).unwrap())).unwrap();
    let mut imported = crate::session();
    run(&mut imported, "file.insert_step", json!({"path": path}));
    let _ = std::fs::remove_dir_all(&dir);
    imported
}

/// The room on each side and whether the insert cuts in there, in order along the axis.
fn sides(reply: &Value) -> [(f64, f64, bool); 2] {
    [0, 1].map(|i| {
        let side = &reply["groove"]["shoulders"][i];
        let mm = |key: &str| (side[key].as_f64().unwrap_or(f64::NAN) * 1e6).round() / 1e6 + 0.0;
        (mm("clearance_mm"), mm("root_clearance_mm"), side["conflict"].as_bool().unwrap())
    })
}

/// The milling check says one undercut and no narrow gap whatever the cutter. Turned, the groove
/// is 3 wide, 1 deep. A 4 mm insert spans 11.5 to 15.5 and cuts 0.5 into each shoulder, a 3 mm
/// one meets both, a 2 mm one leaves 0.5 each side and has 1 mm to move.
#[test]
fn three_inserts_in_the_issues_groove() {
    let mut s = shaft();
    for cutter in [4, 2] {
        let r = run(&mut s, "inspect.machinability", json!({"body": "Shaft", "machine": "3plus2", "tool_diameters_mm": [cutter]}));
        assert_eq!((&r["summary"]["undercuts"], &r["summary"]["narrow_gaps"]), (&json!(1), &json!(0)), "{r}");
        assert_eq!(r["narrow_gaps_checked"], true, "{r}");
    }
    for (width, room, fit, clearance, travel) in
        [(4.0, -0.5, "wider", "blocked", 0.0), (3.0, 0.0, "same", "clear", 0.0), (2.0, 0.5, "narrower", "clear", 1.0)]
    {
        // on the floor, and on each shoulder
        for pick in [json!([19, 0, 13.5]), json!([0, 19.5, 12]), json!([-19.5, 0, 15])] {
            let r = check(&mut s, width, json!({"groove": pick}));
            assert_eq!((r["body"].as_str(), &r["axis"]["direction"]), (Some("Shaft"), &json!([0.0, 0.0, 1.0])), "{r}");
            assert_numbers(
                &r,
                &[
                    ("/groove/width_mm", 3.0),
                    ("/groove/radial_depth_mm", 1.0),
                    ("/groove/root_radius_mm", 19.0),
                    ("/groove/center/2", 13.5),
                    ("/groove/shoulders/0/on_axis/2", 12.0),
                    ("/groove/shoulders/1/on_axis/2", 15.0),
                    ("/groove/shoulders/0/outer_radius_mm", 20.0),
                    ("/groove/shoulders/1/root_corner_mm", 0.0),
                    ("/insert/width_mm", width),
                    ("/insert/center/2", 13.5),
                    ("/insert/travel_mm", travel),
                ],
            );
            assert_eq!(sides(&r), [(room, room, room < 0.0); 2], "{width} mm at {pick}: {r}");
            assert_eq!((r["insert"]["width_fit"].as_str(), r["insert"]["clearance"].as_str()), (Some(fit), Some(clearance)), "{r}");
            // only the narrower one has a way to go, and nothing stands on it
            assert_eq!(r["insert"]["travel_clearance"].as_str(), (travel > 0.0).then_some("clear"), "{r}");
            // without a holder its clearance is unchecked, whatever the insert
            assert_eq!(r["holder"], json!({"clearance": "unchecked", "reason": "no holder given"}), "{r}");
        }
    }
    // the faces named are the shoulders: planes at 12 and 15
    let r = check(&mut s, 3.0, json!({}));
    let state = s.model.state();
    let body = &state.body("Shaft").unwrap().body;
    for (side, z) in [(0, 12.0), (1, 15.0)] {
        let faces = r["groove"]["shoulders"][side]["faces"].as_array().unwrap();
        assert_eq!(faces.len(), 1, "{r}");
        let plane = body.planar_face(faces[0].as_u64().unwrap() as usize).unwrap();
        assert!((plane.origin.z - z).abs() < 1e-9, "{r}");
    }
}

/// Off the middle, the room moves from one side to the other: 2 mm wide and 0.5 up, it meets the
/// upper shoulder; 0.75 up, it cuts 0.25 into it and leaves 1.25 below.
#[test]
fn the_axial_position_moves_the_room_from_side_to_side() {
    let mut s = shaft();
    assert_eq!(sides(&check(&mut s, 2.0, json!({"offset": 0.5}))), [(1.0, 1.0, false), (0.0, 0.0, false)]);
    let r = check(&mut s, 2.0, json!({"offset": 0.75}));
    assert_eq!(sides(&r), [(1.25, 1.25, false), (-0.25, -0.25, true)]);
    assert_eq!((r["insert"]["width_fit"].as_str(), r["insert"]["clearance"].as_str()), (Some("narrower"), Some("blocked")), "{r}");
    assert_numbers(&r, &[("/insert/center/2", 14.25), ("/insert/offset_mm", 0.75)]);
}

/// A 2 mm tip on a 5 mm shank 0.6 behind the edge: the shank spans 11 to 16 over the shoulders of
/// radius 20 with its front at 19.6, so it stops the tip 0.6 deep, 0.4 short of the floor. The
/// insert's own fit is the same with and without it. A shank as wide as the groove goes in; 1 mm
/// behind it just touches. 8 mm wide (9.5 to 17.5) it also meets a flange of radius 25 from 17
/// on, with the tip at 24.4, outside the groove.
#[test]
fn the_holder_is_checked_apart_from_the_insert() {
    let mut s = shaft();
    let alone = check(&mut s, 2.0, json!({}));
    let held = |s: &mut Session, width: f64, setback: f64| check(s, 2.0, json!({"holder": {"shank_width": width, "setback": setback}}));
    let r = held(&mut s, 5.0, 0.6);
    assert_eq!((&r["insert"], &r["groove"]), (&alone["insert"], &alone["groove"]));
    assert_eq!((r["insert"]["clearance"].as_str(), r["holder"]["clearance"].as_str()), (Some("clear"), Some("blocked")), "{r}");
    let numbers = |room: f64, depth: f64, radius: f64| {
        [("/holder/clearance_mm", room), ("/holder/depth_reached_mm", depth), ("/holder/material_radius_mm", radius)]
    };
    assert_numbers(&r, &numbers(-0.4, 0.6, 20.0));
    assert_numbers(&r, &[("/holder/shank_width_mm", 5.0), ("/holder/setback_mm", 0.6)]);
    let r = held(&mut s, 3.0, 0.6);
    assert_eq!(r["holder"]["clearance"], "clear", "{r}");
    assert_numbers(&r, &numbers(0.6, 1.0, 19.0));
    let r = held(&mut s, 5.0, 1.0);
    assert_eq!(r["holder"]["clearance"], "clear", "{r}");
    assert_numbers(&r, &numbers(0.0, 1.0, 20.0));

    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 17], "height": 3, "radius": 25, "operation": "join", "targets": ["Shaft"]}));
    assert_numbers(&held(&mut s, 5.0, 0.6), &numbers(-0.4, 0.6, 20.0));
    let r = held(&mut s, 8.0, 0.6);
    assert_eq!(r["holder"]["clearance"], "blocked", "{r}");
    assert_numbers(&r, &numbers(-5.4, 0.0, 25.0));
}

/// The shaft turned 37 degrees about (1, 2, 2) and moved, its axis named as an edge, a face or a
/// line: the same answer as upright. Named the other way round, the two sides change places.
#[test]
fn a_turned_shaft_and_axis_give_the_same_answer() {
    let mut s = shaft();
    let more = json!({"offset": 0.75, "holder": {"shank_width": 5, "setback": 0.6}});
    let upright = check(&mut s, 2.0, more.clone());
    let (sin, cos) = 37.0_f64.to_radians().det_sin_cos();
    let k = [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0];
    let turned = |p: [f64; 3]| -> [f64; 3] {
        let dot = k[0] * p[0] + k[1] * p[1] + k[2] * p[2];
        let cross = [k[1] * p[2] - k[2] * p[1], k[2] * p[0] - k[0] * p[2], k[0] * p[1] - k[1] * p[0]];
        std::array::from_fn(|i| p[i] * cos + cross[i] * sin + k[i] * dot * (1.0 - cos))
    };
    let placed = |p: [f64; 3]| -> [f64; 3] {
        let [x, y, z] = turned(p);
        [x + 100.0, y - 50.0, z + 7.0]
    };
    run(&mut s, "solid.move", json!({"bodies": ["Shaft"], "axis": [1, 2, 2], "angle": "37 deg"}));
    run(&mut s, "solid.move", json!({"bodies": ["Shaft"], "translate": [100, -50, 7]}));
    let up = turned([0.0, 0.0, 1.0]);
    let down = up.map(|x| -x);
    let far = placed([0.0, 0.0, 400.0]);
    for axis in
        [json!({"origin": far, "dir": up}), json!({"edge": placed([20.0, 0.0, 30.0])}), json!({"face": placed([0.0, 20.0, 5.0])}), Value::Null]
    {
        let mut more = more.clone();
        more["groove"] = json!(placed([19.0, 0.0, 13.5]));
        more["axis"] = axis.clone();
        let r = check(&mut s, 2.0, more);
        let along: f64 = (0..3).map(|i| r["axis"]["direction"][i].as_f64().unwrap() * up[i]).sum();
        assert!((along - 1.0).abs() < 1e-9, "{axis}: {r}");
        assert_eq!(sides(&r), sides(&upright), "{axis}: {r}");
        for path in ["/groove/width_mm", "/groove/radial_depth_mm", "/insert/travel_mm", "/holder/clearance_mm", "/holder/depth_reached_mm"] {
            assert_numbers(&r, &[(path, upright.pointer(path).and_then(Value::as_f64).unwrap())]);
        }
        for (path, z) in [("/groove/shoulders/0/on_axis", 12.0), ("/groove/shoulders/1/on_axis", 15.0), ("/insert/center", 14.25)] {
            let want = placed([0.0, 0.0, z]);
            let found = r.pointer(path).unwrap();
            assert!((0..3).all(|i| close(&found[i], want[i])), "{axis}, {path}: {found}, not {want:?}");
        }
    }
    let back = json!({"groove": placed([19.0, 0.0, 13.5]), "axis": {"origin": far, "dir": down}, "offset": -0.75});
    let r = check(&mut s, 2.0, back);
    let [low, high] = sides(&upright);
    assert_eq!(sides(&r), [high, low], "{r}");
}

/// A shaft turned from one profile with root rounds of 0.2 and chamfers of 0.3, exported and
/// inserted from its STEP file: 3 wide and 1 deep all the same. A 3 mm insert meets both
/// shoulders but cuts 0.2 into each round; 2.6 mm is what the flat floor takes, and 2 mm has 0.6
/// of it to move on.
#[test]
fn an_imported_shaft_with_root_rounds_and_chamfers() {
    let mut s = shaft();
    run(&mut s, "solid.fillet", json!({"edges": [[19, 0, 12], [19, 0, 15]], "radius": 0.2}));
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 12], [20, 0, 15]], "distance": 0.3}));
    let mut imported = imported(&mut s, "rounds", |step| step);
    for s in [&mut s, &mut imported] {
        for pick in [json!([19, 0, 13.5]), json!([0, -19, 13.5]), json!([19.5, 0, 15])] {
            let r = check(s, 3.0, json!({"groove": pick}));
            let numbers = [("/groove/width_mm", 3.0), ("/groove/radial_depth_mm", 1.0), ("/groove/shoulders/0/root_corner_mm", 0.2)];
            assert_numbers(&r, &numbers);
            assert_eq!(sides(&r), [(0.0, -0.2, true); 2], "{pick}: {r}");
            assert_eq!((r["insert"]["width_fit"].as_str(), r["insert"]["clearance"].as_str()), (Some("same"), Some("blocked")), "{r}");
        }
        let r = check(s, 2.6, json!({}));
        assert_eq!((sides(&r), r["insert"]["clearance"].as_str()), ([(0.2, 0.0, false); 2], Some("clear")), "{r}");
        assert_numbers(&check(s, 2.0, json!({})), &[("/insert/travel_mm", 0.6)]);
    }
}

/// A STEP file may give the edge between two faces a little off one of them: a circle of 19 mm
/// round the end of the floor, 0.00005 larger or smaller than its cylinder. The import keeps the
/// edge with a tolerance that covers it, and the two faces are one corner of the groove within it:
/// 3 wide and 1 deep as ever, from the floor and from either shoulder, and nothing stands over
/// the floor.
#[test]
fn faces_that_meet_within_an_imported_edges_tolerance_are_one_groove() {
    let mut s = shaft();
    for off in [5e-5_f64, -5e-5] {
        let mut edges = 0;
        let mut imported = imported(&mut s, "edge", |step| {
            let (mut lines, mut left) = (Vec::new(), 1);
            for line in step.lines() {
                let radius = line.contains("=CIRCLE(").then(|| line.rsplit_once(',')).flatten();
                let radius = radius.and_then(|(head, last)| Some((head, last.strip_suffix(");")?.parse::<f64>().ok()?)));
                match radius.filter(|(_, r)| (r - 19.0).abs() < 1e-9 && left > 0) {
                    Some((head, _)) => {
                        left -= 1;
                        lines.push(format!("{head},{});", 19.0 + off));
                    }
                    None => lines.push(line.to_string()),
                }
            }
            assert_eq!(left, 0, "no circle of 19 mm in the file");
            lines.join("\n")
        });
        let state = imported.model.state();
        let body = &state.bodies.first().unwrap().body;
        while body.edge_tolerance(edges).is_some_and(|t| t < off.abs()) {
            edges += 1;
        }
        assert!(body.edge_tolerance(edges).is_some(), "an edge stands off its face");
        assert!(body.tolerance() < off.abs());
        for pick in [json!([19, 0, 13.5]), json!([19.5, 0, 12]), json!([0, 19.5, 15])] {
            let r = check(&mut imported, 3.0, json!({"groove": pick}));
            assert_numbers(&r, &[("/groove/width_mm", 3.0), ("/groove/radial_depth_mm", 1.0), ("/groove/root_radius_mm", 19.0)]);
            assert_eq!((sides(&r), r["insert"]["clearance"].as_str()), ([(0.0, 0.0, false); 2], Some("clear")), "{off} at {pick}: {r}");
            let r = check(&mut imported, 2.0, json!({"groove": pick}));
            assert_eq!(r["insert"]["travel_clearance"], "clear", "{off} at {pick}: {r}");
        }
    }
}

/// A block on the floor beside the lower shoulder, from 12 to 12.5 along the axis and up to 19.5:
/// a 1 mm insert in the middle (13 to 14) is clear of it and has 2 mm to move, but not over the
/// whole floor. Without the block it can. Behind it a shank 3 wide and 0.6 back is over the floor
/// alone where it stands (12 to 15), and over the shoulders of 20 with its front at 19.6 as it
/// moves (11 to 16): the insert's way is clear and the holder's is not, nor is it short of the
/// floor where it stands. 1.5 back it clears them all the way.
#[test]
fn the_whole_floor_is_promised_only_where_the_way_is_clear() {
    let mut s = shaft();
    let pick = json!([0, 19, 13.5]);
    let way = |r: &Value| ["insert", "holder"].map(|tool| r[tool]["travel_clearance"].as_str().unwrap_or("none").to_string());
    let r = check(&mut s, 1.0, json!({"groove": pick}));
    assert_eq!(way(&r), ["clear", "none"], "{r}");
    for (setback, there, over) in [(0.6, "clear", "blocked"), (1.5, "clear", "clear")] {
        let r = check(&mut s, 1.0, json!({"groove": pick, "holder": {"shank_width": 3, "setback": setback}}));
        assert_eq!((way(&r), r["holder"]["clearance"].as_str()), (["clear".to_string(), over.to_string()], Some(there)), "{r}");
    }
    // no way to go for an insert as wide as the groove, nor for its holder
    let r = check(&mut s, 3.0, json!({"holder": {"shank_width": 3, "setback": 0.6}}));
    assert_eq!(way(&r), ["none", "none"], "{r}");

    run(&mut s, "solid.box", json!({"length": 4, "width": 2, "height": 0.5, "corner": [15.5, -1, 12], "operation": "join", "targets": ["Shaft"]}));
    for offset in [0.0, 0.75] {
        let r = check(&mut s, 1.0, json!({"groove": pick, "offset": offset}));
        assert_eq!((r["insert"]["clearance"].as_str(), way(&r)), (Some("clear"), ["blocked", "none"].map(String::from)), "{r}");
        assert_numbers(&r, &[("/insert/travel_mm", 2.0)]);
    }
    let r = check(&mut s, 1.0, json!({"groove": pick, "offset": -1}));
    assert_eq!((r["insert"]["clearance"].as_str(), way(&r)), (Some("blocked"), ["blocked", "none"].map(String::from)), "{r}");
}

/// A block left standing on the floor, 1 along the axis from 13 to 14, 2 across and up to 19.5
/// from the middle: its corners are √(19.5² + 1) from the axis. The insert clears both shoulders
/// and is blocked all the same; 1 mm wide beside it (12 to 13) it is clear. A keyway through the
/// groove takes nothing from the insert's room.
#[test]
fn material_over_the_floor_blocks_the_insert_at_any_angle() {
    let mut s = shaft();
    run(&mut s, "solid.box", json!({"length": 4, "width": 2, "height": 1, "corner": [15.5, -1, 13], "operation": "join", "targets": ["Shaft"]}));
    let pick = json!([0, 19, 13.5]);
    let r = check(&mut s, 3.0, json!({"groove": pick}));
    assert_eq!((sides(&r), r["insert"]["clearance"].as_str()), ([(0.0, 0.0, false); 2], Some("blocked")), "{r}");
    assert_numbers(&r, &[("/insert/material_radius_mm", (19.5_f64 * 19.5 + 1.0).sqrt())]);
    let r = check(&mut s, 1.0, json!({"groove": pick, "offset": -1}));
    assert_eq!(r["insert"]["clearance"], "clear", "{r}");

    let mut s = shaft();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 30, "corner": [16, -3, 0], "operation": "cut", "targets": ["Shaft"]}));
    let r = check(&mut s, 3.0, json!({"groove": pick}));
    assert_eq!((sides(&r), r["insert"]["clearance"].as_str()), ([(0.0, 0.0, false); 2], Some("clear")), "{r}");
}

/// A shaft in a component placed 50 mm along X is checked where it stands.
#[test]
fn a_placed_shaft_is_checked_where_it_stands() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    for (z, height, radius) in [(0, 12, 20), (12, 3, 19), (15, 15, 20)] {
        let operation = if z == 0 { "new" } else { "join" };
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, z], "height": height, "radius": radius, "operation": operation}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let occurrence = s.doc.occurrences.first().map(|o| o.id).unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0]}));
    let r = check(&mut s, 4.0, json!({"groove": [69, 0, 13.5], "holder": {"shank_width": 5, "setback": 0.6}}));
    assert_eq!(sides(&r), [(-0.5, -0.5, true); 2], "{r}");
    assert_numbers(&r, &[("/groove/center/0", 50.0), ("/groove/center/2", 13.5), ("/holder/clearance_mm", -0.4)]);
}

/// The same shaft where only the view has it, 100 mm along X: an exploded view, then the frame of a
/// joint drag. The groove is picked there, so the axis is found there too, as an edge, a face, the
/// part's own Z axis or none given.
#[test]
fn the_axis_is_found_where_the_shaft_shows() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    for (z, height, radius) in [(0, 12, 20), (12, 3, 19), (15, 15, 20)] {
        let operation = if z == 0 { "new" } else { "join" };
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, z], "height": height, "radius": radius, "operation": operation}));
    }
    // a second part: an exploded view needs two placements
    run(&mut s, "component.create", json!({"name": "Other"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (part, mut pose) = s.doc.occurrences.first().map(|o| (o.id, o.transform)).unwrap();
    let there = |s: &mut Session, shown: &str| {
        for axis in [Value::Null, json!({"edge": [120, 0, 30]}), json!({"face": [100, 20, 5]}), json!(format!("o:{part}/origin/Z"))] {
            let r = check(s, 2.0, json!({"groove": [119, 0, 13.5], "axis": axis}));
            assert_eq!((sides(&r), &r["axis"]["direction"]), ([(0.5, 0.5, false); 2], &json!([0.0, 0.0, 1.0])), "{shown}, {axis}: {r}");
            assert_numbers(&r, &[("/groove/center/0", 100.0), ("/groove/center/2", 13.5)]);
        }
    };
    let view = run(&mut s, "explode.create", json!({"moves": [{"occurrence": part, "translate": [100, 0, 0]}]}))["view"].clone();
    run(&mut s, "explode.show", json!({"view": view}));
    there(&mut s, "exploded");
    run(&mut s, "explode.show", json!({}));
    pose[3][0] += 100.0;
    s.drag_preview = Some(solidcraft_engine::DragPreview { design: s.doc.clone(), moves: [(part, pose)].into() });
    there(&mut s, "dragged");
}

#[test]
fn what_is_no_groove_of_a_shaft_is_refused_with_why() {
    let mut s = shaft();
    let ask = |more: Value| {
        let mut p = json!({"groove": [19, 0, 13.5], "insert_width": 3});
        if let (Some(p), Value::Object(more)) = (p.as_object_mut(), more) {
            p.extend(more);
        }
        p
    };
    for (more, why) in [
        // the outside runs down into the groove and off the end; the end face runs to the axis
        (json!({"groove": [20, 0, 5]}), "no shoulder"),
        (json!({"groove": [5, 0, 0]}), "no round floor"),
        (json!({"groove": [60, 0, 0]}), "no face"),
        (json!({"body": "Nope"}), "no body `Nope`"),
        // an axis square to the shaft's, and one beside it
        (json!({"axis": "X"}), "not turned about the given axis"),
        (json!({"axis": {"origin": [1, 0, 0], "dir": [0, 0, 1]}}), "not turned about the given axis"),
        (json!({"axis": {"edge": [500, 0, 0]}}), "`axis`"),
        (json!({"insert_width": 0}), "insert_width"),
        (json!({"insert_width": -2}), "insert_width"),
        (json!({"offset": 1e9}), "offset"),
        (json!({"holder": {"shank_width": 5}}), "setback"),
        (json!({"holder": {"shank_width": 0, "setback": 1}}), "shank_width"),
        (json!({"holder": {"shank_width": 5, "setback": -1}}), "setback"),
    ] {
        let said = refused(&mut s, ask(more.clone()));
        assert!(said.contains(why), "{more}: {said}");
    }
    // grooves the other way out: a land left in a bore, and a groove cut into one
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"height": 30, "radius": 30, "body_name": "Sleeve"}));
    for (z, height, radius) in [(0.0, 12.0, 20.0), (12.0, 3.0, 19.0), (15.0, 5.0, 20.0), (20.0, 3.0, 21.0), (23.0, 7.0, 20.0)] {
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, z], "height": height, "radius": radius, "operation": "cut"}));
    }
    assert!(refused(&mut s, ask(json!({}))).contains("in a bore"));
    assert!(refused(&mut s, ask(json!({"groove": [21, 0, 21.5]}))).contains("no shoulder"));
    // a mesh body has no exact faces
    let mut s = shaft();
    let path = std::env::temp_dir().join(format!("solidcraft-groove-insert-{}.stl", std::process::id()));
    run(&mut s, "file.export", json!({"path": path, "bodies": ["Shaft"]}));
    run(&mut s, "file.insert_mesh", json!({"path": path}));
    let _ = std::fs::remove_file(&path);
    let mesh = s.model.state().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
    assert!(refused(&mut s, ask(json!({"body": mesh}))).contains("mesh body"));
}

/// A hostile value in the place of one of an otherwise complete check's own values reaches the
/// geometry, which `hostile_params_never_panic` with its single keys never does: each is answered
/// or refused, nothing panics and the design stays as it was.
#[test]
fn a_hostile_value_in_a_complete_check_never_panics() {
    let mut s = shaft();
    let before = s.revision;
    let whole = json!({
        "groove": [19, 0, 13.5],
        "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]},
        "insert_width": 2,
        "offset": 0.25,
        "holder": {"shank_width": 5, "setback": 0.6},
    });
    // 2 mm about Z = 13.75: from 12.75 to 14.75 between the shoulders at 12 and 15
    let reply = run(&mut s, "inspect.groove_insert", whole.clone());
    assert_eq!(sides(&reply), [(0.75, 0.75, false), (0.25, 0.25, false)], "{reply}");
    let values = [
        Value::Null,
        json!(true),
        json!(-1),
        json!(0),
        json!(1e-300),
        json!(1e308),
        json!(-1e308),
        json!(""),
        json!("nope"),
        json!("1/0"),
        json!([]),
        json!([0, 0, 0]),
        json!([1e308, -1e308, 1e308]),
        json!([1e-300, 0, 0]),
        json!([0, 0, 15]),
        json!([20, 0, 15]),
        json!({}),
        json!({"face": [0, 0, 0]}),
        json!({"edge": [1e308, 0, 0]}),
        json!({"origin": [0, 0, 0], "dir": [0, 0, 1e-300]}),
        json!({"origin": [1e308, 0, 0], "dir": [1e308, 1e308, 0]}),
    ];
    let places = [
        "/groove",
        "/groove/0",
        "/groove/2",
        "/axis",
        "/axis/origin",
        "/axis/dir",
        "/axis/dir/2",
        "/insert_width",
        "/offset",
        "/holder",
        "/holder/shank_width",
        "/holder/setback",
    ];
    for place in places {
        for value in &values {
            let mut p = whole.clone();
            *p.pointer_mut(place).unwrap() = value.clone();
            if let Err(crate::EngineError::Internal(_, why)) = s.execute("inspect.groove_insert", &p) {
                panic!("{p}: {why}");
            }
        }
    }
    assert_eq!(s.revision, before, "a check changes nothing");
}
