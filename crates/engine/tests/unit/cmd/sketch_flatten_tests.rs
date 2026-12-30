//! `sketch.flatten_surface`: faces laid flat into a sketch, checked against sizes known by hand. The
//! flat's area is read from the body its outline extrudes 1 mm to.

use std::f64::consts::PI;

use cad_geom::det::DetMath;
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

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("sketch.flatten_surface", &p) {
        Ok(v) => panic!("{p} was taken: {v}"),
        Err(e) => e.to_string(),
    }
}

/// The face laid flat in a new XY sketch, that sketch finished: the reply, and the volume of the
/// 1 mm sheet cut from it (the flat's area in mm2).
fn flat_area(s: &mut Session, p: Value) -> (Value, f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    let r = run(s, "sketch.flatten_surface", p);
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Flat", "distance": "1 mm", "operation": "new", "name": "Cut", "body_name": "Sheet"}));
    (r, sheet(s))
}

fn sheet(s: &Session) -> f64 {
    s.model.state().body("Sheet").unwrap().volume().unwrap()
}

fn measured(s: &Session, body: &str) -> solidcraft_kernel::BodyMeasure {
    solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap()
}

/// The size of the sheet's bounding box in x and y.
fn span(s: &Session) -> [f64; 2] {
    let b = measured(s, "Sheet").bbox;
    [b.max.x - b.min.x, b.max.y - b.min.y]
}

fn near(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "{got}, expected {want}");
}

#[test]
fn a_cylinders_wall_is_its_unrolled_rectangle() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar"}));
    // The bar's length along the sketch's x.
    let (r, area) = flat_area(&mut s, json!({"face": [10, 0, 20], "direction": [0, 0, 1]}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 4, "{r}");
    near(area, 20.0 * PI * 40.0, 1e-6);
    let [x, y] = span(&s);
    near(x, 40.0, 1e-6);
    near(y, 20.0 * PI, 1e-6);
}

#[test]
fn a_cones_wall_is_its_ring_sector() {
    let mut s = crate::session();
    run(&mut s, "solid.cone", json!({"radius": 25, "top_radius": 15, "height": 30, "base": [0, 0, 0], "body_name": "Part"}));
    let (_, area) = flat_area(&mut s, json!({"face": [20, 0, 15]}));
    near(area, PI * (25.0 + 15.0) * f64::det_hypot(30.0, 10.0), 1e-4);
}

/// The area a drill of radius `r` straight through the axis takes out of the wall of a bar of radius
/// `bar` on one side, measured along the wall: chord by chord, each `2 bar asin(half chord / bar)`
/// long.
fn drilled(bar: f64, r: f64) -> f64 {
    let n = 20_000;
    let strip = |i: i32| {
        let sin = (PI * (f64::from(i) + 0.5) / f64::from(n)).det_sin();
        2.0 * bar * (r * sin / bar).det_asin() * r * sin * PI / f64::from(n)
    };
    (0..n).map(strip).sum()
}

/// A drilled hole is cut out of the flat at its size on the wall, wherever it lies round the bar.
/// Seen from the inside the flat is the mirror image.
#[test]
fn a_hole_through_the_wall_is_cut_out_and_inside_mirrors_it() {
    for (axis, base) in [("X", [0, 0, 10]), ("X", [-30, 0, 10]), ("Y", [0, 0, 10]), ("Y", [0, -30, 10])] {
        let mut middles = Vec::new();
        for inside in [false, true] {
            let mut s = crate::session();
            run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar", "body_name": "Bar"}));
            run(&mut s, "solid.cylinder", json!({"base": base, "axis": axis, "radius": 3, "height": 30, "operation": "cut", "targets": ["Bar"]}));
            let picked = json!({"face": [-7.071, 7.071, 30], "direction": [0, 0, 1], "inside": inside});
            let (_, area) = flat_area(&mut s, picked);
            near(area, 20.0 * PI * 40.0 - drilled(10.0, 3.0), 1e-2);
            // Round the bar from the picked point's image, which stays at its foot on the plane.
            middles.push(measured(&s, "Sheet").centroid.y - 7.071);
        }
        near(middles[0], -middles[1], 1e-2);
    }
}

/// A hole through a cone's wall is cut out of the flat too.
#[test]
fn a_hole_through_a_cones_wall_is_cut_out() {
    let mut s = crate::session();
    run(&mut s, "solid.cone", json!({"radius": 25, "top_radius": 15, "height": 30, "base": [0, 0, 0], "body_name": "Part"}));
    let whole = PI * 40.0 * f64::det_hypot(30.0, 10.0);
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 15], "axis": "X", "radius": 4, "height": 40, "operation": "cut", "targets": ["Part"]}));
    let (_, area) = flat_area(&mut s, json!({"face": [-20, 0, 15]}));
    // At the wall's radius of about 20 the hole is close to the drill's own circle, on the slope.
    let hole = whole - area;
    let slope = f64::det_hypot(30.0, 10.0) / 30.0;
    near(hole, drilled(20.0, 4.0) * slope, 0.05);
}

/// A notch across the end of the bar meets the wall in lines and arcs: the flat is one closed
/// outline.
#[test]
fn a_notched_wall_is_one_closed_outline() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar", "body_name": "Bar"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 6, "height": 10, "corner": [-20, -3, 32], "operation": "cut", "targets": ["Bar"]}));
    let (_, area) = flat_area(&mut s, json!({"face": [0, 10, 20], "direction": [0, 0, 1]}));
    // The wall keeps both sides of the notch: one face, cut 8 deep over the two arcs 6 wide.
    near(area, 20.0 * PI * 40.0 - 2.0 * 8.0 * 20.0 * (0.3f64).det_asin(), 1e-3);
}

#[test]
fn a_flat_face_keeps_its_round_hole_a_circle() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [15, 10, 0], "axis": "Z", "radius": 4, "height": 10, "operation": "cut", "targets": ["Plate"]}));
    let at = measured(&s, "Plate").bbox.max;
    let (r, area) = flat_area(&mut s, json!({"face": [at.x - 2.0, at.y - 2.0, at.z]}));
    let st = s.model.state();
    let sk = &st.sketches.iter().find(|k| k.name == "Flat").unwrap().sketch;
    let circles = sk.curves.iter().filter(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { .. })).count();
    assert_eq!(circles, 1, "{r}");
    near(area, 1200.0 - 16.0 * PI, 1e-6);
}

/// An oval's wall lies flat within the fit: its length is the ellipse's circumference.
#[test]
fn an_extruded_oval_unrolls_to_its_length() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": "15 mm", "body_name": "Rod"}));
    let (_, area) = flat_area(&mut s, json!({"face": [0, 10, 7]}));
    // The ellipse's circumference by the trapezium rule, exact to rounding for a smooth closed curve.
    let n = 4000;
    let round =
        (0..n).map(|k| (2.0 * PI * f64::from(k) / f64::from(n)).det_sin_cos()).map(|(sin, cos)| f64::det_hypot(20.0 * sin, 10.0 * cos)).sum::<f64>()
            * 2.0
            * PI
            / f64::from(n);
    near(area, round * 15.0, 0.05);
}

/// The flat follows the part, also after the design is saved and opened, and keeps its curves' ids.
#[test]
fn the_flat_follows_the_face() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "tall", "expression": "40 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": "tall", "name": "Bar"}));
    let (r, _) = flat_area(&mut s, json!({"face": [10, 0, 20], "direction": [0, 0, 1]}));
    let saved = s.doc.to_json();
    let mut again = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    for s in [&mut s, &mut again] {
        run(s, "parameters.change", json!({"name": "tall", "expression": "55 mm"}));
        near(sheet(s), 20.0 * PI * 55.0, 1e-6);
        let st = s.model.state();
        let sk = &st.sketches.iter().find(|k| k.name == "Flat").unwrap().sketch;
        for id in r["curves"].as_array().unwrap() {
            assert!(sk.curve_index(id.as_str().unwrap()).is_some(), "{id} is gone");
        }
    }
}

#[test]
fn a_face_that_would_stretch_is_refused_and_leaves_the_sketch() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 0, 0], "axis": "Z", "radius": 10, "height": 40, "operation": "new", "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    let before = s.doc.to_json();
    let why = refused(&mut s, json!({"face": [10, 0, 0], "body": "Ball"}));
    assert!(why.contains("curves both ways"), "{why}");
    let why = refused(&mut s, json!({"face": [60, 0, 20], "body": "Bar", "direction": [1, 0, 0]}));
    assert!(why.contains("square to the face"), "{why}");
    assert_eq!(s.doc.to_json(), before);
}

/// The stretch a reply says the flat took: the least and the largest ratio of lengths, and of areas.
fn stretch(r: &Value) -> [f64; 3] {
    ["least", "most", "area"].map(|k| r["stretch"][k].as_f64().unwrap_or_else(|| panic!("no {k} in {r}")))
}

/// A dome opens at its rim, not along its seam: one round outline of the rim's two edges (the cut left
/// it in two halves) and nothing of the seam, between the rim's own radius and
/// the way from the top down to it. Its area is what the reply says.
#[test]
fn a_dome_is_stretched_flat_to_a_disc() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 20, "center": [0, 0, 0], "body_name": "Dome"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 40, "corner": [-30, -30, -30], "operation": "cut", "targets": ["Dome"]}));
    let (r, area) = flat_area(&mut s, json!({"face": [0, 0, 20], "stretch": true}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 2, "{r}");
    let [least, most, whole] = stretch(&r);
    assert!(least > 0.9 && least < 1.0 && most > 1.0 && most < 1.2, "{r}");
    // To 0.2 %: the triangles' sides bow off the rim by about half of that.
    near(area, whole * 2.0 * PI * 20.0 * 10.0, 2.5);
    let ([x, y], rim, down) = (span(&s), 2.0 * f64::det_hypot(20.0, 0.0) * (PI / 3.0).det_sin(), 2.0 * 20.0 * PI / 3.0);
    near(x, y, 0.05);
    assert!(x > rim && x < down, "{rim} < {x} < {down}");
}

/// A band of a ball opens at its seam, and its flat follows the ball: the two halves of each rim and the
/// seam's two sides.
#[test]
fn a_band_of_a_ball_opens_at_its_seam_and_follows_it() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "20 mm"}));
    run(&mut s, "solid.sphere", json!({"radius": "r", "center": [0, 0, 0], "body_name": "Ball"}));
    for z in [5, -45] {
        run(&mut s, "solid.box", json!({"length": 80, "width": 80, "height": 40, "corner": [-40, -40, z], "operation": "cut", "targets": ["Ball"]}));
    }
    let (r, area) = flat_area(&mut s, json!({"face": [-20, 0, 0], "direction": [0, 0, 1], "stretch": true}));
    assert_eq!(r["curves"].as_array().unwrap().len(), 6, "{r}");
    near(area, stretch(&r)[2] * 2.0 * PI * 20.0 * 10.0, 2.5);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "22 mm"}));
    let wider = sheet(&s) / area;
    near(wider, 1.1, 0.02);
}

/// `stretch` changes nothing for a face that lies flat as it is, and names no stretch then.
#[test]
fn a_wall_that_lies_flat_is_not_stretched() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "name": "Bar"}));
    let (r, area) = flat_area(&mut s, json!({"face": [10, 0, 20], "direction": [0, 0, 1], "stretch": true}));
    assert!(r.get("stretch").is_none(), "{r}");
    near(area, 20.0 * PI * 40.0, 1e-6);
}

/// The picture of the stretch: pieces over the whole dome just off it, whose areas in the flat come to
/// the ratio the command replies; none for a face that lies flat.
#[test]
fn the_pieces_of_a_stretched_dome_show_where_it_stretches() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 20, "center": [0, 0, 0], "body_name": "Dome"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 40, "corner": [-30, -30, -30], "operation": "cut", "targets": ["Dome"]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    let p = json!({"face": [0, 0, 20], "stretch": true});
    let (_, pieces) = s.flatten_stretch_pieces(&p).unwrap();
    let r = run(&mut s, "sketch.flatten_surface", p);
    let (mut flat, mut whole) = (0.0, 0.0);
    for k in &pieces {
        let [a, b, c] = k.corners;
        let own = 0.5 * (b - a).cross(c - a).length();
        (flat, whole) = (flat + own * k.area, whole + own);
        assert!(k.corners.iter().all(|p| p.length() > 20.0 && p.length() < 20.5));
    }
    near(flat / whole, stretch(&r)[2], 1e-3);
    // The middle comes out smaller in the flat, the rim larger.
    let area = |at: fn(f64) -> bool| pieces.iter().filter(|k| at(k.corners[0].z)).map(|k| k.area).fold(0.0, f64::max);
    assert!(area(|z| z > 19.5) < area(|z| z < 11.0), "{} {}", area(|z| z > 19.5), area(|z| z < 11.0));
    assert!(s.flatten_stretch_pieces(&json!({"face": [0, 0, 10], "stretch": true, "body": "None"})).is_none());
}
