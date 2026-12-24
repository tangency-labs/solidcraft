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

/// How far a fitted offset's points may lie from the true offset at the tolerance `t`: `t` where the
/// kernel measures it (the middle of each span), up to twice that allowed beside the middles.
fn fit_bound(t: f64) -> f64 {
    2.0 * t
}

/// #37082: at the default tolerance (0.01) the offset of a cylinder's rim is one whole circle. The
/// fit bulges off the side between its stations by less than the tolerance, but by more than a
/// millionth of the body's size, and was cut at every bulge (14 pieces).
#[test]
fn offset_curve_up_a_cylinder_at_the_default_tolerance_is_one_circle() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 100, "body_name": "Cyl"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Off"}));
    let r = run(&mut s, "surface.offset_curve", json!({"face": [-40, 0, 50], "body": "Cyl", "from": {"edge": [-40, 0, 0]}, "distance": 10}));
    assert_eq!(r["clipped"], false, "{r}");
    assert!(r["deviation"].as_f64().unwrap() <= 0.01, "{r}");
    let pieces = wire_points(&s, &r, 2000);
    assert_eq!(pieces.len(), 1, "{r}");
    let bound = fit_bound(0.01);
    assert!(pieces[0].iter().all(|p| (p.z - 10.0).abs() < 1e-6 && (p.x.det_hypot(p.y) - 40.0).abs() <= bound));
    // 2π · 40 = 251.327, to 2π times the most the radius is off.
    let total = length(&pieces[0]);
    assert!((total - std::f64::consts::TAU * 40.0).abs() <= std::f64::consts::TAU * bound, "{total}");
}

/// #37082, an offset of an offset: the cylinder's rim offset 10 and that curve offset 10 again on the
/// same side is the circle at z = 20, though the first offset bulges off the side within its
/// tolerance. A circle 0.05 off the side (radius 40.05) is still not on the face, whatever the
/// tolerance asked.
#[test]
fn offset_curve_of_an_offset_curve_on_a_cylinder_is_the_circle_twice_as_far() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 100, "body_name": "Cyl"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Wide"}));
    let wide = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 40.05}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "First"}));
    let r = run(&mut s, "surface.offset_curve", json!({"face": [-40, 0, 50], "body": "Cyl", "from": {"edge": [-40, 0, 0]}, "distance": 10}));
    let first = r["wires"][0].as_str().unwrap().to_string();
    // The case is a source farther off the side than the face's own reading, a millionth of the
    // body's size (1.5e-4).
    let off = wire_points(&s, &r, 2000).iter().flatten().map(|p| (p.x.det_hypot(p.y) - 40.0).abs()).fold(0.0, f64::max);
    assert!(off > 2e-4, "{off}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Second"}));
    let call = |sketch: &str, curve: &str, tolerance: f64| {
        let from = json!({"sketch": sketch, "curve": curve});
        json!({"face": [-40, 0, 50], "body": "Cyl", "from": from, "distance": 10, "tolerance": tolerance})
    };
    let r = run(&mut s, "surface.offset_curve", call("First", &first, 0.01));
    assert_eq!(r["clipped"], false, "{r}");
    let pieces = wire_points(&s, &r, 2000);
    assert_eq!(pieces.len(), 1, "{r}");
    let bound = fit_bound(0.01);
    assert!(pieces[0].iter().all(|p| (p.z - 20.0).abs() < 1e-5 && (p.x.det_hypot(p.y) - 40.0).abs() <= bound));
    let total = length(&pieces[0]);
    assert!((total - std::f64::consts::TAU * 40.0).abs() <= std::f64::consts::TAU * bound, "{total}");
    for tolerance in [0.01, 0.1] {
        let e = s.execute("surface.offset_curve", &call("Wide", &wide, tolerance)).unwrap_err().to_string();
        assert!(e.contains("not on the face"), "{e}");
    }
}

/// #37082, a source inside the face: a circle of radius 15 projected along x onto the side of a
/// cylinder of radius 40, offset 10 outward, is one closed curve at every tolerance. Unrolled
/// (s = 40 · the angle about the axis, z), each point is 10 from the nearest point of the circle's
/// image, (40 asin(15 cos t / 40), 50 + 15 sin t).
#[test]
fn offset_curve_of_a_circle_on_a_cylinders_side_is_one_closed_curve() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 100, "body_name": "Cyl"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "L"}));
    let circle = run(&mut s, "sketch.circle.center", json!({"center": [0, 50], "radius": 15}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    let on_side = run(
        &mut s,
        "sketch.project_to_surface",
        json!({"curves": [{"sketch": "L", "curve": circle}], "face": [-40, 0, 50], "body": "Cyl", "direction": "curve"}),
    )["links"][0]["wires"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Off"}));
    let image: Vec<[f64; 2]> = (0..4000)
        .map(|k| std::f64::consts::TAU * f64::from(k) / 4000.0)
        .map(|t| [40.0 * (15.0 * t.det_cos() / 40.0).det_asin(), 50.0 + 15.0 * t.det_sin()])
        .collect();
    for tolerance in [0.01, 0.005, 0.002] {
        // The face point 40 · atan2(31.333, 24.864) = 36 round the side: outside the circle.
        let from = json!({"sketch": "P", "curve": on_side});
        let call = json!({"face": [-24.864399, 31.333076, 50], "body": "Cyl", "from": from, "distance": 10, "tolerance": tolerance});
        let r = run(&mut s, "surface.offset_curve", call);
        assert_eq!(r["clipped"], false, "{r}");
        let pieces = wire_points(&s, &r, 400);
        assert_eq!(pieces.len(), 1, "{r}");
        let (first, last) = (pieces[0][0], pieces[0][400]);
        assert!(first.dist(last) <= fit_bound(tolerance), "{first:?} {last:?}");
        for p in &pieces[0] {
            assert!((p.x.det_hypot(p.y) - 40.0).abs() <= fit_bound(tolerance), "{p:?}");
            let at = 40.0 * p.y.det_atan2(-p.x);
            let near = image.iter().map(|q| (q[0] - at).det_hypot(q[1] - p.z)).fold(f64::INFINITY, f64::min);
            // The projected source is within a few millionths of the body's size (151) of its own.
            assert!((near - 10.0).abs() <= fit_bound(tolerance) + 1e-3, "{near} at {p:?}");
        }
    }
}

/// #37082: an offset that does leave a curved face is still cut at the face's edge, not past it by
/// the fit's tolerance. The cylinder of radius 40 with x > 20 cut away above z = 5: its rim offset
/// 10 up the side is the arc at z = 10 between the cut's two edges, at x = 20 = -40 cos a for the
/// angle a from -x, so a from -120° to 120°, 40 · 4π/3 = 167.552 long.
#[test]
fn offset_curve_that_leaves_a_curved_face_is_cut_at_the_faces_edge() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 40, "height": 100, "body_name": "Cyl"}));
    run(&mut s, "solid.box", json!({"corner": [20, -50, 5], "length": 40, "width": 100, "height": 100, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Off"}));
    let r = run(&mut s, "surface.offset_curve", json!({"face": [-40, 0, 50], "body": "Cyl", "from": {"edge": [-40, 0, 0]}, "distance": 10}));
    assert_eq!(r["clipped"], true, "{r}");
    let pieces = wire_points(&s, &r, 2000);
    // One arc, or two where the rim's own start lies on it.
    assert!(pieces.len() <= 2, "{r}");
    // Its ends on the two edges, along the side, to the boundary's own width (a millionth of the
    // body's size, 1.4e-4), well under the tolerance.
    let third = std::f64::consts::TAU / 3.0;
    let angles = || pieces.iter().flatten().map(|p| p.y.det_atan2(-p.x));
    let (lo, hi) = (angles().fold(f64::INFINITY, f64::min), angles().fold(f64::NEG_INFINITY, f64::max));
    assert!((lo + third).abs() * 40.0 < 1e-3 && (hi - third).abs() * 40.0 < 1e-3, "{lo} {hi}");
    let total: f64 = pieces.iter().map(|p| length(p)).sum();
    assert!((total - 80.0 * third).abs() <= 2.0 * third * fit_bound(0.01) + 2e-3, "{total}");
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
