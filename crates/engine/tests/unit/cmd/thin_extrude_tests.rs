//! Thin Extrude (#721) and the same walls in Revolve and Sweep (#36497): walls along sketch
//! curves, their volumes worked out by hand (a wall's area times its height, its path's length or
//! the way its centroid goes round the axis).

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

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn body_count(s: &mut Session) -> u64 {
    run(s, "inspect.measure", json!({}))["body_count"].as_u64().unwrap_or(0)
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6 * b.abs().max(1.0), "{a} != {b}");
}

/// A sketch on XY holding a 40 × 20 rectangle from (5, 5); returns its side ids.
fn rectangle(s: &mut Session) -> Vec<String> {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    let r = run(s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [45, 25]}));
    run(s, "sketch.finish", json!({}));
    ["bottom", "right", "top", "left"].iter().map(|k| r["sides"][k].as_str().unwrap_or_default().to_string()).collect()
}

#[test]
fn a_rectangle_makes_a_ring_wall_on_either_side() {
    for (side, extra, area) in [
        ("center", json!({}), 42.0 * 22.0 - 38.0 * 18.0),
        ("inside", json!({}), 40.0 * 20.0 - 36.0 * 16.0),
        ("outside", json!({}), 44.0 * 24.0 - 40.0 * 20.0),
        ("two_sides", json!({"thickness2": 1.5}), 43.0 * 23.0 - 39.0 * 19.0),
    ] {
        let mut s = Session::default();
        rectangle(&mut s);
        let mut p = json!({"sketch": "Outline", "thin": true, "thickness": 2, "side": side, "distance": 10});
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        if side == "two_sides" {
            p["thickness"] = json!(0.5);
        }
        run(&mut s, "solid.extrude", p);
        close(volume(&mut s), area * 10.0);
        assert_eq!(body_count(&mut s), 1, "{side}");
    }
}

/// A thin extrude goes To Object (a point at a plane's height) and From Object as a solid one
/// does: the Extrude dialog sends these for a picked plane (#21033).
#[test]
fn a_thin_wall_runs_to_and_from_an_object() {
    // fixed references: the 2 mm inside wall of the 40 x 20 outline (224 mm^2) over 17 and 14 mm
    for (extent, low, high, expected) in
        [(json!({"to": [0, 0, 17]}), 0.0, 17.0, 3808.0), (json!({"from": [0, 0, 3], "to": [0, 0, 17]}), 3.0, 17.0, 3136.0)]
    {
        let mut s = Session::default();
        rectangle(&mut s);
        let mut p = json!({"sketch": "Outline", "thin": true, "thickness": 2, "side": "inside", "operation": "new"});
        if let (Some(p), Some(extent)) = (p.as_object_mut(), extent.as_object()) {
            p.extend(extent.clone());
        }
        run(&mut s, "solid.extrude", p);
        close(volume(&mut s), expected);
        assert_eq!(body_count(&mut s), 1, "{extent}");
        let bbox = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
        close(bbox["min"][2].as_f64().unwrap_or(f64::NAN), low);
        close(bbox["max"][2].as_f64().unwrap_or(f64::NAN), high);
    }
}

#[test]
fn the_thickness_is_a_parameter_and_the_wall_survives_reopening() {
    let mut s = Session::default();
    rectangle(&mut s);
    let r = run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 10, "name": "Wall"}));
    assert!(r["created_bodies"].as_array().is_some_and(|b| b.len() == 1));
    close(volume(&mut s), 240.0 * 10.0);
    let f = s.doc.features.iter().find(|f| f.name == "Wall").cloned().unwrap();
    let t = f.param_names.iter().zip(f.kind.inputs()).find(|(_, (label, _, _))| *label == "Thickness").map(|(n, _)| n.clone()).unwrap();
    run(&mut s, "parameters.change", json!({"name": t, "expression": "4"}));
    close(volume(&mut s), (44.0 * 24.0 - 36.0 * 16.0) * 10.0);
    let mut reopened = crate::unit::session_with_doc(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into());
    reopened.refresh();
    close(volume(&mut reopened), (44.0 * 24.0 - 36.0 * 16.0) * 10.0);
    // A plain extrude of the same sketch fills the rectangle.
    let mut s = Session::default();
    rectangle(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 10}));
    close(volume(&mut s), 800.0 * 10.0);
}

#[test]
fn chosen_curves_make_an_open_wall_that_joins_and_cuts() {
    // Three sides of the rectangle: a U, inside toward the open side's middle.
    let mut s = Session::default();
    let sides = rectangle(&mut s);
    let u = [&sides[0], &sides[1], &sides[2]];
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "curves": u, "thickness": 2, "side": "inside", "distance": 5}));
    // 40 × 2 twice and 20 × 2, less the two 2 × 2 corners they share.
    close(volume(&mut s), (80.0 + 40.0 + 80.0 - 8.0) * 5.0);
    // Cut a groove 3 deep along the whole outline into a block under it.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 10, "corner": [0, 0, -10], "body_name": "Block"}));
    rectangle(&mut s);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 3, "direction": "negative", "operation": "cut"}),
    );
    close(volume(&mut s), 15000.0 - 240.0 * 3.0);
    assert_eq!(body_count(&mut s), 1);
    // And join a rim on top of it.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 10, "corner": [0, 0, -10], "body_name": "Block"}));
    rectangle(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 4, "operation": "auto"}));
    close(volume(&mut s), 15000.0 + 240.0 * 4.0);
    assert_eq!(body_count(&mut s), 1);
}

/// The smallest and largest x and y of the model's triangles.
fn plan_bounds(s: &Session) -> [f64; 4] {
    let world = s.world_state().unwrap();
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for body in &world.bodies {
        let mesh = body.mesh();
        for p in mesh.triangles.iter().filter_map(|t| mesh.tri(t)).flatten() {
            b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
        }
    }
    b
}

/// Three lines that cross and run on past each other bound one area, the triangle (0, 0),
/// (60, 0), (30, 40) (#29484). A thin extrude of that area walls its outline only: 2 thick
/// about sides of 60, 50 and 50, mitred at the corners, so the wall's plan is the outline moved
/// 1 out less the outline moved 1 in, perimeter × thickness = 160 × 2 (the corners' squares of
/// the miters are the same on both and cancel), 10 high. The lines' ends past the corners carry
/// no wall; picked as curves, the same lines wall their whole length, out to x -20 and 80.
#[test]
fn a_thin_wall_of_an_area_follows_its_outline_not_the_whole_curves() {
    let lines = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
        for points in [[[-20, 0], [80, 0]], [[-15, -20], [45, 60]], [[75, -20], [15, 60]]] {
            run(s, "sketch.line", json!({ "points": points }));
        }
        run(s, "sketch.finish", json!({}));
    };
    let mut s = Session::default();
    lines(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Lines", "thin": true, "profiles": [0], "thickness": 2, "distance": 10, "name": "Wall"}));
    close(volume(&mut s), 160.0 * 2.0 * 10.0);
    let [x0, y0, x1, y1] = plan_bounds(&s);
    // The miters reach 1 / sin(half the corner's angle) past a corner: at most √5 at (0, 0).
    assert!(x0 > -2.3 && y0 > -1.01 && x1 < 62.3 && y1 < 42.3, "{x0} {y0} {x1} {y1}");
    // The extrude keeps the area as its pick, and names the three lines as the wall's curves.
    let f = s.doc.features.iter().find(|f| f.name == "Wall").cloned().unwrap();
    let solidcraft_doc::FeatureKind::Extrude { thin: Some(thin), profiles, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert!(thin.outline);
    assert!(!matches!(profiles, solidcraft_doc::ProfileSel::All), "{profiles:?}");
    let mut curves = thin.curves.clone();
    curves.sort();
    assert_eq!(curves, ["l1", "l2", "l3"]);
    // Its sides are named by the lines they run beside, as a wall along the lines' are.
    let world = s.world_state().unwrap();
    let names = solidcraft_doc::naming::face_names(world.bodies.first().unwrap());
    for line in ["l1", "l2", "l3"] {
        for side in ["left", "right"] {
            assert!(names.iter().any(|n| n.ends_with(&format!(":wall:{line}:{side}"))), "{line} {side}: {names:?}");
        }
    }
    // The thickness changes, and the design reopens, with the wall on the outline.
    let t = f.param_names.iter().zip(f.kind.inputs()).find(|(_, (label, _, _))| *label == "Thickness").map(|(n, _)| n.clone()).unwrap();
    run(&mut s, "parameters.change", json!({"name": t, "expression": "4"}));
    close(volume(&mut s), 160.0 * 4.0 * 10.0);
    let mut reopened = crate::unit::session_with_doc(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into());
    reopened.refresh();
    close(volume(&mut reopened), 160.0 * 4.0 * 10.0);
    // The same lines picked as curves: each wall runs their whole length.
    let mut s = Session::default();
    lines(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Lines", "thin": true, "curves": ["l1", "l2", "l3"], "thickness": 2, "distance": 10}));
    let [x0, _, x1, _] = plan_bounds(&s);
    assert!(x0 < -19.0 && x1 > 79.0, "{x0} {x1}");
}

#[test]
fn a_ring_and_a_cross_of_walls_are_one_body() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Target"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Target", "thin": true, "thickness": 1, "distance": 5}));
    assert_eq!(body_count(&mut s), 1);
    // The ring, plus the bars inside it less where they cross and where they run into it.
    let ring = std::f64::consts::PI * (20.5f64.det_powi(2) - 19.5f64.det_powi(2));
    let v = volume(&mut s);
    assert!(v > (ring + 2.0 * 38.0 - 1.0) * 5.0 && v < (ring + 2.0 * 40.0) * 5.0, "{v}");
}

#[test]
fn bad_thin_walls_are_refused_and_change_nothing() {
    let mut s = Session::default();
    rectangle(&mut s);
    let before = s.doc.to_json();
    for (p, says) in [
        (json!({"thin": true, "thickness": 2, "distance": 5, "curves": ["nope"]}), "no curve"),
        (json!({"thin": true, "distance": 5}), "thickness"),
        (json!({"thin": true, "thickness": 2, "distance": 5, "side": "two_sides"}), "thickness2"),
        (json!({"thin": true, "thickness": 2, "thickness2": 1, "distance": 5}), "two_sides"),
        (json!({"thin": true, "thickness": 2, "distance": 5, "side": "sideways"}), "unknown side"),
        (json!({"thin": true, "thickness": 2, "distance": 5, "profiles": [0], "curves": ["nope"]}), "not both"),
        (json!({"thin": true, "thickness": 0, "distance": 5}), "thickness"),
        (json!({"thin": true, "thickness": -1, "distance": 5}), "thickness"),
        (json!({"thin": "yes", "thickness": 1, "distance": 5}), "`thin`"),
        (json!({"thin": true, "thickness": 2, "distance": 5, "wall_ends": "pointed"}), "unknown wall ends `pointed`"),
        (json!({"thin": true, "thickness": 2, "distance": 5, "wall_corners": "square"}), "unknown wall corners `square`"),
    ] {
        let mut p = p;
        p["sketch"] = json!("Outline");
        let e = s.execute("solid.extrude", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.to_json(), before);
    }
    // A wall inside a circle thicker than its radius covers the whole disk (#7333); outside, the
    // wall is a ring. Each in its own session, so one solid does not count in the other's volume.
    let small = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Small"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    for (side, exact) in [("inside", std::f64::consts::PI * 5.0), ("outside", std::f64::consts::PI * (16.0 - 1.0) * 5.0)] {
        let mut s = small();
        run(&mut s, "solid.extrude", json!({"sketch": "Small", "thin": true, "thickness": 3, "side": side, "distance": 5}));
        // Measured from the tessellation, within its 1e-4.
        let v = volume(&mut s);
        assert!((v - exact).abs() < 1e-4 * exact, "{side}: {v} vs {exact}");
    }
}

#[test]
fn hostile_thin_params_never_panic() {
    let keys = ["curves", "thickness", "thickness2", "side", "wall_ends", "wall_corners", "distance", "taper", "direction", "to", "operation"];
    for v in crate::tests::hostile_values().into_iter().chain([json!(1e9), json!(1e-9), json!("1e6 m"), json!(["l1", "l1", "l1"])]) {
        for k in keys {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
            rectangle(&mut s);
            let mut p = json!({"sketch": "Outline", "thin": true, "thickness": 2, "side": "two_sides", "thickness2": 1, "distance": 5});
            p[k] = v.clone();
            if let Err(crate::EngineError::Internal(id, msg)) = s.execute("solid.extrude", &p) {
                panic!("{id} {p}: {msg}");
            }
        }
    }
}

// #1519: sketches on a thin extrude's caps. A thin wall's caps are bounded by offset curves the
// sketch doesn't have, so they are certified by the curves the wall follows: the signature the
// solid caps had when the wall follows the whole profile.

fn attachment(s: &Session, sketch: &str) -> solidcraft_doc::FaceAttachmentStatus {
    let id = s.doc.find_feature(sketch).map(|f| f.id).unwrap_or_default();
    s.placed_document().sketch_face_attachment(id, &s.model)
}

fn attached(s: &Session, sketch: &str) -> (solidcraft_kernel::api::record::Plane, Option<solidcraft_doc::config::FaceCertificate>) {
    match attachment(s, sketch) {
        solidcraft_doc::FaceAttachmentStatus::Healthy { plane, target, .. } => (plane, target.certificate),
        other => panic!("{sketch}: {other:?}"),
    }
}

fn same_plane(a: &solidcraft_kernel::api::record::Plane, b: &solidcraft_kernel::api::record::Plane) {
    let near = |p: solidcraft_kernel::api::record::Vec3, q: solidcraft_kernel::api::record::Vec3| (p - q).len() < 1e-9;
    assert!(near(a.origin, b.origin) && near(a.x, b.x) && near(a.y, b.y), "{a:?} != {b:?}");
}

fn sketch_on(s: &mut Session, at: [f64; 3], name: &str) {
    run(s, "sketch.create", json!({"plane": {"face": at}, "name": name}));
    run(s, "sketch.finish", json!({}));
}

fn is_extrude_cap(certificate: &Option<solidcraft_doc::config::FaceCertificate>) -> bool {
    matches!(certificate, Some(solidcraft_doc::config::FaceCertificate::ExtrudeCap { .. }))
}

#[test]
fn sketches_on_a_solid_extrudes_caps_keep_their_faces_when_it_is_made_thin_and_solid_again() {
    for side in ["center", "inside", "outside"] {
        let mut s = Session::default();
        let sides = rectangle(&mut s);
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 10, "name": "Wall"}));
        // On the rim of the wall whichever side it lies on (the rectangle starts at (5, 5)).
        sketch_on(&mut s, [5.5, 5.5, 10.0], "Top");
        sketch_on(&mut s, [5.5, 5.5, 0.0], "Bottom");
        let (top, _) = attached(&s, "Top");
        let (bottom, _) = attached(&s, "Bottom");
        run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thin": {"curves": sides, "thickness": "1", "side": side}}}));
        no_errors(&s, side);
        let (thin_top, certificate) = attached(&s, "Top");
        assert!(is_extrude_cap(&certificate), "{side}: {certificate:?}");
        same_plane(&thin_top, &top);
        same_plane(&attached(&s, "Bottom").0, &bottom);
        // The sketch follows the thin wall's height, and keeps its face through a save.
        run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"extent": {"distance": "25"}}}));
        assert!((attached(&s, "Top").0.origin.z - 25.0).abs() < 1e-9, "{side}");
        let mut reopened = crate::unit::session_with_doc(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into());
        reopened.refresh();
        no_errors(&reopened, side);
        assert!((attached(&reopened, "Top").0.origin.z - 25.0).abs() < 1e-9, "{side}");
        // And solid again.
        run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thin": null, "extent": {"distance": "10"}}}));
        no_errors(&s, side);
        same_plane(&attached(&s, "Top").0, &top);
        same_plane(&attached(&s, "Bottom").0, &bottom);
    }
}

#[test]
fn a_sketch_on_a_thin_cap_is_certified_and_keeps_its_face_when_the_extrude_is_made_solid() {
    let mut s = Session::default();
    rectangle(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "side": "inside", "distance": 10, "name": "Wall"}));
    sketch_on(&mut s, [6.0, 6.0, 10.0], "Top");
    let (top, certificate) = attached(&s, "Top");
    assert!(is_extrude_cap(&certificate), "{certificate:?}");
    run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thin": null}}));
    no_errors(&s, "solid");
    same_plane(&attached(&s, "Top").0, &top);
}

#[test]
fn a_thin_wall_along_part_of_the_profile_does_not_take_over_its_cap() {
    // A wall along two sides is another wall than the rectangle's: the sketch reports its lost
    // face instead of moving onto the new one.
    let mut s = Session::default();
    let sides = rectangle(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 10, "name": "Wall"}));
    sketch_on(&mut s, [6.0, 6.0, 10.0], "Top");
    let _ = s.execute("timeline.edit", &json!({"feature": "Wall", "set": {"thin": {"curves": [&sides[0], &sides[1]], "thickness": "2"}}}));
    assert!(matches!(attachment(&s, "Top"), solidcraft_doc::FaceAttachmentStatus::Lost { .. }), "{:?}", attachment(&s, "Top"));
}

#[test]
fn the_caps_of_walls_apart_attach_by_their_history_names() {
    // Two rectangles make two walls: their caps aren't certified (one signature would name
    // both), so a sketch on one attaches by its exact history name, as before.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 1, "side": "inside", "distance": 5}));
    sketch_on(&mut s, [0.5, 0.5, 5.0], "Top");
    let (_, certificate) = attached(&s, "Top");
    assert!(matches!(certificate, Some(solidcraft_doc::config::FaceCertificate::Lineage)), "{certificate:?}");
}

fn no_errors(s: &Session, context: &str) {
    assert!(
        s.model.results.iter().all(|r| r.error.is_none()),
        "{context}: {:?}",
        s.model.results.iter().filter_map(|r| r.error.as_ref()).collect::<Vec<_>>()
    );
}

/// How far a face's plane lies from the origin along its own normal.
fn plane_offset(plane: &solidcraft_kernel::api::record::Plane) -> f64 {
    plane.normal().dot(plane.origin)
}

#[test]
fn the_walls_of_an_open_thin_extrude_take_sketches_that_follow_their_thickness() {
    // Three lines make an open wall; its sides lie off the sketch lines (a hair either side of
    // each), so no sketch curve is under them. Each side still has a name its history can tell
    // apart, so a sketch on it attaches and follows the wall when the thickness changes.
    for side in ["center", "inside", "outside"] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        let lines = run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [0, 30]], "closed": false}));
        run(&mut s, "sketch.finish", json!({}));
        let curves = lines["created"]["curves"].clone();
        let thin = |t: &str| json!({"feature": "Wall", "set": {"thin": {"curves": curves, "thickness": t, "side": side}}});
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Outline", "thin": true, "curves": curves, "thickness": "2", "side": side, "distance": 20, "name": "Wall"}),
        );
        no_errors(&s, side);
        let picks = flat_side_faces(&s);
        assert!(picks.len() >= 6, "{side}: {picks:?}");
        let mut moved_by_one = 0;
        for (k, (label, at)) in picks.iter().enumerate() {
            let name = format!("S{k}");
            let mut t = s.scratch();
            sketch_on(&mut t, *at, &name);
            let (plane, _) = attached(&t, &name);
            // Twice as thick, then back: the sketch stays on its face.
            run(&mut t, "timeline.edit", thin("4"));
            no_errors(&t, &format!("{side} {label}"));
            let (thick, _) = attached(&t, &name);
            if side == "center" {
                // A side of a centred wall is half the thickness off its line: 1 -> 2 mm. The
                // wall's two ends stay where they are.
                let moved = (plane_offset(&thick).abs() - plane_offset(&plane).abs()).abs();
                assert!(moved < 1e-6 || (moved - 1.0).abs() < 1e-6, "{label}: moved {moved}");
                moved_by_one += usize::from(moved > 0.5);
            }
            let mut reopened = crate::unit::session_with_doc(solidcraft_doc::Document::from_json(&t.doc.to_json()).unwrap().into());
            reopened.refresh();
            no_errors(&reopened, side);
            same_plane(&attached(&reopened, &name).0, &thick);
        }
        if side == "center" {
            assert_eq!(moved_by_one, 6, "two sides of each of the three lines move with the thickness");
        }
    }
}

/// A point inside each flat, vertical face of the first body: (what it is, point).
fn flat_side_faces(s: &Session) -> Vec<(String, [f64; 3])> {
    let world = s.world_state().unwrap();
    let mut out = Vec::new();
    let Some(body) = world.bodies.first() else { return out };
    let mesh = body.mesh();
    let mut best: std::collections::BTreeMap<usize, (solidcraft_kernel::api::record::Vec3, f64)> = std::collections::BTreeMap::new();
    for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if let Some([a, b, c]) = mesh.tri(triangle) {
            let area = (b - a).cross(c - a).len();
            let entry = best.entry(*face as usize).or_insert(((a + b + c) * (1. / 3.), -1.));
            if area > entry.1 {
                *entry = ((a + b + c) * (1. / 3.), area);
            }
        }
    }
    for (index, (point, _)) in best {
        if let Some(plane) = body.body.planar_face(index)
            && plane.normal().z.abs() < 1e-6
        {
            out.push((format!("face {index} normal {:?}", plane.normal()), [point.x, point.y, point.z]));
        }
    }
    out
}

#[test]
fn the_round_sides_of_a_thin_ring_are_named_by_the_circle_they_run_beside() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 5, "name": "Ring"}));
    let world = s.world_state().unwrap();
    let names = solidcraft_doc::naming::face_names(world.bodies.first().unwrap());
    // Each round side is one cylinder, closed along its seam, so its name needs no number.
    let walls: Vec<_> = names.iter().filter(|name| name.contains(":wall:")).collect();
    assert_eq!(walls.len(), 2, "{names:?}");
    // The wall is 2 thick about the circle (radius 9 to 11). The circle runs counter-clockwise,
    // so its left is the inner side; each name is found again at a point on its own wall.
    for (side, radius) in [("left", 9.0), ("right", 11.0)] {
        let name = format!("F2:wall:c1:{side}");
        assert!(walls.contains(&&name), "{walls:?}");
        let at = solidcraft_kernel::api::record::Vec3::new(0.0, radius, 2.5);
        assert_eq!(solidcraft_doc::naming::face_names_at(&s.model.state(), &[at]), vec![name.clone()]);
    }
}

/// A rod r `rod` about z (z from -55 to 5) with a groove cut thin (1 wide, centred) into its side
/// down to its face offset `depth`: the track sketched on the plane x = `rod` (its x along -z) is
/// the parallelogram (10, -3), (40, -3), (46, 3), (16, 3) with its corners rounded r 1, 2, 1, 2
/// (turns of 135 and 45 degrees). The floor is the cylinder r `rod` - `depth`; the corners' walls
/// come out of the thin cut as rational B-splines that are cylinders about x.
fn rod_with_slanted_groove(s: &mut Session, rod: f64, depth: f64) {
    run(s, "solid.cylinder", json!({"radius": rod, "height": 60, "base": [0, 0, -55], "operation": "new", "body_name": "Main"}));
    run(s, "sketch.create", json!({"plane": {"origin": [rod, 0, 0], "x_dir": [0, 0, -1], "y_dir": [0, 1, 0]}, "name": "Track"}));
    let corners = [([10.0, -3.0], 1.0), ([40.0, -3.0], 2.0), ([46.0, 3.0], 1.0), ([16.0, 3.0], 2.0)];
    let unit = |a: [f64; 2], b: [f64; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.det_hypot(dy);
        [dx / l, dy / l]
    };
    // each corner's arc (a left turn): its centre, start and end
    let arcs: Vec<([f64; 2], [f64; 2], [f64; 2])> = (0..4)
        .map(|i| {
            let (p, r) = corners[i];
            let (din, dout) = (unit(corners[(i + 3) % 4].0, p), unit(p, corners[(i + 1) % 4].0));
            let turn = (dout[1].det_atan2(dout[0]) - din[1].det_atan2(din[0])).rem_euclid(std::f64::consts::TAU);
            let t = r * (turn / 2.0).det_tan();
            let start = [p[0] - din[0] * t, p[1] - din[1] * t];
            let end = [p[0] + dout[0] * t, p[1] + dout[1] * t];
            ([start[0] - din[1] * r, start[1] + din[0] * r], start, end)
        })
        .collect();
    for i in 0..4 {
        let (c, a, b) = arcs[i];
        run(s, "sketch.arc.center_point", json!({"center": c, "start": a, "end": b}));
        run(s, "sketch.line", json!({"points": [b, arcs[(i + 1) % 4].1], "infer": false}));
    }
    run(s, "sketch.finish", json!({}));
    let cut = json!({"sketch": "Track", "operation": "cut", "to": [rod, 0, -25], "to_offset": depth, "direction": "negative",
        "thin": true, "thickness": 1, "side": "center"});
    run(s, "solid.extrude", cut);
}

/// The length of the island-side floor loop of [`rod_with_slanted_groove`]'s groove cut to the
/// floor r `floor`, integrated from the curves' own equations: the island's edge in the sketch is
/// the track pulled in by the half width 0.5 (its arcs about the same centres, radii 0.5 and
/// 1.5), and a point (u, v) of it lies on the floor at (sqrt(floor^2 - v^2), v, -u), so its
/// length is the integral of sqrt(du^2 + dv^2 floor^2 / (floor^2 - v^2)). Composite Simpson's
/// rule on each line and arc, fine enough for 1e-12.
fn island_floor_loop_length(floor: f64) -> f64 {
    let corners = [([10.0, -3.0], 1.0), ([40.0, -3.0], 2.0), ([46.0, 3.0], 1.0), ([16.0, 3.0], 2.0)];
    let unit = |a: [f64; 2], b: [f64; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.det_hypot(dy);
        [dx / l, dy / l]
    };
    let speed = |du: f64, dv: f64, v: f64| (du * du + dv * dv * floor * floor / (floor * floor - v * v)).sqrt();
    let simpson = |f: &dyn Fn(f64) -> f64, b: f64| {
        let n = 4000;
        let h = b / f64::from(n);
        let inner: f64 = (1..n).map(|k| f(f64::from(k) * h) * if k % 2 == 1 { 4.0 } else { 2.0 }).sum();
        h / 3.0 * (f(0.0) + f(b) + inner)
    };
    // each corner's island arc: its centre, radius, start angle and turn; and its ends
    let arcs: Vec<([f64; 2], f64, f64, f64)> = (0..4)
        .map(|i| {
            let (p, r) = corners[i];
            let (din, dout) = (unit(corners[(i + 3) % 4].0, p), unit(p, corners[(i + 1) % 4].0));
            let turn = (dout[1].det_atan2(dout[0]) - din[1].det_atan2(din[0])).rem_euclid(std::f64::consts::TAU);
            let t = r * (turn / 2.0).det_tan();
            let start = [p[0] - din[0] * t, p[1] - din[1] * t];
            let centre = [start[0] - din[1] * r, start[1] + din[0] * r];
            (centre, r - 0.5, (start[1] - centre[1]).det_atan2(start[0] - centre[0]), turn)
        })
        .collect();
    let at = |(c, r, a, _): ([f64; 2], f64, f64, f64), t: f64| [c[0] + r * (a + t).det_cos(), c[1] + r * (a + t).det_sin()];
    let mut length = 0.0;
    for i in 0..4 {
        let arc = arcs[i];
        let (c, r, a, turn) = arc;
        length += simpson(&|t: f64| speed(-r * (a + t).det_sin(), r * (a + t).det_cos(), c[1] + r * (a + t).det_sin()), turn);
        let (from, to) = (at(arc, turn), at(arcs[(i + 1) % 4], 0.0));
        let (du, dv) = (to[0] - from[0], to[1] - from[1]);
        length += simpson(&|t: f64| speed(du, dv, from[1] + dv * t), 1.0);
    }
    length
}

/// The groove of [`rod_with_slanted_groove`] in a rod r 20, 0.25 deep, its island floor loop
/// chamfered 0.3 (tangent chain): the chamfer stands proud of the rod past the walls' rims and
/// is clipped there (#2695), the corners' spline walls recognised as the cylinders they are; the
/// plain chamfer refuses it. What it adds is the same chamfer on the same groove in a rod r 21
/// (1.25 deep, to the same floor), where the walls rise past it and the plain chamfer builds it
/// (checked: the feature's result is the plain chamfer's), cut back to the rod r 20.
///
/// Bounded by hand as well: across each edge the chamfer is the triangle from the edge to its
/// feet d along each face, at most d^2 / 2 (its faces meet at some angle a, area
/// d^2 sin(a) / 2), less what lies past the rod and what the convex floor takes. Along the
/// straights and around the corners, which all turn about the island (2 pi in all), the triangle
/// lies within d of the edge, so a corner adds at most d^2 / 2 x d per radian more than its
/// length. So 0 < added < d^2 / 2 x (L + 2 pi d), with L the loop's length
/// ([`island_floor_loop_length`]).
#[test]
fn a_thin_groove_with_spline_corner_walls_chamfers_past_its_rim() {
    let d = 0.3;
    let v: f64 = -2.5;
    let pick = solidcraft_kernel::api::record::Vec3::new((19.75_f64 * 19.75 - v * v).sqrt(), v, -25.0);
    let chamfer = |s: &mut Session| {
        run(s, "solid.chamfer", json!({"edges": [[pick.x, pick.y, pick.z]], "distance": d, "tangent_chain": true}));
    };
    let plain = |s: &Session| {
        let body = &s.model.state().bodies[0].body;
        solidcraft_kernel::tangent_chain(body, &[pick]).and_then(|chain| solidcraft_kernel::chamfer(body, &chain, d))
    };
    let mut s = Session::default();
    rod_with_slanted_groove(&mut s, 20.0, 0.25);
    let before = volume(&mut s);
    assert!(plain(&s).is_err());
    chamfer(&mut s);
    let added = volume(&mut s) - before;
    assert_eq!(body_count(&mut s), 1);
    let mut deep = Session::default();
    rod_with_slanted_groove(&mut deep, 21.0, 1.25);
    let by_plain = solidcraft_kernel::measure(&plain(&deep).unwrap()).unwrap().volume;
    chamfer(&mut deep);
    close(volume(&mut deep), by_plain);
    run(&mut deep, "solid.cylinder", json!({"radius": 20, "height": 60, "base": [0, 0, -55], "operation": "intersect", "targets": ["Main"]}));
    let want = volume(&mut deep) - before;
    assert!(added > 0.0 && (added - want).abs() <= 1e-9 * want, "added {added}, want {want}");
    let bound = d * d / 2.0 * (island_floor_loop_length(19.75) + std::f64::consts::TAU * d);
    assert!(added < bound, "added {added}, bound {bound}");
}

/// A thin wall along a fit spline: its offsets on each side are fitted in many cubic pieces, and
/// each side is one face, named by the spline and the side. A wall saved before keeps a face per
/// piece.
#[test]
fn a_thin_wall_along_a_spline_has_one_face_a_side() {
    let setup = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[5, 8], [12, 12], [20, 7], [28, 11], [35, 9]], "ids": ["s1"]}));
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    let faces = |s: &Session| -> Vec<usize> { s.world_state().unwrap().bodies.iter().map(|b| b.body.face_count()).collect() };
    let mut whole = setup();
    run(&mut whole, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 5, "name": "Wall"}));
    // Two sides along the spline, two square ends, two caps.
    assert_eq!(faces(&whole), vec![6]);
    let world = whole.world_state().unwrap();
    let names = solidcraft_doc::naming::face_names(world.bodies.first().unwrap());
    for side in ["left", "right"] {
        assert!(names.iter().any(|n| n == &format!("F2:wall:s1:{side}")), "{names:?}");
    }
    let mut pieces = setup();
    run(&mut pieces, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 5, "whole_curves": false}));
    assert!(faces(&pieces)[0] > 6 + 2, "{:?}", faces(&pieces));
    // The same outline either way: the same volume.
    let (v_whole, v_pieces) = (volume(&mut whole), volume(&mut pieces));
    assert!((v_whole - v_pieces).abs() <= 1e-9 * v_pieces, "{v_whole} vs {v_pieces}");
    // A design saved before the field keeps a face per piece, also through Edit Feature.
    let mut old: Value = serde_json::from_str(&whole.doc.to_json()).unwrap();
    for feature in old["features"].as_array_mut().unwrap() {
        if let Some(thin) = feature.get_mut("thin").and_then(Value::as_object_mut) {
            thin.remove("whole_curves");
        }
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(faces(&reopened), faces(&pieces), "a wall saved before keeps its faces");
    run(
        &mut reopened,
        "timeline.redefine",
        json!({"feature": "Wall", "command": "solid.extrude", "params": {"sketch": "Outline", "thin": true, "thickness": 2, "distance": 5}}),
    );
    assert_eq!(faces(&reopened), faces(&pieces), "Edit Feature keeps the faces the wall has");
    let cold = Session::new(solidcraft_doc::Document::from_json(&whole.doc.to_json()).unwrap());
    assert_eq!(faces(&cold), faces(&whole));
}

/// #7016: a taper leans both sides of a closed curve's wall the same way, so the wall keeps its
/// thickness across from the bottom to the top (a funnel), where it used to lean the outer side
/// out and the inner side in and grow thicker as it rose. The volumes are closed forms: at height
/// h the wall's section is the sketch's wall moved out by x = h tan(taper).
#[test]
fn a_taper_leans_both_sides_of_a_closed_wall_the_same_way() {
    use solidcraft_kernel::{FaceSurface, face_surface, measure as measure_body};
    use std::f64::consts::PI;
    // A circle r 20, its wall 2 thick and 40 tall. Centred, the section is the ring between
    // 19 + x and 21 + x, of area pi (80 + 4 x); over the height, pi (3200 + 3200 tan). Inside
    // (18 + x to 20 + x) it is pi (3040 + 3200 tan), outside (20 + x to 22 + x) pi (3360 + 3200 tan).
    // 30 degrees was refused before ("the taper closes the profile": the inner side leaning in
    // reached the axis); a negative taper leans both sides in.
    for (side, inner, taper) in [
        ("center", 19.0, 5.0_f64),
        ("center", 19.0, 10.0),
        ("center", 19.0, 30.0),
        ("center", 19.0, -5.0),
        ("inside", 18.0, 5.0),
        ("outside", 20.0, 5.0),
    ] {
        let at = format!("{side} at {taper} deg");
        let t = taper.to_radians().det_tan();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Outline", "thin": true, "thickness": 2, "side": side, "distance": 40, "taper": format!("{taper} deg"), "name": "Funnel"}),
        );
        assert_eq!(body_count(&mut s), 1, "{at}");
        let expected = PI * (80.0 * (inner + 1.0) * 2.0 + 3200.0 * t);
        let v = volume(&mut s);
        assert!((v - expected).abs() <= 1e-6 * expected, "{at}: {v} != {expected}");
        let world = s.world_state().unwrap();
        let body = world.bodies.first().unwrap();
        let b = &body.body;
        assert!(b.validity().is_empty(), "{at}: {:?}", b.validity());
        let m = measure_body(b).unwrap();
        assert_eq!(m.shells, 1, "{at}: one lump");
        // Flat caps at 0 and 40, and the outer side's reach at its wider end.
        assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 40.0).abs() < 1e-9, "{at}: {:?}", m.bbox);
        let reach = inner + 2.0 + (40.0 * t).max(0.0);
        assert!((m.bbox.max.x - reach).abs() < 1e-6 && (m.bbox.min.y + reach).abs() < 1e-6, "{at}: {:?} for {reach}", m.bbox);
        // The two sides are cones about z of the taper's half angle, the one inside the other:
        // their apexes lie 2 / tan(taper) apart along z, so the wall is 2 across at every height.
        let mut apexes = Vec::new();
        let mut caps = 0;
        for i in 0..b.face_count() {
            match face_surface(b, i) {
                Some(FaceSurface::Cone { apex, axis, half_angle }) => {
                    assert!(
                        axis.vec().z.abs() > 1.0 - 1e-9 && apex.x.abs() < 1e-6 && apex.y.abs() < 1e-6,
                        "{at}: a cone about {axis:?} from {apex:?}"
                    );
                    assert!((half_angle.abs() - taper.abs().to_radians()).abs() < 1e-9, "{at}: a cone of {half_angle}");
                    apexes.push(apex.z);
                }
                Some(FaceSurface::Plane { normal, .. }) => {
                    assert!(normal.z.abs() > 1.0 - 1e-9, "{at}: a flat face facing {normal:?}");
                    caps += 1;
                }
                other => panic!("{at}: face {i} is {other:?}"),
            }
        }
        assert_eq!((apexes.len(), caps), (2, 2), "{at}");
        // The side through radius r at z = 0 has its apex at z = -r / tan.
        apexes.sort_by(f64::total_cmp);
        let mut want = [-(inner + 2.0) / t, -inner / t];
        want.sort_by(f64::total_cmp);
        for (got, want) in apexes.iter().zip(want) {
            assert!((got - want).abs() < 1e-6 * want.abs(), "{at}: an apex at {got}, not {want}");
        }
        // The faces keep the names a straight wall's have: the caps, and each side by the circle
        // it runs beside (its left is its inside) or lies on.
        let mut names: Vec<String> = solidcraft_doc::naming::face_names(body).to_vec();
        names.sort();
        let mut straight = Session::default();
        run(&mut straight, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut straight, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
        run(&mut straight, "sketch.finish", json!({}));
        run(
            &mut straight,
            "solid.extrude",
            json!({"sketch": "Outline", "thin": true, "thickness": 2, "side": side, "distance": 40, "name": "Funnel"}),
        );
        let world = straight.world_state().unwrap();
        let mut want: Vec<String> = solidcraft_doc::naming::face_names(world.bodies.first().unwrap()).to_vec();
        want.sort();
        assert_eq!(names, want, "{at}");
        assert_eq!(names.iter().filter(|name| name.contains(":wall:c1:") || name.contains(":side:c1")).count(), 2, "{at}: {names:?}");
    }

    // A wall along a closed chain of lines: the 40 x 20 rectangle from (5, 5), 2 thick about it
    // and 10 tall at 5 degrees. The section lies between the rectangles 38 + 2 x by 18 + 2 x and
    // 42 + 2 x by 22 + 2 x (the corners stay sharp), of area 240 + 16 x; over the height,
    // 2400 + 800 tan. Its eight sides are planes leaning by the taper.
    let t = 5.0_f64.to_radians().det_tan();
    let mut s = Session::default();
    rectangle(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 10, "taper": "5 deg"}));
    close(volume(&mut s), 2400.0 + 800.0 * t);
    assert_eq!(body_count(&mut s), 1);
    let world = s.world_state().unwrap();
    let b = &world.bodies.first().unwrap().body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let (mut walls, mut caps) = (0, 0);
    for i in 0..b.face_count() {
        match face_surface(b, i) {
            Some(FaceSurface::Plane { normal, .. }) if normal.z.abs() > 1.0 - 1e-9 => caps += 1,
            Some(FaceSurface::Plane { normal, .. }) => {
                walls += 1;
                assert!((normal.z.abs() - 5.0_f64.to_radians().det_sin()).abs() < 1e-9, "a wall leaning {}", normal.z);
            }
            other => panic!("face {i} is {other:?}"),
        }
    }
    assert_eq!((walls, caps), (8, 2));

    // The wall cuts as it joins: a groove 10 deep into a 100 x 100 x 20 block from its bottom,
    // the block's volume less pi (800 + 200 tan) (the centred ring's section over 10). And a wall
    // far from the origin (its circle about (2e5, -3e5)) is the wall at it, moved.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Block"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Block", "distance": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 10, "taper": "5 deg", "operation": "cut"}));
    close(volume(&mut s), 200_000.0 - PI * (800.0 + 200.0 * t));
    assert_eq!(body_count(&mut s), 1);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.circle.center", json!({"center": [200_000, -300_000], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 40, "taper": "5 deg"}));
    close(volume(&mut s), PI * (3200.0 + 3200.0 * t));

    // Against the sketch's normal the wall is the same wall, below the sketch.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 40, "direction": "negative", "taper": "5 deg"}),
    );
    close(volume(&mut s), PI * (3200.0 + 3200.0 * t));
    let bbox = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    close(bbox["min"][2].as_f64().unwrap_or(f64::NAN), -40.0);
    close(bbox["max"][0].as_f64().unwrap_or(f64::NAN), 21.0 + 40.0 * t);

    // A taper leaning in that closes the inner side inside the wall still builds (these built
    // before, their sides leaning apart): the opening ends where its side closes and the wall
    // is solid above. A circle r 3 with a wall 4 thick (radius 1 to 5), 20 tall at -5 degrees:
    // the frustum from r 5 to 5 - 20 tan, less the cone of r 1 that closes at 1 / tan.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 4, "distance": 20, "taper": "-5 deg"}));
    let top = 5.0 - 20.0 * t;
    close(volume(&mut s), PI * 20.0 / 3.0 * (25.0 + 5.0 * top + top * top) - PI / (3.0 * t));
    // The 40 x 6 rectangle from (0, 0) with a wall 4 thick (its inner side 36 x 2, its outer
    // 44 x 10): the outer section (44 - 2 x)(10 - 2 x) over the height, less
    // the inner (36 - 2 x)(2 - 2 x) up to x = 1, where it closes to a ridge:
    // 8800 - 21600 tan + 32000 / 3 tan^2 - (106 / 3) / tan.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 4, "distance": 20, "taper": "-5 deg"}));
    close(volume(&mut s), 8800.0 - 21600.0 * t + 32000.0 / 3.0 * t * t - 106.0 / 3.0 / t);
    assert_eq!(body_count(&mut s), 1);

    // An open wall is drafted as before, every side leaning away from it: a line 40 long, its
    // wall 2 thick and 10 tall. The section is 40 + 2 x by 2 + 2 x, of area 80 + 84 x + 4 x^2;
    // over the height, 800 + 4200 tan + 4000 / 3 tan^2.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 10, "taper": "5 deg"}));
    close(volume(&mut s), 800.0 + 4200.0 * t + 4000.0 / 3.0 * t * t);
}

#[test]
fn a_pattern_that_makes_fewer_copies_leaves_the_thin_extrude_building() {
    // #30887: the copies the pattern drops are taken out of the wall's curve list.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    let seed = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    assert!(!seed.is_empty(), "{line}");
    let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": [seed], "count": 1, "spacing": 10, "count2": 4, "spacing2": 10}));
    let pattern = made["pattern"].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 10}));
    close(volume(&mut s), 4.0 * 20.0 * 2.0 * 10.0);
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count2": 2}));
    run(&mut s, "sketch.finish", json!({}));
    close(volume(&mut s), 2.0 * 20.0 * 2.0 * 10.0);
    // Raised again, the wall runs along the copies the pattern makes again.
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count2": 4}));
    run(&mut s, "sketch.finish", json!({}));
    close(volume(&mut s), 4.0 * 20.0 * 2.0 * 10.0);
}

#[test]
fn a_pattern_quantity_a_parameter_lowers_leaves_the_thin_extrude_building() {
    // #30887's case, with the pattern's quantity read from a parameter: the copies a lower value
    // drops leave the wall, which is then as if the sketch had been drawn with that many.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "rows", "expression": "4", "unit": ""}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    let seed = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    assert!(!seed.is_empty(), "{line}");
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": [seed], "count": 1, "spacing": 10, "count2": "rows", "spacing2": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 10}));
    close(volume(&mut s), 4.0 * 20.0 * 2.0 * 10.0);
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    run(&mut s, "parameters.change", json!({"name": "rows", "expression": "2"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    close(volume(&mut s), 2.0 * 20.0 * 2.0 * 10.0);
    // Raised again, the wall runs along all four rows again.
    run(&mut s, "parameters.change", json!({"name": "rows", "expression": "4"}));
    assert_eq!(errors(&s), Vec::<String>::new());
    close(volume(&mut s), 4.0 * 20.0 * 2.0 * 10.0);
}

/// A thin extrude 10 high and 4 thick along lines through `points`, with `more` parameters.
fn wall_along(points: &Value, more: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({ "points": points }));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "Path", "thin": true, "thickness": 4, "distance": 10, "name": "Wall"});
    if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
        p.extend(more.clone());
    }
    run(&mut s, "solid.extrude", p);
    no_errors(&s, &format!("{points} {more}"));
    s
}

/// The upright faces of the first body by name: a cylinder's axis (x, y) and radius, `None` for a
/// flat face.
fn wall_faces(s: &Session) -> std::collections::BTreeMap<String, Option<[f64; 3]>> {
    use solidcraft_kernel::{FaceSurface, face_surface};
    let world = s.world_state().unwrap();
    let body = world.bodies.first().unwrap();
    assert!(body.body.validity().is_empty(), "{:?}", body.body.validity());
    let names = solidcraft_doc::naming::face_names(body);
    assert_eq!(names.len(), body.body.face_count());
    let mut faces = std::collections::BTreeMap::new();
    for (i, name) in names.iter().enumerate() {
        let shape = match face_surface(&body.body, i) {
            Some(FaceSurface::Plane { normal, .. }) if normal.z.abs() > 0.5 => continue,
            Some(FaceSurface::Plane { .. }) => None,
            Some(FaceSurface::Cylinder { origin, radius, .. }) => Some([origin.x, origin.y, radius]),
            other => panic!("{name} is {other:?}"),
        };
        assert!(faces.insert(name.clone(), shape).is_none(), "two faces are named {name}");
    }
    faces
}

fn saved_thin(s: &Session) -> Value {
    let design: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = design["features"].as_array().unwrap();
    let wall = features.iter().find(|f| f["name"] == "Wall").unwrap();
    fn find<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
        let o = v.as_object()?;
        o.get(key).or_else(|| o.values().find_map(|v| find(v, key)))
    }
    find(wall, "thin").cloned().unwrap()
}

/// #36496: a wall 4 thick along a line 30 long, round at its ends, is 34 long, and each end is
/// one half cylinder of radius 2 about the line's end point, so its plan is 30 x 4 and one whole
/// disk of radius 2. Each end keeps the name it has when square.
#[test]
fn round_ends_reach_half_the_thickness_past_the_path_and_keep_their_names() {
    use std::f64::consts::PI;
    let line = json!([[0, 0], [30, 0]]);
    let mut s = wall_along(&line, json!({"wall_ends": "round"}));
    close(volume(&mut s), (120.0 + 4.0 * PI) * 10.0);
    assert_eq!(body_count(&mut s), 1);
    let bbox = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    for (corner, want) in [("min", [-2.0, -2.0, 0.0]), ("max", [32.0, 2.0, 10.0])] {
        for (k, want) in want.into_iter().enumerate() {
            let got = bbox[corner][k].as_f64().unwrap_or(f64::NAN);
            assert!((got - want).abs() < 1e-6, "{corner} {k}: {got} for {want}");
        }
    }
    let round = wall_faces(&s);
    let square = wall_faces(&wall_along(&line, json!({})));
    assert!(round.keys().eq(square.keys()), "{round:?} {square:?}");
    assert_eq!(round.len(), 4);
    for (name, x) in [("F2:wall:l1:start", 0.0), ("F2:wall:l1:end", 30.0)] {
        let [cx, cy, r] = round[name].unwrap_or_else(|| panic!("{name} is flat"));
        assert!((cx - x).abs() < 1e-9 && cy.abs() < 1e-9 && (r - 2.0).abs() < 1e-9, "{name}: {cx} {cy} {r}");
        assert_eq!(square[name], None);
    }
    // The end's radius follows the thickness, and the design keeps its round ends when it reopens.
    run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thin": {"curves": ["l1"], "thickness": "6", "ends": "round"}}}));
    close(volume(&mut s), (180.0 + 9.0 * PI) * 10.0);
    let mut reopened = crate::unit::session_with_doc(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into());
    reopened.refresh();
    close(volume(&mut reopened), (180.0 + 9.0 * PI) * 10.0);
}

/// #36496: along an L (30, then 20 square to it) the ends and the corner are chosen apart. Mitred,
/// the wall's plan is 4 x 50. A round corner takes the 2 x 2 square outside the corner for a
/// quarter disk of radius 2 (-4 + pi), and two round ends add one disk of radius 2 (4 pi).
#[test]
fn the_corner_of_a_wall_changes_without_its_end_caps() {
    use std::f64::consts::PI;
    let path = json!([[0, 0], [30, 0], [30, 20]]);
    for (ends, area) in [("square", 200.0), ("round", 200.0 + 4.0 * PI)] {
        let mut mitred = wall_along(&path, json!({"wall_ends": ends, "wall_corners": "mitre"}));
        let mut rounded = wall_along(&path, json!({"wall_ends": ends, "wall_corners": "round"}));
        close(volume(&mut mitred), area * 10.0);
        close(volume(&mut rounded), (area - 4.0 + PI) * 10.0);
        let (mitred, mut rounded) = (wall_faces(&mitred), wall_faces(&rounded));
        // The one new face is the arc about the corner; every other face, the caps too, is as it was.
        let [x, y, r] = rounded.remove("F2:wall:l1:end+l2:start").flatten().unwrap_or_else(|| panic!("{ends}: {rounded:?}"));
        assert!((x - 30.0).abs() < 1e-9 && y.abs() < 1e-9 && (r - 2.0).abs() < 1e-9, "{ends}: {x} {y} {r}");
        assert!(mitred.contains_key("F2:wall:l1:start") && mitred.contains_key("F2:wall:l2:end"), "{ends}: {mitred:?}");
        assert_eq!(rounded.len(), mitred.len(), "{ends}");
        for (name, shape) in &mitred {
            let now = rounded.get(name).unwrap_or_else(|| panic!("{ends}: {name} is gone: {rounded:?}"));
            assert_eq!(now.is_some(), shape.is_some(), "{ends}: {name}");
            assert!(now.iter().flatten().zip(shape.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{ends}: {name}");
        }
    }
}

/// #36496: a closed path has no free ends, so round ends leave its wall as it was. Its corners do
/// round: the 40 x 20 rectangle's wall 2 thick loses a 1 x 1 square less a quarter disk at each.
#[test]
fn a_closed_wall_ignores_round_ends_and_rounds_its_corners() {
    for (more, area) in [
        (json!({"wall_ends": "round"}), 240.0),
        (json!({"wall_corners": "round"}), 236.0 + std::f64::consts::PI),
        (json!({"wall_corners": "miter"}), 240.0),
    ] {
        for along in [json!({}), json!({"profiles": [0]})] {
            let mut s = Session::default();
            rectangle(&mut s);
            let mut p = json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 10});
            if let (Some(p), Some(more), Some(along)) = (p.as_object_mut(), more.as_object(), along.as_object()) {
                p.extend(more.clone());
                p.extend(along.clone());
            }
            run(&mut s, "solid.extrude", p);
            no_errors(&s, &format!("{more} {along}"));
            close(volume(&mut s), area * 10.0);
            assert_eq!(body_count(&mut s), 1, "{more} {along}");
        }
    }
}

/// #36496: a design saved before the choice has neither key, and reads as square and mitred; a
/// wall left at those saves neither, so it is the same design as before.
#[test]
fn a_wall_saved_without_ends_and_corners_stays_square_and_mitred() {
    let path = json!([[0, 0], [30, 0], [30, 20]]);
    let plain = wall_along(&path, json!({}));
    let thin = saved_thin(&plain);
    assert!(thin.get("ends").is_none() && thin.get("corners").is_none(), "{thin}");
    let mut reopened = crate::unit::session_with_doc(solidcraft_doc::Document::from_json(&plain.doc.to_json()).unwrap().into());
    reopened.refresh();
    close(volume(&mut reopened), 2000.0);
    let thin = saved_thin(&wall_along(&path, json!({"wall_ends": "round", "wall_corners": "round"})));
    assert_eq!((&thin["ends"], &thin["corners"]), (&json!("round"), &json!("round")), "{thin}");
}

/// #36496: a round-ended wall takes a taper as a square one does, every side leaning away from the
/// open wall. At height h its plan is the one at the sketch moved out by x = h tan(taper): 30 long,
/// 4 + 2 x wide, with one disk of radius 2 + x, of area 120 + 60 x + pi (2 + x)^2. Over 10 high
/// that is 1200 + 3000 tan + pi (40 + 200 tan + 1000 / 3 tan^2).
#[test]
fn a_round_ended_wall_tapers() {
    let t = 5.0_f64.to_radians().det_tan();
    let mut s = wall_along(&json!([[0, 0], [30, 0]]), json!({"wall_ends": "round", "taper": "5 deg"}));
    close(volume(&mut s), 1200.0 + 3000.0 * t + std::f64::consts::PI * (40.0 + 200.0 * t + 1000.0 / 3.0 * t * t));
    assert_eq!(body_count(&mut s), 1);
}

/// #36496 review: a circle of the sketch that the wall's round end happens to run along is not one
/// of its curves, so the end keeps its name: a line from (0, 0) to (30, 0), 4 thick, and a circle
/// of radius 2 about its start.
#[test]
fn a_round_end_on_an_unrelated_circle_keeps_its_name() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2, "id": "c1"}));
    run(&mut s, "sketch.finish", json!({}));
    let wall = json!({"sketch": "Path", "thin": true, "curves": ["l1"], "thickness": 4, "distance": 10, "name": "Wall", "wall_ends": "round"});
    run(&mut s, "solid.extrude", wall);
    no_errors(&s, "circle at the end");
    let names: Vec<String> = wall_faces(&s).into_keys().collect();
    assert_eq!(names, ["F2:wall:l1:end", "F2:wall:l1:left", "F2:wall:l1:right", "F2:wall:l1:start"]);
}

/// #36496 review: ends or corners that are no text are refused, not read as the default; null is
/// left out.
#[test]
fn wall_ends_and_corners_that_are_no_text_are_refused() {
    let mut s = Session::default();
    rectangle(&mut s);
    let before = s.doc.to_json();
    let wall = |key: &str, v: Value| {
        let mut p = json!({"sketch": "Outline", "thin": true, "thickness": 2, "distance": 5});
        p[key] = v;
        p
    };
    for key in ["wall_ends", "wall_corners"] {
        for v in [json!(true), json!(1), json!(["round"]), json!({"round": true})] {
            let e = s.execute("solid.extrude", &wall(key, v.clone())).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(&format!("`{key}` must be text")), "{key} {v}: {e}");
            assert_eq!(s.doc.to_json(), before, "{key} {v}");
        }
        run(&mut s.scratch(), "solid.extrude", wall(key, Value::Null));
    }
}

// #36497: the wall of Thin Extrude as the profile of a revolve and a sweep.

/// The sketch `Path` on XY with lines through `points`, `l1` first.
fn path_sketch(points: &Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({ "points": points }));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn with(mut p: Value, more: &Value) -> Value {
    if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
        p.extend(more.clone());
    }
    p
}

/// The 2 mm wall along `Path` turned about the Y axis, with `more` parameters.
fn thin_turn(more: &Value) -> Value {
    with(json!({"sketch": "Path", "axis": "y", "thin": true, "thickness": 2, "operation": "new", "name": "Wall"}), more)
}

fn turned(points: &Value, more: Value) -> Session {
    let mut s = path_sketch(points);
    run(&mut s, "solid.revolve", thin_turn(&more));
    no_errors(&s, &format!("{points} {more}"));
    s
}

/// The volume and the box of the one body, both by hand; the box within 1 µm.
fn is_body(s: &mut Session, exact: f64, bounds: Option<[[f64; 3]; 2]>, context: &str) {
    assert_eq!(body_count(s), 1, "{context}");
    let v = volume(s);
    assert!((v - exact).abs() < 1e-6 * exact, "{context}: {v} for {exact}");
    let valid = s.world_state().unwrap().bodies.iter().all(|b| b.body.validity().is_empty());
    assert!(valid, "{context}: not a valid solid");
    let Some(bounds) = bounds else { return };
    let bbox = run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    for (corner, want) in ["min", "max"].into_iter().zip(bounds) {
        for (k, want) in want.into_iter().enumerate() {
            let got = bbox[corner][k].as_f64().unwrap_or(f64::NAN);
            assert!((got - want).abs() < 1e-3, "{context}: {corner} {k}: {got} for {want}");
        }
    }
}

/// The issue's example: a line 15 long, parallel to the axis and 10 away. Its 2 mm wall on centre
/// is a sleeve from radius 9 to 11. The line runs up with the axis on its left, its inside: a wall
/// inside goes from 8 to 10, one outside from 10 to 12, and 0.5 inside with 1.5 outside from 9.5 to
/// 11.5.
#[test]
fn a_line_beside_the_axis_turns_into_a_sleeve() {
    use std::f64::consts::PI;
    let line = json!([[10, 0], [10, 15]]);
    for (more, inner, outer) in [
        (json!({}), 9.0, 11.0),
        (json!({"side": "inside"}), 8.0, 10.0),
        (json!({"side": "outside"}), 10.0, 12.0),
        (json!({"side": "two_sides", "thickness": 0.5, "thickness2": 1.5}), 9.5, 11.5),
        // The wall reaches the axis and no further: a solid pin with no bore.
        (json!({"side": "inside", "thickness": 10}), 0.0, 10.0),
        (json!({"thickness": 20}), 0.0, 20.0),
    ] {
        let mut s = turned(&line, more.clone());
        let exact = PI * (outer * outer - inner * inner) * 15.0;
        is_body(&mut s, exact, Some([[-outer, 0.0, -outer], [outer, 15.0, outer]]), &more.to_string());
        let mut reopened = crate::unit::session_with_doc(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into());
        reopened.refresh();
        is_body(&mut reopened, exact, None, &more.to_string());
    }
}

/// Part of a turn, to one side, both or symmetric, is that part of the sleeve's 600 pi. A plane
/// through the axis square to the sketch stops it after a quarter.
#[test]
fn a_wall_turns_part_of_the_way() {
    let line = json!([[10, 0], [10, 15]]);
    for (more, degrees) in [
        (json!({"angle": 90}), 90.0),
        (json!({"angle": 120, "direction": "symmetric"}), 120.0),
        (json!({"angle": 30, "angle2": 60}), 90.0),
        (json!({"to": "YZ"}), 90.0),
    ] {
        let mut s = turned(&line, more.clone());
        is_body(&mut s, 600.0 * std::f64::consts::PI * degrees / 360.0, None, &more.to_string());
    }
}

/// Round ends add a disk of radius 1 whose centroid, with the wall's, stays 10 from the axis. A
/// cup's wall along (0, 0), (10, 0), (10, 15) turns to a floor 2 thick and a side 2 thick: mitred,
/// pi 11^2 16 - pi 9^2 14; a round corner loses what lies outside the quarter circle about (10, 0),
/// the square of 1 x 1 (centroid 10.5) less the quarter disk (centroid 10 + 4 / (3 pi)).
#[test]
fn a_turned_wall_takes_the_ends_and_corners_of_an_extruded_one() {
    use std::f64::consts::PI;
    let mut s = turned(&json!([[10, 0], [10, 15]]), json!({"wall_ends": "round"}));
    is_body(&mut s, 2.0 * PI * 10.0 * (30.0 + PI), Some([[-11.0, -1.0, -11.0], [11.0, 16.0, 11.0]]), "round ends");
    let cup = json!([[0, 0], [10, 0], [10, 15]]);
    let mitred = PI * (121.0 * 16.0 - 81.0 * 14.0);
    let mut s = turned(&cup, json!({}));
    is_body(&mut s, mitred, Some([[-11.0, -1.0, -11.0], [11.0, 15.0, 11.0]]), "a mitred cup");
    let lost = 2.0 * PI * (10.5 - PI / 4.0 * (10.0 + 4.0 / (3.0 * PI)));
    let mut s = turned(&cup, json!({"wall_corners": "round"}));
    is_body(&mut s, mitred - lost, None, "a cup with a round corner");
}

/// A wall along the outline of an area: a 4 x 6 rectangle 10 to 14 from the axis, 1 thick inside,
/// is a square tube bent into a ring, of area 24 - 8 and centroid 12.
#[test]
fn an_areas_outline_turns_into_a_hollow_ring() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [14, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", thin_turn(&json!({"profiles": [0], "thickness": 1, "side": "inside"})));
    no_errors(&s, "ring");
    is_body(&mut s, 2.0 * std::f64::consts::PI * 12.0 * 16.0, None, "ring");
}

/// The line the wall turns about is often drawn beside it: it is no part of the wall unless asked
/// for, and neither is the path of a sweep.
#[test]
fn the_axis_line_of_the_same_sketch_is_no_wall() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 15]], "ids": ["wall"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 15]], "ids": ["axis"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", thin_turn(&json!({"axis": "axis"})));
    no_errors(&s, "axis");
    assert_eq!(saved_thin(&s)["curves"], json!(["wall"]));
    is_body(&mut s, 600.0 * std::f64::consts::PI, None, "axis in the sketch");
}

/// A wall past the axis is refused, with how far it reaches and the thickness that is too large.
#[test]
fn a_wall_across_the_axis_says_which_thickness_is_too_large() {
    for (points, more, says) in [
        (json!([[10, 0], [10, 15]]), json!({"thickness": 22}), &["reaches 1 mm past", "its thickness of 22 mm is too large"][..]),
        (
            json!([[10, 0], [10, 15]]),
            json!({"side": "two_sides", "thickness": 12, "thickness2": 1}),
            &["reaches 2 mm past", "its thickness of 12 mm is too large"],
        ),
        (
            json!([[10, 15], [10, 0]]),
            json!({"side": "two_sides", "thickness": 1, "thickness2": 12}),
            &["reaches 2 mm past", "its second thickness of 12 mm is too large"],
        ),
        (json!([[-5, 0], [5, 3]]), json!({}), &["its curves cross the revolve axis"]),
        // A cup's floor starts on the axis, so its half circle always lies past it.
        (json!([[0, 0], [10, 0], [10, 15]]), json!({"wall_ends": "round"}), &["a round end of the wall", "reaches 1 mm past", "square ends"]),
    ] {
        let mut s = path_sketch(&points);
        let before = s.doc.to_json();
        let e = s.execute("solid.revolve", &thin_turn(&more)).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(says.iter().all(|say| e.contains(say)), "{points} {more}: {e}");
        assert_eq!(s.doc.to_json(), before, "{more}");
    }
}

/// An offset that folds onto itself is refused as Thin Extrude refuses it: an ellipse of 10 by 4
/// bends to a radius of 4^2 / 10 = 1.6 at its tips, less than a wall 2 thick inside it.
#[test]
fn a_wall_that_collapses_is_refused_by_every_command() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.ellipse", json!({"center": [30, 0], "major": [40, 0], "minor_radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Along"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, -10]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    for (id, own) in [
        ("solid.extrude", json!({"distance": 10})),
        ("solid.revolve", json!({"axis": "y"})),
        ("solid.sweep", json!({"path_sketch": "Along", "path": ["up"]})),
    ] {
        let wall = |thickness: f64| with(json!({"sketch": "Path", "thin": true, "thickness": thickness, "side": "inside"}), &own);
        let e = s.execute(id, &wall(2.0)).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("the wall is thicker than the radius of a curve it follows"), "{id}: {e}");
        assert_eq!(s.doc.to_json(), before, "{id}");
        let mut thinner = s.scratch();
        run(&mut thinner, id, wall(1.0));
        no_errors(&thinner, id);
    }
}

/// Every face a body's sides have, by name, the caps of a partial turn or of a path too.
fn side_names(s: &Session) -> Vec<String> {
    let world = s.world_state().unwrap();
    let mut names = solidcraft_doc::naming::face_names(world.bodies.first().unwrap()).to_vec();
    names.sort();
    names
}

/// The wall's faces are named by the curve and the side of it, as Thin Extrude's, whatever its
/// thickness; a sketch on its end keeps its face, and follows it when the wall gets thicker.
#[test]
fn a_turned_walls_faces_keep_their_names_when_it_gets_thicker() {
    let line = json!([[10, 0], [10, 15]]);
    let mut s = turned(&line, json!({"angle": 90}));
    let names = side_names(&s);
    for face in ["l1:left", "l1:right", "l1:start", "l1:end"] {
        let name = format!("F2:wall:{face}");
        assert_eq!(names.iter().filter(|n| **n == name).count(), 1, "{name} in {names:?}");
    }
    // On the ring at the wall's upper end, half way round the quarter turn.
    let turn = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    let at = [[turn, 15.0, turn], [turn, 15.0, -turn]].into_iter().find(|at| {
        let mut t = s.scratch();
        t.execute("sketch.create", &json!({"plane": {"face": at}, "name": "Try"})).is_ok()
    });
    sketch_on(&mut s, at.unwrap_or_else(|| panic!("no face at the wall's end")), "On");
    let (plane, _) = attached(&s, "On");
    run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thin": {"curves": ["l1"], "thickness": "4", "ends": "square"}}}));
    no_errors(&s, "4 mm");
    assert_eq!(side_names(&s), names);
    same_plane(&attached(&s, "On").0, &plane);
    close(volume(&mut s), std::f64::consts::PI * (144.0 - 64.0) * 15.0 / 4.0);
}

/// `Path` on XY swept along `Along`, on XZ: a line 40 up (`up`), or an arc of radius 20 that turns
/// a quarter toward x (`bend`); `rail` runs from (5, 0, 0) to (10, 0, 40).
fn along(points: &Value, path: &str, more: Value) -> Session {
    let mut s = path_sketch(points);
    let c = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    // The XZ sketch's y runs down world Z.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Along"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40]], "ids": ["up"]}));
    run(&mut s, "sketch.line", json!({"points": [[5, 0], [10, -40]], "ids": ["rail"]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [20.0 - c, -c], "end": [20, -20], "id": "bend"}));
    run(&mut s, "sketch.finish", json!({}));
    let p = json!({"sketch": "Path", "path_sketch": "Along", "path": [path], "thin": true, "thickness": 2, "operation": "new", "name": "Wall"});
    run(&mut s, "solid.sweep", with(p, &more));
    no_errors(&s, &format!("{points} {path} {more}"));
    s
}

/// Swept along a straight path a wall is the thin extrude of the same length: the same volume, by
/// hand for an L (10, then 8 square to it) in each location, and the same faces.
#[test]
fn a_wall_swept_along_a_line_is_the_thin_extrude_of_that_length() {
    use std::f64::consts::PI;
    let path = json!([[-5, 0], [5, 0], [5, 8]]);
    // The L turns left, its inside.
    for (more, area) in [
        (json!({}), 36.0),
        (json!({"side": "inside"}), 32.0),
        (json!({"side": "outside"}), 40.0),
        (json!({"side": "two_sides", "thickness": 0.5, "thickness2": 1.5}), 18.0 * 2.0 - 0.25 + 2.25),
        (json!({"wall_ends": "round"}), 36.0 + PI),
        (json!({"wall_corners": "round"}), 35.0 + PI / 4.0),
    ] {
        let mut swept = along(&path, "up", more.clone());
        is_body(&mut swept, area * 40.0, None, &more.to_string());
        let mut raised = path_sketch(&path);
        run(&mut raised, "sketch.create", json!({"plane": "XZ", "name": "Unused"}));
        run(&mut raised, "sketch.finish", json!({}));
        let p = json!({"sketch": "Path", "distance": 40, "thin": true, "thickness": 2, "name": "Wall"});
        run(&mut raised, "solid.extrude", with(p, &more));
        is_body(&mut raised, area * 40.0, None, &more.to_string());
        let walls = |s: &Session| wall_faces(s).into_keys().collect::<Vec<_>>();
        assert_eq!(walls(&swept), walls(&raised), "{more}");
    }
}

/// A wall 10 x 2 centred on the path keeps its area of 20 along a bend (its centroid goes 10 pi)
/// and through a twist; a rail that moves its end from 5 to 10 off the path scales it from 1 to 2.
#[test]
fn a_wall_sweeps_round_a_bend_with_a_twist_and_along_a_rail() {
    use std::f64::consts::PI;
    let line = json!([[-5, 0], [5, 0]]);
    for (path, more, exact) in [
        ("bend", json!({}), 200.0 * PI),
        ("up", json!({"twist": "90 deg"}), 800.0),
        ("up", json!({"scale": 0.5}), 800.0 * (1.0 + 0.5 + 0.25) / 3.0),
        ("up", json!({"rails": [{"sketch": "Along", "curves": ["rail"]}]}), 800.0 * (1.0 + 2.0 + 4.0) / 3.0),
    ] {
        let mut s = along(&line, path, more.clone());
        assert_eq!(body_count(&mut s), 1, "{path} {more}");
        let v = volume(&mut s);
        assert!((v - exact).abs() < 2e-3 * exact, "{path} {more}: {v} for {exact}");
        // Each side keeps the name it has along a line, and keeps it when the wall gets thicker.
        let names = side_names(&s);
        for face in ["l1:left", "l1:right", "l1:start", "l1:end"] {
            assert!(names.contains(&format!("F3:wall:{face}")), "{path} {more}: {face} in {names:?}");
        }
        run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thin": {"curves": ["l1"], "thickness": "3"}}}));
        no_errors(&s, &format!("{path} {more}"));
        assert_eq!(side_names(&s), names, "{path} {more}");
        let v = volume(&mut s);
        assert!((v - 1.5 * exact).abs() < 3e-3 * exact, "{path} {more}: {v} for {}", 1.5 * exact);
    }
}

/// A revolve and a sweep refuse what Thin Extrude refuses, and a design without a wall saves none.
#[test]
fn bad_walls_of_a_revolve_and_a_sweep_change_nothing() {
    let mut s = along(&json!([[4, 0], [4, 8]]), "up", json!({}));
    run(&mut s, "timeline.delete", json!({"features": ["Wall"]}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0]}));
    let before = s.doc.to_json();
    let revolve = json!({"axis": "y"});
    let sweep = json!({"path_sketch": "Along", "path": ["up"]});
    for (more, says) in [
        (json!({"thin": true, "thickness": 2, "curves": ["nope"]}), "no curve"),
        (json!({"thin": true}), "thickness"),
        (json!({"thin": true, "thickness": 2, "side": "two_sides"}), "thickness2"),
        (json!({"thin": true, "thickness": -1}), "thickness"),
        (json!({"thin": "yes", "thickness": 1}), "`thin`"),
        (json!({"thin": true, "thickness": 2, "wall_ends": "pointed"}), "unknown wall ends `pointed`"),
        (json!({"thin": true, "thickness": 2, "sketch": null, "face": [42, 2, 5]}), "it takes no `face`"),
    ] {
        for (id, own) in [("solid.revolve", &revolve), ("solid.sweep", &sweep)] {
            let p = with(with(json!({"sketch": "Path"}), own), &more);
            let e = s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(says), "{id} {p}: {e}");
            assert_eq!(s.doc.to_json(), before, "{id} {p}");
        }
    }
    let mut s = Session::default();
    rectangle(&mut s);
    run(&mut s, "solid.revolve", json!({"sketch": "Outline", "axis": "y", "operation": "new"}));
    assert!(!s.doc.to_json().contains("\"thin\""));
}

#[test]
fn hostile_walls_of_a_revolve_and_a_sweep_never_panic() {
    let keys = ["curves", "thickness", "thickness2", "side", "wall_ends", "wall_corners", "thin"];
    let s = along(&json!([[4, 0], [4, 8]]), "up", json!({}));
    let wall = json!({"sketch": "Path", "thin": true, "thickness": 2, "side": "two_sides", "thickness2": 1});
    for v in crate::tests::hostile_values().into_iter().chain([json!(1e9), json!(1e-9), json!("1e6 m"), json!(["l1", "l1", "l1"])]) {
        for k in keys {
            for (id, own) in [("solid.revolve", json!({"axis": "y"})), ("solid.sweep", json!({"path_sketch": "Along", "path": ["up"]}))] {
                let mut p = with(wall.clone(), &own);
                p[k] = v.clone();
                if let Err(crate::EngineError::Internal(id, msg)) = s.scratch().execute(id, &p) {
                    panic!("{id} {p}: {msg}");
                }
            }
        }
    }
}
