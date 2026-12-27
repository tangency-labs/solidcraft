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

/// The curves drawn in a 3D sketch (#37155), each offset along the plate they lie on: a 3D Line,
/// a 3D Arc to either side, and 3D Splines through fit points. The spline leaves an end straight
/// towards the next fit point, and with three points placed evenly it is level at the middle one,
/// so its offset's points there are known.
#[test]
fn offset_curve_on_a_plate_from_the_curves_of_a_3d_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "sketch.create3d", json!({"name": "Drawn"}));
    let mut draw = |id: &str, p: Value| run(&mut s, id, p)["curves"][0].as_str().unwrap().to_string();
    let line = draw("sketch.line3d", json!({"points": [[20, 4, 0], [20, 26, 0]]}));
    let above = draw("sketch.line3d", json!({"points": [[20, 4, 2], [20, 26, 2]]}));
    let arc = draw("sketch.arc3d", json!({"start": [30, 15, 0], "through": [20, 25, 0], "end": [10, 15, 0]}));
    let even = draw("sketch.spline3d", json!({"points": [[10, 10, 0], [20, 14, 0], [30, 10, 0]]}));
    let uneven = draw("sketch.spline3d", json!({"points": [[4, 10, 0], [13, 12, 0], [29, 9, 0], [36, 20, 0]]}));
    let point = run(&mut s, "sketch.point3d", json!({"point": [5, 25, 0]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let drawn = s.doc.features.iter().find(|f| f.name == "Drawn").unwrap().id;
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Offsets"}));
    let call = |curve: &str, face: [f64; 3], d: f64, tol: f64| json!({"face": face, "body": "Plate", "from": {"sketch": "Drawn", "curve": curve}, "distance": d, "tolerance": tol});

    // The line x = 20, 5 towards x = 30: x = 25, as long as the line (22).
    let r = run(&mut s, "surface.offset_curve", call(&line, [30.0, 15.0, 0.0], 5.0, 0.01));
    assert_eq!(r["clipped"], false, "{r}");
    let p = wire_points(&s, &r, 4).concat();
    assert!(p.iter().all(|q| (q.x - 25.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(&p) - 22.0).abs() < 1e-9);

    // The half circle of radius 10 about (20, 15), 4 outwards and 4 inwards: radius 14 and 6.
    let centre = Vec3::new(20.0, 15.0, 0.0);
    for (face, radius) in [([20.0, 29.0, 0.0], 14.0), ([20.0, 18.0, 0.0], 6.0)] {
        let r = run(&mut s, "surface.offset_curve", call(&arc, face, 4.0, 1e-4));
        let p = wire_points(&s, &r, 400).concat();
        assert!(p.iter().all(|q| (q.dist(centre) - radius).abs() < 5e-4 && q.y > 15.0 - 5e-4 && q.z.abs() < 1e-9), "{p:?}");
        assert!((length(&p) - std::f64::consts::PI * radius).abs() < 1e-3, "{}", length(&p));
    }

    // Left of the direction (a, b) lies (-b, a) / |(a, b)|. The even spline leaves (10, 10) along
    // (10, 4), is level at (20, 14) and arrives at (30, 10) along (10, -4); the uneven one leaves
    // (4, 10) along (9, 2) and arrives at (36, 20) along (7, 11).
    let left = |[x, y]: [f64; 2], [a, b]: [f64; 2], d: f64| {
        let l = (a * a + b * b).sqrt();
        Vec3::new(x - d * b / l, y + d * a / l, 0.0)
    };
    let cases = [
        (&even, 5.0, vec![left([10.0, 10.0], [10.0, 4.0], 5.0), Vec3::new(20.0, 19.0, 0.0), left([30.0, 10.0], [10.0, -4.0], 5.0)]),
        (&uneven, 3.0, vec![left([4.0, 10.0], [9.0, 2.0], 3.0), left([36.0, 20.0], [7.0, 11.0], 3.0)]),
    ];
    for (curve, d, through) in cases {
        let r = run(&mut s, "surface.offset_curve", call(curve, [20.0, 28.0, 0.0], d, 0.01));
        assert!(r["deviation"].as_f64().unwrap() <= 0.01, "{r}");
        let p = wire_points(&s, &r, 400).concat();
        let st = s.model.state();
        let sk = &st.sketch(drawn).unwrap().sketch;
        let source = &sk.wires[sk.wire_index(curve).unwrap()].pts;
        let nearest = |q: Vec3, of: &[Vec3]| of.iter().map(|o| o.dist(q)).fold(f64::INFINITY, f64::min);
        // At the distance from the source all along: 0.01 from the fit, and up to 0.03 from
        // measuring to the source's samples (at most 0.8 apart), not to the curve between them.
        assert!(p.iter().all(|q| (nearest(*q, source) - d).abs() < 0.05 && q.z.abs() < 1e-9), "{p:?}");
        // The ends are the offset's own; the middle is within the fit and half a step (0.07).
        for (k, q) in through.iter().enumerate() {
            let within = if k == 0 || k + 1 == through.len() { 1e-6 } else { 0.07 };
            assert!(nearest(*q, &p) < within, "{q:?} is not on the offset");
        }
    }

    // A 3D point has no curve to offset, and a 3D Line 2 above the plate is not on it.
    let e = s.execute("surface.offset_curve", &call(&point, [30.0, 15.0, 0.0], 5.0, 0.01)).unwrap_err().to_string();
    assert!(e.contains("no exact form"), "{e}");
    let e = s.execute("surface.offset_curve", &call(&above, [30.0, 15.0, 0.0], 5.0, 0.01)).unwrap_err().to_string();
    assert!(e.contains("not on the face"), "{e}");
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

/// The offset stays on the side picked when a parameter moves the source curve past the face
/// point (#37146). The line x = `xc` = 20 is offset 10 with face points at x = 22 and x = 18:
/// x = 30 and x = 10. At `xc` = 25 both points are left of the line, and at `xc` = 22 one is on
/// it: the offsets are still `xc` + 10 and `xc` - 10.
#[test]
fn offset_curve_stays_on_its_side_when_the_curve_moves_past_the_face_point() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "xc", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let line =
        run(&mut s, "sketch.spline.fit_point", json!({"points": [["xc", 0], ["xc", 15], ["xc", 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Offsets"}));
    let call = |x: f64, d: f64| json!({"face": [x, 15, 0], "body": "Plate", "from": {"sketch": "Mark", "curve": line}, "distance": d});
    let right = run(&mut s, "surface.offset_curve", call(22.0, 10.0));
    let left = run(&mut s, "surface.offset_curve", call(18.0, 10.0));
    let is_at = |s: &Session, reply: &Value, x: f64| {
        let p = wire_points(s, reply, 4).concat();
        assert!(p.iter().all(|q| (q.x - x).abs() < 1e-6 && q.z.abs() < 1e-9), "not at x = {x}: {p:?}");
    };
    is_at(&s, &right, 30.0);
    is_at(&s, &left, 10.0);
    for xc in [22.0, 25.0] {
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "parameters.change", json!({"name": "xc", "expression": format!("{xc} mm")}));
        run(&mut s, "sketch.edit", json!({"sketch": "Offsets"}));
        is_at(&s, &right, xc + 10.0);
        is_at(&s, &left, xc - 10.0);
    }
    let link = right["link"].as_str().unwrap().to_string();
    // A link saved before the side was: the face point decides, as it did (x = 25 - 10).
    let mut saved = serde_json::to_value(the_link(&s, &link)).unwrap();
    assert!(saved.as_object_mut().unwrap().remove("side").is_some(), "{saved}");
    let older: solidcraft_sketch::LinkSource = serde_json::from_value(saved).unwrap();
    let (_, _, offset) = solidcraft_doc::project::face_offset(&s.model.state(), &older).unwrap();
    let (curve, [t, _]) = &offset.curves[0];
    use solidcraft_kernel::api::eval::CurveEval as _;
    assert!((solidcraft_kernel::record_curve(curve).unwrap().point(*t).unwrap().x - 15.0).abs() < 1e-6);
    // Only the distance changed, with the same face point: the side stays, and Flip is the other.
    let mut edit = call(22.0, 5.0);
    edit["link"] = json!(link);
    let r = run(&mut s, "surface.offset_curve", edit.clone());
    is_at(&s, &r, 30.0);
    edit["flip"] = json!(true);
    let r = run(&mut s, "surface.offset_curve", edit.clone());
    is_at(&s, &r, 20.0);
    edit["flip"] = json!(false);
    // A distance that does not fit on the kept side is refused, not put on the other side (x = 29),
    // and one that fits stays: the line at 35, the face point still at 22, the plate's edge at 40.
    edit["distance"] = json!(2);
    run(&mut s, "surface.offset_curve", edit.clone());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "xc", "expression": "35 mm"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Offsets"}));
    is_at(&s, &right, 37.0);
    edit["distance"] = json!(6);
    let before = the_link(&s, &link);
    s.execute("surface.offset_curve", &edit).unwrap_err();
    assert_eq!(the_link(&s, &link), before);
    edit["distance"] = json!(3);
    let r = run(&mut s, "surface.offset_curve", edit);
    is_at(&s, &r, 38.0);
    // An older version picks another face point and leaves the side it does not know: the new
    // point decides (x = 35 - 3), not the side of the old one.
    let mut picked = serde_json::to_value(the_link(&s, &link)).unwrap();
    picked["at"] = serde_json::to_value(Vec3::new(10.0, 15.0, 0.0)).unwrap();
    let picked: solidcraft_sketch::LinkSource = serde_json::from_value(picked).unwrap();
    let (_, _, offset) = solidcraft_doc::project::face_offset(&s.model.state(), &picked).unwrap();
    let (curve, [t, _]) = &offset.curves[0];
    assert!((solidcraft_kernel::record_curve(curve).unwrap().point(*t).unwrap().x - 32.0).abs() < 1e-6);
    // A face point picked elsewhere picks its own side.
    let mut moved = call(10.0, 5.0);
    moved["link"] = json!(link);
    let r = run(&mut s, "surface.offset_curve", moved);
    is_at(&s, &r, 30.0);
}

/// Reverse Spline Direction moves nothing: offsets on both sides of the spline stay, and so do an
/// offset from a projected copy of it and an offset from an offset; so does Undo.
#[test]
fn offset_curves_stay_when_their_source_spline_is_reversed() {
    for control in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
        let top = json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Mark"});
        run(&mut s, "sketch.create", top.clone());
        let kind = if control { "sketch.spline.control_point" } else { "sketch.spline.fit_point" };
        let spline = run(&mut s, kind, json!({"points": [[20, 5], [20, 12], [20, 18], [20, 25]]}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        let mut copy = top;
        copy["name"] = json!("Copy");
        run(&mut s, "sketch.create", copy);
        let copied = run(&mut s, "sketch.project", json!({"refs": [{"sketch": "Mark", "curve": spline}]}))["links"][0]["curves"][0]
            .as_str()
            .unwrap()
            .to_string();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Off"}));
        let from = |sketch: &str, curve: &str, x: f64, d: f64| json!({"face": [x, 15, 10], "body": "P", "from": {"sketch": sketch, "curve": curve}, "distance": d});
        let right = run(&mut s, "surface.offset_curve", from("Mark", &spline, 23.0, 5.0));
        let left = run(&mut s, "surface.offset_curve", from("Mark", &spline, 17.0, 5.0));
        let of_copy = run(&mut s, "surface.offset_curve", from("Copy", &copied, 23.0, 7.0));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Again"}));
        let again = run(&mut s, "surface.offset_curve", from("Off", right["wires"][0].as_str().unwrap(), 27.0, 4.0));
        run(&mut s, "sketch.finish", json!({}));
        let expect = |s: &mut Session, when: &str| {
            for (sketch, made) in [("Off", vec![(&right, 25.0), (&left, 15.0), (&of_copy, 27.0)]), ("Again", vec![(&again, 29.0)])] {
                run(s, "sketch.edit", json!({"sketch": sketch}));
                for (reply, x) in made {
                    let p = wire_points(s, reply, 4).concat();
                    assert!(p.iter().all(|q| (q.x - x).abs() < 1e-6), "{sketch}, control {control}, {when}: not at x = {x}: {p:?}");
                }
                run(s, "sketch.finish", json!({}));
            }
        };
        expect(&mut s, "as made");
        let before = s.doc.to_json();
        run(&mut s, "sketch.spline.reverse", json!({"sketch": "Mark", "curve": spline}));
        let reversed = s.doc.to_json();
        assert_ne!(reversed, before);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "one undo step takes the spline and the sides back");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), reversed);
        expect(&mut s, "reversed");
    }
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
    // A tolerance past what a design file holds was saved in the link, and the design then did not
    // open again: "damaged design: the number 10000000000 is out of range".
    for tolerance in [json!(1e10), json!(1e300)] {
        let e = err(&mut s, json!({"face": [20, 8, 15], "from": {"edge": [0, 0, 15]}, "distance": 5, "tolerance": tolerance}));
        assert!(e.contains("`tolerance`") && e.contains("below 1e9"), "{tolerance}: {e}");
    }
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

/// A design saved while an offset curve came in pieces (#42015), with a second offset curve taken
/// from a piece that is gone: the second one is taken from the whole curve and follows it. Here the
/// first goes from y = 10 to y = 12 on the plate, so the second, 5 further, goes to y = 17.
#[test]
fn a_saved_offset_of_a_piece_of_an_offset_curve_follows_the_whole_curve() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut s, "sketch.create3d", json!({"name": "First"}));
    run(&mut s, "surface.offset_curve", json!({"face": [20, 5, 0], "body": "Plate", "from": {"edge": [20, 0, 0]}, "distance": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "Second"}));
    let second = json!({"face": [20, 25, 0], "body": "Plate", "from": {"sketch": "First", "curve": "w1"}, "distance": 5});
    let made = run(&mut s, "surface.offset_curve", second);
    assert!(wire_points(&s, &made, 4)[0].iter().all(|q| (q.y - 15.0).abs() < 1e-9), "{made}");
    run(&mut s, "sketch.finish", json!({}));
    let file = std::env::temp_dir().join(format!("solidcraft-offset-of-a-piece-{}.json", std::process::id()));
    run(&mut s, "file.save", json!({"path": file, "overwrite": true}));
    let mut design: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for feature in design["features"].as_array_mut().unwrap() {
        if feature["name"] == "First" {
            feature["sketch"]["links"][0]["source"]["distance"] = json!(12.0);
            let wires = feature["sketch"]["wires"].as_array_mut().unwrap();
            for id in ["w2", "w3"] {
                let mut piece = wires[0].clone();
                piece["id"] = json!(id);
                wires.push(piece);
            }
            feature["sketch"]["counters"]["w"] = json!(3);
        }
        if feature["name"] == "Second" {
            assert_eq!(feature["sketch"]["links"][0]["source"]["from"]["curve"], "w1");
            feature["sketch"]["links"][0]["source"]["from"]["curve"] = json!("w3");
        }
    }
    std::fs::write(&file, design.to_string()).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": file}));
    let _ = std::fs::remove_file(&file);
    run(&mut s, "sketch.edit", json!({"sketch": "Second"}));
    let p = &wire_points(&s, &made, 4)[0];
    assert!(p.iter().all(|q| (q.y - 17.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{p:?}");
    assert!((length(p) - 40.0).abs() < 1e-9);
}
