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

/// The link of [`offset_curve_link_edit_drops_the_constraints_of_a_piece_it_no_longer_makes`] repaired
/// onto the plate's bottom edge itself, which lies in the sketch's plane and is one sketch line, no 3D
/// curve. Both pieces are gone, and with them the constraints that held a 3D point to the start of each
/// and the one that holds a 3D blend to the second's end, which the reply names; the blend stays and
/// follows no more.
#[test]
fn a_repaired_link_drops_what_named_a_piece_it_no_longer_makes() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Notched"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [25, 30], [25, 15], [15, 15], [15, 30], [0, 30]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Notched", "body_name": "Plate"}));
    run(&mut s, "sketch.create3d", json!({"name": "Offsets"}));
    let made = run(&mut s, "surface.offset_curve", json!({"face": [5, 5, 0], "body": "Plate", "from": {"edge": [5, 0, 0]}, "distance": 20}));
    let pieces: Vec<String> = made["wires"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
    assert_eq!(pieces.len(), 2, "{made}");
    for (k, piece) in pieces.iter().enumerate() {
        let q = run(&mut s, "sketch.point3d", json!({"point": [5 + 30 * k, 25, 3]}))["point"].as_str().unwrap().to_string();
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{piece}.start"), "b": q}));
    }
    let line = run(&mut s, "sketch.line3d", json!({"points": [[60, 20, 40], [55, 20, 30]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.blend_curve3d", json!({"a": format!("{line}.end"), "b": format!("{}.end", pieces[1]), "continuity": "g1"}));
    let blend = r["curves"][0].as_str().unwrap().to_string();
    let on = |s: &Session, w: &str| -> Vec<String> {
        let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        sk.wire_constraints.iter().filter(|c| c.kind.wires().contains(&w)).map(|c| c.id.clone()).collect()
    };
    let held = [on(&s, &pieces[0]), on(&s, &pieces[1])];
    assert_eq!(held.each_ref().map(Vec::len), [1, 2]);
    let r = run(&mut s, "sketch.repair_link", json!({"link": made["link"], "ref": {"edge": [5, 0, 0], "body": "Plate"}}));
    assert_eq!(r["dropped_constraints"], json!(held.concat()), "{r}");
    assert_eq!([on(&s, &pieces[0]), on(&s, &pieces[1])], [Vec::<String>::new(), Vec::new()]);
    let mut sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap().clone();
    assert!(sk.link_wires(made["link"].as_str().unwrap()).is_empty());
    assert_eq!(sk.wires[sk.wire_index(&blend).unwrap()].blend, None);
    assert_eq!(sk.prune_wire_constraints(), 0, "every 3D constraint left names a curve the sketch has");
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.model.result(s.doc.find_feature("Offsets").unwrap().id).unwrap().error.is_none());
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

/// The side picked is kept over all the faces a curve runs over (#37146, #34046). On the sheet of
/// `offset_curve_runs_on_across_a_smooth_edge` the bottom edge offset 3 is one curve at z = 3 over both
/// faces, 20 + 5 π long. That curve offset 2 toward the face point at z = 6 is at z = 5. The first moved
/// up to z = 7, past the point, the second is at 9, over both faces still, where the point itself
/// would put it at 5; flipped it is at 5, and picked anew at z = 1 on the lower side, at 5 too.
#[test]
fn offset_curve_stays_on_its_side_over_every_face_its_source_runs_over() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc()]);
    let mut first = json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [10, 0, 0]}, "distance": 3, "tolerance": 1e-4});
    let r = run(&mut s, "surface.offset_curve", first.clone());
    first["link"] = r["link"].clone();
    let wire = r["wires"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "D"}));
    let mut second = json!({"face": [10, 0, 6], "body": "W", "from": {"sketch": "C", "curve": wire}, "distance": 2, "tolerance": 1e-4});
    let r = run(&mut s, "surface.offset_curve", second.clone());
    second["link"] = r["link"].clone();
    run(&mut s, "sketch.finish", json!({}));
    let is_at = |s: &Session, z: f64| {
        let wires = sketch_wires(s, "D");
        assert_eq!(wires.len(), 1, "{wires:?}");
        assert!(wires[0].pts.iter().all(|p| (p.z - z).abs() < 1e-3), "not at z = {z}: {:?}", wires[0].pts);
        let total = link_length(&wires, second["link"].as_str().unwrap());
        assert!((total - (20.0 + 5.0 * std::f64::consts::PI)).abs() < 4e-3, "{total}");
    };
    is_at(&s, 5.0);
    first["distance"] = json!(7);
    run(&mut s, "sketch.edit", json!({"sketch": "C"}));
    run(&mut s, "surface.offset_curve", first);
    run(&mut s, "sketch.finish", json!({}));
    is_at(&s, 9.0);
    for (face, flip, z) in [(6, false, 9.0), (6, true, 5.0), (1, false, 5.0)] {
        let mut edit = second.clone();
        (edit["face"], edit["flip"]) = (json!([10, 0, face]), json!(flip));
        run(&mut s, "sketch.edit", json!({"sketch": "D"}));
        run(&mut s, "surface.offset_curve", edit);
        run(&mut s, "sketch.finish", json!({}));
        is_at(&s, z);
    }
}

/// Reverse Spline Direction leaves the ids of an offset in several curves where they are too. The
/// spline x = 20 from y = 5 to 25 on a block's top offset 5 is x = 25, cut by a pocket from y = 10 to 14 in
/// two curves, 5 and 11 long: told from the spline's other end each is still the same one.
#[test]
fn offset_curves_keep_their_ids_when_their_source_spline_is_reversed() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [23, 10, 5], "length": 4, "width": 4, "height": 10, "operation": "cut", "body": "P"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Mark"}));
    let spline =
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[20, 5], [20, 12], [20, 18], [20, 25]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    run(&mut s, "surface.offset_curve", json!({"face": [30, 5, 10], "body": "P", "from": {"sketch": "Mark", "curve": spline}, "distance": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let made = by_length(&sketch_wires(&s, "C"));
    assert!(matches!(&made[..], [(500, _), (1100, _)]), "{made:?}");
    for _ in 0..2 {
        run(&mut s, "sketch.spline.reverse", json!({"sketch": "Mark", "curve": spline}));
        let wires = sketch_wires(&s, "C");
        assert_eq!(by_length(&wires), made);
        assert!(wires.iter().flat_map(|w| &w.pts).all(|p| (p.x - 25.0).abs() < 1e-3), "{wires:?}");
        assert_eq!(sketch_warning(&s, "C"), "");
    }
}

/// A large tolerance is not a reason to take a curve off the face as on it: the line (2, 1, 5)-
/// (18, 1, 5) of a 3D sketch (a control point spline through (10, 1, 5)) misses the plane y = 0
/// by 1 mm, and offset 3 at the tolerance 1 it is refused as not on the face, both where the
/// plane runs on across the smooth edge onto the quarter cylinder (the reading is capped at a
/// thousandth of the sheet's size, its box's diagonal √(30² + 10² + 10²) = 33.2, so 0.033) and
/// on the plane alone (main's reading, a millionth of the size). The same line on the plane,
/// y = 0, is offset at that tolerance: the line z = 2 (16 long) toward the face point at z = 2.
#[test]
fn offset_curve_at_a_large_tolerance_refuses_a_curve_1_mm_off_the_face() {
    for more in [vec![arc()], vec![]] {
        let mut s = crate::session();
        tangent_sheet(&mut s, &more);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create3d", json!({"name": "L"}));
        let id = |r: Value| r["curves"][0].as_str().unwrap().to_string();
        // control point splines through three points on a line: the line itself, with an exact
        // form to offset (a 3D sketch line has none)
        let line = |y: i32| json!({"points": [[2, y, 5], [10, y, 5], [18, y, 5]]});
        let off = id(run(&mut s, "sketch.spline3d.control_point", line(1)));
        let on = id(run(&mut s, "sketch.spline3d.control_point", line(0)));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create3d", json!({"name": "O"}));
        let call = |curve: &str| json!({"face": [10, 0, 2], "body": "W", "from": {"sketch": "L", "curve": curve}, "distance": 3, "tolerance": 1});
        let e = s.execute("surface.offset_curve", &call(&off)).unwrap_err().to_string();
        assert!(e.contains("not on the face"), "{} faces: {e}", more.len() + 1);
        let r = run(&mut s, "surface.offset_curve", call(&on));
        let p = wire_points(&s, &r, 8);
        assert_eq!(p.len(), 1, "{r}");
        assert!(p[0].iter().all(|q| (q.z - 2.0).abs() < 1e-6 && q.y.abs() < 1e-6), "{:?}", p[0]);
        assert!((length(&p[0]) - 16.0).abs() < 1e-6, "{}", length(&p[0]));
    }
}

/// Where carrying on fails, the reply says why. On the issue's sheet the straight 3D sketch curve
/// (14, 0, 5)-(17, 0, 9), 5 long, offset 5 toward +x along (4, -3) / 5 runs (18, 0, 2)-(21, 0, 6)
/// unrolled, across the smooth edge x = 20 at 2/3 of it: it is carried on and nothing is said. On a
/// plane 200 long into a quarter cylinder R0.25 and a plane up from it, 200 tall, the line
/// (100, 0, 50)-(160, 0, 130), offset 80 along (4, -3) / 5, is (164, 0, 2)-(224, 0, 82) unrolled:
/// over so small a cylinder no fit follows it within 1e-4 (the curvature jumps by 1.44 at the
/// edge), so it stays on the plane, straight to (200, 0, 50) and 60 long, with the reason.
#[test]
fn offset_curve_says_why_it_was_not_carried_on() {
    // the straight 3D sketch curve through three points, then the sketch the offset goes in
    let source = |s: &mut Session, points: Value| -> String {
        run(s, "sketch.create3d", json!({"name": "L"}));
        let r = run(s, "sketch.spline3d.control_point", json!({ "points": points }));
        run(s, "sketch.finish", json!({}));
        run(s, "sketch.create3d", json!({"name": "O"}));
        r["curves"][0].as_str().unwrap().to_string()
    };
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc()]);
    run(&mut s, "sketch.finish", json!({}));
    let curve = source(&mut s, json!([[14, 0, 5], [15.5, 0, 7], [17, 0, 9]]));
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [18, 0, 4], "body": "W", "from": {"sketch": "L", "curve": curve}, "distance": 5, "tolerance": 1e-4}),
    );
    let total: f64 = wire_points(&s, &r, 400).iter().map(|p| length(p)).sum();
    assert!((total - 5.0).abs() < 1e-3, "{total} {r}");
    assert!(r.get("warnings").is_none(), "{r}");

    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [200, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [200, 0.25], "start": [200, 0], "end": [200.25, 0.25]}));
    run(&mut s, "sketch.line", json!({"points": [[200.25, 0.25], [200.25, 100]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1", "a1", "l2"], "distance": 200, "body_name": "W"}));
    let curve = source(&mut s, json!([[100, 0, 50], [130, 0, 90], [160, 0, 130]]));
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [180, 0, 50], "body": "W", "from": {"sketch": "L", "curve": curve}, "distance": 80, "tolerance": 1e-4}),
    );
    let total: f64 = wire_points(&s, &r, 400).iter().map(|p| length(p)).sum();
    assert!((total - 60.0).abs() < 1e-3, "{total} {r}");
    let said = r["warnings"].as_array().unwrap();
    assert_eq!(said.len(), 1, "{r}");
    assert!(said[0].as_str().unwrap().contains("not carried on across a smooth edge"), "{r}");
}

/// An offset that is no longer carried on after a change of the model says so on its sketch, as the
/// command says it of one just made. The sheet is extruded 200 up from the lines (0, 0)-(200, 0) and
/// (200, 0)-(200, 100) with their corner rounded R`r`, so each face's surface ends at the smooth edge
/// (a fillet of a solid leaves the faces beside it their whole surfaces, and an offset does not cross
/// onto it yet, #35318). The line (100, 0, 50)-(160, 0, 130) on the front, offset 80 along
/// (4, -3) / 5, is (164, 0, 2)-(224, 0, 82) unrolled, √(60² + 80²) = 100 long.
/// - With r = 10 the front ends at x = 190 and the corner is 5 π = 15.708 round, so the offset runs
///   over both and 224 - 190 - 15.708 = 18.292 along the side: all 100 of it, and nothing is said.
/// - With r = 0.25 no fit follows it round the corner within 1e-4 (as in
///   [`offset_curve_says_why_it_was_not_carried_on`]): it stops where the front does, at x = 199.75,
///   (199.75 - 164) / 0.6 = 59.583 long, the same curve under the same id.
/// - Back at 10 it is as it was.
#[test]
fn an_offset_curve_a_change_cuts_short_says_so_on_its_sketch() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [200, 0], [200, 100]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start", "l2.end"]}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.vertical", json!({"line": "l2"}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.end"], "radius": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["l1", "a1", "l2"], "distance": 200, "body_name": "W"}));
    run(&mut s, "sketch.create3d", json!({"name": "L"}));
    let curve = run(&mut s, "sketch.spline3d.control_point", json!({"points": [[100, 0, 50], [130, 0, 90], [160, 0, 130]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "O"}));
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [180, 0, 50], "from": {"sketch": "L", "curve": curve}, "distance": 80, "tolerance": 1e-4}),
    );
    assert!(r.get("warnings").is_none(), "{r}");
    run(&mut s, "sketch.finish", json!({}));
    let link = r["link"].as_str().unwrap();
    let wires = |s: &Session| {
        let wires = sketch_wires(s, "O");
        (json!(wires.iter().map(|w| w.id.clone()).collect::<Vec<_>>()), link_length(&wires, link))
    };
    let whole = |s: &Session| {
        let (ids, long) = wires(s);
        assert_eq!(ids, r["wires"]);
        assert!((long - 100.0).abs() < 1e-2, "{long}");
        assert_eq!(sketch_warning(s, "O"), "");
    };
    whole(&s);

    run(&mut s, "parameters.change", json!({"name": "r", "expression": "0.25"}));
    let (ids, long) = wires(&s);
    assert_eq!(ids, r["wires"]);
    assert!((long - 35.75 / 0.6).abs() < 1e-2, "{long}");
    let said = sketch_warning(&s, "O");
    assert!(said.contains("offset curve 80 mm") && said.contains("not carried on across a smooth edge"), "{said}");

    change(&mut s, "r", 10);
    whole(&s);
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

/// A distance expression that changes its sign does not change the side: the side is the one picked
/// and kept (#37146), and a distance of 0 or less is refused (#34047). The line x = `xc` = 20 on the
/// plate, offset `D` - 2 with `D` = 6 toward the face point at x = 22, is x = 24. With `xc` = 25, past
/// that point, `D` = -2 and `D` = 2 come to -4 and 0: the sketch says so, and there is no curve at 21 or
/// 25. `D` = 5 is 3 again, on the side picked: x = 28, where the face point alone would give 22. An
/// edit of the distance to `D` - 9 = -4 is refused and leaves the link as it was. On a plane it is the
/// same in a straight line.
#[test]
fn a_distance_expression_that_changes_sign_leaves_the_offset_curve_on_its_side() {
    for measure in ["surface", "straight"] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "xc", "expression": "20 mm"}));
        run(&mut s, "parameters.add", json!({"name": "D", "expression": "6 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
        let line =
            run(&mut s, "sketch.spline.fit_point", json!({"points": [["xc", 0], ["xc", 15], ["xc", 30]]}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create3d", json!({"name": "C"}));
        let id = s.active_sketch.unwrap();
        let mut call = json!({
            "face": [22, 15, 0], "body": "Plate", "from": {"sketch": "Mark", "curve": line}, "distance": "D - 2 mm", "measure": measure
        });
        let link = run(&mut s, "surface.offset_curve", call.clone())["link"].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        let error = |s: &Session| s.model.results.iter().find(|r| r.name == "C").unwrap().error.clone();
        let is_at = |s: &Session, x: f64| {
            assert_eq!(error(s), None);
            let p = sketch_wire_points(s, id, 4).concat();
            assert!(!p.is_empty() && p.iter().all(|q| (q.x - x).abs() < 1e-6), "{measure}: not at x = {x}: {p:?}");
        };
        let set = |s: &mut Session, name: &str, mm: i32| run(s, "parameters.change", json!({"name": name, "expression": format!("{mm} mm")}));
        is_at(&s, 24.0);
        set(&mut s, "xc", 25);
        is_at(&s, 29.0);
        for d in [-2, 2] {
            set(&mut s, "D", d);
            assert!(error(&s).is_some_and(|e| e.contains("more than 0")), "{measure}, D = {d}: {:?}", error(&s));
        }
        set(&mut s, "D", 5);
        is_at(&s, 28.0);
        run(&mut s, "sketch.edit", json!({"sketch": "C"}));
        let before = the_link(&s, &link);
        call["link"] = json!(link);
        call["distance"] = json!("D - 9 mm");
        s.execute("surface.offset_curve", &call).unwrap_err();
        assert_eq!(the_link(&s, &link), before);
        run(&mut s, "sketch.finish", json!({}));
        is_at(&s, 28.0);
    }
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

/// A frozen offset curve takes no distance from its expression, so one that no longer gives any is
/// no error of the sketch: `L - 8 mm` frozen at L = 10 mm is the line y = 2, and stays it, with the
/// distance 2, at L = 5 mm (-3) and at L = 12 mm (4). Resumed there it is the line y = 4.
#[test]
fn a_frozen_offset_curve_keeps_its_distance_whatever_its_expression_comes_to() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let id = s.active_sketch.unwrap();
    let r = run(&mut s, "surface.offset_curve", json!({"face": [10, 10, 0], "body": "Sheet", "from": {"edge": [10, 0, 0]}, "distance": "L - 8 mm"}));
    let link = r["link"].as_str().unwrap().to_string();
    run(&mut s, "sketch.freeze_link", json!({"links": [link]}));
    run(&mut s, "sketch.finish", json!({}));
    let is_at = |s: &Session, y: f64| {
        assert_eq!(s.model.results.iter().find(|r| r.name == "C").unwrap().error, None, "y = {y}");
        let p = sketch_wire_points(s, id, 4).concat();
        assert!(!p.is_empty() && p.iter().all(|q| (q.y - y).abs() < 1e-6), "not at y = {y}: {p:?}");
        let state = s.model.state();
        let solidcraft_sketch::LinkSource::FaceOffset { distance, .. } = &state.sketch(id).unwrap().sketch.link(&link).unwrap().source else {
            panic!("not an offset curve")
        };
        assert!((distance - y).abs() < 1e-9, "the distance is {distance}, not {y}");
    };
    is_at(&s, 2.0);
    for l in ["5 mm", "12 mm"] {
        run(&mut s, "parameters.change", json!({"name": "L", "expression": l}));
        is_at(&s, 2.0);
    }
    run(&mut s, "sketch.edit", json!({"sketch": "C"}));
    run(&mut s, "sketch.resume_link", json!({"links": [link]}));
    run(&mut s, "sketch.finish", json!({}));
    is_at(&s, 4.0);
}

/// The wires of sketch `name` as the model holds them now.
fn sketch_wires(s: &Session, name: &str) -> Vec<solidcraft_sketch::Wire> {
    let id = s.doc.find_feature(name).unwrap_or_else(|| panic!("no sketch {name}")).id;
    s.model.state().sketch(id).unwrap_or_else(|| panic!("{name} is not solved")).sketch.wires.clone()
}

/// The length of the exact pieces of `link`'s wires, each read at 400 steps.
fn link_length(wires: &[solidcraft_sketch::Wire], link: &str) -> f64 {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let mut total = 0.0;
    for w in wires.iter().filter(|w| w.link.as_deref() == Some(link)) {
        assert!(!w.exact.is_empty(), "the wire keeps its exact curve");
        for piece in &w.exact {
            let e = solidcraft_kernel::record_curve(&piece.curve).unwrap();
            let [a, b] = piece.interval;
            let pts: Vec<Vec3> = (0..=400).map(|k| e.point(a + (b - a) * k as f64 / 400.0).unwrap()).collect();
            total += length(&pts);
        }
    }
    total
}

/// Each body's area by name (`inspect.measure`).
fn area(s: &mut Session, body: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == body).unwrap_or_else(|| panic!("no body {body}: {m}"));
    b["area_mm2"].as_f64().unwrap()
}

/// `offset-curve-smooth-edge-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI, before
/// offset curves ran on across smooth edges (#34046), from two sheets, a solid and their offset
/// curves:
/// - the issue's sheet `W` (the line (0, 0)-(20, 0) and the quarter circle R10 about (20, 10)
///   extruded 10 up), whose bottom edge the 3D sketch `C` offsets 5 and 8 (links j1 and j2, the
///   tolerance 1e-4), lofted between them as `Strip` (StripLoft). 0.69.0 stopped each on the
///   plane: the lines z = 5 and z = 8, 20 long, and the strip 20 · 3 = 60;
/// - a quarter cylinder alone, `Lone` (the quarter circle R10 about (60, 10) extruded 10 up),
///   whose bottom edge the 3D sketch `E` offsets 5 and 8 at the default tolerance, lofted between
///   the middle pieces as `Band` (BandLoft, 43.05322893751647 as saved). There 0.69.0 read the
///   fitted offset (6.6e-5 off the cylinder) against the face's own millionth of the body's size
///   and cut it into three pieces each;
/// - a solid cylinder `B` (R20 about (120, 20), 20 up, no fillet, so its side has no smooth
///   neighbour), whose bottom circle the 3D sketch `OC` offsets 5 and 8 at the default tolerance,
///   lofted between their first pieces (w1 and w15) as `RingBand`, 81.27066 as saved. 0.69.0 cut
///   each ring into 14 pieces and joined the last raw piece to the first across the circle's start,
///   keeping it last: w1 is the piece after that one. Joined in the first one's place instead, every
///   id would move on by one and the band would be the 1.79 at the start.
///
/// The links have no `across_smooth_edges`, so they keep 0.69.0's cut (#35317): checked again on open,
/// every curve and every loft is as it was saved and nothing is said to have come out differently.
/// Told to run on, `C`'s offsets go on along the quarter cylinder at z = 5 and 8, 20 + 10 π / 2 =
/// 20 + 5 π long, and the strip between them, which follows, is 3 (20 + 5 π). On the faces with no
/// smooth neighbour the option changes nothing: the same pieces under the same ids.
/// None of the links has a distance expression or a measure (#34047): each is read along the face,
/// and is saved again without them.
#[test]
fn offset_curves_on_a_smooth_sheet_saved_by_0_69_0_keep_the_cut_until_told_to_run_on() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-smooth-edge-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({ "path": path }));
    let band = 43.053_228_937_516_47;
    let ring_band = 81.270_660_804_490_75;
    assert!((area(&mut opened, "Strip") - 60.0).abs() < 1e-9, "shown as 0.69.0 saved it at first");
    assert!((area(&mut opened, "Band") - band).abs() < 1e-9);
    assert!((area(&mut opened, "RingBand") - ring_band).abs() < 1e-9);
    assert!((link_length(&sketch_wires(&opened, "C"), "j1") - 20.0).abs() < 1e-6);
    for name in ["C", "E", "OC"] {
        let id = opened.doc.find_feature(name).unwrap().id;
        let links = opened.model.state().sketch(id).unwrap().sketch.links.clone();
        let along = |l: &solidcraft_sketch::Link| {
            let solidcraft_sketch::LinkSource::FaceOffset { distance_expr, measure, .. } = &l.source else { return false };
            distance_expr.is_none() && measure.is_surface()
        };
        assert!(!links.is_empty() && links.iter().all(along), "{name}: {links:?}");
        let saved = serde_json::to_string(&links).unwrap();
        assert!(!saved.contains("distance_expr") && !saved.contains("measure"), "{saved}");
    }
    let lone = sketch_wires(&opened, "E");
    assert_eq!(lone.len(), 6, "0.69.0 cut each lone offset into three pieces");
    let ring = sketch_wires(&opened, "OC");
    assert_eq!(ring.len(), 28, "0.69.0 cut each ring into fourteen pieces");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("Saved Model"), "{said}");
    assert!((area(&mut opened, "Strip") - 60.0).abs() < 1e-9, "{}", area(&mut opened, "Strip"));
    assert!((area(&mut opened, "RingBand") - ring_band).abs() < 1e-6, "{}", area(&mut opened, "RingBand"));
    assert!((link_length(&sketch_wires(&opened, "C"), "j1") - 20.0).abs() < 1e-6);
    for sketch in ["C", "E", "OC"] {
        change_offsets(&mut opened, sketch, &[("j1", json!({"across_smooth_edges": true})), ("j2", json!({"across_smooth_edges": true}))]);
    }
    let rebuilt = sketch_wires(&opened, "C");
    let across = 20.0 + 5.0 * std::f64::consts::PI;
    assert!((link_length(&rebuilt, "j1") - across).abs() < 2e-3, "{}", link_length(&rebuilt, "j1"));
    assert!((link_length(&rebuilt, "j2") - across).abs() < 2e-3, "{}", link_length(&rebuilt, "j2"));
    let strip = area(&mut opened, "Strip");
    assert!((strip - 3.0 * across).abs() < 1e-2, "rebuilt across the smooth edge: {strip}");
    // the faces with no smooth neighbour: main's offsets, piece for piece
    assert_same_wires(&sketch_wires(&opened, "E"), &lone);
    assert_same_wires(&sketch_wires(&opened, "OC"), &ring);
    assert!((area(&mut opened, "Band") - band).abs() < 1e-9, "{}", area(&mut opened, "Band"));
    assert!((area(&mut opened, "RingBand") - ring_band).abs() < 1e-6, "{}", area(&mut opened, "RingBand"));
}

/// The same curves under the same ids, in the same order.
fn assert_same_wires(now: &[solidcraft_sketch::Wire], was: &[solidcraft_sketch::Wire]) {
    assert_eq!(now.len(), was.len());
    for (w, was) in now.iter().zip(was) {
        assert_eq!((&w.id, &w.link, w.pts.len()), (&was.id, &was.link, was.pts.len()));
        assert!(w.pts.iter().zip(&was.pts).all(|(p, q)| p.dist(*q) < 1e-9), "{}: {:?} vs {:?}", w.id, w.pts, was.pts);
    }
}

/// Edit the offset curves `changes` name in the 3D sketch `sketch`, each given its stored values and
/// what `changes` says: the replies.
fn change_offsets(s: &mut Session, sketch: &str, changes: &[(&str, Value)]) -> Vec<Value> {
    let id = s.doc.find_feature(sketch).unwrap().id;
    run(s, "sketch.edit", json!({ "sketch": sketch }));
    let mut replies = Vec::new();
    for (link, change) in changes {
        let source = s.doc.sketch(id).unwrap().link(link).unwrap().source.clone();
        let solidcraft_sketch::LinkSource::FaceOffset { body, at, from, distance, tolerance, .. } = source else { panic!("{source:?}") };
        let solidcraft_sketch::LinkSource::Edge { at: edge, .. } = *from else { panic!("{from:?}") };
        let mut p = json!({
            "face": [at.x, at.y, at.z], "body": body, "from": {"edge": [edge.x, edge.y, edge.z]}, "distance": distance, "tolerance": tolerance, "link": link,
        });
        p.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        replies.push(run(s, "surface.offset_curve", p));
    }
    run(s, "sketch.finish", json!({}));
    replies
}

/// `across_smooth_edges` of each offset curve of the sketch `name` as a save writes it: none where it
/// is left out, as every release did.
fn reaches(s: &Session, name: &str) -> Vec<Option<bool>> {
    let sketch = s.doc.sketch(s.doc.find_feature(name).unwrap().id).unwrap();
    let saved = sketch.links.iter().map(|l| serde_json::to_value(&l.source).unwrap());
    saved.map(|l| l.get("across_smooth_edges").and_then(Value::as_bool)).collect()
}

/// `offset-curve-lofts-0.72.0.sc`, saved by the 0.72.0 release CLI, has three bodies whose offset
/// curves, 5 (j1) and 8 (j2) up from a bottom edge, 0.72.0 cut at the edge of the face picked:
/// - the sheet `W` of `offset_curve_runs_on_across_a_smooth_edge`, on its plane (sketch `C`): lines 20
///   long, lofted as `Strip`, 20 · 3 = 60;
/// - `Post`, a cylinder R20, 20 up, with a 3 mm fillet round its top, on its side (sketch `PC`): each
///   ring in fourteen loose pieces, `Band` lofted between the first ones, 80.7288632 as saved;
/// - `Block`, 40 x 30 x 20 with 5 mm rounded uprights and a 2 mm fillet round its top, on its front
///   (sketch `BC`): lines 30 long, lofted as `Front`, 30 · 3 = 90.
///
/// All three faces have a smooth neighbour. Opened and checked again nothing has come out
/// differently, and with j1 moved to 4 each loft follows on curves as long as before: 20 · 4 = 80,
/// 30 · 4 = 120 and the band 107.6384843, which 0.72.0 gives for the same edit.
#[test]
fn a_design_saved_by_0_72_0_follows_its_offset_curves_cut_as_they_were() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-lofts-0.72.0.sc");
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({ "path": path }));
    let sketches = ["C", "PC", "BC"];
    let was = sketches.map(|name| sketch_wires(&s, name));
    assert_eq!(was.each_ref().map(Vec::len), [2, 28, 2]);
    let areas = |s: &mut Session, want: [f64; 3]| {
        for (body, want) in ["Strip", "Band", "Front"].into_iter().zip(want) {
            let got = area(s, body);
            assert!((got - want).abs() < 1e-4, "{body}: {got}, not {want}");
        }
    };
    areas(&mut s, [60.0, 80.728_863_193_814_93, 90.0]);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("Saved Model"), "{said}");
    areas(&mut s, [60.0, 80.728_863_193_814_93, 90.0]);
    for (name, was) in sketches.into_iter().zip(&was) {
        assert_same_wires(&sketch_wires(&s, name), was);
        assert_eq!(reaches(&s, name), [None, None], "{name}");
    }
    for (name, was) in sketches.into_iter().zip(&was) {
        change_offsets(&mut s, name, &[("j1", json!({"distance": 4}))]);
        assert_eq!(reaches(&s, name), [None, None], "{name}");
        let now = sketch_wires(&s, name);
        let ids = |wires: &[solidcraft_sketch::Wire]| wires.iter().map(|w| w.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&now), ids(was), "{name}");
        for (w, was) in now.iter().zip(was) {
            assert!((length(&w.pts) - length(&was.pts)).abs() < 1e-3, "{name} {}: {} vs {}", w.id, length(&w.pts), length(&was.pts));
        }
    }
    areas(&mut s, [80.0, 107.638_484_258_652_61, 120.0]);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("is kept as it was saved"), "{said}");
}

/// A new offset runs on across a smooth edge and saves that it does. `across_smooth_edges` false cuts
/// it at its face's edge: 20 long on the sheet of `offset_curve_runs_on_across_a_smooth_edge`, not
/// 20 + 5 π. An edit that leaves the option out keeps either, one that gives it switches, and the
/// curve keeps its id throughout.
#[test]
fn offset_curve_across_smooth_edges_is_an_option_an_edit_keeps() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc()]);
    let across = 20.0 + 5.0 * std::f64::consts::PI;
    let base = json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [10, 0, 0]}, "distance": 5, "tolerance": 1e-4});
    let offset = |s: &mut Session, more: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(s, "surface.offset_curve", p)
    };
    let is = |s: &Session, r: &Value, on: bool, long: f64| {
        let link = r["link"].as_str().unwrap();
        let got = link_length(&s.doc.sketch(s.active_sketch.unwrap()).unwrap().wires, link);
        assert!((got - long).abs() < 2e-3, "{link}: {got}, not {long}");
        let solidcraft_sketch::LinkSource::FaceOffset { across_smooth_edges, .. } = the_link(s, link) else { panic!("{link}") };
        assert_eq!(across_smooth_edges, on, "{link}");
    };
    let new = offset(&mut s, json!({}));
    is(&s, &new, true, across);
    let cut = offset(&mut s, json!({"across_smooth_edges": false}));
    is(&s, &cut, false, 20.0);
    assert!(cut.get("warnings").is_none(), "{cut}");
    assert_eq!(reaches(&s, "C"), [Some(true), None]);
    for (made, mut on) in [(&new, true), (&cut, false)] {
        for given in [None, Some(!on), None, Some(on)] {
            let mut more = json!({"link": made["link"], "distance": if given.is_some() { 5 } else { 6 }});
            if let Some(given) = given {
                more["across_smooth_edges"] = json!(given);
                on = given;
            }
            let r = offset(&mut s, more);
            is(&s, &r, on, if on { across } else { 20.0 });
            assert_eq!(r["wires"], made["wires"], "{r}");
        }
    }
    let mut p = base.clone();
    p["across_smooth_edges"] = json!("no");
    assert!(s.execute("surface.offset_curve", &p).is_err());
}

/// A distance on a parameter (#34047) and a straight measure leave the reach of an offset curve as it
/// is. In the design 0.72.0 saved (above) the strip's lower offset, a line 20 long on the plane, is
/// given the distance `D` = 4 and then the straight measure, the same line on a plane. It stays cut at
/// the plane's edge, by the edits and when `D` turns 6, and the strip up to the offset 8 is
/// 20 (8 - 6) = 40.
#[test]
fn an_offset_curve_saved_by_0_72_0_stays_cut_when_a_parameter_drives_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-lofts-0.72.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({ "path": path }));
    s.settle_recheck(true);
    let ids = |s: &Session| sketch_wires(s, "C").iter().map(|w| w.id.clone()).collect::<Vec<_>>();
    let was = ids(&s);
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "4 mm"}));
    let is = |s: &mut Session, d: f64| {
        assert_eq!((reaches(s, "C"), ids(s)), (vec![None, None], was.clone()));
        let long = link_length(&sketch_wires(s, "C"), "j1");
        assert!((long - 20.0).abs() < 1e-6, "{long}");
        let strip = area(s, "Strip");
        assert!((strip - 20.0 * (8.0 - d)).abs() < 1e-4, "{strip}");
    };
    change_offsets(&mut s, "C", &[("j1", json!({"distance": "D"}))]);
    is(&mut s, 4.0);
    change_offsets(&mut s, "C", &[("j1", json!({"distance": "D", "measure": "straight"}))]);
    is(&mut s, 4.0);
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "6 mm"}));
    is(&mut s, 6.0);
}

/// Four offsets of one edge by one parameter, along the face and straight, running on across the
/// smooth edge and cut at the face's own: the sheet of `offset_curve_runs_on_across_a_smooth_edge`,
/// its bottom edge offset `D` up. On the cylinder the plane square to the bottom arc holds the
/// ruling there, so both measures give the arc `D` up. Those that run on are 20 + 5 π long and those
/// cut 20, at z = `D`, for `D` = 5 and for 7, under the same ids.
#[test]
fn offset_curves_on_a_parameter_run_on_or_stop_by_either_measure() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "5 mm"}));
    tangent_sheet(&mut s, &[arc()]);
    let mut made = Vec::new();
    for measure in ["surface", "straight"] {
        for on in [true, false] {
            let r = run(
                &mut s,
                "surface.offset_curve",
                json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [10, 0, 0]}, "distance": "D", "measure": measure, "across_smooth_edges": on, "tolerance": 1e-4}),
            );
            made.push((r["link"].as_str().unwrap().to_string(), if on { 20.0 + 5.0 * std::f64::consts::PI } else { 20.0 }));
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    let ids = |s: &Session| sketch_wires(s, "C").iter().map(|w| w.id.clone()).collect::<Vec<_>>();
    let was = ids(&s);
    for d in [5, 7] {
        change(&mut s, "D", d);
        let wires = sketch_wires(&s, "C");
        for (link, long) in &made {
            let got = link_length(&wires, link);
            assert!((got - long).abs() < 2e-3, "{link} at {d}: {got}, not {long}");
        }
        assert!(wires.iter().flat_map(|w| &w.pts).all(|p| (p.z - f64::from(d)).abs() < 1e-3), "{d}");
        assert_eq!(ids(&s), was);
    }
}

/// From a drawn curve the cut is the release's too: the line x = 15 on the sheet's plane offset 3
/// toward the smooth edge at x = 20 is at x = 18, and flipped at x = 12; offset 8 it would be on the
/// quarter cylinder, so without the option to run on there it is refused.
#[test]
fn offset_curve_of_a_drawn_line_is_cut_at_its_face_when_told() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc()]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "L"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[15, -2], [15, -8]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "D"}));
    let p = |distance: i32, flip: bool, across: bool| json!({"face": [18, 0, 5], "body": "W", "from": {"sketch": "L", "curve": line}, "distance": distance, "flip": flip, "across_smooth_edges": across});
    for (flip, x) in [(false, 18.0), (true, 12.0)] {
        let r = run(&mut s, "surface.offset_curve", p(3, flip, false));
        assert!(wire_points(&s, &r, 8).iter().flatten().all(|q| (q.x - x).abs() < 1e-6), "{r}");
    }
    assert!(s.execute("surface.offset_curve", &p(8, false, false)).is_err());
    let r = run(&mut s, "surface.offset_curve", p(8, false, true));
    let want = 20.0 + 10.0 * 0.3f64.det_sin();
    assert!(wire_points(&s, &r, 8).iter().flatten().all(|q| (q.x - want).abs() < 0.02), "{r}");
}

/// A sketch added to the timeline as saved (`timeline.add`) says for itself: with the field the
/// offset runs on, and as a release saved it, without, it is cut.
#[test]
fn an_offset_curve_added_to_the_timeline_is_read_as_it_was_saved() {
    let mut s = crate::session();
    tangent_sheet(&mut s, &[arc()]);
    run(&mut s, "surface.offset_curve", json!({"face": [10, 0, 2], "body": "W", "from": {"edge": [10, 0, 0]}, "distance": 5, "tolerance": 1e-4}));
    run(&mut s, "sketch.finish", json!({}));
    let saved = serde_json::to_value(&s.doc.find_feature("C").unwrap().kind).unwrap();
    let mut older = saved.clone();
    let source = older.pointer_mut("/sketch/links/0/source").and_then(Value::as_object_mut).unwrap();
    assert_eq!(source.remove("across_smooth_edges"), Some(json!(true)));
    for (feature, long) in [(saved, 20.0 + 5.0 * std::f64::consts::PI), (older, 20.0)] {
        run(&mut s, "timeline.add", json!({ "feature": feature }));
        let id = s.doc.features.last().unwrap().id;
        let state = s.model.state();
        let got = link_length(&state.sketch(id).unwrap().sketch.wires, "j1");
        assert!((got - long).abs() < 2e-3, "{got}, not {long}");
    }
}

/// `offset-curve-smooth-ring-0.69.0.sc`, saved by the 0.69.0 release CLI too, has rings on faces
/// that do have a smooth neighbour:
/// - `Belt`, a sheet round a stadium (the lines (180, 0)-(200, 0) and (200, 20)-(180, 20) and the
///   half circles R10 about (200, 10) and (180, 10), 10 up). The 3D sketch `T` offsets the bottom
///   edge of the half circle at x = 200 by 5 (j1) and 8 (j2) at the default tolerance, which 0.69.0
///   cut into 17 pieces each on that face: w1 to w17 and w18 to w34. `Hoop` is lofted between the
///   first of each (w1, w18), `Chip` between the second (w2, w19). The links keep the cut, so all
///   stays as saved. Told to run on, each goes round the belt and closes: one curve, 40 + 20 π long,
///   under the id of the longest piece, the fourth (0.788 long, as the fourteenth is), which still
///   lies on it. The other ids are gone rather than given to other curves, the edit names them, and
///   neither body is made any more, for the pieces they were made from are gone.
/// - `Post`, a solid cylinder (R20 about (280, 20), 300 up) with a 5 mm fillet round its top, so its
///   side has a smooth neighbour, and a 4 mm hole through it along y at x = 285, z = 10. The 3D
///   sketch `KC` offsets the bottom circle by 9 and 11, which stay on the side: the hole cuts each
///   in two, the piece away from the circle's start (at x = 300) first (w1, w3) and the one across
///   it last (w2, w4). `Collar` is lofted between w1 and w3. The hole reaches √(2² − 1²) = √3 to
///   either side of its axis at 1 mm above and below it, so they run where x < 285 − √3, over
///   2 (π − acos((5 − √3) / 20)) round the post, and the collar is 2 · 20 times that, 138.794 (saved
///   138.7964). The offset went no further than the face picked, so the order, the ids and the
///   collar are 0.69.0's.
#[test]
fn offset_rings_beside_a_smooth_edge_saved_by_0_69_0_keep_what_their_ids_mean() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-smooth-ring-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({ "path": path }));
    let collar = 80.0 * (std::f64::consts::PI - ((5.0 - 3f64.sqrt()) / 20.0).det_acos());
    let saved = area(&mut opened, "Collar");
    assert!((saved - collar).abs() < 5e-3, "{saved} vs {collar}");
    let made = ["Hoop", "Chip"].map(|body| area(&mut opened, body));
    let ids = |wires: &[solidcraft_sketch::Wire]| wires.iter().map(|w| w.id.clone()).collect::<Vec<_>>();
    let belt = sketch_wires(&opened, "T");
    assert_eq!(belt.len(), 34, "0.69.0 cut each offset into seventeen pieces");
    let post = sketch_wires(&opened, "KC");
    assert_eq!(ids(&post), ["w1", "w2", "w3", "w4"]);
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("Saved Model"), "{said}");
    assert_same_wires(&sketch_wires(&opened, "T"), &belt);
    for (body, was) in ["Hoop", "Chip"].into_iter().zip(made) {
        assert!((area(&mut opened, body) - was).abs() < 1e-6, "{body} as saved");
    }
    assert!((area(&mut opened, "Collar") - saved).abs() < 1e-6, "{}", area(&mut opened, "Collar"));
    let on = json!({"across_smooth_edges": true});
    let said = change_offsets(&mut opened, "T", &[("j1", on.clone()), ("j2", on.clone())]);
    change_offsets(&mut opened, "KC", &[("j1", on.clone()), ("j2", on)]);
    let rebuilt = sketch_wires(&opened, "T");
    assert_eq!(ids(&rebuilt), ["w4", "w21"], "one closed curve each, under the longest piece's id");
    let around = 40.0 + 20.0 * std::f64::consts::PI;
    for (w, was) in rebuilt.iter().zip([&belt[3], &belt[20]]) {
        assert_eq!(w.id, was.id);
        // the piece the id named lies on the ring it names now: its middle is on a chord of it,
        // both within the default tolerance (0.01) of the true offset
        let mid = was.pts[was.pts.len() / 2];
        let near = w.pts.windows(2).map(|s| mid.dist(s[0]) + mid.dist(s[1]) - s[0].dist(s[1])).fold(f64::INFINITY, f64::min);
        assert!(near < 0.05, "{}: {near}", w.id);
    }
    assert!((link_length(&rebuilt, "j1") - around).abs() < 0.05, "{}", link_length(&rebuilt, "j1"));
    let said = said[0]["warnings"].to_string();
    assert!(said.contains("no longer gives the 3D curves w1, w2, w3, w5, w6 and 11 more"), "{said}");
    assert!(!has_body(&mut opened, "Hoop") && !has_body(&mut opened, "Chip"), "the pieces they were made from are gone");
    assert_same_wires(&sketch_wires(&opened, "KC"), &post);
    assert!((area(&mut opened, "Collar") - saved).abs() < 1e-6, "{}", area(&mut opened, "Collar"));
}

/// `offset-curve-in-pieces-0.70.0.sc`, saved by the 0.70.0 release CLI, has the offset of one arc edge
/// cut into pieces with gaps between them, and builds on the longest:
/// - `Sheet`, 10 up from the line (0, 0)-(20, 0) and the quarter circle R20 about (20, 20) from its
///   end. The 3D sketch `CA` offsets the arc's bottom edge by 5 and by 8, each in three pieces, 0.2,
///   28.93 and 0.2 long: w1 to w3 and w4 to w6. `Middle` is lofted between w2 and w5.
/// - `Block`, the same line and arc at x = 100 and on up x = 140, a solid 20 up with a notch from
///   z = 3 where y is from 17 to 25. `CB` offsets the arc's bottom edge likewise, in two pieces, 0.47
///   and 27.58 long: w1, w2 and w3, w4. `Last` is lofted between w2 and w4.
///
/// They stay as saved, with their lofts. Told to run on, each is one curve that goes on over the line
/// too, 20 + 10 π long, and 20 + 20 (π / 2 - asin(3 / 20)) up to the notch, past which the block's
/// side has one of its own. It covers all the pieces, so it keeps the longest one's id, wherever that
/// is among them, and the lofts follow on the whole of it, 3 high. The edits name the short pieces'
/// ids, which are gone.
#[test]
fn an_offset_saved_by_0_70_0_in_pieces_keeps_the_id_of_the_longest() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-in-pieces-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({ "path": path }));
    let shape = |s: &Session, sketch: &str| {
        let wires = sketch_wires(s, sketch);
        wires.iter().map(|w| (w.id.clone(), w.link.clone().unwrap(), (length(&w.pts) * 100.0).round() as i64)).collect::<Vec<_>>()
    };
    let row = |id: &str, link: &str, length: i64| (id.to_string(), link.to_string(), length);
    let three = |link: &str, ids: [&str; 3]| [row(ids[0], link, 20), row(ids[1], link, 2893), row(ids[2], link, 20)];
    let as_saved = |s: &Session| {
        assert_eq!(shape(s, "CA"), [three("j1", ["w1", "w2", "w3"]), three("j2", ["w4", "w5", "w6"])].concat());
        assert_eq!(shape(s, "CB"), [row("w1", "j1", 47), row("w2", "j1", 2758), row("w3", "j2", 47), row("w4", "j2", 2758)]);
    };
    as_saved(&opened);
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("Saved Model"), "{said}");
    as_saved(&opened);
    let on = json!({"across_smooth_edges": true});
    let [ca, cb] = ["CA", "CB"].map(|sketch| change_offsets(&mut opened, sketch, &[("j1", on.clone()), ("j2", on.clone())]));
    let whole = 20.0 + 10.0 * std::f64::consts::PI;
    let to_notch = 20.0 + 20.0 * (std::f64::consts::FRAC_PI_2 - 0.15f64.det_asin());
    for (sketch, body, ids, long) in [("CA", "Middle", ["w2", "w5"], whole), ("CB", "Last", ["w2", "w4"], to_notch)] {
        let wires = sketch_wires(&opened, sketch);
        for (id, link) in ids.into_iter().zip(["j1", "j2"]) {
            let w = wires.iter().find(|w| w.id == id).unwrap_or_else(|| panic!("{sketch}: no {id}"));
            assert_eq!(w.link.as_deref(), Some(link));
            assert!((length(&w.pts) - long).abs() < 0.05, "{sketch} {id}: {} vs {long}", length(&w.pts));
        }
        let made = area(&mut opened, body);
        assert!((made - 3.0 * long).abs() < 0.1, "{body} on the joined curves: {made} vs {}", 3.0 * long);
    }
    assert_eq!(sketch_wires(&opened, "CA").len(), 2);
    let gone = |r: &Value, what: &str| r["warnings"].to_string().contains(&format!("no longer gives the 3D {what}"));
    assert!(gone(&ca[0], "curves w1, w3") && gone(&ca[1], "curves w4, w6"), "{ca:?}");
    assert!(gone(&cb[0], "curve w1") && gone(&cb[1], "curve w3"), "{cb:?}");
}

/// A solid 20 tall whose front, right-hand corner and right side are smooth, (0, 0)-(20, 0), the
/// quarter circle R10 about (20, 10) and (30, 10)-(30, 30), with a notch cut from the top down to
/// z = 5 through the front from x = `n0` to `n1` (parameters). The 3D sketch `C` offsets the front's
/// bottom edge by 8 (j1) and 10 (j2), above the notch's foot, and the lofts `One` and `Two`, 2 high,
/// run between the first curves and between the second curves of the two.
fn notched_front(s: &mut Session, n0: i32, n1: i32) {
    run(s, "parameters.add", json!({"name": "n0", "expression": n0}));
    run(s, "parameters.add", json!({"name": "n1", "expression": n1}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    let a = arc();
    run(s, a["command"].as_str().unwrap(), a["params"].clone());
    run(s, "sketch.line", json!({"points": [[30, 10], [30, 30], [0, 30], [0, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "P", "distance": 20, "body_name": "B"}));
    run(s, "solid.box", json!({"corner": ["n0", -5, 5], "length": "n1 - n0", "width": 10, "height": 20, "operation": "cut", "body": "B"}));
    run(s, "sketch.create3d", json!({"name": "C"}));
    for distance in [8, 10] {
        let r = run(
            s,
            "surface.offset_curve",
            json!({"face": [2, 0, 2], "body": "B", "from": {"edge": [2, 0, 0]}, "distance": distance, "tolerance": 1e-4}),
        );
        assert_eq!(r["wires"].as_array().map(Vec::len), Some(2), "{r}");
    }
    run(s, "sketch.finish", json!({}));
    for (name, wires) in [("One", ["w1", "w3"]), ("Two", ["w2", "w4"])] {
        let sections: Vec<Value> = wires.iter().map(|w| json!({"sketch": "C", "curves": [w]})).collect();
        run(s, "surface.loft", json!({"sections": sections, "body_name": name}));
    }
}

fn change(s: &mut Session, name: &str, value: i32) {
    run(s, "parameters.change", json!({"name": name, "expression": value}));
}

fn has_body(s: &mut Session, name: &str) -> bool {
    run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().iter().any(|b| b["name"] == name)
}

/// What the sketch `name` warns of.
fn sketch_warning(s: &Session, name: &str) -> String {
    s.model.result(s.doc.find_feature(name).unwrap().id).unwrap().warning.clone().unwrap_or_default()
}

/// Whether each link of the sketch `C` is lost.
fn lost_links(s: &Session) -> Vec<bool> {
    let id = s.doc.find_feature("C").unwrap().id;
    s.model.state().sketch(id).unwrap().sketch.links.iter().map(|l| l.lost).collect()
}

/// A curve's id stays with the piece of the source it came from (#34046). With the notch from x = 8
/// to 12 the front's offset is two curves: x from 0 to 8, and from 12 on round the corner and along
/// the right side to its end, 8 + 5 π + 20 long; the lofts are 2 · 8 and 2 (28 + 5 π).
/// - Widened to x = 20 the notch leaves nothing of the front past x = 8. What runs on from it, the
///   corner's and the side's, is not the second curve: `Two` has lost its curves, as it had before
///   offsets ran on, and is not built on others. The sketch names the two that went.
/// - From x = -1 to 20 nothing of the front's own offset is left: the reference is lost, as before
///   offsets ran on, so both lofts keep the last curves, and the sketch says so. The curves that run
///   on round the corner alone are not given to `One`.
/// - Back from 8 to 12 all is as it was.
#[test]
fn an_offset_curves_id_is_not_given_to_a_curve_of_another_piece() {
    let mut s = crate::session();
    notched_front(&mut s, 8, 12);
    let on = 2.0 * (28.0 + 5.0 * std::f64::consts::PI);
    let as_made = |s: &mut Session| {
        assert!((area(s, "One") - 16.0).abs() < 1e-2, "{}", area(s, "One"));
        assert!((area(s, "Two") - on).abs() < 1e-2, "{}", area(s, "Two"));
    };
    as_made(&mut s);
    assert_eq!(sketch_warning(&s, "C"), "");

    change(&mut s, "n1", 20);
    assert!((area(&mut s, "One") - 16.0).abs() < 1e-2, "{}", area(&mut s, "One"));
    assert!(!has_body(&mut s, "Two"), "built on the corner's curves: {}", area(&mut s, "Two"));
    let wires = sketch_wires(&s, "C");
    assert!(wires.iter().all(|w| w.id != "w2" && w.id != "w4"), "{:?}", wires.iter().map(|w| &w.id).collect::<Vec<_>>());
    assert_eq!(wires.len(), 4, "what runs on past the notch is still there, under its own ids");
    let said = sketch_warning(&s, "C");
    assert!(said.contains("no longer gives the 3D curve w2") && said.contains("no longer gives the 3D curve w4"), "{said}");
    assert_eq!(lost_links(&s), [false, false]);

    change(&mut s, "n0", -1);
    assert_eq!(lost_links(&s), [true, true]);
    as_made(&mut s);

    change(&mut s, "n0", 8);
    change(&mut s, "n1", 12);
    assert_eq!(lost_links(&s), [false, false]);
    as_made(&mut s);
}

/// Two curves of one edge the source runs on along are told apart by where they lie along it
/// (#34046). A solid as [`notched_front`]'s with no notch there but two in its right side, down to
/// z = 5: from y = 14 to `m1`, and from 20 to 22. The front's edge offset by 8 and by 10 is three
/// curves each: the front's, the corner's and the side's up to y = 14; the side's from `m1` to 20;
/// and the side's from 22 to 30. `Two` and `Three`, 2 high, are lofted between the second and the
/// third of each: with `m1` 16, 2 · 4 and 2 · 8.
/// - To 17 or to 15 the second is 3 or 5 long and all else stays.
/// - To 23 the second is gone and the third is the side's from 23 on, 7 long: `Three` is 14, `Two`
///   has lost its curves and is not built on the third's, and the sketch names the two that went.
/// - Back to 16 all is as it was.
#[test]
fn an_offset_curves_id_is_not_given_to_another_curve_of_its_piece() {
    let mut s = crate::session();
    let s = &mut s;
    run(s, "parameters.add", json!({"name": "m1", "expression": 16}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    let a = arc();
    run(s, a["command"].as_str().unwrap(), a["params"].clone());
    run(s, "sketch.line", json!({"points": [[30, 10], [30, 30], [0, 30], [0, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "P", "distance": 20, "body_name": "B"}));
    for (from, width) in [(20, json!(2)), (14, json!("m1 - 14"))] {
        run(s, "solid.box", json!({"corner": [25, from, 5], "length": 10, "width": width, "height": 20, "operation": "cut", "body": "B"}));
    }
    run(s, "sketch.create3d", json!({"name": "C"}));
    for distance in [8, 10] {
        let r = run(
            s,
            "surface.offset_curve",
            json!({"face": [2, 0, 2], "body": "B", "from": {"edge": [2, 0, 0]}, "distance": distance, "tolerance": 1e-4}),
        );
        assert_eq!(r["wires"].as_array().map(Vec::len), Some(3), "{r}");
    }
    run(s, "sketch.finish", json!({}));
    // each link's side curves by where they start and end along y
    let wires = sketch_wires(s, "C");
    let on_side = |id: &str, y: [f64; 2]| {
        let w = wires.iter().find(|w| w.id == id).unwrap();
        let (a, b) = (w.pts[0].y, w.pts[w.pts.len() - 1].y);
        assert!((a.min(b) - y[0]).abs() < 1e-2 && (a.max(b) - y[1]).abs() < 1e-2, "{id}: {a} {b}");
    };
    for id in ["w2", "w5"] {
        on_side(id, [16.0, 20.0]);
    }
    for id in ["w3", "w6"] {
        on_side(id, [22.0, 30.0]);
    }
    for (name, wires) in [("Two", ["w2", "w5"]), ("Three", ["w3", "w6"])] {
        let sections: Vec<Value> = wires.iter().map(|w| json!({"sketch": "C", "curves": [w]})).collect();
        run(s, "surface.loft", json!({"sections": sections, "body_name": name}));
    }
    for (m1, two, three) in [(17, 6.0, 16.0), (15, 10.0, 16.0), (23, 0.0, 14.0), (16, 8.0, 16.0)] {
        change(s, "m1", m1);
        assert!((area(s, "Three") - three).abs() < 1e-2, "{m1}: {}", area(s, "Three"));
        let said = sketch_warning(s, "C");
        if two > 0.0 {
            assert!((area(s, "Two") - two).abs() < 1e-2, "{m1}: {}", area(s, "Two"));
            assert_eq!(said, "", "{m1}");
        } else {
            assert!(!has_body(s, "Two"), "{m1}: built on the third's curves");
            assert!(said.contains("no longer gives the 3D curve w2") && said.contains("no longer gives the 3D curve w5"), "{said}");
        }
        assert_eq!(lost_links(s), [false, false]);
    }
}

/// How long each of `wires` is, in hundredths of a mm, with its id: the shortest first.
fn by_length(wires: &[solidcraft_sketch::Wire]) -> Vec<(i64, String)> {
    let mut all: Vec<_> = wires.iter().map(|w| ((length(&w.pts) * 100.0).round() as i64, w.id.clone())).collect();
    all.sort();
    all
}

/// The curves of an edge keep their ids with the edge's other face picked, whose loop runs along it
/// the other way (#34046). A cube of 20 has a pocket from x = 4 to 10 in its front, z from 5 to
/// 15, and one in its bottom, y from 5 to 15: the edge the two share offset by 8 into the front is
/// two curves, x from 0 to 4 and from 10 to 20, and into the bottom the same two.
#[test]
fn an_offset_curve_picked_on_its_edges_other_face_keeps_its_curves_ids() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    for corner in [[4, -5, 5], [4, 5, -5]] {
        let (width, height) = if corner[1] < 0 { (8, 10) } else { (10, 8) };
        run(&mut s, "solid.box", json!({"corner": corner, "length": 6, "width": width, "height": height, "operation": "cut", "body": "B"}));
    }
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let mut pick = json!({"face": [2, 0, 2], "body": "B", "from": {"edge": [2, 0, 0]}, "distance": 8});
    let drawn = |s: &Session| by_length(&s.doc.sketch(s.active_sketch.unwrap()).unwrap().wires);
    run(&mut s, "surface.offset_curve", pick.clone());
    let made = drawn(&s);
    assert!(matches!(&made[..], [(400, _), (1000, _)]), "{made:?}");
    pick["face"] = json!([2, 2, 0]);
    pick["link"] = json!("j1");
    let r = run(&mut s, "surface.offset_curve", pick);
    assert!(wire_points(&s, &r, 4).iter().flatten().all(|p| (p.y - 8.0).abs() < 1e-3 && p.z.abs() < 1e-3), "{r}");
    assert_eq!(drawn(&s), made);
}

/// So they do when the face is turned over before the sketch. A sheet 20 by 10 with a hole R2 about
/// (8, 4): its bottom edge offset by 4 is two curves, x from 0 to 6 and from 10 to 20, with the
/// sheet turned over and, that suppressed, not.
#[test]
fn an_offset_curves_ids_stay_when_its_face_is_turned_over() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "W"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "H", "offset": -10}));
    run(&mut s, "sketch.circle.center", json!({"center": [8, -4], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "H", "curves": ["c1"], "distance": 20, "body_name": "T"}));
    run(&mut s, "surface.trim", json!({"body": "W", "with": "T", "keep": [15, 0, 2], "keep_with": [8, -5, 6]}));
    run(&mut s, "surface.reverse_normal", json!({"body": "W"}));
    let turned = s.doc.features.last().unwrap().name.clone();
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    run(&mut s, "surface.offset_curve", json!({"face": [1, 0, 1], "body": "W", "from": {"edge": [1, 0, 0]}, "distance": 4}));
    run(&mut s, "sketch.finish", json!({}));
    let made = by_length(&sketch_wires(&s, "C"));
    assert!(matches!(&made[..], [(600, _), (1000, _)]), "{made:?}");
    for suppressed in [true, false] {
        run(&mut s, "timeline.suppress", json!({"feature": turned, "suppressed": suppressed}));
        assert_eq!(by_length(&sketch_wires(&s, "C")), made);
        assert_eq!(sketch_warning(&s, "C"), "");
    }
}

/// A curve of a piece the source runs on along keeps its own id while that piece is there (#34046).
/// Made with the notch from x = 8 to 20, the second curve is the corner's and the right side's
/// alone, `Two` 2 (5 π + 20). With the notch from x = 4 the front's own is 4 long, `One` 2 · 4, and
/// `Two` is what it was. With the notch from 4 to 12 the front's offset runs on into the corner's
/// again, one curve that is the front's: it isn't the second curve, so `Two` has lost its curves.
#[test]
fn an_offset_curve_past_the_picked_edge_keeps_its_id_with_its_piece() {
    let mut s = crate::session();
    notched_front(&mut s, 8, 20);
    let on = 2.0 * (20.0 + 5.0 * std::f64::consts::PI);
    assert!((area(&mut s, "Two") - on).abs() < 1e-2, "{}", area(&mut s, "Two"));
    change(&mut s, "n0", 4);
    assert!((area(&mut s, "One") - 8.0).abs() < 1e-2, "{}", area(&mut s, "One"));
    assert!((area(&mut s, "Two") - on).abs() < 1e-2, "{}", area(&mut s, "Two"));
    change(&mut s, "n1", 12);
    assert!((area(&mut s, "One") - 8.0).abs() < 1e-2, "{}", area(&mut s, "One"));
    assert!(!has_body(&mut s, "Two"), "{}", area(&mut s, "Two"));
}

/// An offset curve edited to start from another edge of the same chain keeps the ids of the curves
/// it still gives. With the notch from x = 8 to 20 the front's offset at z = 8 is w1, 8 long, and
/// the corner's and the side's w2, 5 π + 20 long, with a 3D point held to its end. Picked on the
/// side's bottom edge instead, the same two curves are made, the side's first: it is still w2, with
/// its constraint, and the front's still w1, so both lofts are as they were, 2 · 8 and
/// 2 (20 + 5 π). At z = 7 from there the curves are those pieces' still.
#[test]
fn an_offset_curve_picked_anew_along_its_chain_keeps_its_curves_ids() {
    let mut s = crate::session();
    notched_front(&mut s, 8, 20);
    let on = 20.0 + 5.0 * std::f64::consts::PI;
    run(&mut s, "sketch.edit", json!({"sketch": "C"}));
    let q = run(&mut s, "sketch.point3d", json!({"point": [35, 30, 8]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": "w2.end", "b": q}));
    let held = |s: &Session| {
        let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        sk.wire_constraints.iter().filter(|c| c.kind.wires().contains(&"w2")).count()
    };
    assert_eq!(held(&s), 1);
    let long = |s: &Session, r: &Value| -> Vec<f64> { wire_points(s, r, 400).iter().map(|p| length(p)).collect() };
    let mut pick = json!({"face": [30, 20, 2], "body": "B", "from": {"edge": [30, 20, 0]}, "distance": 8, "tolerance": 1e-4, "link": "j1"});
    let r = run(&mut s, "surface.offset_curve", pick.clone());
    assert_eq!(r["wires"], json!(["w2", "w1"]), "{r}");
    assert_eq!(held(&s), 1);
    let all = long(&s, &r);
    assert!((all.iter().sum::<f64>() - on - 8.0).abs() < 1e-2, "{all:?}");
    assert!((all.last().unwrap() - 8.0).abs() < 1e-2, "the front's curve is w1: {all:?}");
    pick["distance"] = json!(7);
    assert_eq!(run(&mut s, "surface.offset_curve", pick.clone())["wires"], json!(["w2", "w1"]));
    pick["distance"] = json!(8);
    assert_eq!(run(&mut s, "surface.offset_curve", pick)["wires"], json!(["w2", "w1"]));
    run(&mut s, "sketch.finish", json!({}));
    assert!((area(&mut s, "One") - 16.0).abs() < 1e-2, "{}", area(&mut s, "One"));
    assert!((area(&mut s, "Two") - 2.0 * on).abs() < 1e-2, "{}", area(&mut s, "Two"));
}

/// An edit names the curves that went with a change of the model since the sketch was stored, not only
/// those that go with the edit. The front's offsets of [`notched_front`] are x from 0 to 8 (w1, w3) and
/// from 12 on (w2, w4). With the notch widened to the front's left end the first of each is gone, which
/// the sketch says. At 7 instead of 8 the first offset is the curve from 12 on, w2, and the edit says
/// that w1 is gone; at 7.5 it has w2 as before and says nothing.
#[test]
fn an_edit_of_an_offset_curve_names_those_the_model_has_lost_since() {
    let mut s = crate::session();
    notched_front(&mut s, 8, 12);
    change(&mut s, "n0", -1);
    let said = sketch_warning(&s, "C");
    assert!(said.contains("no longer gives the 3D curve w1") && said.contains("no longer gives the 3D curve w3"), "{said}");
    run(&mut s, "sketch.edit", json!({"sketch": "C"}));
    let at =
        |distance: f64| json!({"face": [2, 0, 2], "body": "B", "from": {"edge": [2, 0, 0]}, "distance": distance, "tolerance": 1e-4, "link": "j1"});
    let r = run(&mut s, "surface.offset_curve", at(7.0));
    assert_eq!(r["wires"], json!(["w2"]), "{r}");
    let said = r["warnings"].as_array().unwrap();
    assert!(said.len() == 1 && said[0].as_str().unwrap().ends_with("no longer gives the 3D curve w1"), "{r}");
    let r = run(&mut s, "surface.offset_curve", at(7.5));
    assert_eq!(r["wires"], json!(["w2"]), "{r}");
    assert!(r.get("warnings").is_none(), "{r}");
}

/// A 3D blend made on an offset curve follows it. The front's offset of [`notched_front`] at z = 8 from
/// x = 0 to 8 is w1, and a line comes down to A = (14, -9, 26). The G1 blend from the line's end to w1's
/// at B = (8, 0, 8) is the cubic whose inner control points are a third of |AB| = √(6² + 9² + 18²) = 21
/// from the ends: 7 below A and 7 along +x from B.
/// - With the notch from x = 5, B = (5, 0, 8) and |AB| = √(9² + 9² + 18²) = √486.
/// - With nothing left of w1 the Coincident that holds the blend to it has nothing to hold to: the
///   sketch fails, nothing is built on it, and it says that w1 is gone and that the blend no longer
///   follows. Back at 8 it follows again and nothing is said.
/// - An edit of the offset while w1 is gone gives up its id: it says so of the blend too, which no
///   longer names a curve that is not there, and the sketch builds again with the blend as it was at 8.
/// - Without the Coincident the sketch builds with w1 gone, the blend as it was, and warns of the same.
#[test]
fn a_3d_blend_follows_the_offset_curve_it_is_made_on_or_says_it_does_not() {
    let mut s = crate::session();
    notched_front(&mut s, 8, 12);
    let near = |p: Vec3, q: Vec3| (p - q).len() < 1e-3;
    let wire = |s: &Session, id: &str| sketch_wires(s, "C").into_iter().find(|w| w.id == id).unwrap();
    let first = wire(&s, "w1");
    let end = if near(*first.pts.last().unwrap(), Vec3::new(8.0, 0.0, 8.0)) { "w1.end" } else { "w1.start" };
    run(&mut s, "sketch.edit", json!({"sketch": "C"}));
    let line = run(&mut s, "sketch.line3d", json!({"points": [[14, -9, 36], [14, -9, 26]]}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.blend_curve3d", json!({"a": format!("{line}.end"), "b": end, "continuity": "g1"}));
    let blend = r["curves"][0].as_str().unwrap().to_string();
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let held: Vec<String> = sk.wire_constraints.iter().filter(|c| c.kind.wires().contains(&"w1")).map(|c| c.id.clone()).collect();
    assert_eq!(held.len(), 1, "{r}");
    run(&mut s, "sketch.finish", json!({}));
    let made_at = |s: &Session, x: f64| {
        let reach = ((14.0 - x) * (14.0 - x) + 81.0 + 324.0).sqrt() / 3.0;
        let want = [[14.0, -9.0, 26.0], [14.0, -9.0, 26.0 - reach], [x + reach, 0.0, 8.0], [x, 0.0, 8.0]];
        let fit = wire(s, &blend).fit;
        assert_eq!(fit.len(), 4, "{fit:?}");
        assert!(fit.iter().zip(want).all(|(p, [x, y, z])| near(*p, Vec3::new(x, y, z))), "{fit:?} {want:?}");
    };
    made_at(&s, 8.0);
    assert_eq!(sketch_warning(&s, "C"), "");
    change(&mut s, "n0", 5);
    made_at(&s, 5.0);
    assert_eq!(sketch_warning(&s, "C"), "");
    change(&mut s, "n0", 8);
    made_at(&s, 8.0);
    let left = format!("no longer gives the 3D curve w1; the 3D blend {blend} no longer follows its curves");
    let id = s.doc.find_feature("C").unwrap().id;
    change(&mut s, "n0", -1);
    let said = s.model.result(id).unwrap().error.clone().expect("the sketch fails");
    assert!(said.contains(&format!("{}: `w1` has no 3D point", held[0])) && said.contains(&left), "{said}");
    assert!(s.model.state().sketch(id).is_none());
    change(&mut s, "n0", 8);
    made_at(&s, 8.0);
    assert_eq!(sketch_warning(&s, "C"), "");

    let mut free = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut free, "sketch.edit", json!({"sketch": "C"}));
    run(&mut free, "sketch.delete", json!({"entities": held}));
    run(&mut free, "sketch.finish", json!({}));
    change(&mut free, "n0", -1);
    let said = sketch_warning(&free, "C");
    assert!(said.contains(&left), "{said}");
    made_at(&free, 8.0);

    change(&mut s, "n0", -1);
    run(&mut s, "sketch.edit", json!({"sketch": "C"}));
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [2, 0, 2], "body": "B", "from": {"edge": [2, 0, 0]}, "distance": 7, "tolerance": 1e-4, "link": "j1"}),
    );
    assert_eq!(r["wires"], json!(["w2"]), "{r}");
    let said = r["warnings"].as_array().unwrap();
    assert!(said.iter().any(|w| w.as_str().unwrap().ends_with(&left)), "{r}");
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let kept = &sk.wires[sk.wire_index(&blend).unwrap()];
    assert_eq!(kept.blend, None, "{r}");
    assert!(sk.wire_constraints.iter().all(|c| !c.kind.wires().contains(&"w1")), "{r}");
    run(&mut s, "sketch.finish", json!({}));
    made_at(&s, 8.0);
}

/// A frozen offset curve edited after the model has changed gives each id only to the curve that lies
/// where that id's lay. A solid 20 tall, its front from x = 0 to 60 smooth with the quarter circle R10
/// at its right and the side beyond, y from 10 to 30, has notches through the front down to z = 5 from
/// `a0` to 12 and from 30 to 34. The front's bottom edge offset by 8 and by 10 is three curves each: x
/// from 0 to 8, from 12 to 30, and from 34 on round the corner to the side's end, 26 + 5 π + 20 long.
/// Lofts 2 high between them: `One` 2 · 8, `Two` 2 · 18, `Three` 2 (46 + 5 π).
/// - Both links frozen, the first notch is widened to the front's left end and a third one cut from 44
///   to 48. The front has three curves again, 12 to 30, 34 to 44 and 48 on: the first is gone and there
///   is a new one further on. The lofts stay.
/// - Each link is then picked on the side's edge: `Two` is still 2 · 18 (by the curves' places in the
///   list it was 2 · 10), `Three` the longer part of what it was, 2 (12 + 5 π + 20), and the curve of
///   `One` is gone, which the edit says and `One` fails for.
/// - Picked on the front again but not at the same point, or at the same with another distance, the
///   same.
#[test]
fn a_frozen_offset_curve_picked_anew_after_a_change_gives_no_id_to_another_curve() {
    let round = 5.0 * std::f64::consts::PI;
    let side = json!({"face": [70, 20, 2], "from": {"edge": [70, 20, 0]}});
    let front = json!({"face": [21, 0, 2], "from": {"edge": [21, 0, 0]}});
    let same = json!({"face": [20, 0, 2], "from": {"edge": [20, 0, 0]}});
    for (pick, distances) in [(&side, [8, 10]), (&front, [8, 10]), (&same, [7, 9])] {
        let mut s = crate::session();
        let s = &mut s;
        for (name, value) in [("a0", 8), ("c0", 200)] {
            run(s, "parameters.add", json!({"name": name, "expression": value}));
        }
        run(s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [60, 0]]}));
        run(s, "sketch.arc.center_point", json!({"center": [60, 10], "start": [60, 0], "end": [70, 10]}));
        run(s, "sketch.line", json!({"points": [[70, 10], [70, 30], [0, 30], [0, 0]]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "P", "distance": 20, "body_name": "B"}));
        for (x, length) in [(json!("a0"), json!("12 - a0")), (json!(30), json!(4)), (json!("c0"), json!(4))] {
            run(s, "solid.box", json!({"corner": [x, -5, 5], "length": length, "width": 10, "height": 20, "operation": "cut", "body": "B"}));
        }
        run(s, "sketch.create3d", json!({"name": "C"}));
        let offset = |s: &mut Session, pick: &Value, distance: i32, link: Option<&str>| {
            let mut params = json!({"face": pick["face"], "from": pick["from"], "body": "B", "distance": distance, "tolerance": 1e-4});
            if let Some(link) = link {
                params["link"] = json!(link);
            }
            run(s, "surface.offset_curve", params)
        };
        for distance in [8, 10] {
            assert_eq!(offset(s, &same, distance, None)["wires"].as_array().map(Vec::len), Some(3));
        }
        run(s, "sketch.finish", json!({}));
        for (name, wires) in [("One", ["w1", "w4"]), ("Two", ["w2", "w5"]), ("Three", ["w3", "w6"])] {
            let sections: Vec<Value> = wires.iter().map(|w| json!({"sketch": "C", "curves": [w]})).collect();
            run(s, "surface.loft", json!({"sections": sections, "body_name": name}));
        }
        let areas = |s: &mut Session, all: [(&str, f64); 3]| {
            for (name, expected) in all {
                assert_eq!(has_body(s, name), expected > 0.0, "{name} {pick}");
                if expected > 0.0 {
                    assert!((area(s, name) - expected).abs() < 1e-2, "{name} {pick}: {}", area(s, name));
                }
            }
        };
        let made = [("One", 16.0), ("Two", 36.0), ("Three", 2.0 * (46.0 + round))];
        areas(s, made);
        run(s, "sketch.freeze_link", json!({"sketch": "C", "links": ["j1", "j2"]}));
        change(s, "a0", -1);
        change(s, "c0", 44);
        areas(s, made);
        run(s, "sketch.edit", json!({"sketch": "C"}));
        for (link, distance, gone) in [("j1", distances[0], "w1"), ("j2", distances[1], "w4")] {
            let r = offset(s, pick, distance, Some(link));
            assert_eq!(r["wires"].as_array().map(Vec::len), Some(3), "{r}");
            let said = r["warnings"].as_array().unwrap();
            assert!(said.iter().any(|w| w.as_str().unwrap().ends_with(&format!("no longer gives the 3D curve {gone}"))), "{r}");
        }
        run(s, "sketch.finish", json!({}));
        areas(s, [("One", 0.0), ("Two", 36.0), ("Three", 2.0 * (32.0 + round))]);
    }
}

/// An offset curve that a change of the model has cut away keeps its id when an edit of the distance
/// has it there again. The solid of [`notched_front`] with its notch from x = 8 to 12 down to z = 1, and
/// a second cut down to z = 5 from x = `a0` to 9. Offset by 8 and by 10 the front's edge gives x from 0 to
/// 7 (w1, w3) and from 12 on (w2, w4), so `One` is 2 · 7 and `Two` 2 (28 + 5 π).
/// - With the second cut from x = -1 on, nothing is left of the first curves there: `One` has lost them,
///   or, with the links frozen, stays as it was.
/// - By 4, or by 3, the one edited passes below that cut and its first curve is there again, from 0 to
///   8. It is w1, or w3, and nothing is said to be gone. `Two` is 6, or 5, high now, and so is the
///   frozen `One`, between that curve and the other link's, 7 long.
///
/// Each link is edited in a design of its own: an edit stores the whole sketch as the model has it, and
/// with it what the other link has lost.
#[test]
fn an_offset_curve_that_is_there_again_at_another_distance_keeps_its_id() {
    let on = 28.0 + 5.0 * std::f64::consts::PI;
    let edits = [("j1", 4, ["w1", "w2"], 6.0), ("j2", 3, ["w3", "w4"], 5.0)];
    for (frozen, (link, distance, wires, high)) in [false, true].into_iter().flat_map(|frozen| edits.map(|edit| (frozen, edit))) {
        let mut s = crate::session();
        let s = &mut s;
        run(s, "parameters.add", json!({"name": "a0", "expression": 7}));
        run(s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
        let a = arc();
        run(s, a["command"].as_str().unwrap(), a["params"].clone());
        run(s, "sketch.line", json!({"points": [[30, 10], [30, 30], [0, 30], [0, 0]]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "P", "distance": 20, "body_name": "B"}));
        for (x, length, z) in [(json!(8), json!(4), 1), (json!("a0"), json!("9 - a0"), 5)] {
            run(s, "solid.box", json!({"corner": [x, -5, z], "length": length, "width": 10, "height": 20, "operation": "cut", "body": "B"}));
        }
        run(s, "sketch.create3d", json!({"name": "C"}));
        let at = |distance: i32| json!({"face": [2, 0, 2], "body": "B", "from": {"edge": [2, 0, 0]}, "distance": distance, "tolerance": 1e-4});
        for (distance, wires) in [(8, ["w1", "w2"]), (10, ["w3", "w4"])] {
            let r = run(s, "surface.offset_curve", at(distance));
            assert_eq!(r["wires"], json!(wires), "{r}");
        }
        run(s, "sketch.finish", json!({}));
        for (name, wires) in [("One", ["w1", "w3"]), ("Two", ["w2", "w4"])] {
            let sections: Vec<Value> = wires.iter().map(|w| json!({"sketch": "C", "curves": [w]})).collect();
            run(s, "surface.loft", json!({"sections": sections, "body_name": name}));
        }
        let is = |s: &mut Session, name: &str, expected: f64| assert!((area(s, name) - expected).abs() < 1e-2, "{frozen} {name}: {}", area(s, name));
        is(s, "One", 14.0);
        is(s, "Two", 2.0 * on);
        if frozen {
            run(s, "sketch.freeze_link", json!({"sketch": "C", "links": ["j1", "j2"]}));
        }
        change(s, "a0", -1);
        assert_eq!(has_body(s, "One"), frozen);
        is(s, "Two", 2.0 * on);
        run(s, "sketch.edit", json!({"sketch": "C"}));
        let mut edit = at(distance);
        edit["link"] = json!(link);
        let r = run(s, "surface.offset_curve", edit);
        assert_eq!(r["wires"], json!(wires), "{frozen} {r}");
        assert!(r.get("warnings").is_none(), "{frozen} {r}");
        run(s, "sketch.finish", json!({}));
        is(s, "Two", high * on);
        if frozen {
            is(s, "One", high * (8.0 + 7.0) / 2.0);
        }
    }
}

/// An offset of a drawn line picked on another of the faces it lies on, at another distance, tells its
/// curves by where along the line they are. Two sheets joined at x = 20 to one of 60 by 20, the right
/// one with notches from the top down to y = 6 from x = 28 to 32 and from 40 to 44, and its top at
/// y = 9 between them. The line y = 2 from x = 5 to 55 offset by 5 on the left sheet is three curves,
/// x from 5 to 28, 32 to 40 and 44 to 55, the last two on the right sheet alone. Picked there, by 8, the
/// one between the notches is off the sheet: the last keeps its own id, not that one's.
#[test]
fn an_offset_of_a_drawn_line_picked_on_another_face_keeps_the_ids_of_the_curves_left() {
    let mut s = crate::session();
    let right = json!([[20, 0], [60, 0], [60, 20], [44, 20], [44, 6], [40, 6], [40, 9], [32, 9], [32, 6], [28, 6], [28, 20], [20, 20]]);
    for (name, points) in [("A", json!([[0, 0], [20, 0], [20, 20], [0, 20]])), ("D", right)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": format!("S{name}")}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": format!("S{name}"), "body_name": name}));
    }
    run(&mut s, "surface.stitch", json!({"bodies": ["A", "D"], "body_name": "W"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 2], [55, 2]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    // each curve's id by the x it runs from and to
    let at = |s: &Session| {
        let wires = &s.doc.sketch(s.active_sketch.unwrap()).unwrap().wires;
        let mut all: Vec<_> = wires
            .iter()
            .map(|w| {
                let (a, b) = (w.pts[0].x, w.pts[w.pts.len() - 1].x);
                ([a.min(b).round() as i64, a.max(b).round() as i64], w.id.clone())
            })
            .collect();
        all.sort();
        all
    };
    let from = json!({"sketch": "L", "curve": "l1"});
    run(&mut s, "surface.offset_curve", json!({"face": [10, 10, 0], "body": "W", "from": from, "distance": 5}));
    let made = at(&s);
    assert_eq!(made.iter().map(|(x, _)| *x).collect::<Vec<_>>(), [[5, 28], [32, 40], [44, 55]]);
    let r = run(&mut s, "surface.offset_curve", json!({"face": [50, 15, 0], "body": "W", "from": from, "distance": 8, "link": "j1"}));
    assert_eq!(at(&s), [made[0].clone(), made[2].clone()], "{r}");
}

/// Two curves of an offset that are both still made after another pick on the same chain keep their
/// own ids where each runs over several pieces of it, whichever of them its name says. The solid of
/// [`notched_front`] with its notch elsewhere, offset by 8:
/// - through the side from y = 14 to 18, picked on the side, then on the front: one curve is the
///   front, the corner and the side up to the notch, 20 + 5 π + 4 = 39.708, the other the rest of
///   the side, 12;
/// - through the corner from x = 24 to 27, picked on the front, then on the side: one is the front
///   and the corner up to the notch, 20 + 10 asin 0.4 = 24.115, the other the rest of the corner
///   and the side, 10 acos 0.7 + 20 = 27.954.
#[test]
fn an_offset_curve_picked_anew_keeps_the_ids_of_curves_over_several_pieces() {
    let front = json!({"face": [2, 0, 2], "from": {"edge": [2, 0, 0]}});
    let side = json!({"face": [30, 20, 2], "from": {"edge": [30, 20, 0]}});
    for (corner, size, first, then, lengths) in
        [([25, 14, 5], [10, 4], &side, &front, [12.0, 39.708]), ([24, -5, 5], [3, 10], &front, &side, [24.115, 27.954])]
    {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
        let a = arc();
        run(&mut s, a["command"].as_str().unwrap(), a["params"].clone());
        run(&mut s, "sketch.line", json!({"points": [[30, 10], [30, 30], [0, 30], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": 20, "body_name": "B"}));
        run(&mut s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": 20, "operation": "cut", "body": "B"}));
        run(&mut s, "sketch.create3d", json!({"name": "C"}));
        // each curve's length and id, the shorter first
        let mut offset = |pick: &Value, link: Option<&str>| {
            let mut params = json!({"face": pick["face"], "from": pick["from"], "body": "B", "distance": 8, "tolerance": 1e-4});
            if let Some(link) = link {
                params["link"] = json!(link);
            }
            let r = run(&mut s, "surface.offset_curve", params);
            let mut curves: Vec<(f64, String)> = r["wires"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| (wire_points(&s, &json!({"wires": [id]}), 400).iter().map(|p| length(p)).sum(), id.as_str().unwrap().to_string()))
                .collect();
            curves.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!(curves.len(), 2, "{r}");
            for ((long, _), expected) in curves.iter().zip(lengths) {
                assert!((long - expected).abs() < 1e-2, "{curves:?}");
            }
            curves.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
        };
        let made = offset(first, None);
        assert_eq!(offset(then, Some("j1")), made, "notch at {corner:?}");
    }
}

/// A distance that follows a parameter keeps its curves' ids as pieces come and go, by either measure
/// (a plane and rulings of a cylinder: a straight distance up them is the distance along them). On
/// [`notched_front`]'s solid, notched from x = 8 to 12 down to z = 5, the front's bottom edge offset
/// by D:
/// - At D = 8 it is two curves, 8 long and 8 + 5 π + 20 long.
/// - At D = 4, below the notch, it is one, 40 + 5 π long: the first curve still, and the sketch names
///   the second, which is gone.
/// - At D = 25, over the top at 20, there is none: the link is lost and keeps both curves as made.
/// - At D = 0 the sketch says the distance has to be more than 0.
/// - Back at 8 all is as it was, with the second curve's id.
#[test]
fn an_offset_curves_ids_hold_as_its_distances_parameter_changes() {
    let round = 5.0 * std::f64::consts::PI;
    for measure in ["surface", "straight"] {
        let mut s = crate::session();
        notched_front(&mut s, 8, 12);
        run(&mut s, "parameters.add", json!({"name": "D", "expression": 8}));
        run(&mut s, "sketch.create3d", json!({"name": "E"}));
        let r = run(
            &mut s,
            "surface.offset_curve",
            json!({"face": [2, 0, 2], "body": "B", "from": {"edge": [2, 0, 0]}, "distance": "D", "measure": measure, "tolerance": 1e-4}),
        );
        run(&mut s, "sketch.finish", json!({}));
        let link = r["link"].as_str().unwrap();
        let ids: Vec<&str> = r["wires"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(ids.len(), 2, "{measure}: {r}");
        let error = |s: &Session| s.model.results.iter().find(|r| r.name == "E").unwrap().error.clone();
        let holds = |s: &Session, want: &[&str], long: f64| {
            let wires = sketch_wires(s, "E");
            assert_eq!(wires.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), want, "{measure}");
            let now = link_length(&wires, link);
            assert!((now - long).abs() < 1e-2, "{measure}: {now} against {long}");
        };
        holds(&s, &ids, 36.0 + round);
        assert_eq!(sketch_warning(&s, "E"), "");

        change(&mut s, "D", 4);
        holds(&s, &ids[..1], 40.0 + round);
        let said = sketch_warning(&s, "E");
        assert!(said.contains(&format!("no longer gives the 3D curve {}", ids[1])), "{measure}: {said}");

        change(&mut s, "D", 25);
        holds(&s, &ids, 36.0 + round);
        let said = sketch_warning(&s, "E");
        assert!(said.contains("runs off the face everywhere"), "{measure}: {said}");

        change(&mut s, "D", 0);
        assert!(error(&s).is_some_and(|e| e.contains("offset curve distance") && e.contains("more than 0")), "{measure}: {:?}", error(&s));

        change(&mut s, "D", 8);
        assert_eq!(error(&s), None);
        holds(&s, &ids, 36.0 + round);
        assert_eq!(sketch_warning(&s, "E"), "");
    }
}

/// A straight distance that a parameter takes past what the face reaches loses the link, which keeps
/// its curve, and gives it back under its id when the distance is in reach again. On three quarters
/// of a cylinder R10, 30 high, the ruling (10, 0) offset 12 in a straight line is the ruling with
/// sin(φ / 2) = 12 / 20 = 0.6: x = 10 (1 - 2 · 0.36) = 2.8, y = 10 · 2 · 0.6 · 0.8 = 9.6. At 25 no
/// point is that far (2 R = 20). At 16, sin(φ / 2) = 0.8: x = -2.8, y = 9.6.
#[test]
fn a_straight_distance_out_of_reach_and_back_keeps_its_curve() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": 12}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [0, -10], "through": [-10, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 30, "body_name": "Most"}));
    run(&mut s, "sketch.create3d", json!({"name": "C"}));
    let id = s.active_sketch.unwrap();
    let r = run(
        &mut s,
        "surface.offset_curve",
        json!({"face": [-10, 0, 15], "body": "Most", "from": {"edge": [10, 0, 15]}, "distance": "D", "measure": "straight"}),
    );
    run(&mut s, "sketch.finish", json!({}));
    let on = |s: &Session, x: f64, lost: bool| {
        assert_eq!(json!(sketch_wires(s, "C").iter().map(|w| w.id.clone()).collect::<Vec<_>>()), r["wires"]);
        assert_eq!(lost_links(s), [lost]);
        let points = sketch_wire_points(s, id, 8);
        assert!(points[0].iter().all(|p| (p.x - x).abs() < 1e-3 && (p.y - 9.6).abs() < 1e-3), "{points:?}");
    };
    on(&s, 2.8, false);
    change(&mut s, "D", 25);
    on(&s, 2.8, true);
    assert!(sketch_warning(&s, "C").contains("turns back"), "{}", sketch_warning(&s, "C"));
    change(&mut s, "D", 16);
    on(&s, -2.8, false);
    assert_eq!(sketch_warning(&s, "C"), "");
}
