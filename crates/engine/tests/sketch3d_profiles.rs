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

/// A 3D sketch `name` holding the closed loops `loops`, each a ring of corners drawn as 3D lines,
/// and the circles `circles` (centre, radius, in z = centre's z), each as two 3D arcs.
fn loops_sketch(s: &mut Session, name: &str, loops: &[&[[f64; 3]]], circles: &[([f64; 3], f64)]) {
    run(s, "sketch.create3d", json!({ "name": name }));
    for ring in loops {
        for k in 0..ring.len() {
            run(s, "sketch.line3d", json!({ "points": [ring[k], ring[(k + 1) % ring.len()]] }));
        }
    }
    for ([x, y, z], r) in circles {
        run(s, "sketch.arc3d", json!({ "start": [x + r, *y, *z], "through": [*x, y + r, *z], "end": [x - r, *y, *z] }));
        run(s, "sketch.arc3d", json!({ "start": [x - r, *y, *z], "through": [*x, y - r, *z], "end": [x + r, *y, *z] }));
    }
    run(s, "sketch.finish", json!({}));
}

/// The 20×20 square about the z axis at height `z`, its corners raised by `tilt`·x.
fn square_at(z: f64, tilt: f64) -> Vec<[f64; 3]> {
    [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]].iter().map(|[x, y]| [*x, *y, z + tilt * x]).collect()
}

fn body_volume(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({ "bodies": [name] }));
    m["bodies"][0]["volume_mm3"].as_f64().unwrap_or_else(|| panic!("{m}"))
}

/// The faces of body `name`, and how many of them are planes.
fn body_faces(s: &mut Session, name: &str) -> (u64, u64) {
    let m = run(s, "inspect.measure", json!({ "bodies": [name] }));
    let b = &m["bodies"][0];
    (b["faces"].as_u64().unwrap(), b["face_types"]["plane"].as_u64().unwrap_or(0))
}

fn near(got: f64, want: f64, what: &str) {
    near_to(got, want, 1e-9, what);
}

/// Within `rel` of `want`: a curved face's volume is measured to about 1e-6.
fn near_to(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= want.abs() * rel, "{what}: {got} vs {want}");
}

/// A solid loft through flat 3D sketch loops (#32026) runs through each loop's own curves in the
/// loop's own plane: squares 20×20 at z = 0 and 30 make the 12000 mm³ box with six planes,
/// as the planar loft of the same squares does; a square tilted by 8 mm across its width, raised
/// 30, the slanted prism of 400 × 30 = 12000 mm³ (Cavalieri); circles of radius 10 the cylinder
/// 3000π; a planar profile to a 3D loop the box; a square round a circle of radius 5 the box with
/// a round hole, 30·(400 − 25π). Undone, redone and reopened, the same.
#[test]
fn a_solid_loft_runs_through_flat_3d_sketch_loops_exactly() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    let loft =
        |s: &mut Session, a: Value, b: Value, name: &str| run(s, "solid.loft", json!({ "sections": [a, b], "operation": "new", "body_name": name }));
    let sketch = |name: &str| json!({ "sketch": name });

    // Each sketch has no profile in its own plane and one flat 3D loop: the section takes it.
    loops_sketch(&mut s, "Lo", &[&square_at(0.0, 0.0)], &[]);
    loops_sketch(&mut s, "Hi", &[&square_at(30.0, 0.0)], &[]);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "Hi" }));
    assert_eq!((si["profiles"].as_array().unwrap().len(), si["profiles_3d"].as_array().unwrap().len()), (0, 1), "{si}");
    loft(&mut s, sketch("Lo"), sketch("Hi"), "Box");
    near(body_volume(&mut s, "Box"), 12_000.0, "box");
    assert_eq!(body_faces(&mut s, "Box"), (6, 6));
    // Picked by index, the same.
    loft(&mut s, json!({ "sketch": "Lo", "profiles_3d": [0] }), json!({ "sketch": "Hi", "profiles_3d": [0] }), "Picked");
    near(body_volume(&mut s, "Picked"), 12_000.0, "picked");

    loops_sketch(&mut s, "TiltLo", &[&square_at(0.0, 0.4)], &[]);
    loops_sketch(&mut s, "TiltHi", &[&square_at(30.0, 0.4)], &[]);
    loft(&mut s, sketch("TiltLo"), sketch("TiltHi"), "Tilted");
    near(body_volume(&mut s, "Tilted"), 12_000.0, "tilted");
    assert_eq!(body_faces(&mut s, "Tilted"), (6, 6));

    loops_sketch(&mut s, "C0", &[], &[([0.0, 0.0, 0.0], 10.0)]);
    loops_sketch(&mut s, "C1", &[], &[([0.0, 0.0, 30.0], 10.0)]);
    loft(&mut s, sketch("C0"), sketch("C1"), "Cylinder");
    near_to(body_volume(&mut s, "Cylinder"), 3000.0 * PI, 1e-6, "cylinder");

    run(&mut s, "sketch.create", json!({ "plane": "XY", "name": "Flat" }));
    run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [-10.0, -10.0], "p1": [10.0, 10.0] }));
    run(&mut s, "sketch.finish", json!({}));
    loft(&mut s, sketch("Flat"), sketch("Hi"), "Mixed");
    near(body_volume(&mut s, "Mixed"), 12_000.0, "planar profile to a 3D loop");
    assert_eq!(body_faces(&mut s, "Mixed"), (6, 6));

    // The square round a circle: the loop with the hole is the section.
    loops_sketch(&mut s, "H0", &[&square_at(0.0, 0.0)], &[([0.0, 0.0, 0.0], 5.0)]);
    loops_sketch(&mut s, "H1", &[&square_at(30.0, 0.0)], &[([0.0, 0.0, 30.0], 5.0)]);
    let holed = |s: &mut Session, name: &str| -> usize {
        let si = run(s, "sketch.inspect", json!({ "sketch": name }));
        let loops = si["profiles_3d"].as_array().unwrap();
        loops.iter().position(|p| p["holes"].as_array().is_some_and(|h| !h.is_empty())).unwrap_or_else(|| panic!("{si}"))
    };
    let (h0, h1) = (holed(&mut s, "H0"), holed(&mut s, "H1"));
    loft(&mut s, json!({ "sketch": "H0", "profiles_3d": [h0] }), json!({ "sketch": "H1", "profiles_3d": [h1] }), "Holed");
    near_to(body_volume(&mut s, "Holed"), 30.0 * (400.0 - 25.0 * PI), 1e-6, "square with a round hole");

    let names = ["Box", "Picked", "Tilted", "Cylinder", "Mixed", "Holed"];
    let volumes: Vec<f64> = names.iter().map(|n| body_volume(&mut s, n)).collect();
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut again = crate::session_new(reopened);
    for (n, v) in names.iter().zip(&volumes) {
        near(body_volume(&mut s, n), *v, &format!("{n} after undo and redo"));
        near(body_volume(&mut again, n), *v, &format!("{n} reopened"));
    }
}

/// What a solid loft through 3D sketch loops refuses, changing nothing: a sketch with no profile
/// in its plane and two flat 3D loops (pick one), a loop it does not have, two loops in one
/// section, and `profiles`, `point` or `face` with `profiles_3d`. A sketch with a profile in its
/// own plane keeps it: the pyramid's square, not one of its triangles.
#[test]
fn a_solid_loft_through_3d_sketch_loops_refuses_what_it_cannot_build() {
    let mut s = crate::session();
    loops_sketch(&mut s, "Hi", &[&square_at(30.0, 0.0)], &[]);
    // Two squares side by side, apart.
    let right: Vec<[f64; 3]> = square_at(0.0, 0.0).iter().map(|[x, y, z]| [x + 40.0, *y, *z]).collect();
    loops_sketch(&mut s, "Two", &[&square_at(0.0, 0.0), &right], &[]);
    let refused = |s: &mut Session, first: Value, want: &str| {
        let saved = s.doc.to_json();
        let err = s.execute("solid.loft", &json!({ "sections": [first, { "sketch": "Hi" }], "operation": "new" })).unwrap_err().to_string();
        assert!(err.contains(want), "{err}");
        assert_eq!(s.doc.to_json(), saved, "{want}: nothing changed");
    };
    refused(&mut s, json!({ "sketch": "Two" }), "pick one with `profiles_3d");
    refused(&mut s, json!({ "sketch": "Two", "profiles_3d": [9] }), "has no 3D loop 9");
    refused(&mut s, json!({ "sketch": "Two", "profiles_3d": [0, 1] }), "one 3D loop");
    refused(&mut s, json!({ "sketch": "Two", "profiles": [0], "profiles_3d": [0] }), "not both");
    // An apex point or a body face beside a 3D loop would drop the loop: refused, before the
    // point or the face is looked for (neither is there).
    refused(&mut s, json!({ "sketch": "Two", "point": "p1", "profiles_3d": [9] }), "`point` or `profiles_3d`, not both");
    refused(&mut s, json!({ "face": [0.0, 0.0, 0.0], "profiles_3d": [0] }), "`face` or `profiles_3d`, not both");
    // Three sides of a square, one corner of it raised, bound nothing.
    let bent = bent_square(0.0, 2.0);
    run(&mut s, "sketch.create3d", json!({ "name": "Open" }));
    for k in 0..3 {
        run(&mut s, "sketch.line3d", json!({ "points": [bent[k], bent[k + 1]] }));
    }
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({ "sketch": "Open" }), "no closed profiles");
    // A quad with one corner 0.5 mm off the plane of the other three is no flat loop: it is listed
    // as a loop that lies in no plane (#34059), which a section takes by its `curves`.
    let bent = [[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.5], [-10.0, 10.0, 0.0]];
    loops_sketch(&mut s, "Bent", &[&bent], &[]);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "Bent" }));
    let listed = si["profiles_3d"].as_array().unwrap();
    assert!(listed.len() == 1 && listed[0]["planar"] == json!(false), "{si}");
    refused(&mut s, json!({ "sketch": "Bent", "profiles_3d": [0] }), "3D loop 0 of the section's sketch lies in no plane");

    // The pyramid's sketch has its square in its own plane: the section is the square, as before.
    let legs = legs_to_apex();
    let mut s = pyramid(&legs);
    loops_sketch(&mut s, "Hi", &[&square_at(30.0, 0.0)], &[]);
    run(&mut s, "solid.loft", json!({ "sections": [{ "sketch": "S" }, { "sketch": "Hi" }], "operation": "new", "body_name": "Box" }));
    near(body_volume(&mut s, "Box"), 12_000.0, "the pyramid's square");
}

/// The square of [`square_at`] with its corners alternately `a` up and `a` down: no flat loop.
fn bent_square(z: f64, a: f64) -> Vec<[f64; 3]> {
    square_at(z, 0.0).iter().zip([a, -a, a, -a]).map(|([x, y, z], d)| [*x, *y, z + d]).collect()
}

/// A solid loft through 3D sketch loops that are not flat (#32026), its corners straight above one
/// another so that its walls are upright and its volume is 400 mm² times the mean height between
/// its two ends. A square's corners 2 up and 2 down leave the end's mean height where it was, by
/// symmetry, so to the same 30 higher, to a flat 3D loop, to a planar profile and to a body's
/// face the volume is 400 · 30 = 12000. With one corner 0.5 up, the end's mean height is a quarter
/// of that up (0.125): 11950. The sections name only their sketches, or their curves in any order.
/// Six faces: a planar end is a plane, as the walls between two straight lines above one another
/// are. A cut through a block takes the same volume out. Undone, redone and reopened, the same.
#[test]
fn a_solid_loft_runs_through_3d_loops_that_are_not_flat() {
    let mut s = crate::session();
    loops_sketch(&mut s, "Lo", &[&bent_square(0.0, 2.0)], &[]);
    loops_sketch(&mut s, "Hi", &[&bent_square(30.0, 2.0)], &[]);
    loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "Lo" }));
    assert_eq!((si["profiles"].as_array().unwrap().len(), si["profiles_3d"].as_array().unwrap().len()), (0, 1), "{si}");
    assert_eq!(si["profiles_3d"][0]["planar"], json!(false), "{si}");
    let loft =
        |s: &mut Session, a: Value, b: Value, name: &str| run(s, "solid.loft", json!({ "sections": [a, b], "operation": "new", "body_name": name }));
    let sketch = |name: &str| json!({ "sketch": name });

    loft(&mut s, sketch("Lo"), sketch("Hi"), "Bent");
    near_to(body_volume(&mut s, "Bent"), 12_000.0, 1e-6, "bent to bent");
    assert_eq!(body_faces(&mut s, "Bent"), (6, 4));
    let picked = json!({ "sketch": "Lo", "curves": ["w3", "w1", "w4", "w2"] });
    loft(&mut s, picked, json!({ "sketch": "Hi", "curves": ["w1", "w2", "w3", "w4"] }), "Picked");
    near(body_volume(&mut s, "Picked"), body_volume(&mut s, "Bent"), "picked in another order, the same solid");
    loft(&mut s, sketch("Lo"), sketch("Level"), "Capped");
    near_to(body_volume(&mut s, "Capped"), 12_000.0, 1e-6, "bent to a flat 3D loop");
    assert_eq!(body_faces(&mut s, "Capped"), (6, 5));

    run(&mut s, "sketch.create", json!({ "plane": "XY", "offset": 30.0, "name": "Flat" }));
    run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [-10.0, -10.0], "p1": [10.0, 10.0] }));
    run(&mut s, "sketch.finish", json!({}));
    loft(&mut s, sketch("Lo"), sketch("Flat"), "Mixed");
    near_to(body_volume(&mut s, "Mixed"), 12_000.0, 1e-6, "bent to a planar profile");
    // To the underside of a block 30 above.
    run(&mut s, "solid.box", json!({ "length": 20, "width": 20, "height": 5, "corner": [-10, -10, 30], "body_name": "Lid" }));
    loft(&mut s, sketch("Lo"), json!({ "face": [0.0, 0.0, 30.0], "body": "Lid" }), "Under");
    near_to(body_volume(&mut s, "Under"), 12_000.0, 1e-6, "bent to a body's face");

    let corner = [[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.5], [-10.0, 10.0, 0.0]];
    loops_sketch(&mut s, "Corner", &[&corner], &[]);
    loft(&mut s, sketch("Corner"), sketch("Level"), "Raised");
    near_to(body_volume(&mut s, "Raised"), 11_950.0, 1e-6, "one corner raised");

    let names = ["Bent", "Picked", "Capped", "Mixed", "Under", "Raised"];
    let volumes: Vec<f64> = names.iter().map(|n| body_volume(&mut s, n)).collect();
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for (n, v) in names.iter().zip(&volumes) {
        near(body_volume(&mut s, n), *v, &format!("{n} after undo and redo"));
        near(body_volume(&mut again, n), *v, &format!("{n} reopened"));
    }

    // Cut out of a 40 × 40 block from 5 under the loft to 5 over it: 40 · 40 · 44 − 12000.
    let mut s = crate::session();
    loops_sketch(&mut s, "Lo", &[&bent_square(0.0, 2.0)], &[]);
    loops_sketch(&mut s, "Hi", &[&bent_square(30.0, 2.0)], &[]);
    run(&mut s, "solid.box", json!({ "length": 40, "width": 40, "height": 44, "corner": [-20, -20, -7] }));
    run(&mut s, "solid.loft", json!({ "sections": [sketch("Lo"), sketch("Hi")], "operation": "cut" }));
    let m = run(&mut s, "inspect.measure", json!({}));
    near_to(m["bodies"][0]["volume_mm3"].as_f64().unwrap(), 40.0 * 40.0 * 44.0 - 12_000.0, 1e-6, "the hollow in the block");
}

/// The faces of a loft through a loop that is not flat are named as any solid loft's: `start`,
/// `end` and each side by the curves it runs between. A round of radius 2 on an upper edge, 20
/// long between an upright wall and the flat end, takes off (1 − π/4) · 2² · 20.
#[test]
fn a_loft_through_a_bent_loop_names_its_faces_and_takes_a_round() {
    let mut s = crate::session();
    loops_sketch(&mut s, "Lo", &[&bent_square(0.0, 2.0)], &[]);
    loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
    run(&mut s, "solid.loft", json!({ "sections": [{ "sketch": "Lo" }, { "sketch": "Level" }], "operation": "new", "body_name": "B" }));
    let names = solidcraft_doc::naming::face_names(s.model.state().body("B").unwrap());
    assert_eq!(names.len(), 6, "{names:?}");
    for role in [":start", ":end", ":side:w1", ":side:w2", ":side:w3", ":side:w4"] {
        assert_eq!(names.iter().filter(|n| n.contains(role)).count(), 1, "{role}: {names:?}");
    }
    run(&mut s, "solid.fillet", json!({ "edges": [[0.0, -10.0, 30.0]], "radius": 2 }));
    let off = (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 20.0;
    near_to(body_volume(&mut s, "B"), 12_000.0 - off, 1e-6, "rounded");
}

/// What a solid loft through a loop that is not flat refuses, by name and changing nothing: guide
/// rails, a centerline, connectors, end angles, ends above g0, a section with a hole, an apex,
/// `curves` beside another way to name a section, curves that do not make one closed loop, and two
/// ends that pass through each other (which, sewn by hand, close into a solid that crosses itself).
/// A loop that loses a curve fails with what it lost.
#[test]
fn a_solid_loft_through_a_bent_loop_says_what_it_does_not_take() {
    let mut s = crate::session();
    loops_sketch(&mut s, "Lo", &[&bent_square(0.0, 2.0)], &[]);
    loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
    loops_sketch(&mut s, "Near", &[&bent_square(1.0, -2.0)], &[]);
    loops_sketch(&mut s, "Holed", &[&square_at(30.0, 0.0)], &[([0.0, 0.0, 30.0], 5.0)]);
    run(&mut s, "sketch.create3d", json!({ "name": "Rail" }));
    run(&mut s, "sketch.line3d", json!({ "points": [[-10.0, -10.0, 2.0], [-10.0, -10.0, 30.0]] }));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({ "plane": "XY", "offset": 30.0, "name": "Flat" }));
    run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [-10.0, -10.0], "p1": [10.0, 10.0] }));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "Holed" }));
    let holed = si["profiles_3d"].as_array().unwrap().iter().position(|p| p["holes"].as_array().is_some_and(|h| !h.is_empty())).unwrap();
    let refused = |s: &mut Session, sections: Value, more: Value, want: &str| {
        let saved = s.doc.to_json();
        let mut p = json!({ "sections": sections, "operation": "new" });
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let err = s.execute("solid.loft", &p).unwrap_err().to_string();
        assert!(err.contains(want), "{want}: {err}");
        assert_eq!(s.doc.to_json(), saved, "{want}: nothing changed");
    };
    let two = json!([{ "sketch": "Lo" }, { "sketch": "Level" }]);
    let rail = json!({ "sketch": "Rail", "curves": ["w1"] });
    refused(&mut s, two.clone(), json!({ "rails": [rail] }), "not supported yet: guide rails on a loft through a 3D sketch loop that is not flat");
    refused(
        &mut s,
        two.clone(),
        json!({ "centerline": rail }),
        "not supported yet: a centerline on a loft through a 3D sketch loop that is not flat",
    );
    let connector = json!([[{ "curve": "w1", "at": 0.5 }, { "curve": "w1", "at": 0.5 }]]);
    refused(&mut s, two.clone(), json!({ "connectors": connector }), "not supported yet: connectors on a loft");
    refused(&mut s, two.clone(), json!({ "leave": [{ "angle": 10 }, null] }), "not supported yet: end angles or strengths on a loft");
    refused(&mut s, two.clone(), json!({ "continuity": ["g0", "g1"] }), "not supported yet: ends above g0 on a loft");
    refused(&mut s, json!([{ "sketch": "Lo" }, { "sketch": "Holed", "profiles_3d": [holed] }]), json!({}), "loft section 2 has a hole");
    refused(&mut s, json!([{ "sketch": "Lo" }, { "sketch": "Near" }]), json!({}), "meet or pass through each other");
    let all = json!(["w1", "w2", "w3", "w4"]);
    let first = |sec: Value| json!([sec, { "sketch": "Level" }]);
    refused(&mut s, first(json!({ "sketch": "Lo", "curves": all, "profiles": [0] })), json!({}), "`profiles` or `curves`, not both");
    refused(&mut s, first(json!({ "sketch": "Lo", "curves": all, "profiles_3d": [0] })), json!({}), "`profiles_3d` or `curves`, not both");
    refused(&mut s, first(json!({ "sketch": "Flat", "curves": all, "point": "p1" })), json!({}), "`point` or `curves`, not both");
    refused(&mut s, first(json!({ "sketch": "Lo", "curves": ["w1", "w2", "w3"] })), json!({}), "do not make one closed loop");
    refused(&mut s, first(json!({ "sketch": "Lo", "curves": ["w1", "w9"] })), json!({}), "no curve `w9`");
    refused(&mut s, first(json!({ "sketch": "Lo", "curves": [] })), json!({}), "`curves` needs 1 to 1000 curve ids");

    run(&mut s, "solid.loft", json!({ "sections": two, "operation": "new", "body_name": "B" }));
    near_to(body_volume(&mut s, "B"), 12_000.0, 1e-6, "with none of them it builds");
    // With a side of the loop gone the loft fails, saying what it lost.
    run(&mut s, "sketch.edit", json!({ "sketch": "Lo" }));
    run(&mut s, "sketch.delete", json!({ "entities": ["w2"] }));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.model.results.last().unwrap().error.as_ref().map(ToString::to_string).unwrap_or_default();
    assert!(err.contains("no closed 3D loop through the curves w1, w2, w3, w4 any more (`w2` is not there)"), "{err}");
}

/// A 3D sketch of a 20 × 20 square at height `z` with one corner `rise` higher (an expression), and
/// a circle of radius 5 at its middle when `holed`.
fn raised_square(s: &mut Session, name: &str, z: f64, rise: &str, holed: bool) {
    lifted_square(s, name, z, "0 mm", rise, holed);
}

/// [`raised_square`] with the square, not its circle, another `lift` higher (an expression).
fn lifted_square(s: &mut Session, name: &str, z: f64, lift: &str, rise: &str, holed: bool) {
    let (low, high) = (format!("{z} mm + {lift}"), format!("{z} mm + {lift} + {rise}"));
    let c = [json!([-10, -10, low]), json!([10, -10, low]), json!([10, 10, high]), json!([-10, 10, low])];
    run(s, "sketch.create3d", json!({ "name": name }));
    for k in 0..4 {
        run(s, "sketch.line3d", json!({ "points": [c[k], c[(k + 1) % 4]] }));
    }
    if holed {
        run(s, "sketch.arc3d", json!({ "start": [5, 0, z], "through": [0, 5, z], "end": [-5, 0, z] }));
        run(s, "sketch.arc3d", json!({ "start": [-5, 0, z], "through": [0, -5, z], "end": [5, 0, z] }));
    }
    run(s, "sketch.finish", json!({}));
}

/// What the last feature of the timeline failed with and warns of.
fn last_says(s: &Session) -> (Option<String>, Option<String>) {
    let r = s.model.results.last().unwrap();
    (r.error.clone(), r.warning.clone())
}

/// A loft whose end can only be fitted loosely is made and says so: over a jagged loop of twelve
/// corners, about 195 across, the end lies about 0.0026 mm off, more than the 0.001 mm by which curves
/// may miss each other and still meet. So does one over five corners about 2860 across, whose end lies
/// about 0.0022 mm off, less than a millionth of its size. Between bent squares nothing is said.
#[test]
fn a_loft_says_when_its_end_lies_off_a_jagged_loop() {
    let mut s = crate::session();
    let loft = |s: &mut Session| run(s, "solid.loft", json!({ "sections": [{ "sketch": "Lo" }, { "sketch": "Hi" }], "operation": "new" }));
    loops_sketch(&mut s, "Lo", &[&bent_square(0.0, 2.0)], &[]);
    loops_sketch(&mut s, "Hi", &[&bent_square(30.0, 2.0)], &[]);
    loft(&mut s);
    assert_eq!(last_says(&s), (None, None));

    let mut s = crate::session();
    let low = [
        [99.0, 6.0, -15.0],
        [98.94, 6.08, -15.0],
        [75.0, 34.0, -12.0],
        [41.0, 84.0, -1.0],
        [0.0, 91.0, 5.0],
        [-60.0, 70.0, 7.0],
        [-92.0, 22.0, -6.0],
        [-81.0, -29.0, -17.0],
        [-46.0, -63.0, -2.0],
        [-5.0, -96.0, 15.0],
        [31.0, -84.0, -14.0],
        [78.0, -49.0, -9.0],
    ];
    loops_sketch(&mut s, "Lo", &[&low], &[]);
    loops_sketch(&mut s, "Hi", &[&low.map(|[x, y, _]| [x, y, 60.0])], &[]);
    loft(&mut s);
    let (error, warning) = last_says(&s);
    assert_eq!(error, None);
    let warning = warning.unwrap();
    assert!(warning.contains("end over section 1 lies about 0.00") && !warning.contains("section 2"), "{warning}");

    let mut s = crate::session();
    let large = [[1500.0, 0.0, -80.0], [460.0, 1430.0, -80.0], [-1210.0, 880.0, -80.0], [-1210.0, -880.0, 60.0], [460.0, -1430.0, -210.0]];
    loops_sketch(&mut s, "Lo", &[&large], &[]);
    loops_sketch(&mut s, "Hi", &[&large.map(|[x, y, _]| [x, y, 3000.0])], &[]);
    loft(&mut s);
    let (error, warning) = last_says(&s);
    assert_eq!(error, None);
    let warning = warning.unwrap();
    assert!(warning.contains("end over section 1 lies about 0.00") && !warning.contains("section 2"), "{warning}");
}

/// A loft whose end would run far past its loop is refused and says which section, how far and what to do. The six corners are 28 high, and a smooth surface through them
/// rises about 3 past them, over a tenth of that.
#[test]
fn a_loft_whose_end_would_run_far_past_its_loop_is_refused() {
    let mut s = crate::session();
    let low = [[75.0, 46.0, -16.0], [-5.0, 93.0, -14.0], [-47.0, 48.0, 14.0], [-73.0, -23.0, -16.0], [18.0, -95.0, -18.0], [52.0, -49.0, -6.0]];
    loops_sketch(&mut s, "Lo", &[&low], &[]);
    loops_sketch(&mut s, "Hi", &[&low.map(|[x, y, _]| [x, y, 60.0])], &[]);
    let sections = json!([{ "sketch": "Lo" }, { "sketch": "Hi" }]);
    let said = s.execute("solid.loft", &json!({ "sections": sections, "operation": "new" })).unwrap_err().to_string();
    assert!(said.contains("end over section 1 would run 3.0") && said.contains("make the section flatter or give it fewer turns"), "{said}");
}

/// A parameter that raises one corner of a loft's first section by b takes the loop from flat to
/// bent and back, in one loft: its lower end's mean height rises by b/4, so the volume to the flat
/// square 30 above is 400 · (30 − b/4), but for a term in b³. The end is a height over the loop's
/// mean plane, which leans by b√2/40, and the corners lie b/4 off that plane in turn: seen along
/// its normal they are shifted by b²√2/160 of the 20 wide square, so the end's part off the plane,
/// at most b/4 high, may come out by that share of itself: 400 · b/4 · b²√2/3200 < 0.05 b³. Made
/// while the loop is flat, and while it is bent.
#[test]
fn a_parameter_bends_a_lofts_loop_and_flattens_it_again() {
    for start in [0.0, 2.0] {
        let mut s = crate::session();
        run(&mut s, "parameters.change", json!({ "name": "b", "expression": format!("{start} mm") }));
        raised_square(&mut s, "Lo", 0.0, "b", false);
        loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
        let sections = json!([{ "sketch": "Lo" }, { "sketch": "Level" }]);
        run(&mut s, "solid.loft", json!({ "sections": sections, "operation": "new", "body_name": "B" }));
        for b in [start, 2.0, 0.0, -1.0, 0.0, 0.5] {
            run(&mut s, "parameters.change", json!({ "name": "b", "expression": format!("{b} mm") }));
            assert_eq!(last_says(&s), (None, None), "made at {start}, b = {b}");
            let (got, want) = (body_volume(&mut s, "B"), 400.0 * (30.0 - b / 4.0));
            assert!((got - want).abs() <= 1e-6 * want + 0.05 * (b * b * b).abs(), "made at {start}, b = {b}: {got} vs {want}");
            assert_eq!(body_faces(&mut s, "B"), (6, if b == 0.0 { 6 } else { 5 }), "made at {start}, b = {b}");
        }
    }
}

/// A bent loop drawn in a part that is then moved 10 up and turned a quarter about z, lofted at the
/// top level to a flat square at 30: from where the loop is shown, 400 · 20 = 8000.
#[test]
fn a_loft_goes_through_a_bent_loop_of_a_moved_part_where_it_is_shown() {
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({ "name": "Part", "grounded": false }));
    loops_sketch(&mut s, "Lo", &[&bent_square(0.0, 2.0)], &[]);
    run(&mut s, "component.activate", json!({ "component": "root" }));
    let turned = json!({ "occurrence": part["occurrence"], "translate": [0, 0, 10], "axis": [0, 0, 1], "angle": "90 deg" });
    run(&mut s, "occurrence.move", turned);
    run(&mut s, "component.capture_position", json!({}));
    loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
    run(&mut s, "solid.loft", json!({ "sections": [{ "sketch": "Lo" }, { "sketch": "Level" }], "operation": "new", "body_name": "B" }));
    near_to(body_volume(&mut s, "B"), 8_000.0, 1e-6, "from the moved part's loop");
    assert_eq!(body_faces(&mut s, "B"), (6, 5));
}

/// Two flat square loops with a round hole in each, 30 apart, lofted: 400 · 30 less 25π · 30. A
/// parameter then bends both outlines: a loop that is not flat takes no holes, so the loft is
/// refused, naming the curves of the hole, and no solid without the hole takes its place. Flat
/// again, it is back as it was. Reopened while bent, it is refused too.
#[test]
fn a_loft_is_refused_when_an_edit_bends_a_loop_with_a_hole() {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({ "name": "b", "expression": "0 mm" }));
    let mut sections = Vec::new();
    for (name, z) in [("Lo", 0.0), ("Hi", 30.0)] {
        raised_square(&mut s, name, z, "b", true);
        let si = run(&mut s, "sketch.inspect", json!({ "sketch": name }));
        let holed = si["profiles_3d"].as_array().unwrap().iter().position(|p| p["holes"].as_array().is_some_and(|h| !h.is_empty())).unwrap();
        sections.push(json!({ "sketch": name, "profiles_3d": [holed] }));
    }
    run(&mut s, "solid.loft", json!({ "sections": sections, "operation": "new", "body_name": "B" }));
    let holed = 30.0 * (400.0 - 25.0 * std::f64::consts::PI);
    near_to(body_volume(&mut s, "B"), holed, 1e-6, "flat, with the hole");
    assert_eq!(last_says(&s), (None, None));

    let refused = |s: &Session, when: &str| {
        let error = last_says(s).0.unwrap_or_default();
        assert!(error.contains("loft section 1 is a loop of `Lo` that is not flat with closed curves inside it (`w5`, `w6`)"), "{when}: {error}");
        assert!(s.model.state().body("B").is_none(), "{when}: a solid without the hole");
    };
    run(&mut s, "parameters.change", json!({ "name": "b", "expression": "2 mm" }));
    refused(&s, "bent");
    refused(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), "reopened");

    run(&mut s, "parameters.change", json!({ "name": "b", "expression": "0 mm" }));
    near_to(body_volume(&mut s, "B"), holed, 1e-6, "flat again");
    assert_eq!(last_says(&s), (None, None));
}

/// The same loft, where the parameter also lifts both outlines off their circles, by five times what
/// it bends them: 10 or 200 over circles that stay where they were (or under them), past the heights
/// the bent outlines take up. The section saves only the outline's curves, so nothing says that there
/// was a hole but the circle within the outline: the loft is refused, never made as a solid of
/// 400 · 30 without its hole. Undo brings the holed one back, and a design saved and opened again is
/// refused too.
#[test]
fn a_loft_is_refused_when_an_edit_lifts_its_bent_loops_off_their_holes() {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({ "name": "b", "expression": "0 mm" }));
    let mut sections = Vec::new();
    for (name, z) in [("Lo", 0.0), ("Hi", 30.0)] {
        lifted_square(&mut s, name, z, "5 * b", "b", true);
        sections.push(json!({ "sketch": name, "curves": ["w1", "w2", "w3", "w4"] }));
    }
    run(&mut s, "solid.loft", json!({ "sections": sections, "operation": "new", "body_name": "B" }));
    let holed = 30.0 * (400.0 - 25.0 * std::f64::consts::PI);
    near_to(body_volume(&mut s, "B"), holed, 1e-6, "flat, with the hole");

    let refused = |s: &Session, when: &str| {
        let error = last_says(s).0.unwrap_or_default();
        assert!(error.contains("loft section 1 is a loop of `Lo` that is not flat with closed curves inside it (`w5`, `w6`)"), "{when}: {error}");
        assert!(s.model.state().body("B").is_none(), "{when}: a solid without the hole");
    };
    for b in ["2 mm", "-2 mm", "40 mm"] {
        run(&mut s, "parameters.change", json!({ "name": "b", "expression": b }));
        refused(&s, b);
        refused(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), &format!("{b}, reopened"));
        run(&mut s, "edit.undo", json!({}));
        near_to(body_volume(&mut s, "B"), holed, 1e-6, "undone");
        assert_eq!(last_says(&s), (None, None), "{b}, undone");
    }
    run(&mut s, "edit.redo", json!({}));
    refused(&s, "done again");
}

/// A loop of a half circle of radius 10 and three lines, one corner 2 higher, and a circle of radius
/// 1 in it that comes within 0.002 of the half circle, or stays 1 from it: a hole both times. The
/// half circle bulges by up to 0.01 from chords drawn as coarsely as paths usually are, at the
/// middle of one (2.5° past the top) by 0.0095, so the circle would stick out of those.
#[test]
fn a_hole_close_to_a_bent_loops_curved_side_refuses_the_loft() {
    for clear in [0.002, 1.0] {
        let mut s = crate::session();
        run(&mut s, "sketch.create3d", json!({ "name": "S" }));
        run(&mut s, "sketch.arc3d", json!({ "start": [10, 0, 0], "through": [0, 10, 0], "end": [-10, 0, 0] }));
        let c = [[-10, 0, 0], [-10, -10, 2], [10, -10, 0], [10, 0, 0]];
        for k in 0..3 {
            run(&mut s, "sketch.line3d", json!({ "points": [c[k], c[k + 1]] }));
        }
        let (y, x) = cad_geom::det::sin_cos(92.5_f64.to_radians());
        let at = |out: f64, side: f64| [(9.0 - clear + out) * x - side * y, (9.0 - clear + out) * y + side * x, 0.0];
        run(&mut s, "sketch.arc3d", json!({ "start": at(0.0, -1.0), "through": at(1.0, 0.0), "end": at(0.0, 1.0) }));
        run(&mut s, "sketch.arc3d", json!({ "start": at(0.0, 1.0), "through": at(-1.0, 0.0), "end": at(0.0, -1.0) }));
        run(&mut s, "sketch.finish", json!({}));
        loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
        let bent = json!({ "sketch": "S", "curves": ["w1", "w2", "w3", "w4"] });
        let made = s.execute("solid.loft", &json!({ "sections": [bent, { "sketch": "Level" }], "operation": "new" }));
        let said = made.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(said.contains("closed curves inside it (`w5`, `w6`)"), "{clear}: {said}");
    }
}

/// A sketch with a square of 3D lines that is not flat and, in its own plane, a circle inside the
/// square and a rectangle beside it. A loft from the loop to that rectangle's profile is refused for
/// the circle, which is no part of the profile; without the circle nothing is said of a hole.
#[test]
fn a_profile_of_the_same_sketch_does_not_hide_a_hole_in_a_bent_loop() {
    for round in [true, false] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({ "plane": "XY", "name": "S" }));
        run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [30.0, -5.0], "p1": [40.0, 5.0] }));
        let side = run(&mut s, "sketch.inspect", json!({ "sketch": "S" }))["profiles"].as_array().unwrap().len();
        assert_eq!(side, 1);
        if round {
            run(&mut s, "sketch.circle.center", json!({ "center": [0.0, 0.0], "radius": 3.0 }));
        }
        run(&mut s, "sketch.options", json!({ "sketch": "S", "sketch_3d": true }));
        let bent = bent_square(0.0, 2.0);
        for k in 0..4 {
            run(&mut s, "sketch.line3d", json!({ "points": [bent[k], bent[(k + 1) % 4]] }));
        }
        run(&mut s, "sketch.finish", json!({}));
        let profile = json!({ "sketch": "S", "profiles": [{ "curves": ["l1", "l2", "l3", "l4"] }] });
        let loop_3d = json!({ "sketch": "S", "curves": ["w1", "w2", "w3", "w4"] });
        let made = s.execute("solid.loft", &json!({ "sections": [loop_3d, profile], "operation": "new" }));
        let said = made.err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(said.contains("closed curves inside it (`c"), round, "{round}: {said}");
    }
}

/// A square of 3D lines that is not flat and, in the sketch's own plane, an ellipse of half axes 8 and 4
/// turned by 17° whose farthest point along x, √(64 cos² 17° + 16 sin² 17°) = 7.7393 from its centre, is
/// at x = 10.002: it crosses the side at x = 10, so it is no hole and the loft is made, 400 · 30. (Its
/// polyline of 96 points gets to 10.0003 only, nearer than 0.001.) Moved 0.01 the other way it is
/// inside, and refuses the loft.
#[test]
fn an_ellipse_that_crosses_a_bent_loop_is_no_hole() {
    let (sin, cos) = cad_geom::det::sin_cos(17.0_f64.to_radians());
    let reach = (64.0 * cos * cos + 16.0 * sin * sin).sqrt();
    for (to, hole) in [(10.002, false), (9.992, true)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({ "plane": "XY", "name": "S" }));
        let x = to - reach;
        run(&mut s, "sketch.ellipse", json!({ "center": [x, 0.0], "major": [x + 8.0 * cos, 8.0 * sin], "minor_radius": 4.0 }));
        run(&mut s, "sketch.options", json!({ "sketch": "S", "sketch_3d": true }));
        let bent = bent_square(0.0, 2.0);
        for k in 0..4 {
            run(&mut s, "sketch.line3d", json!({ "points": [bent[k], bent[(k + 1) % 4]] }));
        }
        run(&mut s, "sketch.finish", json!({}));
        loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
        let bent = json!({ "sketch": "S", "curves": ["w1", "w2", "w3", "w4"] });
        let made = s.execute("solid.loft", &json!({ "sections": [bent, { "sketch": "Level" }], "operation": "new", "body_name": "B" }));
        if hole {
            let said = made.unwrap_err().to_string();
            assert!(said.contains("closed curves inside it ("), "{to}: {said}");
        } else {
            made.unwrap_or_else(|e| panic!("{to}: {e}"));
            near_to(body_volume(&mut s, "B"), 12_000.0, 1e-6, "past the ellipse");
        }
    }
}

/// A line drawn twice inside a bent square, there and back, goes round nothing: the loft is made,
/// 400 · 30. With a third line to a point beside it, and back from there, it is a triangle and a hole.
#[test]
fn a_line_drawn_twice_in_a_bent_loop_is_no_hole() {
    for tip in [None, Some([1.0, 4.0, 0.0])] {
        let mut s = crate::session();
        run(&mut s, "sketch.create3d", json!({ "name": "S" }));
        let bent = bent_square(0.0, 2.0);
        for k in 0..4 {
            run(&mut s, "sketch.line3d", json!({ "points": [bent[k], bent[(k + 1) % 4]] }));
        }
        let (a, b) = ([1.0, 1.0, 0.0], [4.0, 1.0, 0.0]);
        run(&mut s, "sketch.line3d", json!({ "points": [a, b] }));
        if let Some(tip) = tip {
            run(&mut s, "sketch.line3d", json!({ "points": [b, tip] }));
            run(&mut s, "sketch.line3d", json!({ "points": [tip, a] }));
        } else {
            run(&mut s, "sketch.line3d", json!({ "points": [b, a] }));
        }
        run(&mut s, "sketch.finish", json!({}));
        loops_sketch(&mut s, "Level", &[&square_at(30.0, 0.0)], &[]);
        let bent = json!({ "sketch": "S", "curves": ["w1", "w2", "w3", "w4"] });
        let made = s.execute("solid.loft", &json!({ "sections": [bent, { "sketch": "Level" }], "operation": "new", "body_name": "B" }));
        if tip.is_some() {
            let said = made.unwrap_err().to_string();
            assert!(said.contains("closed curves inside it (`w5`, `w6`, `w7`)"), "{said}");
        } else {
            made.unwrap_or_else(|e| panic!("{e}"));
            near_to(body_volume(&mut s, "B"), 12_000.0, 1e-6, "past the line");
        }
    }
}

/// The curves of a 3D sketch in the plane at height z: a line through two points, a spline through
/// more.
fn flat_sketch(s: &mut Session, name: &str, z: f64, curves: &[&[[f64; 2]]]) {
    run(s, "sketch.create3d", json!({ "name": name }));
    for pts in curves {
        let pts: Vec<[f64; 3]> = pts.iter().map(|[x, y]| [*x, *y, z]).collect();
        run(s, if pts.len() == 2 { "sketch.line3d" } else { "sketch.spline3d" }, json!({ "points": pts }));
    }
    run(s, "sketch.finish", json!({}));
}

/// The square of half side `h` about the origin, as four lines.
fn sides(h: f64) -> [[[f64; 2]; 2]; 4] {
    [[[-h, -h], [h, -h]], [[h, -h], [h, h]], [[h, h], [-h, h]], [[-h, h], [-h, -h]]]
}

/// A solid loft between the 3D loops `pick` names in two copies of the sketch `curves`, at
/// heights 0 and 30, is refused by name as using part of a curve, and changes nothing. If it is
/// built instead, the failure says what was built.
fn refuses_parts_of_curves(curves: &[&[[f64; 2]]], pick: impl Fn(&mut Session, &str) -> Value, want: &str) {
    let mut s = crate::session();
    flat_sketch(&mut s, "Lo", 0.0, curves);
    flat_sketch(&mut s, "Hi", 30.0, curves);
    let sections = [pick(&mut s, "Lo"), pick(&mut s, "Hi")];
    let saved = s.doc.to_json();
    match s.execute("solid.loft", &json!({ "sections": sections, "operation": "new", "body_name": "Wrong" })) {
        Ok(built) => {
            let measured = s.execute("inspect.measure", &json!({ "bodies": ["Wrong"] }));
            panic!("built {built}, measured {measured:?}");
        }
        Err(e) => {
            let e = e.to_string();
            assert!(e.contains(want) && e.contains("only part of a curve"), "{e}");
        }
    }
    assert_eq!(s.doc.to_json(), saved, "nothing changed");
}

/// Two splines that share both ends and cross between them: the sketch's one flat loop is a lobe
/// of the figure eight, from x = −20 to the crossing at x = 4. The two whole curves close too, as
/// the whole figure, which is no section: refused where the section names only the sketch.
#[test]
fn a_solid_loft_refuses_a_lobe_of_two_curves_that_cross() {
    let up = [[-20.0, 0.0], [-8.0, 8.0], [4.0, 0.0], [8.0, -4.0], [12.0, 0.0]];
    let down = up.map(|[x, y]: [f64; 2]| [x, -y]);
    refuses_parts_of_curves(&[&up, &down], |_, name| json!({ "sketch": name }), "flat 3D loop of Lo through w1, w2");
}

/// One closed spline that crosses itself: its lobe is refused, not lofted as the whole curve.
#[test]
fn a_solid_loft_refuses_a_lobe_of_a_curve_that_crosses_itself() {
    let own = [[12.0, 0.0], [8.0, 6.0], [0.0, 0.0], [-5.0, -4.0], [-8.0, 0.0], [-5.0, 4.0], [0.0, 0.5], [8.0, -6.0], [12.0, 0.0]];
    refuses_parts_of_curves(&[&own], |_, name| json!({ "sketch": name, "profiles_3d": [0] }), "flat 3D loop of Lo through w1");
}

/// Half of a square split by a line down its middle has half of two sides (CodeRabbit on #33026):
/// refused by name, not as curves that are not connected.
#[test]
fn a_solid_loft_refuses_half_of_a_divided_square() {
    let square = sides(10.0);
    let mut curves: Vec<&[[f64; 2]]> = square.iter().map(|l| &l[..]).collect();
    curves.push(&[[0.0, -10.0], [0.0, 10.0]]);
    refuses_parts_of_curves(&curves, |_, name| json!({ "sketch": name, "profiles_3d": [0] }), "flat 3D loop of Lo through");
}

/// A square round a figure eight: its holes are the figure's lobes, parts of curves too.
#[test]
fn a_solid_loft_refuses_holes_that_are_lobes_of_curves_that_cross() {
    let up = [[-20.0, 0.0], [-8.0, 8.0], [4.0, 0.0], [8.0, -4.0], [12.0, 0.0]];
    let down = up.map(|[x, y]: [f64; 2]| [x, -y]);
    let square = sides(30.0);
    let mut curves: Vec<&[[f64; 2]]> = square.iter().map(|l| &l[..]).collect();
    curves.extend([&up[..], &down[..]]);
    let holed = |s: &mut Session, name: &str| {
        let si = run(s, "sketch.inspect", json!({ "sketch": name }));
        let at = si["profiles_3d"].as_array().unwrap().iter().position(|p| p["holes"].as_array().is_some_and(|h| !h.is_empty()));
        json!({ "sketch": name, "profiles_3d": [at.unwrap_or_else(|| panic!("{si}"))] })
    };
    refuses_parts_of_curves(&curves, holed, "hole in the flat 3D loop of Lo through w5, w6");
}

/// A square with a triangle drawn on the middle of one side still has all of that side: the loft
/// through the square is the 20 × 20 × 30 box.
#[test]
fn a_solid_loft_takes_a_loop_other_curves_end_on() {
    let mut s = crate::session();
    let square = sides(10.0);
    let mut curves: Vec<&[[f64; 2]]> = square.iter().map(|l| &l[..]).collect();
    curves.extend([&[[10.0, -5.0], [18.0, 0.0]][..], &[[18.0, 0.0], [10.0, 5.0]][..]]);
    flat_sketch(&mut s, "Lo", 0.0, &curves);
    flat_sketch(&mut s, "Hi", 30.0, &curves);
    let pick = |s: &mut Session, name: &str| {
        let si = run(s, "sketch.inspect", json!({ "sketch": name }));
        let at = si["profiles_3d"].as_array().unwrap().iter().position(|p| p["area_mm2"].as_f64().is_some_and(|a| (a - 400.0).abs() < 1e-6));
        json!({ "sketch": name, "profiles_3d": [at.unwrap_or_else(|| panic!("{si}"))] })
    };
    let sections = [pick(&mut s, "Lo"), pick(&mut s, "Hi")];
    run(&mut s, "solid.loft", json!({ "sections": sections, "operation": "new", "body_name": "Box" }));
    near(body_volume(&mut s, "Box"), 12_000.0, "the square with a triangle on its side");
}

/// A solid loft section on a 3D sketch loop keeps its loop by the loop's curves: one more flat
/// loop drawn in the sketch afterwards, in another plane, may take the loop's place in the
/// sketch's list, and the loft still runs through it. A hole drawn with the sketch's own lines
/// in a loop of 3D lines is the section's hole. With a guide rail down a corner, g1 at both
/// ends, or a centerline up the middle, the box is the box.
#[test]
fn a_solid_loft_keeps_its_3d_loop_and_takes_rails_holes_and_g1_ends() {
    let mut s = crate::session();
    let loft = |s: &mut Session, p: Value| run(s, "solid.loft", p);
    loops_sketch(&mut s, "Lo", &[&square_at(0.0, 0.0)], &[]);
    loops_sketch(&mut s, "Hi", &[&square_at(30.0, 0.0)], &[]);
    loft(&mut s, json!({ "sections": [{ "sketch": "Lo" }, { "sketch": "Hi" }], "operation": "new", "body_name": "Box" }));
    near(body_volume(&mut s, "Box"), 12_000.0, "box");
    // A triangle leaning off the square's plane, its normal (−1, 0, 1)/√2: a second flat loop,
    // listed before the square (the loops go by their planes' normals), which moves to 1.
    run(&mut s, "sketch.edit", json!({ "sketch": "Lo" }));
    let tri = [[-40.0, 0.0, 0.0], [-40.0, 10.0, 0.0], [-30.0, 0.0, 10.0]];
    for k in 0..3 {
        run(&mut s, "sketch.line3d", json!({ "points": [tri[k], tri[(k + 1) % 3]] }));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.rollback", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "Lo" }));
    let loops = si["profiles_3d"].as_array().unwrap();
    assert_eq!(loops.len(), 2, "{si}");
    // The triangle's area is 50√2; the square's 400.
    near_to(loops[0]["area_mm2"].as_f64().unwrap(), 50.0 * std::f64::consts::SQRT_2, 1e-6, "the triangle first");
    near_to(loops[1]["area_mm2"].as_f64().unwrap(), 400.0, 1e-6, "the square moved on");
    near(body_volume(&mut s, "Box"), 12_000.0, "the box, through the square still");

    // A guide rail down one corner, and g1 at both ends: straight walls either way.
    loops_sketch(&mut s, "Lo2", &[&square_at(0.0, 0.0)], &[]);
    run(&mut s, "sketch.create3d", json!({ "name": "Rail" }));
    let rail = run(&mut s, "sketch.line3d", json!({ "points": [[-10.0, -10.0, 0.0], [-10.0, -10.0, 30.0]] }))["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    let sections = json!([{ "sketch": "Lo2" }, { "sketch": "Hi" }]);
    loft(&mut s, json!({ "sections": sections, "rails": [{ "sketch": "Rail", "curves": rail }], "operation": "new", "body_name": "Railed" }));
    near(body_volume(&mut s, "Railed"), 12_000.0, "with a rail");
    loft(&mut s, json!({ "sections": sections, "continuity": ["g1", "g1"], "operation": "new", "body_name": "Smooth" }));
    near_to(body_volume(&mut s, "Smooth"), 12_000.0, 1e-6, "g1 ends");
    // Along a centerline up the middle (XZ: its v is −z), as along any planar profile's.
    run(&mut s, "sketch.create", json!({ "plane": "XZ", "name": "Axis" }));
    run(&mut s, "sketch.line", json!({ "points": [[0.0, 0.0], [0.0, -30.0]], "ids": ["axis"] }));
    run(&mut s, "sketch.finish", json!({}));
    let centerline = json!({ "sketch": "Axis", "curves": ["axis"] });
    loft(&mut s, json!({ "sections": sections, "centerline": centerline, "operation": "new", "body_name": "Along" }));
    near_to(body_volume(&mut s, "Along"), 12_000.0, 1e-6, "along a centerline");

    // A square of 3D lines round a rectangle of the sketch's own lines, at z = 0 and 30.
    for (name, z) in [("H0", 0.0), ("H1", 30.0)] {
        run(&mut s, "sketch.create", json!({ "plane": "XY", "offset": z, "name": name }));
        run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [-4.0, -4.0], "p1": [4.0, 4.0] }));
        run(&mut s, "sketch.options", json!({ "sketch": name, "sketch_3d": true }));
        let sq = square_at(z, 0.0);
        for k in 0..4 {
            run(&mut s, "sketch.line3d", json!({ "points": [sq[k], sq[(k + 1) % 4]] }));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    let holed = |s: &mut Session, name: &str| -> usize {
        let si = run(s, "sketch.inspect", json!({ "sketch": name }));
        let loops = si["profiles_3d"].as_array().unwrap();
        loops.iter().position(|p| p["holes"].as_array().is_some_and(|h| !h.is_empty())).unwrap_or_else(|| panic!("{si}"))
    };
    let (h0, h1) = (holed(&mut s, "H0"), holed(&mut s, "H1"));
    loft(
        &mut s,
        json!({ "sections": [{ "sketch": "H0", "profiles_3d": [h0] }, { "sketch": "H1", "profiles_3d": [h1], "profiles": null }], "operation": "new", "body_name": "Framed" }),
    );
    near(body_volume(&mut s, "Framed"), 30.0 * (400.0 - 64.0), "a square round a square hole");
    assert_eq!(body_faces(&mut s, "Framed"), (10, 10));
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

/// The saddle of the issue (#34059) as a closed ring of points.
const SADDLE: [[f64; 3]; 5] = [[0.0, 0.0, 0.0], [20.0, 0.0, 4.0], [20.0, 20.0, 0.0], [0.0, 20.0, 4.0], [0.0, 0.0, 0.0]];

/// A flat right triangle of 3D lines apart from the saddle, 10 mm along x and 10 up: 50 mm².
const TRIANGLE: [[f64; 3]; 4] = [[40.0, 0.0, 0.0], [50.0, 0.0, 0.0], [40.0, 0.0, 10.0], [40.0, 0.0, 0.0]];

/// Runs `edits` in sketch A, then rebuilds the design to its end.
fn edit_a(s: &mut Session, edits: &[(&str, Value)]) {
    run(s, "sketch.edit", json!({ "sketch": "A" }));
    for (cmd, params) in edits {
        run(s, cmd, params.clone());
    }
    run(s, "sketch.finish", json!({}));
    run(s, "timeline.rollback", json!({}));
}

/// The curves of loop `i` of sketch A's `profiles_3d`, and whether it is a planar loop.
fn loop_of_a(s: &mut Session, i: usize) -> (Vec<String>, bool) {
    let si = run(s, "sketch.inspect", json!({ "sketch": "A" }));
    let l = &si["profiles_3d"][i];
    let curves = l["curves"].as_array().unwrap_or_else(|| panic!("no loop {i}: {si}"));
    (curves.iter().map(|c| c.as_str().unwrap().to_string()).collect(), l["planar"] != json!(false))
}

/// Why the design's last feature does not build, if it does not.
fn last_error(s: &Session) -> Option<String> {
    let id = s.doc.features.last().unwrap().id;
    s.model.result(id).and_then(|r| r.error.clone())
}

/// The saved 3D loops of the design's last feature, a Patch: by index, and by their curves.
fn saved_loops(s: &Session) -> (Vec<usize>, Vec<Vec<String>>) {
    match &s.doc.features.last().unwrap().kind {
        solidcraft_doc::FeatureKind::Patch { profiles_3d, spatial_loops, .. } => (profiles_3d.clone(), spatial_loops.clone()),
        other => panic!("{other:?}"),
    }
}

/// A patched loop that lies in no plane is that loop however the sketch's list is numbered: a flat
/// triangle drawn after the patch takes its index 0, one drawn before the saddle and deleted after
/// the patch gives it index 0 back, and the patch keeps its four edges and its area both times,
/// saved and reopened too. Before, the patch turned into the triangle, or failed.
#[test]
fn a_patched_saddle_stays_the_saddle_when_a_flat_triangle_is_drawn_or_deleted() {
    let mut s = sketch_3d(&SADDLE);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let (area, edges) = patched(&mut s);
    // The fill lies over the 20 mm square, and slopes.
    assert!(area > 400.0 && edges == 4, "{area}, {edges} edges");
    let (saddle, _) = loop_of_a(&mut s, 0);
    assert_eq!(saved_loops(&s), (Vec::new(), vec![saddle.clone()]), "kept by its curves");
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": TRIANGLE }))]);
    assert!(loop_of_a(&mut s, 0).1, "the triangle is loop 0 now");
    assert_eq!(loop_of_a(&mut s, 1), (saddle, false));
    assert_eq!(last_error(&s), None);
    let (now, edges) = patched(&mut s);
    assert!((now - area).abs() < 1e-9 && edges == 4, "the saddle still: {now} vs {area}, {edges} edges");
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(saved_loops(&again), saved_loops(&s));
    let (now, edges) = patched(&mut again);
    assert!((now - area).abs() < 1e-9 && edges == 4, "reopened: {now} vs {area}, {edges} edges");

    // The triangle first: the saddle is loop 1 when it is patched, and loop 0 after.
    let mut s = sketch_3d(&TRIANGLE);
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": SADDLE }))]);
    let (triangle, flat) = loop_of_a(&mut s, 0);
    assert!(flat);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [1] }));
    let (was, edges) = patched(&mut s);
    assert!((was - area).abs() < 1e-9 && edges == 4, "{was} vs {area}, {edges} edges");
    edit_a(&mut s, &[("sketch.delete", json!({ "entities": triangle }))]);
    assert!(!loop_of_a(&mut s, 0).1, "the saddle is loop 0 now");
    assert_eq!(last_error(&s), None);
    let (now, edges) = patched(&mut s);
    assert!((now - area).abs() < 1e-9 && edges == 4, "{now} vs {area}, {edges} edges");
}

/// Both kinds in one patch: the planar loop is saved by its index, as before, and the other by its
/// curves, whichever is picked first; the patches come planar loop first.
#[test]
fn a_patch_of_both_kinds_saves_the_planar_loop_by_index_and_the_other_by_its_curves() {
    let mut s = sketch_3d(&SADDLE);
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": TRIANGLE }))]);
    let (saddle, _) = loop_of_a(&mut s, 1);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [1, 0] }));
    assert_eq!(saved_loops(&s), (vec![0], vec![saddle]));
    let m = run(&mut s, "inspect.measure", json!({}));
    let area = |i: usize| m["bodies"][i]["area_mm2"].as_f64().unwrap();
    assert!((area(0) - 50.0).abs() < 1e-9 && area(1) > 400.0, "{m}");
}

/// A curve of the patched loop taken away, or drawn again as a new curve, is refused by name with
/// what to do about it, and never read as another loop; picking the loop again builds it.
#[test]
fn a_patched_saddle_with_a_curve_gone_is_refused_by_name() {
    let mut s = sketch_3d(&SADDLE);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let (area, _) = patched(&mut s);
    let (saddle, _) = loop_of_a(&mut s, 0);
    // A flat triangle stands by to be taken for it.
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": TRIANGLE })), ("sketch.delete", json!({ "entities": [saddle[1]] }))]);
    let refused = |s: &Session| {
        let e = last_error(s).expect("the patch is refused");
        assert!(e.contains(&saddle.join(", ")) && e.contains("pick the patch's loop again"), "{e}");
    };
    refused(&s);
    // The same line drawn again is another curve: the loop closes, but it is not the one picked.
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": [SADDLE[1], SADDLE[2]] }))]);
    let (redrawn, flat) = loop_of_a(&mut s, 1);
    assert!(!flat && redrawn.len() == 4 && !redrawn.contains(&saddle[1]), "{redrawn:?}");
    refused(&s);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [1], "body_name": "Again" }));
    assert_eq!(last_error(&s), None);
    let m = run(&mut s, "inspect.measure", json!({ "bodies": ["Again"] }));
    assert!((m["bodies"][0]["area_mm2"].as_f64().unwrap() - area).abs() < 1e-9, "{m}");
}

/// A curve of the patched loop split in two is followed as both pieces, as a sheet drawn along
/// curves follows them: the patch has five edges, still between the saddle's lowest and highest
/// corners (z 0 and 4, to the fill's tolerance of 2.9·10⁻⁵ mm). The loop is the same in space, so
/// the area is the same but for how the fill samples its sides: closer than to another surface on
/// the loop, Boundary's Coons patch, whose area is 0.008 mm² less. A third curve joining the
/// loop's corner leaves no loop that is the patch's own, and is refused.
#[test]
fn a_patched_saddle_follows_a_split_curve() {
    let mut s = sketch_3d(&SADDLE);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let (area, _) = patched(&mut s);
    let (saddle, _) = loop_of_a(&mut s, 0);
    // The first line runs over (10, 0) on the sketch's plane.
    edit_a(&mut s, &[("sketch.break", json!({ "curve": saddle[0], "points": [[10.0, 0.0]] }))]);
    assert_eq!(last_error(&s), None);
    assert_eq!(saved_loops(&s).1[0].len(), 5, "{:?}", saved_loops(&s));
    let (now, edges) = patched(&mut s);
    assert!((now - area).abs() < 0.008 && edges == 5, "{now} vs {area}, {edges} edges");
    let m = run(&mut s, "inspect.measure", json!({}));
    let z = |end: &str| m["bodies"][0]["bbox"][end][2].as_f64().unwrap();
    assert!(z("min") >= -3e-5 && z("max") <= 4.0 + 3e-5, "{m}");
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": [SADDLE[0], SADDLE[2]] }))]);
    let e = last_error(&s).expect("no loop is the patch's own");
    assert!(e.contains("another curve joins them"), "{e}");
}

/// A corner of the patched loop rounded is followed too: the loop is the four lines and the arc.
/// The two lines meet at 87.8°, so a 3 mm round takes about 9·(cot 43.9° − 0.8046) = 2.1 mm² off
/// the corner; the fill settles a little differently elsewhere.
#[test]
fn a_patched_saddle_follows_a_rounded_corner() {
    let mut s = sketch_3d(&SADDLE);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let (area, _) = patched(&mut s);
    let (saddle, _) = loop_of_a(&mut s, 0);
    edit_a(&mut s, &[("sketch.fillet", json!({ "a": saddle[0], "b": saddle[1], "radius": 3 }))]);
    assert_eq!(last_error(&s), None);
    let (rounded, flat) = loop_of_a(&mut s, 0);
    assert!(!flat && rounded.len() == 5, "{rounded:?}");
    let mut sorted = rounded;
    sorted.sort_unstable();
    assert_eq!(saved_loops(&s), (Vec::new(), vec![sorted]), "the arc is in the saved loop");
    let (now, edges) = patched(&mut s);
    assert!((area - now - 2.11).abs() < 0.7 && edges == 5, "{now} vs {area}, {edges} edges");
}

/// The saddle's two high corners moved down into the plane of the others: the same four curves
/// now close a planar loop, and the patch is the flat 20 mm square, 400 mm².
#[test]
fn a_patched_saddle_moved_into_a_plane_is_that_plane() {
    let mut s = sketch_3d(&SADDLE);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let (saddle, _) = loop_of_a(&mut s, 0);
    let down = |wire: &str, to: [f64; 3]| ("sketch.move3d", json!({ "wire": wire, "index": 1, "to": to }));
    edit_a(&mut s, &[down(&saddle[0], [20.0, 0.0, 0.0]), down(&saddle[2], [0.0, 20.0, 0.0])]);
    assert!(loop_of_a(&mut s, 0).1, "a planar loop now");
    assert_eq!(last_error(&s), None);
    let (area, edges) = patched(&mut s);
    assert!((area - 400.0).abs() < 1e-6 && edges == 4, "{area}, {edges} edges");
}

/// Two patched loops in no plane, the first then moved into one: the patch made again with the
/// loops where they are listed now, as Edit Feature does, still has both by their curves and in
/// their order, so the bodies keep their names and the first loop can be bent again. A flat loop
/// picked beside them is saved by its index, as in a new patch.
#[test]
fn a_patch_edited_while_its_loop_is_flat_keeps_the_loop_by_its_curves() {
    let second = SADDLE.map(|[x, y, z]| [x + 100.0, y, z + 5.0 * y / 20.0]);
    let mut s = sketch_3d(&SADDLE);
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": second }))]);
    let (a, b) = (loop_of_a(&mut s, 0).0, loop_of_a(&mut s, 1).0);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [1, 0], "name": "P" }));
    let saved = saved_loops(&s);
    assert_eq!(saved, (Vec::new(), vec![b.clone(), a.clone()]));
    let sizes = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap().iter();
        bodies.map(|b| (b["name"].as_str().unwrap().to_string(), b["area_mm2"].as_f64().unwrap())).collect::<Vec<_>>()
    };
    let before = sizes(&mut s);
    let heights = |z: f64| [(0, [20.0, 0.0, z]), (2, [0.0, 20.0, z])];
    let moved = |s: &mut Session, z: f64| {
        let to = heights(z).map(|(k, to)| ("sketch.move3d", json!({ "wire": a[k], "index": 1, "to": to })));
        edit_a(s, &to);
    };
    moved(&mut s, 0.0);
    assert_eq!((loop_of_a(&mut s, 0), loop_of_a(&mut s, 1)), ((a.clone(), true), (b.clone(), false)));
    let flat = sizes(&mut s);
    assert!((flat[1].1 - 400.0).abs() < 1e-6, "{flat:?}");
    let again = |s: &mut Session, loops: Value| {
        let params = json!({ "sketch": "A", "profiles_3d": loops, "name": "P" });
        run(s, "timeline.redefine", json!({ "feature": "P", "command": "surface.patch", "params": params }));
    };
    again(&mut s, json!([1, 0]));
    assert_eq!(saved_loops(&s), saved, "the same loops, the same way");
    assert_eq!(sizes(&mut s), flat);
    moved(&mut s, 4.0);
    assert_eq!(last_error(&s), None);
    assert_eq!(sizes(&mut s), before);

    // Flat again, with a flat triangle beside it that the patch takes too.
    moved(&mut s, 0.0);
    edit_a(&mut s, &[("sketch.line3d", json!({ "points": TRIANGLE }))]);
    let triangle = usize::from(loop_of_a(&mut s, 0).0 == a);
    assert!(loop_of_a(&mut s, 1 - triangle).0 == a && loop_of_a(&mut s, triangle).1 && loop_of_a(&mut s, 2).0 == b);
    again(&mut s, json!([2, 1 - triangle, triangle]));
    assert_eq!(saved_loops(&s), (vec![triangle], saved.1));
}

/// The saddle's corners moved so that the four curves cross in the plane z = 0 (a bow tie, its
/// first and third lines crossing): they bound no one face, so the patch is refused by name, not
/// built on a boundary that crosses itself; nor does the list offer those four curves as a loop.
#[test]
fn a_patched_saddle_moved_into_a_bow_tie_is_refused() {
    let mut s = sketch_3d(&SADDLE);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    let (saddle, _) = loop_of_a(&mut s, 0);
    let to = |wire: &str, to: [f64; 3]| ("sketch.move3d", json!({ "wire": wire, "index": 1, "to": to }));
    // (0, 0), (20, 20), (20, 0), (0, 20). The third corner first: the second goes where that was.
    edit_a(&mut s, &[to(&saddle[1], [20.0, 0.0, 0.0]), to(&saddle[0], [20.0, 20.0, 0.0]), to(&saddle[2], [0.0, 20.0, 0.0])]);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }));
    let listed = si["profiles_3d"].as_array().unwrap();
    assert!(listed.iter().all(|l| l["area_mm2"].is_number() && l["curves"].as_array().unwrap().len() == 3), "{si}");
    let e = last_error(&s).expect("refused");
    assert!(e.contains(&saved_loops(&s).1[0].join(", ")) && e.contains("pick the patch's loop again"), "{e}");
}

/// A Loft reads the list a Patch does: a loop that lies in no plane is there, after the flat ones,
/// and as a section it is refused for what it is. The flat loop keeps its index beside it.
#[test]
fn a_loft_section_on_a_loop_in_no_plane_is_refused_by_name() {
    let mut s = crate::session();
    loops_sketch(&mut s, "Lo", &[&SADDLE[..4]], &[]);
    loops_sketch(&mut s, "Both", &[&SADDLE[..4], &square_at(50.0, 0.0)], &[]);
    loops_sketch(&mut s, "Hi", &[&square_at(80.0, 0.0)], &[]);
    let mut section = |of: Value| s.execute("solid.loft", &json!({ "sections": [of, { "sketch": "Hi", "profiles_3d": [0] }], "operation": "new" }));
    for (sketch, i) in [("Lo", 0), ("Both", 1)] {
        let e = section(json!({ "sketch": sketch, "profiles_3d": [i] })).unwrap_err().to_string();
        assert!(e.contains(&format!("3D loop {i} of the section's sketch lies in no plane")), "{e}");
    }
    let e = section(json!({ "sketch": "Both", "profiles_3d": [2] })).unwrap_err().to_string();
    assert!(e.contains("has no 3D loop 2 (it has 2"), "{e}");
    section(json!({ "sketch": "Both", "profiles_3d": [0] })).unwrap();
    // 20 × 20 from z = 50 to 80.
    let m = run(&mut s, "inspect.measure", json!({}));
    near(m["bodies"][0]["volume_mm3"].as_f64().unwrap(), 12_000.0, "between the flat loops");
}

/// The saddle drawn in a component that is then placed by (x, y, z) → (20 − y, 30 + x, 40 + z), and
/// patched from the design's root: the patch lies on the loop where it is shown, x 0…20, y 30…50
/// and z 40…44, to the fill's tolerance.
#[test]
fn a_saddle_in_a_moved_component_is_patched_where_it_is_shown() {
    let mut s = crate::session();
    let c = run(&mut s, "component.create", json!({ "name": "Part", "grounded": false }));
    let (component, occurrence) = (c["component"].clone(), c["occurrence"].clone());
    run(&mut s, "component.activate", json!({ "component": component }));
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    run(&mut s, "sketch.line3d", json!({ "points": SADDLE }));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({ "component": "root" }));
    run(&mut s, "occurrence.move", json!({ "occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg", "translate": [20, 30, 40] }));
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    assert_eq!(last_error(&s), None);
    let m = run(&mut s, "inspect.measure", json!({}));
    let bbox = &m["bodies"][0]["bbox"];
    for (end, corner) in [("min", [0.0, 30.0, 40.0]), ("max", [20.0, 50.0, 44.0])] {
        for (k, want) in corner.iter().enumerate() {
            let got = bbox[end][k].as_f64().unwrap();
            assert!((got - want).abs() < 4e-5, "{end} {k}: {got} vs {want}: {m}");
        }
    }
}

/// A planar loop is still saved by its index, and an index is only ever a planar loop's: the
/// tilted square bent out of its plane after it was patched is refused, as before, and says why.
#[test]
fn a_planar_loop_bent_after_it_was_patched_is_refused() {
    let square = [[-6.0, -6.0, 0.0], [6.0, -6.0, 4.0], [6.0, 6.0, 4.0], [-6.0, 6.0, 0.0], [-6.0, -6.0, 0.0]];
    let mut s = sketch_3d(&square);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0] }));
    assert_eq!(saved_loops(&s), (vec![0], Vec::new()));
    let (curves, _) = loop_of_a(&mut s, 0);
    edit_a(&mut s, &[("sketch.move3d", json!({ "wire": curves[0], "index": 1, "by": [0.0, 0.0, 3.0] }))]);
    assert!(!loop_of_a(&mut s, 0).1, "in no plane now");
    let e = last_error(&s).expect("refused");
    assert!(e.contains("has no 3D profile 0 that lies in a plane any more"), "{e}");
}

/// `patch-planar-3d-loop-0.69.0.sc` and `-0.71.0.sc` were saved by those release CLIs: a 3D sketch
/// with a saddle (which neither lists) and a tilted square, 12 by √(12² + 4²), patched as planar
/// loop 0. Each opens and builds as it did, its loop still saved by index, and nothing is said to
/// have come out differently.
#[test]
fn a_planar_3d_loop_patched_by_a_release_opens_and_builds_as_before() {
    let square = 12.0 * 160.0f64.sqrt();
    for version in ["0.69.0", "0.71.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/patch-planar-3d-loop-{version}.sc"));
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({ "path": path }));
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{version}: {said}");
        assert_eq!(last_error(&opened), None, "{version}");
        assert_eq!(saved_loops(&opened), (vec![0], Vec::new()), "{version}");
        let (area, edges) = patched(&mut opened);
        assert!((area - square).abs() < 1e-9 && edges == 4, "{version}: {area} vs {square}, {edges} edges");
        let mut rebuilt = crate::session_new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
        let (area, edges) = patched(&mut rebuilt);
        assert!((area - square).abs() < 1e-9 && edges == 4, "{version} rebuilt: {area} vs {square}, {edges} edges");
    }
}

/// `loft-ring-on-mesh-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the four sides of
/// a 20 × 20 square projected onto a mesh plate's top, so each is a linked 3D curve known only as
/// points (a mesh has no exact curve), lofted as a closed ring to a square sketched 30 above. It
/// has a wall for each side drawn, four planes of 20 × 30. Opened now, the recheck finds the same
/// (from the review of #33026: a wall for each stretch between points came out differently).
#[test]
fn a_closed_loft_through_curves_known_only_as_points_saved_by_0_69_0_comes_out_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-ring-on-mesh-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({ "path": path }));
    let walls = |s: &mut Session, body: &str| {
        let m = run(s, "inspect.measure", json!({ "bodies": [body] }));
        near(m["bodies"][0]["area_mm2"].as_f64().unwrap(), 2400.0, body);
        body_faces(s, body)
    };
    assert_eq!(walls(&mut opened, "Body1"), (4, 4), "as 0.69.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert_eq!(walls(&mut opened, "Body1"), (4, 4), "rechecked");
    // The same loft made here has the same walls.
    let sections = json!([{ "sketch": "Ring", "curves": ["w1", "w2", "w3", "w4"] }, { "sketch": "Top" }]);
    run(&mut opened, "surface.loft", json!({ "sections": sections, "body_name": "Again" }));
    assert_eq!(walls(&mut opened, "Again"), (4, 4), "built here");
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

/// A 3D sketch `A` with a closed square of each side in `sides`, 100 mm apart along X, and the wires each is made of.
fn squares(sides: &[f64]) -> (Session, Vec<Value>) {
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    let wires = sides
        .iter()
        .enumerate()
        .map(|(k, side)| {
            let x = 100.0 * k as f64;
            let made = run(&mut s, "sketch.line3d", json!({ "points": [[x, 0, 0], [x + side, 0, 0], [x + side, side, 0], [x, side, 0], [x, 0, 0]] }));
            made["created"]["wires"].clone()
        })
        .collect();
    run(&mut s, "sketch.finish", json!({}));
    (s, wires)
}

fn delete(s: &mut Session, entities: &Value) {
    run(s, "sketch.edit", json!({ "sketch": "A" }));
    run(s, "sketch.delete", json!({ "entities": entities }));
    run(s, "sketch.finish", json!({}));
}

/// The error on the last feature, the patch.
fn patch_error(s: &Session) -> Option<String> {
    s.model.results.last().unwrap().error.as_ref().map(|e| e.to_string())
}

/// A patch stays on the loop it was made on when a loop listed before it is deleted, also after it
/// is edited, and when the deletion is undone (#36913).
#[test]
fn a_patch_stays_on_its_3d_loop_when_another_is_deleted() {
    let (mut s, wires) = squares(&[40.0, 10.0, 20.0]);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [1], "body_name": "P", "name": "Patch1" }));
    let holds = |s: &mut Session, when: &str| {
        assert_eq!(patch_error(s), None, "{when}");
        let (area, _) = patched(s);
        assert!((area - 100.0).abs() < 1e-9, "{when}: {area}");
    };
    holds(&mut s, "made");
    delete(&mut s, &wires[0]);
    holds(&mut s, "the 40 mm square deleted");
    run(&mut s, "timeline.edit", json!({ "feature": "Patch1", "set": { "crown": 0.5 } }));
    holds(&mut s, "another field edited");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "undone");
    // An index given in an edit means the loop listed there now.
    run(&mut s, "timeline.edit", json!({ "feature": "Patch1", "set": { "profiles_3d": [2] } }));
    delete(&mut s, &wires[0]);
    let (area, _) = patched(&mut s);
    assert!((area - 400.0).abs() < 1e-9, "picked anew: {area}");
}

/// A patch whose own loop is deleted says so, and does not take the loop that is left (#36913).
#[test]
fn a_patch_whose_3d_loop_is_deleted_asks_for_its_boundary() {
    let (mut s, wires) = squares(&[40.0, 10.0]);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0], "body_name": "P" }));
    delete(&mut s, &wires[0]);
    let said = patch_error(&s).expect("the patch has lost its loop");
    assert!(said.contains("no longer in sketch `A`") && said.contains("pick its boundary again"), "{said}");
}

/// With the history marker before the sketch its loops can't be read: another loop is refused, and
/// the same one sent again keeps the curves saved for it (#36913).
#[test]
fn a_patch_keeps_its_3d_loop_when_edited_with_its_sketch_rolled_back() {
    let (mut s, wires) = squares(&[40.0, 10.0, 20.0]);
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [1], "body_name": "P", "name": "Patch1" }));
    run(&mut s, "timeline.rollback", json!({ "position": 0 }));
    let refused = s.execute("timeline.edit", &json!({ "feature": "Patch1", "set": { "profiles_3d": [2] } })).unwrap_err().to_string();
    assert!(refused.contains("past the history marker") && refused.contains("3D loops"), "{refused}");
    run(&mut s, "timeline.edit", json!({ "feature": "Patch1", "set": { "profiles_3d": [1] } }));
    run(&mut s, "timeline.rollback", json!({}));
    delete(&mut s, &wires[0]);
    assert_eq!(patch_error(&s), None);
    let (area, _) = patched(&mut s);
    assert!((area - 100.0).abs() < 1e-9, "{area}");
}

/// A side deleted and drawn again, as a line or as an arc, leaves the patch on its loop, also in a
/// row of cells that share sides (#36913).
#[test]
fn a_patch_keeps_its_3d_loop_when_a_side_is_drawn_again() {
    let side = json!([[0, 0, 0], [40, 0, 0]]);
    for (sides, cmd, redrawn, want) in [
        (&[40.0][..], "sketch.line3d", json!({ "points": side }), 1600.0),
        (&[40.0, 10.0][..], "sketch.line3d", json!({ "points": side }), 1600.0),
        (&[40.0][..], "sketch.arc3d", json!({ "start": [0, 0, 0], "through": [20, -10, 0], "end": [40, 0, 0] }), 1879.56),
    ] {
        let (mut s, wires) = squares(sides);
        run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [0], "body_name": "P" }));
        run(&mut s, "sketch.edit", json!({ "sketch": "A" }));
        run(&mut s, "sketch.delete", json!({ "entities": [wires[0][0]] }));
        run(&mut s, cmd, redrawn);
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(patch_error(&s), None, "{sides:?} {cmd}");
        let (area, _) = patched(&mut s);
        assert!((area - want).abs() < 0.01, "{sides:?} {cmd}: {area}");
    }

    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({ "name": "A" }));
    let line = |s: &mut Session, points: Value| run(s, "sketch.line3d", json!({ "points": points }))["created"]["wires"].clone();
    let mut middle_sides = Value::Null;
    for k in 0..3 {
        let (x, end) = (10 * k, 10 * k + 10);
        let sides = line(&mut s, json!([[x, 10, 0], [x, 0, 0], [end, 0, 0]]));
        line(&mut s, json!([[x, 10, 0], [end, 10, 0]]));
        if k == 1 {
            middle_sides = sides;
        }
    }
    line(&mut s, json!([[30, 0, 0], [30, 10, 0]]));
    run(&mut s, "sketch.finish", json!({}));
    let loops = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }))["profiles_3d"].clone();
    // The middle cell is the one with this bottom side; its left side is the first cell's too.
    let has = |l: &Value| l["curves"].as_array().unwrap().contains(&middle_sides[1]);
    let middle = loops.as_array().unwrap().iter().position(has).unwrap();
    run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [middle], "body_name": "P" }));
    let covers = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    let before = covers(&mut s);
    assert!(before.is_object() || before.is_array(), "{before}");
    run(&mut s, "sketch.edit", json!({ "sketch": "A" }));
    run(&mut s, "sketch.delete", json!({ "entities": [middle_sides[0]] }));
    line(&mut s, json!([[10, 0, 0], [10, 10, 0]]));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(patch_error(&s), None);
    assert_eq!(covers(&mut s), before, "still the middle cell");
}

/// A square's three or four sides deleted and drawn again leave the patch on it, as 0.72.0 did, also
/// beside other squares and wherever it is in their list. It says that it took the one loop that
/// fits, which may be another one. With all four drawn again and a second new loop, two fit and the
/// patch asks for its boundary.
#[test]
fn a_patch_keeps_its_3d_loop_when_most_of_its_sides_are_drawn_again() {
    let said = |s: &Session| s.model.results.last().unwrap().warning.clone();
    let covers = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    // The index of the loop with this curve.
    let loop_with = |s: &mut Session, curve: &Value| {
        let loops = run(s, "sketch.inspect", json!({ "sketch": "A" }))["profiles_3d"].clone();
        loops.as_array().unwrap().iter().position(|p| p["curves"].as_array().unwrap().contains(curve)).unwrap()
    };
    for (sizes, at) in [(&[40.0][..], 0), (&[40.0, 10.0], 0), (&[10.0, 40.0], 1), (&[10.0, 40.0, 20.0], 1)] {
        for (sides, another) in [(3, false), (3, true), (4, false), (4, true)] {
            let what = format!("{sizes:?}, {sides} sides, another loop drawn: {another}");
            let (mut s, wires) = squares(sizes);
            let own = loop_with(&mut s, &wires[at][0]);
            run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [own], "body_name": "P", "name": "Patch1" }));
            let before = covers(&mut s);
            assert!(!before.is_null(), "{what}");
            let x = 100 * at;
            let corners = [[x, 0, 0], [x + 40, 0, 0], [x + 40, 40, 0], [x, 40, 0], [x, 0, 0]];
            run(&mut s, "sketch.edit", json!({ "sketch": "A" }));
            run(&mut s, "sketch.delete", json!({ "entities": wires[at].as_array().unwrap()[..sides] }));
            let drawn = run(&mut s, "sketch.line3d", json!({ "points": corners[..=sides] }))["created"]["wires"][0].clone();
            if another {
                run(&mut s, "sketch.line3d", json!({ "points": corners.map(|[x, y, z]| [x, y + 100, z]) }));
            }
            run(&mut s, "sketch.finish", json!({}));
            if another && sides == 4 {
                assert!(patch_error(&s).is_some_and(|e| e.contains("pick its boundary again")), "{what}");
                continue;
            }
            assert_eq!(patch_error(&s), None, "{what}");
            let (area, _) = patched(&mut s);
            assert!((area - 1600.0).abs() < 1e-9, "{what}: {area}");
            assert_eq!(covers(&mut s), before, "{what}: where it was");
            assert!(said(&s).is_some_and(|w| w.contains("was drawn again in sketch `A`")), "{what}: {:?}", said(&s));
            // Picked again, the loop is the patch's own.
            let now = loop_with(&mut s, &drawn);
            run(&mut s, "timeline.edit", json!({ "feature": "Patch1", "set": { "profiles_3d": [now] } }));
            assert_eq!((patch_error(&s), said(&s)), (None, None), "{what}, picked again");
        }
    }
}

/// The sides of a pyramid share their legs: with one leg gone, a patch on a side that had it does
/// not move to a neighbour, and the patch on a side that did not stays (#36913).
#[test]
fn a_patch_does_not_move_to_a_neighbour_that_shares_a_side() {
    let curves = |p: &Value| -> Vec<String> { serde_json::from_value(p["curves"].clone()).unwrap() };
    for side in 0..4 {
        let mut s = pyramid(&legs_to_apex());
        let before = run(&mut s, "sketch.inspect", json!({ "sketch": "S" }))["profiles_3d"].clone();
        let own = curves(&before[side]);
        run(&mut s, "surface.patch", json!({ "sketch": "S", "profiles_3d": [side] }));
        let leg = before.as_array().unwrap().iter().flat_map(curves).find(|id| id.starts_with('w')).unwrap();
        run(&mut s, "sketch.edit", json!({ "sketch": "S" }));
        run(&mut s, "sketch.delete", json!({ "entities": [leg] }));
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(patch_error(&s).is_some(), own.contains(&leg), "side {side} of {own:?} without {leg}");
    }
}
