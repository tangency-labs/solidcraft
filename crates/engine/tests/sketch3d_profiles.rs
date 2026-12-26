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
/// section, `profiles`, `point` or `face` with `profiles_3d`, and a loop that is not flat. A
/// sketch with a profile in its own plane keeps it: the pyramid's square, not one of its
/// triangles.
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
    // A quad with one corner 0.5 mm off the plane of the other three is no flat loop at all.
    let bent = [[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, 10.0, 0.5], [-10.0, 10.0, 0.0]];
    loops_sketch(&mut s, "Bent", &[&bent], &[]);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "Bent" }));
    assert_eq!(si["profiles_3d"].as_array().unwrap().len(), 0, "{si}");
    refused(&mut s, json!({ "sketch": "Bent" }), "no closed profiles");

    // The pyramid's sketch has its square in its own plane: the section is the square, as before.
    let legs = legs_to_apex();
    let mut s = pyramid(&legs);
    loops_sketch(&mut s, "Hi", &[&square_at(30.0, 0.0)], &[]);
    run(&mut s, "solid.loft", json!({ "sections": [{ "sketch": "S" }, { "sketch": "Hi" }], "operation": "new", "body_name": "Box" }));
    near(body_volume(&mut s, "Box"), 12_000.0, "the pyramid's square");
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

/// Two splines that share both ends and cross between them: the sketch's two flat loops are the
/// lobes of the figure eight, on either side of the crossing at x = 4 (#39730). The two whole curves
/// close too, as the whole figure, which is no section: each lobe is refused, and a section that
/// names only the sketch asks which.
#[test]
fn a_solid_loft_refuses_a_lobe_of_two_curves_that_cross() {
    let up = [[-20.0, 0.0], [-8.0, 8.0], [4.0, 0.0], [8.0, -4.0], [12.0, 0.0]];
    let down = up.map(|[x, y]: [f64; 2]| [x, -y]);
    for lobe in [0, 1] {
        refuses_parts_of_curves(&[&up, &down], |_, name| json!({ "sketch": name, "profiles_3d": [lobe] }), "flat 3D loop of Lo through w1, w2");
    }
    let mut s = crate::session();
    flat_sketch(&mut s, "Lo", 0.0, &[&up, &down]);
    flat_sketch(&mut s, "Hi", 30.0, &[&up, &down]);
    let e = s.execute("solid.loft", &json!({ "sections": [{ "sketch": "Lo" }, { "sketch": "Hi" }], "operation": "new" })).unwrap_err().to_string();
    assert!(e.contains("2 flat 3D loops: pick one"), "{e}");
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

/// Each region that two crossing 3D circles bound takes a patch, and the patch keeps its region when
/// a loop listed before it is deleted, when the circles move apart, and when a hole is drawn in a
/// crescent and deleted again (#39730): the list is by size, so each of these moves the regions in it.
#[test]
fn patches_on_two_crossing_3d_circles_keep_their_regions() {
    // Radius 10, centres 8 apart: 200·acos(0.4) − 4·√336, and the disc without it.
    let (lens, crescent) = (158.534_685_026_188_24, 155.624_580_332_791_08);
    let mut s = crate::session();
    loops_sketch(&mut s, "A", &[&square_at(30.0, 0.0)], &[([0.0, 0.0, 20.0], 10.0), ([8.0, 0.0, 20.0], 10.0)]);
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }));
    let found: Vec<(f64, f64)> =
        si["profiles_3d"].as_array().unwrap().iter().map(|p| (p["area_mm2"].as_f64().unwrap(), p["centroid"][0].as_f64().unwrap())).collect();
    assert_eq!(found.len(), 4, "{si}");
    near(found[1].0, 400.0, "the square stays the second loop");
    let (left, right) = if found[2].1 < found[3].1 { (2, 3) } else { (3, 2) };
    for (name, index) in [("Left", left), ("Lens", 0), ("Right", right)] {
        run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [index], "body_name": name }));
    }
    // The areas of the three, once each is seen to reach as far left and right as its region does
    // with the circles `apart`: a crescent to the far side of its own circle, the lens to the near
    // sides of both.
    let areas = |s: &mut Session, apart: f64, when: &str| {
        [("Left", Some(-10.0), None), ("Lens", Some(apart - 10.0), Some(10.0)), ("Right", None, Some(apart + 10.0))].map(|(name, from, to)| {
            let m = run(s, "inspect.measure", json!({ "bodies": [name] }));
            let body = &m["bodies"][0];
            for (end, want) in [("min", from), ("max", to)] {
                let at = body["bbox"][end][0].as_f64().unwrap_or_else(|| panic!("{when}, {name}: {m}"));
                assert!(want.is_none_or(|want: f64| (at - want).abs() < 1e-6), "{when}, {name}: {end} {at}, not {want:?}");
            }
            body["area_mm2"].as_f64().unwrap()
        })
    };
    let as_drawn = |got: [f64; 3], when: &str| {
        for (got, want) in got.into_iter().zip([crescent, lens, crescent]) {
            near(got, want, when);
        }
    };
    as_drawn(areas(&mut s, 8.0, "made"), "made");
    delete(&mut s, &json!(["w1", "w2", "w3", "w4"]));
    as_drawn(areas(&mut s, 8.0, "the square deleted"), "the square deleted");

    let mut apart = 8.0;
    for to in [9.0, 11.7, 8.0] {
        run(&mut s, "sketch.edit", json!({ "sketch": "A" }));
        run(&mut s, "sketch.move", json!({ "entities": ["w7", "w8"], "spatial": { "translate": [to - apart, 0, 0] } }));
        run(&mut s, "sketch.finish", json!({}));
        apart = to;
        areas(&mut s, apart, &format!("{to} apart"));
    }

    for (x, holed) in [(-6.0, 0), (14.0, 2)] {
        run(&mut s, "sketch.edit", json!({ "sketch": "A" }));
        let hole: Vec<Value> = [1.0, -1.0]
            .iter()
            .map(|y| {
                let ends = [[x + y, 0.0, 20.0], [x, *y, 20.0], [x - y, 0.0, 20.0]];
                run(&mut s, "sketch.arc3d", json!({ "start": ends[0], "through": ends[1], "end": ends[2] }))["created"]["wires"][0].clone()
            })
            .collect();
        run(&mut s, "sketch.finish", json!({}));
        let mut got = areas(&mut s, 8.0, "a hole drawn");
        got[holed] += std::f64::consts::PI;
        as_drawn(got, "a hole drawn");
        delete(&mut s, &json!(hole));
        as_drawn(areas(&mut s, 8.0, "the hole deleted"), "the hole deleted");
    }
}

/// The circles of #39730 as its steps make them, a circle moved off the sketch's plane and a copy of
/// it 8 mm along: a patch on each region stays there when the figure is stood up and turned over.
#[test]
fn patches_on_two_moved_circles_keep_their_regions_when_turned() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({ "plane": "XY", "name": "A" }));
    run(&mut s, "sketch.circle.center", json!({ "center": [0, 0], "radius": 10 }));
    run(&mut s, "sketch.move", json!({ "entities": ["c1"], "spatial": { "translate": [0, 0, 20] } }));
    run(&mut s, "sketch.move", json!({ "entities": ["c1"], "copy": true, "spatial": { "translate": [8, 0, 0] } }));
    run(&mut s, "sketch.finish", json!({}));
    let si = run(&mut s, "sketch.inspect", json!({ "sketch": "A" }));
    let mut found: Vec<(f64, usize)> =
        si["profiles_3d"].as_array().unwrap().iter().enumerate().map(|(k, p)| (p["centroid"][0].as_f64().unwrap(), k)).collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(found.len(), 3, "{si}");
    for ((_, index), name) in found.iter().zip(["Left", "Lens", "Right"]) {
        run(&mut s, "surface.patch", json!({ "sketch": "A", "profiles_3d": [index], "body_name": name }));
    }
    for turned in [0, 90, 180] {
        if turned > 0 {
            run(&mut s, "sketch.edit", json!({ "sketch": "A" }));
            run(&mut s, "sketch.move", json!({ "entities": ["c1", "w1"], "spatial": { "rotation": [90, 0, 0], "center": [0, 0, 20] } }));
            run(&mut s, "sketch.finish", json!({}));
        }
        // Along X, which it is turned about: a crescent reaches the far side of its own circle, the
        // lens the near sides of both. The circles are traced from points, so to 0.01 mm.
        for (name, end, want) in [("Left", "min", -10.0), ("Lens", "min", -2.0), ("Lens", "max", 10.0), ("Right", "max", 18.0)] {
            let m = run(&mut s, "inspect.measure", json!({ "bodies": [name] }));
            let at = m["bodies"][0]["bbox"][end][0].as_f64().unwrap_or_else(|| panic!("{turned}, {name}: {m}"));
            assert!((at - want).abs() < 0.01, "{turned}, {name}: {end} {at}, not {want}");
        }
    }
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
