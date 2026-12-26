use cad_geom::det::DetMath;
use std::time::Duration;

use serde_json::Value;
use solidcraft_derive::json;

use crate::{Sel, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn regions(r: &Value) -> Vec<Value> {
    r["regions"].as_array().cloned().unwrap_or_default()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn close(got: f64, want: f64, rel: f64) -> bool {
    (got - want).abs() <= rel * want.abs()
}

/// A 40 x 30 x 10 box `A` and its copy `A (2)`, in the same place.
fn two_boxes() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, 0, 0], "copy": true}));
    s
}

#[test]
fn a_box_and_its_copy_are_identical() {
    let mut s = two_boxes();
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    assert_eq!(r["identical"], true, "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert!(regions(&r).is_empty());
    assert!(f(&r["deviation"]["max_mm"]) < 1e-9, "{}", r["deviation"]);
    assert_eq!(f(&r["difference"]["volume_mm3"]), 0.0);
    assert!(close(f(&r["a"]["volume_mm3"]), 12_000.0, 1e-9));
    assert!(r["verdict"].as_str().unwrap_or_default().starts_with("identical within 0.01 mm"), "{}", r["verdict"]);
    // Without names: the design's only two bodies. Comparing changes nothing.
    let before = s.doc.clone();
    let r = run(&mut s, "inspect.compare", json!({}));
    assert_eq!(r["identical"], true);
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
}

/// A sheet over the line `from` to `to` ([x, z], mm), `y` ([start, length]) wide.
fn sheet(s: &mut Session, name: &str, from: [f64; 2], to: [f64; 2], y: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": "XZ", "offset": y[0], "name": format!("{name} line")}));
    let line = run(s, "sketch.line", json!({"points": [from, to]}))["created"]["curves"][0].clone();
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": format!("{name} line"), "curves": [line], "distance": y[1], "body_name": name}));
}

/// An open cylinder surface round the Z axis, 20 mm long.
fn tube(s: &mut Session, name: &str, diameter: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} circle")}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "diameter": diameter}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": format!("{name} circle"), "distance": 20, "body_name": name}));
}

/// The map alone of `a` against `b`, with the settings `map`.
fn map(s: &mut Session, a: &str, b: &str, mut map: Value) -> Value {
    map["only"] = json!(true);
    let r = run(s, "inspect.compare", json!({"a": a, "b": b, "map": map}));
    assert_eq!(r.as_object().map(serde_json::Map::len), Some(1), "the map alone: {r}");
    r["map"].clone()
}

/// The largest distance of a map with its side, the mean, and the point the largest is at.
fn largest_and_mean(m: &Value) -> (f64, f64, [f64; 3]) {
    let m = &m["measured"];
    let sides = [&m["largest_positive"], &m["largest_negative"]];
    let far = sides.into_iter().filter(|d| !d.is_null()).max_by(|a, b| f(&a["distance_mm"]).abs().total_cmp(&f(&b["distance_mm"]).abs()));
    let far = far.unwrap_or(&Value::Null);
    (f(&far["distance_mm"]), f(&m["mean_mm"]), std::array::from_fn(|k| f(&far["at"][k])))
}

/// Turn body `name`'s normals round where a map against it reads `sign` the other way.
fn facing(s: &mut Session, name: &str, got: f64) {
    if got < 0.0 {
        run(s, "surface.reverse_normal", json!({"body": name}));
    }
}

/// #40207's table: a sheet moved up by 0.3 mm, the same sheet tilted by 0.4 mm over its length
/// against a larger flat one, and an open cylinder 0.2 mm larger in diameter. Plus is the side
/// the other surface's normals point to, so turning that surface round changes the sign, and in
/// the first and the last case so does swapping the two; the size stays.
#[test]
fn a_map_measures_the_distances_worked_out_by_hand() {
    let near = |got: f64, want: f64| assert!((got - want).abs() < 1e-3, "{got} is not {want}");

    let mut s = Session::default();
    sheet(&mut s, "Flat", [0.0, 0.0], [40.0, 0.0], [0.0, 30.0]);
    sheet(&mut s, "Up", [0.0, 0.3], [40.0, 0.3], [0.0, 30.0]);
    let first = largest_and_mean(&map(&mut s, "Up", "Flat", json!({}))).0;
    facing(&mut s, "Flat", first);
    facing(&mut s, "Up", first);
    let m = map(&mut s, "Up", "Flat", json!({}));
    let (largest, mean, _) = largest_and_mean(&m);
    near(largest, 0.3);
    near(mean, 0.3);
    assert!(m["measured"]["largest_negative"].is_null(), "{m}");
    assert!((f(&m["measured"]["compared_area_mm2"]) - 1200.0).abs() < 1e-6, "{m}");
    assert_eq!(m["measured"]["not_compared"], json!({"area_mm2": 0.0, "faces": []}), "{m}");
    // Fitted: as far as the largest, the same both ways.
    near(f(&m["range_mm"][0]), -0.3);
    near(f(&m["range_mm"][1]), 0.3);
    let (largest, mean, _) = largest_and_mean(&map(&mut s, "Flat", "Up", json!({})));
    near(largest, -0.3);
    near(mean, -0.3);

    let mut s = Session::default();
    sheet(&mut s, "Plane", [-10.0, 0.0], [50.0, 0.0], [-10.0, 50.0]);
    sheet(&mut s, "Tilted", [0.0, 0.0], [40.0, 0.4], [0.0, 30.0]);
    let first = largest_and_mean(&map(&mut s, "Tilted", "Plane", json!({}))).0;
    facing(&mut s, "Plane", first);
    let m = map(&mut s, "Tilted", "Plane", json!({}));
    let (largest, mean, at) = largest_and_mean(&m);
    near(largest, 0.4);
    near(mean, 0.2);
    near(at[0], 40.0);

    let mut s = Session::default();
    tube(&mut s, "Inner", 20.0);
    tube(&mut s, "Outer", 20.2);
    let first = largest_and_mean(&map(&mut s, "Outer", "Inner", json!({}))).0;
    facing(&mut s, "Inner", first);
    facing(&mut s, "Outer", first);
    let (largest, mean, _) = largest_and_mean(&map(&mut s, "Outer", "Inner", json!({})));
    near(largest, 0.1);
    near(mean, 0.1);
    let (largest, mean, _) = largest_and_mean(&map(&mut s, "Inner", "Outer", json!({})));
    near(largest, -0.1);
    near(mean, -0.1);
}

/// What the view colours by is the distance at each point of the mesh, with no jump from one
/// triangle to the next: on a tilted sheet it is a hundredth of x everywhere, so 0.2 mm at x = 20,
/// though the sheet's shape needs two triangles only. The largest value marked is the reply's.
#[test]
fn a_map_colours_a_tilted_sheet_evenly() {
    let mut s = Session::default();
    sheet(&mut s, "Plane", [-10.0, 0.0], [50.0, 0.0], [-10.0, 50.0]);
    sheet(&mut s, "Tilted", [0.0, 0.0], [40.0, 0.4], [0.0, 30.0]);
    let m = map(&mut s, "Tilted", "Plane", json!({"range_mm": [-0.4, 0.4]}));
    let side = largest_and_mean(&m).0.signum();
    let shown = s.distances_on("Tilted").expect("the first body is coloured");
    assert!(s.distances_on("Plane").is_none() && s.under_distances("Plane") && !s.under_distances("Tilted"));
    assert_eq!(serde_json::to_value(&shown.measured).unwrap(), m["measured"]);
    let mesh = shown.mesh.as_ref().expect("a mesh to colour");
    assert_eq!(mesh.positions.len(), shown.values.len());
    for (p, v) in mesh.positions.iter().zip(shown.values.iter()) {
        assert!((f64::from(*v) - side * 0.01 * p.x).abs() < 1e-5, "{v} at {p:?}");
    }
    let widest = |t: &[u32; 3]| {
        let x = t.map(|k| mesh.positions[k as usize].x);
        x.into_iter().fold(f64::MIN, f64::max) - x.into_iter().fold(f64::MAX, f64::min)
    };
    let widest = mesh.triangles.iter().map(widest).fold(0.0, f64::max);
    assert!(widest < 2.0, "no triangle spans more than a twentieth of the colours: {widest}");
    let mode = s.analysis_mode();
    assert_eq!(mode, Some(solidcraft_viewport::AnalysisMode::Distance { low: -0.4, high: 0.4 }));
}

/// A part of `a` with nothing of `b` opposite it has no colour, and counts in neither the largest
/// distance nor the mean: past `b`'s free edge, or further than `within_mm`.
#[test]
fn a_part_with_nothing_opposite_is_not_compared() {
    let mut s = Session::default();
    sheet(&mut s, "Half", [0.0, 0.0], [20.0, 0.0], [0.0, 30.0]);
    sheet(&mut s, "Up", [0.0, 0.3], [40.0, 0.3], [0.0, 30.0]);
    let m = map(&mut s, "Up", "Half", json!({}));
    let (largest, mean, _) = largest_and_mean(&m);
    assert!((largest.abs() - 0.3).abs() < 1e-3 && (mean - largest).abs() < 1e-3, "{m}");
    let not = &m["measured"]["not_compared"];
    // The samples stand for cells half a millimetre wide.
    assert!((f(&not["area_mm2"]) - 600.0).abs() <= 15.0 && not["faces"] == json!([0]), "{m}");
    let shown = s.distances_on("Up").expect("coloured");
    let mesh = shown.mesh.as_ref().expect("a mesh to colour");
    for (p, v) in mesh.positions.iter().zip(shown.values.iter()) {
        assert_eq!(*v == solidcraft_viewport::NOT_COMPARED, p.x > 20.011, "{v} at {p:?}");
    }

    sheet(&mut s, "Plane", [-10.0, 0.0], [50.0, 0.0], [-10.0, 50.0]);
    sheet(&mut s, "Tilted", [0.0, 0.0], [40.0, 0.4], [0.0, 30.0]);
    let m = map(&mut s, "Tilted", "Plane", json!({"within_mm": 0.2}));
    let (largest, mean, at) = largest_and_mean(&m);
    assert!((largest.abs() - 0.2).abs() < 0.006 && (mean.abs() - 0.1).abs() < 0.003 && (at[0] - 20.0).abs() < 0.6, "{m}");
    assert!((f(&m["measured"]["not_compared"]["area_mm2"]) - 600.0).abs() <= 15.0, "{m}");
}

/// The map is view state: turning it on and off again leaves the design as it was, with no undo
/// step, and the rest of the reply says what it says without it.
#[test]
fn a_map_leaves_the_design_and_the_reply_as_they_are() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 6, "width": 5, "height": 2, "corner": [5, 5, 10], "operation": "join", "targets": ["A (2)"]}));
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let plain = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    let mut with = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)", "map": true}));
    let m = with.as_object_mut().and_then(|o| o.remove("map")).expect("a map");
    assert_eq!(plain, with);
    assert_eq!((&m["body"], &m["to"]), (&json!("A"), &json!("A (2)")), "{m}");
    // The boss stands on a's top, over 6 x 5 mm of it: those points are inside `A (2)`.
    let deep = &m["measured"]["largest_negative"];
    assert!((f(&deep["distance_mm"]) + 2.0).abs() < 1e-3 && (f(&deep["at"][2]) - 10.0).abs() < 1e-9, "{m}");
    assert!(m["measured"]["largest_positive"].is_null(), "{m}");
    assert!(s.analysis.is_some());
    assert_eq!(run(&mut s, "inspect.compare", json!({"clear": true})), json!({"map": null}));
    assert!(s.analysis.is_none() && s.distances_on("A").is_none() && !s.under_distances("A (2)"));
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo);
    // Clearing it leaves another analysis on.
    run(&mut s, "inspect.zebra", json!({}));
    run(&mut s, "inspect.compare", json!({"clear": true}));
    assert!(s.analysis.is_some());
}

/// A 3D sketch `name` with one curve drawn by `command`; the reference to it.
fn wire(s: &mut Session, name: &str, command: &str, p: Value) -> Value {
    run(s, "sketch.create3d", json!({"name": name}));
    let curve = run(s, command, p)["curves"][0].clone();
    run(s, "sketch.finish", json!({}));
    json!({"sketch": name, "curve": curve})
}

/// The reply for curve `a` against curve `b`, with the settings `map`.
fn curves(s: &mut Session, a: &Value, b: &Value, map: Value) -> Value {
    let r = run(s, "inspect.compare", json!({"a": a, "b": b, "map": map}));
    assert_eq!(r.as_object().map(serde_json::Map::len), Some(1), "the curves alone: {r}");
    r["curves"].clone()
}

/// The largest distance, the mean, the length compared and the length not compared.
fn apart(m: &Value) -> [f64; 4] {
    let m = &m["measured"];
    [f(&m["largest"]["distance_mm"]), f(&m["mean_mm"]), f(&m["compared_length_mm"]), f(&m["not_compared_length_mm"])]
}

fn assert_apart(m: &Value, want: [f64; 4]) {
    let got = apart(m);
    assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() < 1e-6), "{got:?} is not {want:?}: {m}");
}

/// #40207, step 5: the distances of two curves worked out by hand. Two parallel lines 0.3 mm
/// apart; a line that rises by 0.4 mm over 40 mm against a level one that reaches past it, whose
/// distance is the height, 0.2 mm in the mean; two quarter circles round one centre with radii of
/// 10 and 10.1 mm; and a line twice as long as the other, whose far half has nothing opposite it
/// but for the tolerance past the end.
#[test]
fn two_curves_measure_the_distances_worked_out_by_hand() {
    let mut s = Session::default();
    let s = &mut s;
    let line = |s: &mut Session, name: &str, from: [f64; 3], to: [f64; 3]| wire(s, name, "sketch.line3d", json!({"points": [from, to]}));
    let level = line(s, "Level", [0.0, 0.0, 0.0], [40.0, 0.0, 0.0]);
    let up = line(s, "Up", [0.0, 0.0, 0.3], [40.0, 0.0, 0.3]);
    let m = curves(s, &up, &level, json!(true));
    assert_apart(&m, [0.3, 0.3, 40.0, 0.0]);
    assert!((f(&m["range_mm"][0])).abs() < 1e-12 && (f(&m["range_mm"][1]) - 0.3).abs() < 1e-6, "from none to the largest: {m}");

    let long = line(s, "Long", [-10.0, 0.0, 0.0], [50.0, 0.0, 0.0]);
    let tilted = line(s, "Tilted", [0.0, 0.0, 0.0], [40.0, 0.0, 0.4]);
    let whole = cad_geom::det::hypot(40.0, 0.4);
    let m = curves(s, &tilted, &long, json!(true));
    assert_apart(&m, [0.4, 0.2, whole, 0.0]);
    let at: [f64; 3] = std::array::from_fn(|k| f(&m["measured"]["largest"]["at"][k]));
    let closest: [f64; 3] = std::array::from_fn(|k| f(&m["measured"]["largest"]["closest"][k]));
    assert!((at[0] - 40.0).abs() < 1e-6 && (closest[0] - 40.0).abs() < 1e-6 && closest[2].abs() < 1e-9, "{m}");
    // Nothing further than 0.2 mm counts: the half that is lower.
    assert_apart(&curves(s, &tilted, &long, json!({"within_mm": 0.2})), [0.2, 0.1, 0.5 * whole, 0.5 * whole]);

    let arc = |s: &mut Session, name: &str, r: f64| {
        let through = [r * 0.6, r * 0.8, 0.0];
        wire(s, name, "sketch.arc3d", json!({"start": [r, 0, 0], "through": through, "end": [0, r, 0]}))
    };
    let (inner, outer) = (arc(s, "Inner", 10.0), arc(s, "Outer", 10.1));
    let quarter = std::f64::consts::FRAC_PI_2;
    assert_apart(&curves(s, &outer, &inner, json!(true)), [0.1, 0.1, 10.1 * quarter, 0.0]);
    assert_apart(&curves(s, &inner, &outer, json!(true)), [0.1, 0.1, 10.0 * quarter, 0.0]);

    let half = line(s, "Half", [0.0, 0.0, 0.0], [20.0, 0.0, 0.0]);
    assert_apart(&curves(s, &up, &half, json!(true)), [0.3, 0.3, 20.01, 19.99]);
    assert_apart(&curves(s, &half, &up, json!(true)), [0.3, 0.3, 20.0, 0.0]);
    // Without `map` the same numbers, and nothing is shown.
    run(s, "inspect.compare", json!({"clear": true}));
    let r = run(s, "inspect.compare", json!({"a": up, "b": half}))["curves"].clone();
    assert_apart(&r, [0.3, 0.3, 20.01, 19.99]);
    assert!(r["range_mm"].is_null() && s.analysis.is_none(), "{r}");
}

/// Edges of bodies compare as sketch curves do, and with them: the top front edges of two boxes
/// 0.3 mm apart, the same edge against a line, the rim of a cylinder, whole though its record may
/// hold it in pieces, and the ellipse of a slanted cut. An edge that has moved with its body is
/// still the one compared.
#[test]
fn edges_of_bodies_are_compared_as_curves() {
    let mut s = Session::default();
    let s = &mut s;
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Low"}));
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10.3, "operation": "new", "body_name": "High"}));
    let (low, high) = (json!({"edge": [20, 0, 10], "body": "Low"}), json!({"edge": [20, 0, 10.3]}));
    let m = curves(s, &high, &low, json!(true));
    assert_apart(&m, [0.3, 0.3, 40.0, 0.0]);
    assert_eq!((&m["a"]["body"], &m["b"]["body"]), (&json!("High"), &json!("Low")), "{m}");
    let line = wire(s, "Line", "sketch.line3d", json!({"points": [[0, 0, 11], [40, 0, 11]]}));
    assert_apart(&curves(s, &low, &line, json!(true)), [1.0, 1.0, 40.0, 0.0]);

    // The edge follows its body: 5 mm up, the point it was picked at lies on no edge any more.
    curves(s, &high, &low, json!({"range_mm": [0, 10]}));
    run(s, "solid.move", json!({"bodies": ["High"], "translate": [0, 0, 5]}));
    let now = s.curves_compared().expect("both edges are there");
    let now = serde_json::to_value(now).unwrap();
    assert!((f(&now[0]["edge"][2]) - 15.3).abs() < 1e-9 && now[0]["body"] == "High", "{now}");
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let status = run(s, "view.status_items", json!({}))["items"][0]["setting"].clone();
    assert_eq!((&status["body"], &status["to"]), (&now[0], &now[1]), "where the edges are now: {status}");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo, "only read");
    assert_apart(&curves(s, &now[0], &now[1], json!(true)), [5.3, 5.3, 40.0, 0.0]);
    let shown = s.curves_kept().expect("measured");
    assert_eq!(shown.measured.largest.as_ref().map(|l| l.at[2]), Some(15.3));

    run(s, "solid.cylinder", json!({"base": [100, 0, 0], "diameter": 20, "height": 30, "operation": "new", "body_name": "Rod"}));
    run(s, "solid.cylinder", json!({"base": [100, 0, 30], "diameter": 20.2, "height": 5, "operation": "new", "body_name": "Cap"}));
    let m = curves(s, &json!({"edge": [110.1, 0, 30], "body": "Cap"}), &json!({"edge": [110, 0, 30], "body": "Rod"}), json!(true));
    assert_apart(&m, [0.1, 0.1, std::f64::consts::TAU * 10.1, 0.0]);
    assert_eq!(m["measured"]["not_compared_length_mm"], 0.0, "no rounding left over, which the key would show as not compared: {m}");
    // Stopped by hand once it is measured, as a late Esc does, it keeps its colours.
    s.stop_distances();
    assert!(s.curves_kept().is_some() && !s.distances_stopped());
}

/// Two boxes side by side share an edge (#40421): no distance there is over a rounding, in the mean
/// as at the farthest place, whichever of the two is measured.
#[test]
fn an_edge_two_boxes_share_has_no_distance_in_the_mean() {
    let mut s = Session::default();
    let s = &mut s;
    for (name, y) in [("P", 0.0), ("Q", -128.983)] {
        let size = json!({"length": 320.324, "width": 128.983, "height": 291.839, "corner": [0, y, 0], "operation": "new", "body_name": name});
        run(s, "solid.box", size);
    }
    let edge = |body: &str| json!({"edge": [160.162, 0, 291.839], "body": body});
    for (a, b) in [("P", "Q"), ("Q", "P")] {
        let r = run(s, "inspect.compare", json!({"a": edge(a), "b": edge(b), "tolerance": 0.01, "map": true}));
        let [largest, mean, compared, left_out] = apart(&r["curves"]);
        assert!(largest.abs() < 1e-9 && mean.abs() < 1e-9, "{a} to {b}: {r}");
        assert!((compared - 320.324).abs() < 1e-6 && left_out == 0.0, "{a} to {b}: {r}");
    }
}

/// The colours run along the curve from the range's low end to its high one, as the shader blends
/// them on a face, and stop where nothing is opposite; the picture has them over the model. View
/// state only, as for bodies.
#[test]
fn a_curve_is_drawn_in_its_colours() {
    let mut s = Session::default();
    let s = &mut s;
    let tilted = wire(s, "Tilted", "sketch.line3d", json!({"points": [[0, 0, 0], [40, 0, 0.4]]}));
    let half = wire(s, "Half", "sketch.line3d", json!({"points": [[-10, 0, 0], [20, 0, 0]]}));
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let colors = solidcraft_color::AnalysisColors::DEFAULT;
    assert!(s.compared_curve(&colors).is_empty());
    curves(s, &tilted, &half, json!({"range_mm": [0, 0.4]}));
    let lines = s.compared_curve(&colors);
    let (grey, coloured): (Vec<_>, Vec<_>) = lines.iter().partition(|l| l.color.is_none());
    assert!(coloured.len() >= 30, "half the range's colours, not a few steps: {}", coloured.len());
    for line in &coloured {
        let middle = 0.5 * (line.points[0].x + line.points.last().unwrap().x) / 40.0;
        let want = colors.ramp(middle as f32);
        let got = line.color.unwrap();
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.03), "{got:?} is not {want:?} at {middle}");
    }
    let grey: Vec<f64> = grey.iter().flat_map(|l| &l.points).map(|p| p.x).collect();
    let (from, to) = grey.iter().fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
    assert!((from - 20.01).abs() < 1e-3 && (to - 40.0).abs() < 1e-9, "past the end of the other: {from} to {to}");
    // Gone once the colours are turned off, and the design is as it was.
    assert_eq!(run(s, "inspect.compare", json!({"clear": true})), json!({"map": null}));
    assert!(s.compared_curve(&colors).is_empty() && s.analysis.is_none());
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo);
    // Hidden with its sketch.
    curves(s, &tilted, &half, json!(true));
    run(s, "browser.visibility", json!({"items": ["Tilted"], "visible": false}));
    assert!(s.compared_curve(&colors).is_empty());
    run(s, "browser.visibility", json!({"items": ["Tilted"], "visible": true}));
    assert!(!s.compared_curve(&colors).is_empty());
    // Hidden on its own, by what its sketch leaves out of the view.
    run(s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    let axis = run(s, "sketch.line", json!({"points": [[0, 5], [20, 5]], "construction": true}))["curves"][0].clone();
    run(s, "sketch.finish", json!({}));
    curves(s, &json!({"sketch": "Flat", "curve": axis}), &tilted, json!(true));
    assert!(!s.compared_curve(&colors).is_empty());
    for (shown, drawn) in [(false, false), (true, true)] {
        run(s, "sketch.edit", json!({"sketch": "Flat"}));
        run(s, "sketch.options", json!({"show_construction": shown}));
        run(s, "sketch.finish", json!({}));
        assert_eq!((s.compared_curve_visible(), !s.compared_curve(&colors).is_empty()), (drawn, drawn), "construction geometry shown: {shown}");
        assert!(s.curves_kept().is_some(), "only what is drawn changes");
    }
}

/// Two edges or sketch curves selected are what a map is of when it names nothing, two bodies go
/// first; and what cannot be compared is refused with the reason.
#[test]
fn curves_are_picked_and_refused() {
    let mut s = two_boxes();
    let s = &mut s;
    let line = wire(s, "Line", "sketch.line3d", json!({"points": [[0, 0, 11], [40, 0, 11]]}));
    let edge = json!({"edge": [20, 0, 10], "body": "A"});
    let (sketch, id) = (s.doc.find_feature("Line").expect("the sketch").id, line["curve"].as_str().expect("its id").to_string());
    let st = s.world_state().unwrap();
    let (_, index) = solidcraft_kernel::comb_edge_near(&st.body("A").unwrap().body, [20.0, 0.0, 10.0].into()).unwrap().unwrap();
    s.selection = vec![crate::Sel::Edge { body: "A".into(), index, point: [20.0, 0.0, 10.0].into() }, crate::Sel::ExternalSketchCurve { sketch, id }];
    let r = run(s, "inspect.compare", json!({"map": {"only": true}}));
    assert_apart(&r["curves"], [1.0, 1.0, 40.0, 0.0]);
    // Without `map` nothing changes: the design's only two bodies are compared.
    assert_eq!(run(s, "inspect.compare", json!({}))["identical"], true);
    s.selection = ["A", "A (2)"].map(|name| crate::Sel::Body { name: name.into() }).to_vec();
    assert_eq!(run(s, "inspect.compare", json!({"map": {"only": true}}))["map"]["body"], "A");

    let mut refused = |p: Value, why: &str| {
        let e = s.execute("inspect.compare", &p).expect_err("refused").to_string();
        assert!(e.contains(why), "{p}: {e}");
    };
    refused(json!({"a": "A", "b": line}), "not one of each");
    refused(json!({"a": edge}), "give both `a` and `b`");
    refused(json!({"a": edge, "b": edge}), "two different curves");
    refused(json!({"a": edge, "b": line, "color": true}), "`color` colours the faces of bodies");
    refused(json!({"a": edge, "b": {"edge": [20, 0, 200]}}), "`b`: no edge at 20, 0, 200");
    refused(json!({"a": edge, "b": {"edge": [20, 0, 10], "body": "C"}}), "no body `C`");
    refused(json!({"a": edge, "b": {"sketch": "Line", "curve": "nope"}}), "has no curve `nope`");
    refused(json!({"a": edge, "b": {"sketch": "Nope", "curve": "w1"}}), "no sketch `Nope`");
}

/// The bodies of the map on, while it colours the first.
fn coloured(s: &Session) -> Option<[&str; 2]> {
    let asked = s.distances_asked()?;
    s.distances_on(&asked.a).map(|_| [asked.a.as_str(), asked.b.as_str()])
}

/// The map stays on its two bodies when they are renamed, through undo, redo and a restored
/// checkpoint too, without measuring them again.
#[test]
fn a_map_follows_its_bodies_through_undo_redo_and_checkpoints() {
    let mut s = two_boxes();
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    map(&mut s, "A", "A (2)", json!({}));
    let measured = s.distances_kept().expect("measured");
    run(&mut s, "body.rename", json!({"body": "A", "name": "Old"}));
    assert_eq!(coloured(&s), Some(["Old", "A (2)"]));
    run(&mut s, "body.rename", json!({"body": "A (2)", "name": "New"}));
    for (command, bodies) in
        [("edit.undo", ["Old", "A (2)"]), ("edit.undo", ["A", "A (2)"]), ("edit.redo", ["Old", "A (2)"]), ("edit.redo", ["Old", "New"])]
    {
        run(&mut s, command, json!({}));
        assert_eq!(coloured(&s), Some(bodies), "{command}");
        assert!(s.under_distances(bodies[1]), "{command}");
    }
    assert!(std::sync::Arc::ptr_eq(&measured, &s.distances_kept().expect("kept")), "the same measurement");
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    assert_eq!(coloured(&s), Some(["A", "A (2)"]));
}

/// A body of a second placement keeps its map under its placed name, whether its definition or its
/// component is renamed, there and back; so does a view that was not shown meanwhile.
#[test]
fn a_map_follows_the_names_of_placed_bodies() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 0, 0.3]}));
    map(&mut s, "A (K:2)", "A", json!({}));
    let left = s.inspect();
    let renamed = |s: &mut Session, id: &str, p: Value, bodies: [&str; 2]| {
        run(s, id, p.clone());
        assert_eq!(coloured(s), Some(bodies), "{id} {p}");
        let shown = s.inspect();
        s.set_inspect(left.clone());
        assert_eq!(coloured(s), Some(bodies), "{id} {p}, not shown meanwhile");
        s.set_inspect(shown);
    };
    renamed(&mut s, "body.rename", json!({"body": "A", "name": "Plate"}), ["Plate (K:2)", "Plate"]);
    renamed(&mut s, "component.rename", json!({"component": component, "name": "Spare"}), ["Plate (Spare:2)", "Plate"]);
    renamed(&mut s, "edit.undo", json!({}), ["Plate (K:2)", "Plate"]);
    renamed(&mut s, "edit.undo", json!({}), ["A (K:2)", "A"]);
    renamed(&mut s, "edit.redo", json!({}), ["Plate (K:2)", "Plate"]);
}

/// A map of two edges stays on them as one of two bodies does: through renames of their bodies and
/// of a component, undo and redo, in a view that was not shown meanwhile too, without measuring
/// them again. One that is refused or stopped leaves the view as it was, and what a copy answered
/// shows under the names of now.
#[test]
fn a_map_of_two_edges_follows_their_bodies() {
    let mut s = Session::default();
    let s = &mut s;
    let component = run(s, "component.create", json!({"name": "K"}))["component"].clone();
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(s, "occurrence.copy", json!({"component": component, "translate": [0, 0, 0.3]}));
    let (up, low) = (json!({"edge": [20, 0, 10.3], "body": "A (K:2)"}), json!({"edge": [20, 0, 10], "body": "A"}));
    assert_apart(&curves(s, &up, &low, json!(true)), [0.3, 0.3, 40.0, 0.0]);
    let measured = s.curves_kept().expect("measured");
    let left = s.inspect();
    let of = |s: &Session| {
        let kept = s.curves_kept().expect("kept");
        assert!(std::sync::Arc::ptr_eq(&measured, &kept), "the same measurement");
        let asked = s.curves_asked().expect("on");
        let bodies =
            s.curves_compared().expect("both edges are there").map(|c| serde_json::to_value(c).unwrap()["body"].as_str().unwrap().to_owned());
        let st = s.world_state().unwrap();
        for (body, z) in bodies.iter().zip([10.3, 10.0]) {
            let point = cad_values::Vec3::new(20.0, 0.0, z);
            let index = solidcraft_kernel::comb_edge_near(&st.body(body).unwrap().body, point).unwrap().unwrap().1;
            assert!(kept.compares(asked, &Sel::Edge { body: body.clone(), index, point }), "`{body}` is known by its name now");
        }
        bodies
    };
    for (id, p, bodies) in [
        ("body.rename", json!({"body": "A", "name": "Plate"}), ["Plate (K:2)", "Plate"]),
        ("component.rename", json!({"component": component, "name": "Spare"}), ["Plate (Spare:2)", "Plate"]),
        ("edit.undo", json!({}), ["Plate (K:2)", "Plate"]),
        ("edit.undo", json!({}), ["A (K:2)", "A"]),
        ("edit.redo", json!({}), ["Plate (K:2)", "Plate"]),
        ("edit.undo", json!({}), ["A (K:2)", "A"]),
    ] {
        run(s, id, p.clone());
        assert_eq!(of(s), bodies, "{id} {p}");
        let shown = s.inspect();
        s.set_inspect(left.clone());
        assert_eq!(of(s), bodies, "{id} {p}, not shown meanwhile");
        s.set_inspect(shown);
    }
    // A move is measured again, and undoing it shows what was measured before.
    run(s, "solid.move", json!({"bodies": ["A"], "translate": [0, 0, 1]}));
    assert!(s.curves_kept().is_none() && s.distances_failed().is_none(), "{:?}", s.distances_failed());
    run(s, "edit.undo", json!({}));
    assert_eq!(of(s), ["A (K:2)", "A"]);

    run(s, "inspect.zebra", json!({}));
    let zebra = s.analysis;
    assert!(s.execute("inspect.compare", &json!({"a": up, "b": {"edge": [20, 0, 200]}, "map": true})).is_err());
    let asked = json!({"a": up, "b": low, "map": true, "spacing": 0.1});
    let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let stopped = solidcraft_doc::progress::watch(progress, || s.execute("inspect.compare", &asked));
    assert!(stopped.is_err() && s.analysis == zebra, "{stopped:?}");
    let choice = Session::next_analysis_choice();
    let mut copy = s.scratch();
    run(&mut copy, "inspect.compare", asked.clone());
    run(s, "body.rename", json!({"body": "A", "name": "Old"}));
    s.show_compared(&asked, &copy.inspect(), choice);
    let now = s.curves_compared().map(|both| serde_json::to_value(both).unwrap()).expect("shown");
    assert_eq!((&now[0]["body"], &now[1]["body"]), (&json!("Old (K:2)"), &json!("Old")));
    assert!(s.curves_kept().is_some(), "as the copy measured it");
}

/// Each view of a design keeps the two bodies it compares, under the names they get while another
/// view is shown.
#[test]
fn each_view_keeps_the_bodies_it_compares() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10.3, "operation": "new", "body_name": "C"}));
    map(&mut s, "A", "A (2)", json!({}));
    let first = s.inspect();
    map(&mut s, "C", "A", json!({}));
    let second = s.inspect();
    s.set_inspect(first);
    assert_eq!(coloured(&s), Some(["A", "A (2)"]));
    run(&mut s, "body.rename", json!({"body": "A", "name": "Tmp"}));
    run(&mut s, "body.rename", json!({"body": "C", "name": "A"}));
    run(&mut s, "body.rename", json!({"body": "Tmp", "name": "C"}));
    assert_eq!(coloured(&s), Some(["C", "A (2)"]));
    let first = s.inspect();
    s.set_inspect(second);
    assert_eq!(coloured(&s), Some(["A", "C"]));
    s.set_inspect(first);
    assert_eq!(coloured(&s), Some(["C", "A (2)"]));
}

/// The second body is left out of a picture only while the first is drawn there: hidden, or at
/// 0 %, the first covers nothing.
#[test]
fn the_second_body_is_left_out_only_while_the_first_is_drawn() {
    let mut s = two_boxes();
    map(&mut s, "A", "A (2)", json!({}));
    let drawn = |s: &Session| {
        let st = s.world_state().unwrap();
        crate::view::visible_body_meshes(s, &st).map(|(_, b)| b.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(drawn(&s), ["A"]);
    run(&mut s, "browser.opacity", json!({"percent": 0, "bodies": ["A"]}));
    assert_eq!(drawn(&s), ["A (2)"]);
    run(&mut s, "browser.opacity", json!({"percent": 100, "bodies": ["A"]}));
    assert_eq!(drawn(&s), ["A"]);
    run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
    assert_eq!(drawn(&s), ["A (2)"]);
}

/// A picture draws a compared body solid, as the window does, however see-through its appearance
/// is: only its display opacity lets what is behind it show through its colours.
#[test]
fn a_picture_draws_the_colours_solid() {
    let mut s = two_boxes();
    run(&mut s, "appearance.assign", json!({"bodies": ["A"], "color": "#123456", "opacity": 0.4}));
    let drawn = |s: &Session| {
        let scene = crate::view::scene(s, &solidcraft_viewport::Camera::default()).unwrap();
        scene.meshes.iter().map(|m| (m.opacity, m.shown, m.values.is_some())).collect::<Vec<_>>()
    };
    assert_eq!(drawn(&s)[0], (0.4, 1.0, false));
    map(&mut s, "A", "A (2)", json!({}));
    assert_eq!(drawn(&s), [(1.0, 1.0, true)]);
    run(&mut s, "browser.opacity", json!({"percent": 50, "bodies": ["A"]}));
    assert_eq!(drawn(&s)[0], (1.0, 0.5, true));
}

/// The first picture of a map nothing has measured yet has the range fitted to what it measures.
#[test]
fn the_first_picture_has_the_fitted_range() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10.3, "operation": "new", "body_name": "C"}));
    s.show_compare_map(&json!({"a": "C", "b": "A", "map": {"only": true}}));
    assert!(s.distances_asked().is_some() && s.distances_kept().is_none(), "asked for, not measured");
    let scene = crate::view::scene(&s, &solidcraft_viewport::Camera::default()).unwrap();
    let mode = scene.analysis.map(|a| a.mode);
    let Some(solidcraft_viewport::AnalysisMode::Distance { low, high }) = mode else { panic!("{mode:?}") };
    assert!((low + 0.3).abs() < 1e-6 && (high - 0.3).abs() < 1e-6, "{low} to {high}");
}

/// A comparison that is refused or stopped leaves the view as it was: another analysis, or the
/// map of two other bodies.
#[test]
fn a_refused_or_stopped_map_leaves_the_view_as_it_was() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10.3, "operation": "new", "body_name": "C"}));
    let fails = |s: &mut Session| {
        let refused = json!({"a": "C", "b": "nope", "map": {"only": true}});
        assert!(s.execute("inspect.compare", &refused).is_err());
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let asked = json!({"a": "C", "b": "A", "map": {"only": true}});
        let stopped = solidcraft_doc::progress::watch(progress, || s.execute("inspect.compare", &asked));
        assert!(stopped.is_err(), "{stopped:?}");
    };
    run(&mut s, "inspect.zebra", json!({}));
    let zebra = s.analysis;
    fails(&mut s);
    assert_eq!(s.analysis, zebra);
    map(&mut s, "A", "A (2)", json!({}));
    fails(&mut s);
    assert_eq!(coloured(&s), Some(["A", "A (2)"]));
    // The same two bodies in another range, whose map is measured already: it is on when the
    // regions are stopped, and goes back to the range, or the analysis, there was.
    let stopped = |s: &mut Session| {
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let again = json!({"a": "A", "b": "A (2)", "map": {"range_mm": [-2, 2]}});
        let stopped = solidcraft_doc::progress::watch(progress, || s.execute("inspect.compare", &again));
        assert!(stopped.is_err(), "{stopped:?}");
    };
    map(&mut s, "A", "A (2)", json!({"range_mm": [-1, 1]}));
    stopped(&mut s);
    assert_eq!(s.distance_range(), Some([-1.0, 1.0]));
    run(&mut s, "inspect.zebra", json!({}));
    let zebra = s.analysis;
    stopped(&mut s);
    assert_eq!(s.analysis, zebra);
    // So do the isocurves and the continuity of seams, which a map turns off as well.
    run(&mut s, "inspect.isocurve", json!({"faces": [[20, 15, 10]], "count": 3}));
    let isocurves = s.isocurves.clone();
    stopped(&mut s);
    assert!(!isocurves.is_empty() && s.isocurves == isocurves && s.distances_asked().is_none());
    run(&mut s, "inspect.continuity", json!({"body": "A", "edges": [[20, 0, 10]]}));
    let continuity = s.continuity.clone();
    stopped(&mut s);
    assert!(!continuity.is_empty() && s.continuity == continuity && s.distances_asked().is_none());
}

/// A mesh body has no exact faces to measure between: `map` with one is refused before anything is
/// worked out or coloured: here with the work stopped from the start, which any of it would say.
#[test]
fn a_map_of_a_mesh_body_is_refused_at_once() {
    let path = std::env::temp_dir().join(format!("solidcraft-compare-mesh-{}.stl", std::process::id()));
    let mut s = two_boxes();
    run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("a mesh body");
    let undo = s.undo.len();
    for (a, b) in [("A", mesh.as_str()), (mesh.as_str(), "A")] {
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let asked = json!({"a": a, "b": b, "map": true, "color": true});
        let refused = solidcraft_doc::progress::watch(progress, || super::compare_bodies(&mut s, &asked, None)).unwrap_err().to_string();
        assert!(refused.contains(&format!("`{mesh}` is a mesh body")), "{refused}");
    }
    assert!(s.undo.len() == undo && s.analysis.is_none());
    assert_eq!(run(&mut s, "inspect.compare", json!({"a": "A", "b": mesh}))["b"]["name"], mesh.as_str(), "its regions are found");
}

/// What a copy of the session answered shows in it afterwards, on the same bodies though they were
/// renamed meanwhile, unless an analysis was chosen since it was asked. Of two answers the one
/// asked for last stays, whichever comes in first.
#[test]
fn an_answer_shows_unless_another_analysis_was_chosen_since() {
    let mut s = two_boxes();
    let answered = |s: &Session, a: &str, b: &str| {
        let choice = Session::next_analysis_choice();
        let asked = json!({"a": a, "b": b, "map": {"only": true}});
        let mut copy = s.scratch();
        run(&mut copy, "inspect.compare", asked.clone());
        (asked, copy.inspect(), choice)
    };
    let first = answered(&s, "A", "A (2)");
    let second = answered(&s, "A (2)", "A");
    assert!(s.analysis.is_none(), "nothing shows yet");
    run(&mut s, "body.rename", json!({"body": "A", "name": "Old"}));
    s.show_compared(&second.0, &second.1, second.2);
    assert_eq!(coloured(&s), Some(["A (2)", "Old"]));
    s.show_compared(&first.0, &first.1, first.2);
    assert_eq!(coloured(&s), Some(["A (2)", "Old"]), "asked for before the one shown");
    let late = answered(&s, "Old", "A (2)");
    run(&mut s, "inspect.zebra", json!({}));
    let zebra = s.analysis;
    s.show_compared(&late.0, &late.1, late.2);
    assert_eq!(s.analysis, zebra, "chosen since");
    // To clear the map is a choice though none is on: it leaves the other analysis on, and an
    // answer still under way turns none on.
    let late = answered(&s, "Old", "A (2)");
    run(&mut s, "inspect.compare", json!({"clear": true}));
    assert_eq!(s.analysis, zebra, "another analysis stays on");
    s.show_compared(&late.0, &late.1, late.2);
    assert_eq!(s.analysis, zebra, "cleared since");
    run(&mut s, "inspect.zebra", json!({"clear": true}));
    let late = answered(&s, "Old", "A (2)");
    run(&mut s, "inspect.compare", json!({"clear": true}));
    s.show_compared(&late.0, &late.1, late.2);
    assert!(s.analysis.is_none(), "cleared since, with nothing on");
    let after = answered(&s, "Old", "A (2)");
    s.show_compared(&after.0, &after.1, after.2);
    assert_eq!(coloured(&s), Some(["Old", "A (2)"]), "asked for after it");
}

#[test]
fn a_pocket_is_material_only_the_plain_box_has() {
    // b has a 10 x 8 x 0.5 pocket in its top: 40 mm³ that only a has.
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 10, "width": 8, "height": 0.5, "corner": [10, 10, 9.5], "operation": "cut", "targets": ["A (2)"]}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    let g = &rs[0];
    assert_eq!(g["side"], "only_in_a");
    assert_eq!(g["material_of"], "A");
    // Measured exactly, on the cut a − b: the pocket's own volume, box and centre.
    assert_eq!(g["measured_by"], "boolean", "{g}");
    assert!(close(f(&g["volume_mm3"]), 40.0, 1e-9), "{g}");
    assert!((f(&g["max_deviation_mm"]) - 0.5).abs() < 1e-6, "{g}");
    let (lo, hi) = (&g["bbox"]["min"], &g["bbox"]["max"]);
    for (k, (want_lo, want_hi)) in [(10.0, 20.0), (10.0, 18.0), (9.5, 10.0)].into_iter().enumerate() {
        assert!((f(&lo[k]) - want_lo).abs() < 1e-6 && (f(&hi[k]) - want_hi).abs() < 1e-6, "{g}");
    }
    let c = &g["center"];
    assert!((f(&c[0]) - 15.0).abs() < 1e-9 && (f(&c[1]) - 14.0).abs() < 1e-9 && (f(&c[2]) - 9.75).abs() < 1e-9, "{g}");
    // The pocket's floor and walls, and a's top.
    assert_eq!(g["faces_b"].as_array().map(Vec::len), Some(5), "{g}");
    assert_eq!(g["faces_a"].as_array().map(Vec::len), Some(1), "{g}");
    assert!(close(f(&r["difference"]["volume_mm3"]), -40.0, 1e-6), "{}", r["difference"]);
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), 40.0, 1e-9));
    assert_eq!(r["only_in_b"]["regions"], 0);
    // The other way round, the same material is only in b.
    let r = run(&mut s, "inspect.compare", json!({"a": "A (2)", "b": "A"}));
    assert_eq!(regions(&r).len(), 1);
    assert_eq!(regions(&r)[0]["side"], "only_in_b");
    assert_eq!(regions(&r)[0]["material_of"], "A");
}

#[test]
fn a_boss_is_material_only_the_box_with_it_has() {
    // b has a 6 x 5 x 2 boss on its top: 60 mm³ that only b has.
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 6, "width": 5, "height": 2, "corner": [5, 5, 10], "operation": "join", "targets": ["A (2)"]}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)", "color": true}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    assert_eq!(rs[0]["side"], "only_in_b");
    assert!(close(f(&rs[0]["volume_mm3"]), 60.0, 1e-9), "{}", rs[0]);
    assert!((f(&rs[0]["max_deviation_mm"]) - 2.0).abs() < 1e-6);
    assert!(close(f(&r["difference"]["volume_mm3"]), 60.0, 1e-6));
    // Coloured green: the boss's top and four sides, all of them beyond the tolerance; not a's top,
    // of which only the boss's footprint is. One undo step.
    assert_eq!(r["colored_faces"], 5, "{r}");
    let green = |s: &Session, body: &str| s.doc.appearances.faces.iter().filter(|x| x.body == body && x.look.color == [0x2f, 0x9e, 0x44]).count();
    assert_eq!((green(&s, "A (2)"), green(&s, "A")), (5, 0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.appearances.faces.len(), 0);
    // Own colours.
    let r = run(&mut s, "inspect.compare", json!({"color": {"only_in_b": "#0000ff"}}));
    assert_eq!(r["colored_faces"], 5);
    assert_eq!(s.doc.appearances.faces.iter().filter(|x| x.look.color == [0, 0, 255]).count(), 5);
}

#[test]
fn a_taller_box_has_a_slab_only_it_has() {
    // b is 5 mm taller on the same footprint: b − a is the slab z 20..25, 40 x 30 x 5 = 6000 mm³
    // at (20, 15, 22.5), sharing four side faces and the bottom with a. Exact, from the cut.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 25, "body_name": "B"}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "B"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    let g = &rs[0];
    assert_eq!((g["side"].as_str(), g["measured_by"].as_str()), (Some("only_in_b"), Some("boolean")), "{g}");
    assert!(close(f(&g["volume_mm3"]), 6000.0, 1e-9), "{g}");
    let c = &g["center"];
    assert!((f(&c[0]) - 20.0).abs() < 1e-9 && (f(&c[1]) - 15.0).abs() < 1e-9 && (f(&c[2]) - 22.5).abs() < 1e-9, "{g}");
    assert!((f(&g["bbox"]["min"][2]) - 20.0).abs() < 1e-6 && (f(&g["bbox"]["max"][2]) - 25.0).abs() < 1e-6, "{g}");
    assert!(close(f(&r["only_in_b"]["volume_mm3"]), 6000.0, 1e-9), "{r}");
    assert_eq!(f(&r["only_in_a"]["volume_mm3"]), 0.0);
    assert_eq!(r["warnings"], json!([]), "{r}");
}

/// A 100 x 60 sheet-metal plate with a 20 mm flange along y = 0 and a 5 mm hole at (x, 40).
fn bracket(s: &mut Session, name: &str, x: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} base")}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": format!("{name} base"), "body_name": name}));
    run(s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "body": name}));
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} hole")}));
    run(s, "sketch.circle.center", json!({"center": [x, 40], "diameter": 5}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": format!("{name} hole"), "through_all": true, "operation": "cut", "targets": [name]}));
}

#[test]
fn a_hole_moved_2_mm_leaves_two_crescents() {
    let mut s = Session::default();
    bracket(&mut s, "Before", 50.0);
    bracket(&mut s, "After", 52.0);
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    // Each is a disk of 2.5 mm radius less its overlap with the other, centres 2 mm apart, through
    // the 2.5 mm sheet: (π r² − 2 r² acos(d / 2r) + (d / 2) √(4 r² − d²)) · t.
    let (rr, d, t) = (2.5f64, 2.0f64, 2.5);
    let crescent = (std::f64::consts::PI * rr * rr - 2.0 * rr * rr * (d / (2.0 * rr)).det_acos() + d / 2.0 * (4.0 * rr * rr - d * d).sqrt()) * t;
    assert!((crescent - 24.316_34).abs() < 1e-4);
    for g in &rs {
        assert_eq!(g["measured_by"], "boolean", "{g}");
        assert!(close(f(&g["volume_mm3"]), crescent, 1e-6), "{g}");
        let c = &g["center"];
        assert!((f(&c[1]) - 40.0).abs() < 1e-6 && (f(&c[2]) - 1.25).abs() < 1e-6, "{g}");
        // Material only Before has is where After's hole is (beyond x = 51), and the reverse.
        match g["side"].as_str() {
            Some("only_in_a") => assert!(f(&c[0]) > 51.5, "{g}"),
            Some("only_in_b") => assert!(f(&c[0]) < 50.5, "{g}"),
            _ => panic!("{g}"),
        }
    }
    assert_ne!(rs[0]["side"], rs[1]["side"]);
    assert!(f(&r["difference"]["volume_mm3"]).abs() < 1e-3, "{}", r["difference"]);
    // Coloured: the hole walls, not the plate's faces, of which only the crescents deviate.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After", "color": true}));
    let n = r["colored_faces"].as_u64().unwrap_or(0) as usize;
    assert!((2..=8).contains(&n), "{r}");
    let looks = &s.doc.appearances.faces;
    assert_eq!(looks.len(), n);
    for l in looks {
        assert!(((l.point.x - 51.0).det_powi(2) + (l.point.y - 40.0).det_powi(2)).sqrt() < 4.0, "{:?}", l.point);
    }
}

#[test]
fn a_part_and_its_step_round_trips_are_identical() {
    // Curved faces too: a hole and a rounded edge.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 10, "base": [20, 15, 0], "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 3}));
    let dir = std::env::temp_dir().join(format!("solidcraft-compare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.step");
    run(&mut s, "file.export", json!({"path": path, "bodies": ["Part"]}));
    let mut inserted = Vec::new();
    for _ in 0..2 {
        let r = run(&mut s, "file.insert_step", json!({"path": path}));
        inserted.push(r["created_bodies"][0].as_str().unwrap().to_string());
    }
    let _ = std::fs::remove_dir_all(&dir);
    for (a, b) in [("Part", inserted[0].as_str()), (inserted[0].as_str(), inserted[1].as_str())] {
        let r = run(&mut s, "inspect.compare", json!({"a": a, "b": b}));
        assert_eq!(r["identical"], true, "{a} vs {b}: {r}");
        assert!(f(&r["deviation"]["max_mm"]) < 0.005, "{a} vs {b}: {}", r["deviation"]);
        assert!(f(&r["difference"]["volume_mm3"]).abs() < 0.05, "{a} vs {b}: {}", r["difference"]);
    }
}

/// With a body that encloses no volume (an open tube of four walls) the exact cut can't be made:
/// every region says so and gives no volume or centre, never an estimate, while the deviation,
/// which needs no cut, is still measured.
#[test]
fn a_region_the_cut_cannot_measure_has_no_volume_and_says_why() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Square", "distance": "10 mm", "name": "Tube", "body_name": "Tube"}));
    let r = run(&mut s, "inspect.compare", json!({"a": "Block", "b": "Tube"}));
    assert!(f(&r["deviation"]["max_mm"]).is_finite(), "{r}");
    let rs = regions(&r);
    assert!(!rs.is_empty(), "the tube lacks the block's top and bottom: {r}");
    for g in &rs {
        assert_eq!(g["measured_by"], "not measured", "{g}");
        assert!(g["volume_mm3"].is_null() && g["center"].is_null(), "{g}");
        assert!(g["not_measured"].as_str().is_some_and(|w| w.contains("encloses no volume")), "{g}");
    }
    assert!(r["only_in_a"]["volume_mm3"].is_null(), "{r}");
    assert!(r["verdict"].as_str().is_some_and(|v| v.contains("volume not measured")), "{r}");
}

#[test]
fn bad_parameters_are_refused() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "C"}));
    for p in [
        json!({}),
        json!({"a": "A"}),
        json!({"a": "A", "b": "A"}),
        json!({"a": "A", "b": "nope"}),
        json!({"a": "A", "b": 3}),
        json!({"a": "A", "b": "C", "tolerance": 0}),
        json!({"a": "A", "b": "C", "tolerance": -1}),
        json!({"a": "A", "b": "C", "tolerance": "a lot"}),
        json!({"a": "A", "b": "C", "tolerance": 1e300}),
        json!({"a": "A", "b": "C", "spacing": 0}),
        json!({"a": "A", "b": "C", "max_regions": 0}),
        json!({"a": "A", "b": "C", "max_points": 10}),
        json!({"a": "A", "b": "C", "color": "blue"}),
        json!({"a": "A", "b": "C", "color": {"only_in_a": "#12345"}}),
    ] {
        assert!(s.execute("inspect.compare", &p).is_err(), "{p}");
    }
    // Two selected bodies are the pair.
    s.selection = vec![crate::Sel::Body { name: "A".into() }, crate::Sel::Body { name: "C".into() }];
    let r = run(&mut s, "inspect.compare", json!({}));
    assert_eq!(r["a"]["name"], "A");
    assert_eq!(r["b"]["name"], "C");
    assert_eq!(r["only_in_a"]["regions"], 1, "{r}");
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), 12_000.0 - 125.0, 1e-9), "{r}");
    assert!(r["verdict"].as_str().unwrap_or_default().starts_with("1 region differs by more than 0.01 mm"), "{}", r["verdict"]);
}

/// A 40 x 20 x 5 plate at (`x`, 0, 0) with a 6 mm hole at (`hole`, 10) of its own.
fn plate(s: &mut Session, name: &str, x: f64, hole: f64) {
    run(s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [x, 0, 0], "operation": "new", "body_name": name}));
    run(s, "solid.hole", json!({"position": [x + hole, 10, 5], "diameter": 6, "targets": [name]}));
}

/// Three corners of a [`plate`] at the origin: (0, 0, 0), (40, 0, 0) and (0, 20, 0).
const CORNERS: [[f64; 3]; 3] = [[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [0.0, 20.0, 0.0]];

/// [`CORNERS`] turned by 30° about Z, then by 15° about X, then moved by (100, 7, -3).
fn turned_corners() -> [[f64; 3]; 3] {
    let ((sz, cz), (sx, cx)) = (30.0f64.to_radians().det_sin_cos(), 15.0f64.to_radians().det_sin_cos());
    CORNERS.map(|[x, y, z]| {
        let (x, y) = (cz * x - sz * y, sz * x + cz * y);
        [x + 100.0, cx * y - sx * z + 7.0, sx * y + cx * z - 3.0]
    })
}

/// The comparison `r` of two like parts: nothing differs once they are lined up.
fn assert_fits(r: &Value) {
    assert_eq!(r["identical"], true, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) < 1e-9, "{}", r["deviation"]);
    assert!(regions(r).is_empty() && r["warnings"] == json!([]), "{r}");
    assert!(f(&r["difference"]["center_of_mass_distance_mm"]) < 1e-9, "{}", r["difference"]);
    assert!(f(&r["alignment"]["point_error_mm"]) < 1e-9, "{}", r["alignment"]);
    assert_eq!(r["alignment"]["method"], "three_points");
}

/// #39284: the same plate 100 mm further along X differs everywhere as placed, and nowhere once
/// it is lined up. The comparison leaves the design, its undo steps and the view as they were.
#[test]
fn a_part_somewhere_else_is_lined_up() {
    let mut s = Session::default();
    plate(&mut s, "A", 0.0, 10.0);
    plate(&mut s, "B", 100.0, 10.0);
    let (doc, undo, inspect) = (s.doc.clone(), s.undo.len(), s.inspect());
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "B"}));
    assert!((f(&r["deviation"]["max_mm"]) - 100.0).abs() < 1e-9 && r["identical"] == false && r.get("alignment").is_none(), "{r}");
    let points_b = CORNERS.map(|[x, y, z]| [x + 100.0, y, z]);
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "B", "align": {"points_a": CORNERS, "points_b": points_b}}));
    assert_fits(&r);
    assert_eq!(r["alignment"], json!({"method": "three_points", "translation": [-100.0, 0.0, 0.0], "angle_deg": 0.0, "point_error_mm": 0.0}));
    // 40 · 20 · 5 less a cylinder of radius 3 and height 5.
    assert!(close(f(&r["b"]["volume_mm3"]), 4000.0 - 45.0 * std::f64::consts::PI, 1e-9), "{r}");
    assert!(r["verdict"].as_str().is_some_and(|v| v.ends_with("`B` lined up with `A` by three points")), "{}", r["verdict"]);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo && s.inspect() == inspect);
    let at = run(&mut s, "inspect.measure", json!({"bodies": ["B"]}));
    assert_eq!(at["bodies"][0]["bbox"]["min"], json!([100.0, 0.0, 0.0]), "{at}");
}

/// A part turned about two axes fits again, moved as a body or placed as a second occurrence. Its
/// turn is the one that undoes both: 1 + 2 cos θ = cz + cz·cx + cx.
#[test]
fn a_turned_part_is_lined_up() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "K"}))["component"].clone();
    plate(&mut s, "A", 0.0, 10.0);
    let placed = run(&mut s, "occurrence.copy", json!({"component": component}))["occurrence"].clone();
    run(&mut s, "solid.move", json!({"bodies": ["A"], "copy": true, "axis": [0, 0, 1], "angle": "30 deg"}));
    run(&mut s, "solid.move", json!({"bodies": ["A (2)"], "axis": [1, 0, 0], "angle": "15 deg", "translate": [100, 7, -3]}));
    run(&mut s, "occurrence.move", json!({"occurrence": placed, "axis": [0, 0, 1], "angle": "30 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": placed, "axis": [1, 0, 0], "angle": "15 deg", "translate": [100, 7, -3]}));
    let (cz, cx) = (30.0f64.to_radians().det_cos(), 15.0f64.to_radians().det_cos());
    let turn = ((cz + cz * cx + cx - 1.0) / 2.0).det_acos().to_degrees();
    let doc = s.doc.clone();
    for b in ["A (2)", "A (K:2)"] {
        let p = json!({"a": "A", "b": b, "align": {"points_a": CORNERS, "points_b": turned_corners()}});
        let r = run(&mut s, "inspect.compare", p);
        assert_fits(&r);
        assert!((f(&r["alignment"]["angle_deg"]) - turn).abs() < 1e-9, "{b}: {}", r["alignment"]);
        // The first corner moves back from (100, 7, -3).
        for (got, want) in r["alignment"]["translation"].as_array().unwrap().iter().zip([-100.0, -7.0, 3.0]) {
            assert!((f(got) - want).abs() < 1e-9, "{b}: {}", r["alignment"]);
        }
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
}

/// One hole 0.5 mm further along on the lined-up part: only the hole is reported, as the two
/// crescents between the circles, where the first body has it. Coloured, the second body's faces
/// take their colours where it is placed.
#[test]
fn a_moved_hole_is_all_a_lined_up_part_differs_by() {
    let mut s = Session::default();
    plate(&mut s, "A", 0.0, 10.0);
    plate(&mut s, "B", 100.0, 10.5);
    let align = json!({"points_a": CORNERS, "points_b": CORNERS.map(|[x, y, z]| [x + 100.0, y, z])});
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "B", "align": align, "color": true}));
    let rs = regions(&r);
    assert_eq!((rs.len(), r["identical"].as_bool()), (2, Some(false)), "{r}");
    // A disk of 3 mm radius less its overlap with one 0.5 mm away, through 5 mm.
    let (rr, d, t) = (3.0f64, 0.5f64, 5.0);
    let crescent = (std::f64::consts::PI * rr * rr - 2.0 * rr * rr * (d / (2.0 * rr)).det_acos() + d / 2.0 * (4.0 * rr * rr - d * d).sqrt()) * t;
    for g in &rs {
        assert!(g["measured_by"] == "boolean" && close(f(&g["volume_mm3"]), crescent, 1e-6), "{g}");
        for (k, [low, high]) in [[7.0, 13.5], [7.0, 13.0], [0.0, 5.0]].into_iter().enumerate() {
            assert!(f(&g["bbox"]["min"][k]) > low - 1e-6 && f(&g["bbox"]["max"][k]) < high + 1e-6, "{g}");
        }
    }
    assert_ne!(rs[0]["side"], rs[1]["side"]);
    assert!((f(&r["deviation"]["max_mm"]) - 0.5).abs() < 1e-3, "{}", r["deviation"]);
    let looks = &s.doc.appearances.faces;
    assert!(looks.iter().any(|l| l.body == "A") && looks.iter().any(|l| l.body == "B"));
    for l in looks {
        let x = if l.body == "A" { 10.0 } else { 110.5 };
        assert!((l.point.x - x).det_hypot(l.point.y - 10.0) < 3.0 + 1e-6, "{} {:?}", l.body, l.point);
    }
}

/// A part of one hand and its mirror image: whichever corners belong together, their points match
/// and the parts never do, as the copy is only turned.
#[test]
fn a_mirror_image_is_not_made_to_fit() {
    let mut s = Session::default();
    // A plate with a 10 x 6 x 5 block on one corner: no two of its directions are alike.
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 5, "body_name": "Left"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 5, "corner": [0, 0, 5], "operation": "join", "targets": ["Left"]}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Left"], "plane": "YZ"}));
    let right = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Left").expect("a mirrored body");
    for points_a in [CORNERS, [[0.0, 20.0, 5.0], [40.0, 20.0, 0.0], [40.0, 0.0, 5.0]]] {
        let points_b = points_a.map(|[x, y, z]| [-x, y, z]);
        let r = run(&mut s, "inspect.compare", json!({"a": "Left", "b": right, "align": {"points_a": points_a, "points_b": points_b}}));
        assert!(f(&r["alignment"]["point_error_mm"]) < 1e-9, "{}", r["alignment"]);
        assert!(r["identical"] == false && f(&r["deviation"]["max_mm"]) > 1.0 && !regions(&r).is_empty(), "{}", r["verdict"]);
    }
}

/// Points further apart on one body than on the other line up as well as they can, and the reply
/// says that they do not match: the second point is 2 mm short.
#[test]
fn points_that_do_not_match_are_warned_about() {
    let mut s = two_boxes();
    let points_b = [[0, 0, 0], [38, 0, 0], [0, 20, 0]];
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)", "align": {"points_a": CORNERS, "points_b": points_b}}));
    assert_eq!((f(&r["alignment"]["point_error_mm"]), r["identical"].as_bool()), (2.0, Some(true)), "{r}");
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.len() == 1 && warnings[0].as_str().is_some_and(|w| w.contains("do not match") && w.contains("2.0000 mm")), "{warnings:?}");
}

/// The volume of each crescent [`bracket`]s with holes 2 mm apart leave (as
/// `a_hole_moved_2_mm_leaves_two_crescents` works it out).
fn crescent() -> f64 {
    let (rr, d, t) = (2.5f64, 2.0f64, 2.5);
    (std::f64::consts::PI * rr * rr - 2.0 * rr * rr * (d / (2.0 * rr)).det_acos() + d / 2.0 * (4.0 * rr * rr - d * d).sqrt()) * t
}

/// Two brackets whose holes are 2 mm apart: one region only in each.
fn moved_hole() -> Session {
    let mut s = Session::default();
    bracket(&mut s, "Before", 50.0);
    bracket(&mut s, "After", 52.0);
    s
}

/// #22140 / #24537: a cut that runs past its work budget (two sweeps of one path a tenth of a
/// millimetre apart kept the kernel busy for minutes, then often failed) is stopped and falls back
/// to the mesh line-sampled volume estimate (`measured_by: "sampled"`). The other side's cut,
/// within its budget, still measures its own exactly (`measured_by: "boolean"`). A budget of one
/// check stops a cut at its first, the same on every machine, so the test needs no slow geometry.
#[test]
fn a_cut_past_its_work_budget_falls_back_to_sampled_volume() {
    let mut s = moved_hole();
    let r = super::with_cut_budgets([Some(1), None], || run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"})));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) > 0.5, "{}", r["deviation"]);
    for g in &rs {
        assert!(f(&g["max_deviation_mm"]) > 0.01 && f(&g["area_mm2"]) > 0.0, "{g}");
        match g["side"].as_str() {
            Some("only_in_a") => {
                assert_eq!(g["measured_by"], "sampled", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 0.05), "{g}");
                assert!(g["center"].is_array() && g["not_measured"].is_null(), "{g}");
                let c = &g["center"];
                assert!(f(&c[0]) > 51.5 && (f(&c[1]) - 40.0).abs() < 0.2 && (f(&c[2]) - 1.25).abs() < 0.2, "{g}");
            }
            Some("only_in_b") => {
                assert_eq!(g["measured_by"], "boolean", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 1e-6), "{g}");
            }
            _ => panic!("{g}"),
        }
    }
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), crescent(), 0.05), "{r}");
    assert!(close(f(&r["only_in_b"]["volume_mm3"]), crescent(), 1e-6), "{r}");
    let warned = |r: &Value, what: &str| r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains(what))));
    assert!(warned(&r, "the cut a − b was stopped at its work budget"), "{r}");
    assert!(warned(&r, "estimated by sampling"), "{r}");
    assert!(!warned(&r, "the cut b − a"), "{r}");
    assert!(r["verdict"].as_str().is_some_and(|v| v.contains("(sampled)")), "{r}");

    // Both cuts stopped: every region listed, both measured via sampled fallback.
    let r = super::with_cut_budgets([Some(1), Some(1)], || run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"})));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(rs.iter().all(|g| g["measured_by"] == "sampled" && close(f(&g["volume_mm3"]), crescent(), 0.05)), "{r}");
    assert!(warned(&r, "the cut a − b was stopped") && warned(&r, "the cut b − a was stopped"), "{r}");

    // The stopped cuts left the bodies and the kernel as they were: with the budgets it has, the
    // same comparison measures both crescents exactly.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    for g in &rs {
        assert_eq!(g["measured_by"], "boolean", "{g}");
        assert!(close(f(&g["volume_mm3"]), crescent(), 1e-6), "{g}");
    }
    assert!(!warned(&r, "the cut"), "{r}");
}

/// A cut whose work is cancelled stops and says so, not that it could not be made or ran out of
/// budget: the token over the design's work (the design closed, its job cancelled), or the watch
/// over an agent's request. Not stopped, the same cut is made again; with too small a budget, it
/// is stopped there.
#[test]
fn a_cancelled_cut_says_so_and_the_bodies_cut_again() {
    let s = moved_hole();
    let st = match s.world_state() {
        Ok(st) => st,
        Err(e) => panic!("{e}"),
    };
    let (Some(a), Some(b)) = (st.body("Before"), st.body("After")) else { panic!("the brackets are missing") };
    let (a, b) = (&a.body, &b.body);
    let budget = super::CutLimits { checks: super::cut_budget(a, b), time: super::CUT_TIME_LIMIT };
    assert!(budget.checks >= super::CUT_BUDGET_BASE);

    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let r = stop.within(|| super::cut_pieces(a, b, budget));
    assert!(matches!(r, Err(super::CutFailure::Cancelled)), "{r:?}");

    struct Cancelled;
    impl solidcraft_kernel::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let r = solidcraft_kernel::watch::watching(std::sync::Arc::new(Cancelled), || super::cut_pieces(a, b, budget));
    assert!(matches!(r, Err(super::CutFailure::Cancelled)), "{r:?}");

    let r = super::cut_pieces(a, b, super::CutLimits { checks: 1, ..budget });
    assert!(matches!(r, Err(super::CutFailure::OverBudget(1))), "{r:?}");

    if cfg!(not(target_arch = "wasm32")) {
        let r = super::cut_pieces(a, b, super::CutLimits { time: Duration::ZERO, ..budget });
        assert!(matches!(r, Err(super::CutFailure::OverTime(t)) if t.is_zero()), "{r:?}");
    }

    let pieces = match super::cut_pieces(a, b, budget) {
        Ok(p) => p,
        Err(e) => panic!("{e:?}"),
    };
    let volume: f64 = pieces.iter().map(|p| p.volume).sum();
    assert!(close(volume, crescent(), 1e-6), "{pieces:?}");
}

/// A cut past its time limit is stopped and says after how long; its regions fall back to
/// sampled volumes (`measured_by: "sampled"`), while the comparison still warns that the exact
/// cut was stopped. A zero limit stops each cut before it starts, so the test waits for no clock.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_cut_past_its_time_limit_falls_back_to_sampled_volume() {
    let mut s = moved_hole();
    let r = super::with_cut_time_limit(Duration::ZERO, || run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"})));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) > 0.5, "{}", r["deviation"]);
    for g in &rs {
        assert_eq!(g["measured_by"], "sampled", "{g}");
        assert!(close(f(&g["volume_mm3"]), crescent(), 0.05), "{g}");
        assert!(g["center"].is_array() && g["not_measured"].is_null() && f(&g["max_deviation_mm"]) > 0.01, "{g}");
    }
    let warnings = r["warnings"].as_array().map_or(0, |w| {
        w.iter().filter(|w| w.as_str().is_some_and(|w| w.contains("was stopped after 0 s") && w.contains("estimated by sampling"))).count()
    });
    assert_eq!(warnings, 2, "{r}");
    // The default limit leaves the same cuts to measure both crescents.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"}));
    assert!(regions(&r).iter().all(|g| g["measured_by"] == "boolean" && close(f(&g["volume_mm3"]), crescent(), 1e-6)), "{r}");
}

/// The timer that bounds a cut stops the work under it once its time has passed, and ends with
/// the work: work that finishes first is neither stopped nor kept waiting for the limit.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_cut_timer_stops_late_work_and_ends_with_quick_work() {
    let started = std::time::Instant::now();
    let (answer, late) = super::within_time(Duration::from_secs(30), || 7);
    assert_eq!((answer, late), (7, false));
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    // Work that checks for a stop, as the kernel does, until stopped (or 20 s, a failure).
    let (stopped, late) = super::within_time(Duration::from_millis(20), || {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    });
    assert!(stopped && late);
}

/// `measure_regions: false` makes no cut: the regions and deviations are given, every region's
/// volume is not measured because it was not asked for, and that is no warning.
#[test]
fn regions_not_asked_for_are_not_measured() {
    let mut s = moved_hole();
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After", "measure_regions": false}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) > 0.5, "{}", r["deviation"]);
    for g in &rs {
        assert_eq!(g["measured_by"], "not measured", "{g}");
        assert!(g["volume_mm3"].is_null() && g["center"].is_null() && f(&g["max_deviation_mm"]) > 0.01, "{g}");
        assert!(g["not_measured"].as_str().is_some_and(|w| w.starts_with("not asked (measure_regions: false)")), "{g}");
    }
    assert!(r["only_in_a"]["volume_mm3"].is_null() && r["only_in_b"]["volume_mm3"].is_null(), "{r}");
    assert!(r["warnings"].as_array().is_some_and(|w| !w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("not asked")))), "{r}");
    // true, the default, measures them.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After", "measure_regions": true}));
    assert!(regions(&r).iter().all(|g| g["measured_by"] == "boolean" && close(f(&g["volume_mm3"]), crescent(), 1e-6)), "{r}");
}

/// #22140: when a boolean cut fails (e.g. `certified_vertex_gaps`), closed bodies fall back to
/// the sampled mesh-containment volume (`measured_by: "sampled"`) with a warning instead of
/// returning `volume_mm3: null`, while any succeeding side still uses exact `boolean` volumes and
/// normal comparisons remain unaffected.
#[test]
fn a_failed_cut_falls_back_to_sampled_volume() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 10, "width": 8, "height": 0.5, "corner": [10, 10, 9.5], "operation": "cut", "targets": ["A (2)"]}));
    let r = super::with_cut_failures(
        [Some("SMLib boolean: boolean::topology_intersector::p1::certified_vertex_gaps: imprinting on a face failed"), None],
        || run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"})),
    );
    let schema = crate::schema::output_schema_for::<crate::schema::compare::Comparison>();
    let schema = schema.as_value();
    assert!(crate::schema::tests::conforms(schema, schema, &r), "{r} doesn't match {schema}");
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    let g = &rs[0];
    assert_eq!(g["side"], "only_in_a", "{g}");
    assert_eq!(g["measured_by"], "sampled", "{g}");
    assert!(g["not_measured"].is_null(), "{g}");
    assert!(close(f(&g["volume_mm3"]), 40.0, 0.05), "{g}");
    let c = &g["center"];
    assert!((f(&c[0]) - 15.0).abs() < 0.2 && (f(&c[1]) - 14.0).abs() < 0.2 && (f(&c[2]) - 9.75).abs() < 0.1, "{g}");
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), 40.0, 0.05), "{r}");
    assert!(
        r["warnings"].as_array().is_some_and(|w| w
            .iter()
            .any(|w| w.as_str().is_some_and(|w| w.contains("certified_vertex_gaps") && w.contains("estimated by sampling")))),
        "{r}"
    );
    assert!(r["verdict"].as_str().is_some_and(|v| v.contains("(sampled)") && v.contains("1 warning")), "{r}");

    // One side fails, the other succeeds: mixed `sampled` and `boolean` in one comparison.
    let mut m = moved_hole();
    let r = super::with_cut_failures([Some("certified_vertex_gaps"), None], || run(&mut m, "inspect.compare", json!({"a": "Before", "b": "After"})));
    assert!(crate::schema::tests::conforms(schema, schema, &r), "{r} doesn't match {schema}");
    for g in &regions(&r) {
        match g["side"].as_str() {
            Some("only_in_a") => {
                assert_eq!(g["measured_by"], "sampled", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 0.05), "{g}");
            }
            Some("only_in_b") => {
                assert_eq!(g["measured_by"], "boolean", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 1e-6), "{g}");
            }
            _ => panic!("{g}"),
        }
    }
    // Without a forced failure, exact B-rep behavior is preserved.
    let r = run(&mut m, "inspect.compare", json!({"a": "Before", "b": "After"}));
    assert!(regions(&r).iter().all(|g| g["measured_by"] == "boolean" && close(f(&g["volume_mm3"]), crescent(), 1e-6)), "{r}");
}

/// A cancelled cut stays `Unmeasured` (never falling back to `Sampled`).
#[test]
fn a_cancelled_cut_does_not_fall_back_to_sampled() {
    let s = moved_hole();
    let st = match s.world_state() {
        Ok(st) => st,
        Err(e) => panic!("{e}"),
    };
    let (Some(a), Some(b)) = (st.body("Before"), st.body("After")) else { panic!("the brackets are missing") };
    let mesh_tol = solidcraft_kernel::MeshTolerance::chord(0.0025);
    let mesh_a = a.body.mesh(&mesh_tol).unwrap();
    let mesh_b = b.body.mesh(&mesh_tol).unwrap();
    let c =
        solidcraft_geom::compare::compare(&mesh_a, &mesh_b, &solidcraft_geom::compare::CompareOptions::default(), &solidcraft_geom::compare::serial);
    assert_eq!(c.regions.len(), 2, "{:?}", c.regions);
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let (measures, notes) = stop.within(|| super::exact_regions(&a.body, &b.body, &c, c.spacing.max(0.01)));
    assert_eq!(measures.len(), 2);
    assert!(measures.iter().all(|m| matches!(m, super::RegionMeasure::Unmeasured)), "{measures:?}");
    assert_eq!(notes.iter().filter(|n| n.contains("was cancelled: its regions' volumes are not measured")).count(), 2, "{notes:?}");
}

/// A rod 5 m long and 1 mm across, compared with its copy at the finest tolerance (0.001 mm): a
/// closed body every face of which meshes, so nothing makes its measures less certain and there
/// is no warning. The rod's volume is π r² h = π × 0.5² × 5000 mm³; its faces are the wall and
/// the two ends, its edges the two rims and the wall's seam, its vertices one on each rim. The
/// kernel meshes no finer than a millionth of a body's size, so the rod's triangles lie further
/// from its wall than the quarter of the tolerance asked for (0.00025 mm): a sum of their volume
/// (3901.653 mm³) fell 25.3 mm³ short of the rod's, more than chord × area (3.93 mm³), and the
/// comparison called the rod open.
#[test]
fn a_closed_rod_compared_at_the_finest_tolerance_has_no_warning() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 5000, "axis": "Z", "body_name": "Rod"}));
    run(&mut s, "solid.move", json!({"bodies": ["Rod"], "translate": [0, 0, 0], "copy": true}));
    let r = run(&mut s, "inspect.compare", json!({"a": "Rod", "b": "Rod (2)", "tolerance": 0.001}));
    for side in ["a", "b"] {
        let m = &r[side];
        assert_eq!(m["closed"], true, "{m}");
        assert_eq!((m["faces"].as_i64(), m["edges"].as_i64(), m["vertices"].as_i64()), (Some(3), Some(3), Some(2)), "{m}");
        assert!(close(f(&m["volume_mm3"]), std::f64::consts::PI * 0.25 * 5000.0, 1e-9), "{m}");
    }
    assert_eq!(r["identical"], true, "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
}

/// A body whose comparison mesh leaves faces out (as a mesher that cannot mesh them does) is
/// read without them: a warning names it and how many faces, in words for one. The two boxes'
/// meshes, made as `inspect.compare` makes them, hold all six faces each and give no warning;
/// with the top of `A` and the top and an end of `A (2)` taken out, each box gets its own count.
#[test]
fn faces_the_comparison_mesh_leaves_out_make_a_warning() {
    let s = two_boxes();
    let st = s.model.state();
    let (Some(a), Some(b)) = (st.body("A"), st.body("A (2)")) else { panic!("the boxes are missing") };
    let chord = solidcraft_kernel::MeshTolerance::chord(0.0025);
    let (Ok(mesh_a), Ok(mesh_b)) = (a.body.mesh(&chord), b.body.mesh(&chord)) else { panic!("the boxes do not mesh") };
    assert_eq!((a.body.face_count(), b.body.face_count()), (6, 6));
    assert!(super::warnings([("A", a, &mesh_a), ("A (2)", b, &mesh_b)]).is_empty());
    let face_at = |body: &solidcraft_doc::ModelBody, at: [f64; 3]| match body.body.face_at_point(cad_values::Vec3::new(at[0], at[1], at[2])) {
        Ok(Some(f)) => u32::try_from(f).unwrap_or(u32::MAX),
        other => panic!("no face of {} at {at:?}: {other:?}", body.name),
    };
    let without = |mesh: &solidcraft_geom::Mesh, faces: &[u32]| {
        let mut kept = mesh.clone();
        let _ = kept.remap_faces(|f| Ok::<_, ()>((!faces.contains(&f)).then_some(f)));
        kept
    };
    let top = [20.0, 15.0, 10.0];
    let end = [40.0, 15.0, 5.0];
    let a_left = without(&mesh_a, &[face_at(a, top)]);
    let b_left = without(&mesh_b, &[face_at(b, top), face_at(b, end)]);
    assert_eq!(
        super::warnings([("A", a, &a_left), ("A (2)", b, &b_left)]),
        [
            "`A`: one of its faces does not mesh, so the comparison reads its surface without them and the regions near them are unreliable",
            "`A (2)`: 2 of its faces do not mesh, so the comparison reads its surface without them and the regions near them are unreliable",
        ]
    );
    assert_eq!(super::warnings([("A", a, &mesh_a), ("A (2)", b, &b_left)]).len(), 1);
}

#[test]
fn inspect_compare_stops_when_cancelled() {
    let mut s = moved_hole();
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let err = stop.within(|| s.execute("inspect.compare", &json!({"a": "Before", "b": "After"}))).unwrap_err();
    assert!(matches!(err, crate::EngineError::Cancelled(_)), "{err:?}");
}
