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

/// The one body's area and its kernel edge count.
fn patched(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    (body["area_mm2"].as_f64().unwrap(), body["kernel"]["edges"].as_u64().unwrap())
}

/// A circle of radius 10 drawn as two exact 3D arcs was patched as the polygon of the arcs'
/// display samples, 224 straight edges and 314.1181 mm² (#32991): the loop takes the arcs
/// themselves, and the patch is the disc, 100π, bounded by the two arcs.
#[test]
fn a_circle_of_two_3d_arcs_patches_as_the_exact_disc() {
    let disc = 100.0 * std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    run(&mut s, "sketch.arc3d", json!({ "start": [10, 0, 0], "through": [0, 10, 0], "end": [-10, 0, 0] }));
    run(&mut s, "sketch.arc3d", json!({ "start": [-10, 0, 0], "through": [0, -10, 0], "end": [10, 0, 0] }));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }));
    let p3 = si["profiles_3d"].as_array().unwrap();
    assert_eq!(p3.len(), 1, "{si}");
    assert!((p3[0]["area_mm2"].as_f64().unwrap() - disc).abs() < 1e-9, "{si}");
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0], "body_name": "P" }));
    let (area, edges) = patched(&mut s);
    assert!((area - disc).abs() < 1e-9, "{area}");
    assert_eq!(edges, 2, "the two arcs");
}

/// An exact arc closed by a 3D line, in a plane that is not the sketch's, drawn either way
/// round and either way up: the half disc, 50π, bounded by the arc and the line.
#[test]
fn a_3d_arc_closed_by_a_line_patches_as_the_exact_half_disc() {
    let half = 50.0 * std::f64::consts::PI;
    // The arc from one end over `top` to the other, in the plane through the x axis and `top`.
    for (from, top) in [(10.0, [0.0, 0.0, 10.0]), (-10.0, [0.0, 0.0, 10.0]), (10.0, [0.0, 6.0, -8.0]), (-10.0, [0.0, 6.0, -8.0])] {
        let mut s = crate::session();
        run(&mut s, "sketch.create3d", json!({ "name": "H" }));
        run(&mut s, "sketch.arc3d", json!({ "start": [from, 0, 0], "through": top, "end": [-from, 0, 0] }));
        run(&mut s, "sketch.line3d", json!({ "points": [[-from, 0, 0], [from, 0, 0]] }));
        run(&mut s, "sketch.finish", json!({}));
        let si = run(&mut s, "sketch.inspect", json!({ "sketch": "H" }));
        assert_eq!(si["profiles_3d"].as_array().unwrap().len(), 1, "from {from} over {top:?}: {si}");
        run(&mut s, "surface.patch", json!({ "sketch": "H", "profiles_3d": [0] }));
        let (area, edges) = patched(&mut s);
        assert!((area - half).abs() < 1e-9, "from {from} over {top:?}: {area}");
        assert_eq!(edges, 2, "from {from} over {top:?}: the arc and the line");
    }
}

/// `arc-loop-patch-0.64.0.sc` was saved by the SolidCraft 0.64.0 release CLI from the two-arc
/// circle above, patched as the polygon of the arcs' samples (#32991). Opened now, the rebuild
/// says the patch came out differently and keeps it as saved; Undo shows it rebuilt, the disc.
#[test]
fn a_3d_arc_loop_patched_by_0_64_0_says_it_came_out_differently() {
    let disc = 100.0 * std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/arc-loop-patch-0.64.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({ "path": path }));
    let (saved, edges) = patched(&mut opened);
    assert!((saved - 314.118_070_289_732).abs() < 1e-6 && edges == 224, "shown as 0.64.0 saved it at first: {saved}, {edges} edges");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    let (kept, edges) = patched(&mut opened);
    assert!((kept - saved).abs() < 1e-9 && edges == 224, "kept as saved: {kept}, {edges} edges");
    run(&mut opened, "edit.undo", json!({}));
    let (rebuilt, edges) = patched(&mut opened);
    assert!((rebuilt - disc).abs() < 1e-9 && edges == 2, "{rebuilt}, {edges} edges");
}

/// A plate with a hole of two 3D arcs, the rectangle drawn first: loop 0 stays the plate, as a
/// Patch saved by 0.69.0 has it, and does not turn into the plug that fits the hole (#36574).
#[test]
fn a_patch_of_the_first_loop_stays_on_the_plate_beside_an_arc_hole() {
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    run(&mut s, "sketch.line3d", json!({ "points": [[-20, -20, 0], [20, -20, 0], [20, 20, 0], [-20, 20, 0], [-20, -20, 0]] }));
    run(&mut s, "sketch.arc3d", json!({ "start": [5, 0, 0], "through": [0, 5, 0], "end": [-5, 0, 0] }));
    run(&mut s, "sketch.arc3d", json!({ "start": [-5, 0, 0], "through": [0, -5, 0], "end": [5, 0, 0] }));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0], "body_name": "P" }));
    let (area, edges) = patched(&mut s);
    // 40 × 40 less the disc of radius 5.
    assert!((area - (1600.0 - 25.0 * std::f64::consts::PI)).abs() < 1e-9, "{area}");
    assert_eq!(edges, 6, "four lines and two arcs");
}
