//! To Object extents on curved targets, and shells outside/both on curved bodies.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;

use crate::{EngineError, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn body(s: &mut Session, b: &str) -> Value {
    run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0].clone()
}

fn stepped_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "step_height", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "step_height", "operation": "join"}));
    s
}

/// A column beside a step ends at the step's top, including when the To point lies on an
/// edge or corner shared with a vertical wall (#3729).
#[test]
fn extrude_to_a_planar_face_boundary_ends_at_its_plane() {
    for to in [[5, 0, 20], [5, 5, 20], [0, 0, 20], [1000, 1000, 20]] {
        let mut s = stepped_block();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [8, 0], "radius": 1.5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"to": to, "operation": "join"}));
        let b = body(&mut s, "Block");
        let top = b["bbox"]["max"][2].as_f64().unwrap();
        let volume = b["volume_mm3"].as_f64().unwrap();
        assert!((top - 20.0).abs() < 1e-6, "To {to:?}: z max {top}");
        assert!((volume - (5000.0 + 10.0 * PI * 1.5 * 1.5)).abs() < 0.1, "To {to:?}: volume {volume}");
    }
}

/// The face chosen at an edge must also be the stored reference: raising the step must raise
/// the end of the extrusion, including after a save/reload.
#[test]
fn extrude_to_a_planar_face_boundary_follows_it_after_reload() {
    for to in [[5, 0, 20], [5, 5, 20]] {
        let mut s = stepped_block();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [8, 0], "radius": 1.5}));
        run(&mut s, "sketch.finish", json!({}));
        // A negative reach with an offset past the target, away from the start.
        run(&mut s, "solid.extrude", json!({"to": to, "to_offset": 2, "operation": "new", "body_name": "Post"}));
        let b = body(&mut s, "Post");
        assert!((b["bbox"]["min"][2].as_f64().unwrap() - 18.0).abs() < 1e-6, "{b}");
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut cold = Session::new(doc);
        for current in [&mut s, &mut cold] {
            run(current, "parameters.change", json!({"name": "step_height", "expression": "15 mm"}));
            let b = body(current, "Post");
            let volume = b["volume_mm3"].as_f64().unwrap();
            assert!((b["bbox"]["min"][2].as_f64().unwrap() - 23.0).abs() < 1e-6, "{b}");
            assert!((b["bbox"]["max"][2].as_f64().unwrap() - 30.0).abs() < 1e-6, "{b}");
            assert!((volume - 7.0 * PI * 1.5 * 1.5).abs() < 0.1, "{b}");
            assert!(current.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", current.model.results);
        }
    }
}

/// A square post extruded up to a horizontal cylinder (axis along x, r 10, centre z 30): its
/// top takes the cylinder's shape, so the post is shortest in the middle.
#[test]
fn extrude_to_a_cylinder_follows_it() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -4], "p1": [4, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 20], "body_name": "Post"}));
    let b = body(&mut s, "Post");
    // Highest at the post's sides (y = ±4): z = 30 − √(100 − 16); the volume follows the arc.
    let top = b["bbox"]["max"][2].as_f64().unwrap_or(0.0);
    assert!((top - (30.0 - (100.0f64 - 16.0).sqrt())).abs() < 1e-3, "{b}");
    // ∫ over y of (30 − √(100 − y²)) × 8 (x width), y from −4 to 4.
    let n = 2000;
    let want: f64 = (0..n).map(|i| -4.0 + 8.0 * (i as f64 + 0.5) / n as f64).map(|y| (30.0 - (100.0 - y * y).sqrt()) * 8.0 * 8.0 / n as f64).sum();
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < want * 2e-3, "{} vs {want}", b["volume_mm3"]);
}

/// A post extruded up to a spline sheet that is lower than the post (#15508, #32917; Werner1303's
/// test from #28034, credited): the sheet, one cubic Bézier with poles (−10, 10) (10, 25) (30, 0)
/// (50, 20) extruded over z 5…15, is continued past its top edge, straight up as the extrusion
/// runs, and the post (x 15…25, z 10…20, from y = −10) ends on it. Its x is linear in t
/// (x = −10 + 60 t), so the volume is exact: 10 ∫ (y + 10) dx over x 15…25 = 166625/72 mm³.
#[test]
fn extrude_to_a_spline_sheet_shorter_than_the_profile_follows_it_continued() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[-10, 10], [10, 25], [30, 0], [50, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["s1"], "distance": 10, "start_offset": 5, "body_name": "Sheet"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, 10], "p1": [25, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [20, 13.125, 10], "body_name": "Post"}));
    let b = body(&mut s, "Post");
    let want = 166625.0 / 72.0;
    assert!(b["closed"].as_bool().unwrap_or(false), "{b}");
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < want * 1e-9, "{} vs {want}", b["volume_mm3"]);
}

/// A round post extruded up to a sphere (r 15 at z 40): it stops on the sphere's underside.
#[test]
fn extrude_to_a_sphere_follows_it() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 40], "radius": 15, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 25], "body_name": "Post"}));
    let b = body(&mut s, "Post");
    let top = b["bbox"]["max"][2].as_f64().unwrap_or(0.0);
    assert!((top - (40.0 - (225.0f64 - 25.0).sqrt())).abs() < 1e-2, "{b}");
    // Volume: cylinder to z 25 plus the ring between the sphere cap and the plane z = 25.
    let cap = |r: f64| 40.0 - (225.0 - r * r).sqrt();
    let n = 2000;
    let want: f64 = (0..n).map(|i| 5.0 * (i as f64 + 0.5) / n as f64).map(|r| cap(r) * 2.0 * PI * r * 5.0 / n as f64).sum();
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < want * 2e-3, "{} vs {want}", b["volume_mm3"]);
}

/// Shell Outside and Both on a cylinder (open top): exact offsets of the curved wall.
#[test]
fn shell_outside_and_both_on_a_cylinder() {
    let shell = |dir: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "C"}));
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 20]], "thickness": 2, "direction": dir}));
        body(&mut s, "C")["volume_mm3"].as_f64().unwrap_or(0.0)
    };
    let out = PI * (144.0 * 22.0 - 100.0 * 20.0);
    assert!((shell("outside") - out).abs() < out * 1e-3, "{} vs {out}", shell("outside"));
    let both = PI * (121.0 * 21.0 - 81.0 * 19.0);
    assert!((shell("both") - both).abs() < both * 1e-3, "{} vs {both}", shell("both"));
}

/// A ring section revolved To Object up to a post standing in its path: it ends on the post's
/// round side (touching, not overlapping), between first contact and the post's centre.
#[test]
fn revolve_to_a_cylinder_follows_it() {
    for side in [1.0, -1.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 14.0 * side, -5], "radius": 4, "height": 15, "body_name": "Post"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let r = s.execute("solid.revolve", &json!({"sketch": "S", "axis": "y", "to": [4, 14.0 * side, 2], "body_name": "Arc"}));
        if r.is_err() {
            continue; // the post on the side the revolve turns away from is past the turn
        }
        let st = s.model.state();
        let (arc, post) = (st.body("Arc").unwrap(), st.body("Post").unwrap());
        let overlap = solidcraft_kernel::boolean(&arc.body, &post.body, solidcraft_kernel::BoolOp::Intersect)
            .ok()
            .flatten()
            .map(|b| solidcraft_kernel::measure(&b).map(|m| m.volume).unwrap_or(0.0))
            .unwrap_or(0.0);
        assert!(overlap < 1e-3, "no overlap: {overlap}");
        let v = solidcraft_kernel::measure(&arc.body).unwrap().volume;
        let full = PI * (225.0 - 100.0) * 5.0;
        // The post is at a quarter turn one way (three quarters the other): the ring stops
        // short of the post's centre line, within its half-width of it.
        let turned = v / full * 360.0;
        let to_centre = if turned < 180.0 { 90.0 } else { 270.0 };
        assert!(turned < to_centre && turned > to_centre - 30.0, "{turned}°");
        return;
    }
    panic!("neither post was reached");
}

fn revolve_stop_profile(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [8, 4]}));
    run(s, "sketch.finish", json!({}));
}

fn revolve_stop_params(to: Value) -> Value {
    json!({"sketch": "R", "axis": "Z", "operation": "new", "to": to, "body_name": "B"})
}

#[test]
fn revolve_to_a_plane_or_planar_face_ends_on_its_support() {
    use solidcraft_geom::PlaneGeom;

    for to in [json!("Stop"), json!({"face": [21, 2, -2]})] {
        let mut s = Session::default();
        if to.is_string() {
            run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 2, "name": "Stop"}));
        } else {
            // The pick is on a face beyond the swept radii, on the same plane as Stop.
            run(&mut s, "solid.box", json!({"corner": [20, 2, -4], "length": 2, "width": 2, "height": 4, "body_name": "Fence"}));
        }
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(to.clone()));

        // The profile starts at +X. Turning toward +Y about Z first reaches y = 2
        // at theta = asin(2/r) for each radius r. Integrate r asin(2/r) from 5 to 8
        // and multiply by the profile height of 4.
        let primitive = |r: f64| 2.0 * (r * r * (2.0 / r).det_asin() + 2.0 * (r * r - 4.0).sqrt());
        let want = primitive(8.0) - primitive(5.0);
        let check_swept_body = |session: &Session, stage: &str| {
            let state = session.model.state();
            let swept = &state.body("B").unwrap_or_else(|| panic!("To {to} {stage}: missing B")).body;
            assert!(
                (0..swept.face_count())
                    .any(|i| swept.planar_face(i).is_some_and(|p| p.normal().y.abs() > 1.0 - EXACT && (p.origin.y - 2.0).abs() < EXACT)),
                "To {to} {stage}: the end face must lie in y = 2"
            );
            let volume = solidcraft_kernel::measure(swept).unwrap().volume;
            assert!((volume - want).abs() < want * EXACT, "To {to} {stage}: got {volume}, expected {want}");
        };

        check_swept_body(&s, "after creation");
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        check_swept_body(&Session::new(doc), "after reopening");

        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.state().body("B").is_none(), "To {to}: undo kept B");
        run(&mut s, "edit.redo", json!({}));
        check_swept_body(&s, "after redo");
    }
}

fn check_revolve_stop(s: &Session, target: &str, nx: f64, ny: f64, nz: f64, distance: f64, want: f64) {
    use solidcraft_geom::PlaneGeom;

    let along = |x: f64, y: f64, z: f64| x * nx + y * ny + z * nz;
    let state = s.model.state();
    let swept = &state.body("B").unwrap().body;
    assert!(
        (0..swept.face_count()).any(|i| swept.planar_face(i).is_some_and(|p| {
            let n = p.normal();
            along(n.x, n.y, n.z).abs() > 1.0 - EXACT && (along(p.origin.x, p.origin.y, p.origin.z) - distance).abs() < EXACT
        })),
        "To {target}: missing the end face on the target plane"
    );
    let volume = solidcraft_kernel::measure(swept).unwrap().volume;
    assert!((volume - want).abs() < want * EXACT, "To {target}: got {volume}, expected {want}");
}

#[test]
fn revolve_to_yz_stops_at_a_quarter_turn() {
    let mut s = Session::default();
    revolve_stop_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("YZ")));

    // Every radius reaches x = 0 at π/2. The annular sector has volume
    // (θ/2) · (8² − 5²) · 4.
    check_revolve_stop(&s, "YZ", 1.0, 0.0, 0.0, 0.0, 39.0 * PI);
}

#[test]
fn revolve_of_a_spline_to_a_plane_turns_it_into_one_side_face() {
    for to in ["YZ", "Stop"] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 2, "name": "Stop"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
        // A fit point spline of three spans from (5, 0) to (5, 4), closed by a line.
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[5, 0], [8, 1], [6, 3], [5, 4]]}));
        run(&mut s, "sketch.line", json!({"points": [[5, 4], [5, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", revolve_stop_params(json!(to)));

        // As a Revolve by angle joins a spline's spans, the spline sweeps to one face: with
        // the line's cylinder, the start face and the end face on the plane, four faces.
        let state = s.model.state();
        let swept = &state.body("B").unwrap().body;
        assert_eq!(swept.face_count(), 4, "To {to}");
    }
}

#[test]
fn revolve_to_an_angled_plane_through_the_axis_stops_at_its_first_crossing() {
    use std::f64::consts::FRAC_1_SQRT_2;

    for (angle, normal_x, volume_factor) in [(45, -FRAC_1_SQRT_2, 19.5), (-45, FRAC_1_SQRT_2, 58.5)] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": format!("{angle} deg"), "name": "Diagonal"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("Diagonal")));

        // Starting on +X, positive rotation about +Z moves toward +Y. The plane y = x
        // is first crossed at π/4; y = −x is first crossed at 3π/4. For each crossing
        // the sector has volume (θ/2) · (8² − 5²) · 4.
        check_revolve_stop(&s, &format!("{angle}°"), normal_x, FRAC_1_SQRT_2, 0.0, 0.0, volume_factor * PI);
    }
}

/// The sketch plane holds the axis, so the revolve takes main's path: it turns to the half of XZ
/// the profile does not lie on, half a turn round: V = (π/2)(8² − 5²)·4 = 78·π.
#[test]
fn revolve_to_its_sketch_plane_turns_half_way_to_its_other_half() {
    let mut s = Session::default();
    revolve_stop_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("XZ")));
    check_revolve_stop(&s, "XZ", 0.0, 1.0, 0.0, 0.0, 78.0 * PI);
}

#[test]
fn revolve_to_offset_planes_matches_the_first_crossing_volume() {
    for (offset, half_turn) in [(-2.0_f64, PI), (5.0, 0.0)] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": offset, "name": "Stop"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("Stop")));

        // At radius r the first crossing is asin(5/r) for y = 5 (tangent at r = 5),
        // or π + asin(2/r) for y = −2. Integrate 4rθ from 5 to 8.
        let h = offset.abs();
        let primitive = |r: f64| 2.0 * (r * r * (half_turn + (h / r).det_asin()) + h * (r * r - h * h).sqrt());
        check_revolve_stop(&s, &format!("y = {offset}"), 0.0, 1.0, 0.0, offset, primitive(8.0) - primitive(5.0));
    }
}

#[test]
fn revolve_to_a_tilted_plane_matches_the_first_crossing_volume() {
    let mut s = Session::default();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 2, 0]}, "b": {"point": [1, 2, 0]}, "c": {"point": [0, 1, -4]}, "name": "Tilted"}),
    );
    revolve_stop_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("Tilted")));

    // The plane is y = h = 2 + z/4. Integrate r asin(h/r) over r = 5..8 and h = 1..2
    // with dz = 4 dh. This is the antiderivative in both r and h.
    let primitive = |r: f64, h: f64| h * r * r / 2.0 * (h / r).det_asin() + (2.0 * r * r + h * h) / 6.0 * (r * r - h * h).sqrt();
    let want = 4.0 * (primitive(8.0, 2.0) - primitive(5.0, 2.0) - primitive(8.0, 1.0) + primitive(5.0, 1.0));
    // Unit normal of (0, 1, −1/4): length √(1 + 1/16) = √(17/16).
    let len = (1.0_f64 + 0.0625).sqrt();
    let ny = 1.0 / len;
    let nz = -0.25 / len;
    check_revolve_stop(&s, "Tilted", 0.0, ny, nz, 2.0 * ny, want);
}

#[test]
fn invalid_revolve_stop_planes_leave_the_design_unchanged() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 9, "name": "BeyondReach"}));
    revolve_stop_profile(&mut s);
    let before = s.doc.to_json();
    let error = s.execute("solid.revolve", &revolve_stop_params(json!("BeyondReach"))).expect_err("the plane is outside every swept radius");
    assert!(
        matches!(&error, EngineError::Other(text) if text == "revolve to plane `BeyondReach`: the plane is out of reach for the revolved profile"),
        "{error:?}"
    );
    assert_eq!(s.doc.to_json(), before);

    let unknown = s.execute("solid.revolve", &revolve_stop_params(json!("UnknownPlane"))).unwrap_err();
    assert!(
        matches!(&unknown, EngineError::BadParams { cmd, msg } if cmd == "solid.revolve" && msg.starts_with("`plane`: no plane `UnknownPlane`")),
        "{unknown:?}"
    );
    assert_eq!(s.doc.to_json(), before, "To UnknownPlane changed the design");
    assert!(s.execute("construct.plane.offset", &json!({"base": "XZ", "offset": "NaN", "name": "Invalid"})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

fn check_revolve_to_plane_offset_range_error(offset: Value) {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": offset, "name": "P"}));
    revolve_stop_profile(&mut s);
    let before = s.doc.to_json();
    let error = s.execute("solid.revolve", &revolve_stop_params(json!("P"))).expect_err("the plane is out of range").to_string();
    assert!(error.contains("`P`") && error.contains("out of range") && !error.contains("invalid input"), "offset {offset}: {error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn revolve_to_plane_offset_range_reports_large_number() {
    check_revolve_to_plane_offset_range_error(json!(5e8));
}

#[test]
fn revolve_to_plane_offset_range_reports_large_expression() {
    check_revolve_to_plane_offset_range_error(json!("1e9 mm"));
}

#[test]
fn revolve_to_plane_offset_range_allows_reachable_offsets() {
    // At each radius r the profile first crosses y = 2 at asin(2/r). Integrate
    // 4r asin(2/r) from 5 to 8 for the volume of the swept rectangle.
    let primitive = |r: f64| 2.0 * (r * r * (2.0 / r).det_asin() + 2.0 * (r * r - 4.0).sqrt());
    let want = primitive(8.0) - primitive(5.0);
    for offset in [json!(2), json!("2 mm")] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": offset, "name": "P"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("P")));
        check_revolve_stop(&s, &offset.to_string(), 0.0, 1.0, 0.0, 2.0, want);
    }
}

/// Volume of the rectangle [r0, r1] x height 4 revolved about Z until it reaches y = d: at radius r
/// it first meets the plane at asin(d/r), so the volume is 4 * integral of r asin(d/r) dr.
fn revolve_to_offset_plane_volume(d: f64, r0: f64, r1: f64) -> f64 {
    let primitive = |r: f64| 2.0 * (r * r * (d / r).det_asin() + d * (r * r - d * d).sqrt());
    primitive(r1) - primitive(r0)
}

/// A construction plane that holds the axis takes main's turn-to-a-half-plane path: the body is
/// the plain quarter turn. A plane parallel to the axis at distance d ends the solid in it.
///
/// The profile is the rectangle r 5..8, z 0..4 on XZ, turned about Z from +X toward +Y.
/// Through the axis: the plane at 90° to XZ is YZ, whose +Y half is met after a quarter turn,
/// so V = (θ/2)(r1² − r0²)h = (π/4)(64 − 25)·4 = 39·π.
/// Parallel at d (the plane y = d, 0 < d < 5): the point at radius r has y = r·sin θ, so it
/// meets the plane at θ(r) = asin(d/r), and V = h·∫₅⁸ r·asin(d/r) dr with h = 4. An
/// antiderivative is F(r) = (r²·asin(d/r) + d·√(r² − d²))/2: F'(r) = r·asin(d/r)
/// − d·r/(2√(r² − d²)) + d·r/(2√(r² − d²)) = r·asin(d/r). So V = 4·(F(8) − F(5)), which is
/// `revolve_to_offset_plane_volume`.
#[test]
fn revolve_to_a_through_axis_construction_plane_matches_main_and_a_parallel_plane_trims() {
    let quarter = 39.0 * PI;
    let mut plain = Session::default();
    revolve_stop_profile(&mut plain);
    run(&mut plain, "solid.revolve", json!({"sketch": "R", "axis": "Z", "operation": "new", "angle": "90 deg", "body_name": "B"}));
    let plain_volume = body(&mut plain, "B")["volume_mm3"].as_f64().unwrap();
    assert!((plain_volume - quarter).abs() < quarter * EXACT, "plain quarter turn: got {plain_volume}, expected {quarter}");

    let mut s = Session::default();
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "90 deg", "name": "Normal"}));
    revolve_stop_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("Normal")));
    check_revolve_stop(&s, "Normal", 1.0, 0.0, 0.0, 0.0, quarter);
    let volume = body(&mut s, "B")["volume_mm3"].as_f64().unwrap();
    assert!((volume - plain_volume).abs() < quarter * EXACT, "through the axis: got {volume}, the plain turn gives {plain_volume}");

    for d in [1.0, 3.0, 4.5] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": d, "name": "Parallel"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("Parallel")));
        check_revolve_stop(&s, &format!("y = {d}"), 0.0, 1.0, 0.0, d, revolve_to_offset_plane_volume(d, 5.0, 8.0));
    }
}

/// The half-space box grows with the body's distance from the origin, but only the body's own
/// size and its height over the plane matter, so a far profile is not refused.
#[test]
fn revolve_to_a_plane_builds_for_a_profile_far_from_the_origin() {
    for (r0, r1) in [(1.6e6, 1.76e6), (1.8e6, 1.98e6)] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 1, "name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [r0, 0], "p1": [r1, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", revolve_stop_params(json!("P")));
        let want = revolve_to_offset_plane_volume(1.0, r0, r1);
        check_revolve_stop(&s, &format!("{r0}"), 0.0, 1.0, 0.0, 1.0, want);
    }
}

/// One plane, y = 3, given with its origin at the profile and with its origin 2e7 away in the
/// plane: the cutter is sized from the body and the plane alone, so each builds the same solid,
/// V = 4·∫₅⁸ r·asin(3/r) dr (`revolve_to_offset_plane_volume`).
#[test]
fn revolve_to_a_plane_does_not_depend_on_where_its_origin_sits_in_it() {
    let want = revolve_to_offset_plane_volume(3.0, 5.0, 8.0);
    for origin in [json!([0, 3, 0]), json!([20000000, 3, 0]), json!([-20000000, 3, 20000000])] {
        for plane in [json!({"origin": origin, "normal": [0, 1, 0]}), json!({"origin": origin, "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]})] {
            let mut s = Session::default();
            revolve_stop_profile(&mut s);
            s.execute("solid.revolve", &revolve_stop_params(json!({"plane": plane}))).unwrap_or_else(|e| panic!("{plane}: {e}"));
            check_revolve_stop(&s, &plane.to_string(), 0.0, 1.0, 0.0, 3.0, want);
        }
    }
}

/// A plane a few tens of micrometres from the profile builds its sliver. Finer feature
/// resolution can also build nearer slivers; any refusal there must say "too close".
#[test]
fn revolve_to_a_plane_a_few_micrometres_away_builds_or_says_too_close() {
    for offset in [1e-5_f64, 2e-5, 5e-5, 1e-3] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": offset, "name": "P"}));
        revolve_stop_profile(&mut s);
        let reply = s.execute("solid.revolve", &revolve_stop_params(json!("P")));
        if reply.is_ok() || offset >= 5e-5 {
            reply.expect("a reachable plane builds");
            let volume = solidcraft_kernel::measure(&s.model.state().body("B").unwrap().body).unwrap().volume;
            let want = revolve_to_offset_plane_volume(offset, 5.0, 8.0);
            assert!((volume - want).abs() < want * 1e-3, "offset {offset}: got {volume}, expected {want}");
        } else {
            let error = reply.expect_err("a sliver below the kernel's resolution").to_string();
            assert!(error.contains("too close") && !error.contains("out of reach"), "offset {offset}: {error}");
        }
    }
}

/// The same plane to within tolerance gets the same answer, whether it is 0 or 1e-9 away: each
/// holds the axis, so each turns half way to XZ's other half, V = (π/2)(8² − 5²)·4 = 78·π.
#[test]
fn revolve_to_a_plane_within_tolerance_of_the_profile_turns_alike() {
    for offset in [0.0_f64, 1e-9, -1e-9] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": offset, "name": "P"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("P")));
        check_revolve_stop(&s, &format!("offset {offset}"), 0.0, 1.0, 0.0, 0.0, 78.0 * PI);
    }
}

#[test]
fn revolve_to_a_plane_through_the_axis_at_a_tiny_angle_builds_or_says_too_close() {
    for a in [1e-6_f64, 1e-3] {
        revolve_through_axis_at(a);
    }
}

fn revolve_through_axis_at(a: f64) {
    let mut s = Session::default();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 1]}, "c": {"point": [a.det_cos(), a.det_sin(), 0]}, "name": "P"}),
    );
    revolve_stop_profile(&mut s);
    let reply = s.execute("solid.revolve", &revolve_stop_params(json!("P")));
    if a < 1e-5 {
        // The plane holds the axis, so main's turn refuses the sliver in its own words.
        reply.expect_err("a sliver below the builder's smallest angle");
        return;
    }
    reply.expect("a reachable plane builds");
    let volume = solidcraft_kernel::measure(&s.model.state().body("B").unwrap().body).unwrap().volume;
    let want = a / 2.0 * (64.0 - 25.0) * 4.0;
    assert!((volume - want).abs() < want * 1e-3, "got {volume}, expected {want}");
}

/// The out-of-range refusal names the design's unit and its limit in that unit.
#[test]
fn revolve_to_plane_range_error_uses_the_design_unit() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": "5e8 in", "name": "P"}));
    revolve_stop_profile(&mut s);
    let error = s.execute("solid.revolve", &revolve_stop_params(json!("P"))).expect_err("out of range").to_string();
    assert!(error.contains("out of range") && error.contains("393701 in") && !error.contains("mm"), "{error}");
}

#[test]
fn revolve_to_a_point_still_ends_at_its_angle() {
    let mut s = Session::default();
    revolve_stop_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!([5, 5, 0])));
    let volume = body(&mut s, "B")["volume_mm3"].as_f64().unwrap();
    // A 45-degree turn sweeps one eighth of the full annulus.
    let want = PI * (8.0 * 8.0 - 5.0 * 5.0) * 4.0 / 8.0;
    assert!((volume - want).abs() < want * EXACT, "got {volume}, expected {want}");
}

/// The fence of case 5: x 0..2, y 0..12, z −2..2, then the usual XZ profile.
fn fence_beside_profile(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, 0, -2], "length": 2, "width": 12, "height": 4, "body_name": "Fence"}));
    revolve_stop_profile(s);
}

/// Each of these planes is XZ, which holds the axis: main's path turns half way to its other
/// half, V = (π/2)(8² − 5²)·4 = 78·π.
#[test]
fn revolve_to_coincident_angles_turns_half_way() {
    for angle in [0, 180, 360, 720, -360] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": format!("{angle} deg"), "name": "Turn"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("Turn")));
        check_revolve_stop(&s, &format!("{angle}°"), 0.0, 1.0, 0.0, 0.0, 78.0 * PI);
    }
}

#[test]
fn revolve_to_a_plane_one_degree_off_stops_at_one_degree() {
    // 181° and −179° each sit 1° off the profile plane, on opposite sides. V = 78·θ, θ = π/180.
    let want = 78.0 * PI / 180.0;
    for angle in [181, -179] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": format!("{angle} deg"), "name": "Turn"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("Turn")));
        let phi = f64::from(angle) * PI / 180.0;
        check_revolve_stop(&s, &format!("{angle}°"), -phi.det_sin(), phi.det_cos(), 0.0, 0.0, want);
    }
}

#[test]
fn revolve_to_yz_from_either_quarter_stops_at_a_quarter_turn() {
    // 90° and 270° are both the YZ plane. The profile on +X reaches it at π/2: V = 39·π.
    let want = 39.0 * PI;
    for angle in [90, 270] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": format!("{angle} deg"), "name": "Turn"}));
        revolve_stop_profile(&mut s);
        run(&mut s, "solid.revolve", revolve_stop_params(json!("Turn")));
        let phi = f64::from(angle) * PI / 180.0;
        check_revolve_stop(&s, &format!("{angle}°"), -phi.det_sin(), phi.det_cos(), 0.0, 0.0, want);
    }
}

#[test]
fn revolve_of_a_negative_x_profile_stops_on_the_first_half_plane() {
    use std::f64::consts::FRAC_1_SQRT_2;

    // The mirror of the +X profile: +45° is the long way (3π/4), −45° the short way (π/4).
    for (angle, normal_x, volume_factor) in [(45, -FRAC_1_SQRT_2, 58.5), (-45, FRAC_1_SQRT_2, 19.5)] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": format!("{angle} deg"), "name": "Diagonal"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-8, 0], "p1": [-5, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", revolve_stop_params(json!("Diagonal")));
        check_revolve_stop(&s, &format!("{angle}°"), normal_x, FRAC_1_SQRT_2, 0.0, 0.0, volume_factor * PI);
    }
}

#[test]
fn revolve_to_a_face_of_another_body_uses_that_faces_plane() {
    let mut s = Session::default();
    fence_beside_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!({"face": [0, 11, 0]})));
    // The x = 0 face is the YZ plane: a quarter turn, V = 39·π.
    check_revolve_stop(&s, "x = 0", 1.0, 0.0, 0.0, 0.0, 39.0 * PI);

    // The y = 0 face is XZ, which holds the axis: main's path turns half way to its other
    // half, V = (π/2)(8² − 5²)·4 = 78·π.
    let mut s = Session::default();
    fence_beside_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!({"face": [1, 0, 0]})));
    check_revolve_stop(&s, "y = 0", 0.0, 1.0, 0.0, 0.0, 78.0 * PI);
}

#[test]
fn revolve_of_a_profile_touching_the_axis_stops_on_the_plane() {
    use std::f64::consts::FRAC_1_SQRT_2;

    let touching = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [8, 4]}));
        run(s, "sketch.finish", json!({}));
    };
    let mut s = Session::default();
    touching(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("YZ")));
    // Quarter turn of the disc r = 0..8, height 4: (π/4) · 64 · 4 = 64·π.
    check_revolve_stop(&s, "YZ", 1.0, 0.0, 0.0, 0.0, 64.0 * PI);

    let mut s = Session::default();
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "45 deg", "name": "Diagonal"}));
    touching(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("Diagonal")));
    check_revolve_stop(&s, "45°", -FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0, 0.0, 32.0 * PI);
}

#[test]
fn revolve_to_a_plane_joins_cuts_and_intersects_an_existing_block() {
    // The quarter turn stays in x 0..8, |y| ≤ 8 and |z| ≤ 4, so the 10×20×8 block contains it.
    // Join keeps the block (1600). Cut and intersect differ from that by the sector 39·π.
    let quarter = 39.0 * PI;
    for (operation, want) in [("join", 1600.0), ("cut", 1600.0 - quarter), ("intersect", quarter)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -10, -4], "length": 10, "width": 20, "height": 8, "body_name": "Block"}));
        revolve_stop_profile(&mut s);
        let mut params = revolve_stop_params(json!("YZ"));
        params["operation"] = json!(operation);
        params["targets"] = json!(["Block"]);
        params.as_object_mut().unwrap().remove("body_name");
        s.execute("solid.revolve", &params).unwrap_or_else(|e| panic!("{operation}: {e}"));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{operation}: {:?}", s.model.results);
        let names: Vec<_> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names.len(), 1, "{operation}: {names:?}");
        let volume = body(&mut s, &names[0])["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < want * EXACT, "{operation}: got {volume}, expected {want}");
    }
}

#[test]
fn revolve_of_two_regions_stops_each_on_the_plane() {
    use solidcraft_geom::PlaneGeom;

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [8, 1]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 3], "p1": [8, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "R", "axis": "Z", "operation": "new", "to": "YZ"}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 2, "two regions");
    // Each band is 1 tall: (π/4) · (8² − 5²) · 1 = 39·π/4.
    let want = 39.0 * PI / 4.0;
    for mb in &state.bodies {
        let swept = &mb.body;
        assert!(
            (0..swept.face_count()).any(|i| swept.planar_face(i).is_some_and(|p| {
                let n = p.normal();
                n.x.abs() > 1.0 - EXACT && p.origin.x.abs() < EXACT
            })),
            "{}: missing the end face on x = 0",
            mb.name
        );
        let volume = solidcraft_kernel::measure(swept).unwrap().volume;
        assert!((volume - want).abs() < want * EXACT, "{}: got {volume}, expected {want}", mb.name);
    }
}

#[test]
fn revolve_about_a_sketch_line_to_an_axis_point_plane_keeps_volume() {
    // Quarter turn of the band r = 1..3, length 5: (π/4) · (3² − 1²) · 5 = 10·π, for every axis pose.
    let want = 10.0 * PI;
    let mut worst = 0.0;
    let mut worst_got = 0.0;
    let mut worst_at = (0.0, 0.0);
    for alpha_deg in [30.0, 37.0, 53.13, 61.3] {
        let alpha = alpha_deg * PI / 180.0;
        let (cos_a, sin_a) = (alpha.det_cos(), alpha.det_sin());
        let d = (cos_a, sin_a, 0.0);
        let n = (sin_a, -cos_a, 0.0);
        for i in 0..15 {
            let t = i as f64 * 1000.0 / 14.0;
            let origin = (t * -sin_a, t * cos_a, 0.0);
            let point = [origin.0 + n.0, origin.1 + n.1, 0.0];
            let mut s = Session::default();
            run(
                &mut s,
                "sketch.create",
                json!({"plane": {"origin": [origin.0, origin.1, 0.0], "x_dir": [d.0, d.1, d.2], "y_dir": [0.0, 0.0, 1.0]}, "name": "S"}),
            );
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["Axis"], "construction": true}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 1], "p1": [5, 3]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "construct.plane.axis_point", json!({"axis": {"sketch": "S", "curve": "Axis"}, "point": {"point": point}, "name": "Stop"}));
            s.execute("solid.revolve", &json!({"sketch": "S", "axis": "Axis", "operation": "new", "to": "Stop", "body_name": "B"}))
                .unwrap_or_else(|e| panic!("α={alpha_deg} t={t}: {e}"));
            let got = body(&mut s, "B")["volume_mm3"].as_f64().unwrap();
            let rel = (got - want).abs() / want;
            if rel > worst {
                worst = rel;
                worst_got = got;
                worst_at = (alpha_deg, t);
            }
        }
    }
    assert!(worst < EXACT, "worst |got-want|/want {worst} at (α={}, t={}): got {worst_got}, expected {want}", worst_at.0, worst_at.1);
}

#[test]
fn revolve_to_a_forty_five_degree_plane_survives_reload_undo_and_redo() {
    use std::f64::consts::FRAC_1_SQRT_2;

    let mut s = Session::default();
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "45 deg", "name": "Diagonal"}));
    revolve_stop_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("Diagonal")));
    // +45° is first crossed at π/4: V = 19.5·π.
    let want = 19.5 * PI;
    let stop = |s: &Session, stage: &str| check_revolve_stop(s, stage, -FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0, 0.0, want);
    stop(&s, "after creation");
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    stop(&Session::new(doc), "after reopening");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().body("B").is_none(), "undo kept B");
    run(&mut s, "edit.redo", json!({}));
    stop(&s, "after redo");
}

#[test]
fn hostile_revolve_stops_are_refused() {
    let mut built = Session::default();
    fence_beside_profile(&mut built);
    let before = built.doc.to_json();
    for (to, text) in [
        (json!({"face": [1e300, 0.0, 0.0]}), "face point must be three finite world coordinates"),
        (json!({"face": [500.0, 500.0, 500.0]}), "no face of a body is at [500, 500, 500]; pick a point on a flat face, or a plane"),
        (json!("NoSuchPlane"), "`plane`: no plane `NoSuchPlane` (a plane is "),
    ] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
        let loaded = s.doc.to_json();
        let error = s.execute("solid.revolve", &revolve_stop_params(to.clone())).unwrap_err();
        assert!(matches!(&error, EngineError::BadParams { cmd, msg } if cmd == "solid.revolve" && msg.starts_with(text)), "{to}: {error:?}");
        assert_eq!(s.doc.to_json(), loaded, "{to} changed the design: {error}");
        assert_eq!(loaded, before, "{to}: reloaded design drifted");
    }
}

/// A surface revolve's angle that is no number or expression is refused naming it, as Revolve's is,
/// not read as left out, which built a full turn. A curved face picked for a revolve (or a sweep)
/// says it cannot be revolved (or swept), not that it cannot be extruded.
#[test]
fn a_surface_revolve_refuses_an_angle_it_cannot_read_and_a_curved_face_names_the_command() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 10]], "ids": ["c1"]}));
    run(&mut s, "sketch.finish", json!({}));
    let features = s.doc.features.len();
    for (key, value, want) in [
        ("angle", json!(true), "`angle` must be a number or an expression"),
        ("angle", json!([1]), "`angle` must be a number or an expression"),
        ("angle", json!(1e12), "`angle` must be a number between -1e9 and 1e9"),
        ("angle2", json!(true), "`angle2` must be a number or an expression"),
    ] {
        let mut p = json!({"sketch": "P", "curves": ["c1"], "axis": "y"});
        p[key] = value.clone();
        let e = s.execute("surface.revolve", &p).unwrap_err().to_string();
        assert!(e.contains(want), "{key} {value}: {e}");
    }
    assert_eq!(s.doc.features.len(), features, "a refused surface revolve left a feature");
    // An angle left out or null is a full turn, as before: 2 pi 30 10 of wall.
    run(&mut s, "surface.revolve", json!({"sketch": "P", "curves": ["c1"], "axis": "y", "angle": null, "angle2": null}));
    let area = run(&mut s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap_or(0.0);
    assert!((area - 2.0 * PI * 30.0 * 10.0).abs() < 1e-6, "{area}");

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 10, "height": 20, "body_name": "Cyl"}));
    for (command, extra, want) in [
        ("solid.revolve", json!({"axis": {"origin": [30, 0, 0], "dir": [0, 1, 0]}}), "only planar faces can be revolved"),
        ("solid.sweep", json!({"path": ["p"]}), "only planar faces can be swept"),
        ("solid.extrude", json!({"distance": 5}), "only planar faces can be extruded"),
    ] {
        let mut p = json!({"face": [10, 0, 10]});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        let e = s.execute(command, &p).unwrap_err().to_string();
        assert!(e.contains(want), "{command}: {e}");
    }
}

/// To Object picks the face that is at the picked point, not the first body with any face
/// near it. Here the pick is on a post (r 2.75) only 2 mm above a plate: the ridge must end
/// on the post. Before, the plate (within 5 % of its size of the pick) was taken as the
/// target, nothing trimmed the tool, and the ridge ran past the post.
#[test]
fn extrude_to_a_cylinder_beside_another_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-98, -5, 0], "length": 101, "width": 10, "height": 3, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 2.75, "height": 10, "body_name": "Post"}));
    // A ridge above the plate, y -1.5..0, z 4..7, from the plate's far end towards the post.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-98, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "End"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1.5, 4], "p1": [0, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "End", "to": [-2.75, 0, 5], "operation": "new", "body_name": "Ridge"}));
    let b = body(&mut s, "Ridge");
    // Its end follows the post: farthest at the ridge's edge y = -1.5, x = -√(2.75² − 1.5²).
    let end = b["bbox"]["max"][0].as_f64().unwrap_or(f64::MAX);
    assert!((end + (2.75f64 * 2.75 - 1.5 * 1.5).sqrt()).abs() < 1e-3, "{b}");
    assert!((b["bbox"]["min"][0].as_f64().unwrap_or(0.0) + 98.0).abs() < 1e-6, "{b}");
}

/// A window cut To Object through the side of a tube (r 20 outside, 18 inside), up to the inside
/// face: it takes the wall under the profile and nothing else. Before, the tool ended in the
/// curved inner face: the tool less the tube kept only the air before the wall and cut nothing,
/// or the boolean failed on the coincident curved faces. Picking the outside face from inside
/// the wall cuts back to it.
#[test]
fn cut_to_the_far_side_of_a_curved_wall() {
    let tube = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "Tube"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bore"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 18}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": 20, "operation": "cut"}));
        s
    };
    let volume = |s: &mut Session| body(s, "Tube")["volume_mm3"].as_f64().unwrap_or(0.0);
    let wall = |x: f64, r: f64| (r * r - x * x).sqrt();
    let n = 2000;
    let between = |r0: f64, r1: f64| -> f64 {
        (0..n).map(|i| -3.0 + 6.0 * (i as f64 + 0.5) / n as f64).map(|x| (wall(x, r1) - wall(x, r0)) * 4.0 * 6.0 / n as f64).sum()
    };
    // From outside the tube, through the wall, to its inside face.
    let mut s = tube();
    let whole = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Window"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Window", "to": [0, -18, 10], "operation": "cut"}));
    let removed = whole - volume(&mut s);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // The same window cut 20 mm, ending in the bore: the tube's own facets set its volume.
    let mut plain = tube();
    run(&mut plain, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Window"}));
    run(&mut plain, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut plain, "sketch.finish", json!({}));
    run(&mut plain, "solid.extrude", json!({"sketch": "Window", "distance": -20, "operation": "cut"}));
    let reference = whole - volume(&mut plain);
    assert!((removed - reference).abs() < reference * 1e-6, "removed {removed}, a 20 mm cut {reference}");
    let want = between(18.0, 20.0);
    assert!((removed - want).abs() < want * 2e-2, "removed {removed}, want {want}");
    // From inside the wall (y = -19) back out to the outside face.
    let mut s = tube();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -19, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Window"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Window", "to": [0, -20, 10], "operation": "cut"}));
    let removed = whole - volume(&mut s);
    let want: f64 = (0..n).map(|i| -3.0 + 6.0 * (i as f64 + 0.5) / n as f64).map(|x| (wall(x, 20.0) - 19.0) * 4.0 * 6.0 / n as f64).sum();
    assert!((removed - want).abs() < want * 2e-2, "removed {removed}, want {want}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// A 2 wide slot sketched on the plane y = 0 through a body's axis (z), over x in [-1, 1] and
/// z in [`z0`, `z1`], named "Slot". Its normal is -y.
fn axial_slot(s: &mut Session, z0: f64, z1: f64) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Slot"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-1, z0], "p1": [1, z1]}));
    run(s, "sketch.finish", json!({}));
}

/// The volume a cut of [`axial_slot`] from y = 0 along -y takes from a body of revolution about z
/// with outside radius `outer(z)` and a bore of radius `bore`: the integral over z of the
/// section between the bore and the outside, where the integral of sqrt(r^2 - x^2) over x in
/// [-1, 1] is sqrt(r^2 - 1) + r^2 asin(1 / r). The integral over z by Simpson's rule on 2000
/// steps, whose error for these smooth sections is far below 1e-9 relative.
fn slot_through_wall(outer: impl Fn(f64) -> f64, bore: f64, z0: f64, z1: f64) -> f64 {
    let under = |r: f64| (r * r - 1.0).sqrt() + r * r * (1.0 / r).det_asin();
    let section = |z: f64| under(outer(z)) - under(bore);
    let n = 2000;
    let step = (z1 - z0) / n as f64;
    let inner: f64 = (1..n).map(|i| section(z0 + step * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum();
    (section(z0) + inner + section(z1)) * step / 3.0
}

/// Cuts [`axial_slot`] To Object up to the point `to` on body `name`'s outside face, with or
/// without Extend to Face, checks the cut built, and returns the volume it took.
fn cut_slot_to(s: &mut Session, name: &str, to: [f64; 3], extend: bool) -> f64 {
    let volume = |s: &mut Session| body(s, name)["volume_mm3"].as_f64().unwrap_or(0.0);
    let whole = volume(s);
    run(s, "solid.extrude", json!({"sketch": "Slot", "to": to, "extend_to_face": extend, "operation": "cut"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name} to {to:?} extend {extend}: {:?}", s.model.results);
    whole - volume(s)
}

// A slot sketched on the plane through a bored body's axis, cut To Object up to the body's
// outside face: the middle of the profile is in the bore, so a line from it along the extrusion
// meets the bore's face before the outside one. The cut ends on the outside face, wherever on it
// the pick is, and takes the wall under the slot, for a cylinder (the tube), a sphere and a cone
// alike. Before, where the first face the line met was another one, the end fell back to the
// pick's own level, so a pick on the sketch plane was refused as "the To object is where the
// extrude starts".

/// The tube (r 20, bore r 18), the slot over z in [8, 12]: from a pick on the sketch plane and
/// one at 45 degrees round the face, with and without Extend to Face. (The pick at 45 degrees
/// ended on the face before too; it stays as a check.)
#[test]
fn a_cut_to_a_tube_s_outside_behind_its_bore_ends_on_the_outside() {
    let want = slot_through_wall(|_| 20.0, 18.0, 8.0, 12.0);
    let half = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    for extend in [false, true] {
        for to in [[20.0, 0.0, 10.0], [half, -half, 10.0]] {
            let mut s = tube();
            axial_slot(&mut s, 8.0, 12.0);
            let removed = cut_slot_to(&mut s, "Tube", to, extend);
            assert!((removed - want).abs() < want * EXACT, "tube to {to:?} extend {extend}: removed {removed}, want {want}");
        }
    }
}

/// A ball r 20 about the origin with a bore r 4 along z, the slot over z in [-2, 2], picked on
/// the sketch plane.
#[test]
fn a_cut_to_a_ball_s_outside_behind_its_bore_ends_on_the_outside() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 20, "body_name": "Ball"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -25], "radius": 4, "height": 50, "operation": "cut", "targets": ["Ball"]}));
    axial_slot(&mut s, -2.0, 2.0);
    let removed = cut_slot_to(&mut s, "Ball", [20.0, 0.0, 0.0], false);
    let want = slot_through_wall(|z| (400.0 - z * z).sqrt(), 4.0, -2.0, 2.0);
    assert!((removed - want).abs() < want * EXACT, "ball: removed {removed}, want {want}");
}

/// A frustum of radius 10 + z tan 5 degrees, 20 tall, with a bore r 4 along z, the slot over z
/// in [8, 12], picked on the sketch plane.
#[test]
fn a_cut_to_a_frustum_s_outside_behind_its_bore_ends_on_the_outside() {
    let tan = 5f64.to_radians().det_tan();
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 20, "taper": "5 deg", "body_name": "Frustum"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -5], "radius": 4, "height": 30, "operation": "cut", "targets": ["Frustum"]}));
    axial_slot(&mut s, 8.0, 12.0);
    let removed = cut_slot_to(&mut s, "Frustum", [10.0 + 10.0 * tan, 0.0, 10.0], false);
    let want = slot_through_wall(|z| 10.0 + z * tan, 4.0, 8.0, 12.0);
    assert!((removed - want).abs() < want * EXACT, "frustum: removed {removed}, want {want}");
}

/// A To face the line from the profile's middle never meets is still refused: the slot beside
/// the tube (x in [25, 27], outside its radius 20) cut To Object up to the tube's outside face.
#[test]
fn a_cut_to_a_face_its_profile_never_meets_is_refused() {
    let mut s = tube();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Beside"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25, 8], "p1": [27, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.extrude", &json!({"sketch": "Beside", "to": [0, -20, 10], "operation": "cut"})).expect_err("refused");
    assert!(err.to_string().contains("reaches past the To face"), "{err}");
}

/// A tube r 20 outside, 18 inside, 20 high, named "Tube".
fn tube() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "Tube"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 18}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": 20, "operation": "cut"}));
    s
}

/// A 6 x 4 window sketched on the plane y = `y`, facing the tube: x in [-3, 3], z in [8, 12].
fn window(s: &mut Session, y: f64) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Window"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(s, "sketch.finish", json!({}));
}

/// The area between the x axis and the circle of radius `r` about Z over the window's x in
/// [-3, 3]: the integral of sqrt(r^2 - x^2), in closed form.
fn under_arc(r: f64) -> f64 {
    3.0 * (r * r - 9.0).sqrt() + r * r * (3.0 / r).det_asin()
}

/// The volume of the window's prism (4 tall) between the cylinders of radii `r0` and `r1` about
/// Z: the wall of the tube under the window is `wall_between(18, 20)`.
fn wall_between(r0: f64, r1: f64) -> f64 {
    4.0 * (under_arc(r1) - under_arc(r0))
}

/// The volume of the window's prism from y = -30 to the cylinder of radius `r` about Z.
fn post_to(r: f64) -> f64 {
    4.0 * (6.0 * 30.0 - under_arc(r))
}

/// How far a measured volume may lie from its closed form, relative: `volume_mm3` is SMLib's
/// exact measure of the B-rep (planes and cylinders here), not of the display mesh, so only its
/// numerical integration and the kernel's tolerance part them.
const EXACT: f64 = 1e-6;

/// #12617: a To offset on a curved face ends the extent that far past the face along the
/// travel, or that far short of it when negative, on the near face and on the far face alike.
/// Cuts from outside the tube: to the outside face 1 past it, and to the inside face 1 short
/// of it, both take the wall between r 19 and 20; to the inside face 1 past it takes the wall
/// (the bore is air); to the outside face 1 short of it takes nothing, with no error.
#[test]
fn a_to_offset_on_a_curved_face_ends_that_far_past_it() {
    let volume = |s: &mut Session| body(s, "Tube")["volume_mm3"].as_f64().unwrap_or(0.0);
    let cut = |to: [f64; 3], to_offset: f64| -> f64 {
        let mut s = tube();
        let whole = volume(&mut s);
        window(&mut s, -30.0);
        run(&mut s, "solid.extrude", json!({"sketch": "Window", "to": to, "to_offset": to_offset, "operation": "cut"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "to {to:?} offset {to_offset}: {:?}", s.model.results);
        whole - volume(&mut s)
    };
    let outer_mm = wall_between(19.0, 20.0);
    let past_outer = cut([0.0, -20.0, 10.0], 1.0);
    assert!((past_outer - outer_mm).abs() < outer_mm * EXACT, "1 past the outside face removed {past_outer}, want {outer_mm}");
    let short_of_inner = cut([0.0, -18.0, 10.0], -1.0);
    assert!((short_of_inner - outer_mm).abs() < outer_mm * EXACT, "1 short of the inside face removed {short_of_inner}, want {outer_mm}");
    let wall = wall_between(18.0, 20.0);
    let past_inner = cut([0.0, -18.0, 10.0], 1.0);
    assert!((past_inner - wall).abs() < wall * EXACT, "1 past the inside face removed {past_inner}, want the wall {wall}");
    let short_of_outer = cut([0.0, -20.0, 10.0], -1.0);
    assert!(short_of_outer.abs() < 1e-6, "1 short of the outside face removed {short_of_outer}");
}

/// #12617: the input main once refused, kept as it was: a window sketched on y = -30, cut To the
/// tube's inside face at [0, -18, 10] with To offset 2. It builds now: the end lies 2 past the
/// inside face, in the bore, so the cut takes the wall under the window between r 18 and 20.
/// (The inside face's offset 2 the wrong way round lies exactly on the outside face.)
#[test]
fn a_to_offset_2_past_the_inside_face_of_a_tube_cuts_through_its_wall() {
    let mut s = tube();
    let whole = body(&mut s, "Tube")["volume_mm3"].as_f64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    s.execute("solid.extrude", &json!({"to": [0, -18, 10], "to_offset": 2.0, "operation": "cut"})).expect("the cut builds");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let removed = whole - body(&mut s, "Tube")["volume_mm3"].as_f64().unwrap();
    let want = wall_between(18.0, 20.0);
    assert!((removed - want).abs() < want * EXACT, "removed {removed}, want the wall {want}");
}

/// #12617: a profile the offset surface misses is refused, not run out to the far end of the
/// extent: a window at x 19.2..19.8 crosses the tube's outside face (r 20) but not its offset 1
/// past it (r 19), so a New Body To that face with To offset 1 has nowhere to end.
#[test]
fn a_profile_the_offset_surface_misses_is_refused() {
    let mut s = tube();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Edge"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [19.2, 8], "p1": [19.8, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let made =
        s.execute("solid.extrude", &json!({"sketch": "Edge", "to": [0, -20, 10], "to_offset": 1.0, "operation": "new_body", "body_name": "Post"}));
    assert!(made.is_err(), "a New Body the offset surface misses was made: {:?}", body(&mut s, "Post"));
}

/// #12617: a Join To Object on a curved face with a negative offset stops that far short of
/// the face: a post from y = -30 to the tube's outside face 2 short of it fills up to r 22.
#[test]
fn a_join_to_a_curved_face_with_an_offset_stops_that_far_short() {
    let volume = |s: &mut Session| body(s, "Tube")["volume_mm3"].as_f64().unwrap_or(0.0);
    let mut s = tube();
    let whole = volume(&mut s);
    window(&mut s, -30.0);
    run(&mut s, "solid.extrude", json!({"sketch": "Window", "to": [0.0, -20.0, 10.0], "to_offset": -2.0, "operation": "join"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let added = volume(&mut s) - whole;
    let want = post_to(22.0);
    assert!((added - want).abs() < want * EXACT, "added {added}, want {want}");
}

/// #12617: a New Body To Object on a curved face keeps its To offset too: a post from y = -30 to
/// the tube's outside face 2 short of it ends at r 22, not on the face.
#[test]
fn a_new_body_to_a_curved_face_with_an_offset_stops_that_far_short() {
    let mut s = tube();
    window(&mut s, -30.0);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Window", "to": [0.0, -20.0, 10.0], "to_offset": -2.0, "operation": "new_body", "body_name": "Post"}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let made = body(&mut s, "Post")["volume_mm3"].as_f64().unwrap_or(0.0);
    let want = post_to(22.0);
    assert!((made - want).abs() < want * EXACT, "made {made}, want {want}");
}

/// A To offset that carries the end back across the start, away from a curved To face, ends at
/// that level as for a plane: the extrusion never meets the face, so it is not run through the
/// part and trimmed back to it. Here the counterbore's ceiling, extruded down to a point 1 mm up
/// the bore with an offset of -3, fills the counterbore from 1 mm to 3 mm. It used to keep the
/// whole run-through tool, a post far out of the plate's bottom, and SMLib refused that join on
/// an imported plate.
#[test]
fn a_to_offset_back_across_the_start_from_a_curved_face_ends_at_its_level() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 6, "body_name": "Plate"}));
    for (name, radius, depth) in [("Counterbore", 8.0, 3.0), ("Bore", 3.2, 6.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "distance": depth, "operation": "cut"}));
    }
    let before = body(&mut s, "Plate")["volume_mm3"].as_f64().unwrap();
    let wall = [3.2 * 0.8_f64.det_cos(), 3.2 * 0.8_f64.det_sin(), 4.0];
    run(&mut s, "solid.extrude", json!({"face": [5, 0, 3], "to": wall, "to_offset": -3, "operation": "join"}));
    let b = body(&mut s, "Plate");
    assert!(b["bbox"]["min"][2].as_f64().unwrap().abs() < 1e-6, "nothing below the plate: {b}");
    let added = b["volume_mm3"].as_f64().unwrap() - before;
    let expected = PI * (8.0 * 8.0 - 3.2 * 3.2) * 2.0;
    assert!((added - expected).abs() / expected < 1e-3, "added {added}, expected {expected}");
}

/// #16713: a Cut To Object from a face of the body (the profile starts inside its material) up to
/// a curved face the body also has, a bore here, was refused with "nothing lies between the
/// profile and the To object": the tool less the body kept only the air beyond. It takes the
/// material between the profile and the bore's surface, as the preview shows.
#[test]
fn cut_to_a_curved_face_from_inside_the_material_takes_the_material_between() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    // A bore along y, radius 2, its axis at z 6: its underside is 4 mm above the bottom.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 6], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": -20, "operation": "cut"}));
    let before = body(&mut s, "Block")["volume_mm3"].as_f64().unwrap_or(0.0);
    // A slot on the bottom face, 2 wide and 10 long, up to the bore's underside.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1, -5], "p1": [1, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "to": [0, 0, 4], "operation": "cut"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let removed = before - body(&mut s, "Block")["volume_mm3"].as_f64().unwrap_or(0.0);
    // The slot's material under the bore: over x in [-1, 1] the area between z = 0 and the
    // bore's underside z = 6 - sqrt(4 - x^2) is 12 - (sqrt(3) + 2 pi / 3) = 8.173554, times
    // the slot's 10 mm length.
    let want = 81.73554;
    assert!((removed - want).abs() < want * 1e-2, "removed {removed}, want {want}");
}

/// #16713: a Join To Object from the air up to a curved face, the underside of a bar, adds the
/// post between the profile and that surface: the bar and the post make one body.
#[test]
fn join_up_to_a_curved_face_adds_the_material_between() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 20], "operation": "join"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let joined = body(&mut s, "Bar")["volume_mm3"].as_f64().unwrap_or(0.0);
    // The bar is 100 pi * 40 = 4000 pi. The post over x in [-4, 4], y in [-5, 5] runs from z = 0 up
    // to the bar's underside z = 30 - sqrt(100 - y^2): its section is
    // 300 - (25 sqrt(3) + 50 pi / 3) over y, so 8 * that = 2400 - 200 sqrt(3) - 400 pi / 3 =
    // 1634.7108 in volume. It lies wholly outside the bar, so the volumes add.
    let want = 4000.0 * PI + 1634.7108;
    assert!((joined - want).abs() < want * 1e-3, "joined {joined}, want {want}");
}

/// #17339: a Join To Object up to the side of a cone adds the post between the profile and that
/// side, whether the cone widens along its axis or narrows (its record's half angle is negative,
/// which the split at the To face's surface refused as "not supported yet").
#[test]
fn join_up_to_a_cone_that_narrows_or_widens_adds_the_material_between() {
    // Each case: the taper, and the volume the post adds. The post runs from y = -30 to the
    // cone's side y = -sqrt(r(z)^2 - x^2) with r(z) = 10 + z tan(taper), over x in [-2, 2] and z
    // in [8, 12]. Its section at height z is 4 * 30 less the circle's segment area over x in
    // [-2, 2], which is 2 sqrt(r^2 - 4) + r^2 asin(2 / r); the volume is that section integrated
    // over z from 8 to 12, worked out by hand. `side_y` is r(10) = 10 + 10 tan(taper), where the
    // cone's side meets the plane x = 0 at mid height.
    for (taper, side_y, want) in [(5.0f64, 10.874_886_635_259, 306.987_791_698_09), (-5.0f64, 9.125_113_364_741, 335.175_842_137_3)] {
        let mut s = Session::default();
        // A frustum of radius 10 at z 0, 20 tall: radius 10 + z tan(taper).
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 20, "taper": format!("{taper} deg"), "body_name": "Frustum"}));
        let before = body(&mut s, "Frustum")["volume_mm3"].as_f64().unwrap_or(0.0);
        // A 4 by 4 post from the plane y = -30 along +y, over x in [-2, 2] and z in [8, 12].
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, 8], "p1": [2, 12]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, -side_y, 10], "operation": "join"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "taper {taper}: {:?}", s.model.results);
        let added = body(&mut s, "Frustum")["volume_mm3"].as_f64().unwrap_or(0.0) - before;
        assert!((added - want).abs() < want * 1e-3, "taper {taper}: added {added}, want {want}");
    }
}

/// #16713: a profile that only partly lies over the To face is refused, not run on past it.
#[test]
fn cut_to_a_curved_face_the_profile_partly_misses_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    // 24 across the bar's 20: the profile reaches past its side.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -12], "p1": [4, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "body_name": "Post"})).expect_err("refused");
    assert!(err.to_string().contains("reaches past the To face"), "{err}");
}

/// #20389: a Cut To Object up to a round from the far side of the part ends at the round, not
/// where the tool first meets the round's cylinder extended (its back, inside the part, where
/// there is no round), with a To offset and with none (the profile overhangs the round, 1 below
/// the plate). A 40 by 30 by 5 plate with its corner at (40, 30) rounded R10, and a cut from the
/// plane x = -10 along +x over y in [22, 28] and z in [-1, 4]: in the plate, z in [0, 4], it
/// takes x from 0 to the round's offset cylinder x = 30 + sqrt(r^2 - (y - 20)^2), r = 10 + the
/// offset, so 4 times 6 * 30 plus the integral of sqrt(r^2 - u^2) over u in [2, 8]. Ending at
/// the cylinder's back, x = 30 - sqrt(...), it took 4 times 6 * 30 less that integral. The same
/// profile over z in [1, 4] lies wholly over the round: 3 times as much, with an offset and with
/// none (with none it ended at the plate's side x = 0, on the review of #20536).
#[test]
fn cut_to_a_round_from_the_far_side_ends_at_the_round() {
    // The profile from z = -1 overhangs the round below the plate; from z = 1 it lies wholly
    // over it, and the cut is 3 deep in z instead of 4.
    for (bottom, depth, to_offset) in [(-1, 4.0, -1.57f64), (-1, 4.0, 0.0), (1, 3.0, -1.57), (1, 3.0, 0.0)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 5, "body_name": "Plate"}));
        run(&mut s, "solid.fillet", json!({"body": "Plate", "edges": [[40, 30, 2.5]], "radius": 10}));
        let before = body(&mut s, "Plate")["volume_mm3"].as_f64().unwrap_or(0.0);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [-10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [22, bottom], "p1": [28, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        let d = 10.0 / 2f64.sqrt();
        run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [30.0 + d, 20.0 + d, 2.5], "to_offset": to_offset, "operation": "cut"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "z from {bottom}, offset {to_offset}: {:?}", s.model.results);
        let removed = before - body(&mut s, "Plate")["volume_mm3"].as_f64().unwrap_or(0.0);
        let r = 10.0 + to_offset;
        let primitive = |u: f64| u / 2.0 * (r * r - u * u).sqrt() + r * r / 2.0 * (u / r).det_asin();
        let want = depth * (180.0 + primitive(8.0) - primitive(2.0));
        assert!((removed - want).abs() < want * 1e-3, "z from {bottom}, offset {to_offset}: removed {removed}, want {want}");
    }
}

/// #20389: a New Body To Object up to a round from the far side of the part is one body, not
/// the piece up to the back of the round's cylinder and the piece beyond it, apart at a seam on
/// that cylinder. The plate and profile of `cut_to_a_round_from_the_far_side_ends_at_the_round`,
/// no offset: the body runs from x = -10 to the round, x = 30 + sqrt(100 - (y - 20)^2), over y in
/// [22, 28] and z in [-1, 4], so it holds 5 times 6 * 40 plus the integral of sqrt(100 - u^2)
/// over u in [2, 8].
#[test]
fn a_new_body_to_a_round_from_the_far_side_is_one_body() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 5, "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"body": "Plate", "edges": [[40, 30, 2.5]], "radius": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [22, -1], "p1": [28, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    let d = 10.0 / 2f64.sqrt();
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [30.0 + d, 20.0 + d, 2.5], "operation": "new_body", "body_name": "Post"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 2, "the plate and one post");
    let primitive = |u: f64| u / 2.0 * (100.0 - u * u).sqrt() + 50.0 * (u / 10.0).det_asin();
    let want = 5.0 * (240.0 + primitive(8.0) - primitive(2.0));
    let got = body(&mut s, "Post")["volume_mm3"].as_f64().unwrap_or(0.0);
    assert!((got - want).abs() < want * 1e-3, "post {got}, want {want}");
}

/// A profile that reaches past the edges of a curved To face, where the face's surface extended
/// still lies across it, ends at that extended surface with no To offset as it does with one: a
/// 40 by 30 by 5 plate with its corner at (40, 30) rounded R10, and a Join from the plane x = 60
/// back along -x to the round, over y in [22, 28] and z in [-1, 4], 1 below the plate. It was
/// refused ("the profile reaches past the To face") while a To offset of 0.5 built. The post runs
/// from x = 60 to the round's cylinder x = 30 + sqrt(100 - (y - 20)^2) over all 5 of its height
/// (below the plate, to the cylinder extended), so it adds 5 times 6 * 30 less the integral of
/// sqrt(100 - u^2) over u in [2, 8].
#[test]
fn join_to_a_round_the_profile_overhangs_ends_at_its_extended_surface() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 5, "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"body": "Plate", "edges": [[40, 30, 2.5]], "radius": 10}));
    let before = body(&mut s, "Plate")["volume_mm3"].as_f64().unwrap_or(0.0);
    // The sketch's x runs along -y, so its normal is -x.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [60, 0, 0], "x_dir": [0, -1, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-28, -1], "p1": [-22, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    let d = 10.0 / 2f64.sqrt();
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [30.0 + d, 20.0 + d, 2.5], "operation": "join"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let added = body(&mut s, "Plate")["volume_mm3"].as_f64().unwrap_or(0.0) - before;
    let primitive = |u: f64| u / 2.0 * (100.0 - u * u).sqrt() + 50.0 * (u / 10.0).det_asin();
    let want = 5.0 * (180.0 - (primitive(8.0) - primitive(2.0)));
    assert!((added - want).abs() < want * 1e-3, "added {added}, want {want}");
}

/// #23158: a Join To Object down to the round of a shell's cavity ends on that round. A cylinder
/// r 20, 20 tall, its bottom rim rounded r 5 and shelled 2 in from the top: the cavity's round is
/// the torus of major radius 15 and tube radius 3 about (0, 0, 5), z = 5 - sqrt(9 - u^2) at
/// rho = 15 + u. The ring r 16 to 17 on the top plane, joined down to it, adds the tube between
/// z = 20 and the round: 2 pi times the integral of (15 + sqrt(9 - u^2)) (15 + u) over u in
/// [1, 2]. The round keeps its definition, which a split tool can't evaluate: the extrude was
/// refused ("a blend's label"), and designs from 0.45 that ended on such a round stopped
/// rebuilding in 0.47. A New Body from below up to the outer round (tube radius 5) of the
/// cylinder, not shelled, was refused the same way: it holds 2 pi times the integral of
/// (15 - sqrt(25 - u^2)) (15 + u) over u in [1, 2], from z = -10.
#[test]
fn extrude_to_a_round_along_a_curved_edge_ends_on_it_shelled_or_not() {
    // The integrals of sqrt(r^2 - u^2) and of u sqrt(r^2 - u^2), over u in [1, 2].
    let f = |r: f64| {
        let p = |u: f64| u / 2.0 * (r * r - u * u).sqrt() + r * r / 2.0 * (u / r).det_asin();
        p(2.0) - p(1.0)
    };
    let g = |r: f64| ((r * r - 1.0).det_powf(1.5) - (r * r - 4.0).det_powf(1.5)) / 3.0;
    // The integral of 15 + u over u in [1, 2].
    let ring = 16.5;
    let cup = |s: &mut Session| {
        run(s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "Cup"}));
        run(s, "solid.fillet", json!({"body": "Cup", "edges": [[20, 0, 0]], "radius": 5}));
    };
    let ring_sketch = |s: &mut Session, z: f64| {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Ring"}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 16}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 17}));
        run(s, "sketch.finish", json!({}));
    };
    // A point of the torus of tube radius r about the axis at 45 degrees, half way round its arc.
    let on_round = |r: f64| {
        let (rho, z) = (15.0 + r / 2f64.sqrt(), 5.0 - r / 2f64.sqrt());
        [rho / 2f64.sqrt(), rho / 2f64.sqrt(), z]
    };

    let mut s = Session::default();
    cup(&mut s);
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 20]], "thickness": 2}));
    let before = body(&mut s, "Cup")["volume_mm3"].as_f64().unwrap_or(0.0);
    ring_sketch(&mut s, 20.0);
    let to = on_round(3.0);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Ring", "profiles": [{"point": [16.5, 0]}], "direction": "negative", "to": to, "operation": "join"}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "the post joins the cup");
    let added = body(&mut s, "Cup")["volume_mm3"].as_f64().unwrap_or(0.0) - before;
    let want = 2.0 * PI * (15.0 * ring + g(3.0) + 15.0 * f(3.0));
    assert!((added - want).abs() < want * EXACT, "added {added}, want {want}");

    let mut s = Session::default();
    cup(&mut s);
    ring_sketch(&mut s, -10.0);
    let to = on_round(5.0);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Ring", "profiles": [{"point": [16.5, 0]}], "direction": "positive", "to": to, "operation": "new_body", "body_name": "Post"}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = body(&mut s, "Post")["volume_mm3"].as_f64().unwrap_or(0.0);
    let want = 2.0 * PI * (15.0 * ring - g(5.0) - 15.0 * f(5.0));
    assert!((got - want).abs() < want * EXACT, "post {got}, want {want}");
}

#[cfg(feature = "solidcore")]
/// #17707: two cylinders of radius 15 whose axes cross at 60°, joined. The tilted one's end face
/// lies 5 mm from where the axes cross, so the other cylinder cuts it and leaves two crescents
/// outside. Each crescent, extruded as a Join To Object up to the first cylinder's wall, adds the
/// sliver between them. The seams of the two cylinders end a few hundredths of a millimetre from
/// the crescents' tips, so each crescent has one very short projected edge; read as a straight
/// line, it put a flat side 1e-5 mm off the cylinder under the tool, and SMLib's check refused
/// the split (profile 1) or the join (profile 0).
///
/// Before the join the body has 8 faces, 18 edges and 12 vertices. The join takes the crescent's
/// face away (one face fewer) and its three edges: its arc of the end circle and the ellipse where
/// the end plane meets the first cylinder, one of them in two pieces where a seam ends on it.
/// The tilted cylinder's wall runs on down to the first cylinder and meets it in two ellipse arcs
/// that cross where the two walls touch, (±15, -75, 0) on the crescent's side: a new vertex
/// there. One seam, the tilted cylinder's (profile 0) or the first cylinder's (profile 1), now
/// ends on those arcs and splits one of them: three new edges. So 7 faces, 18 edges, 13 vertices,
/// one shell.
///
/// The sliver's volume is the integral over the crescent of the distance from the end face, along
/// the tilted axis, to the first cylinder's wall. In the end face's frame (u along x, v square to
/// it in the face, c = 5 sqrt(3) / 2 the height of the face's centre above the first axis) the
/// crescent is u^2 + v^2 <= 225 with u^2 + (c + v / 2)^2 >= 225, v from (c - sqrt 75) / 1.5 to
/// (c + sqrt 75) / 1.5, and the distance is (c + v / 2 - sqrt(225 - u^2)) / (sqrt(3) / 2). The
/// integral over u is closed form, the one over v by quadrature: 8.3467156 mm³.
#[test]
fn join_up_to_a_cylinder_from_a_face_it_cuts_adds_the_sliver_between() {
    let topology = |s: &Session| {
        let state = s.model.state();
        let b = &state.body("Body1").unwrap().body;
        (state.bodies.len(), b.face_count(), b.edge_count(), b.vertex_count(), b.record().shells.len())
    };
    // Whether the body has a vertex where the walls touch on the side x of sign `x`.
    let touch = |s: &Session, x: f64| {
        let state = s.model.state();
        let b = &state.body("Body1").unwrap().body;
        b.record().vertices.iter().any(|v| [v.point[0] - 15. * x, v.point[1] + 75., v.point[2]].iter().all(|d| d.abs() < 1e-6))
    };
    // Profile 0 is the crescent on +x, profile 1 the one on -x.
    for (profile, x) in [(0, 1.), (1, -1.)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 15, "height": 40, "base": [0, -100, 0], "axis": "Y", "operation": "new"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 15, "height": 35, "base": [0, -77.5, 4.330127018922193], "axis": [0, -0.5, 0.8660254037844386], "operation": "join"}),
        );
        run(&mut s, "sketch.create", json!({"plane": {"face": [-14.5, -77.5, 4.330127018922193]}, "project_edges": true, "name": "S"}));
        run(&mut s, "sketch.finish", json!({}));
        let volume = |s: &Session| s.model.state().body("Body1").and_then(|b| b.body.volume_at(1e-4)).unwrap_or(f64::NAN);
        let before = volume(&s);
        assert_eq!(topology(&s), (1, 8, 18, 12, 1), "profile {profile}: before the join");
        assert!(!touch(&s, 1.) && !touch(&s, -1.), "profile {profile}: no vertex where the walls touch yet");
        let to = [-14.931150677683434, -78.64377441378278, -0.7504228399786044];
        let r = s.execute("solid.extrude", &json!({"to": to, "direction": "positive", "operation": "join", "profiles": [profile]}));
        assert!(r.is_ok() && s.model.results.iter().all(|r| r.error.is_none()), "profile {profile}: {r:?} {:?}", s.model.results);
        assert_eq!(topology(&s), (1, 7, 18, 13, 1), "profile {profile}: bodies, faces, edges, vertices, shells");
        assert!(touch(&s, x) && !touch(&s, -x), "profile {profile}: the new vertex is where the walls touch on its side");
        let (added, want) = (volume(&s) - before, 8.346_715_6);
        assert!((added - want).abs() < want * 1e-5, "profile {profile}: added {added}, want {want}");
    }
}

/// #13188: a stored taper of 0 is a straight extrusion, also for a profile with a hole.
#[test]
fn extrude_with_a_taper_of_zero_on_a_profile_with_a_hole_is_straight() {
    let volume = |taper: Option<&str>| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"distance": 10, "body_name": "Plate"});
        if let Some(t) = taper {
            p["taper"] = json!(t);
        }
        run(&mut s, "solid.extrude", p);
        body(&mut s, "Plate")["volume_mm3"].as_f64().unwrap()
    };
    let plain = volume(None);
    // Rectangle less the hole, 10 mm tall; the circle is faceted, so within a thousandth.
    let expected = (40.0 * 30.0 - PI * 25.0) * 10.0;
    assert!((plain - expected).abs() / expected < 1e-3, "{plain} vs {expected}");
    let zero = volume(Some("0 deg"));
    assert!((zero - plain).abs() < 1e-6 * plain, "taper 0 gives {zero}, none gives {plain}");
}

fn through_all_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -30], "length": 60, "width": 60, "height": 60, "body_name": "Blk"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// Through All is measured from where the extrude starts, so a start offset leaves no slab
/// uncut on either side (#16556).
#[test]
fn through_all_cut_with_a_start_offset_goes_all_the_way() {
    for direction in ["symmetric", "positive", "negative"] {
        for offset in [5, -5, 0, 40, -40] {
            let mut s = through_all_block();
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "Sketch1", "through_all": true, "direction": direction, "start_offset": offset, "operation": "cut", "targets": ["Blk"]}),
            );
            let volume = body(&mut s, "Blk")["volume_mm3"].as_f64().unwrap();
            // A one-sided cut only removes what lies on its side of the start.
            let removed = 216000.0 - volume;
            let expected = match direction {
                "symmetric" => 24000.0,
                "positive" => 400.0 * (30.0 - f64::from(offset)).clamp(0.0, 60.0),
                _ => 400.0 * (f64::from(offset) + 30.0).clamp(0.0, 60.0),
            };
            assert!((removed - expected).abs() < 1e-3, "{direction} offset {offset}: removed {removed}, expected {expected}");
        }
    }
}

/// #16780: From and To points at two planes (not faces) above a board, the To plane within the
/// board's pick tolerance of its top face, run from the From plane to the To plane. The To plane
/// was taken for the board's top face, which is where the extrude starts, and the extrude refused.
#[test]
fn extrude_from_a_plane_to_a_plane_near_a_face_runs_between_the_planes() {
    for operation in ["new", "join"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 1.3, "body_name": "Board"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "from": [0, 0, 1.3], "to": [0, 0, 3.6], "operation": operation, "body_name": "Glass"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{operation}: {:?}", s.model.results);
        let name = if operation == "join" { "Board" } else { "Glass" };
        let b = body(&mut s, name);
        let top = b["bbox"]["max"][2].as_f64().unwrap_or(0.0);
        assert!((top - 3.6).abs() < 1e-6, "{operation}: top {top}");
        let glass = 400.0 * 2.3;
        let want = if operation == "join" { 3600.0 * 1.3 + glass } else { glass };
        let volume = b["volume_mm3"].as_f64().unwrap_or(0.0);
        assert!((volume - want).abs() < 1e-3 * want, "{operation}: volume {volume}, want {want}");
    }
}

/// A To point on the edge of a hole in a vertical wall (a vertex there) ends the extrude at that
/// point's height, whichever faces meet there (#12968).
#[test]
fn extrude_to_a_vertex_on_a_hole_in_a_wall_ends_at_its_height() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 400], "length": 100, "width": 60, "height": 250, "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [100, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 640], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "20 mm", "direction": "negative", "operation": "cut", "targets": ["Base"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 650], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [120, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"to": [100, 35, 640], "operation": "new", "body_name": "T"}));
    let b = body(&mut s, "T");
    let z = |k: &str| b["bbox"][k][2].as_f64().unwrap_or(f64::NAN);
    assert!((z("min") - 640.0).abs() < 1e-6 && (z("max") - 650.0).abs() < 1e-6, "{b}");
}

/// A design saved before #12968's fix named the wall on its To point: on a reload the point stays
/// on the vertex instead of moving into the wall, so the post still ends at 640.
#[test]
fn a_to_vertex_saved_with_the_walls_name_still_ends_at_its_height() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 400], "length": 100, "width": 60, "height": 250, "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [100, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 640], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "20 mm", "direction": "negative", "operation": "cut", "targets": ["Base"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 650], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [120, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"to": [100, 35, 640], "operation": "new", "body_name": "T"}));
    // The name a save before the fix gave the point: the wall's, as a point inside it gets.
    let f = s.doc.features.last().unwrap().clone();
    let mut kind = f.kind.clone();
    for p in kind.face_points_mut() {
        *p = cad_values::Vec3::new(100.0, 35.0, 630.0);
    }
    let wall = solidcraft_doc::face_point_names(&s.doc, &s.model.state(), &kind, f.component).unwrap();
    assert_eq!(wall, ["F1:+x"]);
    let mut doc: solidcraft_doc::Document = (*s.doc).clone();
    doc.features.last_mut().unwrap().face_names = wall;
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    let b = body(&mut cold, "T");
    let z = |k: &str| b["bbox"][k][2].as_f64().unwrap_or(f64::NAN);
    assert!((z("min") - 640.0).abs() < 1e-6 && (z("max") - 650.0).abs() < 1e-6, "{b}");
}

/// #15413: a stored taper of 0 (the Extrude dialog saves one) names the caps and sides as a
/// straight extrude's are, so the top and bottom of an extrude with a start offset, from the
/// sketch plane or from a From Object face, take a sketch that follows the offset.
#[test]
fn the_faces_of_an_extrude_with_a_taper_of_zero_and_a_start_offset_take_a_sketch() {
    use solidcraft_doc::config::FaceCertificate;
    use solidcraft_geom::PlaneGeom;
    for from in [None, Some(json!([20, 15, 10]))] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "lift", "expression": "20 mm"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Base"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PadSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [30, 25]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "PadSketch", "distance": 10, "start_offset": "lift", "taper": "0 deg", "body_name": "Pad"});
        if let Some(from) = &from {
            p["from"] = from.clone();
        }
        let pad = run(&mut s, "solid.extrude", p)["feature"].as_u64().unwrap();
        // The Base's top (z = 10) when the extrude starts from it, else the sketch plane (z = 0).
        let level = if from.is_some() { 10.0 } else { 0.0 };
        // Bottom, top and the side along x = 30: which cap (`Some(high)`) or the side (`None`),
        // a point on the face, and its height above the start level less the lift.
        let faces = [("OnBottom", Some(false), 20.0, 0.0), ("OnTop", Some(true), 20.0, 10.0), ("OnSide", None, 30.0, 5.0)];
        let mut sketches = Vec::new();
        for (name, cap, x, rise) in faces {
            let p = json!({"plane": {"face": [x, 15.0, level + 20.0 + rise]}, "name": name});
            let id = s.execute("sketch.create", &p).unwrap_or_else(|e| panic!("from {from:?}, {name}: {e}"))["sketch"].as_u64().unwrap();
            run(&mut s, "sketch.finish", json!({}));
            let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(anchor), .. }, .. } =
                &s.doc.feature(id).unwrap().kind
            else {
                panic!("from {from:?}, {name}: the sketch is not attached to the face");
            };
            assert_eq!(anchor.target.origin_feature, pad, "from {from:?}, {name}");
            let certified = match &anchor.target.certificate {
                Some(FaceCertificate::ExtrudeCap { high, .. }) => cap == Some(*high),
                Some(FaceCertificate::ExtrudeSide { .. }) => cap.is_none(),
                _ => false,
            };
            assert!(certified, "from {from:?}, {name}: {:?}", anchor.target.certificate);
            sketches.push((name, cap, id, rise));
        }
        // A bigger lift moves the pad up 5 mm: each sketch goes with its face, also in the reopened design.
        run(&mut s, "parameters.change", json!({"name": "lift", "expression": "25 mm"}));
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.refresh();
        for current in [&s, &reopened] {
            assert!(current.model.results.iter().all(|r| r.error.is_none()), "from {from:?}: {:?}", current.model.results);
            let state = current.model.state();
            for (name, cap, id, rise) in &sketches {
                let plane = state.sketch(*id).unwrap().plane;
                if cap.is_none() {
                    assert!((plane.origin.x - 30.0).abs() < 1e-9 && plane.normal().x.abs() > 1.0 - 1e-12, "from {from:?}, {name}: {plane:?}");
                } else {
                    assert!((plane.origin.z - (level + 25.0 + rise)).abs() < 1e-9, "from {from:?}, {name}: {plane:?}");
                }
            }
        }
    }
}

fn z_ends(s: &mut Session, name: &str) -> (f64, f64) {
    let b = body(s, name);
    (b["bbox"]["min"][2].as_f64().unwrap(), b["bbox"]["max"][2].as_f64().unwrap())
}

/// A 20×20×10 box (z 0..10) with the footprint used by the through-all joins.
fn box_with_footprint() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [18, 18]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn join_footprint_through_all(s: &mut Session) {
    run(s, "solid.extrude", json!({"sketch": "Foot", "operation": "join", "through_all": true, "direction": "positive"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// a through-all join ends at the far end of the model along the extrude, not past it.
/// The rectangle (2,2)-(18,18) lies inside the 20×20 box, so a tool that stops at z = 10 adds
/// nothing: z max 10, z min 0, volume 20×20×10 = 4000. A margin of 2 % plus 1 mm (10×1.02+1 =
/// 11.2) leaves a pad on top.
#[test]
fn far_end_through_all_join_of_a_box() {
    let mut s = box_with_footprint();
    join_footprint_through_all(&mut s);
    let b = body(&mut s, "Block");
    let (z_min, z_max) = (b["bbox"]["min"][2].as_f64().unwrap(), b["bbox"]["max"][2].as_f64().unwrap());
    let volume = b["volume_mm3"].as_f64().unwrap();
    assert!((z_max - 10.0).abs() < 1e-6, "z max {z_max}, z min {z_min}");
    assert!((z_min - 0.0).abs() < 1e-6, "z min {z_min}, z max {z_max}");
    assert!((volume - 4000.0).abs() < 1e-3, "volume {volume}");
}

/// a body the profile never meets still sets the model's far end. Tall (corner [100,0,0],
/// 10×10×40, z 0..40) stands beside the footprint. With no targets the join runs to that end,
/// z max 40, and stops there — not at 40×1.02+1 = 41.8. z min stays 0.
#[test]
fn far_end_through_all_join_beside_a_taller_body() {
    let mut s = box_with_footprint();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 40, "body_name": "Tall"}));
    join_footprint_through_all(&mut s);
    let (z_min, z_max) = z_ends(&mut s, "Block");
    assert!((z_max - 40.0).abs() < 1e-6, "z max {z_max}, z min {z_min}");
    assert!((z_min - 0.0).abs() < 1e-6, "z min {z_min}, z max {z_max}");
}

/// extent along the extrude is one-sided. Side (corner [100,0,-40], 10×10×40, z −40..0)
/// is entirely behind the XY sketch. Along +Z the model still ends at 10, so the joined block's
/// z max is 10, not 40. Its z min stays 0; Side is a separate body.
#[test]
fn far_end_through_all_join_with_a_body_behind() {
    let mut s = box_with_footprint();
    run(&mut s, "solid.box", json!({"corner": [100, 0, -40], "length": 10, "width": 10, "height": 40, "body_name": "Side"}));
    join_footprint_through_all(&mut s);
    let (z_min, z_max) = z_ends(&mut s, "Block");
    assert!((z_max - 10.0).abs() < 1e-6, "z max {z_max}, z min {z_min}");
    assert!((z_min - 0.0).abs() < 1e-6, "z min {z_min}, z max {z_max}");
}

/// The reported part: an XZ rectangle revolved 360° about a construction axis on sketch Y.
fn reported_revolve() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [11, 0], [11, 10], [10, 10]], "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "construction": true, "ids": ["axis"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Section", "axis": "axis", "angle": "360 deg", "operation": "new", "body_name": "Body1"}));
    s
}

/// Join the XY rectangle (5,0)-(12,1) downward into Body1, either through all or a fixed distance.
fn negative_join_z_min(through_all: bool) -> (f64, f64) {
    let mut s = reported_revolve();
    let before = z_ends(&mut s, "Body1").0;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tab"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 0], [12, 0], [12, 1], [5, 1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let mut params = json!({
        "sketch": "Tab",
        "operation": "join",
        "direction": "negative",
        "profiles": [{"point": [8, 0.5]}],
        "exact_regions": true,
    });
    if through_all {
        params["through_all"] = json!(true);
    } else {
        params["distance"] = json!("10 mm");
    }
    run(&mut s, "solid.extrude", params);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{through_all}: {:?}", s.model.results);
    (before, z_ends(&mut s, "Body1").0)
}

/// the reported revolve, then an XY rectangle joined through all in the negative direction
/// (the point [8, 0.5], exact regions). Body1's z min after the join equals the z min measured
/// before it. A sibling extrude of distance "10 mm" reaches that same z min; the through-all
/// margin would go past it.
#[test]
fn far_end_through_all_join_of_the_reported_revolve() {
    let (before, after) = negative_join_z_min(true);
    let (fixed_before, fixed_after) = negative_join_z_min(false);
    assert!((fixed_before - before).abs() < 1e-6, "the two revolves differ: {before} vs {fixed_before}");
    assert!(
        (after - before).abs() < 1e-6 && (fixed_after - before).abs() < 1e-6,
        "through all z min {after}, 10 mm z min {fixed_after}, measured {before}"
    );
}

/// Removes every `key` from a design's JSON, as a design saved before the key existed lacks it.
fn strip_key(v: &mut Value, key: &str) -> usize {
    match v {
        Value::Object(m) => {
            let here = usize::from(m.remove(key).is_some());
            here + m.values_mut().map(|c| strip_key(c, key)).sum::<usize>()
        }
        Value::Array(a) => a.iter_mut().map(|c| strip_key(c, key)).sum(),
        _ => 0,
    }
}

fn block_volume_and_z_max(s: &mut Session) -> (f64, f64) {
    let b = body(s, "Block");
    (b["volume_mm3"].as_f64().unwrap(), b["bbox"]["max"][2].as_f64().unwrap())
}

/// a new through-all join saves its marker and builds to the corner (volume 4000, z max 10);
/// the same design saved before the marker existed reloads with the older reach: the far corner
/// 10 x 1.02 + 1 = 11.2 over the 16 x 16 footprint, volume 4000 + 256 x 1.2 = 4307.2, z max 11.2.
#[test]
fn far_end_through_all_join_keeps_the_old_reach_for_an_old_design() {
    let mut s = box_with_footprint();
    join_footprint_through_all(&mut s);
    let (volume, z_max) = block_volume_and_z_max(&mut s);
    assert!((volume - 4000.0).abs() < 1e-3 && (z_max - 10.0).abs() < 1e-6, "new: volume {volume}, z max {z_max}");
    let mut json: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(strip_key(&mut json, "through_all_to_corner"), 1, "the new join saves its marker once");
    let doc = solidcraft_doc::Document::from_json(&json.to_string()).unwrap();
    let mut old = Session::new(doc);
    let (volume, z_max) = block_volume_and_z_max(&mut old);
    assert!((volume - 4307.2).abs() < 1e-3 && (z_max - 11.2).abs() < 1e-6, "old: volume {volume}, z max {z_max}");
}

/// a join sketched on the far face and pointing outward, away from the model, builds. Nothing
/// lies that way, so it takes the margined reach: from z = 10 the model reaches 10 back, so
/// 10 x 1.02 + 1 = 11.2 out, z max 21.2, volume 4000 + 256 x 11.2 = 6867.2.
#[test]
fn far_end_through_all_join_outward_from_the_far_face_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Foot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [18, 18]}));
    run(&mut s, "sketch.finish", json!({}));
    join_footprint_through_all(&mut s);
    let (volume, z_max) = block_volume_and_z_max(&mut s);
    assert!((z_max - 21.2).abs() < 1e-6 && (volume - 6867.2).abs() < 1e-3, "volume {volume}, z max {z_max}");
}

/// a cut past the end removes nothing extra. The 4×4 rectangle through the 20×20×10 box
/// takes 4×4×10 = 160 mm³, so the volume is 3840, and z max is still 10.
#[test]
fn far_end_through_all_cut_of_a_box() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [8, 8], "p1": [12, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "operation": "cut", "through_all": true, "direction": "positive", "targets": ["Block"]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let b = body(&mut s, "Block");
    let volume = b["volume_mm3"].as_f64().unwrap();
    let z_max = b["bbox"]["max"][2].as_f64().unwrap();
    assert!((volume - 3840.0).abs() < 0.1, "volume {volume}");
    assert!((z_max - 10.0).abs() < 1e-6, "z max {z_max}");
}

/// A revolved shell (cone, cylinder or torus) under a small block's sketch at z = 0, and a
/// join extrude of that sketch To the shell's inner face with `extra` params. Returns the session
/// and the body's name.
fn shell_and_post(shell: &str, profile: [[f64; 2]; 2], to: [f64; 3], extra: Value) -> Session {
    let mut p = json!({"operation": "join"});
    if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    shell_and_post_with(shell, profile, to, p)
}

/// The revolved shell `Body1` (cone, cylinder or torus) below z = 0.
fn revolved_shell(shell: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Sketch1"}));
    match shell {
        "cone" => run(&mut s, "sketch.line", json!({"points": [[4, 0], [5, 0], [15, 17.32], [14, 17.32]], "closed": true})),
        "cylinder" => run(&mut s, "sketch.line", json!({"points": [[4, 0], [5, 0], [5, 10], [4, 10]], "closed": true})),
        // A ring of radius 2 whose centre is 8 from the axis and 8 below the sketch plane.
        _ => run(&mut s, "sketch.circle.center", json!({"center": [8, 8], "radius": 2})),
    };
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "construction": true, "ids": ["axis1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "axis1", "angle": "360 deg", "operation": "new", "body_name": "Body1"}));
    s
}

/// [`shell_and_post`] with the extrude's own params (its sketch, direction and To are set here).
fn shell_and_post_with(shell: &str, profile: [[f64; 2]; 2], to: [f64; 3], extra: Value) -> Session {
    let mut s = revolved_shell(shell);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchR"}));
    let [[x0, y0], [x1, y1]] = profile;
    run(&mut s, "sketch.line", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "SketchR", "exact_regions": true, "direction": "negative", "to": to});
    if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    run(&mut s, "solid.extrude", p);
    s
}

fn z_max_and_volume(s: &mut Session) -> (f64, f64) {
    let m = body(s, "Body1");
    let z = m["bbox"]["max"][2].as_f64().or_else(|| m["bounds"]["max"][2].as_f64()).unwrap_or(f64::NAN);
    (z, m["volume_mm3"].as_f64().unwrap_or(f64::NAN))
}

/// Side two of a two-sided extrude is built to its own distance whatever kind of face side
/// one ends To: a cone, a cylinder and a torus, with side two alone and with both sides.
#[test]
fn two_sided_extrude_to_a_curved_face_builds_side_two() {
    // (shell, profile, To point on the face's inside, profile's reach to the face)
    let cases = [
        ("cone", [[6.0, 0.0], [7.0, 1.0]], [7.0, 0.5, -5.196]),
        ("cylinder", [[4.2, 0.0], [4.8, 1.0]], [4.5, 0.5, -5.0]),
        ("torus", [[7.0, 0.0], [8.0, 1.0]], [7.5, 0.5, -6.0]),
    ];
    for (shell, profile, to) in cases {
        let mut one = shell_and_post(shell, profile, to, json!({}));
        let mut two = shell_and_post(shell, profile, to, json!({"distance2": "5 mm"}));
        let (z1, v1) = z_max_and_volume(&mut one);
        let (z2, v2) = z_max_and_volume(&mut two);
        let area = (profile[1][0] - profile[0][0]) * (profile[1][1] - profile[0][1]);
        assert!(z1.abs() < 1e-6, "{shell}: side one only reaches z {z1}");
        assert!(v1.is_finite() && v1 > 0.0, "{shell}: side one only has volume {v1}");
        assert!((z2 - 5.0).abs() < 1e-6, "{shell}: side two must reach z 5, got {z2}");
        assert!((v2 - v1 - 5.0 * area).abs() < 1e-6 * v1.max(1.0), "{shell}: side two adds {} want {}", v2 - v1, 5.0 * area);
    }
}

/// Undo and redo of a two-sided extrude To a cone face keep side two, and so does a
/// save and reload.
#[test]
fn two_sided_extrude_to_a_cone_survives_undo_redo_and_reload() {
    let mut s = shell_and_post("cone", [[6.0, 0.0], [7.0, 1.0]], [7.0, 0.5, -5.196], json!({"distance2": "5 mm"}));
    let (z, v) = z_max_and_volume(&mut s);
    assert!((z - 5.0).abs() < 1e-6, "z {z}");
    run(&mut s, "edit.undo", json!({}));
    let (z_undone, v_undone) = z_max_and_volume(&mut s);
    assert!(z_undone.abs() < 1e-6 && v_undone < v, "undone: z {z_undone}, volume {v_undone} against {v}");
    run(&mut s, "edit.redo", json!({}));
    let (z_redone, v_redone) = z_max_and_volume(&mut s);
    assert!((z_redone - 5.0).abs() < 1e-6 && (v_redone - v).abs() < 1e-6, "redone: z {z_redone}, volume {v_redone} against {v}");
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut cold = Session::new(doc);
    let (z_cold, v_cold) = z_max_and_volume(&mut cold);
    assert!((z_cold - 5.0).abs() < 1e-6 && (v_cold - v).abs() < 1e-6, "reloaded: z {z_cold}, volume {v_cold} against {v}");
}

/// A profile that only partly lies over a cone To face is refused by name, with a second
/// side or without one: x 3 to 4 of it lies over the cone's hole (its inner face starts at x 4).
#[test]
fn two_sided_extrude_to_a_cone_the_profile_partly_misses_is_refused() {
    for extra in [json!({}), json!({"distance2": "20 mm"})] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Sketch1"}));
        run(&mut s, "sketch.line", json!({"points": [[4, 0], [5, 0], [15, 17.32], [14, 17.32]], "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "construction": true, "ids": ["axis1"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "axis1", "angle": "360 deg", "operation": "new", "body_name": "Body1"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchR"}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [8, 0], [8, 1], [3, 1]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "SketchR", "exact_regions": true, "operation": "join", "direction": "negative", "to": [7.5, 0.5, -5.196]});
        if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        let err = s.execute("solid.extrude", &p).expect_err("refused");
        assert!(err.to_string().contains("reaches past the To face"), "{extra}: {err}");
    }
}

/// A new-body two-sided extrude To a cone, cylinder or torus face is one body whose two
/// sides share the sketch plane's face, with the volume of side one plus 5 times the section.
#[test]
fn two_sided_new_body_extrude_to_a_curved_face_is_one_body() {
    let cases = [
        ("cone", [[6.0, 0.0], [7.0, 1.0]], [7.0, 0.5, -5.196]),
        ("cylinder", [[4.2, 0.0], [4.8, 1.0]], [4.5, 0.5, -5.0]),
        ("torus", [[7.0, 0.0], [8.0, 1.0]], [7.5, 0.5, -6.0]),
    ];
    for (shell, profile, to) in cases {
        let area = (profile[1][0] - profile[0][0]) * (profile[1][1] - profile[0][1]);
        let post = |extra: Value| {
            let mut p = json!({"operation": "new", "body_name": "Post"});
            if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            shell_and_post_with(shell, profile, to, p)
        };
        let mut one = post(json!({}));
        let mut two = post(json!({"distance2": "5 mm"}));
        let v1 = body(&mut one, "Post")["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        let bodies = |s: &Session| s.model.state().bodies.iter().filter(|b| b.name.starts_with("Post")).count();
        assert_eq!(bodies(&two), 1, "{shell}: side two came out as a body of its own");
        let b = body(&mut two, "Post");
        let v2 = b["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        assert!((v2 - v1 - 5.0 * area).abs() < 1e-6 * v2, "{shell}: {v2} against {v1} + {}", 5.0 * area);
        assert!((b["bbox"]["max"][2].as_f64().unwrap_or(f64::NAN) - 5.0).abs() < 1e-6, "{shell}: {b}");
    }
}

/// Two profiles that lie apart, but in boxes that overlap, make two new bodies when they are
/// extruded To a cone, cylinder or torus face, with a second side as without one: each profile's
/// second side joins that profile's own first side, not its neighbour's. The profiles are an L
/// along two sides of the post's section in the tests above (0.51 of its area) and a square in
/// the L's corner, 0.2 of the section's width and height from it (0.25 of its area). Each body's
/// second side adds 5 times its own profile's area.
#[test]
fn two_sided_new_body_extrude_to_a_curved_face_keeps_one_body_for_each_profile() {
    let cases = [
        ("cone", [[6.0, 0.0], [7.0, 1.0]], [7.0, 0.5, -5.196]),
        ("cylinder", [[4.2, 0.0], [4.8, 1.0]], [4.5, 0.5, -5.0]),
        ("torus", [[7.0, 0.0], [8.0, 1.0]], [7.5, 0.5, -6.0]),
    ];
    for (shell, [[x0, y0], [x1, y1]], to) in cases {
        let (w, h) = (x1 - x0, y1 - y0);
        let at = |u: f64, v: f64| [x0 + u * w, y0 + v * h];
        let posts = |extra: Value| {
            let mut s = revolved_shell(shell);
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchR"}));
            let l = [at(0.0, 0.0), at(1.0, 0.0), at(1.0, 0.3), at(0.3, 0.3), at(0.3, 1.0), at(0.0, 1.0)];
            run(&mut s, "sketch.line", json!({"points": l, "closed": true}));
            run(&mut s, "sketch.line", json!({"points": [at(0.5, 0.5), at(1.0, 0.5), at(1.0, 1.0), at(0.5, 1.0)], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            let mut p = json!({
                "sketch": "SketchR",
                "exact_regions": true,
                "profiles": [{"point": at(0.15, 0.15)}, {"point": at(0.75, 0.75)}],
                "direction": "negative",
                "to": to,
                "operation": "new",
            });
            if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            run(&mut s, "solid.extrude", p);
            // The bodies the extrude made: every body but the shell.
            let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| n != "Body1").collect();
            let volumes: Vec<f64> = names.iter().map(|n| body(&mut s, n)["volume_mm3"].as_f64().unwrap_or(f64::NAN)).collect();
            let tops: Vec<f64> = names.iter().map(|n| body(&mut s, n)["bbox"]["max"][2].as_f64().unwrap_or(f64::NAN)).collect();
            (names, volumes, tops)
        };
        let (names1, one, tops1) = posts(json!({}));
        let (names2, two, tops2) = posts(json!({"distance2": "5 mm"}));
        assert_eq!(names1.len(), 2, "{shell}: one side: {names1:?}");
        assert_eq!(names2, names1, "{shell}: two sides make the bodies one side makes");
        assert!(tops1.iter().all(|z| z.abs() < 1e-6), "{shell}: one side reaches z {tops1:?}");
        assert!(tops2.iter().all(|z| (z - 5.0).abs() < 1e-6), "{shell}: side two must reach z 5, got {tops2:?}");
        // The square's body and the L's, whichever comes first.
        let mut added: Vec<f64> = two.iter().zip(&one).map(|(v2, v1)| v2 - v1).collect();
        added.sort_by(f64::total_cmp);
        for (got, part) in added.iter().zip([0.25, 0.51]) {
            let want = 5.0 * part * w * h;
            assert!((got - want).abs() < 1e-6 * want.max(1.0), "{shell}: side two adds {added:?}, want {want} for {part} of the section");
        }
    }
}

/// A second distance too thin for the kernel to build (1e-6 mm) is refused by name on a cone
/// or a torus To face, not with a bare kernel status.
#[test]
fn two_sided_extrude_to_a_curved_face_with_a_second_distance_too_thin_is_refused_by_name() {
    for (shell, profile, to) in [("cone", [[6.0, 0.0], [7.0, 1.0]], [7.0, 0.5, -5.196]), ("torus", [[7.0, 0.0], [8.0, 1.0]], [7.5, 0.5, -6.0])] {
        let built = std::panic::catch_unwind(|| shell_and_post_with(shell, profile, to, json!({"operation": "join", "distance2": "0.000001 mm"})));
        let msg = built.err().and_then(|e| e.downcast_ref::<String>().cloned()).unwrap_or_default();
        assert!(msg.contains("too thin"), "{shell}: {msg}");
    }
}

/// A block with a text parameter `lbl` cut 1 mm into its top by a whole-sketch text, and a post
/// extruded From the top at (35, 35), away from the text. `lbl` starts as `first`.
fn labelled_block_with_post(first: &str) -> Session {
    labelled_block_with_post_at(first, [35.0, 35.0])
}

/// As [`labelled_block_with_post`], the post's From point on the top at `at`.
fn labelled_block_with_post_at(first: &str, at: [f64; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "lbl", "unit": "text", "expression": first}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "label"}));
    run(&mut s, "sketch.text", json!({"text_expression": "lbl", "at": [5, 15], "height": 8}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "label", "operation": "cut", "direction": "negative", "distance": 1}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "post"}));
    run(&mut s, "sketch.circle.center", json!({"center": [35, 35], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "post", "operation": "join", "from": [at[0], at[1], 10.0], "distance": 3, "name": "post"}));
    s
}

/// A letter with a closed hole (`0`, `8`) leaves an island of the top face inside it, so the
/// top face a post starts From becomes two pieces. The saved From point lies on one of them:
/// the post still starts there, as on a block built with those words from the start (#22281).
#[test]
fn extrude_from_a_face_a_letters_island_splits_starts_on_the_piece_under_its_point() {
    for words in ["30", "8"] {
        let mut s = labelled_block_with_post("22");
        run(&mut s, "parameters.change", json!({"name": "lbl", "expression": words}));
        for r in &s.model.results {
            assert!(r.error.is_none(), "{words}: {}: {:?}", r.name, r.error);
        }
        let changed = body(&mut s, "Block")["volume_mm3"].as_f64().unwrap();
        let mut fresh = labelled_block_with_post(words);
        let built = body(&mut fresh, "Block")["volume_mm3"].as_f64().unwrap();
        assert!((changed - built).abs() < 1e-3, "{words}: {changed} after the change, {built} built so");
        let top = body(&mut s, "Block")["bbox"]["max"][2].as_f64().unwrap();
        assert!((top - 13.0).abs() < 1e-6, "{words}: the post ends at {top}");
    }
}

/// The post's From point lies on the top beside the text `2`. New words `20` split the top with
/// the `0`'s island and cut the `0` right where that point lies, so it is on no piece of the top.
/// Every piece lies on the plane through the point, so the post still starts at the top's level,
/// as with that point clear of the text.
#[test]
fn extrude_from_a_split_face_whose_new_letter_covers_its_point_starts_at_the_same_level() {
    let mut s = labelled_block_with_post_at("2", [12.0, 18.0]);
    run(&mut s, "parameters.change", json!({"name": "lbl", "expression": "20"}));
    for r in &s.model.results {
        assert!(r.error.is_none(), "{}: {:?}", r.name, r.error);
    }
    let changed = body(&mut s, "Block")["volume_mm3"].as_f64().unwrap();
    let mut clear = labelled_block_with_post("2");
    run(&mut clear, "parameters.change", json!({"name": "lbl", "expression": "20"}));
    let built = body(&mut clear, "Block")["volume_mm3"].as_f64().unwrap();
    assert!((changed - built).abs() < 1e-3, "{changed} with the point under the 0, {built} with it clear of the text");
    let top = body(&mut s, "Block")["bbox"]["max"][2].as_f64().unwrap();
    assert!((top - 13.0).abs() < 1e-6, "the post ends at {top}");
}

/// An extrude up to a piece of a face that only its number told from another piece (two cuts
/// across a disc's top leave two quarters that the same faces bound, `top#2#1` and `top#2#2`)
/// still ends at that face's level once an edit leaves the face whole again: the face of that
/// stem its saved point lies on.
#[test]
fn extrude_to_a_numbered_piece_of_a_face_made_whole_again_ends_at_its_level() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 10, "base": [0, 0, 0], "body_name": "Disc"}));
    let cut = |axis: [f64; 3], base: [Value; 3], radius: f64, height: f64| json!({"radius": radius, "height": height, "base": base, "axis": axis, "operation": "cut", "targets": ["Disc"]});
    run(&mut s, "solid.cylinder", cut([1., 0., 0.], [json!(-12), json!(0), json!("h")], 2., 24.));
    run(&mut s, "solid.cylinder", cut([0., 1., 0.], [json!(0), json!(0), json!("h")], 1.5, 12.));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"to": [5, 5, 10], "body_name": "Post", "name": "Post"}));
    let to = s.doc.find_feature("Post").and_then(|f| f.face_names.first().cloned()).unwrap_or_default();
    assert!(to.ends_with("#2"), "the To face is a numbered piece: {to}");
    let post = (4. * PI * 10., 0., 10.);
    assert_block(&mut s, "Post", post);
    // The cuts sink below the top, which is whole again.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "5 mm"}));
    assert_block(&mut s, "Post", post);
}

/// A 20 × 10 mm rectangle on XY, from the origin, in a sketch named `Base`, and the parameter
/// `H` = 25 mm.
fn base_rectangle() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "25 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn volume_and_z(s: &mut Session, b: &str) -> (f64, f64, f64) {
    let b = body(s, b);
    let num = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    (num(&b["volume_mm3"]), num(&b["bbox"]["min"][2]), num(&b["bbox"]["max"][2]))
}

fn assert_block(s: &mut Session, b: &str, (volume, lo, hi): (f64, f64, f64)) {
    let got = volume_and_z(s, b);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((got.0 - volume).abs() < 1e-6 * volume, "volume {}, want {volume}", got.0);
    assert!((got.1 - lo).abs() < 1e-6 && (got.2 - hi).abs() < 1e-6, "z {}..{}, want {lo}..{hi}", got.1, got.2);
}

/// To Object on a construction plane keeps the plane, so the extrusion follows it when a
/// parameter moves it, also after a save and reload (#8527).
#[test]
fn extrude_to_a_construction_plane_follows_it() {
    for to in [json!({"plane": "Target"}), json!("Target")] {
        let mut s = base_rectangle();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Target"}));
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": to, "body_name": "Post"}));
        assert_block(&mut s, "Post", (20.0 * 10.0 * 25.0, 0.0, 25.0));
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut cold = Session::new(doc);
        for current in [&mut s, &mut cold] {
            run(current, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
            assert_block(current, "Post", (20.0 * 10.0 * 40.0, 0.0, 40.0));
        }
    }
}

/// To Object on a construction point ends at the plane through the point, parallel to the
/// sketch, wherever the point lies beside the profile, and follows the point (#8527).
#[test]
fn extrude_to_a_construction_point_follows_it() {
    let mut s = base_rectangle();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 50, "name": "PX"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 50, "name": "PY"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "PZ"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "PX", "b": "PY", "c": "PZ", "name": "End"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"construct_point": "End"}, "body_name": "Post"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 25.0, 0.0, 25.0));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 40.0, 0.0, 40.0));
}

/// To and From Object on points of another sketch end on the planes through them, parallel to
/// the profile, and follow the points when a dimension moves them, also after a save and reload
/// (#29553): the extrude keeps the points, not where they were when they were picked. A sketch
/// later in the timeline is refused.
#[test]
fn extrude_between_points_of_another_sketch_follows_them() {
    let mut s = base_rectangle();
    // With the parameter schema checked, as agents call it: it takes the sketch points too.
    s.param_check = crate::schema::ParamCheck::Strict;
    run(&mut s, "parameters.add", json!({"name": "F", "expression": "5 mm"}));
    // On XZ, beside the profile: the sketch's y runs down the world's Z, so the points sit at
    // negative y to stand above the profile.
    let side = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}))["sketch"].as_u64().unwrap();
    for (x, h) in [(50, "F"), (60, "H")] {
        let point = run(&mut s, "sketch.point", json!({"point": [x, -10]}))["point"].as_str().unwrap().to_string();
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", point], "type": "horizontal", "value": x.to_string()}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", point], "type": "vertical", "value": h}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let params = json!({"sketch": "Base", "from": {"sketch": side, "point": "p1"}, "to": {"sketch": side, "point": "p2"}, "body_name": "Post"});
    let post = run(&mut s, "solid.extrude", params.clone())["feature"].as_u64().unwrap();
    assert_block(&mut s, "Post", (20.0 * 10.0 * 20.0, 5.0, 25.0));
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut cold = Session::new(doc);
    for current in [&mut s, &mut cold] {
        run(current, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
        run(current, "parameters.change", json!({"name": "F", "expression": "8 mm"}));
        assert_block(current, "Post", (20.0 * 10.0 * 32.0, 8.0, 40.0));
    }
    // The second side takes a sketch point too: from the profile up to H = 40 and down to a
    // point 10 mm below it.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Low"}));
    run(&mut s, "sketch.point", json!({"point": [50, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let low = s.doc.find_feature("Low").unwrap().id;
    let two = json!({"sketch": "Base", "to": {"sketch": side, "point": "p2"}, "to2": {"sketch": low, "point": "p1"}, "body_name": "Two"});
    run(&mut s, "solid.extrude", two);
    assert_block(&mut s, "Two", (20.0 * 10.0 * 50.0, -10.0, 40.0));
    // The strict check reads the sketch as the handler does: by its id or name, nothing else.
    let bad = json!({"sketch": "Base", "to": {"sketch": true, "point": "p1"}, "body_name": "Bad"});
    let err = s.execute("solid.extrude", &bad).unwrap_err().to_string();
    assert!(err.contains("`to` must be a point"), "{err}");
    // A sketch drawn after the extrude is not there yet where the extrude stands.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Later"}));
    run(&mut s, "sketch.point", json!({"point": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let later = s.doc.find_feature("Later").unwrap().id;
    let mut params = params;
    params["to"] = json!({"sketch": later, "point": "p1"});
    let err = s.execute("timeline.redefine", &json!({"feature": post, "command": "solid.extrude", "params": params})).unwrap_err().to_string();
    assert!(err.contains("must come before"), "{err}");
}

/// `operation: auto` reads a sketch point To Object where its part puts it (#29553): the point
/// is 5 mm below the profile in its part, which is moved up 40, so it stands 35 mm above. The
/// extrude goes up, away from the block under the profile, and joins it; read where the point
/// stands in its own part, it would go down into the block and cut it.
#[test]
fn auto_operation_reads_a_sketch_point_where_its_part_puts_it() {
    let mut s = base_rectangle();
    run(&mut s, "solid.box", json!({"corner": [0, 0, -10], "length": 20, "width": 10, "height": 10, "body_name": "Under"}));
    run(&mut s, "component.create", json!({"name": "Marker"}));
    let marker = s.doc.occurrence_of(s.doc.find_component("Marker").unwrap()).unwrap().id;
    let side = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [50, 5]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": marker, "translate": [0, 0, 40], "move_grounded": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"sketch": side, "point": point}, "operation": "auto"}));
    assert_block(&mut s, "Under", (20.0 * 10.0 * 45.0, -10.0, 35.0));
}

/// To Object on a point of a sketch inside a part ends where the part puts it, and follows the
/// part when it moves (#29553): the extrude reads the part's placement, so the move rebuilds it.
#[test]
fn extrude_to_a_point_of_a_parts_sketch_follows_the_part() {
    let mut s = base_rectangle();
    run(&mut s, "component.create", json!({"name": "Marker"}));
    let marker = s.doc.occurrence_of(s.doc.find_component("Marker").unwrap()).unwrap().id;
    let side = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Side"}))["sketch"].as_u64().unwrap();
    let point = run(&mut s, "sketch.point", json!({"point": [50, -20]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"sketch": side, "point": point}, "body_name": "Post"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 20.0, 0.0, 20.0));
    run(&mut s, "occurrence.move", json!({"occurrence": marker, "translate": [0, 0, 15], "move_grounded": true}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 35.0, 0.0, 35.0));
    // In a part moved up 5 mm: to a point of its own sketch, 20 mm up in the part, and to the
    // other part's point, at z 35 in the world.
    run(&mut s, "component.create", json!({"name": "Holder", "parent": 0}));
    let holder = s.doc.occurrence_of(s.doc.find_component("Holder").unwrap()).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": holder, "translate": [0, 0, 5], "move_grounded": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Foot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let own = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "OwnSide"}))["sketch"].as_u64().unwrap();
    let own_point = run(&mut s, "sketch.point", json!({"point": [70, -20]}))["point"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Foot", "to": {"sketch": own, "point": own_point}, "body_name": "Leg"}));
    assert_block(&mut s, "Leg", (20.0 * 10.0 * 20.0, 5.0, 25.0));
    run(&mut s, "solid.extrude", json!({"sketch": "Foot", "to": {"sketch": side, "point": point}, "body_name": "Reach"}));
    assert_block(&mut s, "Reach", (20.0 * 10.0 * 30.0, 5.0, 35.0));
    // Moving the other part again rebuilds the extrude in this one, which reads its placement:
    // the point goes to z 45, and the leg to its own point stays as it was.
    run(&mut s, "occurrence.move", json!({"occurrence": marker, "translate": [0, 0, 10], "move_grounded": true}));
    assert_block(&mut s, "Reach", (20.0 * 10.0 * 40.0, 5.0, 45.0));
    assert_block(&mut s, "Leg", (20.0 * 10.0 * 20.0, 5.0, 25.0));
}

/// From Object on one construction plane and To Object on another: the extrusion runs between
/// them and follows both (#8527).
#[test]
fn extrude_from_a_construction_plane_to_another_runs_between_them() {
    let mut s = base_rectangle();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Floor"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Target"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "from": {"plane": "Floor"}, "to": {"plane": "Target"}, "body_name": "Post"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 20.0, 5.0, 25.0));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 35.0, 5.0, 40.0));
}

/// To Object on a construction plane at a slant cuts the end along the plane, as on a slanted
/// body face. The plane z = 20 + x / 2 over the 20 × 10 rectangle leaves
/// 10 × ∫₀²⁰ (20 + x / 2) dx = 5000 mm³, from z 0 to 30 (#8527).
#[test]
fn extrude_to_a_slanted_construction_plane_cuts_the_end_along_it() {
    let mut s = base_rectangle();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, 20]}, "b": {"point": [20, 0, 30]}, "c": {"point": [0, 10, 20]}, "name": "Slope"}),
    );
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"plane": "Slope"}, "body_name": "Post"}));
    assert_block(&mut s, "Post", (5000.0, 0.0, 30.0));
}

/// A plane the extrusion runs along gives no end, so To Object on it is refused with that
/// reason (#8527).
#[test]
fn extrude_to_a_plane_along_the_extrusion_is_refused() {
    let mut s = base_rectangle();
    let e = s.execute("solid.extrude", &json!({"sketch": "Base", "to": {"plane": "YZ"}})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("gives no end"), "{e}");
}

/// From Object on a construction plane at a slant starts on the plane, as on a slanted body face.
/// From z = x / 2 to z = 25 over the 20 × 10 rectangle: 10 × ∫₀²⁰ (25 − x / 2) dx = 4000 mm³
/// (#8527).
#[test]
fn extrude_from_a_slanted_construction_plane_starts_on_it() {
    let mut s = base_rectangle();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, 0]}, "b": {"point": [20, 0, 10]}, "c": {"point": [0, 10, 0]}, "name": "Slope"}),
    );
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Target"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "from": {"plane": "Slope"}, "to": {"plane": "Target"}, "body_name": "Post"}));
    assert_block(&mut s, "Post", (4000.0, 0.0, 25.0));
}

/// Renaming the construction plane an extrude runs to keeps the extrude on it (#8527).
#[test]
fn extrude_to_a_renamed_construction_plane_still_follows_it() {
    let mut s = base_rectangle();
    let plane = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Target"}))["feature"].clone();
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"plane": "Target"}, "body_name": "Post"}));
    run(&mut s, "timeline.rename", json!({"feature": plane, "name": "Shelf"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 40.0, 0.0, 40.0));
}

/// The point stored with a To construction point is only a point on it, so it names no face, even
/// where it lies on a body's face: a From face picked with it keeps its own name, and the extrude
/// still ends at the point after that body is gone (#8527).
#[test]
fn a_reference_point_on_a_body_face_names_no_face() {
    let mut s = base_rectangle();
    let plate =
        run(&mut s, "solid.box", json!({"corner": [60, 60, 0], "length": 10, "width": 10, "height": 5, "body_name": "Plate"}))["feature"].clone();
    let block =
        run(&mut s, "solid.box", json!({"corner": [50, 40, 20], "length": 10, "width": 20, "height": 10, "body_name": "Block"}))["feature"].clone();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 50, "name": "PX"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 50, "name": "PY"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "PZ"}));
    // The point (50, 50, 25) lies inside the Block's face at x = 50.
    run(&mut s, "construct.point.three_planes", json!({"a": "PX", "b": "PY", "c": "PZ", "name": "End"}));
    let p = json!({"sketch": "Base", "from": [65, 65, 5], "to": {"construct_point": "End"}, "body_name": "Post"});
    let id = run(&mut s, "solid.extrude", p)["feature"].clone();
    assert_block(&mut s, "Post", (20.0 * 10.0 * 20.0, 5.0, 25.0));
    let names = &s.doc.feature(id.as_u64().unwrap()).unwrap().face_names;
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].starts_with(&format!("F{plate}:")), "only the Plate's top is named: {names:?}");
    run(&mut s, "timeline.suppress", json!({"feature": block, "suppressed": true}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 20.0, 5.0, 25.0));
}

/// `operation: auto` reads where a To plane ends the extrude: from the top of a block down to a
/// plane inside it, the extrude cuts (#8527).
#[test]
fn an_automatic_extrude_down_to_a_construction_plane_inside_a_block_cuts() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 10, "height": 30, "body_name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Floor"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Top"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 2], "p1": [15, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Top", "to": {"plane": "Floor"}, "operation": "auto"}));
    assert_block(&mut s, "Block", (20.0 * 10.0 * 30.0 - 10.0 * 6.0 * 10.0, 0.0, 30.0));
}

/// The Extrude dialog reopens a To plane as the point stored with it and sends that point back.
/// An edit that sends the same point keeps the plane, so the extrude still follows it; an edit
/// that sends another point ends there instead (#8527).
#[test]
fn an_edit_that_sends_the_stored_to_point_keeps_the_plane() {
    for (to, top) in [([0.0, 0.0, 25.0], 40.0), ([0.0, 0.0, 30.0], 30.0)] {
        let mut s = base_rectangle();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Target"}));
        let id = run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"plane": "Target"}, "body_name": "Post"}))["feature"].clone();
        let params = json!({"sketch": "Base", "to": to, "body_name": "Post"});
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.extrude", "params": params}));
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
        assert_block(&mut s, "Post", (20.0 * 10.0 * top, 0.0, top));
    }
}

/// `timeline.edit` merges what it sets into the stored extrude: a new To point ends the extrude
/// there, and an edit that clears the reference keeps the stored point, not the plane (#8527).
#[test]
fn an_edit_that_sets_another_to_point_or_clears_the_plane_ends_at_the_point() {
    for (set, top) in [(json!({"extent.to_offset": "0 mm"}), 40.0), (json!({"extent.to": [0, 0, 30]}), 30.0), (json!({"extent.to_ref": null}), 25.0)]
    {
        let mut s = base_rectangle();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Target"}));
        let id = run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"plane": "Target"}, "body_name": "Post"}))["feature"].clone();
        run(&mut s, "timeline.edit", json!({"feature": id, "set": set}));
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
        assert_block(&mut s, "Post", (20.0 * 10.0 * top, 0.0, top));
    }
}

/// An extrude kept on its old start at a slanted From face's level (`from_level`, as a design
/// saved before From followed a slanted face) leaves that start once an edit moves From to a
/// construction point, even one that lies on the same face: a reference is no face. Picking the
/// face again is then a new pick, so it starts on the face, as a new extrude does (#8527). The
/// wedge's top is z = 20 + x / 2; the post over x 5 to 15 starts on it at z 22.5, at its level
/// through the middle of the profile at z 25, and at the point (4, 5, 22) at z 22.
#[test]
fn a_from_face_picked_again_after_a_construction_point_starts_on_the_face() {
    let mut s = base_rectangle();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, 20]}, "b": {"point": [20, 0, 30]}, "c": {"point": [0, 10, 20]}, "name": "Slope"}),
    );
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"plane": "Slope"}, "body_name": "Wedge"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 50, "name": "Lid"}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 4, "name": "PX"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 5, "name": "PY"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "PX", "b": "PY", "c": "Slope", "name": "OnSlope"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 40, "name": "Top"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 2], "p1": [15, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    let on_face = json!({"sketch": "Top", "from": [10, 5, 25], "to": {"plane": "Lid"}, "operation": "new", "body_name": "Post"});
    let id = run(&mut s, "solid.extrude", on_face.clone())["feature"].clone();
    let bottom = |s: &mut Session| volume_and_z(s, "Post").1;
    assert!((bottom(&mut s) - 22.5).abs() < 1e-6, "{}", bottom(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"extent": {"from_level": true}}}));
    assert!((bottom(&mut s) - 25.0).abs() < 1e-6, "{}", bottom(&mut s));
    let on_point = json!({"sketch": "Top", "from": {"construct_point": "OnSlope"}, "to": {"plane": "Lid"}, "operation": "new", "body_name": "Post"});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.extrude", "params": on_point}));
    assert!((bottom(&mut s) - 22.0).abs() < 1e-6, "{}", bottom(&mut s));
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.extrude", "params": on_face}));
    assert!((bottom(&mut s) - 22.5).abs() < 1e-6, "{}", bottom(&mut s));
}

/// The run between a slanted To plane and the start has no second side: two sides are refused,
/// not dropped (#8527).
#[test]
fn two_sides_to_a_slanted_construction_plane_are_refused() {
    let mut s = base_rectangle();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, 20]}, "b": {"point": [20, 0, 30]}, "c": {"point": [0, 10, 20]}, "name": "Slope"}),
    );
    let p = json!({"sketch": "Base", "to": {"plane": "Slope"}, "distance2": 5});
    let e = s.execute("solid.extrude", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("two sides with a plane at a slant"), "{e}");
}

/// `base_rectangle` with a parameter `B` (-15 mm) for a level below the sketch.
fn base_rectangle_with_b() -> Session {
    let mut s = base_rectangle();
    run(&mut s, "parameters.add", json!({"name": "B", "expression": "-15 mm"}));
    s
}

/// The second side's To Object on a construction plane keeps the plane, so the second side
/// follows it when a parameter moves it, also after a save and reload (#8527).
#[test]
fn the_second_side_to_a_construction_plane_follows_it() {
    for to2 in [json!({"plane": "Below"}), json!("Below")] {
        let mut s = base_rectangle_with_b();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "B", "name": "Below"}));
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "to2": to2, "body_name": "Post"}));
        assert_block(&mut s, "Post", (20.0 * 10.0 * 25.0, -15.0, 10.0));
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut cold = Session::new(doc);
        for current in [&mut s, &mut cold] {
            run(current, "parameters.change", json!({"name": "B", "expression": "-30 mm"}));
            assert_block(current, "Post", (20.0 * 10.0 * 40.0, -30.0, 10.0));
        }
    }
}

/// The second side's To Object on a construction point ends at the plane through the point,
/// parallel to the sketch, wherever the point lies beside the profile, and follows it. With To
/// on a plane as well, both sides follow their references (#8527).
#[test]
fn the_second_side_to_a_construction_point_follows_it() {
    let mut s = base_rectangle_with_b();
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 50, "name": "PX"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 50, "name": "PY"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "B", "name": "PZ"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "PX", "b": "PY", "c": "PZ", "name": "End"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Target"}));
    let p = json!({"sketch": "Base", "to": {"plane": "Target"}, "to2": {"construct_point": "End"}, "body_name": "Post"});
    run(&mut s, "solid.extrude", p);
    assert_block(&mut s, "Post", (20.0 * 10.0 * 40.0, -15.0, 25.0));
    run(&mut s, "parameters.change", json!({"name": "B", "expression": "-30 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "40 mm"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 70.0, -30.0, 40.0));
}

/// The second side follows a rename of its plane, and the stored point on it names no face. A
/// plane moved after the extrude in the timeline is refused, by name (#8527).
#[test]
fn the_second_side_follows_a_rename_of_its_plane_and_the_plane_must_come_first() {
    let mut s = base_rectangle_with_b();
    // A plate whose top face holds the plane's origin (0, 0, -15).
    run(&mut s, "solid.box", json!({"corner": [-5, -5, -20], "length": 10, "width": 10, "height": 5, "body_name": "Plate"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "B", "name": "Below"}));
    let id =
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "to2": {"plane": "Below"}, "body_name": "Post"}))["feature"].clone();
    assert!(s.doc.feature(id.as_u64().unwrap()).unwrap().face_names.is_empty());
    run(&mut s, "timeline.rename", json!({"feature": "Below", "name": "Floor"}));
    run(&mut s, "parameters.change", json!({"name": "B", "expression": "-30 mm"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 40.0, -30.0, 10.0));
    let last = s.doc.features.len() - 1;
    run(&mut s, "timeline.reorder", json!({"feature": "Floor", "position": last, "allow_errors": true}));
    let error = s.model.results.iter().find_map(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("`Floor` must come before the feature that uses it"), "{error}");
}

/// The Extrude dialog sends the second side's stored point back: the same point keeps the plane,
/// another point ends there. `timeline.edit` that leaves `to2` alone keeps it too (#8527).
#[test]
fn an_edit_that_sends_the_stored_to2_point_keeps_the_plane() {
    for (to2, low) in [([0.0, 0.0, -15.0], -30.0), ([0.0, 0.0, -20.0], -20.0)] {
        let mut s = base_rectangle_with_b();
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "B", "name": "Below"}));
        let p = json!({"sketch": "Base", "distance": 10, "to2": {"plane": "Below"}, "body_name": "Post"});
        let id = run(&mut s, "solid.extrude", p)["feature"].clone();
        let params = json!({"sketch": "Base", "distance": 10, "to2": to2, "body_name": "Post"});
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.extrude", "params": params}));
        run(&mut s, "parameters.change", json!({"name": "B", "expression": "-30 mm"}));
        assert_block(&mut s, "Post", (20.0 * 10.0 * (10.0 - low), low, 10.0));
    }
    let mut s = base_rectangle_with_b();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "B", "name": "Below"}));
    let id =
        run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "to2": {"plane": "Below"}, "body_name": "Post"}))["feature"].clone();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"extent.distance": "12 mm"}}));
    run(&mut s, "parameters.change", json!({"name": "B", "expression": "-30 mm"}));
    assert_block(&mut s, "Post", (20.0 * 10.0 * 42.0, -30.0, 12.0));
}

/// The second side ends on a level, so a plane at a slant to the sketch is refused for it, as a
/// slanted face is (#8527).
#[test]
fn the_second_side_to_a_slanted_construction_plane_is_refused() {
    let mut s = base_rectangle();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"point": [0, 0, -20]}, "b": {"point": [20, 0, -10]}, "c": {"point": [0, 10, -20]}, "name": "Slope"}),
    );
    let p = json!({"sketch": "Base", "distance": 10, "to2": {"plane": "Slope"}});
    let e = s.execute("solid.extrude", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("not supported yet") && e.contains("not parallel to the sketch"), "{e}");
}

/// The Extend the To face option. A bar along X (radius 10, its axis at z 30, x -20 to 20),
/// and a sketch at z 0 with `rect` ([x0, y0], [x1, y1]) extruded up To the bar's underside
/// (x 0, y 0, z 20) with `extra`. A new body named Post.
fn bar_and_post(rect: [[f64; 2]; 2], extra: Value) -> (Session, Result<Value, crate::EngineError>) {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    let [[x0, y0], [x1, y1]] = rect;
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x0, y0], "p1": [x1, y1]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "P", "to": [0, 0, 20], "body_name": "Post"});
    if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    let r = s.execute("solid.extrude", &p);
    (s, r)
}

fn volume_of(s: &mut Session, name: &str) -> f64 {
    body(s, name)["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

/// the area under the bar's underside z = 30 - sqrt(100 - y^2) over x in [-30, 30] (past the
/// bar's ends at x = +-20: the cylinder is carried on along its axis) and y in [-4, 4]: 60 times
/// the integral over y, which is 8 * 30 less F(4), F(a) = a sqrt(r^2 - a^2) + r^2 asin(a / r) (the
/// integral of the circle's height over [-a, a]) for r = 10: 60 * (240 - (4 sqrt 84 + 100 asin 0.4)).
const WIDE_POST: f64 = 9_731.262_590_016_273;

/// a profile past the bar's ends ends on the cylinder carried on along its axis, with the
/// option and (as the To face is carried on where a profile overhangs it) without it.
#[test]
fn extend_the_to_face_ends_a_profile_wider_than_a_cylinder_on_its_surface() {
    for opts in [json!({}), json!({"extend_to_face": false}), json!({"extend_to_face": true})] {
        let (mut s, made) = bar_and_post([[-30.0, -4.0], [30.0, 4.0]], opts);
        made.expect("extended");
        let v = volume_of(&mut s, "Post");
        assert!((v - WIDE_POST).abs() < 1e-4 * WIDE_POST, "volume {v}, want {WIDE_POST}");
    }
}

/// undo and redo of such an extrude, and a save and reload, keep the extended end.
#[test]
fn extend_the_to_face_survives_undo_redo_and_reload() {
    let (mut s, made) = bar_and_post([[-30.0, -4.0], [30.0, 4.0]], json!({"extend_to_face": true}));
    made.expect("extended");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().bodies.iter().all(|b| b.name != "Post"), "undone: the post is gone");
    run(&mut s, "edit.redo", json!({}));
    let v = volume_of(&mut s, "Post");
    assert!((v - WIDE_POST).abs() < 1e-4 * WIDE_POST, "redone: {v}");
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(s.doc.to_json().contains("extend_to_face"), "the option is saved");
    let mut cold = Session::new(doc);
    let v = volume_of(&mut cold, "Post");
    assert!((v - WIDE_POST).abs() < 1e-4 * WIDE_POST, "reloaded: {v}");
}

/// a design saved without the option (off) saves nothing new and keeps the refusal.
#[test]
fn a_design_without_extend_the_to_face_saves_no_key() {
    let (s, made) = bar_and_post([[-4.0, -4.0], [4.0, 4.0]], json!({}));
    made.expect("a profile over the face builds");
    assert!(!s.doc.to_json().contains("extend_to_face"));
}

/// a profile over a bore in the To face. The bar has a vertical bore of radius 3 through
/// its axis, so the face has a window under x, y in [-3, 3]; the profile x in [-5, 5], y in [-4, 4]
/// spans it. With the option or without (a window in the face is already trimmed to the body), the
/// post ends on the cylinder under it: 10 times the integral over y in [-4, 4] of
/// 30 - sqrt(100 - y^2), which is 10 * (240 - (4 sqrt 84 + 100 asin 0.4)).
#[test]
fn extend_the_to_face_ends_a_profile_over_a_bore_on_the_surface() {
    let want = 1_621.877_098_336_044_6;
    for extend in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bore"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": 40, "operation": "cut", "targets": ["Bar"]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -4], "p1": [5, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        let r = s.execute("solid.extrude", &json!({"sketch": "P", "to": [8, 0, 20], "body_name": "Post", "extend_to_face": extend}));
        r.expect("builds");
        let v = volume_of(&mut s, "Post");
        assert!((v - want).abs() < 1e-4 * want, "extend {extend}: volume {v}, want {want}");
    }
}

/// a two-sided extrude with side one To the extended face and side two 5 mm the other way:
/// the post plus 5 times the profile's area.
#[test]
fn extend_the_to_face_with_a_second_side_adds_side_two() {
    let (mut s, made) = bar_and_post([[-30.0, -4.0], [30.0, 4.0]], json!({"extend_to_face": true, "distance2": "5 mm"}));
    made.expect("extended");
    let v = volume_of(&mut s, "Post");
    let want = WIDE_POST + 5.0 * 60.0 * 8.0;
    assert!((v - want).abs() < 1e-4 * want, "volume {v}, want {want}");
}

/// a cone shell (inner face r = 4 + k |z| below z 0, ending at r 14; k = 10 / 17.32) under
/// a profile x 10 to 15, y 0 to 1, which reaches past the face's end (r 14). Each point ends on the
/// cone's surface carried on, |z| = (rho - 4) / k, rho = sqrt(x^2 + y^2): the volume is that
/// integrated over the profile (a Simpson rule to 1e-9).
#[test]
fn extend_the_to_face_ends_a_profile_past_a_cones_end_on_its_surface() {
    let want = 73.726_924_295_74;
    let k = 10.0 / 17.32;
    let rho: f64 = (12.0f64.det_powi(2) + 0.5f64.det_powi(2)).sqrt();
    let to = [12.0, 0.5, -(rho - 4.0) / k];
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Sketch1"}));
    run(&mut s, "sketch.line", json!({"points": [[4, 0], [5, 0], [15, 17.32], [14, 17.32]], "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "construction": true, "ids": ["axis1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "axis1", "angle": "360 deg", "operation": "new", "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchR"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 1], [10, 1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"sketch": "SketchR", "exact_regions": true, "direction": "negative", "to": to, "body_name": "Post"});
    let mut p = p;
    p["extend_to_face"] = json!(true);
    run(&mut s, "solid.extrude", p);
    let v = volume_of(&mut s, "Post");
    assert!((v - want).abs() < 1e-3 * want, "volume {v}, want {want}");
}

/// the repro of the issue, a profile partly over the cone's hole (x 3 to 4, inside the
/// face's rim), where the cone's surface carried on inward only meets the line of each point
/// behind the sketch plane (toward the apex, above z 0) and never ahead of it: refused by name,
/// with a second distance as well.
#[test]
fn extend_the_to_face_refuses_where_the_surface_never_meets_the_profile() {
    for extra in [json!({}), json!({"distance2": "20 mm"})] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Sketch1"}));
        run(&mut s, "sketch.line", json!({"points": [[4, 0], [5, 0], [15, 17.32], [14, 17.32]], "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "construction": true, "ids": ["axis1"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "axis1", "angle": "360 deg", "operation": "new", "body_name": "Body1"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchR"}));
        run(&mut s, "sketch.line", json!({"points": [[3, 0], [8, 0], [8, 1], [3, 1]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "SketchR", "exact_regions": true, "operation": "join", "direction": "negative", "to": [7.5, 0.5, -5.196], "extend_to_face": true});
        if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        let before = s.doc.features.len();
        let err = s.execute("solid.extrude", &p).expect_err("refused");
        assert!(err.to_string().contains("does not meet the whole profile"), "{extra}: {err}");
        // A refused command leaves the design as it was.
        assert_eq!(s.doc.features.len(), before, "{extra}");
    }
}

/// a profile 24 across a bar 20 wide never meets the cylinder at its ends (y beyond the
/// radius): refused by name, not run on past.
#[test]
fn extend_the_to_face_refuses_a_profile_wider_than_the_cylinder_across_it() {
    let (_, r) = bar_and_post([[-4.0, -12.0], [4.0, 12.0]], json!({"extend_to_face": true}));
    assert!(r.expect_err("refused").to_string().contains("does not meet the whole profile"));
}

/// a torus (a half ring of tube radius 2, its centre circle 8 from the axis and 8 below the
/// sketch plane z 0) under a profile x 7 to 9, y -1 to 1 that reaches past the half ring's end at
/// y 0: the torus is carried on round. Its top is z = -8 + sqrt(4 - (rho - 8)^2), and the post
/// from z 0 down to it has the volume of 8 - sqrt(4 - (rho - 8)^2) integrated over the profile.
#[test]
fn extend_the_to_face_ends_a_profile_past_a_half_torus_on_the_whole_torus() {
    let want = 24.346_127_695_73;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Sketch1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [8, 8], "radius": 2}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "construction": true, "ids": ["axis1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Sketch1", "axis": "axis1", "angle": "180 deg", "operation": "new", "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchR"}));
    run(&mut s, "sketch.line", json!({"points": [[7, -1], [9, -1], [9, 1], [7, 1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let at = |y: f64| json!({"sketch": "SketchR", "exact_regions": true, "direction": "negative", "to": [8, y, -6], "body_name": "Post"});
    // Pick the face on whichever side of y 0 the half ring is.
    let mut made = None;
    for y in [0.5, -0.5] {
        let mut p = at(y);
        p["extend_to_face"] = json!(true);
        if let Ok(v) = s.execute("solid.extrude", &p) {
            made = Some(v);
            break;
        }
    }
    made.expect("extended");
    let v = volume_of(&mut s, "Post");
    assert!((v - want).abs() < 1e-3 * want, "volume {v}, want {want}");
}

/// a flat To face is already carried on past its edges; the option changes nothing for one.
/// A box 20 square (z 0 to 10) under a profile 40 square from z 0 up To its top: 40 * 40 * 10, with
/// and without the option.
#[test]
fn extend_the_to_face_on_a_plane_face_is_what_the_plane_gave() {
    for extend in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 10], "body_name": "Post", "extend_to_face": extend}));
        let v = volume_of(&mut s, "Post");
        assert!((v - 16_000.0).abs() < 1e-6 * 16_000.0, "extend {extend}: {v}");
    }
}

/// a slanted flat face (a wedge whose top rises z = x / 2 over x 0 to 20) under a profile
/// x 0 to 30, y -10 to 0 that overhangs it: the plane carried on, so the post is the integral of
/// x / 2 over the profile, 10 * 30^2 / 4 = 2250.
#[test]
fn extend_the_to_face_on_a_slanted_plane_ends_the_whole_profile_on_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "W", "distance": 10, "body_name": "Wedge"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, -10], "p1": [30, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [10, -5, 5], "body_name": "Post", "extend_to_face": true}));
    let v = volume_of(&mut s, "Post");
    assert!((v - 2250.0).abs() < 1e-4 * 2250.0, "volume {v}");
}

/// an `extend_to_face` that is not a boolean is refused, not counted as off.
#[test]
fn extend_the_to_face_must_be_a_boolean() {
    for bad in [json!("true"), json!(1)] {
        let (_, r) = bar_and_post([[-4.0, -4.0], [4.0, 4.0]], json!({"extend_to_face": bad}));
        assert!(r.expect_err("refused").to_string().contains("extend_to_face"));
    }
}

/// #23614: a sketch plane through a cylinder has its surface on both sides of the profile; the cut
/// To that face ends on the side the pick is on. Over the unit square (x ±0.5) on y = 0, with the
/// cylinder r 5 about the line (0, 1), the surface lies at y = 1 ∓ √(25 − x²): toward −y the cut
/// takes A − 1 and toward +y it takes A + 1, A = ∫ √(25 − x²) dx over x ±0.5.
#[test]
fn a_cut_to_a_cylinder_on_both_sides_of_the_profile_ends_on_the_side_picked() {
    let (a, r) = (0.5_f64, 5.0_f64);
    let area = a * (r * r - a * a).sqrt() + r * r * (a / r).det_asin();
    for extend in [false, true] {
        for (pick_y, want) in [(-4.0, area - 1.0), (6.0, area + 1.0)] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"base": [0, 1, 0], "axis": [0, 0, 1], "radius": r, "height": 10, "body_name": "B"}));
            // x along +x, y along +z: the normal is −y.
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-a, 2], "p1": [a, 3]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"operation": "cut", "to": [0, pick_y, 2.5], "extend_to_face": extend}));
            let left = body(&mut s, "B")["volume_mm3"].as_f64().unwrap();
            let removed = PI * r * r * 10.0 - left;
            assert!((removed - want).abs() < 1e-6, "extend {extend}, pick y {pick_y}: removed {removed}, want {want}");
        }
    }
}

/// The plane `timeline.inspect` shows is accepted again as `to`.
#[test]
fn revolve_accepts_the_to_plane_that_inspect_shows() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 2, "name": "Stop"}));
    revolve_stop_profile(&mut s);
    run(&mut s, "solid.revolve", revolve_stop_params(json!("Stop")));
    let shown = run(&mut s, "timeline.inspect", json!({"feature": "Revolve1"}))["definition"]["to_ref"].clone();
    assert_eq!(shown, json!({"type": "plane", "plane": {"type": "construction", "feature": 1}}));
    let mut again = revolve_stop_params(shown);
    again["body_name"] = json!("C");
    run(&mut s, "solid.revolve", again);
    let want = revolve_to_offset_plane_volume(2.0, 5.0, 8.0);
    for name in ["B", "C"] {
        let volume = body(&mut s, name)["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < want * EXACT, "{name}: got {volume}, expected {want}");
    }
    // A plane that is not there is refused by name of the problem, not built.
    let error =
        s.execute("solid.revolve", &revolve_stop_params(json!({"type": "plane", "plane": {"type": "construction", "feature": 999}}))).unwrap_err();
    assert!(
        matches!(&error, EngineError::BadParams { msg, .. } if msg == "`to`: `999` must come before the feature that uses it in the timeline"),
        "{error:?}"
    );
}

fn revolve_with_stop() -> (Session, Value) {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 2, "name": "Stop"}));
    revolve_stop_profile(&mut s);
    let id = run(&mut s, "solid.revolve", revolve_stop_params(json!("Stop")))["feature"].clone();
    (s, id)
}

/// An edit that keeps the plane runs through the same checks as the command itself: the host's
/// policy and the parameter contract both apply.
#[test]
fn redefining_a_revolve_that_keeps_its_plane_obeys_policy_and_schema() {
    let (mut s, id) = revolve_with_stop();
    let kept = run(&mut s, "timeline.inspect", json!({"feature": id}))["definition"]["to"].clone();
    let redefine =
        |s: &mut Session, params: Value| s.execute("timeline.redefine", &json!({"feature": id, "command": "solid.revolve", "params": params}));
    // Unchecked, the plane stays and the body is rebuilt.
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.revolve", "params": revolve_stop_params(kept.clone())}));
    let want = revolve_to_offset_plane_volume(2.0, 5.0, 8.0);
    let volume = body(&mut s, "B")["volume_mm3"].as_f64().unwrap();
    assert!((volume - want).abs() < want * EXACT, "got {volume}, expected {want}");

    let before = s.doc.to_json();
    s.set_command_check(Some(std::sync::Arc::new(
        |cmd: &str, _: &Value, _: &Session| {
            if cmd == "solid.revolve" { Err("revolves are not allowed here".to_string()) } else { Ok(()) }
        },
    )));
    let error = redefine(&mut s, revolve_stop_params(kept.clone())).unwrap_err();
    assert!(
        matches!(&error, EngineError::Refused { cmd, reason } if cmd == "solid.revolve" && reason == "revolves are not allowed here"),
        "{error:?}"
    );
    assert_eq!(s.doc.to_json(), before);
    s.set_command_check(None);

    s.param_check = crate::schema::ParamCheck::Strict;
    let mut wrong = revolve_stop_params(kept);
    wrong["operation"] = json!(7);
    let error = redefine(&mut s, wrong).unwrap_err();
    assert!(matches!(&error, EngineError::BadParams { cmd, msg } if cmd == "solid.revolve" && msg.contains("operation")), "{error:?}");
    assert_eq!(s.doc.to_json(), before);
}

/// The half-space box reaches twice the body's size plus its height over the plane, and the
/// build limit is 1e7: a plane 4e6 above a small profile is out of reach (the turn never gets
/// there), while one 6e6 above it is out of range, which the refusal says with the limit.
#[test]
fn the_half_space_reach_limit_follows_the_height_over_the_plane() {
    for (offset, text) in [
        (4e6, "revolve to plane `P`: the plane is out of reach for the revolved profile"),
        (6e6, "revolve to plane `P`: the plane is out of range (it must be less than 10000000 mm from the profile)"),
    ] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": offset, "name": "P"}));
        revolve_stop_profile(&mut s);
        let error = s.execute("solid.revolve", &revolve_stop_params(json!("P"))).unwrap_err();
        assert!(matches!(&error, EngineError::Other(message) if message == text), "offset {offset}: {error:?}");
    }
}

/// A turn to the plane too small to build is a plane too near the profile, not one out of reach.
#[test]
fn revolve_to_a_plane_grazing_the_profile_says_too_close_and_a_far_one_out_of_reach() {
    let mut s = Session::default();
    revolve_stop_profile(&mut s);
    let before = s.doc.to_json();
    // Through the profile's outer edge, 1e-7 off the plane x = 8: only a sliver turns through it.
    let near = s.execute("solid.revolve", &revolve_stop_params(json!({"plane": {"origin": [8, 0, 0], "normal": [1, 1e-7, 0]}}))).unwrap_err();
    assert!(
        matches!(&near, EngineError::Other(text) if text.ends_with("the plane is too close to the profile to build the thin solid between them")),
        "{near:?}"
    );
    let far = s.execute("solid.revolve", &revolve_stop_params(json!({"plane": {"origin": [9, 0, 0], "normal": [1, 0, 0]}}))).unwrap_err();
    assert!(matches!(&far, EngineError::Other(text) if text.ends_with("the plane is out of reach for the revolved profile")), "{far:?}");
    assert_eq!(s.doc.to_json(), before);
}

/// Turning to a plane replaces the angle, so each option only an angle can use is refused by
/// name; a plane target never drops one silently.
#[test]
fn revolve_to_a_plane_refuses_each_option_it_would_ignore() {
    for (extra, text) in [
        (json!({"direction": "symmetric"}), "symmetric isn't supported with a plane target"),
        (json!({"symmetric": true}), "symmetric isn't supported with a plane target"),
        (json!({"angle2": "40 deg"}), "angle2 isn't supported with a plane target"),
        (json!({"angle": "-90 deg"}), "a negative angle isn't supported with a plane target"),
        (json!({"convention": "legacy_axis_start"}), "convention legacy_axis_start isn't supported with a plane target"),
        (json!({"join_profile_arcs": false}), "join_profile_arcs false isn't supported with a plane target"),
    ] {
        let mut s = Session::default();
        run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 2, "name": "Stop"}));
        revolve_stop_profile(&mut s);
        let before = s.doc.to_json();
        let mut params = revolve_stop_params(json!("Stop"));
        for (key, value) in extra.as_object().into_iter().flatten() {
            params[key] = value.clone();
        }
        let error = s.execute("solid.revolve", &params).unwrap_err();
        assert!(matches!(&error, EngineError::Other(message) if *message == format!("revolve to plane `Stop`: {text}")), "{extra}: {error:?}");
        assert_eq!(s.doc.to_json(), before, "{extra} changed the design");
    }
    // An edit that sets one on a feature that has a plane is refused the same way.
    let (mut s, id) = revolve_with_stop();
    let before = s.doc.to_json();
    let error = s.execute("timeline.edit", &json!({"feature": id, "set": {"symmetric": true}})).unwrap_err();
    assert!(error.to_string().contains("symmetric isn't supported with a plane target"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// A plane deleted from under its revolve is reported as deleted, by the name it had, not as an id.
#[test]
fn a_deleted_revolve_plane_is_reported_by_what_it_was_not_by_id() {
    let (mut s, _) = revolve_with_stop();
    let deleted = run(&mut s, "timeline.delete", json!({"feature": "Stop"}));
    let error = deleted["failing"][0]["error"].as_str().unwrap_or_default().to_string();
    assert_eq!(error, "the construction plane `Stop` was deleted; pick another plane", "{deleted}");
}

/// The 20 x 10 rectangle `Base` on XY, extruded To the construction point `End` at z = 25: a
/// block of 20 x 10 x 25 = 5000 mm³.
fn post_to_end() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.point.vertex", json!({"point": {"type": "point", "p": [50, 50, 25]}, "name": "End"}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "to": {"construct_point": "End"}, "body_name": "Post", "name": "Post1"}));
    let volume = body(&mut s, "Post")["volume_mm3"].as_f64().unwrap_or_default();
    assert!((volume - 5000.0).abs() < 5000.0 * EXACT, "{volume}");
    s
}

/// #44700: the construction point an extrude ends on, deleted, is named in the extrude's error,
/// which asks for another point. Before, the error gave the point's id and asked for the point to
/// come earlier in the timeline, which can't be done once it is gone. The same point moved after
/// the extrude is still refused as one that must come first.
#[test]
fn a_deleted_to_point_is_named_and_one_moved_later_must_come_first() {
    let mut s = post_to_end();
    let deleted = run(&mut s, "timeline.delete", json!({"feature": "End"}));
    assert_eq!(deleted["failing"], json!([{"feature": "Post1", "error": "the construction point `End` was deleted; pick another point"}]));
    let mut s = post_to_end();
    let moved = run(&mut s, "timeline.reorder", json!({"feature": "End", "position": 2, "allow_errors": true}));
    assert_eq!(moved["broken"], json!([{"feature": "Post1", "error": "`End` must come before the feature that uses it in the timeline"}]));
}

/// #44700: each To / From Object reference that was deleted is named as deleted, as the To point
/// above is: a plane an extrude starts from, a point a hole or a revolve ends at, and the sketch
/// of a point an extrude ends at. Each feature that uses it is called `User`.
#[test]
fn each_deleted_to_or_from_object_is_named_as_deleted() {
    fn base(s: &mut Session) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
        run(s, "sketch.finish", json!({}));
    }
    fn from_plane(s: &mut Session) {
        base(s);
        run(s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Start"}));
        run(s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "from": {"plane": "Start"}, "name": "User"}));
    }
    fn hole_to_point(s: &mut Session) {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
        run(s, "construct.point.vertex", json!({"point": {"type": "point", "p": [5, 5, 8]}, "name": "Floor"}));
        run(s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 4, "to": {"construct_point": "Floor"}, "name": "User"}));
    }
    fn revolve_to_point(s: &mut Session) {
        run(s, "construct.point.vertex", json!({"point": {"type": "point", "p": [0, 8, 2]}, "name": "Stop"}));
        revolve_stop_profile(s);
        run(s, "solid.revolve", json!({"sketch": "R", "axis": "Z", "operation": "new", "to": {"construct_point": "Stop"}, "name": "User"}));
    }
    fn to_sketch_point(s: &mut Session) {
        base(s);
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Side"}));
        run(s, "sketch.point", json!({"point": [50, 25]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Base", "to": {"sketch": "Side", "point": "p1"}, "name": "User"}));
    }
    let cases: [(fn(&mut Session), &str, &str); 4] = [
        (from_plane, "Start", "the construction plane `Start` was deleted; pick another plane"),
        (hole_to_point, "Floor", "the construction point `Floor` was deleted; pick another point"),
        (revolve_to_point, "Stop", "the construction point `Stop` was deleted; pick another point"),
        (to_sketch_point, "Side", "the sketch `Side` was deleted; pick another point"),
    ];
    for (make, gone, want) in cases {
        let mut s = Session::default();
        make(&mut s);
        let deleted = run(&mut s, "timeline.delete", json!({"feature": gone}));
        assert_eq!(deleted["failing"], json!([{"feature": "User", "error": want}]), "{gone}");
    }
}

/// #23612: a cut up to a face it splits, patterned about the axis, with the To pick inside the
/// seed's own footprint: every copy still ends on that face, so four copies remove four cuts.
#[test]
fn a_pattern_of_a_cut_that_splits_its_to_face_ends_each_copy_on_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 0, -1], "y_dir": [0, 1, 0]}, "name": "rp"}));
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[10, 15], [10, 17], [-7, 17], [-7, 13], [-5, 13], [-12, 6], [-14, 6], [-14, 3], [-10, 3], [-10, 5], [0, 15], [10, 15]], "infer": false}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "rp", "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "angle": "360 deg", "operation": "new", "name": "b"}),
    );
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "cs"}));
    run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [0, 0], "start": [-2.257426309670094, -12.802500789158705], "end": [2.2574263096700897, -12.802500789158707]}),
    );
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[2.2574263096700897, -12.802500789158707], [1.0418890660015798, -5.908846518073249]], "infer": false}),
    );
    run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [0, 0], "start": [1.0418890660015798, -5.908846518073249], "end": [-1.041889066001582, -5.908846518073248], "clockwise": true}),
    );
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[-1.041889066001582, -5.908846518073248], [-2.257426309670094, -12.802500789158705]], "infer": false}),
    );
    run(&mut s, "sketch.finish", json!({}));
    let whole = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "cs", "operation": "cut", "name": "cx", "direction": "positive", "to": [0, -10, 8], "extend_to_face": true}),
    );
    let one = whole - run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    run(
        &mut s,
        "solid.pattern.circular",
        json!({"features": ["cx"], "name": "cp", "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "count": 4, "angle": "360 deg"}),
    );
    let all = whole - run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((one - 69.638637155).abs() < 1e-6, "one cut removes {one}");
    assert!((all - 4.0 * one).abs() < 1e-6, "four copies remove {all}, one cut {one}");
}

/// A square on XZ, radii 2 to 4 and 2 tall, revolved about Z up to YZ. The plane is the stop
/// even when a box already stands in the swept region: that body is not a second stop.
#[test]
fn revolve_to_a_right_angle_stops_at_the_plane_not_at_a_body_in_the_way() {
    let want = 6.0 * PI;
    let revolve = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XZ", "name": "R"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [4, 2]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.revolve", revolve_stop_params(json!("YZ")));
    };

    let mut clear = Session::default();
    revolve(&mut clear);
    // A quarter turn: (π/4) * (4² − 2²) * 2 = 6π. The end face lies in YZ (normal +X).
    check_revolve_stop(&clear, "YZ", 1.0, 0.0, 0.0, 0.0, want);

    let mut blocked = Session::default();
    run(&mut blocked, "solid.box", json!({"corner": [0.5, 0.5, -2.5], "length": 2, "width": 2, "height": 3, "body_name": "Box"}));
    revolve(&mut blocked);
    check_revolve_stop(&blocked, "YZ", 1.0, 0.0, 0.0, 0.0, want);
    let state = blocked.model.state();
    let kept = &state.body("Box").unwrap().body;
    let box_volume = solidcraft_kernel::measure(kept).unwrap().volume;
    assert!((box_volume - 12.0).abs() < 12.0 * EXACT, "the box in the sweep: got {box_volume}, expected 12");
}

// `extend_to_face`: a To pick on an edge between faces.

/// A sketch "P" on the plane z = `z` with one rectangle.
fn rectangle_at(s: &mut Session, z: f64, p0: [f64; 2], p1: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "P"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    run(s, "sketch.finish", json!({}));
}

fn volume(s: &mut Session, name: &str) -> f64 {
    body(s, name)["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-6 * want.abs().max(1.0), "{what}: {got}, want {want}");
}

/// The integral of `f` over the rectangle `x` by `y` by Simpson's rule on `n` by `n` intervals (even).
fn simpson(f: impl Fn(f64, f64) -> f64, x: [f64; 2], y: [f64; 2], n: usize) -> f64 {
    let weight = |i: usize| {
        if i == 0 || i == n {
            1.0
        } else if i % 2 == 1 {
            4.0
        } else {
            2.0
        }
    };
    let (hx, hy) = ((x[1] - x[0]) / n as f64, (y[1] - y[0]) / n as f64);
    let mut sum = 0.0;
    for i in 0..=n {
        for j in 0..=n {
            sum += weight(i) * weight(j) * f(x[0] + hx * i as f64, y[0] + hy * j as f64);
        }
    }
    sum * hx * hy / 9.0
}

/// A body turned about Z from `outline` ((r, z) corners, closed).
fn turned(s: &mut Session, name: &str, outline: &[[f64; 2]]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": format!("{name} outline")}));
    let points: Vec<_> = outline.iter().chain(outline.first()).collect();
    run(s, "sketch.line", json!({"points": points}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.revolve", json!({"sketch": format!("{name} outline"), "axis": "Z", "body_name": name}));
}

fn roof(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Roof"}));
    run(s, "sketch.line", json!({"points": [[-10, 5], [0, 15], [10, 5], [10, 0], [-10, 0]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Roof", "distance": 40, "direction": "symmetric", "body_name": "Roof"}));
}

/// A turned part with a conical bore (the cone z = 2 - r from r 2 to 6) that meets a wall r = 6 running
/// along the extrusion, under a post x 3 to 5, y -0.5 to 0.5 from z = 10: picked on the edge where the cone
/// meets the wall (the pick snaps onto the wall), the cone is the one face of the two that can end the cut, so
/// the post ends on it: the integral of 10 - (2 - r) over the profile (Simpson's rule). Without the option
/// the plain To ends where it does, so only the extended pick is asserted.
#[test]
fn extend_to_face_on_the_edge_of_a_wall_along_the_extrusion_takes_the_face_that_ends_the_cut() {
    let want = simpson(|x, y| 8.0 + (x * x + y * y).sqrt(), [3.0, 5.0], [-0.5, 0.5], 100);
    for to in [[6.0, 0.0, -4.0], [-6.0, 0.0, -4.0]] {
        let mut s = Session::default();
        turned(&mut s, "Part", &[[0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [2.0, 0.0], [6.0, -4.0], [6.0, -8.0], [0.0, -8.0]]);
        let x = 4.0f64.copysign(to[0]);
        rectangle_at(&mut s, 10.0, [x - 1.0, -0.5], [x + 1.0, 0.5]);
        run(&mut s, "solid.extrude", json!({"sketch": "P", "exact_regions": true, "to": to, "body_name": "Tool", "extend_to_face": true}));
        near(volume(&mut s, "Tool"), want, &format!("{to:?}"));
    }
}

/// A To pick on the edge between a rod's end face and its wall, which runs along the extrusion, ends on the
/// end face with the option and without: a circle of radius 1 from z = 10 down to the end z = 8 is pi * 2.
#[test]
fn extend_to_face_on_a_rods_end_edge_ends_on_the_end_face() {
    for extend in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": "Z", "radius": 5, "height": 8, "body_name": "Rod"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "P"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [5, 0, 8], "body_name": "Tool", "extend_to_face": extend}));
        near(volume(&mut s, "Tool"), 2.0 * PI, &format!("edge pick, extend {extend}"));
    }
}

/// A block 20 x 20 x 10 with a thin groove (|x| < 0.05, through y, floor z = 7) under a post 4 x 4 from z = 30:
/// a pick on the groove's floor edge ends on the floor's plane, 16 * (30 - 7). A pick on the wall above it
/// ends on the floor or is refused by the option's name, never ended at its own height.
#[test]
fn extend_to_face_on_a_thin_grooves_floor_edge_ends_on_the_floor() {
    let post = |to: [f64; 3]| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"corner": [-0.05, -10, 7], "length": 0.1, "width": 20, "height": 3, "operation": "cut"}));
        rectangle_at(&mut s, 30.0, [-2.0, -2.0], [2.0, 2.0]);
        let r = s.execute("solid.extrude", &json!({"sketch": "P", "to": to, "body_name": "Post", "extend_to_face": true}));
        (s, r)
    };
    let (mut s, r) = post([0.05, 0.0, 7.0]);
    r.expect("the floor edge");
    near(volume(&mut s, "Post"), 16.0 * 23.0, "the floor edge");
    for to in [[0.05, 0.0, 7.02], [0.05, 0.0, 8.5]] {
        let (mut s, r) = post(to);
        match r {
            Ok(_) => near(volume(&mut s, "Post"), 16.0 * 23.0, &format!("{to:?}")),
            Err(e) => assert!(e.to_string().contains("extended"), "{to:?}: {e}"),
        }
    }
}

/// A roof ridge, where two slopes both can end the cut, has no one face to take: the pick keeps its own level
/// (the post ends at the ridge, 16 * 15), not refused. A pick inside a slope ends on the slope: over x 4 to 6,
/// y -2 to 2 the post ends on z = 15 - x, 4 * the integral of 15 + x over 4 to 6 = 4 * 40.
#[test]
fn extend_to_face_on_a_ridge_edge_is_not_taken_for_either_slope() {
    let mut s = Session::default();
    roof(&mut s);
    rectangle_at(&mut s, 30.0, [-2.0, -2.0], [2.0, 2.0]);
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 15], "body_name": "Post", "extend_to_face": true}));
    near(volume(&mut s, "Post"), 240.0, "the ridge");
    let mut s2 = Session::default();
    roof(&mut s2);
    rectangle_at(&mut s2, 30.0, [4.0, -2.0], [6.0, 2.0]);
    run(&mut s2, "solid.extrude", json!({"sketch": "P", "to": [5, 0, 10], "body_name": "Post", "extend_to_face": true}));
    near(volume(&mut s2, "Post"), 160.0, "a slope pick");
}

/// The plain To (no `extend_to_face`) on the edge where a conical bore (z = 2 - r from r 2 to 6) meets the wall
/// r = 6 that runs along the extrusion ends on the cone, the one face that can end the cut, as the option does:
/// the integral of 10 - (2 - r) over the post x 3 to 5, y -0.5 to 0.5 from z = 10 (Simpson's rule), not flat at
/// the pick's level (28.24).
#[test]
fn to_on_the_edge_of_a_wall_along_the_extrusion_ends_on_the_face_that_ends_the_cut() {
    let want = simpson(|x, y| 8.0 + (x * x + y * y).sqrt(), [3.0, 5.0], [-0.5, 0.5], 100);
    for (to, extend) in [([6.0, 0.0, -4.0], false), ([-6.0, 0.0, -4.0], false), ([6.0, 0.0, -4.0], true)] {
        let mut s = Session::default();
        turned(&mut s, "Part", &[[0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [2.0, 0.0], [6.0, -4.0], [6.0, -8.0], [0.0, -8.0]]);
        let x = 4.0f64.copysign(to[0]);
        rectangle_at(&mut s, 10.0, [x - 1.0, -0.5], [x + 1.0, 0.5]);
        run(&mut s, "solid.extrude", json!({"sketch": "P", "exact_regions": true, "to": to, "body_name": "Tool", "extend_to_face": extend}));
        near(volume(&mut s, "Tool"), want, &format!("{to:?}, extend {extend}"));
    }
}

#[cfg(feature = "solidcore")]
/// An edge pick's reach is the body's own tolerance `t` (its record's, no less than 1e-7), once: on the cone-and-wall
/// part above, a plain To on the wall r = 6 at z = -4 - d lies d from the edge where the cone meets the wall
/// (the edge is the circle r 6 at z = -4, the pick on the wall's surface right under it). At d = 0.99 t it is on
/// the edge, so the post ends on the cone (the integral of 8 + r over the profile, as above); at d = 1.01 t it is
/// a pick on the wall, whose own level ends the post: the 2 x 1 profile from z = 10 down to z = -4 - d, so
/// 2 * (14 + d). Ten times `t` read the second as on the edge too.
#[test]
fn an_edge_pick_reaches_the_bodys_own_tolerance_and_no_farther() {
    let on_cone = simpson(|x, y| 8.0 + (x * x + y * y).sqrt(), [3.0, 5.0], [-0.5, 0.5], 100);
    let outline = [[0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [2.0, 0.0], [6.0, -4.0], [6.0, -8.0], [0.0, -8.0]];
    let mut probe = Session::default();
    turned(&mut probe, "Part", &outline);
    let t = probe.model.state().body("Part").map(|b| b.body.record().tolerance.max(1e-7)).unwrap_or(f64::NAN);
    assert!(t.is_finite() && t < 1e-3, "the part's tolerance {t}");
    for (share, want) in [(0.99, Some(on_cone)), (1.01, None)] {
        let d = share * t;
        let mut s = Session::default();
        turned(&mut s, "Part", &outline);
        rectangle_at(&mut s, 10.0, [3.0, -0.5], [5.0, 0.5]);
        run(&mut s, "solid.extrude", json!({"sketch": "P", "exact_regions": true, "to": [6.0, 0.0, -4.0 - d], "body_name": "Tool"}));
        near(volume(&mut s, "Tool"), want.unwrap_or(2.0 * (14.0 + d)), &format!("d = {share} t"));
    }
}

/// A plain To pick on a wall near its edge ends at the pick, not moved clear of the edge by a share of the
/// body's size: a block 20 x 20 x 20 (z -20 to 0) under a post 2 x 2 from z = 10 ends at the pick's level, so
/// 4 * (10 - z). A design saved before that (its extent marked `pick_clamped`) keeps the pick moved clear of
/// the top edge by four thousandths of the block's size (its diagonal, sqrt 1200): 4 * (10 + 4e-3 * sqrt 1200)
/// for the pick at z = -0.02.
#[test]
fn to_on_a_wall_near_its_edge_ends_at_the_pick() {
    for z in [-0.02, -0.1, -0.3, -1.0, -10.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, -20], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        rectangle_at(&mut s, 10.0, [-1.0, -1.0], [1.0, 1.0]);
        run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [10, 0, z], "body_name": "Post", "operation": "new"}));
        near(volume(&mut s, "Post"), 4.0 * (10.0 - z), &format!("pick at z {z}"));
        if z == -0.02 {
            let mut saved: Value = serde_json::from_str(&s.doc.to_json()).expect("json");
            let marked = saved["features"].as_array_mut().into_iter().flatten().filter(|f| f["type"] == "extrude").fold(0, |n, f| {
                f["extent"]["pick_clamped"] = json!(true);
                n + 1
            });
            assert_eq!(marked, 1);
            let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).expect("reads"));
            near(volume(&mut old, "Post"), 4.0 * (10.0 + 4e-3 * 1200f64.sqrt()), "the old reading");
        }
    }
}

/// A block 20 x 20 x h (h = 10 mm, z 0 to h) and, from a sketch at z = 30, a post r 1 that ends on (To) or
/// starts from (From, 5 long) the block's top at the pick [0, 0, 10], and a 2 x 2 square, 2 up from z = 30,
/// whose second side runs To2 the top at [6, 6, 10].
fn posts_on_a_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": "h", "body_name": "Block"}));
    for (name, at) in [("P", [0.0, 0.0]), ("F", [0.0, 0.0])] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": at, "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Q"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [7, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 10], "body_name": "To", "operation": "new"}));
    run(&mut s, "solid.extrude", json!({"sketch": "F", "from": [0, 0, 10], "distance": 5, "body_name": "From", "operation": "new"}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Q", "distance": 2, "direction": "positive", "to2": [6, 6, 10], "body_name": "Two", "operation": "new"}),
    );
    s
}

/// A To, From or To2 pick follows its face by any move, however small beside the body: the block's top moved
/// up by dz, each post starts on it, at z = 10 + dz. A pick kept where it was while it lay within a share of
/// the body's size of its face would leave the end at the old top, with no word of it.
/// A face moved sideways takes a pick near its edge along at the pick's place on it: the wall x = 10 of a
/// block 20 x 20 x 20 (z -20 to 0, its length `w` along x) moved out by dx, a plain To on it at z = -0.02,
/// 0.02 under the top edge, ends the 2 x 2 post from z = 10 at z = -0.02, so 4 * 10.02, not moved clear of
/// the top edge as a pick on a face it no longer lies on is.
#[test]
fn a_picked_face_moved_by_any_amount_is_followed() {
    for dz in [1e-6, 1e-4, 1e-3, 0.01, 0.03, 0.1, 1.0] {
        let mut s = posts_on_a_block();
        run(&mut s, "parameters.change", json!({"name": "h", "expression": format!("{} mm", 10.0 + dz)}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "dz {dz}: {:?}", s.model.results);
        for post in ["To", "From", "Two"] {
            let zmin = body(&mut s, post)["bbox"]["min"][2].as_f64().unwrap_or(f64::NAN);
            assert!((zmin - (10.0 + dz)).abs() < 1e-7, "{post}, dz {dz}: starts at {zmin}");
        }
    }
    for dx in [1e-6, 1e-4, 1e-3, 0.01, 0.1, 1.0] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "20 mm"}));
        run(&mut s, "solid.box", json!({"corner": [-10, -10, -20], "length": "w", "width": 20, "height": 20, "body_name": "Block"}));
        rectangle_at(&mut s, 10.0, [-1.0, -1.0], [1.0, 1.0]);
        run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [10, 0, -0.02], "body_name": "Post", "operation": "new"}));
        run(&mut s, "parameters.change", json!({"name": "w", "expression": format!("{} mm", 20.0 + dx)}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "dx {dx}: {:?}", s.model.results);
        near(volume(&mut s, "Post"), 4.0 * 10.02, &format!("the wall moved out by {dx}"));
    }
}

/// A plain To on the edge where a conical bore (r 2 to 6) meets the wall r = 6 stands for the cone, the face
/// there that can end the cut. A profile at r 7 to 9 that the cone never lies over is refused in words: it
/// ended silently on the part's flat top (z = 0), a face nobody picked.
#[test]
fn a_plain_to_on_an_edge_whose_face_the_profile_never_reaches_is_refused() {
    let mut s = Session::default();
    turned(&mut s, "Part", &[[0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [2.0, 0.0], [6.0, -4.0], [6.0, -8.0], [0.0, -8.0]]);
    rectangle_at(&mut s, 10.0, [7.0, -0.5], [9.0, 0.5]);
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "exact_regions": true, "to": [6, 0, -4], "body_name": "Tool"})).expect_err("refused");
    assert!(err.to_string().contains("does not lie over the whole profile"), "{err}");
}

/// The format step marks every saved extrude with a To, From or To2 pick `pick_clamped`, so a design saved
/// before the pick was kept exactly keeps its result; one with only a To2 pick was left unmarked.
#[test]
fn a_design_saved_before_exact_picks_marks_its_to2_extrude_too() {
    let s = posts_on_a_block();
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).expect("json");
    crate::format_test_util::saved_without(&mut saved, "extrude-exact-object-pick");
    for f in saved["features"].as_array_mut().into_iter().flatten() {
        if let Some(extent) = f["extent"].as_object_mut() {
            extent.remove("pick_clamped");
        }
    }
    let old = solidcraft_doc::Document::from_json(&saved.to_string()).expect("reads");
    let marks: Vec<(String, bool)> = old
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Extrude { extent, .. } => Some((f.name.clone(), extent.pick_clamped)),
            _ => None,
        })
        .collect();
    assert_eq!(marks.len(), 3, "{marks:?}");
    assert!(marks.iter().all(|(_, clamped)| *clamped), "{marks:?}");
}

/// A design saved before the pick was kept exactly (`pick_clamped`) keeps its body through a redefine with
/// the same parameters, as through an edit: the pick at z = -0.02 on the wall x = 10 of a block 20 x 20 x 20
/// was moved clear of the top edge by four thousandths of the block's size (its diagonal, sqrt 1200), so the
/// 2 x 2 post from z = 10 holds 4 * (10 + 4e-3 * sqrt 1200).
#[test]
fn a_redefine_with_the_same_parameters_keeps_an_old_designs_pick() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, -20], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    rectangle_at(&mut s, 10.0, [-1.0, -1.0], [1.0, 1.0]);
    let params = json!({"sketch": "P", "to": [10, 0, -0.02], "body_name": "Post", "operation": "new"});
    run(&mut s, "solid.extrude", params.clone());
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).expect("json");
    for f in saved["features"].as_array_mut().into_iter().flatten().filter(|f| f["type"] == "extrude") {
        f["extent"]["pick_clamped"] = json!(true);
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).expect("reads"));
    let want = 4.0 * (10.0 + 4e-3 * 1200f64.sqrt());
    near(volume(&mut old, "Post"), want, "the old reading");
    let post = old.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).map(|f| f.id).expect("the post");
    run(&mut old, "timeline.redefine", json!({"feature": post, "command": "solid.extrude", "params": params}));
    near(volume(&mut old, "Post"), want, "after the redefine");
    run(&mut old, "timeline.edit", json!({"feature": post, "set": {"extent.to_offset": "0"}}));
    near(volume(&mut old, "Post"), want, "after an edit");
}

/// The cone-and-wall part of the edge pick above, saved before an extended To pick on an edge took
/// the face that ends the cut and before face names (its `format_pending` without the change, every
/// extrude's `face_names` empty): it opens with the face the pick snapped to, so the post keeps the
/// body it was built with, ending at the pick's level z = -4: the 2 x 1 profile from z = 10,
/// 2 * 1 * (10 - -4).
#[test]
fn extend_to_face_on_an_edge_keeps_the_snapped_face_in_an_old_design() {
    let mut s = Session::default();
    turned(&mut s, "Part", &[[0.0, -10.0], [10.0, -10.0], [10.0, 0.0], [2.0, 0.0], [6.0, -4.0], [6.0, -8.0], [0.0, -8.0]]);
    rectangle_at(&mut s, 10.0, [3.0, -0.5], [5.0, 0.5]);
    let to = [6.0, 0.0, -4.0];
    run(&mut s, "solid.extrude", json!({"sketch": "P", "exact_regions": true, "to": to, "body_name": "Tool", "extend_to_face": true}));
    let mut json: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    // The file as a build before this change saved it: without the change, and without face names.
    crate::format_test_util::saved_without(&mut json, "extend-to-face-edge-picks");
    for f in json["features"].as_array_mut().unwrap() {
        if f["type"] == "extrude" {
            f["face_names"] = json!([]);
        }
    }
    let doc = solidcraft_doc::Document::from_json(&json.to_string()).unwrap();
    let mut old = Session::new(doc);
    near(volume(&mut old, "Tool"), 2.0 * 1.0 * (10.0 - to[2]), "old design");
}

/// Test shape: a revolved wall. Sketch on the plane through the origin with x along −Z and y along +Y,
/// so sketch (x, y) = (−z, r). The closed polyline (r, z) is
/// (15, −10), (17, −10), (17, 7), (13, 7), (13, 5), (6, 12), (6, 14), (3, 14), (3, 10), (5, 10),
/// (15, 0), back to (15, −10). That is a tube of r 15..17, short cylinders r 13 (z 5..7) and
/// r 6 (z 12..14), and two parallel 45° cones: the lower cone z = 15 − r and the exit cone
/// z = 18 − r for r 6..13. They are 3 mm apart in z, and for every r in (6, 13) that is the
/// whole solid. A cut from the plane z = −10, direction +z, To the exit cone with
/// `extend_to_face`, therefore removes 3 × the profile area when the profile stays in r ∈ [6, 13].
///
/// Sector ri..ro, 260°..280°, centre at the origin:
/// area = (ro² − ri²) / 2 × radians(20).
/// Wedge with vertex (0, −ri) and an arc of radius ro, half-angle s = radians(11.4) about 270°:
/// area = ro²/2 × (2s − sin(2s)) + ½ × (2 × ro × sin s) × (ro × cos s − ri)
/// (the segment beyond the chord, plus the triangle from the vertex to that chord).
/// One cut removes 3 × area. A circular pattern of count 4 over 360° places copies 90° apart;
/// these profiles are at most 22.8° wide, so the copies do not overlap and remove 12 × area.
///
/// The constants are those volumes, one cut and four. Compared with an absolute tolerance of
/// 1e-4 mm³ (not a relative one). A profile that reaches both rims of the exit cone (r 6 and
/// r 13) splits that face when the To pick lies in the seed footprint; the pattern must still
/// build, each copy ending on that same cone turned with the copy.
const SECTOR_6_13_ONE: f64 = 69.638637155;
const SECTOR_6_13_FOUR: f64 = 278.554548618;
const SECTOR_7_12_ONE: f64 = 49.741883682;
const SECTOR_7_12_FOUR: f64 = 198.967534727;
const WEDGE_6_13_ONE: f64 = 54.624722458;
const WEDGE_6_13_FOUR: f64 = 218.498889832;
const WEDGE_7_13_ONE: f64 = 46.916086183;
const WEDGE_7_13_FOUR: f64 = 187.664344733;
const WEDGE_6_12_ONE: f64 = 43.25998948;
const WEDGE_6_12_FOUR: f64 = 173.039957921;
const REMOVED_TOL_MM3: f64 = 1e-4;

fn revolved_wall() -> (Session, f64) {
    let mut s = Session::default();
    run(
        &mut s,
        "sketch.create",
        json!({"plane": {"origin": [0.0, 0.0, 0.0], "x_dir": [0.0, 0.0, -1.0], "y_dir": [0.0, 1.0, 0.0]}, "name": "Section"}),
    );
    // Sketch (x, y) = (−z, r), in the (r, z) order above. `closed` draws the last edge.
    run(
        &mut s,
        "sketch.line",
        json!({
            "points": [[10.0, 15.0], [10.0, 17.0], [-7.0, 17.0], [-7.0, 13.0], [-5.0, 13.0], [-12.0, 6.0], [-14.0, 6.0], [-14.0, 3.0], [-10.0, 3.0], [-10.0, 5.0], [0.0, 15.0]],
            "closed": true,
            "infer": false
        }),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Section", "axis": "Z", "angle": "360 deg", "operation": "new", "name": "b", "body_name": "b"}));
    let before = volume_of(&mut s, "b");
    assert!(before.is_finite() && before > 0.0, "revolved wall volume {before}");
    (s, before)
}

fn polar(r: f64, deg: f64) -> Value {
    let t = deg.to_radians();
    json!([r * t.det_cos(), r * t.det_sin()])
}

fn open_window(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": {"origin": [0.0, 0.0, -10.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}, "name": "Window"}));
}

/// Annular sector ri..ro from 260° to 280°.
fn sector_window(s: &mut Session, ri: f64, ro: f64) {
    open_window(s);
    let outer_lo = polar(ro, 260.0);
    let outer_hi = polar(ro, 280.0);
    let inner_hi = polar(ri, 280.0);
    let inner_lo = polar(ri, 260.0);
    run(s, "sketch.arc.center_point", json!({"center": [0.0, 0.0], "start": outer_lo, "end": outer_hi}));
    run(s, "sketch.line", json!({"points": [outer_hi, inner_hi], "infer": false}));
    run(s, "sketch.arc.center_point", json!({"center": [0.0, 0.0], "start": inner_hi, "end": inner_lo, "clockwise": true}));
    run(s, "sketch.line", json!({"points": [inner_lo, outer_lo], "infer": false}));
    run(s, "sketch.finish", json!({}));
}

/// Wedge: vertex (0, −ri), then the arc of radius ro spanning ±11.4° about 270°.
fn wedge_window(s: &mut Session, ri: f64, ro: f64) {
    open_window(s);
    let vertex = json!([0.0, -ri]);
    let start = polar(ro, 270.0 - 11.4);
    let end = polar(ro, 270.0 + 11.4);
    run(s, "sketch.line", json!({"points": [vertex, start], "infer": false}));
    run(s, "sketch.arc.center_point", json!({"center": [0.0, 0.0], "start": start, "end": end}));
    run(s, "sketch.line", json!({"points": [end, vertex], "infer": false}));
    run(s, "sketch.finish", json!({}));
}

fn cut_to_exit(s: &mut Session, to: [f64; 3]) {
    run(
        s,
        "solid.extrude",
        json!({
            "sketch": "Window",
            "operation": "cut",
            "direction": "positive",
            "to": to,
            "extend_to_face": true,
            "targets": ["b"],
            "name": "Cut"
        }),
    );
}

fn assert_removed(before: f64, left: f64, want: f64) {
    let removed = before - left;
    assert!(
        (removed - want).abs() < REMOVED_TOL_MM3,
        "removed {removed} mm³ from {before} (left {left}), want {want}; absolute tolerance {REMOVED_TOL_MM3} mm³"
    );
}

/// r = 10, z = 8 lies on the exit cone z = 18 − r. 270° is inside the sector; 300°, 315° and 0° are not.
fn exit_pick(deg: u16) -> [f64; 3] {
    match deg {
        0 => [10.0, 0.0, 8.0],
        270 => [0.0, -10.0, 8.0],
        300 => [5.0, -5.0 * 3f64.sqrt(), 8.0],
        315 => [5.0 * 2f64.sqrt(), -5.0 * 2f64.sqrt(), 8.0],
        _ => panic!("no exit pick at {deg}°"),
    }
}

fn removed_by_window(draw: impl FnOnce(&mut Session), to: [f64; 3], pattern: bool, want: f64) {
    let (mut s, before) = revolved_wall();
    draw(&mut s);
    cut_to_exit(&mut s, to);
    if pattern {
        s.execute("solid.pattern.circular", &json!({"features": ["Cut"], "axis": "Z", "count": 4, "angle": "360 deg", "name": "Pat"}))
            .unwrap_or_else(|e| panic!("the pattern must build: {e}"));
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_removed(before, volume_of(&mut s, "b"), want);
}

/// One full-width sector (r 6..13, 260°..280°) To the exit cone, picked inside the footprint.
#[test]
fn a_full_width_sector_cut_to_the_exit_cone_removes_the_wall() {
    removed_by_window(|s| sector_window(s, 6.0, 13.0), exit_pick(270), false, SECTOR_6_13_ONE);
}

/// Patterning that cut must build. The seed covers the exit cone's whole width and the To
/// pick is inside the footprint, which splits the face; each copy still ends on that cone.
#[test]
fn a_full_width_sector_cut_patterned_from_a_pick_inside_it_removes_four_walls() {
    removed_by_window(|s| sector_window(s, 6.0, 13.0), exit_pick(270), true, SECTOR_6_13_FOUR);
}

/// The same sector kept inside the exit cone (r 7..12) does not split it.
#[test]
fn an_inset_sector_cut_to_the_exit_cone_removes_the_wall() {
    removed_by_window(|s| sector_window(s, 7.0, 12.0), exit_pick(270), false, SECTOR_7_12_ONE);
}

/// A circular pattern of the inset sector removes four times the one cut.
#[test]
fn an_inset_sector_cut_patterned_removes_four_walls() {
    removed_by_window(|s| sector_window(s, 7.0, 12.0), exit_pick(270), true, SECTOR_7_12_FOUR);
}

/// One full-width wedge (vertex r 6, arc r 13) To the exit cone.
#[test]
fn a_full_width_wedge_cut_to_the_exit_cone_removes_the_wall() {
    removed_by_window(|s| wedge_window(s, 6.0, 13.0), exit_pick(270), false, WEDGE_6_13_ONE);
}

/// Patterning the full-width wedge must build, removing four times the one cut.
#[test]
fn a_full_width_wedge_cut_patterned_removes_four_walls() {
    removed_by_window(|s| wedge_window(s, 6.0, 13.0), exit_pick(270), true, WEDGE_6_13_FOUR);
}

/// A wedge that stops short of the inner rim (vertex r 7, arc r 13).
#[test]
fn a_wedge_short_of_the_inner_rim_cut_removes_the_wall() {
    removed_by_window(|s| wedge_window(s, 7.0, 13.0), exit_pick(270), false, WEDGE_7_13_ONE);
}

/// A circular pattern of the wedge that misses the inner rim.
#[test]
fn a_wedge_short_of_the_inner_rim_cut_patterned_removes_four_walls() {
    removed_by_window(|s| wedge_window(s, 7.0, 13.0), exit_pick(270), true, WEDGE_7_13_FOUR);
}

/// A wedge that stops short of the outer rim (vertex r 6, arc r 12).
#[test]
fn a_wedge_short_of_the_outer_rim_cut_removes_the_wall() {
    removed_by_window(|s| wedge_window(s, 6.0, 12.0), exit_pick(270), false, WEDGE_6_12_ONE);
}

/// A circular pattern of the wedge that misses the outer rim.
#[test]
fn a_wedge_short_of_the_outer_rim_cut_patterned_removes_four_walls() {
    removed_by_window(|s| wedge_window(s, 6.0, 12.0), exit_pick(270), true, WEDGE_6_12_FOUR);
}

/// The full-width sector, To pick at 300° (r 10, z 8), outside the seed. The pattern already builds.
#[test]
fn a_full_width_sector_cut_patterned_from_a_pick_at_300_degrees_removes_four_walls() {
    removed_by_window(|s| sector_window(s, 6.0, 13.0), exit_pick(300), true, SECTOR_6_13_FOUR);
}

/// The same sector with the To pick at 315°.
#[test]
fn a_full_width_sector_cut_patterned_from_a_pick_at_315_degrees_removes_four_walls() {
    removed_by_window(|s| sector_window(s, 6.0, 13.0), exit_pick(315), true, SECTOR_6_13_FOUR);
}

/// The same sector with the To pick at 0°.
#[test]
fn a_full_width_sector_cut_patterned_from_a_pick_at_0_degrees_removes_four_walls() {
    removed_by_window(|s| sector_window(s, 6.0, 13.0), exit_pick(0), true, SECTOR_6_13_FOUR);
}

/// A To pick on the exit cone z = 18 − r at radius `r`, 270°, inside the seed footprint.
fn cone_pick(r: f64) -> [f64; 3] {
    [0.0, -r, 18.0 - r]
}

/// The pattern builds for a pick anywhere on the split cone face, near either rim too.
/// Every pick names the same face, so the removed volume is the closed form for the revolved wall above: four
/// non-overlapping copies of 3 × area, 278.554548618 mm³.
#[test]
fn a_pattern_builds_for_a_to_pick_anywhere_on_the_split_face() {
    let mut failed = Vec::new();
    for r in [6.0, 6.0001, 6.5, 7.0, 8.0, 10.0, 12.0, 12.5, 12.99, 12.999] {
        let built = std::panic::catch_unwind(|| removed_by_window(|s| sector_window(s, 6.0, 13.0), cone_pick(r), true, SECTOR_6_13_FOUR));
        if built.is_err() {
            failed.push(r);
        }
    }
    assert!(failed.is_empty(), "the pattern must build, with the closed-form removal, for a pick at r = {failed:?}");
}

/// Save, open through the file path, then edit the pattern count. Three copies remove
/// 3 × 69.638637155 = 208.915911465 mm³.
#[test]
fn a_pattern_count_can_be_edited_after_the_design_is_reopened() {
    let (mut s, before) = revolved_wall();
    sector_window(&mut s, 6.0, 13.0);
    cut_to_exit(&mut s, exit_pick(270));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Cut"], "axis": "Z", "count": 4, "angle": "360 deg", "name": "Pat"}));
    let path = std::env::temp_dir().join(format!("sc_pattern_reopen_{}.scd", std::process::id()));
    run(&mut s, "file.save", json!({"path": path.to_string_lossy()}));
    let mut o = Session::default();
    run(&mut o, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_removed(before, volume_of(&mut o, "b"), SECTOR_6_13_FOUR);
    run(&mut o, "timeline.edit", json!({"feature": "Pat", "set": {"pattern.count": "3"}}));
    assert_removed(before, volume_of(&mut o, "b"), 3.0 * SECTOR_6_13_ONE);
    run(&mut o, "timeline.edit", json!({"feature": "Pat", "set": {"pattern.count": "4"}}));
    assert_removed(before, volume_of(&mut o, "b"), SECTOR_6_13_FOUR);
    let _ = std::fs::remove_file(&path);
}

/// Both halves of a split keep the cut face under one name, so a To pick on it is on two bodies.
/// The two faces lie on one plane, so the extrude ends there whichever half it reads: a circle
/// of radius 3 sketched 15 mm away builds a 15 mm cylinder (#31138). It was refused, saying the
/// face "no longer exists as it was picked", though it was picked a moment before.
#[test]
fn extrude_to_the_cut_face_of_a_split_ends_on_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S1", "offset": -5}));
    run(&mut s, "sketch.circle.center", json!({"center": [17, 5], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S1", "to": [10, 17, 5], "operation": "new", "body_name": "Pin"}));
    let volume = volume_of(&mut s, "Pin");
    let expected = PI * 9.0 * 15.0;
    assert!((volume - expected).abs() < 1e-3 * expected, "volume {volume}, expected {expected}");
}

/// The extrude still ends on the cut face when a body made before the split later gets a face
/// through the same point: a block whose top is raised from z = 4 to z = 5 under the To point.
/// The build looked the end up again as the nearest face over all bodies, and at a tie the
/// earlier body won, so the block's top, a face along the extrusion, could become the end.
#[test]
fn extrude_to_the_cut_face_of_a_split_keeps_it_when_another_body_reaches_the_point() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "stop_height", "expression": "4 mm"}));
    run(&mut s, "solid.box", json!({"corner": [8, 15, 0], "length": 4, "width": 4, "height": "stop_height", "body_name": "Stop"}));
    run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new", "body_name": "Block"}));
    run(&mut s, "solid.split_body", json!({"body": "Block", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S1", "offset": -5}));
    run(&mut s, "sketch.circle.center", json!({"center": [17, 5], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S1", "to": [10, 17, 5], "operation": "new", "body_name": "Pin"}));
    run(&mut s, "parameters.change", json!({"name": "stop_height", "expression": "5 mm"}));
    let volume = volume_of(&mut s, "Pin");
    let expected = PI * 9.0 * 15.0;
    assert!((volume - expected).abs() < 1e-3 * expected, "volume {volume}, expected {expected}");
}

/// A revolve To the cut face of a split turns to the picked point, as it does to a construction
/// point there: a ring section (radius 20 to 25, 5 high) about Z to [10, 10, 5] on the cut face
/// x = 10 turns 45° one way or 315° the other. It was refused, saying the face "no longer exists
/// as it was picked", because both halves keep the cut face's name (#31138).
#[test]
fn revolve_to_the_cut_face_of_a_split_turns_to_it() {
    let ring = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(s, "sketch.line", json!({"points": [[20, 0], [25, 0], [25, 5], [20, 5]], "closed": true}));
        run(s, "sketch.finish", json!({}));
    };
    let mut point = Session::default();
    ring(&mut point);
    run(&mut point, "construct.point.vertex", json!({"point": {"point": [10, 10, 5]}, "name": "Stop"}));
    run(&mut point, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": {"construct_point": "Stop"}, "body_name": "Arc"}));
    let expected = volume_of(&mut point, "Arc");
    let turned = |degrees: f64| PI * (625.0 - 400.0) * 5.0 * degrees / 360.0;
    assert!([45.0, 315.0].iter().any(|d| (expected - turned(*d)).abs() < 1e-3 * expected), "to the point: {expected}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    ring(&mut s);
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "to": [10, 10, 5], "operation": "new", "body_name": "Arc"}));
    let volume = volume_of(&mut s, "Arc");
    assert!((volume - expected).abs() < 1e-3 * expected, "volume {volume}, expected {expected}");
}

/// Three 1 × 0.5 × 0.2 mm pads have volume 0.3 mm³, whether named together or apart.
#[test]
fn new_profile_one_body_keeps_all_terminals_through_history_and_reload() {
    for together in [false, true] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pads"}));
        for x in [0.0, 2.0, 4.0] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 1.0, 0.5]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"distance": 0.2, "operation": "new", "body_name": "Terminals"});
        if together {
            params["touching"] = json!("one_body");
        }
        run(&mut s, "solid.extrude", params);
        let check = |s: &Session| {
            let bodies = &s.model.state().bodies;
            assert_eq!(bodies.len(), if together { 1 } else { 3 });
            assert_eq!(bodies[0].name, "Terminals");
            assert!(bodies.iter().all(|b| b.is_closed()));
            let volume: f64 = bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
            assert!((volume - 0.3).abs() < 1e-9, "{volume}");
            if together {
                assert_eq!(bodies[0].body.lumps().unwrap().len(), 3);
            } else {
                assert_eq!(bodies[1].name, "Terminals (2)");
                assert_eq!(bodies[2].name, "Terminals (3)");
            }
        };
        check(&s);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.state().bodies.is_empty());
        run(&mut s, "edit.redo", json!({}));
        check(&s);
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        check(&Session::new(doc));
        run(&mut s, "appearance.assign", json!({"bodies": ["Terminals"], "color": "#c0c0c0"}));
        check(&s);
        if together {
            let terminals = &s.model.state().bodies[0];
            for face in 0..terminals.body.face_count() {
                assert_eq!(s.doc.model_face_look(terminals, face).unwrap().hex(), "#c0c0c0");
            }
        }
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        check(&reopened);
        assert_eq!(reopened.doc.appearances, s.doc.appearances);
    }
}

/// Two 1 × 0.5 × 0.2 mm pads made as one body are copied as one body each time, 0.2 mm³, named
/// after the source, by a rectangular pattern whose copies stay apart. Named apart, each pad is
/// copied as a body of its own.
#[test]
fn a_pattern_copies_a_new_one_body_feature_as_one_body_each() {
    for (touching, pieces) in [("one_body", 2), ("separate", 1)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pads"}));
        for x in [0.0, 2.0] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 1.0, 0.5]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 0.2, "operation": "new", "body_name": "Pad", "name": "Pads up", "touching": touching}));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Pads up"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 5, "join": false}));
        let check = |s: &Session| {
            let bodies = &s.model.state().bodies;
            assert_eq!(bodies.len(), 3 * 2 / pieces, "{touching}");
            for b in bodies {
                assert!(b.name.starts_with("Pad"), "{touching}: {}", b.name);
                assert_eq!(b.body.lumps().unwrap().len(), pieces, "{touching}: {}", b.name);
                let volume = solidcraft_kernel::measure(&b.body).unwrap().volume;
                assert!((volume - 0.1 * pieces as f64).abs() < 1e-9, "{touching}: {} is {volume}", b.name);
            }
        };
        check(&s);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    }
}

/// #34092: a barrel turned from an arc of radius 50 through (20, 0), its centre 30 past the axis,
/// whose side is now read as the lemon of a torus (ring radius -30, tube radius 50), and a block
/// beyond it, 40 to 50 along X. A Ø6 post extruded along X From Object on the barrel's widest
/// point, (20, 0, 0), To Next starts at the level the side meets the profile's middle, x = 20, as
/// it did when the side had no analytic surface, and runs on to the block: 20 long, π·3²·20 =
/// 565.487 mm³, what main builds. It is not refused as a From Object on a curved face.
#[test]
fn extrude_to_next_from_a_turned_barrels_side_starts_at_its_level() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -15], [17.69696, -15]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [17.69696, -15], "through": [20, 0], "end": [17.69696, 15]}));
    run(&mut s, "sketch.line", json!({"points": [[17.69696, 15], [0, 15], [0, -15]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": "Barrel"}));
    run(&mut s, "solid.box", json!({"corner": [40, -10, -10], "length": 10, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Pin"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pin", "from": [20, 0, 0], "to_next": true, "operation": "new", "body_name": "Post"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let post = body(&mut s, "Post");
    let volume = post["volume_mm3"].as_f64().unwrap();
    let want = PI * 9.0 * 20.0;
    assert!((volume - want).abs() < 1e-3 * want, "volume {volume}, want {want}: {post}");
    let (lo, hi) = (post["bbox"]["min"][0].as_f64().unwrap(), post["bbox"]["max"][0].as_f64().unwrap());
    assert!((lo - 20.0).abs() < 1e-3 && (hi - 40.0).abs() < 1e-3, "{lo}..{hi}: {post}");
    // A distance extrude From Object there starts at the same level, as on main, with no warning
    // that a curved face's start was kept at its level: the side was not analytic then.
    run(&mut s, "solid.extrude", json!({"sketch": "Pin", "from": [20, 0, 0], "distance": 5, "operation": "new", "body_name": "Stub"}));
    let warning = s.model.results.last().and_then(|r| r.warning.as_deref()).unwrap_or_default();
    assert!(!warning.contains("From Object starts"), "{warning}");
    let stub = body(&mut s, "Stub");
    let (volume, want) = (stub["volume_mm3"].as_f64().unwrap(), PI * 9.0 * 5.0);
    assert!((volume - want).abs() < 1e-3 * want, "volume {volume}, want {want}: {stub}");
    let (lo, hi) = (stub["bbox"]["min"][0].as_f64().unwrap(), stub["bbox"]["max"][0].as_f64().unwrap());
    assert!((lo - 20.0).abs() < 1e-3 && (hi - 25.0).abs() < 1e-3, "{lo}..{hi}: {stub}");
}

/// A plate 40 x 60 x 5 under XY called Plate, and a 10 x 10 square from (10, 20) on XY called S.
/// Its extrudes lean along (0, 3, 4): a length of 5 along that line goes 3 over and 4 up.
fn plate_and_square() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, -5], "length": 40, "width": 60, "height": 5, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 20], "p1": [20, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The volume of `name`, and its box in Y and in Z.
fn leaning(s: &mut Session, name: &str) -> [f64; 5] {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let solid = &state.body(name).unwrap().body;
    assert!(solid.validity().is_empty(), "{:?}", solid.validity());
    drop(state);
    let b = body(s, name);
    let at = |end: &str, axis: usize| b["bbox"][end][axis].as_f64().unwrap();
    [b["volume_mm3"].as_f64().unwrap(), at("min", 1), at("max", 1), at("min", 2), at("max", 2)]
}

fn leans_to(got: [f64; 5], want: [f64; 5]) -> bool {
    got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// #3764: the sides run along the line and both ends stay level. The distance is a length along
/// the line, so 10 rises 8, and the volume is the square's 100 mm² times the rise.
#[test]
fn an_extrude_along_a_direction_measures_its_distance_along_it() {
    for (params, want) in [
        (json!({"distance": 10}), [800.0, 20.0, 36.0, 0.0, 8.0]),
        (json!({"distance": 10, "direction": "negative"}), [800.0, 14.0, 30.0, -8.0, 0.0]),
        (json!({"distance": 10, "direction": "symmetric"}), [800.0, 17.0, 33.0, -4.0, 4.0]),
        (json!({"distance": 10, "distance2": 5}), [1200.0, 17.0, 36.0, -4.0, 8.0]),
    ] {
        // Which way the line points does not matter: `direction` says the side.
        for along in [json!([0, 3, 4]), json!([0, -0.6, -0.8])] {
            let mut p = params.clone();
            p["along"] = along;
            p["operation"] = json!("new");
            p["body_name"] = json!("Post");
            let mut s = plate_and_square();
            run(&mut s, "solid.extrude", p.clone());
            let got = leaning(&mut s, "Post");
            assert!(leans_to(got, want), "{p}: {got:?}, want {want:?}");
            let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert!(leans_to(leaning(&mut opened, "Post"), want), "{p}, opened again");
        }
    }
}

/// Through all and to an object say where the extrude ends, which a leaning one does at the same
/// level: the hole takes 100 mm² times the plate's 5 mm, and leaves it 3.75 mm further along Y.
#[test]
fn an_extrude_along_a_direction_ends_at_the_level_it_is_given() {
    let mut s = plate_and_square();
    run(&mut s, "solid.extrude", json!({"through_all": true, "direction": "negative", "along": [0, 3, 4], "operation": "cut"}));
    assert!(leans_to(leaning(&mut s, "Plate"), [11500.0, 0.0, 60.0, -5.0, 0.0]));
    let state = s.model.state();
    let plate = &state.body("Plate").unwrap().body;
    let class = |y: f64, z: f64| plate.classify_point(cad_values::Vec3::new(15.0, y, z)).unwrap();
    for (z, from) in [(-0.1, 20.0 - 0.075), (-4.9, 20.0 - 3.675)] {
        assert_eq!(class(from + 0.01, z), solidcraft_kernel::PointClass::Outside, "{z}");
        assert_eq!(class(from - 0.01, z), solidcraft_kernel::PointClass::Inside, "{z}");
        assert_eq!(class(from + 9.99, z), solidcraft_kernel::PointClass::Outside, "{z}");
        assert_eq!(class(from + 10.01, z), solidcraft_kernel::PointClass::Inside, "{z}");
    }
    drop(state);

    let mut s = plate_and_square();
    run(&mut s, "solid.extrude", json!({"to": [0, 0, 8], "along": [0, 3, 4], "operation": "new", "body_name": "Post"}));
    let got = leaning(&mut s, "Post");
    assert!(leans_to(got, [800.0, 20.0, 36.0, 0.0, 8.0]), "{got:?}");
}

/// The line can be an axis, a sketch line or a straight edge, and the extrude follows it. An
/// edge's reference is lost, not moved to its neighbour, when the edge goes.
#[test]
fn an_extrude_along_a_picked_line_follows_it() {
    let axis = |y: f64| json!({"name": "Lean", "a": {"point": [0, 0, 0]}, "b": {"point": [0, y, 4]}});
    let mut s = plate_and_square();
    run(&mut s, "construct.axis.two_points", axis(3.0));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "along": {"axis": "Lean"}, "operation": "new", "body_name": "Post"}));
    assert!(leans_to(leaning(&mut s, "Post"), [800.0, 20.0, 36.0, 0.0, 8.0]));
    let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut s, "timeline.redefine", json!({"feature": "Lean", "command": "construct.axis.two_points", "params": axis(-3.0)}));
    let got = leaning(&mut s, "Post");
    assert!(leans_to(got, [800.0, 14.0, 30.0, 0.0, 8.0]), "{got:?}");

    // A line in a sketch on YZ: its x runs along Y and its y along Z.
    let mut s = plate_and_square();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Side"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [3, 4]], "ids": ["lean"]}));
    run(&mut s, "sketch.finish", json!({}));
    let along = json!({"sketch": "Side", "curve": "lean"});
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "along": along, "operation": "new", "body_name": "Post"}));
    assert!(leans_to(leaning(&mut s, "Post"), [800.0, 20.0, 36.0, 0.0, 8.0]));

    // An edge of a wedge that rises 4 over 3: the slope of its side at x = 0.
    let mut s = plate_and_square();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Side"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [43, 4], [43, 0], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Side", "distance": 5, "operation": "new", "body_name": "Wedge"}));
    let along = json!({"edge": [0, 41.5, 2]});
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "along": along, "operation": "new", "body_name": "Post"}));
    assert!(leans_to(leaning(&mut s, "Post"), [800.0, 20.0, 36.0, 0.0, 8.0]));
}

/// A direction in or near the sketch plane, and the options it is not built with yet, are refused
/// with a reason and leave the design as it was.
#[test]
fn an_extrude_along_a_direction_says_what_it_can_not_do() {
    for (params, reason) in [
        (json!({"distance": 10, "along": [1, 0, 0]}), "along the sketch plane"),
        (json!({"distance": 10, "along": [0, 20, 1]}), "within 5"),
        (json!({"distance": 10, "along": [0, 0, 0]}), "nonzero"),
        (json!({"distance": 10, "along": [0, 3, 4], "taper": "5 deg"}), "taper"),
        (json!({"distance": 10, "along": [0, 3, 4], "start_offset": 2}), "start offset"),
        (json!({"distance": 10, "along": [0, 3, 4], "from": [0, 0, 3]}), "From Object"),
        (json!({"to_next": true, "along": [0, 3, 4]}), "To Next"),
        (json!({"to": [0, 0, 8], "distance2": 5, "along": [0, 3, 4]}), "one side by a distance"),
    ] {
        let mut s = plate_and_square();
        let mut p = params.clone();
        p["operation"] = json!("new");
        let before = s.doc.to_json();
        let error = s.execute("solid.extrude", &p).unwrap_err().to_string();
        assert!(error.contains(reason), "{params}: {error}");
        assert_eq!(s.doc.to_json(), before, "{params}");
    }
    // Zeroes for them ask for nothing, as without a direction.
    let mut s = plate_and_square();
    let p = json!({"distance": 10, "along": [0, 3, 4], "taper": "0 deg", "start_offset": 0, "operation": "new", "body_name": "Post"});
    run(&mut s, "solid.extrude", p);
    assert!(leans_to(leaning(&mut s, "Post"), [800.0, 20.0, 36.0, 0.0, 8.0]));
}

/// Straight up the line is what an extrude is without one, to the last digit.
#[test]
fn an_extrude_along_the_sketch_normal_is_the_plain_one() {
    let made = |along: Option<Value>| {
        let mut s = plate_and_square();
        let mut p = json!({"distance": 7, "operation": "join"});
        if let Some(along) = along {
            p["along"] = along;
        }
        run(&mut s, "solid.extrude", p);
        leaning(&mut s, "Plate")
    };
    let plain = made(None);
    assert!(leans_to(plain, [12700.0, 0.0, 60.0, -5.0, 7.0]));
    assert!(leans_to(made(Some(json!([0, 0, 2]))), plain));
}

/// Redefining keeps the line when it is given, takes it off when it is not, and a face of the
/// leaning post is found again by its name when the distance changes.
#[test]
fn an_extrude_along_a_direction_is_edited_and_its_faces_keep_their_names() {
    let mut s = plate_and_square();
    let p = |distance: f64| json!({"sketch": "S", "distance": distance, "along": [0, 3, 4], "operation": "join"});
    let made = run(&mut s, "solid.extrude", p(10.0));
    let feature = made["feature"].clone();
    // The top edge at y = 36 is 10 long; its faces meet at the lean's angle, so the chamfer of
    // two equal setbacks d takes d² · sin / 2 · 10 with sin = 0.8 for the 126.87° or 53.13° edge.
    run(&mut s, "solid.chamfer", json!({"edges": [[15, 36, 8]], "distance": 1}));
    assert!((leaning(&mut s, "Plate")[0] - (12800.0 - 4.0)).abs() < 1e-6);
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "solid.extrude", "params": p(15.0)}));
    let got = leaning(&mut s, "Plate");
    assert!((got[0] - (13200.0 - 4.0)).abs() < 1e-6 && (got[4] - 12.0).abs() < 1e-6, "{got:?}");
    let plain = json!({"sketch": "S", "distance": 10, "operation": "join"});
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "solid.extrude", "params": plain}));
    assert!((leaning(&mut s, "Plate")[0] - (13000.0 - 5.0)).abs() < 1e-6);
}

/// A thin wall 2 wide along a 20 line leans as a region does: 40 mm² times the rise of 8.
#[test]
fn a_thin_extrude_along_a_direction_leans() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"thin": true, "curves": ["l"], "thickness": 2, "distance": 10, "along": [0, 3, 4], "operation": "new", "body_name": "Wall"}),
    );
    let got = leaning(&mut s, "Wall");
    assert!(leans_to(got, [320.0, -1.0, 7.0, 0.0, 8.0]), "{got:?}");
}

/// Copies: a pattern repeats the lean and a mirror turns it round, also when the edge the seed
/// leans along was taken by the seed's own join.
#[test]
fn copies_of_an_extrude_along_a_direction_lean_with_it() {
    let mut s = plate_and_square();
    // A sliver of a wedge inside the post, whose edge at x = 12 rises 4 over 3 from y = 22.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [12, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Side"}));
    run(&mut s, "sketch.line", json!({"points": [[22, 0], [25, 4], [25, 0], [22, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Side", "distance": 1, "operation": "join"}));
    let along = json!({"edge": [12, 23.5, 2]});
    run(&mut s, "solid.extrude", json!({"name": "Post", "sketch": "S", "distance": 10, "along": along, "operation": "join"}));
    assert!((leaning(&mut s, "Plate")[0] - 12800.0).abs() < 1e-6);
    let mut patterned = s.scratch();
    run(&mut patterned, "solid.pattern.rectangular", json!({"features": ["Post"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15}));
    let got = leaning(&mut patterned, "Plate");
    assert!(leans_to(got, [13600.0, 0.0, 60.0, -5.0, 8.0]), "{got:?}");
    // Mirrored in y = 15 the copy stands on 0..10 and leans to -6, 6 past the plate's edge.
    run(&mut s, "solid.mirror", json!({"features": ["Post"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}}));
    let got = leaning(&mut s, "Plate");
    assert!(leans_to(got, [13600.0, -6.0, 60.0, -5.0, 8.0]), "{got:?}");
}

/// In a component that was turned a quarter about Z and moved, `along` is given in the design's
/// directions and the extrude leans that way, also after an edit there.
#[test]
fn an_extrude_along_a_direction_in_a_placed_component_leans_in_the_world() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let turn = json!({"occurrence": part["occurrence"], "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"});
    run(&mut s, "occurrence.move", turn);
    let p = |distance: f64| json!({"sketch": "S", "distance": distance, "along": [0, 3, 4], "operation": "new", "body_name": "Post"});
    let made = run(&mut s, "solid.extrude", p(10.0));
    let world = |s: &mut Session| {
        let got = leaning(s, "Post");
        [got[0], got[2] - got[1], got[4] - got[3]]
    };
    let close = |got: [f64; 3], want: [f64; 3]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    // 10 of square and 6 of lean along the design's Y.
    let got = world(&mut s);
    assert!(close(got, [800.0, 16.0, 8.0]), "{got:?}");
    run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.extrude", "params": p(5.0)}));
    let got = world(&mut s);
    assert!(close(got, [400.0, 13.0, 4.0]), "{got:?}");
}

/// With the operation left to it, the extrude looks along its line: straight up from the square there is
/// nothing, while along (0, 3, 4) stands a block, which a cut then takes from.
#[test]
fn an_extrude_along_a_direction_chooses_its_operation_there() {
    for along in [None, Some(json!([0, 3, 4]))] {
        let mut s = Session::default();
        // Half way along, the middle of the leaning square is at (15, 34, 12), in the shelf.
        run(&mut s, "solid.box", json!({"corner": [0, 31, 7], "length": 40, "width": 20, "height": 10, "body_name": "Shelf"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 20], "p1": [20, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"distance": 30, "operation": "auto"});
        if let Some(along) = &along {
            p["along"] = along.clone();
        }
        run(&mut s, "solid.extrude", p);
        let cut =
            matches!(&s.doc.features.last().unwrap().kind, solidcraft_doc::FeatureKind::Extrude { operation: solidcraft_doc::Operation::Cut, .. });
        assert_eq!(cut, along.is_some(), "{along:?}");
    }
}

/// The same in a component turned a quarter about Z, along a sketch line of the design: the line
/// (0, 3, 4) runs along (3, 0, 4) as the component has it, and the block stands there.
#[test]
fn an_extrude_along_a_line_of_the_design_chooses_its_operation_in_a_turned_component() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Guide"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 40]], "ids": ["l"]}));
    run(&mut s, "sketch.finish", json!({}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"corner": [11, 0, 8], "length": 10, "width": 10, "height": 8, "body_name": "Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "operation": "auto", "along": {"sketch": "Guide", "curve": "l"}}));
    let cut = matches!(&s.doc.features.last().unwrap().kind, solidcraft_doc::FeatureKind::Extrude { operation: solidcraft_doc::Operation::Cut, .. });
    assert!(cut);
}

/// Along the sketch's own normal a cut through a sheet made from surfaces, and one that stops in
/// it, are the plain extrude's: such a sheet refuses only walls that lean. A plate 60 by 40 and
/// 2 thick, with a hole of radius 5 through it or 1 deep.
#[test]
fn a_cut_along_the_sketch_normal_goes_into_a_sheet_made_from_surfaces() {
    let plate = |distance: f64, along: Option<Value>| {
        let mut s = Session::default();
        let rule = json!({"name": "T2", "thickness": "2", "gap": "1", "bend_radius": "3", "k_factor": 0.44, "relief_width": "3",
            "relief_depth": "2", "corner_relief": "6", "active": true});
        run(&mut s, "sheet.manage_rules", rule);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Edge"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0]], "ids": ["l"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Edge", "curves": ["l"], "distance": 40, "body_name": "Plate"}));
        run(&mut s, "sheet.convert", json!({"body": "Plate"}));
        let b = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
        let (top, y) = (b["max"][2].as_f64().unwrap(), (b["max"][1].as_f64().unwrap() + b["min"][1].as_f64().unwrap()) / 2.0);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, top], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [30, y], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Hole", "distance": -distance, "operation": "cut"});
        if let Some(along) = along {
            p["along"] = along;
        }
        s.execute("solid.extrude", &p).map(|_| run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap())
    };
    let hole = 25.0 * std::f64::consts::PI;
    for (distance, taken) in [(5.0, 2.0 * hole), (1.0, hole)] {
        for along in [None, Some(json!([0, 0, 1])), Some(json!([0, 0, -2]))] {
            let got = plate(distance, along.clone()).unwrap_or_else(|e| panic!("{distance}, {along:?}: {e}"));
            assert!((got - (4800.0 - taken)).abs() < 1e-6, "{distance}, {along:?}: {got}");
        }
    }
    assert!(plate(5.0, Some(json!([0, 3, 4]))).is_err());
}

/// The model saved with a design says that it leans; one saved without, by a version that does
/// not know the direction, is rebuilt instead of kept.
#[test]
fn an_extrude_along_a_direction_is_rebuilt_from_an_older_saved_model() {
    let post = |along: Option<Value>| {
        let mut s = plate_and_square();
        let mut p = json!({"name": "Post", "distance": 10, "operation": "join"});
        if let Some(along) = along {
            p["along"] = along;
        }
        run(&mut s, "solid.extrude", p);
        s
    };
    let mut s = post(Some(json!([0, 3, 4])));
    assert_eq!(s.model.saved(&s.doc).unwrap().records["extrude_along_records"], 1);
    let older = post(None);
    let fallback = older.model.saved(&older.doc).unwrap();
    assert!(fallback.supports_wall_directions(&older.doc));
    assert!(!fallback.supports_wall_directions(&s.doc));
    assert!(!crate::cmd::open_saved_model::keep_saved_model(&mut s, &fallback).is_empty());
    assert!((leaning(&mut s, "Plate")[0] - 12800.0).abs() < 1e-6);
}

/// A sheet `Sheet`'s bounds along Z.
fn sheet_levels(s: &mut Session) -> (f64, f64) {
    let b = body(s, "Sheet");
    (b["bbox"]["min"][2].as_f64().unwrap(), b["bbox"]["max"][2].as_f64().unwrap())
}

/// Surface Extrude From Object (#36979) starts the walls where a solid extrude would. A line on
/// XY, 4 mm up: from a construction plane at z = 12 it stands from 12 to 16 and follows the plane
/// to 20; flipped from that plane at 12, 8 to 12; from the top of a box 8 mm high, 8 to 12, and with a
/// 3 mm start offset, 8 + 3 = 11 to 15.
#[test]
fn surface_extrude_starts_from_a_plane_or_a_flat_face() {
    let cases = [
        (json!({"from": {"plane": "Deck"}}), 12.0),
        (json!({"from": {"plane": "Deck"}, "direction": "negative"}), 8.0),
        (json!({"from": [25, 5, 8]}), 8.0),
        (json!({"from": [25, 5, 8], "start_offset": 3}), 11.0),
    ];
    for (given, low) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 8, "body_name": "Step"}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 12, "name": "Deck"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "S", "curves": ["l1"], "distance": 4, "body_name": "Sheet"});
        for (key, value) in given.as_object().unwrap() {
            p[key.as_str()] = value.clone();
        }
        run(&mut s, "surface.extrude", p);
        let (min, max) = sheet_levels(&mut s);
        assert!((min - low).abs() < 1e-6 && (max - low - 4.0).abs() < 1e-6, "{given}: {min} to {max}");
    }
}

/// A sheet follows the construction plane it starts from, and one made without From Object is
/// saved without the field and opens as it was: a line 4 mm up with a 7 mm start offset stands
/// from 7 to 11. A start on a curved face is refused.
#[test]
fn surface_extrude_from_follows_its_plane_and_old_designs_open_unchanged() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "12 mm"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "H", "name": "Deck"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 4, "start_offset": 7, "body_name": "Sheet"}));
    let saved = s.doc.to_json();
    assert!(!saved.contains("\"from\""));
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    let (min, max) = sheet_levels(&mut s);
    assert!((min - 7.0).abs() < 1e-6 && (max - 11.0).abs() < 1e-6, "{min} to {max}");

    let wall = json!({"sketch": "S", "curves": ["l1"], "distance": 4, "from": {"plane": "Deck"}, "body_name": "Above"});
    run(&mut s, "surface.extrude", wall);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "20 mm"}));
    let above = body(&mut s, "Above");
    assert!((above["bbox"]["min"][2].as_f64().unwrap() - 20.0).abs() < 1e-6, "{above}");

    run(&mut s, "solid.sphere", json!({"center": [5, 0, 40], "radius": 15, "body_name": "Ball"}));
    let refused = s.execute("surface.extrude", &json!({"sketch": "S", "curves": ["l1"], "distance": 4, "from": [5, 0, 25]}));
    let message = refused.map(|_| ()).map_err(|e: EngineError| e.to_string()).unwrap_err();
    assert!(message.contains("curved face"), "{message}");
}

/// Surface Extrude From Object on a face of another component, moved and turned (#36979): the
/// start follows that face. A box 8 high at x 20 to 30, y 0 to 10, turned 90 degrees about Z and
/// moved up 5, stands at x -10 to 0, y 20 to 30, its top at 5 + 8 = 13. A wall 4 high starts
/// there, and at 5 + 14 = 19 once the box is 14 high.
#[test]
fn surface_extrude_from_follows_the_face_of_a_moved_part() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "8 mm"}));
    run(&mut s, "component.create", json!({"name": "Step"}));
    let step = s.doc.occurrence_of(s.doc.find_component("Step").unwrap()).unwrap().id;
    run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": "H", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let moved = json!({"occurrence": step, "translate": [0, 0, 5], "axis": [0, 0, 1], "angle": "90 deg", "move_grounded": true});
    run(&mut s, "occurrence.move", moved);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 4, "from": [-5, 25, 13], "body_name": "Sheet"}));
    for (height, low) in [("8 mm", 13.0), ("14 mm", 19.0)] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": height}));
        let (min, max) = sheet_levels(&mut s);
        assert!((min - low).abs() < 1e-6 && (max - low - 4.0).abs() < 1e-6, "H {height}: {min} to {max}");
    }
}
