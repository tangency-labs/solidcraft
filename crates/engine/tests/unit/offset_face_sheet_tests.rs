//! Offset Face on a surface body (#38616).

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A sheet `Hat` of flat strips 50 wide along Y: a foot 30 wide at z = 3, an upright at x = 30 up
/// to z = 30, and a top 30 wide there. The foot faces up.
fn hat(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "H"}));
    run(s, "sketch.line", json!({"points": [[0, -3], [30, -3], [30, -30], [60, -30]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "H", "curves": ["l1", "l2", "l3"], "distance": 50, "body_name": "Hat"}));
}

/// Body `name` is an open surface body of `faces` faces and `area` mm², from z = `z[0]` to `z[1]`.
fn is_sheet(s: &mut Session, name: &str, faces: u64, area: f64, z: [f64; 2]) {
    let measured = run(s, "inspect.measure", json!({"bodies": [name]}));
    let b = &measured["bodies"][0];
    assert_eq!(b["closed"], json!(false), "{b}");
    assert_eq!(b["kernel"]["faces"].as_u64(), Some(faces), "{b}");
    let got = b["area_mm2"].as_f64().unwrap();
    assert!((got - area).abs() < 1e-5, "area {got}, not {area}");
    for (end, want) in ["min", "max"].into_iter().zip(z) {
        let got = b["bbox"][end][2].as_f64().unwrap();
        assert!((got - want).abs() < 1e-6, "{end} z {got}, not {want}");
    }
}

fn offset(s: &mut Session, face: Value, distance: Value) -> Value {
    run(s, "solid.offset_face", json!({"body": "Hat", "faces": [face], "distance": distance}))
}

/// The strips are 30, 27 and 30 long, 4350 mm² at 50 wide. The foot 3 down, the upright runs on to
/// it and is 30 high: 4500 mm². Undo and Redo go between the two, and the saved design opens as the
/// second.
#[test]
fn offset_face_moves_a_foot_of_a_surface_body_and_the_upright_follows() {
    let mut s = crate::session();
    hat(&mut s);
    is_sheet(&mut s, "Hat", 3, 4350.0, [3.0, 30.0]);
    offset(&mut s, json!([15, 25, 3]), json!(-3));
    is_sheet(&mut s, "Hat", 3, 4500.0, [0.0, 30.0]);
    run(&mut s, "edit.undo", json!({}));
    is_sheet(&mut s, "Hat", 3, 4350.0, [3.0, 30.0]);
    run(&mut s, "edit.redo", json!({}));
    is_sheet(&mut s, "Hat", 3, 4500.0, [0.0, 30.0]);
    let mut opened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    is_sheet(&mut opened, "Hat", 3, 4500.0, [0.0, 30.0]);
}

/// A round between the foot and the upright runs out to the sheet's free edges and can't follow the
/// foot: refused with what to do, and doing it gives the round at the new corner. It takes
/// 2 x 2 - pi x 2² / 4 of a mm² off each mm of the 50.
#[test]
fn offset_face_says_to_delete_a_round_that_ends_at_a_free_edge() {
    let mut s = crate::session();
    hat(&mut s);
    let round = json!({"body": "Hat", "edges": [[30, 25, 3]], "radius": 2});
    run(&mut s, "solid.fillet", round);
    let less = 50.0 * (4.0 - std::f64::consts::PI);
    is_sheet(&mut s, "Hat", 4, 4350.0 - less, [3.0, 30.0]);
    let features = s.doc.features.len();
    let e = s.execute("solid.offset_face", &json!({"body": "Hat", "faces": [[15, 25, 3]], "distance": -3})).unwrap_err().to_string();
    assert!(e.contains("delete the round, move the face, then add the round again"), "{e}");
    assert_eq!(s.doc.features.len(), features);
    is_sheet(&mut s, "Hat", 4, 4350.0 - less, [3.0, 30.0]);
    let middle = 2.0 * 0.5_f64.sqrt();
    run(&mut s, "face.delete", json!({"body": "Hat", "faces": [[28.0 + middle, 25.0, 5.0 - middle]]}));
    offset(&mut s, json!([15, 25, 3]), json!(-3));
    run(&mut s, "solid.fillet", json!({"body": "Hat", "edges": [[30, 25, 0]], "radius": 2}));
    is_sheet(&mut s, "Hat", 4, 4500.0 - less, [0.0, 30.0]);
}

/// What the move gives is a sheet like any other: Thicken by 1 makes 90 x 50 x 1 = 4500 mm³ of it, its
/// two square corners turning opposite ways, one as much longer on that side as the other is shorter.
#[test]
fn a_surface_body_with_a_moved_face_thickens() {
    let mut s = crate::session();
    hat(&mut s);
    offset(&mut s, json!([15, 25, 3]), json!(-3));
    run(&mut s, "surface.thicken", json!({"bodies": ["Hat"], "thickness": 1, "body_name": "Plate"}));
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Plate"]}));
    let got = measured["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((got - 4500.0).abs() < 1e-5, "{got}");
}

/// In a component moved 100 along Y the pick is where the face is seen, and the move is the same.
#[test]
fn offset_face_moves_a_surface_body_of_a_moved_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    hat(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Part:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 100, 0]}));
    offset(&mut s, json!([15, 125, 3]), json!(-3));
    is_sheet(&mut s, "Hat", 3, 4500.0, [0.0, 30.0]);
}

/// The foot moved level with the top would leave the upright no height: refused for that, in words of
/// its own, and the design stays as it was.
#[test]
fn offset_face_refuses_to_close_a_face_of_a_surface_body() {
    let mut s = crate::session();
    hat(&mut s);
    let features = s.doc.features.len();
    let e = s.execute("solid.offset_face", &json!({"body": "Hat", "faces": [[15, 25, 3]], "distance": 27})).unwrap_err().to_string();
    assert!(!e.contains("invalid argument"), "{e}");
    assert_eq!(s.doc.features.len(), features);
    is_sheet(&mut s, "Hat", 3, 4350.0, [3.0, 30.0]);
}

/// The square 10 x 10 from x = 10 to 20 turned all the way round Y: a surface body `Ring` that closes
/// on itself. Two annuli of pi (20² - 10²) and walls of 2 pi x 20 x 10 and 2 pi x 10 x 10: 1200 pi mm².
fn ring(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.revolve", json!({"sketch": "R", "axis": "y", "body_name": "Ring"}));
    is_sheet(s, "Ring", 4, 1200.0 * std::f64::consts::PI, [-20.0, 20.0]);
}

/// A surface body that closes moves its faces as it did before open ones could (0.72.0 gives these
/// values): the ring's flat end 2 out makes it 12 high, 600 pi + 60 pi x 12 = 1320 pi mm², still a
/// surface body, also when the design is opened again. Stitched, it holds 300 pi x 12 = 3600 pi mm³.
#[test]
fn offset_face_still_moves_a_surface_body_that_closes() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    ring(&mut s);
    run(&mut s, "solid.offset_face", json!({"body": "Ring", "faces": [[15, 10, 0]], "distance": 2}));
    is_sheet(&mut s, "Ring", 4, 1320.0 * PI, [-20.0, 20.0]);
    let mut s = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    is_sheet(&mut s, "Ring", 4, 1320.0 * PI, [-20.0, 20.0]);
    run(&mut s, "surface.stitch", json!({"bodies": ["Ring"]}));
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Ring"]}));
    let volume = measured["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 3600.0 * PI).abs() < 1e-5, "{volume}");
}

/// The same ring read from a STEP file, which the kernel holds as a closed sheet with nothing inside,
/// not as a solid the model calls a surface: its end moves too, as in 0.72.0.
#[test]
fn offset_face_still_moves_an_imported_surface_body_that_closes() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    ring(&mut s);
    let dir = std::env::temp_dir().join(format!("solidcraft-38616-ring-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ring.step");
    run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    is_sheet(&mut s, "Ring", 4, 1200.0 * PI, [-20.0, 20.0]);
    assert!(s.model.state().body("Ring").unwrap().body.is_surface());
    run(&mut s, "solid.offset_face", json!({"body": "Ring", "faces": [[15, 10, 0]], "distance": 2}));
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Ring"]}));
    let b = &measured["bodies"][0];
    assert_eq!(b["faces"].as_u64(), Some(4), "{b}");
    let (area, top) = (b["area_mm2"].as_f64().unwrap(), b["bbox"]["max"][1].as_f64().unwrap());
    assert!((area - 1320.0 * PI).abs() < 1e-5 && (top - 12.0).abs() < 1e-6, "{b}");
}

/// Strips along (0, 0), (40, 0), (40, 20), (10, 20), (10, 10) in x and z: the last hangs over the first.
/// The first moved up 15 stands at z = 15, through the hanging one, which reaches from 20 down to 10.
#[test]
fn offset_face_refuses_to_push_a_surface_body_through_itself() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "C"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, -20], [10, -20], [10, -10]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "C", "curves": ["l1", "l2", "l3", "l4"], "distance": 50, "body_name": "Hat"}));
    let e = s.execute("solid.offset_face", &json!({"body": "Hat", "faces": [[20, 25, 0]], "distance": 15})).unwrap_err().to_string();
    assert!(e.contains("pass through itself"), "{e}");
}

/// A box 40 x 30 x 15 with its upright edge at the origin rounded, r = 0.6356, and the round deleted. The
/// top moved up 2.3124 keeps its quarter of a circle as its free edge: 2 (1200 - (1 - pi/4) r²) and the
/// walls (140 - 2 r) x 17.3124 make 4801.555 mm². With the rest of the circle it was pi r² = 1.269 less.
#[test]
fn offset_face_keeps_the_free_arc_of_a_deleted_round() {
    use std::f64::consts::{FRAC_1_SQRT_2, PI};
    let mut s = crate::session();
    let r = 0.6356;
    let on = r * (1.0 - FRAC_1_SQRT_2);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 15, "body_name": "Hat"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 7.5]], "radius": r}));
    run(&mut s, "face.delete", json!({"body": "Hat", "faces": [[on, on, 7.5]], "heal": false}));
    offset(&mut s, json!([28, 21, 15]), json!(2.3124));
    let area = 2.0 * (1200.0 - (1.0 - PI / 4.0) * r * r) + (140.0 - 2.0 * r) * 17.3124;
    assert!((area - 4801.555).abs() < 1e-3, "{area}");
    is_sheet(&mut s, "Hat", 6, area, [0.0, 17.3124]);
}

/// A box 40 x 30 x 10 whose front top edge has a round of 8, made keeping the edges past it, and whose
/// back is deleted. The top moved in by 1, the round follows with 1 left of the front below it: the
/// bottom 1200, the top 40 x 22, the front 40, the round 40 x 4 pi and two ends of 30 x 9 less (1 - pi/4) 64
/// each, 2532 + 192 pi mm² (100 more before the move). Moved in by 4 the round would take the whole front, which a surface body has
/// to keep: refused, and the body stays as it was.
#[test]
fn offset_face_moves_a_round_that_keeps_its_edges_on_a_surface_body() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Hat"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 8, "overflow": "keep_edges"}));
    run(&mut s, "face.delete", json!({"body": "Hat", "faces": [[20, 30, 5]], "heal": false}));
    let before = 2632.0 + 192.0 * PI;
    is_sheet(&mut s, "Hat", 6, before, [0.0, 10.0]);
    s.execute("solid.offset_face", &json!({"body": "Hat", "faces": [[20, 20, 10]], "distance": -4})).unwrap_err();
    is_sheet(&mut s, "Hat", 6, before, [0.0, 10.0]);
    offset(&mut s, json!([20, 20, 10]), json!(-1));
    is_sheet(&mut s, "Hat", 6, 2532.0 + 192.0 * PI, [0.0, 9.0]);
}
