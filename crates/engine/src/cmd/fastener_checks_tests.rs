use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// A 60 x 30 x 10 plate (x 0 to 60, y 0 to 30, z 0 to 10) with two 6.4 mm holes through its top
/// face, one 8 mm in from the end x = 0 and one 40 mm: a point on each hole's rim.
fn plate(s: &mut Session) -> [[f64; 3]; 2] {
    run(s, "solid.box", json!({"length": 60, "width": 30, "height": 10, "body_name": "Plate"}));
    run(s, "solid.hole", json!({"position": [8, 15, 10], "diameter": 6.4}));
    run(s, "solid.hole", json!({"position": [40, 15, 10], "diameter": 6.4}));
    [[11.2, 15.0, 10.0], [43.2, 15.0, 10.0]]
}

fn bolts(s: &mut Session, rims: [[f64; 3]; 2], extra: Value) -> Value {
    let mut p = json!({"family": "hex_bolt", "size": "M6", "length": 16, "at": rims});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    run(s, "parts.fastener", p)
}

fn rows(r: &Value, key: &str) -> Vec<Value> {
    r[key].as_array().cloned().unwrap_or_default()
}

/// The wall around a hole is measured to the faces it does not open onto. The hole 8 mm from the
/// end of the plate has 8 - 3.2 = 4.8 mm to that end; the one 40 mm along has 15 - 3.2 = 11.8 mm
/// to the sides (the end is 16.8 away, the other hole 25.6). Nothing is added to the design.
#[test]
fn the_edge_distance_is_the_wall_between_the_hole_and_the_nearest_outside_face() {
    let mut s = Session::default();
    let rims = plate(&mut s);
    let placed = bolts(&mut s, rims, json!({}));
    assert!(placed.get("checks").is_none() && placed.get("warnings").is_none(), "no flag, no checks: {placed}");
    let bodies = s.model.state().bodies.len();
    let r = run(&mut s, "inspect.fastener_checks", json!({}));
    let found = rows(&r, "fasteners");
    assert_eq!(found.len(), 2, "{r}");
    assert!((f(&found[0]["edge_distance_mm"]) - 4.8).abs() < 1e-6, "{r}");
    assert!((f(&found[1]["edge_distance_mm"]) - 11.8).abs() < 1e-6, "{r}");
    for row in &found {
        assert_eq!(row["host"], json!("Plate"), "{r}");
        assert!((f(&row["hole_diameter_mm"]) - 6.4).abs() < 1e-6, "{r}");
        assert!((f(&row["axis"][2]) - 1.0).abs() < 1e-9, "the head points up: {r}");
        assert!(row.get("violation").is_none() && row.get("tool").is_none() && row.get("unchecked").is_none(), "{r}");
    }
    // The near hole's wall ends on the end face x = 0, from the hole's nearest point x = 4.8.
    let face = &found[0]["nearest_face"];
    assert!(f(&face["point"][0]).abs() < 1e-6 && (f(&face["hole_point"][0]) - 4.8).abs() < 1e-6, "{r}");
    assert!(face["face"].is_number() && face["body"] == json!("Plate"), "{r}");
    assert_eq!(r["violations"], json!(0), "{r}");
    assert_eq!(s.model.state().bodies.len(), bodies, "nothing is added to the design");
    // A component names all its placements; a name that is none is refused.
    let name = placed["name"].clone();
    assert_eq!(rows(&run(&mut s, "inspect.fastener_checks", json!({"fasteners": [name]})), "fasteners").len(), 2);
    assert!(s.execute("inspect.fastener_checks", &json!({"fasteners": ["Nope"]})).is_err());
}

/// `min_edge_distance_mm` flags the hole that is nearer the outside than that; `parts.fastener`
/// asked for it adds the same checks and a warning to its reply, and places the parts anyway.
#[test]
fn a_hole_nearer_the_outside_than_asked_is_a_violation_and_a_warning() {
    let mut s = Session::default();
    let rims = plate(&mut s);
    let placed = bolts(&mut s, rims, json!({"min_edge_distance_mm": 5}));
    let checks = rows(&placed, "checks");
    assert_eq!(checks.len(), 2, "{placed}");
    assert_eq!((&checks[0]["violation"], &checks[1]["violation"]), (&json!(true), &json!(false)), "{placed}");
    let warnings = rows(&placed, "warnings");
    assert_eq!(warnings.len(), 1, "{placed}");
    assert!(warnings[0].as_str().is_some_and(|w| w.contains("4.80") && w.contains("Plate")), "{placed}");
    assert_eq!(placed["joints"].as_array().map(Vec::len), Some(2), "placed anyway: {placed}");
    // The inspect command says the same of the parts as placed.
    let again = run(&mut s, "inspect.fastener_checks", json!({"min_edge_distance_mm": 5}));
    assert_eq!(again["fasteners"], placed["checks"], "{again}");
    assert_eq!(again["violations"], json!(1), "{again}");
    // A limit under the wall (4.8 mm) is kept; one over it is not.
    let mut at = |min: f64| rows(&run(&mut s, "inspect.fastener_checks", json!({"min_edge_distance_mm": min})), "fasteners")[0]["violation"].clone();
    assert_eq!((at(4.79), at(4.81)), (json!(false), json!(true)));
}

/// With neither flag, or with the tool check off, `parts.fastener` replies as it did.
#[test]
fn parts_fastener_without_the_flags_replies_as_before() {
    let reply = |extra: Value| {
        let mut s = Session::default();
        let rims = plate(&mut s);
        bolts(&mut s, rims, extra)
    };
    let plain = reply(json!({}));
    assert_eq!(reply(json!({"check_tool_clearance": false})), plain);
    assert_eq!(reply(json!({"check_tool_clearance": null, "min_edge_distance_mm": null})), plain);
    assert!(plain.get("checks").is_none() && plain.get("warnings").is_none(), "{plain}");
}

/// A socket over a hex head has 1.5 times its width across flats (15 mm for an M6 bolt, 10 mm
/// across flats) from the seating plane up. Open, nothing is in its way; with a wall 6.5 mm from
/// one bolt's axis, which is clear of the head but not of the socket, that bolt's socket is
/// blocked, and the other's is not.
#[test]
fn a_socket_reaches_a_bolt_in_the_open_and_not_past_a_wall_beside_its_head() {
    let mut s = Session::default();
    let rims = plate(&mut s);
    bolts(&mut s, rims, json!({}));
    let open = run(&mut s, "inspect.fastener_checks", json!({"check_tool_clearance": true}));
    let found = rows(&open, "fasteners");
    assert_eq!(found.len(), 2, "{open}");
    for row in &found {
        assert_eq!((row["tool"]["tool"].clone(), row["tool"]["clear"].clone()), (json!("socket"), json!(true)), "{open}");
        assert!((f(&row["tool"]["diameter_mm"]) - 15.0).abs() < 1e-9, "{open}");
        assert!(row["tool"]["reason"].as_str().is_some_and(|w| w.contains("nothing")), "{open}");
    }
    assert_eq!(open["violations"], json!(0), "{open}");
    run(&mut s, "solid.box", json!({"corner": [46.5, 0, 10], "length": 3.5, "width": 30, "height": 30, "operation": "new", "body_name": "Wall"}));
    let walled = run(&mut s, "inspect.fastener_checks", json!({"check_tool_clearance": true}));
    let found = rows(&walled, "fasteners");
    assert_eq!(found[0]["tool"]["clear"], json!(true), "{walled}");
    assert_eq!(found[1]["tool"]["clear"], json!(false), "{walled}");
    let blocked = rows(&found[1]["tool"], "blocked");
    assert_eq!(blocked.iter().map(|b| b["body"].as_str().unwrap_or("")).collect::<Vec<_>>(), ["Wall"], "{walled}");
    assert!(found[1]["tool"]["reason"].as_str().is_some_and(|w| w.contains("Wall")), "{walled}");
    assert_eq!(walled["violations"], json!(1), "{walled}");
    // Fasteners placed beside the wall say so in their own reply, as a warning, and are placed.
    let mut t = Session::default();
    let rims = plate(&mut t);
    run(&mut t, "solid.box", json!({"corner": [46.5, 0, 10], "length": 3.5, "width": 30, "height": 30, "operation": "new", "body_name": "Wall"}));
    let placed = bolts(&mut t, rims, json!({"check_tool_clearance": true}));
    assert_eq!(rows(&placed, "checks").len(), 2, "{placed}");
    assert_eq!(rows(&placed, "warnings").len(), 1, "{placed}");
    assert!(placed["warnings"][0].as_str().is_some_and(|w| w.contains("Wall")), "{placed}");
    assert_eq!(placed["joints"].as_array().map(Vec::len), Some(2), "placed anyway: {placed}");
}

/// A hex key goes into the socket of a socket head cap screw: 1.2 times its 5 mm across flats.
/// A part a tool does not turn, or one seated in no hole, says why it has nothing to report.
#[test]
fn a_hex_key_reaches_a_socket_head_and_a_part_without_a_hole_says_why_it_has_no_wall() {
    let mut s = Session::default();
    let rims = plate(&mut s);
    let screw = run(
        &mut s,
        "parts.fastener",
        json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16, "at": rims[1], "check_tool_clearance": true}),
    );
    let tool = &screw["checks"][0]["tool"];
    assert_eq!((tool["tool"].clone(), tool["clear"].clone()), (json!("hex key"), json!(true)), "{screw}");
    assert!((f(&tool["diameter_mm"]) - 6.0).abs() < 1e-9, "{screw}");
    assert!((f(&screw["checks"][0]["edge_distance_mm"]) - 11.8).abs() < 1e-6, "{screw}");
    run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [100, 100, 0], "name": "Loose"}));
    let all = run(&mut s, "inspect.fastener_checks", json!({"check_tool_clearance": true}));
    let found = rows(&all, "fasteners");
    assert_eq!(found.len(), 2, "{all}");
    let loose = &found[1];
    assert!(loose.get("host").is_none() && loose.get("edge_distance_mm").is_none(), "{all}");
    assert!(loose["unchecked"].as_str().is_some_and(|w| w.contains("no round hole")), "{all}");
    assert!(loose["tool"].get("clear").is_none() && loose["tool"]["reason"].as_str().is_some_and(|w| w.contains("no drive")), "{all}");
    // A check asked for in an insert and not made is a warning, and the part is placed.
    let asked = run(
        &mut s,
        "parts.fastener",
        json!({"family": "washer", "size": "M6", "point": [100, 50, 0], "min_edge_distance_mm": 3, "check_tool_clearance": true}),
    );
    let lines: Vec<&str> = asked["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(lines.iter().any(|w| w.contains("edge distance not checked: ")), "{asked}");
    assert!(lines.iter().any(|w| w.contains("tool clearance not checked: ")), "{asked}");
    assert!(asked["occurrence"].is_number(), "{asked}");
}

/// A jam nut stacked on the tool's side of a nut blocks its socket; the nut behind it, on the
/// bolt, does not block the jam nut's.
#[test]
fn a_jam_nut_on_a_nut_blocks_the_lower_nuts_socket() {
    let mut s = Session::default();
    let rims = plate(&mut s);
    run(&mut s, "parts.fastener", json!({"family": "hex_bolt", "size": "M6", "length": 16, "at": rims[1]}));
    run(&mut s, "parts.fastener", json!({"family": "hex_nut", "size": "M6", "point": [40, 15, 0], "direction": [0, 0, -1]}));
    run(&mut s, "parts.fastener", json!({"family": "hex_nut", "size": "M6", "point": [40, 15, -5.2], "direction": [0, 0, -1]}));
    let r = run(&mut s, "inspect.fastener_checks", json!({"check_tool_clearance": true}));
    let found = rows(&r, "fasteners");
    assert_eq!(found.len(), 3, "{r}");
    assert_eq!(found[1]["tool"]["clear"], json!(false), "{r}");
    assert_eq!(found[2]["tool"]["clear"], json!(true), "{r}");
}

/// A nut's socket is not blocked by its own bolt, whose tip stands in it.
#[test]
fn a_nut_on_its_bolt_has_a_clear_socket() {
    let mut s = Session::default();
    let rims = plate(&mut s);
    run(&mut s, "parts.fastener", json!({"family": "hex_bolt", "size": "M6", "length": 16, "at": rims[1]}));
    run(&mut s, "parts.fastener", json!({"family": "hex_nut", "size": "M6", "point": [40, 15, 0], "direction": [0, 0, -1]}));
    let r = run(&mut s, "inspect.fastener_checks", json!({"check_tool_clearance": true}));
    let found = rows(&r, "fasteners");
    assert_eq!(found.len(), 2, "{r}");
    assert_eq!(found[1]["tool"]["clear"], json!(true), "{r}");
    assert_eq!(found[1]["tool"]["tool"], json!("socket"), "{r}");
}

/// A washer 2.5 mm thick (M12) under a bolt does not put the hole out of reach, and the bolt is
/// measured against the plate's hole: 20 - 6.5 = 13.5 mm to the sides.
#[test]
fn a_thick_washer_under_a_bolt_does_not_hide_the_hole() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [30, 20, 10], "diameter": 13}));
    run(&mut s, "parts.fastener", json!({"family": "washer", "size": "M12", "at": [36.5, 20, 10]}));
    run(&mut s, "parts.fastener", json!({"family": "hex_bolt", "size": "M12", "length": 25, "at": [36.5, 20, 12.5]}));
    let r = run(&mut s, "inspect.fastener_checks", json!({}));
    let found = rows(&r, "fasteners");
    assert_eq!(found.len(), 2, "{r}");
    for row in &found {
        assert_eq!(row["host"], json!("Plate"), "{r}");
        assert!((f(&row["edge_distance_mm"]) - 13.5).abs() < 1e-6, "{r}");
    }
}

/// A bolt through the floor of a round cup is measured to its own hole's wall, not to the cup's
/// wall on the same axis.
#[test]
fn a_wider_bore_on_the_axis_is_not_the_bolts_hole() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 30, "height": 20, "body_name": "Cup"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 2], "radius": 25, "height": 20, "operation": "cut", "targets": ["Cup"]}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 2], "diameter": 6.4}));
    run(&mut s, "parts.fastener", json!({"family": "hex_bolt", "size": "M6", "length": 16, "at": [3.2, 0, 2]}));
    let r = run(&mut s, "inspect.fastener_checks", json!({}));
    let row = &rows(&r, "fasteners")[0];
    // To the cup's outside, 30 - 3.2: the floor's material runs from the bore to the outside, and
    // the cup's inside wall rises beside the hole across open air.
    assert!((f(&row["edge_distance_mm"]) - 26.8).abs() < 1e-6, "{r}");
    assert!((f(&row["hole_diameter_mm"]) - 6.4).abs() < 1e-6, "{r}");
}

/// A cross hole that breaks into the bolt's hole leaves no wall; the floor under a blind hole is
/// not its wall.
#[test]
fn a_breached_hole_reads_zero_and_a_blind_floor_is_not_a_wall() {
    let mut s = Session::default();
    let rims = plate(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 32, "base": [40, -1, 5], "axis": "Y", "operation": "cut", "targets": ["Plate"]}));
    bolts(&mut s, rims, json!({}));
    let r = run(&mut s, "inspect.fastener_checks", json!({"min_edge_distance_mm": 1}));
    let found = rows(&r, "fasteners");
    assert!(f(&found[1]["edge_distance_mm"]) < 1e-6 && found[1]["violation"] == json!(true), "{r}");
    assert!((f(&found[0]["edge_distance_mm"]) - 4.8).abs() < 1e-6, "{r}");

    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"length": 60, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut t, "solid.hole", json!({"position": [40, 15, 10], "direction": [0, 0, -1], "diameter": 6.4, "depth": 8}));
    run(&mut t, "parts.fastener", json!({"family": "hex_bolt", "size": "M6", "length": 6, "at": [43.2, 15, 10]}));
    let r = run(&mut t, "inspect.fastener_checks", json!({"min_edge_distance_mm": 5}));
    let row = &rows(&r, "fasteners")[0];
    assert!((f(&row["edge_distance_mm"]) - 11.8).abs() < 1e-6 && row["violation"] == json!(false), "{r}");
}

/// The widest part of a counterbore or a countersink is the wall of the hole: a hole 8 mm in from
/// the end of the plate has 8 - 5.5 = 2.5 mm left at an 11 mm counterbore and 8 - 6 = 2 mm at a
/// 12 mm countersink.
#[test]
fn counterbores_and_countersinks_are_measured_at_their_widest() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [8, 15, 10], "type": "counterbore", "diameter": 6.6, "cb_diameter": 11, "cb_depth": 6.4}));
    run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16, "at": [13.5, 15, 10]}));
    let r = run(&mut s, "inspect.fastener_checks", json!({}));
    assert!((f(&rows(&r, "fasteners")[0]["edge_distance_mm"]) - 2.5).abs() < 1e-6, "{r}");
    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"length": 60, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut t, "solid.hole", json!({"position": [8, 15, 10], "diameter": 6, "type": "countersink", "cs_diameter": 12, "cs_angle": 90}));
    run(&mut t, "parts.fastener", json!({"family": "countersunk_socket_screw", "size": "M6", "length": 16, "at": [11, 15, 7]}));
    let r = run(&mut t, "inspect.fastener_checks", json!({}));
    assert!((f(&rows(&r, "fasteners")[0]["edge_distance_mm"]) - 2.0).abs() < 1e-6, "{r}");
}

/// A mesh body inside a fastener tool's space cannot be intersected, so clearance is unknown
/// (`clear: null`), the reason names the unchecked body, and opt-in placement checks warn.
#[test]
fn mesh_body_in_tool_path_sets_clear_to_none_and_warns_when_requested() {
    let dir = std::env::temp_dir().join(format!("solidcraft-fastener-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mesh_path = dir.join("Obstacle.stl");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 6, "width": 6, "height": 6, "corner": [37.0, 12.0, 20.0], "body_name": "Obstacle"}));
    run(&mut part, "file.export", json!({"path": mesh_path.to_string_lossy()}));

    let mut s = Session::default();
    let rims = plate(&mut s);
    run(&mut s, "file.insert_mesh", json!({"path": mesh_path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);

    let placed =
        run(&mut s, "parts.fastener", json!({"family": "hex_bolt", "size": "M6", "length": 16, "at": rims[1], "check_tool_clearance": true}));
    let check = &placed["checks"][0];
    let tool = &check["tool"];
    assert_eq!(tool["clear"], Value::Null, "unchecked mesh body must not report clear=true: {placed}");
    assert!(tool.get("clear").is_none() && tool.get("blocked").is_none(), "{placed}");
    assert_eq!(rows(tool, "unchecked").len(), 1, "{placed}");
    assert!(tool["reason"].as_str().is_some_and(|w| w.contains("could not be fully checked")), "{placed}");
    let warns: Vec<&str> = placed["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(warns.iter().any(|w| w.contains("tool clearance not checked: ")), "{placed}");

    let inspect = run(&mut s, "inspect.fastener_checks", json!({"check_tool_clearance": true}));
    assert_eq!(inspect["violations"], json!(0), "unchecked tool clearance is not a violation: {inspect}");
    assert_eq!(rows(&inspect, "fasteners")[0]["tool"]["clear"], Value::Null, "{inspect}");
}
