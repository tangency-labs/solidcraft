//! Planar 3D sketch loops as profiles (#741): the issue's pyramid repro through the commands —
//! `sketch.inspect` lists the tilted triangles, and `surface.patch` builds them in their planes.

use serde_json::{Value, json};
use solidcraft_engine::Session;

/// Triangle area: base 20, the apex 15 above the centre: ½·20·√325.
const TRI_AREA: f64 = 180.277_563_773_199_46;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The issue's repro sketch: a 20×20 square on XY with 3D lines from its corners to (0,0,15).
fn pyramid(legs: &[[[f64; 3]; 2]]) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({ "plane": "XY", "name": "S" }));
    run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [-10.0, -10.0], "p1": [10.0, 10.0] }));
    run(&mut s, "sketch.options", json!({ "sketch": "S", "sketch_3d": true }));
    for leg in legs {
        run(&mut s, "sketch.line3d", json!({ "points": [leg[0], leg[1]] }));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

const CORNERS: [[f64; 2]; 4] = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];

fn legs_to_apex() -> Vec<[[f64; 3]; 2]> {
    CORNERS.iter().map(|c| [[c[0], c[1], 0.0], [0.0, 0.0, 15.0]]).collect()
}

#[test]
fn the_issue_repro_lists_the_tilted_triangle() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({ "plane": "XY", "name": "S" }));
    run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [-10.0, -10.0], "p1": [10.0, 10.0] }));
    run(&mut s, "sketch.options", json!({ "sketch": "S", "sketch_3d": true }));
    run(&mut s, "sketch.line3d", json!({ "points": [[-10.0, -10.0, 0.0], [0.0, 0.0, 15.0]] }));
    run(&mut s, "sketch.line3d", json!({ "points": [[10.0, -10.0, 0.0], [0.0, 0.0, 15.0]] }));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "S" }));
    assert_eq!(si["profiles"].as_array().unwrap().len(), 1, "the square");
    let p3 = si["profiles_3d"].as_array().unwrap();
    assert_eq!(p3.len(), 1, "the triangle is listed: {si}");
    assert!((p3[0]["area_mm2"].as_f64().unwrap() - TRI_AREA).abs() < 1e-6);
    // The plane holds the apex and one outline edge: its normal is horizontal-ish and tilted.
    let normal = p3[0]["plane"]["normal"].as_array().unwrap().clone();
    let n: Vec<f64> = normal.iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((n.iter().map(|x| x * x).sum::<f64>() - 1.0).abs() < 1e-9, "unit normal: {n:?}");
}

#[test]
fn patching_the_pyramid_sides_builds_four_faces_in_their_planes() {
    let legs = legs_to_apex();
    let mut s = pyramid(&legs);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "S" }));
    assert_eq!(si["profiles_3d"].as_array().unwrap().len(), 4);
    let out = run(&mut s, "surface.patch", json!({ "sketch": "S", "profiles_3d": [0, 1, 2, 3] }));
    assert_eq!(out["bodies"].as_array().unwrap().len(), 4, "{out}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let areas: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["area_mm2"].as_f64().unwrap()).collect();
    assert_eq!(areas.len(), 4, "{m}");
    for a in &areas {
        assert!((a - TRI_AREA).abs() < 1e-4, "each side is the triangle: {areas:?}");
    }
}

#[test]
fn a_3d_loop_patch_leaves_the_sketch_plane_profiles_alone() {
    // Only one of the four sides is patched: the square (a 2D profile) must not be patched too.
    let legs = legs_to_apex();
    let mut s = pyramid(&legs);
    let out = run(&mut s, "surface.patch", json!({ "sketch": "S", "profiles_3d": [0] }));
    assert_eq!(out["bodies"].as_array().unwrap().len(), 1, "{out}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"].as_u64().unwrap(), 1);
}

#[test]
fn a_sketch_with_only_3d_loops_patches() {
    // A tilted square drawn entirely with 3D lines (no in-plane curves at all): the sketch has
    // no 2D profiles, and its one 3D loop patches.
    let corners = [[-6.0, -6.0, 0.0], [6.0, -6.0, 4.0], [6.0, 6.0, 4.0], [-6.0, 6.0, 0.0]];
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({ "plane": "XY", "name": "T" }));
    run(&mut s, "sketch.options", json!({ "sketch": "T", "sketch_3d": true }));
    for k in 0..4 {
        run(&mut s, "sketch.line3d", json!({ "points": [corners[k], corners[(k + 1) % 4]] }));
    }
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "T" }));
    assert_eq!(si["profiles"].as_array().unwrap().len(), 0);
    assert_eq!(si["profiles_3d"].as_array().unwrap().len(), 1);
    let out = run(&mut s, "surface.patch", json!({ "sketch": "T", "profiles_3d": [0] }));
    assert_eq!(out["bodies"].as_array().unwrap().len(), 1, "{out}");
    // The tilted square: sides 12 and √(12²+4²) → area 12·√160.
    let m = run(&mut s, "inspect.measure", json!({}));
    let area = m["total"]["area_mm2"].as_f64().unwrap();
    assert!((area - 12.0 * 160.0f64.sqrt()).abs() < 1e-4, "{area}");
}

#[test]
fn a_missing_3d_profile_index_is_refused() {
    let legs = legs_to_apex();
    let mut s = pyramid(&legs);
    let err = s.execute("surface.patch", &json!({ "sketch": "S", "profiles_3d": [9] })).unwrap_err();
    assert!(err.to_string().contains("profile"), "{err}");
}

/// A 3D sketch with one 3D polyline through `points` (a 3D line between each two in turn).
fn sketch_3d(points: &[[f64; 3]]) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    run(&mut s, "sketch.line3d", json!({ "points": points }));
    run(&mut s, "sketch.finish", json!({}));
    s
}

#[test]
fn the_issue_saddle_loop_lists_after_the_planar_loops_and_patches_with_one_face() {
    // #34059: a 20 mm square whose corners rise and fall 4 mm in turn lies in no plane.
    let mut s = sketch_3d(&[[0.0, 0.0, 0.0], [20.0, 0.0, 4.0], [20.0, 20.0, 0.0], [0.0, 20.0, 4.0], [0.0, 0.0, 0.0]]);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }));
    let p3 = si["profiles_3d"].as_array().unwrap();
    assert_eq!(p3.len(), 1, "{si}");
    assert_eq!((p3[0]["index"].as_u64(), p3[0]["planar"].as_bool()), (Some(0), Some(false)));
    assert_eq!(p3[0]["curves"].as_array().unwrap().len(), 4);
    let out = run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0], "body_name": "P" }));
    assert_eq!(out["bodies"].as_array().unwrap().len(), 1, "{out}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    assert_eq!((body["faces"].as_u64(), body["kernel"]["edges"].as_u64()), (Some(1), Some(4)), "{m}");
    // Between the lowest and highest corners, to the fill's tolerance (10⁻⁶ of the corners'
    // ball, 28.6 mm across: 2.9·10⁻⁵ mm).
    let z = |end: &str| body["bbox"][end][2].as_f64().unwrap();
    assert!(z("min") >= -3e-5 && z("max") <= 4.0 + 3e-5, "{m}");
}

#[test]
fn the_issue_five_curve_loop_patches_with_one_face() {
    let mut s = sketch_3d(&[[0.0, 0.0, 0.0], [20.0, 0.0, 4.0], [25.0, 12.0, 0.0], [10.0, 22.0, 4.0], [-4.0, 12.0, 0.0], [0.0, 0.0, 0.0]]);
    let out = run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    assert_eq!(out["bodies"].as_array().unwrap().len(), 1, "{out}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!((m["bodies"][0]["faces"].as_u64(), m["bodies"][0]["kernel"]["edges"].as_u64()), (Some(1), Some(5)), "{m}");
    // Between its lowest and highest corners (z 0 and 4), to the fill's tolerance.
    let z = |end: &str| m["bodies"][0]["bbox"][end][2].as_f64().unwrap();
    assert!(z("min") >= -4e-5 && z("max") <= 4.0 + 4e-5, "{m}");
}

#[test]
fn a_planar_loop_keeps_its_index_and_a_loop_in_no_plane_follows_it() {
    // The tilted square of `a_sketch_with_only_3d_loops_patches` and, apart from it, the saddle:
    // the planar loop is index 0 and patches as before; the saddle is index 1.
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    run(&mut s, "sketch.line3d", json!({ "points": [[50.0, 0.0, 0.0], [70.0, 0.0, 4.0], [70.0, 20.0, 0.0], [50.0, 20.0, 4.0], [50.0, 0.0, 0.0]] }));
    run(&mut s, "sketch.line3d", json!({ "points": [[-6.0, -6.0, 0.0], [6.0, -6.0, 4.0], [6.0, 6.0, 4.0], [-6.0, 6.0, 0.0], [-6.0, -6.0, 0.0]] }));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }));
    let p3 = si["profiles_3d"].as_array().unwrap();
    assert_eq!(p3.len(), 2, "{si}");
    assert!(p3[0]["area_mm2"].is_number() && p3[1]["planar"] == json!(false), "{si}");
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let area = run(&mut s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap();
    assert!((area - 12.0 * 160.0f64.sqrt()).abs() < 1e-4, "the tilted square, as before: {area}");
    let out = run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [1] }));
    assert_eq!(out["created_bodies"].as_array().unwrap().len(), 1, "{out}");
    let err = s.execute("surface.patch", &json!({ "sketch": "A", "profiles_3d": [2] })).unwrap_err();
    assert!(err.to_string().contains("has no 3D profile 2"), "{err}");
}

#[test]
fn a_3d_line_hanging_off_the_saddle_leaves_the_loop_as_it_is() {
    // The saddle and a 3D line from one of its corners away: the loop is still the four lines.
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    run(&mut s, "sketch.line3d", json!({ "points": [[0.0, 0.0, 0.0], [20.0, 0.0, 4.0], [20.0, 20.0, 0.0], [0.0, 20.0, 4.0], [0.0, 0.0, 0.0]] }));
    run(&mut s, "sketch.line3d", json!({ "points": [[20.0, 20.0, 0.0], [30.0, 30.0, 9.0]] }));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }));
    assert_eq!(si["profiles_3d"][0]["curves"].as_array().map(Vec::len), Some(4), "{si}");
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!((m["bodies"][0]["faces"].as_u64(), m["bodies"][0]["kernel"]["edges"].as_u64()), (Some(1), Some(4)), "{m}");
}
