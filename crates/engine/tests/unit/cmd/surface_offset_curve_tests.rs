//! `surface.offset_curve` (#22414): curves at a distance along a face, checked against closed-form
//! values. The same three designs are the command-line examples in the pull request.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The exact pieces of the wire the reply names: their points, `n` steps each.
fn wire_points(s: &Session, reply: &Value, n: usize) -> Vec<Vec<Vec3>> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    let wires = reply["wires"].as_array().unwrap();
    assert!(!wires.is_empty(), "{reply}");
    let mut out = Vec::new();
    for id in wires {
        let w = &sk.wires[sk.wire_index(id.as_str().unwrap()).unwrap()];
        assert!(!w.exact.is_empty(), "the wire keeps its exact curve");
        for piece in &w.exact {
            let e = solidcraft_kernel::record_curve(&piece.curve).unwrap();
            let [a, b] = piece.interval;
            out.push((0..=n).map(|k| e.point(a + (b - a) * k as f64 / n as f64).unwrap()).collect());
        }
    }
    out
}

fn length(pts: &[Vec3]) -> f64 {
    pts.windows(2).map(|w| w[0].dist(w[1])).sum()
}

/// The scratch sheet: an arc 40 wide rising 8 (radius 29, centre (20, −21)), extruded 30 up z.
fn scratch_sheet(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(s, "sketch.arc.three_point", json!({"start": [0, 0], "end": [40, 0], "through": [20, 8]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 30, "body_name": "Sheet"}));
}

#[test]
fn offset_curve_on_the_scratch_sheet_is_the_unrolled_offset() {
    let mut s = crate::session();
    scratch_sheet(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    let r = run(&mut s, "surface.offset_curve", json!({"face": [20, 8, 15], "from": {"edge": [0, 0, 15]}, "distance": 10}));
    // 10 mm along the arc from (0, 0): its angle about the centre (20, −21) turns by 10/29.
    let phi = 21f64.det_atan2(-20.0) - 10.0 / 29.0;
    let (x, y) = (20.0 + 29.0 * phi.det_cos(), -21.0 + 29.0 * phi.det_sin());
    assert!((x - 8.276).abs() < 1e-3, "{x}");
    assert_eq!(r["clipped"], false, "{r}");
    assert!(r["deviation"].as_f64().unwrap() < 1e-6, "{r}");
    let pieces = wire_points(&s, &r, 8);
    assert_eq!(pieces.len(), 1);
    for p in &pieces[0] {
        assert!((p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6 && p.z > -1e-6 && p.z < 30.0 + 1e-6, "{p:?}");
    }
    assert!((length(&pieces[0]) - 30.0).abs() < 1e-6);
    // The arc edge at the bottom, 12 up the sheet: the same arc at z = 12.
    let r = run(&mut s, "surface.offset_curve", json!({"face": [20, 8, 15], "from": {"edge": [20, 8, 0]}, "distance": 12, "tolerance": 1e-5}));
    assert!(r["deviation"].as_f64().unwrap() <= 1e-5, "{r}");
    let pieces = wire_points(&s, &r, 400);
    let sweep = std::f64::consts::PI - 2.0 * 21f64.det_atan2(20.0);
    assert!((length(&pieces[0]) - 29.0 * sweep).abs() < 1e-3, "{}", length(&pieces[0]));
    assert!(pieces[0].iter().all(|p| (p.z - 12.0).abs() < 1e-6 && ((p.x - 20.0).det_hypot(p.y + 21.0) - 29.0).abs() < 1e-4));
}

#[test]
fn offset_curve_on_a_plate_from_an_edge_and_from_a_sketch_line() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[20, 0], [20, 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Offsets"}));
    // The bottom edge (y = 0), 7 in: y = 7 across the plate, 40 long.
    let r = run(&mut s, "surface.offset_curve", json!({"face": [20, 15, 0], "body": "Plate", "from": {"edge": [20, 0, 0]}, "distance": 7}));
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.y - 7.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 40.0).abs() < 1e-9);
    // The line x = 20 of another sketch, 5 toward the face point's side (x = 30): x = 25, 30 long.
    let r = run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 5}));
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.x - 25.0).abs() < 1e-9), "{p:?}");
    assert!((length(p) - 30.0).abs() < 1e-9);
    // And to the other side.
    let r = run(&mut s, "surface.offset_curve", json!({"face": [10, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 5}));
    assert!(wire_points(&s, &r, 4)[0].iter().all(|q| (q.x - 15.0).abs() < 1e-9));
}

#[test]
fn offset_curve_in_an_earlier_sketch_reports_the_model_before_it() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Offsets"}));
    run(&mut s, "sketch.finish", json!({}));
    // A later feature removes the plate: the earlier sketch still sees it, and so does the report.
    run(&mut s, "solid.remove", json!({"bodies": ["Plate"]}));
    run(&mut s, "sketch.edit", json!({"sketch": "Offsets", "restore_marker": false}));
    let r = run(&mut s, "surface.offset_curve", json!({"face": [20, 15, 0], "body": "Plate", "from": {"edge": [20, 0, 0]}, "distance": 7}));
    // The bottom edge 7 in: y = 7 across the plate, 40 long, not cut by the plate's sides.
    assert_eq!(r["clipped"], false, "{r}");
    assert!(r["deviation"].as_f64().unwrap() < 1e-9, "{r}");
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.y - 7.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 40.0).abs() < 1e-9);
}

#[test]
fn offset_curve_up_a_cylinder_is_its_circle() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 6, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let rim = [6.0 * 2f64.det_cos(), 6.0 * 2f64.det_sin()];
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [rim[0], rim[1], 10], "from": {"edge": [rim[0], rim[1], 0]}, "distance": 5, "tolerance": 1e-4}),
    );
    assert!(r["deviation"].as_f64().unwrap() <= 1e-4, "{r}");
    let total: f64 = wire_points(&s, &r, 800).iter().map(|p| length(p)).sum();
    // 2π · 6 = 37.699.
    assert!((total - std::f64::consts::TAU * 6.0).abs() < 1e-3, "{total}");
    for p in wire_points(&s, &r, 16).iter().flatten() {
        assert!((p.z - 5.0).abs() < 1e-6 && (p.x.det_hypot(p.y) - 6.0).abs() < 1e-4, "{p:?}");
    }
}

/// The plate of `offset_curve_on_a_plate_from_an_edge_and_from_a_sketch_line`, a sketch `Mark`
/// with the line x = 20 across it (its id returned) and an XZ sketch `Offsets` being edited.
fn plate_with_a_mark(s: &mut Session) -> String {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let line = run(s, "sketch.line", json!({"points": [[20, 0], [20, 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Offsets"}));
    line
}

/// The offset-curve link of the sketch being edited.
fn the_link(s: &Session, link: &str) -> solidcraft_sketch::LinkSource {
    let st = s.model.state();
    st.sketch(s.active_sketch.unwrap()).unwrap().sketch.link(link).unwrap().source.clone()
}

/// Flip: the face point at x = 30 picks the x > 20 side, flipped the curve goes to x = 15; the
/// link keeps `flip`, and an edge refuses it (its offset always goes into the face).
#[test]
fn offset_curve_flip_goes_to_the_other_side_of_the_face_point() {
    let mut s = Session::default();
    let line = plate_with_a_mark(&mut s);
    let r = run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 5, "flip": true}));
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.x - 15.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 30.0).abs() < 1e-9);
    assert!(matches!(the_link(&s, r["link"].as_str().unwrap()), solidcraft_sketch::LinkSource::FaceOffset { flip: true, .. }));
    // Not flipped (false is the default): x = 25, and the saved link has no `flip` key.
    let r =
        run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 5, "flip": false}));
    assert!(wire_points(&s, &r, 4)[0].iter().all(|q| (q.x - 25.0).abs() < 1e-9));
    let saved = serde_json::to_value(the_link(&s, r["link"].as_str().unwrap())).unwrap();
    assert!(saved.get("flip").is_none(), "{saved}");
    let e = s
        .execute("surface.offset_curve", &json!({"face": [20, 15, 0], "from": {"edge": [20, 0, 0]}, "distance": 7, "flip": true}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("always goes into the face"), "{e}");
    let e = s
        .execute("surface.offset_curve", &json!({"face": [20, 15, 0], "from": {"edge": [20, 0, 0]}, "distance": 7, "flip": 1}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("flip"), "{e}");
}

/// `link`: an offset curve changed in place keeps its link and 3D curve ids, in one undo step.
#[test]
fn offset_curve_link_changes_an_offset_curve_in_place() {
    let mut s = Session::default();
    let line = plate_with_a_mark(&mut s);
    let made = run(&mut s, "surface.offset_curve", json!({"face": [20, 15, 0], "body": "Plate", "from": {"edge": [20, 0, 0]}, "distance": 7}));
    let (link, wire) = (made["link"].as_str().unwrap().to_string(), made["wires"][0].as_str().unwrap().to_string());
    // The same link, now 12 from the edge: y = 12, still 40 long.
    let r = run(&mut s, "surface.offset_curve", json!({"face": [20, 15, 0], "from": {"edge": [20, 0, 0]}, "distance": 12, "link": link}));
    assert_eq!((r["link"].as_str(), r["wires"][0].as_str()), (Some(link.as_str()), Some(wire.as_str())), "{r}");
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.y - 12.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 40.0).abs() < 1e-9);
    let st = s.model.state();
    let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
    assert_eq!((sk.links.len(), sk.wires.len()), (1, 1));
    drop(st);
    // Now from the Mark line, 5 toward x = 10, flipped: x = 25, 30 long; then one undo is y = 12.
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [10, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 5, "flip": true, "tolerance": 0.001, "link": link}),
    );
    assert!(wire_points(&s, &r, 4)[0].iter().all(|q| (q.x - 25.0).abs() < 1e-9));
    let stored = |s: &Session| match the_link(s, &link) {
        solidcraft_sketch::LinkSource::FaceOffset { flip, distance, tolerance, .. } => (flip, distance, tolerance),
        other => panic!("{other:?}"),
    };
    assert_eq!(stored(&s), (true, 5.0, Some(0.001)));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(stored(&s), (false, 12.0, None));
    // A link that is not an offset curve, and one that is not there, are refused and change nothing.
    let other = run(&mut s, "sketch.isoparametric_curve", json!({"face": [20, 15, 0]}))["link"].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    for bad in [other.as_str(), "nope"] {
        let e = s
            .execute("surface.offset_curve", &json!({"face": [20, 15, 0], "from": {"edge": [20, 0, 0]}, "distance": 3, "link": bad}))
            .unwrap_err()
            .to_string();
        assert!(e.contains(bad), "{e}");
    }
    assert_eq!(s.doc.to_json(), before);
}

/// The pull request's examples 2 and 3: an offset curve changed in place on the scratch sheet
/// (10 then 5 mm from the straight edge; 50 is refused and keeps it) and up a cylinder (5 then
/// 8 mm from the rim), with the refusals of a missing link and a `flip` that is not a boolean.
#[test]
fn offset_curve_edits_on_the_scratch_sheet_and_the_cylinder() {
    let mut s = Session::default();
    scratch_sheet(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    let call = |d: f64| json!({"face": [20, 8, 15], "from": {"edge": [0, 0, 15]}, "distance": d});
    let made = run(&mut s, "surface.offset_curve", call(10.0));
    let link = made["link"].as_str().unwrap().to_string();
    let mut edit = call(5.0);
    edit["link"] = json!(link);
    let r = run(&mut s, "surface.offset_curve", edit);
    // 5 mm along the arc from (0, 0): the angle about (20, −21) turns by 5/29.
    let phi = 21f64.det_atan2(-20.0) - 5.0 / 29.0;
    let (x, y) = (20.0 + 29.0 * phi.det_cos(), -21.0 + 29.0 * phi.det_sin());
    assert!((x - 3.8993).abs() < 1e-3 && (y - 3.1201).abs() < 1e-3, "{x} {y}");
    let p = &wire_points(&s, &r, 8)[0];
    assert!(p.iter().all(|q| (q.x - x).abs() < 1e-6 && (q.y - y).abs() < 1e-6), "{p:?}");
    assert!((length(p) - 30.0).abs() < 1e-6);
    assert_eq!(r["wires"], made["wires"]);
    let mut wide = call(50.0);
    wide["link"] = json!(link);
    let before = s.doc.to_json();
    assert!(s.execute("surface.offset_curve", &wide).unwrap_err().to_string().contains("runs off the face everywhere"));
    assert_eq!(s.doc.to_json(), before, "a refused edit keeps the curve as it was");

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 6, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rings"}));
    let rim = [6.0 * 2f64.det_cos(), 6.0 * 2f64.det_sin()];
    let ring = |d: f64| json!({"face": [rim[0], rim[1], 10], "from": {"edge": [rim[0], rim[1], 0]}, "distance": d, "tolerance": 1e-4});
    let made = run(&mut s, "surface.offset_curve", ring(5.0));
    let mut edit = ring(8.0);
    edit["link"] = made["link"].clone();
    let r = run(&mut s, "surface.offset_curve", edit);
    assert!(r["deviation"].as_f64().unwrap() <= 1e-4, "{r}");
    let total: f64 = wire_points(&s, &r, 800).iter().map(|p| length(p)).sum();
    assert!((total - std::f64::consts::TAU * 6.0).abs() < 1e-3, "{total}");
    for p in wire_points(&s, &r, 16).iter().flatten() {
        assert!((p.z - 8.0).abs() < 1e-6 && (p.x.det_hypot(p.y) - 6.0).abs() < 1e-4, "{p:?}");
    }
    let mut missing = ring(3.0);
    missing["link"] = json!("nope");
    assert!(s.execute("surface.offset_curve", &missing).unwrap_err().to_string().contains("no link `nope`"));
    let mut not_bool = ring(3.0);
    not_bool["flip"] = json!("yes");
    assert!(s.execute("surface.offset_curve", &not_bool).unwrap_err().to_string().contains("flip"));
}

#[test]
fn offset_curve_refusals() {
    let mut s = crate::session();
    scratch_sheet(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Off"}));
    let off = run(&mut s, "sketch.line", json!({"points": [[10, -10], [30, -10]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let call = json!({"face": [20, 8, 15], "from": {"edge": [0, 0, 15]}, "distance": 10});
    // No sketch being edited.
    assert!(s.execute("surface.offset_curve", &call).is_err());
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    let err = |s: &mut Session, p: Value| s.execute("surface.offset_curve", &p).unwrap_err().to_string();
    // The sheet is 44.1 mm across: 50 runs off it everywhere.
    let e = err(&mut s, json!({"face": [20, 8, 15], "from": {"edge": [0, 0, 15]}, "distance": 50}));
    assert!(e.contains("runs off the face everywhere"), "{e}");
    let e = err(&mut s, json!({"face": [20, 8, 15], "from": {"edge": [0, 0, 15]}, "distance": 0}));
    assert!(e.contains("more than 0"), "{e}");
    let e = err(&mut s, json!({"face": [20, 8, 15], "from": {"body": "Sheet"}, "distance": 5}));
    assert!(e.contains("`from` must be"), "{e}");
    let e = err(&mut s, json!({"face": [20, 8, 15], "from": {"edge": [0, 0, 15]}, "distance": 5, "tolerance": -1}));
    assert!(e.contains("tolerance"), "{e}");
    // A line of a sketch (made before this one) that does not lie on the sheet.
    let e = err(&mut s, json!({"face": [20, 8, 15], "from": {"sketch": "Off", "curve": off}, "distance": 5}));
    assert!(e.contains("not on the face"), "{e}");
    // Nothing was added by the refusals.
    let st = s.model.state();
    assert!(st.sketch(s.active_sketch.unwrap()).unwrap().sketch.wires.is_empty());
}

/// `link` keeps the frame its source sketch was captured with when that sketch is read again: an
/// offset curve of a sketch in component Work reads the Mark line of a sketch in component
/// Skeleton (pinned where Skeleton stood). Skeleton is then moved 3 across the face (x, so the
/// line stays on it, at x = 23), and the curve changed to a distance of 6 from the same line:
/// Mark keeps the pin it had, not one taken where Skeleton stands now.
#[test]
fn offset_curve_link_edit_keeps_the_pin_of_a_source_it_still_reads() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Skeleton", "parent": "root", "grounded": true}));
    let skeleton = s.doc.occurrence_of(s.doc.find_component("Skeleton").unwrap()).unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[20, 0], [20, 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let mark = s.doc.features.iter().find(|f| f.name == "Mark").unwrap().id;
    run(&mut s, "component.create", json!({"name": "Work", "parent": "root", "grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Offsets"}));
    let pins = |s: &Session, link: &str| -> Vec<(u64, [[f64; 4]; 4])> {
        let st = s.model.state();
        let sk = &st.sketch(s.active_sketch.unwrap()).unwrap().sketch;
        sk.link(link).unwrap().sketch_placements.iter().map(|p| (p.sketch, p.placement)).collect()
    };
    let made =
        run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "body": "Plate", "from": {"sketch": "Mark", "curve": line}, "distance": 5}));
    let link = made["link"].as_str().unwrap().to_string();
    let before = pins(&s, &link);
    assert_eq!(before.iter().map(|(id, _)| *id).collect::<Vec<_>>(), vec![mark]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": skeleton, "translate": [3, 0, 0], "move_grounded": true}));
    run(&mut s, "sketch.edit", json!({"sketch": "Offsets"}));
    run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 6, "link": link}));
    assert_eq!(pins(&s, &link), before, "the edit kept Mark's captured frame");
}

/// `link` in an assembly: an offset curve of a sketch in component Work, changed to read the Mark
/// line of a sketch in component Skeleton, captures that sketch's placement as a new link does;
/// changed back to an edge it keeps none (the old pin would no longer match its source).
#[test]
fn offset_curve_link_keeps_the_sketch_placements_of_its_new_source() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Skeleton", "parent": "root", "grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[20, 0], [20, 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let mark = s.doc.features.iter().find(|f| f.name == "Mark").unwrap().id;
    run(&mut s, "component.create", json!({"name": "Work", "parent": "root", "grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Offsets"}));
    let pins = |s: &Session, link: &str| -> Vec<u64> {
        let st = s.model.state();
        st.sketch(s.active_sketch.unwrap()).unwrap().sketch.link(link).unwrap().sketch_placements.iter().map(|p| p.sketch).collect()
    };
    let made = run(&mut s, "surface.offset_curve", json!({"face": [20, 15, 0], "body": "Plate", "from": {"edge": [20, 0, 0]}, "distance": 7}));
    let link = made["link"].as_str().unwrap().to_string();
    assert_eq!(pins(&s, &link), Vec::<u64>::new());
    // From the Mark line, 5 toward x = 30: x = 25, 30 long, with the Mark sketch pinned.
    let r = run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 5, "link": link}));
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.x - 25.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 30.0).abs() < 1e-9);
    assert_eq!(pins(&s, &link), vec![mark]);
    // Back to the bottom edge, 12 in: y = 12, 40 long, and no pin left.
    let r = run(&mut s, "surface.offset_curve", json!({"face": [20, 15, 0], "from": {"edge": [20, 0, 0]}, "distance": 12, "link": link}));
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.y - 12.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 40.0).abs() < 1e-9);
    assert_eq!(pins(&s, &link), Vec::<u64>::new());
}

/// `link` reads a source sketch it already read where that sketch was captured, as the link's
/// refresh does: the Mark line of component Skeleton, pinned with Skeleton where it stood, and
/// Skeleton then lifted 5 off the plate. Changing the distance alone (5 to 6) is not refused for
/// a line no longer on the face: the curve is 6 from the line where it was captured, x = 26 on
/// the plate, in the reply's report, the stored 3D curve and the model.
#[test]
fn offset_curve_link_edit_reads_its_source_sketch_where_it_was_captured() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Skeleton", "parent": "root", "grounded": true}));
    let skeleton = s.doc.occurrence_of(s.doc.find_component("Skeleton").unwrap()).unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[20, 0], [20, 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name": "Work", "parent": "root", "grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Offsets"}));
    let made =
        run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "body": "Plate", "from": {"sketch": "Mark", "curve": line}, "distance": 5}));
    let (link, wire) = (made["link"].as_str().unwrap().to_string(), made["wires"][0].as_str().unwrap().to_string());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": skeleton, "translate": [0, 0, 5], "move_grounded": true}));
    run(&mut s, "sketch.edit", json!({"sketch": "Offsets"}));
    let r = run(&mut s, "surface.offset_curve", json!({"face": [30, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": 6, "link": link}));
    assert!(r["deviation"].as_f64().unwrap() < 1e-9, "{r}");
    assert_eq!(r["wires"], json!([wire]));
    let at_26 = |pts: &[Vec3]| pts.len() >= 2 && pts.iter().all(|q| (q.x - 26.0).abs() < 1e-9 && q.z.abs() < 1e-9);
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let stored = &sk.wires[sk.wire_index(&wire).unwrap()].pts;
    assert!(at_26(stored), "{stored:?}");
    let p = &wire_points(&s, &r, 4)[0];
    assert!(at_26(p), "{p:?}");
    assert!((length(p) - 30.0).abs() < 1e-9);
}

/// `link` with fewer pieces than before: on a plate notched from the top (x 15 to 25, down to
/// y = 15), 20 from the bottom edge crosses the notch (two curves) and 10 does not (one). A 3D
/// point held to each piece's start: the change keeps the first piece's id and its constraint,
/// and the other piece's constraint goes with it, so the sketch still solves.
#[test]
fn offset_curve_link_edit_drops_the_constraints_of_a_piece_it_no_longer_makes() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Notched"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [25, 30], [25, 15], [15, 15], [15, 30], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Notched", "body_name": "Plate"}));
    run(&mut s, "sketch.create3d", json!({"name": "Offsets"}));
    let call = |d: f64| json!({"face": [5, 5, 0], "body": "Plate", "from": {"edge": [5, 0, 0]}, "distance": d});
    let made = run(&mut s, "surface.offset_curve", call(20.0));
    let link = made["link"].as_str().unwrap().to_string();
    let pieces: Vec<String> = made["wires"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
    assert_eq!(pieces.len(), 2, "{made}");
    for (k, piece) in pieces.iter().enumerate() {
        let x = 5.0 + 30.0 * k as f64;
        let q = run(&mut s, "sketch.point3d", json!({"point": [x, 25, 3]}))["point"].as_str().unwrap().to_string();
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{piece}.start"), "b": q}));
    }
    let on = |s: &Session, w: &str| {
        let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        sk.wire_constraints.iter().filter(|c| c.kind.wires().contains(&w)).count()
    };
    assert_eq!((on(&s, &pieces[0]), on(&s, &pieces[1])), (1, 1));
    let mut edit = call(10.0);
    edit["link"] = json!(link);
    let r = run(&mut s, "surface.offset_curve", edit);
    assert_eq!(r["wires"], json!([pieces[0]]), "{r}");
    let p = &wire_points(&s, &r, 4)[0];
    assert!(p.iter().all(|q| (q.y - 10.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 40.0).abs() < 1e-9);
    assert_eq!((on(&s, &pieces[0]), on(&s, &pieces[1])), (1, 0));
    let mut sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap().clone();
    assert_eq!(sk.prune_wire_constraints(), 0, "every 3D constraint left names a curve the sketch has");
    run(&mut s, "sketch.finish", json!({}));
}

/// The same with a 3D control point spline as the source: a 3D sketch `Spline` in Skeleton with
/// the controls (20, 0, 0), (20, 15, 0), (20, 30, 0) (the line x = 20 across the plate), read by
/// its controls, not its samples. Skeleton lifted 5 off the plate, the distance changed from 5 to
/// 6: the controls are read where they were captured too, and the curve is at x = 26.
#[test]
fn offset_curve_link_edit_reads_a_captured_control_spline_where_it_was_captured() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Skeleton", "parent": "root", "grounded": true}));
    let skeleton = s.doc.occurrence_of(s.doc.find_component("Skeleton").unwrap()).unwrap().id;
    run(&mut s, "sketch.create3d", json!({"name": "Spline"}));
    let spline = run(&mut s, "sketch.spline3d.control_point", json!({"points": [[20, 0, 0], [20, 15, 0], [20, 30, 0]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name": "Work", "parent": "root", "grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Offsets"}));
    let call = |d: f64| json!({"face": [30, 15, 0], "body": "Plate", "from": {"sketch": "Spline", "curve": spline}, "distance": d});
    let made = run(&mut s, "surface.offset_curve", call(5.0));
    let at = |x: f64, pts: &[Vec3]| pts.len() >= 2 && pts.iter().all(|q| (q.x - x).abs() < 1e-6 && q.z.abs() < 1e-6);
    assert!(at(25.0, &wire_points(&s, &made, 4)[0]), "{made}");
    let (link, wire) = (made["link"].as_str().unwrap().to_string(), made["wires"][0].as_str().unwrap().to_string());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": skeleton, "translate": [0, 0, 5], "move_grounded": true}));
    run(&mut s, "sketch.edit", json!({"sketch": "Offsets"}));
    let mut edit = call(6.0);
    edit["link"] = json!(link);
    let r = run(&mut s, "surface.offset_curve", edit);
    assert_eq!(r["wires"], json!([wire]));
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let stored = &sk.wires[sk.wire_index(&wire).unwrap()].pts;
    assert!(at(26.0, stored), "{stored:?}");
    let p = &wire_points(&s, &r, 4)[0];
    assert!(at(26.0, p), "{p:?}");
    assert!((length(p) - 30.0).abs() < 1e-6);
}

/// A sheet extruded 10 up z from a line (0, 0)-(20, 0) and the curves after it (#34046).
fn tangent_sheet(s: &mut Session, more: &[Value]) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    for c in more {
        let id = c["command"].as_str().unwrap();
        run(s, id, c["params"].clone());
    }
    run(s, "sketch.finish", json!({}));
    let mut curves = vec![json!("l1")];
    curves.extend(more.iter().map(|c| json!(if c["command"] == "sketch.line" { "l2" } else { "a1" })));
    run(s, "surface.extrude", json!({"sketch": "S", "curves": curves, "distance": 10, "body_name": "W"}));
    run(s, "sketch.create3d", json!({"name": "C"}));
}

fn arc() -> Value {
    json!({"command": "sketch.arc.center_point", "params": {"center": [20, 10], "start": [20, 0], "end": [30, 10]}})
}

/// The issue's case: the plane's bottom edge offset 5 runs on along the quarter cylinder R10
/// tangent to it at x = 20: the line z = 5 (20 long) and the quarter circle R10 at z = 5
/// (10 π / 2 long, the cylinder's rulings being its geodesics up from the base), one curve over
/// both faces 20 + 5 π = 35.708 mm long. The chain stops at the sheet's bottom corners
/// (0, 0, 0) and (30, 10, 0), which the reply gives.
#[test]
fn offset_curve_runs_on_across_a_smooth_edge() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc()]);
    let r =
        run(&mut s, "surface.offset_curve", json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [10, 0, 0]}, "distance": 5, "tolerance": 1e-4}));
    assert_eq!(r["clipped"], false, "{r}");
    let total: f64 = wire_points(&s, &r, 400).iter().map(|p| length(p)).sum();
    assert!((total - (20.0 + 5.0 * std::f64::consts::PI)).abs() < 2e-3, "{total} {r}");
    for p in wire_points(&s, &r, 16).iter().flatten() {
        assert!((p.z - 5.0).abs() < 1e-4, "{p:?}");
    }
    // one wire over both faces
    assert_eq!(r["wires"].as_array().map(Vec::len), Some(1), "{r}");
    let stops = r["stopped_at"].as_array().unwrap();
    assert_eq!(stops.len(), 2, "{r}");
    for want in [[0.0, 0.0, 0.0], [30.0, 10.0, 0.0]] {
        assert!(stops.iter().any(|p| (0..3).all(|i| (p[i].as_f64().unwrap() - want[i]).abs() < 1e-6)), "{want:?} {r}");
    }
}

/// A crease: the second line (20, 0)-(20, 20) turns a right angle, so the bottom edge's offset
/// stays on the first plane, the line z = 5 from x = 0 to 20, and the chain stops at (20, 0, 0).
#[test]
fn offset_curve_stops_at_a_crease_and_says_where() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[json!({"command": "sketch.line", "params": {"points": [[20, 0], [20, 20]]}})]);
    let r = run(&mut s, "surface.offset_curve", json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [10, 0, 0]}, "distance": 5}));
    let total: f64 = wire_points(&s, &r, 8).iter().map(|p| length(p)).sum();
    assert!((total - 20.0).abs() < 1e-6, "{total} {r}");
    // the chain stops at both ends of the edge, the crease's foot among them
    let stops = r["stopped_at"].as_array().unwrap();
    assert_eq!(stops.len(), 2, "{r}");
    assert!(stops.iter().any(|p| (p[0].as_f64().unwrap() - 20.0).abs() < 1e-6 && p[1].as_f64().unwrap().abs() < 1e-6), "{r}");
}

/// Three faces: plane, quarter cylinder R10, plane (x = 30 from y = 10 to 30): the offset 5 up
/// runs over all three, 20 + 5 π + 20 = 55.708 mm.
#[test]
fn offset_curve_runs_over_a_chain_of_three_faces() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc(), json!({"command": "sketch.line", "params": {"points": [[30, 10], [30, 30]]}})]);
    let r =
        run(&mut s, "surface.offset_curve", json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [10, 0, 0]}, "distance": 5, "tolerance": 1e-4}));
    let total: f64 = wire_points(&s, &r, 400).iter().map(|p| length(p)).sum();
    assert!((total - (40.0 + 5.0 * std::f64::consts::PI)).abs() < 3e-3, "{total} {r}");
}

/// A hole in the plane: the issue's sheet trimmed by the cylinder R2 about the line x = 16,
/// z = 5 (along y). The plane's left edge offset 25 crosses onto the cylinder 5 along it (the
/// vertical line through (20 + 10 sin 0.5, 10 − 10 cos 0.5)) only where its geodesic, the line
/// at the station's height, misses the hole: z outside (3, 7). The stations that run over the
/// hole leave, so the offset is cut there instead of crossing through it. Each leg is read at
/// 32 points along its 20 mm, so a chord of the hole shorter than 20 / 32 = 0.625 mm may slip
/// between them: 2 √(4 − (5 − z)²) < 0.625 for |5 − z| > 1.9754, so each run ends between
/// z = 3 and 3.0246 (and 6.9754 and 7), 6 to 6.049 mm in all.
#[test]
fn offset_curve_does_not_cross_a_smooth_edge_through_a_hole() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    let a = arc();
    run(&mut s, a["command"].as_str().unwrap(), a["params"].clone());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1", "a1"], "distance": 10, "body_name": "W"}));
    // the XZ sketch's second axis is −z: the circle about (16, 5), the tube from y = −10 to 10
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "H", "offset": -10}));
    run(&mut s, "sketch.circle.center", json!({"center": [16, -5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "H", "curves": ["c1"], "distance": 20, "body_name": "T"}));
    run(&mut s, "surface.trim", json!({"body": "W", "with": "T", "keep": [5, 0, 2], "keep_with": [16, -5, 7]}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let r =
        run(&mut s, "surface.offset_curve", json!({"face": [5, 0, 2], "body": "W", "from": {"edge": [0, 0, 5]}, "distance": 25, "tolerance": 1e-4}));
    assert_eq!(r["clipped"], true, "{r}");
    let (x, y) = (20.0 + 10.0 * 0.5f64.det_sin(), 10.0 - 10.0 * 0.5f64.det_cos());
    let pts = wire_points(&s, &r, 32);
    for p in pts.iter().flatten() {
        assert!((p.x - x).abs() < 1e-3 && (p.y - y).abs() < 1e-3, "{p:?} {r}");
        // nothing behind the hole
        assert!(!(3.03..=6.97).contains(&p.z), "{p:?} {r}");
    }
    let total: f64 = pts.iter().map(|p| length(p)).sum();
    assert!((6.0 - 1e-3..=6.05).contains(&total), "{total} {r}");
}

/// A hole in the picked face on the geodesics' way, the face joined to a cylinder across a smooth
/// edge (#34046): the issue's sheet trimmed by the cylinder R2 about the line x = 4, z = 5 (along
/// y). The plane's left edge offset 8 is the line x = 8 (z from 0 to 10, 10 long) past the hole
/// (x from 2 to 6), as on a face alone: every geodesic ends on the plane, so none is read as
/// crossing onto the cylinder, and the hole they run over does not cut the offset.
#[test]
fn offset_curve_past_a_hole_on_its_own_face_is_the_single_face_offset() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    let a = arc();
    run(&mut s, a["command"].as_str().unwrap(), a["params"].clone());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1", "a1"], "distance": 10, "body_name": "W"}));
    // the XZ sketch's second axis is −z: the circle about (4, 5), the tube from y = −10 to 10
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "H", "offset": -10}));
    run(&mut s, "sketch.circle.center", json!({"center": [4, -5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "H", "curves": ["c1"], "distance": 20, "body_name": "T"}));
    run(&mut s, "surface.trim", json!({"body": "W", "with": "T", "keep": [10, 0, 2], "keep_with": [4, -5, 7]}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let r =
        run(&mut s, "surface.offset_curve", json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [0, 0, 5]}, "distance": 8, "tolerance": 1e-4}));
    assert_eq!(r["clipped"], false, "{r}");
    let pts = wire_points(&s, &r, 32);
    for p in pts.iter().flatten() {
        assert!((p.x - 8.0).abs() < 1e-4 && p.y.abs() < 1e-4, "{p:?} {r}");
    }
    let total: f64 = pts.iter().map(|p| length(p)).sum();
    assert!((total - 10.0).abs() < 1e-4, "{total} {r}");
}

/// The exact pieces of sketch `sketch`'s wires as the model holds them now, `n` steps each.
fn sketch_wire_points(s: &Session, sketch: u64, n: usize) -> Vec<Vec<Vec3>> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let st = s.model.state();
    let sk = &st.sketch(sketch).unwrap().sketch;
    let mut out = Vec::new();
    for w in &sk.wires {
        for piece in &w.exact {
            let e = solidcraft_kernel::record_curve(&piece.curve).unwrap();
            let [a, b] = piece.interval;
            out.push((0..=n).map(|k| e.point(a + (b - a) * k as f64 / n as f64).unwrap()).collect());
        }
    }
    out
}

/// The issue's case (#34047): parameter L = 10 mm, the 20 × 20 sheet's edge y = 0 offset by
/// `L/2`: the line y = 5 (the plane's offset is the parallel line). The link keeps the
/// expression; after L = 16 mm the curve is the line y = 8 (16 / 2), and after renaming L the
/// expression names the new name and the curve stays.
#[test]
fn offset_curve_distance_follows_a_parameter() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let id = s.active_sketch.unwrap();
    let r = run(&mut s, "surface.offset_curve", json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": "L/2"}));
    let link = r["link"].as_str().unwrap().to_string();
    match the_link(&s, &link) {
        solidcraft_sketch::LinkSource::FaceOffset { distance, distance_expr, .. } => {
            assert!((distance - 5.0).abs() < 1e-12 && distance_expr.as_deref().is_some_and(|e| e.contains('L')), "{distance} {distance_expr:?}");
        }
        other => panic!("{other:?}"),
    }
    run(&mut s, "sketch.finish", json!({}));
    let on_y = |s: &Session, y: f64| {
        let pieces = sketch_wire_points(s, id, 8);
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        for p in &pieces[0] {
            assert!((p.y - y).abs() < 1e-6 && p.z.abs() < 1e-9 && p.x > -1e-6 && p.x < 20.0 + 1e-6, "{p:?} {y}");
        }
        assert!((length(&pieces[0]) - 20.0).abs() < 1e-6);
    };
    on_y(&s, 5.0);
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "16 mm"}));
    on_y(&s, 8.0);
    run(&mut s, "parameters.rename", json!({"name": "L", "new_name": "width"}));
    on_y(&s, 8.0);
    let st = s.model.state();
    let sk = &st.sketch(id).unwrap().sketch;
    assert!(sk.text_exprs().iter().any(|(_, e)| e.contains("width")), "{:?}", sk.text_exprs());
}

/// Editing a number into an expression that comes to the same distance keeps the expression,
/// and back again drops it: the geometry is the same, the link's distance is not.
#[test]
fn an_edit_to_an_expression_of_the_same_distance_keeps_it() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let id = s.active_sketch.unwrap();
    let call = |d: Value, link: Option<&str>| {
        let mut c = json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": d});
        if let Some(l) = link {
            c["link"] = json!(l);
        }
        c
    };
    let r = run(&mut s, "surface.offset_curve", call(json!(5), None));
    let link = r["link"].as_str().unwrap().to_string();
    let expr = |s: &Session| match the_link(s, &link) {
        solidcraft_sketch::LinkSource::FaceOffset { distance_expr, .. } => distance_expr,
        other => panic!("{other:?}"),
    };
    run(&mut s, "surface.offset_curve", call(json!("L/2"), Some(&link)));
    assert!(expr(&s).is_some_and(|e| e.contains('L')), "{:?}", expr(&s));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "16 mm"}));
    let pieces = sketch_wire_points(&s, id, 8);
    assert!(pieces.len() == 1 && pieces[0].iter().all(|p| (p.y - 8.0).abs() < 1e-6), "{pieces:?}");
    run(&mut s, "sketch.edit", json!({"sketch": "C"}));
    run(&mut s, "surface.offset_curve", call(json!(8), Some(&link)));
    assert_eq!(expr(&s), None);
}

/// An expression with no parameter is the number it comes to (as a text's height): nothing to
/// follow, nothing kept. One that comes to 0 or less, or names no parameter of the design, is
/// refused and adds nothing.
#[test]
fn offset_curve_distance_expressions_refused_and_plain() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    let line = plate_with_a_mark(&mut s);
    let call = |d: Value| json!({"face": [30, 15, 0], "from": {"sketch": "Mark", "curve": line}, "distance": d});
    let r = run(&mut s, "surface.offset_curve", call(json!("3 + 2")));
    match the_link(&s, r["link"].as_str().unwrap()) {
        solidcraft_sketch::LinkSource::FaceOffset { distance, distance_expr, .. } => assert!(distance == 5.0 && distance_expr.is_none()),
        other => panic!("{other:?}"),
    }
    for (d, why) in [(json!("L - 20 mm"), "more than 0"), (json!("Q / 2"), "Q"), (json!(" "), "distance")] {
        let e = s.execute("surface.offset_curve", &call(d.clone())).unwrap_err().to_string();
        assert!(e.contains(why), "{d}: {e}");
    }
    let st = s.model.state();
    assert_eq!(st.sketch(s.active_sketch.unwrap()).unwrap().sketch.links.len(), 1);
}

/// A half cylinder R10 (the arc (10, 0) → (−10, 0) through (0, 10), 30 up z), offset 10 from its
/// ruling edge at (10, 0). Along the face the geodesic is the circle at the ruling's height: 10
/// along it the angle is 10 / 10 = 1 rad, (10 cos 1, 10 sin 1) = (5.403, 8.415), whose chord from
/// the ruling is 2R sin(d / 2R) = 20 sin 0.5 = 9.589. In a straight line the point is 10 from the
/// ruling: the chord 2R sin(φ / 2) = 10 gives φ = 2 asin(1/2) = 60°, (5, 8.660). Each is the
/// ruling there: a line up z, 30 long.
#[test]
fn offset_curve_straight_on_a_cylinder_is_the_chord() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [-10, 0], "through": [0, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 30, "body_name": "Half"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let call = |measure: &str| json!({"face": [0, 10, 15], "body": "Half", "from": {"edge": [10, 0, 15]}, "distance": 10, "measure": measure, "tolerance": 1e-5});
    let at = |s: &Session, r: &Value, want: [f64; 2]| {
        let pieces = wire_points(s, r, 8);
        assert_eq!(pieces.len(), 1, "{r}");
        for p in &pieces[0] {
            assert!((p.x - want[0]).abs() < 1e-4 && (p.y - want[1]).abs() < 1e-4, "{p:?} {want:?}");
        }
        assert!((length(&pieces[0]) - 30.0).abs() < 1e-4);
    };
    let r = run(&mut s, "surface.offset_curve", call("surface"));
    at(&s, &r, [10.0 * 1f64.det_cos(), 10.0 * 1f64.det_sin()]);
    let p = wire_points(&s, &r, 1)[0][0];
    assert!((p.dist(Vec3::new(10.0, 0.0, p.z)) - 20.0 * 0.5f64.det_sin()).abs() < 1e-4, "{p:?}");
    let r = run(&mut s, "surface.offset_curve", call("straight"));
    at(&s, &r, [5.0, 75f64.sqrt()]);
    let p = wire_points(&s, &r, 1)[0][0];
    assert!((p.dist(Vec3::new(10.0, 0.0, p.z)) - 10.0).abs() < 1e-5, "{p:?}");
    match the_link(&s, r["link"].as_str().unwrap()) {
        solidcraft_sketch::LinkSource::FaceOffset { measure, .. } => assert_eq!(measure, solidcraft_sketch::FaceOffsetMeasure::Straight),
        other => panic!("{other:?}"),
    }
}

/// On a plane the straight line between two points of it is the path along it: the issue's sheet
/// offset 5 in a straight line from its edge y = 0 is the line y = 5, as along the face. Editing
/// that curve with no `measure` (as the dialog does) keeps it straight: distance 6 gives y = 6.
#[test]
fn offset_curve_straight_on_a_plane_is_the_surface_offset() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": 5, "measure": "straight"}),
    );
    for p in &wire_points(&s, &r, 8)[0] {
        assert!((p.y - 5.0).abs() < 1e-6 && p.z.abs() < 1e-9, "{p:?}");
    }
    let link = r["link"].as_str().unwrap().to_string();
    let r =
        run(&mut s, "surface.offset_curve", json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": 6, "link": link}));
    for p in &wire_points(&s, &r, 8)[0] {
        assert!((p.y - 6.0).abs() < 1e-6, "{p:?}");
    }
    match the_link(&s, &link) {
        solidcraft_sketch::LinkSource::FaceOffset { measure, .. } => assert_eq!(measure, solidcraft_sketch::FaceOffsetMeasure::Straight),
        other => panic!("{other:?}"),
    }
    let e = s
        .execute(
            "surface.offset_curve",
            &json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": 6, "measure": "chord"}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("measure"), "{e}");
}

/// Past what the face reaches. On a three-quarter cylinder R10 (the arc (10, 0) → (0, −10)
/// through (−10, 0)) the chord from the ruling at (10, 0) grows to 2R = 20 at the far side
/// (180°) and then shrinks: no point of the face is 25 from the ruling in a straight line, and
/// the offset is refused as such. On the half cylinder the geodesic reaches the face's far edge
/// (chord 20) before the chord reaches 25: the offset runs off the face everywhere.
#[test]
fn offset_curve_straight_past_the_faces_reach_is_refused() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [0, -10], "through": [-10, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 30, "body_name": "Most"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Half"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [40, 0], "end": [20, 0], "through": [30, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Half", "curves": ["a1"], "distance": 30, "body_name": "Half"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let e = s
        .execute(
            "surface.offset_curve",
            &json!({"face": [-10, 0, 15], "body": "Most", "from": {"edge": [10, 0, 15]}, "distance": 25, "measure": "straight"}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("turns back"), "{e}");
    let e = s
        .execute(
            "surface.offset_curve",
            &json!({"face": [30, 10, 15], "body": "Half", "from": {"edge": [40, 0, 15]}, "distance": 25, "measure": "straight"}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("runs off the face everywhere"), "{e}");
    // 15 reaches: the chord 15 at φ = 2 asin(15 / 20) on the three-quarter cylinder
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [-10, 0, 15], "body": "Most", "from": {"edge": [10, 0, 15]}, "distance": 15, "measure": "straight", "tolerance": 1e-5}),
    );
    let phi = 2.0 * 0.75f64.det_asin();
    for p in &wire_points(&s, &r, 8)[0] {
        assert!((p.x - 10.0 * phi.det_cos()).abs() < 1e-4 && (p.y - 10.0 * phi.det_sin()).abs() < 1e-4, "{p:?}");
    }
}

/// Across a smooth edge (#34046's sheet: the plane y = 0 from x = 0 to 20, then the quarter
/// cylinder R10 about (20, 10)), offset from the plane's far edge, the line x = y = 0 up z, by
/// 25 in a straight line. Every point lies on the cylinder where (20 + 10 sin θ)² + (10 − 10 cos θ)²
/// = 25², that is 400 sin θ − 200 cos θ = 25, 16 sin θ − 8 cos θ = 1: θ = atan2(8, 16) +
/// asin(1 / √320) = 0.5196 rad, (24.965, 1.320). Along the face it would be 5 onto the cylinder,
/// θ = 0.5: (24.794, 1.224).
#[test]
fn offset_curve_straight_runs_on_across_a_smooth_edge() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc()]);
    let call =
        |measure: &str| json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [0, 0, 5]}, "distance": 25, "measure": measure, "tolerance": 1e-5});
    let r = run(&mut s, "surface.offset_curve", call("straight"));
    let theta = 8f64.det_atan2(16.0) + (1.0 / 320f64.sqrt()).det_asin();
    let want = [20.0 + 10.0 * theta.det_sin(), 10.0 - 10.0 * theta.det_cos()];
    assert!((want[0] - 24.965).abs() < 1e-3 && (want[1] - 1.320).abs() < 1e-3, "{want:?}");
    for p in wire_points(&s, &r, 8).iter().flatten() {
        assert!((p.x - want[0]).abs() < 1e-4 && (p.y - want[1]).abs() < 1e-4, "{p:?} {want:?}");
        assert!((p.x.det_hypot(p.y) - 25.0).abs() < 1e-5, "{p:?}");
    }
    let r = run(&mut s, "surface.offset_curve", call("surface"));
    for p in wire_points(&s, &r, 8).iter().flatten() {
        assert!((p.x - (20.0 + 10.0 * 0.5f64.det_sin())).abs() < 1e-4 && (p.y - (10.0 - 10.0 * 0.5f64.det_cos())).abs() < 1e-4, "{p:?}");
    }
}

/// Across a smooth edge onto three quarters of a cylinder (the plane y = 0 from x = 0 to 20, then
/// R10 about (20, 10) round to (10, 10)), offset from x = 0 by 35 in a straight line: the chord
/// from (0, 0) to (20 + 10 sin θ, 10 − 10 cos θ) is √(600 + 400 sin θ − 200 cos θ), at most
/// √(600 + 200√5) = 32.4 (tan θ = −2), so the distance is never reached and the offset is refused
/// as turning back, not cut as if it ran off the plane.
#[test]
fn offset_curve_straight_turning_back_across_a_smooth_edge_is_refused() {
    let mut s = crate::session();
    let round = json!({"command": "sketch.arc.center_point", "params": {"center": [20, 10], "start": [20, 0], "end": [10, 10]}});
    tangent_sheet(&mut s, &[round]);
    let call = json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [0, 0, 5]}, "distance": 35, "measure": "straight"});
    let e = s.execute("surface.offset_curve", &call).unwrap_err().to_string();
    assert!(e.contains("turns back"), "{e}");
}

/// A parameter that leaves an offset curve's distance at 0 or less is an error of its sketch, not
/// a crash: `L - 8 mm` with L = 10 mm is 2 (the line y = 2); with L = 5 mm it comes to −3 and the
/// sketch reports it; back at L = 12 mm it builds again, the line y = 4.
#[test]
fn a_parameter_that_leaves_an_offset_curve_no_distance_is_an_error_of_its_sketch() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let id = s.active_sketch.unwrap();
    run(&mut s, "surface.offset_curve", json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": "L - 8 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    let error = |s: &Session| s.model.results.iter().find(|r| r.name == "C").unwrap().error.clone();
    assert_eq!(error(&s), None);
    assert!(sketch_wire_points(&s, id, 4)[0].iter().all(|p| (p.y - 2.0).abs() < 1e-6));
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "5 mm"}));
    assert!(error(&s).is_some_and(|e| e.contains("offset curve distance") && e.contains("more than 0")), "{:?}", error(&s));
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "12 mm"}));
    assert_eq!(error(&s), None);
    assert!(sketch_wire_points(&s, id, 4)[0].iter().all(|p| (p.y - 4.0).abs() < 1e-6));
}

/// Resuming an offset curve whose distance expression no longer gives a distance says so: the
/// link keeps its last distance and the sketch's evaluation fails on it (#34047), and while the
/// sketch is edited the refresh reports it rather than passing it by.
#[test]
fn resuming_an_offset_curve_whose_distance_no_longer_evaluates_warns() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let r = run(&mut s, "surface.offset_curve", json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": "L - 8 mm"}));
    let link = r["link"].as_str().unwrap().to_string();
    run(&mut s, "sketch.freeze_link", json!({"links": [link]}));
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "5 mm"}));
    let r = run(&mut s, "sketch.resume_link", json!({"links": [link]}));
    let warned = r["warnings"]
        .as_array()
        .is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("offset curve distance") && w.contains("more than 0"))));
    assert!(warned, "{r}");
}
