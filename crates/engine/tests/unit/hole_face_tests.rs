//! A hole placed on a face follows that face along the hole's axis, never sideways: when the face
//! moves the hole moves with it, and when the face no longer reaches the place the hole stays
//! where it was put and says so instead of sliding to the face's nearest point.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::naming;
use solidcraft_geom::Vec3Geom;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn change(s: &mut Session, name: &str, expression: &str) {
    run(s, "parameters.change", json!({"name": name, "expression": expression}));
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// Whether the model holds material at (x, y, z).
fn solid_at(s: &Session, x: f64, y: f64, z: f64) -> bool {
    s.model.state().bodies.iter().any(|b| b.body.classify_point(Vec3::new(x, y, z)).unwrap() == solidcraft_kernel::PointClass::Inside)
}

/// What the hole feature says (its error and its warning); empty when it is silent.
fn said(s: &Session, feature: &str) -> String {
    let id = s.doc.find_feature(feature).unwrap().id;
    let r = s.model.result(id).unwrap();
    format!("{}{}", r.error.clone().unwrap_or_default(), r.warning.clone().unwrap_or_default())
}

/// A valid counterbore cannot be checked against a made-up through-all depth after its body
/// disappears. Report the missing body, and recover the hole when the deletion is undone.
#[test]
fn a_hole_without_its_body_reports_the_missing_body_and_recovers_on_undo() {
    for command in ["timeline.delete", "timeline.suppress"] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 6, "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 6, "name": "HolePts"}));
        run(&mut s, "sketch.point", json!({"point": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.hole",
            json!({"sketch": "HolePts", "diameter": 3.4, "type": "counterbore", "cb_diameter": 6.5, "cb_depth": 3.3, "name": "Hole"}),
        );
        assert_eq!(said(&s, "Hole"), "");
        let drilled_volume = volume(&mut s);
        run(&mut s, command, json!({"feature": "Plate"}));
        assert!(s.model.state().bodies.is_empty());
        assert_eq!(said(&s, "Hole"), "there is no body to cut or intersect", "{command}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(said(&s, "Hole"), "");
        assert_eq!(s.model.state().bodies.len(), 1);
        near(volume(&mut s), drilled_volume);
        run(&mut s, "edit.redo", json!({}));
        assert!(s.model.state().bodies.is_empty());
        assert_eq!(said(&s, "Hole"), "there is no body to cut or intersect", "{command} after redo");
    }
}

#[test]
fn a_hole_the_face_no_longer_reaches_stays_where_it_was_placed_and_says_so() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "length", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": "length", "width": 50, "height": 20, "name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [80, 25, 20], "diameter": "6 mm", "name": "Hole"}));
    // The bore is at x = 80, 3 mm either way.
    let drilled_at_80 = |s: &Session| !solid_at(s, 80.0, 25.0, 10.0) && solid_at(s, 76.0, 25.0, 10.0) && solid_at(s, 84.0, 25.0, 10.0);
    assert!(drilled_at_80(&s));
    // Longer: the place is still on the top face, and the hole stays at x = 80.
    change(&mut s, "length", "150 mm");
    assert_eq!(said(&s, "Hole"), "");
    assert!(drilled_at_80(&s));
    // Shorter than the place: nothing is drilled at the new end, and the hole says why. A hole
    // moved to the face's nearest point would cut half a hole there (59 717 mm³ left).
    change(&mut s, "length", "60 mm");
    let left = volume(&mut s);
    assert!((left - 60_000.0).abs() < 1.0, "half a hole was cut at the plate's end: {left} mm³ of 60000");
    let msg = said(&s, "Hole");
    assert!(msg.contains("no longer on face") && msg.contains("[80, 25, 20]"), "{msg}");
    // Long again: the hole is back where it was put, with no message.
    change(&mut s, "length", "100 mm");
    assert_eq!(said(&s, "Hole"), "");
    assert!(drilled_at_80(&s));
}

#[test]
fn a_hole_placed_by_expressions_is_checked_where_they_evaluate_now_not_where_it_was_made() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "100 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 40, "height": 10, "center": [0, 0, 5], "name": "Plate", "body_name": "Plate"}));
    // A window cut that moves with L: at L = 100 it spans x -5..25, at L = 180 it spans 35..65.
    run(
        &mut s,
        "solid.box",
        json!({"length": 30, "width": 20, "height": 20, "center": ["L/2 - 40", 0, 5], "operation": "cut", "targets": ["Plate"], "name": "Window"}),
    );
    run(&mut s, "solid.hole", json!({"position": ["L/2 - 10", 0, 10], "diameter": 5, "name": "Hole"}));
    assert_eq!(said(&s, "Hole"), "");
    // The hole follows to x = 80, which is on the top face. Its made-at point, x = 40, now lies
    // in the window: the hole must not say it stayed where it was placed.
    change(&mut s, "L", "180 mm");
    assert!(!solid_at(&s, 80.0, 0.0, 5.0) && solid_at(&s, 75.0, 0.0, 5.0), "the bore is at x = 80");
    assert_eq!(said(&s, "Hole"), "");
}

#[test]
fn a_slanted_hole_stays_on_its_axis_when_its_face_moves() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "height", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": "height", "name": "Block"}));
    // Entering the top face at x = 20, running on in x as it goes down: 1 across for every 2 down.
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "direction": [1, 0, -2], "diameter": "2 mm", "name": "Hole"}));
    // The axis is the line through the place along the direction, whatever the height of the block:
    // x = 20 + (20 - z) / 2. At mid-height the bore is empty on it and solid 3 mm to either side
    // (the bore is about 2.2 mm wide there).
    let on_axis = |s: &Session, h: f64| {
        let (x, z) = (20.0 + (20.0 - h / 2.0) / 2.0, h / 2.0);
        assert!(!solid_at(s, x, 15.0, z), "block height {h}: the bore should pass through x = {x} at z = {z}");
        assert!(solid_at(s, x - 3.0, 15.0, z) && solid_at(s, x + 3.0, 15.0, z), "block height {h}: material 3 mm beside the axis");
        // (The kernel may note a boolean retry for a slanted bore; the hole's place is on its face.)
        assert!(!said(s, "Hole").contains("no longer on face"), "block height {h}: {}", said(s, "Hole"));
    };
    on_axis(&s, 20.0);
    // Taller: the top face moves up. Moved to the face's nearest point the hole would slide
    // sideways onto another axis (5 mm further along x at mid-height); along its axis it enters
    // higher up the same line.
    change(&mut s, "height", "30 mm");
    on_axis(&s, 30.0);
    // Lower: the same line enters further along.
    change(&mut s, "height", "12 mm");
    on_axis(&s, 12.0);
}

/// Where the flat bottom of a hole drilled from `start` along unit `dir` lies, read exactly: a ray
/// parallel to the axis, 1 mm off it (inside the Ø6 bore), fired from 5 mm before the start, meets
/// the bottom first.
fn bore_bottom(s: &Session, start: Vec3, dir: Vec3) -> Vec3 {
    let side = if dir.z.abs() < 0.9 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(1.0, 0.0, 0.0) };
    let off = dir.cross(side).normalized().unwrap();
    let from = start - dir * 5.0 + off;
    let hits: Vec<Vec3> = s.model.state().bodies.iter().filter_map(|b| b.body.fire_ray(from, dir).unwrap()).map(|h| h.point).collect();
    assert_eq!(hits.len(), 1, "one body under the hole: {hits:?}");
    hits[0] - off
}

/// #20741: a hole on a curved face starts on the face's exact surface, not on the display mesh's
/// facet under the pick. Each case is a place on the exact surface with a direction whose line
/// meets the surface there: a Ø6 × 8 flat hole's bottom is then exactly 8 along the axis from it.
/// Drilled from the facet instead, a radial hole in a Ø40 cylinder started up to 0.0235 mm inside
/// the surface and went 8.0235 deep from it.
#[test]
fn a_hole_on_a_curved_face_starts_on_the_exact_surface() {
    let deg = |a: f64| a.to_radians();
    type Make = fn(&mut Session);
    let cylinder: Make = |s| {
        run(s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Part"}));
    };
    // Radius 15 at z = 0 to 5 at z = 20: radius 10 at z = 10.
    let cone: Make = |s| {
        run(s, "solid.cone", json!({"radius": 15, "top_radius": 5, "height": 20, "body_name": "Part"}));
    };
    let sphere: Make = |s| {
        run(s, "solid.sphere", json!({"radius": 20, "center": [0, 0, 0], "body_name": "Part"}));
    };
    let mut cases: Vec<(&str, Make, Vec3, Vec3)> = Vec::new();
    for a in [1.3, 4.0, 7.7, 33.0] {
        let (c, s) = (deg(a).det_cos(), deg(a).det_sin());
        // Radial into the Ø40 cylinder at mid-height.
        cases.push(("cylinder", cylinder, Vec3::new(20.0 * c, 20.0 * s, 20.0), Vec3::new(-c, -s, 0.0)));
        // Radial (square to the cone's axis) into the cone at z = 10, where its radius is 10.
        cases.push(("cone", cone, Vec3::new(10.0 * c, 10.0 * s, 10.0), Vec3::new(-c, -s, 0.0)));
        // Towards the centre of the R20 sphere, 25° above its equator.
        let (ce, se) = (deg(25.0).det_cos(), deg(25.0).det_sin());
        let u = Vec3::new(ce * c, ce * s, se);
        cases.push(("sphere", sphere, u * 20.0, -u));
    }
    for (what, make, start, dir) in cases {
        let mut s = crate::session();
        make(&mut s);
        run(
            &mut s,
            "solid.hole",
            json!({"position": [start.x, start.y, start.z], "direction": [dir.x, dir.y, dir.z], "diameter": 6, "depth": 8, "name": "Hole"}),
        );
        assert_eq!(said(&s, "Hole"), "", "{what} at {start:?}");
        let bottom = bore_bottom(&s, start, dir);
        let expected = start + dir * 8.0;
        assert!(
            bottom.dist(expected) < 1e-6,
            "{what} at {start:?}: the bore's bottom is at {bottom:?}, not {expected:?}, 8 along the axis from the exact surface"
        );
    }
}

/// #20741 for holes at sketch points: from a sketch on the plane y = -30 in front of the Ø40
/// cylinder about z, a point at x = 20 sin a drills along +y into the cylinder's side, which it
/// meets at y = -20 cos a. Each Ø6 × 8 hole's flat bottom is 8 further, at y = 8 - 20 cos a.
#[test]
fn holes_at_sketch_points_start_on_a_curved_faces_exact_surface() {
    let angles = [1.3_f64, 4.0, 7.7, 33.0];
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Part"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Pts"}));
    // One point a quarter of the height up for each angle, apart so the bores stay clear.
    let ids: Vec<String> = angles.iter().enumerate().map(|(i, _)| format!("p{i}")).collect();
    let at: Vec<Vec3> = angles
        .iter()
        .enumerate()
        .map(|(i, a)| Vec3::new(20.0 * a.to_radians().det_sin() * if i % 2 == 0 { 1.0 } else { -1.0 }, 0.0, 5.0 + 10.0 * i as f64))
        .collect();
    for (id, p) in ids.iter().zip(&at) {
        run(&mut s, "sketch.point", json!({"point": [p.x, p.z], "id": id}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ids, "diameter": 6, "depth": 8, "name": "Hole"}));
    assert_eq!(said(&s, "Hole"), "");
    let dir = Vec3::new(0.0, 1.0, 0.0);
    for p in at {
        let start = Vec3::new(p.x, -(400.0 - p.x * p.x).sqrt(), p.z);
        let bottom = bore_bottom(&s, start, dir);
        let expected = start + dir * 8.0;
        assert!(bottom.dist(expected) < 1e-6, "the hole at x = {}: the bore's bottom is at {bottom:?}, not {expected:?}", p.x);
    }
}

/// #20741 as reported: a place picked on the display mesh lies on a facet, a chord of the round
/// face up to the display sag inside it (x = 19.97655 on the Ø40 cylinder). Given that place, a
/// radial Ø6 × 8 hole still starts where its axis meets the exact surface, radius 20, and its
/// bottom is at radius 12. Placed from 0.02345 mm to 0.001 mm inside the surface: within the
/// body's display tolerance, so within reach of the face.
#[test]
fn a_hole_placed_on_a_curved_faces_display_facet_starts_on_the_exact_surface() {
    for inside in [0.023_45, 0.02, 0.001] {
        for a in [1.3_f64, 33.0] {
            let (c, sn) = (a.to_radians().det_cos(), a.to_radians().det_sin());
            let u = Vec3::new(c, sn, 0.0);
            let placed = Vec3::new(0.0, 0.0, 20.0) + u * (20.0 - inside);
            let dir = u * -1.0;
            let mut s = crate::session();
            run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Part"}));
            run(
                &mut s,
                "solid.hole",
                json!({"position": [placed.x, placed.y, placed.z], "direction": [dir.x, dir.y, dir.z], "diameter": 6, "depth": 8, "name": "Hole"}),
            );
            assert_eq!(said(&s, "Hole"), "", "{inside} inside at {a}°");
            let start = Vec3::new(0.0, 0.0, 20.0) + u * 20.0;
            let bottom = bore_bottom(&s, start, dir);
            let expected = Vec3::new(0.0, 0.0, 20.0) + u * 12.0;
            assert!(
                bottom.dist(expected) < 1e-6,
                "placed {inside} inside at {a}°: the bore's bottom is at {bottom:?} (radius {}), not radius 12, 8 deep from the exact surface",
                (bottom.x * bottom.x + bottom.y * bottom.y).sqrt()
            );
            // Where `hole_start` (the Edit Hole dialog's seed too) puts the place on the cylinder
            // before the hole is cut.
            run(&mut s, "timeline.suppress", json!({"feature": "Hole"}));
            let f = s.doc.find_feature("Hole").unwrap().clone();
            let start_at = solidcraft_doc::hole_start(&s.model.state(), &f, placed, dir);
            assert!(start_at.dist(start) < 1e-6, "placed {inside} inside at {a}°: hole_start is {start_at:?}, not {start:?}");
        }
    }
}

/// The same place picked inside the surface, with an oblique axis (radial component 0.1, the rest
/// along the face): the axis meets the exact surface about 0.19 mm behind the place, more than the
/// 0.02 mm gap the place is inside the surface. The start is still where the axis meets it.
#[test]
fn an_oblique_axis_from_a_place_inside_a_curved_face_starts_on_the_exact_surface() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Part"}));
    let (u, w) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    let placed = Vec3::new(0.0, 0.0, 20.0) + u * 19.98;
    let dir = (u * -0.1 + w * (1.0 - 0.01_f64).sqrt()).normalized().unwrap();
    run(
        &mut s,
        "solid.hole",
        json!({"position": [placed.x, placed.y, placed.z], "direction": [dir.x, dir.y, dir.z], "diameter": 2, "depth": 2, "name": "Hole"}),
    );
    run(&mut s, "timeline.suppress", json!({"feature": "Hole"}));
    let f = s.doc.find_feature("Hole").unwrap().clone();
    let start = solidcraft_doc::hole_start(&s.model.state(), &f, placed, dir);
    // The axis meets the cylinder where |(placed - axis) + t dir| = 20, the nearer root.
    let rel = placed - Vec3::new(0.0, 0.0, 20.0);
    let (b, c) = (rel.dot(dir), rel.dot(rel) - 400.0);
    let t = -b - (b * b - c).sqrt();
    let expected = placed + dir * t;
    assert!(t.abs() > 0.1, "the meeting lies well beyond the 0.02 gap: {t}");
    assert!(start.dist(expected) < 1e-6, "hole_start is {start:?}, not {expected:?}");
}

/// A hole whose axis runs along its face: placed on the Ø40 cylinder's side at 33° (z = 30), or
/// exactly on its top rim (z = 40), drilled straight down. The axis lies on the side (a ruling),
/// so the side meets it at no single place; the hole starts where it was placed, silently, with no
/// note that the axis "could not be met". Ø6 × 8: the bore is empty 1 mm in from the rim
/// over its depth and the body is solid 2 mm below its bottom.
#[test]
fn a_hole_whose_axis_runs_along_its_face_starts_where_it_was_placed_silently() {
    let (c, sn) = (33f64.to_radians().det_cos(), 33f64.to_radians().det_sin());
    let dir = Vec3::new(0.0, 0.0, -1.0);
    for z in [30.0, 40.0] {
        let placed = Vec3::new(20.0 * c, 20.0 * sn, z);
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Part"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [placed.x, placed.y, placed.z], "direction": [dir.x, dir.y, dir.z], "diameter": 6, "depth": 8, "name": "Hole"}),
        );
        assert_eq!(said(&s, "Hole"), "", "placed at z = {z}");
        let (x, y) = (19.0 * c, 19.0 * sn);
        assert!(!solid_at(&s, x, y, z - 1.0) && !solid_at(&s, x, y, z - 7.0), "placed at z = {z}: the bore is drilled");
        assert!(solid_at(&s, x, y, z - 10.0), "placed at z = {z}: solid below the bore's bottom");
        run(&mut s, "timeline.suppress", json!({"feature": "Hole"}));
        let f = s.doc.find_feature("Hole").unwrap().clone();
        let start_at = solidcraft_doc::hole_start(&s.model.state(), &f, placed, dir);
        assert!(start_at.dist(placed) < 1e-9, "placed at z = {z}: hole_start is {start_at:?}, not {placed:?}");
    }
}

// Hole centres on a sketch drill into the material whichever way the sketch plane faces. Base
// part: a 40 x 40 x 20 box at z 0..20 (32000 mm³).

fn box_part(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "name": "Part"}));
}

/// A sketch named `Pts` on the XY plane lifted to `z`, holding the given points (ids p0, p1, ...).
fn points_sketch(s: &mut Session, z: f64, at: &[[f64; 2]]) -> Vec<String> {
    let plane = if z == 0.0 { json!("XY") } else { json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}) };
    run(s, "sketch.create", json!({"plane": plane, "name": "Pts"}));
    let ids: Vec<String> = (0..at.len()).map(|i| format!("pt{z}_{i}").replace(['-', '.'], "m")).collect();
    for (id, p) in ids.iter().zip(at) {
        run(s, "sketch.point", json!({"point": p, "id": id}));
    }
    run(s, "sketch.finish", json!({}));
    ids
}

fn drill(s: &mut Session, ids: &[String], extra: Value) {
    let mut p = json!({"sketch": "Pts", "points": ids, "diameter": 10, "name": "H"});
    if let (Some(m), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        m.extend(e.clone());
    }
    run(s, "solid.hole", p);
}

fn removed(s: &mut Session) -> f64 {
    32_000.0 - volume(s)
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1.0, "{a} vs {b}");
}

const CB: fn() -> Value = || json!({"type": "counterbore", "diameter": 6, "cb_diameter": 12, "cb_depth": 3, "depth": 10});

#[test]
fn sketch_under_the_part_drills_up_into_it() {
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 0.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, json!({"depth": 8}));
    near(removed(&mut s), 628.3);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0) && solid_at(&s, 20.0, 20.0, 10.0));
}

#[test]
fn a_hole_on_a_sketch_alone_skips_arc_centres() {
    // A rounded corner's arc centre is the arc's geometry, not a hole site (#18429): only the
    // stand-alone point drills, one Ø10 x 8 hole (628.3 mm³).
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [5, 5], "start": [0, 5], "end": [5, 0]}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "mine"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": 10, "depth": 8, "name": "H"}));
    near(removed(&mut s), 628.3);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0) && solid_at(&s, 5.0, 5.0, 4.0));
}

#[test]
fn a_hole_on_a_sketch_alone_skips_a_construction_rectangles_centre() {
    // A construction rectangle's centre is reference geometry, not a hole site (#18429): only the
    // stand-alone point drills, one Ø10 x 8 hole (628.3 mm³).
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [8, 8], "corner": [12, 12], "construction": true}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "mine"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": 10, "depth": 8, "name": "H"}));
    near(removed(&mut s), 628.3);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0) && solid_at(&s, 8.0, 8.0, 4.0));
}

#[test]
fn a_hole_on_a_sketch_alone_drills_a_point_at_a_lone_construction_lines_midpoint() {
    // Only a whole construction rectangle makes its centre reference geometry: a point held at the
    // midpoint of one construction line is still a hole site, one Ø10 x 8 hole (628.3 mm³).
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.line", json!({"points": [[15, 20], [25, 20]], "construction": true, "ids": ["guide"]}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "mine"}));
    run(&mut s, "sketch.constraint.midpoint", json!({"point": "mine", "line": "guide"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": 10, "depth": 8, "name": "H"}));
    near(removed(&mut s), 628.3);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0));
}

#[test]
fn a_hole_on_a_sketch_alone_drills_a_rectangle_centre_with_a_regular_diagonal() {
    // A construction rectangle whose second diagonal is regular geometry is not all reference:
    // its centre drills, with the stand-alone point, two Ø10 x 8 holes (1256.6 mm³).
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    let r = run(&mut s, "sketch.rectangle.center", json!({"center": [8, 8], "corner": [12, 12], "construction": true}));
    // the four edges come first; the diagonals follow them, the second one last
    assert_eq!(r["curves"], json!(["l1", "l2", "l3", "l4"]), "{r}");
    run(&mut s, "sketch.construction", json!({"curves": ["l6"], "value": false}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "mine"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": 10, "depth": 8, "name": "H"}));
    near(removed(&mut s), 1256.6);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0) && !solid_at(&s, 8.0, 8.0, 4.0));
}

fn measure_volume_and_com(s: &mut Session) -> (f64, [f64; 3]) {
    let m = run(s, "inspect.measure", json!({}));
    let v = m["total"]["volume_mm3"].as_f64().unwrap();
    let c = m["bodies"][0]["center_of_mass"].as_array().unwrap();
    (v, [c[0].as_f64().unwrap(), c[1].as_f64().unwrap(), c[2].as_f64().unwrap()])
}

/// Exact volume and centre of mass of a box plate with `holes` vertical Ø`diameter` through-holes
/// centered at `hole_xy`: `V_plate - sum(V_hole)` and `(V_plate * plate_com - sum(V_hole * hole_com)) / V`.
fn assert_plate_with_through_holes(s: &mut Session, plate_dims: [f64; 3], plate_com: [f64; 3], diameter: f64, hole_xy: &[[f64; 2]], context: &str) {
    let v_plate = plate_dims[0] * plate_dims[1] * plate_dims[2];
    let r = diameter * 0.5;
    let v_hole = std::f64::consts::PI * r * r * plate_dims[2];
    let n = hole_xy.len() as f64;
    let v_expected = v_plate - n * v_hole;
    let sum_x: f64 = hole_xy.iter().map(|p| p[0]).sum();
    let sum_y: f64 = hole_xy.iter().map(|p| p[1]).sum();
    let com_expected = [(v_plate * plate_com[0] - v_hole * sum_x) / v_expected, (v_plate * plate_com[1] - v_hole * sum_y) / v_expected, plate_com[2]];
    let (v_actual, com_actual) = measure_volume_and_com(s);
    assert!((v_actual - v_expected).abs() < 1.0, "{context}: volume {v_actual:.4} vs analytical {v_expected:.4} (1 hole = {v_hole:.4})");
    for (axis, (a, e)) in com_actual.iter().zip(com_expected.iter()).enumerate() {
        assert!((a - e).abs() < 1e-2, "{context}: CoM axis {axis} = {a:.5} vs analytical {e:.5} (actual {com_actual:?}, expected {com_expected:?})");
    }
    for [hx, hy] in hole_xy {
        assert!(!solid_at(s, *hx, *hy, plate_com[2]), "{context}: expected hole at ({hx}, {hy})");
    }
}

/// a circular pattern's centre point is reference geometry, not a hole site, so `solid.hole`
/// from a sketch (with `points` omitted) drills only the `N` patterned points around `[0, 0]` or `[cx, cy]`.
#[test]
fn a_hole_on_a_sketch_alone_skips_circular_pattern_centre_for_points() {
    let diameter = 4.0;
    // Case A: pattern centred at [0, 0] on a symmetric plate.
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
        run(&mut s, "sketch.point", json!({"point": [10, 0], "id": "seed"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [0, 0], "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "");
        let holes = [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]];
        assert_plate_with_through_holes(&mut s, [40.0, 40.0, 10.0], [0.0, 0.0, 5.0], diameter, &holes, "origin centre");
        assert!(solid_at(&s, 0.0, 0.0, 5.0), "origin pattern centre [0, 0] must remain solid");
    }

    // Case B: pattern centred off-origin at [22, 18] on a [0..60] x [0..40] x [0..10] plate.
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
        run(&mut s, "sketch.point", json!({"point": [32, 18], "id": "seed"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [22, 18], "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "");
        let holes = [[32.0, 18.0], [22.0, 28.0], [12.0, 18.0], [22.0, 8.0]];
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "off-origin centre");
        assert!(solid_at(&s, 22.0, 18.0, 5.0), "off-origin pattern centre [22, 18] must remain solid");
    }
}

/// circular pattern of a `sketch.circle.center` drills only the `N` circle centres, not the pattern centre.
#[test]
fn a_hole_on_a_sketch_alone_skips_circular_pattern_centre_for_circles() {
    let mut s = crate::session();
    let (cx, cy, radius, diameter) = (24.0, 22.0, 10.0, 4.0);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Circles"}));
    run(&mut s, "sketch.circle.center", json!({"center": [cx + radius, cy], "radius": 2, "id": "c1"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["c1"], "center": [cx, cy], "count": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Circles", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    let holes: Vec<[f64; 2]> = (0..3)
        .map(|k| {
            let a = std::f64::consts::TAU * (k as f64) / 3.0;
            [cx + radius * a.det_cos(), cy + radius * a.det_sin()]
        })
        .collect();
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "patterned circles");
    assert!(solid_at(&s, cx, cy, 5.0), "circular pattern centre ({cx}, {cy}) must remain solid");
}

/// changing a parameter driving pattern radius and reopening from JSON keeps only the `N`
/// patterned holes drilled and leaves the pattern's centre point solid.
#[test]
fn a_hole_on_a_sketch_alone_skips_pattern_centre_across_parameter_change_and_reopen() {
    let mut s = crate::session();
    let (cx, cy, diameter) = (22.0, 18.0, 4.0);
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "8 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": ["22 mm + R", "18 mm"], "id": "seed"}));
    let pat = run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [cx, cy], "count": 4}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": pat["center"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");

    let check = |session: &mut Session, r: f64, label: &str| {
        let holes = [[cx + r, cy], [cx, cy + r], [cx - r, cy], [cx, cy - r]];
        assert_plate_with_through_holes(session, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, label);
        assert!(solid_at(session, cx, cy, 5.0), "{label}: pattern centre ({cx}, {cy}) must remain solid");
    };

    check(&mut s, 8.0, "initial R=8");

    change(&mut s, "R", "12 mm");
    assert_eq!(said(&s, "H"), "");
    assert!(solid_at(&s, cx + 8.0, cy, 5.0), "previous hole site at R=8 must heal");
    check(&mut s, 12.0, "edited R=12");

    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut reopened, 12.0, "reopened R=12");

    change(&mut reopened, "R", "6 mm");
    assert_eq!(said(&reopened, "H"), "");
    assert!(solid_at(&reopened, cx + 12.0, cy, 5.0), "previous hole site at R=12 must heal after reopen");
    check(&mut reopened, 6.0, "reopened R=6");
}

/// a standalone non-pattern-centre point in the same sketch as a circular pattern still
/// drills alongside the `N` patterned holes, while the pattern centre stays solid.
#[test]
fn a_hole_on_a_sketch_alone_drills_standalone_point_without_pattern_centre() {
    let mut s = crate::session();
    let (cx, cy, radius, diameter) = (16.0, 18.0, 10.0, 4.0);
    let extra = [50.0, 30.0];
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [cx + radius, cy], "id": "seed"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [cx, cy], "count": 3}));
    run(&mut s, "sketch.point", json!({"point": extra, "id": "extra"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    let mut holes: Vec<[f64; 2]> = (0..3)
        .map(|k| {
            let a = std::f64::consts::TAU * (k as f64) / 3.0;
            [cx + radius * a.det_cos(), cy + radius * a.det_sin()]
        })
        .collect();
    holes.push(extra);
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "pattern + standalone");
    assert!(solid_at(&s, cx, cy, 5.0), "pattern centre ({cx}, {cy}) must remain solid");
}

/// Explicitly passing `points` on `solid.hole` still drills every named sketch point.
#[test]
fn a_hole_on_a_sketch_with_explicit_points_drills_named_points() {
    let mut s = crate::session();
    let diameter = 4.0;
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "ctr"}));
    run(&mut s, "sketch.point", json!({"point": [32, 20], "id": "seed"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": "ctr", "count": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["ctr", "seed"], "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &[[20.0, 20.0], [32.0, 20.0]], "explicit points");
}

/// a circular pattern whose `center` names a `sketch.point` ("ctr") still treats that
/// centre as pattern reference geometry when `solid.hole` runs with `sketch` alone.
#[test]
fn a_hole_on_a_sketch_alone_skips_named_circular_pattern_centre_point() {
    let mut s = crate::session();
    let (cx, cy, radius, diameter) = (20.0, 20.0, 10.0, 4.0);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [cx, cy], "id": "ctr"}));
    run(&mut s, "sketch.point", json!({"point": [cx + radius, cy], "id": "seed"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": "ctr", "count": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    let holes = [[cx + radius, cy], [cx, cy + radius], [cx - radius, cy], [cx, cy - radius]];
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "named pattern centre");
    assert!(solid_at(&s, cx, cy, 5.0), "named pattern centre ({cx}, {cy}) must remain solid");
}

/// when a regular (non-construction) `hub` circle sits at `[cx, cy]` and outer hole
/// circles are patterned around `"hub.center"`, `solid.hole` with `sketch` alone drills all `N + 1` circles.
#[test]
fn a_hole_on_a_sketch_alone_drills_regular_hub_circle_at_pattern_centre() {
    let mut s = crate::session();
    let (cx, cy, radius, diameter) = (24.0, 22.0, 10.0, 4.0);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Circles"}));
    run(&mut s, "sketch.circle.center", json!({"center": [cx, cy], "radius": 2, "id": "hub"}));
    run(&mut s, "sketch.circle.center", json!({"center": [cx + radius, cy], "radius": 2, "id": "bolt"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["bolt"], "center": "hub.center", "count": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Circles", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    let mut holes: Vec<[f64; 2]> = (0..3)
        .map(|k| {
            let a = std::f64::consts::TAU * (k as f64) / 3.0;
            [cx + radius * a.det_cos(), cy + radius * a.det_sin()]
        })
        .collect();
    holes.push([cx, cy]);
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "regular hub + bolts");
}

/// an authored regular (non-construction) ellipse whose centre is named as the
/// circular pattern's centre (`"e1.center"`) must still drill, alongside all `N` patterned sites,
/// across undo/redo and JSON save/reopen.
#[test]
fn a_hole_on_a_sketch_alone_drills_regular_ellipse_at_pattern_centre() {
    let mut s = crate::session();
    let (cx, cy, radius, diameter) = (20.0, 20.0, 10.0, 4.0);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hub"}));
    let ell = run(&mut s, "sketch.ellipse", json!({"center": [cx, cy], "major": [cx + 4.0, cy], "minor_radius": 3}));
    let ell_id = ell["curves"][0].as_str().unwrap();
    assert_eq!(ell_id, "e1");
    run(&mut s, "sketch.point", json!({"point": [cx + radius, cy], "id": "seed"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": format!("{ell_id}.center"), "count": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Hub", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");

    let holes = [[cx + radius, cy], [cx, cy + radius], [cx - radius, cy], [cx, cy - radius], [cx, cy]];
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "regular ellipse + e1.center");

    run(&mut s, "edit.undo", json!({}));
    let (v_undone, _) = measure_volume_and_com(&mut s);
    assert!((v_undone - 24_000.0).abs() < 1e-6, "undo must restore plate volume: {v_undone}");
    assert!(solid_at(&s, cx, cy, 5.0) && solid_at(&s, cx + radius, cy, 5.0), "undo must restore solid at all hole sites");

    run(&mut s, "edit.redo", json!({}));
    assert_eq!(said(&s, "H"), "");
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "regular ellipse after redo");

    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(said(&reopened, "H"), "");
    assert_plate_with_through_holes(&mut reopened, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "regular ellipse after reopen");
}

/// an authored regular ellipse at `[cx, cy]` combined with a circular pattern whose
/// `center` is given as coordinates `[cx, cy]` drills all `N + 1` holes without double-drilling.
#[test]
fn a_hole_on_a_sketch_alone_drills_regular_ellipse_at_coordinate_pattern_centre() {
    let mut s = crate::session();
    let (cx, cy, radius, diameter) = (24.0, 22.0, 10.0, 4.0);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hub"}));
    run(&mut s, "sketch.ellipse", json!({"center": [cx, cy], "major": [cx + 4.0, cy], "minor_radius": 3}));
    run(&mut s, "sketch.point", json!({"point": [cx + radius, cy], "id": "seed"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [cx, cy], "count": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Hub", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    let mut holes: Vec<[f64; 2]> = (0..3)
        .map(|k| {
            let a = std::f64::consts::TAU * (k as f64) / 3.0;
            [cx + radius * a.det_cos(), cy + radius * a.det_sin()]
        })
        .collect();
    holes.push([cx, cy]);
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "regular ellipse + coordinate pattern centre");
}

/// a construction ellipse (via `construction: true` or `sketch.construction`) centred
/// on the circular pattern's centre (whether named `"e1.center"` or given as `[cx, cy]`) drills
/// only the `N` outer holes and leaves the centre solid, symmetric with construction bolt circles.
#[test]
fn a_hole_on_a_sketch_alone_skips_construction_ellipse_pattern_centre() {
    let (cx, cy, radius, diameter) = (24.0, 22.0, 10.0, 4.0);
    let holes: Vec<[f64; 2]> = (0..3)
        .map(|k| {
            let a = std::f64::consts::TAU * (k as f64) / 3.0;
            [cx + radius * a.det_cos(), cy + radius * a.det_sin()]
        })
        .collect();

    for (label, ctor_flag, toggle_via_cmd, named_center) in [
        ("construction:true + e1.center", true, false, true),
        ("construction:true + [cx, cy]", true, false, false),
        ("sketch.construction + e1.center", false, true, true),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hub"}));
        let ell = run(&mut s, "sketch.ellipse", json!({"center": [cx, cy], "major": [cx + 4.0, cy], "minor_radius": 3, "construction": ctor_flag}));
        let ell_id = ell["curves"][0].as_str().unwrap();
        if toggle_via_cmd {
            run(&mut s, "sketch.construction", json!({"curves": [ell_id], "value": true}));
        }
        run(&mut s, "sketch.point", json!({"point": [cx + radius, cy], "id": "seed"}));
        let center = if named_center { json!(format!("{ell_id}.center")) } else { json!([cx, cy]) };
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": center, "count": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Hub", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "", "{label}");
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, label);
        assert!(solid_at(&s, cx, cy, 5.0), "{label}: construction ellipse centre ({cx}, {cy}) must remain solid");
    }
}

/// when a construction bolt circle (`construction: true`) sits at `[cx, cy]` and outer
/// circles are patterned around `"bcd.center"`, `solid.hole` with `sketch` alone drills only the `N` outer holes.
#[test]
fn a_hole_on_a_sketch_alone_skips_construction_bolt_circle_pattern_centre() {
    let mut s = crate::session();
    let (cx, cy, radius, diameter) = (24.0, 22.0, 10.0, 4.0);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Circles"}));
    run(&mut s, "sketch.circle.center", json!({"center": [cx, cy], "radius": radius, "construction": true, "id": "bcd"}));
    run(&mut s, "sketch.circle.center", json!({"center": [cx + radius, cy], "radius": 2, "id": "bolt"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["bolt"], "center": "bcd.center", "count": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Circles", "diameter": diameter, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    let holes: Vec<[f64; 2]> = (0..3)
        .map(|k| {
            let a = std::f64::consts::TAU * (k as f64) / 3.0;
            [cx + radius * a.det_cos(), cy + radius * a.det_sin()]
        })
        .collect();
    assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, "construction bcd + bolts");
    assert!(solid_at(&s, cx, cy, 5.0), "construction bolt-circle centre ({cx}, {cy}) must remain solid");
}

/// a sketch containing only patterned lines around `[cx, cy]` has no hole sites, so
/// `solid.hole` with `sketch` alone must return an error rather than drilling `[cx, cy]`.
#[test]
fn a_hole_on_a_sketch_alone_with_only_patterned_lines_errors() {
    let mut s = crate::session();
    let (cx, cy) = (20.0, 20.0);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
    run(&mut s, "sketch.line", json!({"points": [[28, 18], [32, 22]], "ids": ["l1"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["l1"], "center": [cx, cy], "count": 4}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.hole", &json!({"sketch": "Lines", "diameter": 4, "name": "H"})).unwrap_err().to_string();
    assert!(!err.is_empty(), "expected error when no hole points exist");
    let (v, _) = measure_volume_and_com(&mut s);
    assert!((v - 24_000.0).abs() < 1e-6, "plate volume must be untouched: {v}");
    assert!(solid_at(&s, cx, cy, 5.0), "pattern centre ({cx}, {cy}) must remain solid");
}

/// on a circular flange face (where `auto_project_face` projects the circular rim and its
/// centre point), `solid.hole` with `sketch` alone skips both the pattern's centre and any
/// coincident projected/construction reference centre, while still drilling an authored regular hub circle.
#[test]
fn a_hole_on_a_sketch_alone_on_circular_cylinder_face_skips_projected_and_pattern_centres() {
    let (cyl_r, height, bolt_r, diameter): (f64, f64, f64, f64) = (30.0, 10.0, 18.0, 4.0);
    let v_cyl = std::f64::consts::PI * cyl_r * cyl_r * height;
    let v_hole = std::f64::consts::PI * (diameter * 0.5).det_powi(2) * height;

    // 1. Pattern centred on the auto-projected circular face's rim centre ("c1.center").
    {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": cyl_r, "height": height, "name": "Flange"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [15, 0, height]}, "name": "Bolts"}));
        run(&mut s, "sketch.circle.center", json!({"center": [bolt_r, 0], "radius": 2, "id": "bolt"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["bolt"], "center": "c1.center", "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Bolts", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "");
        let (v, _) = measure_volume_and_com(&mut s);
        assert!((v - (v_cyl - 4.0 * v_hole)).abs() < 1.0, "c1.center pattern: {v:.4} vs {:.4}", v_cyl - 4.0 * v_hole);
        assert!(solid_at(&s, 0.0, 0.0, 5.0), "flange centre (0, 0) must remain solid");
    }

    // 2. Pattern centred on [0, 0] coordinates over the auto-projected circular face.
    {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": cyl_r, "height": height, "name": "Flange"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [15, 0, height]}, "name": "Bolts"}));
        run(&mut s, "sketch.circle.center", json!({"center": [bolt_r, 0], "radius": 2, "id": "bolt"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["bolt"], "center": [0, 0], "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Bolts", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "");
        let (v, _) = measure_volume_and_com(&mut s);
        assert!((v - (v_cyl - 4.0 * v_hole)).abs() < 1.0, "[0, 0] pattern on circular face: {v:.4} vs {:.4}", v_cyl - 4.0 * v_hole);
        assert!(solid_at(&s, 0.0, 0.0, 5.0), "flange centre (0, 0) must remain solid");
    }

    // 3. Authored regular hub circle at "c1.center" + outer bolt pattern around "c1.center" drills N + 1 = 5 holes.
    {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": cyl_r, "height": height, "name": "Flange"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [15, 0, height]}, "name": "Bolts"}));
        run(&mut s, "sketch.circle.center", json!({"center": "c1.center", "radius": 2, "id": "hub"}));
        run(&mut s, "sketch.circle.center", json!({"center": [bolt_r, 0], "radius": 2, "id": "bolt"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["bolt"], "center": "c1.center", "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Bolts", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "");
        let (v, _) = measure_volume_and_com(&mut s);
        assert!((v - (v_cyl - 5.0 * v_hole)).abs() < 1.0, "authored hub + bolts: {v:.4} vs {:.4}", v_cyl - 5.0 * v_hole);
        assert!(!solid_at(&s, 0.0, 0.0, 5.0), "authored hub hole at (0, 0) must drill");
    }
}

/// on a circular flange face, an authored regular ellipse centred on the
/// auto-projected rim centre (`"c1.center"`) with an outer bolt pattern around `"c1.center"` drills
/// `N + 1` holes, whereas a construction ellipse at `"c1.center"` drills only the `N` outer holes.
#[test]
fn a_hole_on_a_sketch_alone_on_circular_cylinder_face_drills_regular_ellipse_at_rim_centre() {
    let (cyl_r, height, bolt_r, diameter): (f64, f64, f64, f64) = (30.0, 10.0, 18.0, 4.0);
    let v_cyl = std::f64::consts::PI * cyl_r * cyl_r * height;
    let v_hole = std::f64::consts::PI * (diameter * 0.5).det_powi(2) * height;

    for (label, construction, expected_holes, centre_must_be_solid) in
        [("authored regular ellipse on c1.center", false, 5.0, false), ("construction ellipse on c1.center", true, 4.0, true)]
    {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": cyl_r, "height": height, "name": "Flange"}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [15, 0, height]}, "name": "Bolts"}));
        let ell = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [4, 0], "minor_radius": 3, "construction": construction}));
        let ell_id = ell["curves"][0].as_str().unwrap();
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{ell_id}.center"), "b": "c1.center"}));
        run(&mut s, "sketch.circle.center", json!({"center": [bolt_r, 0], "radius": 2, "id": "bolt"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["bolt"], "center": "c1.center", "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Bolts", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "", "{label}");
        let (v, _) = measure_volume_and_com(&mut s);
        let v_expected = v_cyl - expected_holes * v_hole;
        assert!((v - v_expected).abs() < 1.0, "{label}: volume {v:.4} vs analytical {v_expected:.4}");
        for [bx, by] in [[bolt_r, 0.0], [0.0, bolt_r], [-bolt_r, 0.0], [0.0, -bolt_r]] {
            assert!(!solid_at(&s, bx, by, 5.0), "{label}: expected outer bolt hole at ({bx}, {by})");
        }
        assert_eq!(solid_at(&s, 0.0, 0.0, 5.0), centre_must_be_solid, "{label}: flange centre (0, 0) solid state mismatch");
    }
}

/// an authored regular ellipse concentric with an arc (`sketch.arc.center_point`
/// with `center: "e1.center"`, construction or regular) still drills its centre hole when
/// `solid.hole` runs with `sketch` alone — matching `sketch.circle.center` parity, across
/// `edit.undo`/`edit.redo` and JSON save/reopen.
#[test]
fn a_hole_on_a_sketch_alone_drills_regular_ellipse_concentric_with_arc() {
    let (cx, cy, diameter) = (20.0, 20.0, 4.0);
    let holes = [[cx, cy]];

    // Parity baseline: circle concentric with a construction or regular arc drills its centre.
    for (label, arc_construction) in [("circle + construction arc", true), ("circle + regular arc", false)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.circle.center", json!({"center": [cx, cy], "radius": 3, "id": "c1"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": "c1.center", "start": [30, 20], "sweep": 90, "construction": arc_construction}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "S", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "", "{label}");
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, label);
    }

    for (label, arc_construction) in [("ellipse + construction arc", true), ("ellipse + regular arc", false)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let ell = run(&mut s, "sketch.ellipse", json!({"center": [cx, cy], "major": [25, 20], "minor_radius": 3}));
        let ell_id = ell["curves"][0].as_str().unwrap();
        assert_eq!(ell_id, "e1");
        run(
            &mut s,
            "sketch.arc.center_point",
            json!({"center": format!("{ell_id}.center"), "start": [30, 20], "sweep": 90, "construction": arc_construction}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "S", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "", "{label}");
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, label);

        run(&mut s, "edit.undo", json!({}));
        let (v_undone, _) = measure_volume_and_com(&mut s);
        assert!((v_undone - 24_000.0).abs() < 1e-6, "{label}: undo must restore plate volume: {v_undone}");
        assert!(solid_at(&s, cx, cy, 5.0), "{label}: undo must restore solid at ({cx}, {cy})");

        run(&mut s, "edit.redo", json!({}));
        assert_eq!(said(&s, "H"), "", "{label} after redo");
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, &format!("{label} after redo"));

        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(said(&reopened, "H"), "", "{label} after reopen");
        assert_plate_with_through_holes(&mut reopened, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, &format!("{label} after reopen"));
    }
}

/// an authored regular ellipse concentric with an arc (`center: "e1.center"`) and a
/// circular pattern centred on `"e1.center"` or `[cx, cy]` drills all `N + 1` holes (all `N`
/// patterned holes plus the hub hole), across undo/redo and JSON save/reopen.
#[test]
fn a_hole_on_a_sketch_alone_drills_regular_ellipse_concentric_with_arc_at_pattern_centre() {
    let (cx, cy, radius, diameter) = (24.0, 22.0, 10.0, 4.0);
    let holes = [[cx + radius, cy], [cx, cy + radius], [cx - radius, cy], [cx, cy - radius], [cx, cy]];

    for (label, arc_construction, named_pattern_center) in [
        ("construction arc + e1.center pattern", true, true),
        ("regular arc + e1.center pattern", false, true),
        ("construction arc + [cx, cy] pattern", true, false),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let ell = run(&mut s, "sketch.ellipse", json!({"center": [cx, cy], "major": [cx + 4.0, cy], "minor_radius": 3}));
        let ell_id = ell["curves"][0].as_str().unwrap();
        assert_eq!(ell_id, "e1");
        run(
            &mut s,
            "sketch.arc.center_point",
            json!({"center": format!("{ell_id}.center"), "start": [38, 22], "sweep": 90, "construction": arc_construction}),
        );
        run(&mut s, "sketch.point", json!({"point": [cx + radius, cy], "id": "seed"}));
        let pattern_center = if named_pattern_center { json!(format!("{ell_id}.center")) } else { json!([cx, cy]) };
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": pattern_center, "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "S", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "", "{label}");
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, label);

        run(&mut s, "edit.undo", json!({}));
        let (v_undone, _) = measure_volume_and_com(&mut s);
        assert!((v_undone - 24_000.0).abs() < 1e-6, "{label}: undo must restore plate volume: {v_undone}");
        assert!(solid_at(&s, cx, cy, 5.0) && solid_at(&s, cx + radius, cy, 5.0), "{label}: undo must restore solid at all hole sites");

        run(&mut s, "edit.redo", json!({}));
        assert_eq!(said(&s, "H"), "", "{label} after redo");
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, &format!("{label} after redo"));

        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(said(&reopened, "H"), "", "{label} after reopen");
        assert_plate_with_through_holes(&mut reopened, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, &format!("{label} after reopen"));
    }
}

/// Negative control: a construction ellipse (via `construction: true` or
/// `sketch.construction`) concentric with an arc (`center: "e1.center"`) and a circular pattern
/// around `"e1.center"` still skips the hub and drills only the `N` patterned holes.
#[test]
fn a_hole_on_a_sketch_alone_skips_construction_ellipse_concentric_with_arc_at_pattern_centre() {
    let (cx, cy, radius, diameter) = (24.0, 22.0, 10.0, 4.0);
    let holes = [[cx + radius, cy], [cx, cy + radius], [cx - radius, cy], [cx, cy - radius]];

    for (label, ctor_flag, toggle_via_cmd) in
        [("construction:true + concentric arc + e1.center", true, false), ("sketch.construction + concentric arc + e1.center", false, true)]
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let ell = run(&mut s, "sketch.ellipse", json!({"center": [cx, cy], "major": [cx + 4.0, cy], "minor_radius": 3, "construction": ctor_flag}));
        let ell_id = ell["curves"][0].as_str().unwrap();
        assert_eq!(ell_id, "e1");
        if toggle_via_cmd {
            run(&mut s, "sketch.construction", json!({"curves": [ell_id], "value": true}));
        }
        run(&mut s, "sketch.arc.center_point", json!({"center": format!("{ell_id}.center"), "start": [38, 22], "sweep": 90, "construction": true}));
        run(&mut s, "sketch.point", json!({"point": [cx + radius, cy], "id": "seed"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": format!("{ell_id}.center"), "count": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "S", "diameter": diameter, "name": "H"}));
        assert_eq!(said(&s, "H"), "", "{label}");
        assert_plate_with_through_holes(&mut s, [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], diameter, &holes, label);
        assert!(solid_at(&s, cx, cy, 5.0), "{label}: construction ellipse centre ({cx}, {cy}) must remain solid");
    }
}

#[test]
fn sketch_under_the_part_counterbore_and_four_points() {
    let one = std::f64::consts::PI * 36.0 * 3.0 + std::f64::consts::PI * 9.0 * 7.0;
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 0.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, CB());
    near(removed(&mut s), one);
    near(one, 537.2);
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 0.0, &[[10.0, 10.0], [30.0, 10.0], [10.0, 30.0], [30.0, 30.0]]);
    drill(&mut s, &ids, CB());
    near(removed(&mut s), 4.0 * one);
}

#[test]
fn sketch_under_the_part_through_all() {
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 0.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, json!({}));
    near(removed(&mut s), 1570.8);
    assert!(!solid_at(&s, 20.0, 20.0, 19.0));
}

#[test]
fn sketch_in_the_air_below_the_part() {
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, -10.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, json!({"depth": 8}));
    near(removed(&mut s), 628.3);
}

#[test]
fn sketch_on_top_face_height_is_unchanged() {
    let one = std::f64::consts::PI * 36.0 * 3.0 + std::f64::consts::PI * 9.0 * 7.0;
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 20.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, json!({"depth": 8}));
    near(removed(&mut s), 628.3);
    assert!(!solid_at(&s, 20.0, 20.0, 16.0) && solid_at(&s, 20.0, 20.0, 10.0));
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 20.0, &[[10.0, 10.0], [30.0, 10.0], [10.0, 30.0], [30.0, 30.0]]);
    drill(&mut s, &ids, CB());
    near(removed(&mut s), 4.0 * one);
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 20.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, json!({}));
    near(removed(&mut s), 1570.8);
}

#[test]
fn sketch_inside_the_body_still_drills_down() {
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 10.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, json!({"depth": 8}));
    near(removed(&mut s), 628.3);
    // As before: the spot moves back up to the top face and drills down from there (z 12..20).
    assert!(!solid_at(&s, 20.0, 20.0, 16.0) && solid_at(&s, 20.0, 20.0, 6.0));
}

// A center exactly on an edge or a corner of the part: half or a quarter of the hole is in the
// material, and the side is chosen the same way as for a center well inside the face.

#[test]
fn center_on_an_edge_drills_half_a_hole_from_either_side() {
    let half = std::f64::consts::PI * 25.0 * 8.0 / 2.0;
    near(half, 314.2);
    for (z, cut, kept) in [(20.0, 16.0, 6.0), (0.0, 4.0, 14.0)] {
        let mut s = crate::session();
        box_part(&mut s);
        let ids = points_sketch(&mut s, z, &[[0.0, 20.0]]);
        drill(&mut s, &ids, json!({"depth": 8}));
        near(removed(&mut s), half);
        assert!(!solid_at(&s, 2.0, 20.0, cut) && solid_at(&s, 2.0, 20.0, kept), "sketch at z {z}");
    }
}

#[test]
fn center_on_a_corner_drills_a_quarter_of_a_hole_from_either_side() {
    let quarter = std::f64::consts::PI * 25.0 * 8.0 / 4.0;
    near(quarter, 157.1);
    for (z, cut, kept) in [(20.0, 16.0, 6.0), (0.0, 4.0, 14.0)] {
        let mut s = crate::session();
        box_part(&mut s);
        let ids = points_sketch(&mut s, z, &[[0.0, 0.0]]);
        drill(&mut s, &ids, json!({"depth": 8}));
        near(removed(&mut s), quarter);
        assert!(!solid_at(&s, 2.0, 2.0, cut) && solid_at(&s, 2.0, 2.0, kept), "sketch at z {z}");
    }
}

#[test]
fn pattern_of_a_flipped_hole_and_round_trip() {
    let mut s = crate::session();
    box_part(&mut s);
    let ids = points_sketch(&mut s, 0.0, &[[8.0, 8.0]]);
    drill(&mut s, &ids, json!({"depth": 8}));
    near(removed(&mut s), 628.3);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 12, "name": "Row"}));
    near(removed(&mut s), 3.0 * 628.3);
    let before = volume(&mut s);
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut again = crate::session_new(doc);
    near(volume(&mut again), before);
}

// Two plates of the box, joined by a wall, with an air gap between them: the sketch plane sits on
// the face of one plate and the holes go into that plate, not across the gap into the other one.

/// The 40 x 40 x 20 box with a slot cut through it from z = `lo` to `hi` (a wall stays at x < 5).
fn slotted_part(s: &mut Session, lo: f64, hi: f64) {
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": 20}));
    run(s, "sketch.create", json!({"plane": "XY", "offset": format!("{lo} mm"), "name": "Slot"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [5, -1], "p1": [45, 41]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Slot", "distance": format!("{} mm", hi - lo), "operation": "cut", "direction": "positive"}));
}

/// A sketch `Pts` at z = `z` with its normal pointing down (-z), holding one point over (20, 20).
fn down_facing_point(s: &mut Session, z: f64) {
    let plane = json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, -1, 0]});
    run(s, "sketch.create", json!({"plane": plane, "name": "Pts"}));
    run(s, "sketch.point", json!({"point": [20, -20], "id": "p1"}));
    run(s, "sketch.finish", json!({}));
}

fn pi() -> f64 {
    std::f64::consts::PI
}

#[test]
fn plates_sketch_normal_into_the_gap_drills_the_plate_it_touches() {
    let mut s = crate::session();
    slotted_part(&mut s, 6.0, 14.0);
    let base = volume(&mut s);
    down_facing_point(&mut s, 6.0);
    let cb = json!({"type": "counterbore", "diameter": 4, "cb_diameter": 10, "cb_depth": 2, "depth": 9});
    drill(&mut s, &["p1".to_string()], cb);
    near(base - volume(&mut s), pi() * 25.0 * 2.0 + pi() * 4.0 * 4.0);
    assert!(!solid_at(&s, 20.0, 20.0, 5.0) && !solid_at(&s, 20.0, 20.0, 1.0) && solid_at(&s, 20.0, 20.0, 16.0));
}

#[test]
fn plates_sketch_normal_away_from_the_gap_drills_the_plate_it_touches() {
    let mut s = crate::session();
    slotted_part(&mut s, 8.0, 14.0);
    let base = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 14], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    drill(&mut s, &["p1".to_string()], json!({"depth": 7}));
    near(base - volume(&mut s), pi() * 25.0 * 6.0);
    assert!(!solid_at(&s, 20.0, 20.0, 17.0) && solid_at(&s, 20.0, 20.0, 4.0));
}

#[test]
fn two_separate_bodies_sketch_touching_one_drills_it_not_the_far_one() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 6, "name": "Low"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 6, "corner": [0, 0, 14], "name": "High"}));
    let base = volume(&mut s);
    near(base, 2.0 * 40.0 * 40.0 * 6.0);
    down_facing_point(&mut s, 6.0);
    drill(&mut s, &["p1".to_string()], json!({"depth": 9}));
    near(base - volume(&mut s), pi() * 25.0 * 6.0);
    assert!(!solid_at(&s, 20.0, 20.0, 3.0) && !solid_at(&s, 20.0, 20.0, 5.9));
    assert!(solid_at(&s, 20.0, 20.0, 15.0) && solid_at(&s, 20.0, 20.0, 19.0));
}

#[test]
fn sketch_floating_in_the_gap_touching_neither_still_drills_down() {
    let mut s = crate::session();
    slotted_part(&mut s, 6.0, 14.0);
    let base = volume(&mut s);
    // Normal +z (the default direction), material ahead on both sides, touching neither.
    points_sketch(&mut s, 10.0, &[[20.0, 20.0]]);
    drill(&mut s, &["pt10_0".to_string()], json!({"depth": 4}));
    near(base - volume(&mut s), pi() * 25.0 * 4.0);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0) && solid_at(&s, 20.0, 20.0, 16.0));
}

/// #2387: a drill point crossing the sloping back of a wall must leave a real hole.
#[test]
fn drilled_sketch_points_break_through_a_sloping_back_face() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Wall"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [15, 0], [15, 30], [7.5, 30], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wall", "distance": 40, "direction": "negative"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [15, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Pts"}));
    run(&mut s, "sketch.line", json!({"points": [[5, 16], [10, 16]], "ids": ["l10"]}));
    run(&mut s, "sketch.point", json!({"point": [30, 16], "id": "p12"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.hole",
        json!({"sketch": "Pts", "points": ["l10.end", "p12"], "depth": "10 mm", "diameter": "5 mm", "type": "drilled", "tip_angle": "118 deg", "name": "H"}),
    );
    let id = s.doc.find_feature("H").unwrap().id;
    let result = s.model.result(id).unwrap();
    assert!(result.error.is_none());
    // The cylindrical bore and cone, less the oblique conical cap outside x = z/4.
    let r = 2.5;
    let k = 59f64.to_radians().det_tan();
    let tip = r / k;
    let outside = 4.0 - (5.0 - tip);
    let cap = pi() * k * k * outside.det_powi(3) / (3.0 * (1.0 - (k / 4.0).det_powi(2)).det_powf(1.5));
    let expected = 2.0 * (pi() * r * r * (10.0 + tip / 3.0) - cap);
    let left = volume(&mut s);
    // The measured curved faces are tessellated; 0.05 mm³ is 0.013% of the removed material.
    assert!((13_500.0 - left - expected).abs() < 0.05, "removed {} vs {expected}", 13_500.0 - left);
    assert_eq!(s.model.state().bodies.len(), 1);
    for b in &s.model.state().bodies {
        assert!(b.body.validity().is_empty());
        assert_eq!(b.body.shell_count(), 1);
    }
    for y in [10.0, 30.0] {
        assert!(!solid_at(&s, 10.0, y, 16.0), "bore at y = {y}");
        assert!(!solid_at(&s, 4.2, y, 16.0), "tip breaks through at y = {y}");
        assert!(solid_at(&s, 10.0, y + 3.0, 16.0), "material beside the bore at y = {y}");
    }
    let saved = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    near(volume(&mut s), 13_500.0);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    near(volume(&mut s), left);
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(reopened.model.result(id).unwrap().error.is_none());
    near(volume(&mut reopened), left);
}

/// Back (z 0…6) under a smaller Front (z 14…20), and a sketch on Front's top face with points
/// over Front (`in`) and beyond its edges, over Back (`out1`, `out2`).
fn front_and_back(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": 6, "body_name": "Back"}));
    run(s, "solid.box", json!({"corner": [10, 10, 14], "length": 20, "width": 20, "height": 6, "body_name": "Front"}));
    run(s, "sketch.create", json!({"plane": {"face": [20, 20, 20]}, "name": "Pts", "project_edges": false}));
    for (id, p) in [("in", [20, 20]), ("out1", [5, 5]), ("out2", [35, 35])] {
        run(s, "sketch.point", json!({"point": p, "id": id}));
    }
    run(s, "sketch.finish", json!({}));
}

/// #2882: holes at the points of a sketch on a body's face drill that body, never one behind it.
#[test]
fn holes_from_a_sketch_on_a_face_drill_that_body_only() {
    let mut s = crate::session();
    front_and_back(&mut s);
    let base = volume(&mut s);
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["in", "out1", "out2"], "diameter": 5, "depth": 4, "name": "H"}));
    assert_eq!(s.doc.find_feature("H").unwrap().participants, vec!["Front".to_string()]);
    near(base - volume(&mut s), pi() * 6.25 * 4.0);
    assert!(!solid_at(&s, 20.0, 20.0, 18.0), "drilled into Front");
    for (x, y) in [(5.0, 5.0), (35.0, 35.0), (20.0, 20.0)] {
        assert!(solid_at(&s, x, y, 5.5) && solid_at(&s, x, y, 3.0), "Back is not drilled at ({x}, {y})");
    }
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    near(base - volume(&mut reopened), pi() * 6.25 * 4.0);
}

/// Through all from Front's face stops at Front; `targets` picks another body to drill instead.
#[test]
fn face_sketch_holes_through_all_stay_in_their_body_unless_targets_say_otherwise() {
    let mut s = crate::session();
    front_and_back(&mut s);
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["in"], "diameter": 5, "name": "H"}));
    assert!(!solid_at(&s, 20.0, 20.0, 15.0) && solid_at(&s, 20.0, 20.0, 3.0));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["in"], "diameter": 5, "targets": ["Back"], "name": "H"}));
    assert!(solid_at(&s, 20.0, 20.0, 15.0) && !solid_at(&s, 20.0, 20.0, 3.0));
}

/// A hole starts on a face: a position off every face (here 1 mm past the box's side) is
/// refused at once, instead of drilling where nobody picked; a point on the face still drills.
#[test]
fn a_hole_position_off_every_face_is_refused() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let v0 = volume(&mut s);
    let started = std::time::Instant::now();
    let hole = |x: f64| json!({"position": [x, 15, 20], "diameter": 8, "depth": 10, "type": "drilled", "tip_angle": 118});
    let e = s.execute("solid.hole", &hole(-1.0)).unwrap_err().to_string();
    assert!(e.contains("is not on a face of a body"), "{e}");
    assert!(started.elapsed().as_secs_f64() < 2.0, "refusing took {:?}", started.elapsed());
    // Above the top face, and given a direction: still not on a face.
    let e = s.execute("solid.hole", &json!({"position": [20, 15, 25], "direction": [0, 0, -1], "diameter": 8})).unwrap_err().to_string();
    assert!(e.contains("is not on a face of a body"), "{e}");
    assert_eq!(volume(&mut s), v0, "the refused holes changed nothing");
    run(&mut s, "solid.hole", hole(20.0));
    assert!(volume(&mut s) < v0, "a hole on the face drills");
    assert!(!solid_at(&s, 20.0, 15.0, 15.0));
}

#[test]
fn a_hole_may_start_over_the_mouth_of_an_existing_bore() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 8, "depth": 10, "type": "drilled", "tip_angle": 118}));
    // A counterbore centred on the bore starts in its mouth, which is in the top face's plane.
    let v1 = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 12, "depth": 3, "type": "drilled", "tip_angle": 118}));
    assert!(volume(&mut s) < v1, "the wider hole cuts round the bore");
    // Past the face's edge is still off the face.
    let e = s.execute("solid.hole", &json!({"position": [-1, 15, 20], "diameter": 8})).unwrap_err().to_string();
    assert!(e.contains("is not on a face of a body"), "{e}");
}

/// A hole moved off the part cuts nothing and says so (#10701), as a pattern's copies do: by a
/// parameter of its position or a sketch point moved away. Back on the part it is silent.
#[test]
fn a_hole_moved_off_the_part_says_it_removes_no_material() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "hx", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": ["hx", "10 mm", "10 mm"], "diameter": 5, "name": "H1"}));
    assert_eq!(said(&s, "H1"), "");
    change(&mut s, "hx", "100 mm");
    assert!((volume(&mut s) - 12_000.0).abs() < 1e-6, "nothing is cut");
    assert!(said(&s, "H1").contains("the hole removes no material"), "{}", said(&s, "H1"));
    change(&mut s, "hx", "30 mm");
    assert_eq!(said(&s, "H1"), "");
    // Holes at two sketch points, one of them moved off the plate.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "HP"}));
    run(&mut s, "sketch.point", json!({"point": [10, 20], "id": "a"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "b"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "HP", "points": ["a", "b"], "diameter": 4, "name": "H2"}));
    assert_eq!(said(&s, "H2"), "");
    run(&mut s, "sketch.edit", json!({"sketch": "HP"}));
    run(&mut s, "sketch.move_point", json!({"point": "a", "to": [100, 100]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(said(&s, "H2").contains("1 of 2 holes remove no material"), "{}", said(&s, "H2"));
}

/// Widening a hole until it takes all of the part away says so (#10702). A hole across the
/// part's width keeps the remaining material silently, even if it is in two pieces.
#[test]
fn a_hole_wider_than_the_part_says_it_removes_all_of_it() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "hd", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": "hd", "name": "H1"}));
    assert_eq!(said(&s, "H1"), "");
    // At y = 30 the circle touches the plate edge at x = 10. To either side of that
    // contact the right piece spans the full plate, while the left piece exists only
    // where the circle's left branch is inside the plate, y > 10 + sqrt(300).
    assert_eq!(s.model.state().bodies.len(), 2);
    assert!(solid_at(&s, 35.0, 15.0, 5.0));
    assert!(solid_at(&s, 1.0, 29.0, 5.0));
    // Integrate the right width 30 - sqrt(400 - t²) and the left width
    // 10 - sqrt(400 - t²), with t = y - 10, then multiply by the plate thickness.
    let circle_integral = |t: f64| 0.5 * (t * (400.0 - t * t).sqrt() + 400.0 * (t / 20.0).det_asin());
    let left_start = 300.0_f64.sqrt();
    let right_area = 30.0 * 30.0 - (circle_integral(20.0) - circle_integral(-10.0));
    let left_area = 10.0 * (20.0 - left_start) - (circle_integral(20.0) - circle_integral(left_start));
    let expected = 10.0 * (right_area + left_area);
    let actual = volume(&mut s);
    assert!((actual - expected).abs() < 1e-3, "{actual} vs {expected}");
    change(&mut s, "hd", "100 mm");
    assert!(s.model.state().bodies.is_empty());
    assert!(said(&s, "H1").contains("the hole removes all of Body1"), "{}", said(&s, "H1"));
    change(&mut s, "hd", "5 mm");
    assert_eq!(said(&s, "H1"), "");
}

/// A hole across the part's width that touches none of its sides keeps the rest, in one piece and
/// silently, and says so once a parameter widens it past the whole part. The same hole touching a
/// side along a line is the case above.
#[test]
fn a_hole_across_the_part_clear_of_its_sides_keeps_the_rest_silently() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "hd", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "diameter": "hd", "name": "H1"}));
    assert_eq!(said(&s, "H1"), "");
    assert_eq!(s.model.state().bodies.len(), 1);
    // The plate less the part of the 40 mm circle inside it, 10 mm deep.
    assert!((volume(&mut s) - 3623.4382).abs() < 1e-3, "{}", volume(&mut s));
    change(&mut s, "hd", "100 mm");
    assert!(s.model.state().bodies.is_empty());
    assert!(said(&s, "H1").contains("the hole removes all of Body1"), "{}", said(&s, "H1"));
    change(&mut s, "hd", "5 mm");
    assert_eq!(said(&s, "H1"), "");
}

/// The volume of one body.
fn body_volume(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no body {name}: {m}"));
    b["volume_mm3"].as_f64().unwrap()
}

/// A Block (x 0…20) made first, then a 3 mm Plate (x −3…0) whose front face touches the Block's
/// back face round (0, 30, 20).
fn plate_behind_block(s: &mut Session) {
    run(s, "solid.box", json!({"length": 20, "width": 40, "height": 30, "corner": [0, 10, 5], "body_name": "Block", "operation": "new"}));
    run(s, "solid.box", json!({"length": 3, "width": 60, "height": 40, "corner": [-3, 0, 0], "body_name": "Plate", "operation": "new"}));
}

/// The Plate with a 3.4 mm hole through it at (y 30, z 20), and the Block untouched.
fn plate_drilled_through(s: &mut Session) {
    near(body_volume(s, "Plate"), 7200.0 - pi() * 1.7 * 1.7 * 3.0);
    near(body_volume(s, "Block"), 24_000.0);
    assert!(!solid_at(s, -2.5, 30.0, 20.0), "the hole comes out of the Plate's back");
    assert!(solid_at(s, 0.5, 30.0, 20.0), "the Block is not drilled");
}

/// #12066: a hole on a face that another part touches there drills the part it names. Both faces
/// pass through the point, and the Block, made first, used to win: the hole drilled away from
/// the Plate and cut only a shallow pocket into it, without a word.
#[test]
fn a_hole_on_a_face_another_part_touches_drills_the_part_it_names() {
    let mut s = crate::session();
    plate_behind_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [0, 30, 20], "targets": ["Plate"], "diameter": 3.4, "name": "H"}));
    assert!(hole_direction(&s, "H").x < -0.999, "drills along -X: {:?}", hole_direction(&s, "H"));
    assert_eq!(said(&s, "H"), "");
    plate_drilled_through(&mut s);
}

/// #12066: a design saved with that hole's direction pointing into the Block (as older builds
/// saved it) drills the Plate when it is opened: the direction is mirrored into the Plate's face,
/// as a design saved before an explicit direction was kept does for one taken from a thin plate's far side.
#[test]
fn a_saved_hole_turned_towards_a_touching_part_drills_its_own_part_when_opened() {
    let mut s = crate::session();
    plate_behind_block(&mut s);
    run(&mut s, "solid.hole", json!({"position": [0, 30, 20], "targets": ["Plate"], "diameter": 3.4, "name": "H"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let hole = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "H").unwrap();
    hole["direction"] = json!([1.0, 0.0, 0.0]);
    let mut opened = saved_as(&saved, OLD_FORMAT);
    assert!((hole_direction(&opened, "H").x - 1.0).abs() < 1e-9, "the design keeps the direction it was saved with");
    assert_eq!(said(&opened, "H"), "");
    plate_drilled_through(&mut opened);
}

fn hole_direction(s: &Session, name: &str) -> Vec3 {
    match &s.doc.find_feature(name).unwrap().kind {
        solidcraft_doc::FeatureKind::Hole { direction, .. } => solidcraft_doc::literal_dir(direction).unwrap(),
        other => panic!("{name} is not a hole: {}", other.type_name()),
    }
}

/// A hole placed on a Cover's top to drill the Base under it (`targets` leaves the Cover out)
/// still goes by the Cover's face, the only face there: it drills down through the Base, made
/// now or opened from a design that saved the direction up (as format 18 repairs).
#[test]
fn a_hole_placed_on_another_parts_face_drills_its_own_part_behind_it() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [10, 10, 10], "length": 20, "width": 20, "height": 4, "body_name": "Cover", "operation": "new"}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 14], "targets": ["Base"], "diameter": 5, "name": "H"}));
    let drilled_base_only = |s: &mut Session| {
        assert_eq!(said(s, "H"), "");
        near(body_volume(s, "Base"), 16_000.0 - pi() * 6.25 * 10.0);
        near(body_volume(s, "Cover"), 1600.0);
    };
    assert!(hole_direction(&s, "H").z < -0.999, "{:?}", hole_direction(&s, "H"));
    drilled_base_only(&mut s);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let hole = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "H").unwrap();
    hole["direction"] = json!([0.0, 0.0, 1.0]);
    let mut opened = saved_as(&saved, OLD_FORMAT);
    assert!(hole_direction(&opened, "H").z > 0.999);
    drilled_base_only(&mut opened);
}

/// #11538: a sketch on an offset plane inside the part is where the hole starts, not the part's
/// top face above it. A 5 mm blind hole from z 12 removes z 7..12.
#[test]
fn hole_from_a_sketch_on_an_offset_plane_inside_the_part_starts_at_the_plane() {
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "12 mm", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    let base = volume(&mut s);
    drill(&mut s, &["p1".to_string()], json!({"depth": 5}));
    // The tool runs a hair past its start, so the walls are checked, not the volume.
    assert!(solid_at(&s, 20.0, 20.0, 6.5) && !solid_at(&s, 20.0, 20.0, 7.5) && !solid_at(&s, 20.0, 20.0, 11.5));
    assert!(solid_at(&s, 20.0, 20.0, 14.5) && solid_at(&s, 20.0, 20.0, 18.0) && base - volume(&mut s) < pi() * 25.0 * 6.0);
    // Nothing above the plane goes: the tool's reach above a face is not used inside the part.
    assert!(solid_at(&s, 20.0, 20.0, 12.05) && solid_at(&s, 20.0, 20.0, 12.3), "the material just above the plane stays");
}

/// #11538: a sketch plane just under the top face (z 19.95 in a 20 mm part) is still a start
/// inside the part: the tool's reach above a face, wider than the 0.05 mm roof, does not open it.
#[test]
fn hole_from_a_sketch_plane_just_under_the_top_face_keeps_the_roof() {
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "19.95 mm", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    drill(&mut s, &["p1".to_string()], json!({"depth": 5}));
    assert!(!solid_at(&s, 20.0, 20.0, 17.0) && !solid_at(&s, 20.0, 20.0, 19.9), "the hole is drilled below the plane");
    assert!(solid_at(&s, 20.0, 20.0, 19.98), "the roof above the plane stays");
}

/// A sketch on a standard plane through the middle of a part keeps drilling from the part's
/// surface, as before #11538 limited the new rule to derived planes.
#[test]
fn hole_from_a_sketch_on_a_standard_plane_inside_the_part_still_starts_at_the_surface() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [-20, -20, -10], "name": "Part"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    drill(&mut s, &["p1".to_string()], json!({"depth": 5}));
    // Starts at the top (z 10) going down, not at z 0.
    assert!(!solid_at(&s, 0.0, 0.0, 7.5) && solid_at(&s, 0.0, 0.0, 3.0) && solid_at(&s, 0.0, 0.0, -3.0));
}

/// The copies of a hole from a sketch on an offset plane start at the plane too (#11538).
#[test]
fn patterned_copy_of_an_offset_plane_hole_starts_at_the_plane_too() {
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "12 mm", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [10, 20], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    drill(&mut s, &["p1".to_string()], json!({"depth": 5}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15, "name": "Row"}));
    for x in [10.0, 25.0] {
        assert!(solid_at(&s, x, 20.0, 6.5) && !solid_at(&s, x, 20.0, 7.5) && !solid_at(&s, x, 20.0, 11.5) && solid_at(&s, x, 20.0, 14.5), "x {x}");
    }
}

/// A design saved before #11538 keeps its hole from a sketch on an offset plane inside the part
/// where it was: starting at the top face (z 20) and 5 mm deep, also after an edit.
#[test]
fn a_saved_offset_plane_hole_keeps_starting_at_the_surface() {
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "12 mm", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    drill(&mut s, &["p1".to_string()], json!({"depth": 5}));
    // As the release before saved it: the last folded format, none of today's pending changes.
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    v["format"] = json!("solidcraft/50");
    v.as_object_mut().unwrap().remove("format_pending");
    let mut opened = crate::session_new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
    let from_surface = |s: &Session| {
        !solid_at(s, 20.0, 20.0, 19.0) && !solid_at(s, 20.0, 20.0, 15.5) && solid_at(s, 20.0, 20.0, 14.0) && solid_at(s, 20.0, 20.0, 11.5)
    };
    assert!(from_surface(&opened));
    run(&mut opened, "timeline.edit", json!({"feature": "H", "set": {"diameter": 8}}));
    assert!(from_surface(&opened), "an edited saved hole still starts at the surface");
}

/// #10697: a countersink's cone stops at the hole's depth. A 3.1 mm deep countersunk hole in a
/// 3.2 mm plate leaves its 0.1 mm floor (the cone used to run on to 90 % of the hole radius and
/// open the bottom); a hole shallower than its countersink is cut to the hole's depth only.
#[test]
fn a_countersink_stops_at_the_depth_of_its_hole() {
    let plate = |s: &mut Session| run(s, "solid.box", json!({"length": 40, "width": 40, "height": 3.2, "center": [0, 0, 1.6], "body_name": "Block"}));
    let hole = |depth: f64| json!({"position": [0, 0, 3.2], "diameter": 6, "depth": depth, "type": "countersink", "cs_diameter": 12, "cs_angle": 90, "name": "CS"});
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", hole(3.1));
    assert!(solid_at(&s, 0.0, 0.0, 0.05), "the 0.1 mm floor is still there");
    assert!(!solid_at(&s, 0.0, 0.0, 0.2), "the hole is open above its floor");
    // Depth 2: the cone is cut at 2 mm, a frustum from radius 6 to 4: pi h / 3 (R^2 + R r + r^2).
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.hole", hole(2.0));
    let frustum = std::f64::consts::PI * 2.0 / 3.0 * (36.0 + 24.0 + 16.0);
    let expected = 40.0 * 40.0 * 3.2 - frustum;
    let v = volume(&mut s);
    assert!((v - expected).abs() < 1e-3 * expected, "{v} vs {expected}");
}

/// #17873: a hole drilled To Object on the far side of a 3 mm wall comes out through that side
/// whole. The sides lean 1e-5 rad apart (as a sketch can leave them), so the hole's floor, square
/// to its axis on the near side, used to cross the far side and the cut left half of it across
/// the exit. A drilled hole to that side comes out as a through hole too: its bore runs on past
/// the exit, and neither it nor a drill point reaches the plate standing 0.5 mm beyond.
#[test]
fn a_hole_to_the_far_side_of_a_wall_opens_the_whole_exit() {
    let (near_side, far_side) = (3.1e-6, 1.31e-5);
    let wall = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Wall"}));
        let corners = [[0.0, 5.5], [40.0, 5.5 + 40.0 * near_side], [40.0, 8.5 + 40.0 * far_side], [0.0, 8.5]];
        run(s, "sketch.line", json!({"points": corners, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Wall", "distance": 30, "body_name": "Body1"}));
    };
    let hole = |kind: Value| {
        let mut h = json!({"position": [20, 5.5 + 20.0 * near_side, 15], "to": [20, 8.5 + 20.0 * far_side, 15], "diameter": 8, "name": "Hole2"});
        h.as_object_mut().unwrap().extend(kind.as_object().unwrap().clone());
        h
    };
    let mut s = crate::session();
    wall(&mut s);
    run(&mut s, "solid.hole", hole(json!({"type": "countersink", "cs_diameter": 10, "cs_angle": 90})));
    assert_eq!(said(&s, "Hole2"), "");
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}))["faces"].as_array().cloned().unwrap();
    let floor: Vec<_> = faces.iter().filter(|f| f["name"].as_str().is_some_and(|n| n.ends_with(":bore:base"))).collect();
    assert!(floor.is_empty(), "no floor is left across the exit: {floor:?}");
    // Areas are measured on the faces' tessellation: the whole Ø8 exit takes about 49 mm² of the
    // far side's 1200, half of it about 24.5.
    let side: f64 = faces.iter().filter(|f| f["plane_normal"][1].as_f64().is_some_and(|n| n > 0.99)).map(|f| f["area"].as_f64().unwrap()).sum();
    assert!(side < 1200.0 - 45.0, "the far side lost the whole exit: {side} mm² left");

    let mut s = crate::session();
    wall(&mut s);
    run(&mut s, "solid.box", json!({"length": 40, "width": 3, "height": 30, "center": [20, 10.5, 15], "body_name": "Beyond"}));
    run(&mut s, "solid.hole", hole(json!({"type": "drilled", "tip_angle": 118})));
    assert_eq!(said(&s, "Hole2"), "");
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}))["faces"].as_array().cloned().unwrap();
    assert!(!faces.iter().any(|f| f["name"].as_str().is_some_and(|n| n.ends_with(":bore:base"))), "a through bore: {faces:?}");
    near(body_volume(&mut s, "Body1"), 3600.0 - 48.0 * std::f64::consts::PI);
    near(body_volume(&mut s, "Beyond"), 3600.0);
}

#[test]
fn a_construction_point_is_not_a_hole_site_and_the_flag_is_saved() {
    // A point marked construction (#18448) only helps place other geometry: a Hole from the whole
    // sketch skips it. Turned back to a normal point it drills, and the flag is saved.
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [8, 8], "id": "guide"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "mine"}));
    let marked = run(&mut s, "sketch.construction", json!({"points": ["guide"]}));
    assert_eq!((marked["changed"].as_u64(), marked["construction"].as_bool()), (Some(1), Some(true)), "{marked}");
    run(&mut s, "sketch.finish", json!({}));
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
    let sketch_id = s.model.state().sketches.first().map(|k| k.feature).expect("the sketch");
    let flags = |d: &solidcraft_doc::Document| d.sketch(sketch_id).unwrap().points.iter().map(|p| (p.id.clone(), p.construction)).collect::<Vec<_>>();
    assert!(flags(&reopened).contains(&("guide".into(), true)) && flags(&reopened).contains(&("mine".into(), false)), "{:?}", flags(&reopened));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": 10, "depth": 8, "name": "H"}));
    near(removed(&mut s), 628.3);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0) && solid_at(&s, 8.0, 8.0, 4.0));
    // Back to a normal point: a hole made now drills it too (the one already made keeps its sites).
    run(&mut s, "sketch.edit", json!({"sketch": "Pts"}));
    let back = run(&mut s, "sketch.construction", json!({"points": ["guide"], "value": false}));
    assert_eq!(back["construction"].as_bool(), Some(false), "{back}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "diameter": 4, "depth": 8, "name": "H2"}));
    assert!(!solid_at(&s, 8.0, 8.0, 4.0), "the point drills again");
    // The origin cannot be made construction, and a point that is not there is refused.
    run(&mut s, "sketch.edit", json!({"sketch": "Pts"}));
    assert_eq!(run(&mut s, "sketch.construction", json!({"points": ["origin"]}))["changed"], 0);
    assert!(s.execute("sketch.construction", &json!({"points": ["nope"]})).is_err());
    // The origin in the selection does not decide the switch: guide is normal again, and a
    // repeat makes it construction again.
    let flip = run(&mut s, "sketch.construction", json!({"points": ["origin", "guide"]}));
    assert_eq!(flip["construction"].as_bool(), Some(true), "{flip}");
    let flip = run(&mut s, "sketch.construction", json!({"points": ["origin", "guide"]}));
    assert_eq!(flip["construction"].as_bool(), Some(false), "{flip}");
}

/// A counterbore drilled up from a sketch below the part into a face that slopes at 40° across the
/// axis opens the whole slanted face (#20045). The face rises 11 tan 40° = 9.2 mm over the
/// counterbore's radius above the point where the axis enters it; the tools ran on only about 1 mm
/// past that point and left a wedge over the low side, half closing the bore. Both tools now start
/// clear of the face, so the cut is the two plain cylinders' from the face: the slanted face is
/// linear, so over each tool's disc it averages to its height on the axis.
#[test]
fn a_counterbore_into_a_slanted_face_opens_the_whole_face() {
    let mut s = crate::session();
    let rise = 60.0 * 40f64.to_radians().det_tan();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, -rise], [60, -80], [0, -80]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 40}));
    let block = volume(&mut s);
    near(block, (60.0 * 80.0 - 60.0 * rise / 2.0) * 40.0);
    let ids = points_sketch(&mut s, 0.0, &[[30.0, 20.0]]);
    drill(&mut s, &ids, json!({"type": "counterbore", "diameter": 10.5, "cb_diameter": 22, "cb_depth": 20}));
    assert_eq!(said(&s, "H"), "");
    // The axis enters the slanted face at z = rise / 2; the counterbore's floor is 20 above that.
    let entry = rise / 2.0;
    let floor = entry + 20.0;
    let expected = std::f64::consts::PI * (11.0f64.det_powi(2) * 20.0 + 5.25f64.det_powi(2) * (80.0 - floor));
    let cut = block - volume(&mut s);
    assert!((cut - expected).abs() < 0.05, "removed {cut} mm³, the two cylinders from the face {expected} mm³");
    // Air on the low side of the counterbore and of the bore, just above the slanted face there.
    for x in [20.5, 26.0] {
        let face = rise * x / 60.0;
        assert!(!solid_at(&s, x, 20.0, face + 0.5), "material over the slanted face at x = {x}");
    }
}

/// #20245: a hole drilled from a sketch point on a plane turned about a ring's axis cuts through.
#[test]
fn a_hole_drilled_from_a_sketch_on_a_turned_plane_cuts_through() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ring sketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 150}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 146}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Ring sketch", "profiles": [{"point": [148, 0]}], "distance": "20 mm", "operation": "new", "body_name": "Ring"}),
    );
    run(&mut s, "construct.plane.at_angle", json!({"base": "YZ", "axis": "Z", "angle": "60 deg", "name": "Turned plane"}));
    run(&mut s, "construct.plane.offset", json!({"base": "Turned plane", "offset": "150 mm", "name": "Tangent plane"}));
    run(&mut s, "sketch.create", json!({"plane": "Tangent plane", "name": "Hole sketch"}));
    run(&mut s, "sketch.point", json!({"point": [0, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Hole sketch", "diameter": "6 mm", "depth": "7 mm", "targets": ["Ring"], "name": "Hole"}));
    let vol = volume(&mut s);
    assert!((vol - 74279.81).abs() < 0.1, "volume {vol} should match ring minus hole without skin");
    let faces = run(&mut s, "model.faces", json!({"body": "Ring"}))["faces"].as_array().cloned().unwrap();
    assert_eq!(faces.len(), 5, "expected 5 faces, got {}", faces.len());
}

#[test]
fn a_position_hole_reports_how_far_it_moved_to_the_first_face() {
    for (height, snapped) in [(16, true), (10, false)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]}));
        let hole =
            run(&mut s, "solid.hole", json!({"position": [20, 20, height], "direction": [0, 0, -2], "diameter": 4, "depth": 3, "name": "Hole"}));
        let timeline = run(&mut s, "timeline.inspect", json!({"feature": "Hole"}));
        for result in [hole, timeline] {
            if snapped {
                let note = result["note"].as_str().expect("the snap distance is reported");
                assert!(note.contains("6 mm") && note.contains("first face"), "{note}");
            } else {
                assert!(result["note"].is_null(), "{result}");
            }
        }
        // Either position cuts a radius-2 bore 3 mm deep from the plate top.
        exactly(16_000.0 - volume(&mut s), pi() * 2.0_f64.det_powi(2) * 3.0);
    }
}

#[test]
fn a_hole_from_its_position_cuts_a_stepped_cylinder_and_survives_reopen_and_parameter_edits() {
    let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 17, "width": 40, "height": 10, "corner": [23, 0, 10], "operation": "join"}));
    run(&mut s, "parameters.add", json!({"name": "drill_depth", "expression": "11 mm"}));
    let hole = run(
        &mut s,
        "solid.hole",
        json!({
            "position": [20, 20, 16], "direction": [0, 0, -1], "from_position": true,
            "diameter": 4, "depth": "drill_depth", "type": "counterbore", "cb_diameter": 10, "cb_depth": 3, "name": "Hole"
        }),
    );
    assert!(hole["note"].is_null(), "{hole}");

    // The wide step intersects only the rib, from z = 16 to z = 13. The wall is 3 mm from the
    // axis, so the radius-5 segment is a sector less a triangle with half-chord 4 mm.
    let segment = 5.0_f64.det_powi(2) * (3.0_f64 / 5.0).det_acos() - 3.0 * 4.0;
    // The narrow bore misses the rib and cuts from z = 10 to z = 5 in the plate.
    let plate_and_rib = 40.0 * 40.0 * 10.0 + 17.0 * 40.0 * 10.0;
    let expected = 3.0 * segment + pi() * 2.0_f64.det_powi(2) * 5.0;
    let check = |s: &mut Session, removed: f64| {
        let got = plate_and_rib - volume(s);
        assert!((got - removed).abs() < 1e-3, "removed {got} mm³, expected {removed} mm³");
        assert!(solid_at(s, 24.0, 20.0, 17.0), "material above the counterbore stays");
        assert!(!solid_at(s, 24.0, 20.0, 15.0), "the counterbore clears the rib");
        assert!(solid_at(s, 24.0, 20.0, 12.0), "the counterbore ends before the plate");
    };
    check(&mut s, expected);

    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    check(&mut reopened, expected);
    change(&mut reopened, "drill_depth", "13 mm");
    check(&mut reopened, expected + pi() * 2.0_f64.det_powi(2) * 2.0);
}

#[test]
fn a_hole_from_its_position_refuses_an_on_face_start_to_extent_and_hostile_values() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    let params = |position: Value, direction: Value| json!({"position": position, "direction": direction, "diameter": 4, "from_position": true, "name": "Hole"});
    let down = json!([0, 0, -1]);
    let error = s.execute("solid.hole", &params(json!([20, 20, 10]), down.clone())).unwrap_err().to_string();
    assert!(error.contains("already on a face"), "{error}");

    let mut to = params(json!([20, 20, 16]), down.clone());
    to["to"] = json!([20, 20, 0]);
    let error = s.execute("solid.hole", &to).unwrap_err().to_string();
    assert!(error.contains("from_position") && error.contains("`to`"), "{error}");

    for p in [params(json!(["NaN", 20, 16]), down.clone()), params(json!([20, 20, 1e100]), down), params(json!([20, 20, 16]), json!([0, 0, 0]))] {
        assert!(s.execute("solid.hole", &p).is_err(), "{p}");
    }
    assert!(s.doc.find_feature("Hole").is_none());
}

#[test]
fn a_position_hole_reports_the_distance_when_its_named_face_moves() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "height", "expression": "16 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": "height", "corner": [0, 0, 0]}));
    let reply = run(&mut s, "solid.hole", json!({"position": [20, 20, 16], "direction": [0, 0, -1], "diameter": 4, "depth": 3, "name": "Hole"}));
    assert!(reply["note"].is_null(), "{reply}");

    change(&mut s, "height", "10 mm");
    let timeline = run(&mut s, "timeline.inspect", json!({"feature": "Hole"}));
    let note = timeline["note"].as_str().expect("the snap distance is reported after the face moves");
    assert!(note.contains("6 mm") && note.contains("first face"), "{note}");
    // Following the face still places the radius-2 bore between z = 10 and z = 7.
    exactly(16_000.0 - volume(&mut s), pi() * 2.0_f64.det_powi(2) * 3.0);
    assert!(!solid_at(&s, 20.0, 20.0, 8.0) && solid_at(&s, 20.0, 20.0, 6.0));
}

fn snap_plate(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "name": "Plate"}));
}

fn snap_drill(position: Value, depth: Value) -> Value {
    json!({"position": position, "direction": [0, 0, -1], "depth": depth, "diameter": 4, "name": "H"})
}

#[test]
fn editing_a_hole_to_a_start_inside_the_body_stays_and_warns_where_creating_it_is_refused() {
    let mut s = crate::session();
    snap_plate(&mut s);
    let inside = s.execute("solid.hole", &snap_drill(json!([20, 20, 5]), json!(11))).unwrap_err().to_string();
    assert!(inside.contains("is not on a face of a body"), "{inside}");
    run(&mut s, "solid.hole", snap_drill(json!([20, 20, 16]), json!(11)));
    // Edited inside the part, the start stays at z = 5 (a 5 mm bore down to the bottom) and the
    // feature says it is inside, as the failed creation above says.
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"position": [20, 20, 5]}}));
    exactly(16_000.0 - volume(&mut s), pi() * 2.0_f64.det_powi(2) * 5.0);
    assert!(said(&s, "H").contains("the hole's start is inside the body"), "{}", said(&s, "H"));
    // Edited beside the part, where the axis reaches no face, it stays there, cuts nothing and says so.
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"position": [60, 20, 16]}}));
    exactly(16_000.0 - volume(&mut s), 0.0);
    assert!(said(&s, "H").contains("meets no face"), "{}", said(&s, "H"));
}

#[test]
fn a_parameter_change_that_covers_a_hole_placed_in_the_air_never_moves_it_silently() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": "h", "name": "Plate"}));
    run(&mut s, "solid.hole", snap_drill(json!([20, 20, 16]), json!(11)));
    change(&mut s, "h", "20 mm");
    // The start stays at z = 16, so the bore spans z 5..16 and z 17..19 is solid.
    assert!(solid_at(&s, 20.0, 20.0, 18.0), "the start moved to the new top face");
    assert!(!solid_at(&s, 20.0, 20.0, 10.0));
    assert!(said(&s, "H").contains("inside"), "{}", said(&s, "H"));
}

#[test]
fn a_hole_a_hair_past_the_edge_is_not_reported_as_a_move_to_a_face_along_its_axis() {
    let mut s = crate::session();
    snap_plate(&mut s);
    // The axis passes 1e-6 mm outside the plate's side: it meets no face, so it is refused, not moved.
    let e = s.execute("solid.hole", &snap_drill(json!([40.000001, 20, 16]), json!(11))).unwrap_err().to_string();
    assert!(e.contains("is not on a face of a body"), "{e}");
}

#[test]
fn a_hole_whose_axis_only_touches_a_cylinder_is_not_a_snap_to_a_face() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "name": "Cyl"}));
    let p = json!({"position": [30, -10, 10], "direction": [-1, 0, 0], "depth": 5, "diameter": 2, "name": "H"});
    // The axis y = -10 touches the radius-10 cylinder along its side line only: no entry, so refused.
    let e = s.execute("solid.hole", &p).unwrap_err().to_string();
    assert!(e.contains("is not on a face of a body"), "{e}");
}

/// Whether the axis enters a body at its first hit is decided on that body, not on a
/// probe scaled by the largest body of the model: a 0.5 mm sheet snaps to its top face and loses
/// pi * 2^2 * 0.3 = 3.7699 mm^3 whether or not a 200 m body lies elsewhere in the design.
#[test]
fn a_thin_sheet_beside_a_huge_body_still_takes_a_start_in_the_air() {
    for far in [false, true] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 0.5, "corner": [0, 0, 0], "body_name": "Sheet"}));
        if far {
            run(
                &mut s,
                "solid.box",
                json!({"length": 200000, "width": 10, "height": 10, "corner": [1000, 0, 0], "body_name": "Big", "operation": "new_body"}),
            );
        }
        let before = body_volume(&mut s, "Sheet");
        let r = run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "depth": 0.3, "diameter": 4, "name": "H"}));
        let note = r["note"].as_str().unwrap_or_default();
        assert!(note.contains("9.5 mm") && note.contains("first face"), "far={far}: {r}");
        exactly(before - body_volume(&mut s, "Sheet"), pi() * 2.0_f64.det_powi(2) * 0.3);
        assert!(!said(&s, "H").contains("not on a face"), "far={far}: {}", said(&s, "H"));
    }
}

/// `from_position` with a start inside the material cuts a sealed void; it says so, with
/// the words the `position_in_component` path uses, and still cuts pi * 2^2 * 3 = 37.699 mm^3.
#[test]
fn a_hole_from_its_position_inside_the_material_warns_of_the_sealed_void() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    let r = run(
        &mut s,
        "solid.hole",
        json!({"position": [20, 20, 5], "direction": [0, 0, -1], "depth": 3, "diameter": 4, "from_position": true, "name": "H"}),
    );
    exactly(16_000.0 - volume(&mut s), pi() * 2.0_f64.det_powi(2) * 3.0);
    assert!(said(&s, "H").contains("the hole's start is inside the body"), "{}: {r}", said(&s, "H"));
    // From the air it is silent: the start is where it was asked to be.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [20, 20, 16], "direction": [0, 0, -1], "depth": 11, "diameter": 4, "from_position": true, "name": "H"}),
    );
    assert_eq!(said(&s, "H"), "");
}

/// A place on a curved face's display facet (0.02 mm inside the Ø40 cylinder, within the fixed
/// 0.025 mm band) is corrected onto the exact face, and the note says how far it moved, on
/// creation and in the timeline: never a silent move.
#[test]
fn a_hole_placed_on_a_display_facet_says_how_far_it_moved_onto_the_face() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Part"}));
    let r = run(&mut s, "solid.hole", json!({"position": [19.98, 0, 20], "direction": [-1, 0, 0], "diameter": 6, "depth": 8, "name": "Hole"}));
    assert!(r["note"].as_str().is_some_and(|n| n.contains("Start moved 0.02 mm")), "{r}");
    let t = run(&mut s, "timeline.inspect", json!({"feature": "Hole"}));
    assert!(t["note"].as_str().is_some_and(|n| n.contains("Start moved 0.02 mm")), "{t}");
    assert_eq!(said(&s, "Hole"), "");
}

#[test]
fn a_snapped_hole_that_removes_nothing_warns() {
    let mut s = crate::session();
    snap_plate(&mut s);
    run(&mut s, "solid.hole", snap_drill(json!([20, 20, 16]), json!(1e-12)));
    assert!(said(&s, "H").contains("the hole removes no material"), "{}", said(&s, "H"));
}

/// A depth the hole cannot read (a number past the range of numeric parameters) is refused, on the
/// face and off the body, never taken as "no depth" (through all), and one that reads but is far
/// past the part is refused by the kernel, not drilled.
#[test]
fn a_depth_that_cannot_be_read_is_refused_never_taken_as_through_all() {
    let mut s = crate::session();
    snap_plate(&mut s);
    for depth in [json!(1e9), json!(1e308), json!(-1e308)] {
        for z in [10, 16] {
            let e = s.execute("solid.hole", &snap_drill(json!([20, 20, z]), depth.clone())).unwrap_err().to_string();
            assert!(e.contains("`depth`"), "z={z} depth={depth}: {e}");
        }
    }
    for depth in [json!(1e8), json!("1e9 mm")] {
        for z in [10, 16] {
            assert!(s.execute("solid.hole", &snap_drill(json!([20, 20, z]), depth.clone())).is_err(), "z={z} depth={depth}");
        }
    }
}

/// A volume to the measure's own accuracy: a hole that cuts a few micrometres too far (0.07 mm^3
/// for a radius-2 bore) fails here, where [`near`] passes it.
fn exactly(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-5, "{a} vs {b}");
}

/// Whether a start is on a face, in the air or inside is decided on the exact faces, not within a
/// tolerance scaled by the part: a start 6 mm over the top of a 2 m plate is in the air, as it is
/// over a 40 mm one. Covered by a taller plate, it then stays at z = 16 and says so, a sealed bore
/// to z = 13 (pi * 2^2 * 3 = 37.699112 mm^3), never moving 4 mm up to the new top.
#[test]
fn a_covered_air_start_in_a_long_plate_stays_and_warns_like_in_a_short_one() {
    for len in [40.0, 2000.0] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": len, "width": 40, "height": "h", "corner": [0, 0, 0], "body_name": "Plate"}));
        let r = run(&mut s, "solid.hole", json!({"position": [20, 20, 16], "direction": [0, 0, -1], "depth": 3, "diameter": 4, "name": "H"}));
        assert!(r["note"].as_str().is_some_and(|n| n.contains("6 mm")), "len={len}: {r}");
        let plate = len * 40.0 * 20.0;
        change(&mut s, "h", "20 mm");
        assert!(said(&s, "H").contains("the hole's start is inside the body"), "len={len}: {}", said(&s, "H"));
        exactly(plate - volume(&mut s), pi() * 2.0_f64.det_powi(2) * 3.0);
        assert!(solid_at(&s, 20.0, 20.0, 17.0), "len={len}: material over the start stays");
        assert!(!solid_at(&s, 20.0, 20.0, 15.9) && !solid_at(&s, 20.0, 20.0, 13.1), "len={len}: the bore runs from z = 16");
        assert!(solid_at(&s, 20.0, 20.0, 12.9), "len={len}: the bore ends at z = 13");
    }
    // Half a millimetre over a 40 mm plate is in the air too: the start moves 0.5 mm to the top.
    let mut s = crate::session();
    snap_plate(&mut s);
    let r = run(&mut s, "solid.hole", snap_drill(json!([20, 20, 10.5]), json!(3)));
    assert!(r["note"].as_str().is_some_and(|n| n.contains("0.5 mm")), "{r}");
    exactly(16_000.0 - volume(&mut s), pi() * 2.0_f64.det_powi(2) * 3.0);
}

/// The same on a 20 m plate with a radius-1 rod joined along its top: the axis x = 101 only
/// touches the rod, so the start 10 mm over the plate moves to the plate's top, as on a 200 mm
/// plate, and drills pi * 1^2 * 3 = 9.424778 mm^3 from there, not from the rod's tangent line.
#[test]
fn an_axis_touching_a_rod_on_a_long_plate_starts_on_the_plate_like_on_a_short_one() {
    for len in [200.0, 20000.0] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": len, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 1, "height": 40, "base": [100, 0, 10.5], "axis": "Y", "operation": "join"}));
        let before = volume(&mut s);
        let r = run(&mut s, "solid.hole", json!({"position": [101, 20, 20], "direction": [0, 0, -1], "depth": 3, "diameter": 2, "name": "H"}));
        assert!(r["note"].as_str().is_some_and(|n| n.contains("10 mm")), "len={len}: {r}");
        exactly(before - volume(&mut s), pi() * 3.0);
        assert!(!solid_at(&s, 101.0, 20.0, 7.1) && solid_at(&s, 101.0, 20.0, 6.9), "len={len}: the bore ends at z = 7");
    }
}

/// A free start inside the body stays where it was put, and the bore starts there: no run-on
/// above it cuts the material over it. From z = 5, 3 deep: pi * 2^2 * 3 = 37.699112 mm^3.
#[test]
fn a_free_start_inside_the_body_has_no_run_on() {
    let mut s = crate::session();
    snap_plate(&mut s);
    run(&mut s, "solid.hole", snap_drill(json!([20, 20, 16]), json!(3)));
    run(&mut s, "timeline.edit", json!({"feature": "H", "set": {"position": [20, 20, 5]}}));
    assert!(said(&s, "H").contains("the hole's start is inside the body"), "{}", said(&s, "H"));
    exactly(16_000.0 - volume(&mut s), pi() * 2.0_f64.det_powi(2) * 3.0);
    assert!(solid_at(&s, 20.0, 20.0, 5.000_1), "material just above the start stays");
    assert!(!solid_at(&s, 20.0, 20.0, 4.999_9), "the bore starts at the start");
}

/// Whether a hole is too shallow to cut is judged on the hole, not on the largest body its axis
/// meets: 0.01 deep in a 20 m plate removes pi * 2^2 * 0.01 = 0.125664 mm^3, and 0.1 deep in a
/// 200 m one 1.256637 mm^3, and neither says it removes nothing.
#[test]
fn a_shallow_hole_in_a_long_plate_does_not_say_it_removes_nothing() {
    for (len, depth) in [(20000.0, 0.01), (200000.0, 0.1)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": len, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        let before = volume(&mut s);
        run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "depth": depth, "diameter": 4, "name": "H"}));
        let removed = before - volume(&mut s);
        assert!((removed - pi() * 4.0 * depth).abs() < 1e-4, "len={len}: {removed}");
        assert!(!said(&s, "H").contains("removes no material"), "len={len}: {}", said(&s, "H"));
    }
}

/// An axis that meets an edge without running along it is not said to run along that edge. Down
/// the plate's side x = 40, square across its top edge, it runs on in the side face: it only
/// touches the body. Through the corner (40, 40, 10) from outside to outside it meets the body at
/// that one point. Along the top edge x = 40, z = 10 it does run along an edge. Into the plate
/// across that edge, (-1, 0, -1) from (50, 20, 20), it enters there: the start moves the
/// 10 * sqrt(2) = 14.142136 mm to the edge, as a pick on that point starts.
#[test]
fn an_axis_crossing_an_edge_is_not_said_to_run_along_it() {
    let mut s = crate::session();
    snap_plate(&mut s);
    run(&mut s, "solid.hole", snap_drill(json!([20, 20, 16]), json!(3)));
    let edit = |s: &mut Session, position: Value, direction: Value| {
        run(s, "timeline.edit", json!({"feature": "H", "set": {"position": position, "direction": direction}}));
        said(s, "H")
    };
    let down_the_side = edit(&mut s, json!([40, 20, 16]), json!([0, 0, -1]));
    assert!(down_the_side.contains("only touches the body's surface") && !down_the_side.contains("edge"), "{down_the_side}");
    let corner = edit(&mut s, json!([50, 30, 20]), json!([-1, 1, -1]));
    assert!(corner.contains("meets the body only at one point") && !corner.contains("runs along"), "{corner}");
    let along = edit(&mut s, json!([40, 50, 10]), json!([0, -1, 0]));
    assert!(along.contains("runs along an edge"), "{along}");
    let into = edit(&mut s, json!([50, 20, 20]), json!([-1, 0, -1]));
    assert!(!into.contains("edge") && !into.contains("removes no material"), "{into}");
    let note = run(&mut s, "timeline.inspect", json!({"feature": "H"}))["note"].as_str().unwrap_or_default().to_owned();
    assert!(note.contains("14.142136 mm"), "{note}");
}

/// #20424: a hole drilled from a tube's axis out through its wall starts on the bore itself, not
/// on the bore's display mesh, whose facets lie inside it by their chord: drilled there, the tool
/// left the material between the facets and the bore. Two Ø4 through holes opposite each other,
/// one drilled, the other its mirror or drilled again from the other side: each removes the
/// cylinder's piece of the wall, the integral over its disc of the wall's length along its axis
/// (the drill point is in the air past the tube), and the tube keeps 4 + 2 faces.
#[test]
fn holes_drilled_out_from_a_tubes_axis_start_on_its_bore() {
    let (ro, ri, r, len) = (30.0_f64, 28.5_f64, 2.0_f64, 900.0_f64);
    // Over the disc w² + z² <= r², the wall's length along the axis at w; w = r sin t.
    let n = 20_000;
    let step = std::f64::consts::PI / n as f64;
    let one: f64 = (0..n)
        .map(|i| {
            let t = -std::f64::consts::FRAC_PI_2 + (i as f64 + 0.5) * step;
            let w = r * t.det_sin();
            2.0 * r * t.det_cos() * ((ro * ro - w * w).sqrt() - (ri * ri - w * w).sqrt()) * r * t.det_cos() * step
        })
        .sum();
    let expected = std::f64::consts::PI * (ro * ro - ri * ri) * len - 2.0 * one;
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    let sketch = |s: &mut Session, x: f64, name: &str| {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [x, x, 0], "y_dir": [0, 0, 1]}, "name": name}));
        run(s, "sketch.point", json!({"point": [0, 0]}));
        run(s, "sketch.finish", json!({}));
    };
    for mirrored in [true, false] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rings"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": ri}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": ro}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Rings", "distance": 450, "distance2": 450, "body_name": "Tube"}));
        sketch(&mut s, s2, "Out");
        run(&mut s, "solid.hole", json!({"sketch": "Out", "diameter": "4 mm", "type": "drilled", "tip_angle": "118 deg", "name": "H1"}));
        if mirrored {
            run(&mut s, "solid.mirror", json!({"features": ["H1"], "plane": {"origin": [0, 0, 0], "normal": [-s2, s2, 0]}}));
        } else {
            sketch(&mut s, -s2, "Back");
            run(&mut s, "solid.hole", json!({"sketch": "Back", "diameter": "4 mm", "type": "drilled", "tip_angle": "118 deg", "name": "H2"}));
        }
        let vol = volume(&mut s);
        assert!((vol - expected).abs() < 1e-3, "mirrored {mirrored}: volume {vol}, expected {expected}");
        let faces = run(&mut s, "model.faces", json!({"body": "Tube"}))["faces"].as_array().map_or(0, Vec::len);
        assert_eq!(faces, 6, "mirrored {mirrored}: the tube's 4 faces and one bore per hole");
    }
}

/// Mirrored parts at `x = +407` and `x = -407` (and `x = 0..100` vs `x = -100..0`) drilled from
/// an explicit sketch plane on their outer planar face with the same axes `{x_dir: [0, 1, 0],
/// y_dir: [0, 0, 1]}` (normal `+X`, pointing outward on `+x` and inward on `-x`) must all drill
/// into the material with no warnings.
#[test]
fn mirrored_parts_on_opposite_x_faces_drill_into_material_with_same_plane_axes() {
    let mut s = crate::session();
    let expected_removed = 2.0 * pi() * 16.0 * 16.0;
    let base_vol = 30.0 * 80.0 * 60.0;
    let specs = [("RightFront", 1.0_f64, 1.0_f64), ("LeftFront", -1.0, 1.0), ("RightRear", 1.0, -1.0), ("LeftRear", -1.0, -1.0)];
    for (body, sx, sy) in specs {
        let x0 = if sx > 0.0 { 407.0 - 30.0 } else { -407.0 };
        let y0 = sy * 200.0 - 40.0;
        run(
            &mut s,
            "solid.box",
            json!({"corner": [x0, y0, 0.0], "length": 30.0, "width": 80.0, "height": 60.0, "body_name": body, "operation": "new"}),
        );
        let sk = format!("Sk_{body}");
        run(&mut s, "sketch.create", json!({"plane": {"origin": [sx * 407.0, 0.0, 0.0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": sk}));
        let y_mid = sy * 200.0;
        run(&mut s, "sketch.point", json!({"point": [y_mid - 15.0, 30.0], "id": "p1"}));
        run(&mut s, "sketch.point", json!({"point": [y_mid + 15.0, 30.0], "id": "p2"}));
        run(&mut s, "sketch.finish", json!({}));
        let hole = format!("Hole_{body}");
        run(&mut s, "solid.hole", json!({"sketch": sk, "points": ["p1", "p2"], "diameter": 8, "depth": 16, "targets": [body], "name": hole}));
        assert_eq!(said(&s, &hole), "", "{body} should drill cleanly with no warning");
        near(base_vol - body_volume(&mut s, body), expected_removed);
        for dy in [-15.0, 15.0] {
            assert!(!solid_at(&s, sx * 399.0, y_mid + dy, 30.0), "{body}: bore at y = {}", y_mid + dy);
            assert!(solid_at(&s, sx * 385.0, y_mid + dy, 30.0), "{body}: solid past depth at y = {}", y_mid + dy);
        }
    }

    // Both `x = 0..100` and `x = -100..0`, with explicit plane normal pointing either `+X` or `-X`.
    for (body, x0, face_x, sx) in [("RightBlock", 0.0, 100.0, 1.0_f64), ("LeftBlock", -100.0, -100.0, -1.0)] {
        for (tag, x_dir, y_dir) in [("pos_n", [0, 1, 0], [0, 0, 1]), ("neg_n", [0, 0, 1], [0, 1, 0])] {
            let mut s = crate::session();
            run(
                &mut s,
                "solid.box",
                json!({"corner": [x0, -30.0, 0.0], "length": 100.0, "width": 60.0, "height": 50.0, "body_name": body, "operation": "new"}),
            );
            run(&mut s, "sketch.create", json!({"plane": {"origin": [face_x, 0.0, 0.0], "x_dir": x_dir, "y_dir": y_dir}, "name": "Pts"}));
            let (p1, p2) = if tag == "pos_n" { ([-10.0, 25.0], [10.0, 25.0]) } else { ([25.0, -10.0], [25.0, 10.0]) };
            run(&mut s, "sketch.point", json!({"point": p1, "id": "p1"}));
            run(&mut s, "sketch.point", json!({"point": p2, "id": "p2"}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["p1", "p2"], "diameter": 8, "depth": 16, "targets": [body], "name": "H"}));
            assert_eq!(said(&s, "H"), "", "{body} {tag}");
            near(100.0 * 60.0 * 50.0 - body_volume(&mut s, body), expected_removed);
            for y in [-10.0, 10.0] {
                assert!(!solid_at(&s, sx * 92.0, y, 25.0), "{body} {tag}: bore at y = {y}");
                assert!(solid_at(&s, sx * 75.0, y, 25.0), "{body} {tag}: solid past depth at y = {y}");
            }
        }
    }
}

/// Sketch-point holes on edges, corners and small bodies (where a tiny `size * 1e-6` probe lies
/// inside the boundary tolerance band) drill into the material symmetrically on every side.
#[test]
fn sketch_holes_on_all_edges_corners_and_small_bodies_drill_symmetrically() {
    let half = pi() * 25.0 * 8.0 / 2.0;
    let quarter = pi() * 25.0 * 8.0 / 4.0;
    // Edges on both `-X`/`+X` and `-Y`/`+Y` faces from the underside (`z = 0`, normal `+Z`).
    for (pt, probe) in [([0.0, 20.0], [2.0, 20.0]), ([40.0, 20.0], [38.0, 20.0]), ([20.0, 0.0], [20.0, 2.0]), ([20.0, 40.0], [20.0, 38.0])] {
        let mut s = crate::session();
        box_part(&mut s);
        let ids = points_sketch(&mut s, 0.0, &[pt]);
        drill(&mut s, &ids, json!({"depth": 8}));
        assert_eq!(said(&s, "H"), "", "edge {pt:?}");
        near(removed(&mut s), half);
        assert!(!solid_at(&s, probe[0], probe[1], 4.0) && solid_at(&s, probe[0], probe[1], 14.0), "edge {pt:?}");
    }
    // All four corners from the underside (`z = 0`, normal `+Z`).
    for (pt, probe) in [([0.0, 0.0], [2.0, 2.0]), ([40.0, 0.0], [38.0, 2.0]), ([0.0, 40.0], [2.0, 38.0]), ([40.0, 40.0], [38.0, 38.0])] {
        let mut s = crate::session();
        box_part(&mut s);
        let ids = points_sketch(&mut s, 0.0, &[pt]);
        drill(&mut s, &ids, json!({"depth": 8}));
        assert_eq!(said(&s, "H"), "", "corner {pt:?}");
        near(removed(&mut s), quarter);
        assert!(!solid_at(&s, probe[0], probe[1], 4.0) && solid_at(&s, probe[0], probe[1], 14.0), "corner {pt:?}");
    }
    // A small 10 mm cube at `x = -407..-397` (diagonal ~17 mm, where `size * 1e-6` is inside the
    // B-rep boundary zone tolerance): explicit plane with normal `+X` must still drill `+X`.
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-407.0, -5.0, 0.0], "length": 10.0, "width": 10.0, "height": 10.0, "body_name": "SmallBlock", "operation": "new"}),
    );
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-407.0, 0.0, 0.0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [0.0, 5.0], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["p1"], "diameter": 4, "depth": 5, "targets": ["SmallBlock"], "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    near(1000.0 - body_volume(&mut s, "SmallBlock"), pi() * 4.0 * 5.0);
    assert!(!solid_at(&s, -405.0, 0.0, 5.0) && solid_at(&s, -400.0, 0.0, 5.0));
}

/// `flip: true` reverses the auto-detected drill direction: into the other side when material
/// exists on both sides, or into empty air (with a no-material warning rather than silent zero
/// removal) when material lies on only one side.
#[test]
fn sketch_hole_flip_reverses_direction_and_warns_when_removing_no_material() {
    // Material on one side only (`x = -407..-377`): default drills `+X`, `flip: true` drills `-X`
    // into empty air and warns.
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-407.0, -40.0, 0.0], "length": 30.0, "width": 80.0, "height": 60.0, "body_name": "LeftArm", "operation": "new"}),
    );
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-407.0, 0.0, 0.0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [-15.0, 30.0], "id": "p1"}));
    run(&mut s, "sketch.point", json!({"point": [15.0, 30.0], "id": "p2"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.hole",
        json!({"sketch": "Pts", "points": ["p1", "p2"], "diameter": 8, "depth": 16, "flip": true, "targets": ["LeftArm"], "name": "AirHole"}),
    );
    near(body_volume(&mut s, "LeftArm"), 30.0 * 80.0 * 60.0);
    assert!(said(&s, "AirHole").contains("2 of 2 holes remove no material"), "{}", said(&s, "AirHole"));

    // Material on both sides (offset sketch inside a box at z = 10): default drills down (-Z),
    // `flip: true` drills up (+Z).
    let mut s = crate::session();
    box_part(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "10 mm", "name": "Mid"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Mid", "points": ["p1"], "diameter": 10, "depth": 6, "flip": true, "name": "UpHole"}));
    assert_eq!(said(&s, "UpHole"), "");
    assert!(!solid_at(&s, 20.0, 20.0, 13.0) && solid_at(&s, 20.0, 20.0, 7.0) && solid_at(&s, 20.0, 20.0, 18.0));
}

/// On a C-shaped body at `x = -407` with another flange standing further along `-X` (across an air
/// gap), a sketch on the `x = -407` face (exact or within the B-rep boundary tolerance) drills
/// `+X` into that face, not `-X` across the air gap.
#[test]
fn sketch_hole_on_face_with_flange_across_gap_drills_its_own_face() {
    for x_plane in [-407.0_f64, -407.0 - 1e-6] {
        let mut s = crate::session();
        // Main wall at x = -407..-380, joined at z = 0..10 to a parallel flange at x = -440..-430.
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-407.0, -30.0, 0.0], "length": 27.0, "width": 60.0, "height": 50.0, "body_name": "Bracket", "operation": "new"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-440.0, -30.0, 0.0], "length": 33.0, "width": 60.0, "height": 10.0, "operation": "join", "targets": ["Bracket"]}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-440.0, -30.0, 10.0], "length": 10.0, "width": 60.0, "height": 40.0, "operation": "join", "targets": ["Bracket"]}),
        );
        let base = body_volume(&mut s, "Bracket");
        run(&mut s, "sketch.create", json!({"plane": {"origin": [x_plane, 0.0, 0.0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Pts"}));
        run(&mut s, "sketch.point", json!({"point": [0.0, 30.0], "id": "p1"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.hole", json!({"sketch": "Pts", "points": ["p1"], "diameter": 8, "depth": 16, "targets": ["Bracket"], "name": "H"}));
        assert_eq!(said(&s, "H"), "", "plane x = {x_plane}");
        near(base - body_volume(&mut s, "Bracket"), pi() * 16.0 * 16.0);
        assert!(!solid_at(&s, -399.0, 0.0, 30.0), "plane x = {x_plane}: drilled into main wall");
        assert!(solid_at(&s, -435.0, 0.0, 30.0), "plane x = {x_plane}: far flange untouched");
    }
}

/// Existing designs keep the legacy sketch-hole priority order: any spot touching `-n` wins over
/// spots touching `+n` (even when more spots touch `+n`), and when no spot touches either side,
/// look-ahead along `-n` wins over `+n` (even when material lies closer along `+n`).
#[test]
fn saved_sketch_holes_keep_legacy_tie_break_and_look_ahead_order() {
    // 1. Mixed-side touching spots: two spots touch `+Z` on `High`, one spot touches `-Z` on
    // `Low`. Legacy rule: any `-n` touch wins, so the hole drills `-Z` into `Low`.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 40, "height": 10, "body_name": "Low", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 10], "length": 20, "width": 40, "height": 10, "body_name": "High", "operation": "new"}));
    let low_base = body_volume(&mut s, "Low");
    let high_base = body_volume(&mut s, "High");
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "10 mm", "name": "Split"}));
    run(&mut s, "sketch.point", json!({"point": [30, 10], "id": "p_up1"}));
    run(&mut s, "sketch.point", json!({"point": [30, 30], "id": "p_up2"}));
    run(&mut s, "sketch.point", json!({"point": [10, 20], "id": "p_down"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Split", "points": ["p_up1", "p_up2", "p_down"], "diameter": 6, "depth": 5, "name": "H"}));
    near(low_base - body_volume(&mut s, "Low"), pi() * 9.0 * 5.0);
    near(body_volume(&mut s, "High"), high_base);
    assert!(!solid_at(&s, 10.0, 20.0, 7.5) && solid_at(&s, 10.0, 20.0, 2.0));
    assert!(solid_at(&s, 30.0, 10.0, 12.5) && solid_at(&s, 30.0, 30.0, 12.5));

    // 2. Floating look-ahead: sketch at z = 12 between plates at z = 0..6 and z = 14..20 is
    // closer to the upper plate (+Z, 2 mm) than the lower plate (-Z, 6 mm), touching neither.
    // Legacy rule: `-n` ahead wins over `+n`, so the hole still drills `-Z` into the lower plate.
    let mut s = crate::session();
    slotted_part(&mut s, 6.0, 14.0);
    let base = volume(&mut s);
    let ids = points_sketch(&mut s, 12.0, &[[20.0, 20.0]]);
    drill(&mut s, &ids, json!({"depth": 4}));
    near(base - volume(&mut s), pi() * 25.0 * 4.0);
    assert!(!solid_at(&s, 20.0, 20.0, 4.0) && solid_at(&s, 20.0, 20.0, 16.0));
}

#[cfg(feature = "solidcore")]
/// Build a ring sector (r 988..1000+eps, z -85..5, -63°..-45°) and drill two through countersunk
/// holes (Ø 6.6, cs Ø 12.4, 90°) from a sketch on the plane tangent to r = 1000 at θ = -60.95°.
fn ring_sector_with_tangent_countersink(eps: f64, inward_plane_normal: bool, flip: bool) -> (Session, f64) {
    let mut s = crate::session();
    let (a0, a1) = (-63.0_f64.to_radians(), -45.0_f64.to_radians());
    let (r_in, r_out) = (988.0_f64, 1000.0 + eps);
    let pt = |r: f64, a: f64| [r * a.det_cos(), r * a.det_sin()];

    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -85.0, "name": "Sector"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0.0, 0.0], "start": pt(r_in, a0), "sweep": 18.0, "id": "inner"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0.0, 0.0], "start": pt(r_out, a0), "sweep": 18.0, "id": "outer"}));
    run(&mut s, "sketch.line", json!({"points": ["inner.start", "outer.start"]}));
    run(&mut s, "sketch.line", json!({"points": ["inner.end", "outer.end"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["inner"], "type": "radius", "value": r_in}));
    run(&mut s, "sketch.dimension", json!({"entities": ["outer"], "type": "radius", "value": r_out}));
    run(&mut s, "sketch.finish", json!({}));
    let mid = 0.5 * (a0 + a1);
    run(
        &mut s,
        "solid.extrude",
        json!({
            "sketch": "Sector",
            "profiles": [{"point": pt(0.5 * (r_in + r_out), mid)}],
            "distance": 90.0,
            "operation": "new",
            "body_name": "SectorBody",
        }),
    );
    {
        let state = s.model.state();
        let has_outer_radius =
            state.body("SectorBody").unwrap().body.record().faces.iter().any(
                |f| matches!(f.surface, solidcraft_kernel::api::record::brep::Surface::Cylinder { radius, .. } if (radius - r_out).abs() < 1e-10),
            );
        assert!(has_outer_radius, "eps = {eps:e}: outer cylindrical face did not keep radius {r_out}");
    }
    let base_vol = body_volume(&mut s, "SectorBody");

    let theta = -60.95_f64.to_radians();
    let (c, sn) = (theta.det_cos(), theta.det_sin());
    let x_dir = if inward_plane_normal { [sn, -c, 0.0] } else { [-sn, c, 0.0] };
    run(
        &mut s,
        "sketch.create",
        json!({
            "plane": {"origin": [1000.0 * c, 1000.0 * sn, 0.0], "x_dir": x_dir, "y_dir": [0.0, 0.0, 1.0]},
            "name": "HolePts",
        }),
    );
    run(&mut s, "sketch.point", json!({"point": [0.0, -20.0], "id": "p1"}));
    run(&mut s, "sketch.point", json!({"point": [0.0, -60.0], "id": "p2"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "sketch": "HolePts",
            "points": ["p1", "p2"],
            "type": "countersink",
            "diameter": 6.6,
            "cs_diameter": 12.4,
            "cs_angle": "90 deg",
            "flip": flip,
            "targets": ["SectorBody"],
            "name": "Hole",
        }),
    );
    (s, base_vol)
}

#[cfg(feature = "solidcore")]
/// Countersunk holes sketched on a plane tangent to a cylindrical face succeed and preserve
/// continuous removed volume when the cylinder protrudes past the sketch plane by sub-tolerance
/// amounts (1e-9 .. 1e-6 mm) as well as below and above the tolerance band.
#[test]
fn countersunk_hole_on_plane_tangent_to_cylinder_succeeds_across_tolerance_band() {
    let bore_area_two = 2.0 * pi() * 3.3 * 3.3;
    let (mut ref_s, ref_base) = ring_sector_with_tangent_countersink(0.0, false, false);
    assert_eq!(said(&ref_s, "Hole"), "");
    let ref_removed = ref_base - body_volume(&mut ref_s, "SectorBody");
    assert!((ref_removed - 1045.483).abs() < 0.5, "reference removed volume {ref_removed} mm³");

    // Outward tangent plane normal across the full negative, sub-tolerance, and positive sweep.
    for eps in [-1e-7, 0.0, 1e-9, 1e-8, 3e-8, 6.3e-8, 1e-7, 4e-7, 1e-6, 0.1] {
        let (mut s, base_vol) = ring_sector_with_tangent_countersink(eps, false, false);
        assert_eq!(said(&s, "Hole"), "", "outward normal eps = {eps:e}");
        {
            let state = s.model.state();
            let body = &state.body("SectorBody").unwrap().body;
            assert!(body.validity().is_empty(), "outward normal eps = {eps:e}: {:?}", body.validity());
        }
        let removed = base_vol - body_volume(&mut s, "SectorBody");
        let expected = ref_removed + bore_area_two * eps;
        assert!((removed - expected).abs() < 0.05, "outward normal eps = {eps:e}: removed {removed:.6} mm³, expected {expected:.6} mm³");
    }

    // Inward tangent plane normal across the sub-tolerance band (drilling inward from the outer face).
    for eps in [-1e-7, 0.0, 1e-9, 1e-8, 3e-8, 6.3e-8, 1e-7, 4e-7, 1e-6] {
        let (mut s, base_vol) = ring_sector_with_tangent_countersink(eps, true, false);
        assert_eq!(said(&s, "Hole"), "", "inward normal eps = {eps:e}");
        {
            let state = s.model.state();
            let body = &state.body("SectorBody").unwrap().body;
            assert!(body.validity().is_empty(), "inward normal eps = {eps:e}: {:?}", body.validity());
        }
        let removed = base_vol - body_volume(&mut s, "SectorBody");
        let expected = ref_removed + bore_area_two * eps;
        assert!((removed - expected).abs() < 0.05, "inward normal eps = {eps:e}: removed {removed:.6} mm³, expected {expected:.6} mm³");
    }
}

#[cfg(feature = "solidcore")]
/// Flipping a countersunk hole sketched on a plane tangent to a cylindrical face (so it drills away
/// from the cylinder into air) succeeds cleanly across the sub-tolerance band instead of failing in
/// boolean radial-sector culling.
#[test]
fn countersunk_hole_on_plane_tangent_to_cylinder_with_flip_succeeds_across_tolerance_band() {
    for inward in [false, true] {
        for eps in [0.0, 1e-9, 1e-8, 6.3e-8, 4e-7] {
            let (mut s, base_vol) = ring_sector_with_tangent_countersink(eps, inward, true);
            {
                let id = s.doc.find_feature("Hole").unwrap().id;
                let res = s.model.result(id).unwrap();
                assert!(res.error.is_none(), "inward={inward} eps={eps:e}: {:?}", res.error);
                assert!(
                    res.warning.as_deref().is_some_and(|w| w.contains("remove no material")),
                    "inward={inward} eps={eps:e}: expected no-material warning, got {:?}",
                    res.warning
                );
                let state = s.model.state();
                let body = &state.body("SectorBody").unwrap().body;
                assert!(body.validity().is_empty(), "inward={inward} eps={eps:e}: {:?}", body.validity());
            }
            let after_vol = body_volume(&mut s, "SectorBody");
            assert!((after_vol - base_vol).abs() < 1e-3, "inward={inward} eps={eps:e}: flipped hole changed volume {base_vol} -> {after_vol}");
        }
    }
}

/// A start 1.5 mm in the air beside a cylinder's side is in the air whatever the cylinder's size:
/// beside one of radius 10 and one of radius 1000 alike, the start moves the 1.5 mm along the
/// radial axis (-1, 0, 0) to the side, and the bore of radius 2, 3 deep from there, ends on the
/// plane x = r - 3. Beside the radius-10 one its volume is the integral over its disc of the
/// side's height over that plane, 2 sqrt(4 - y^2) (sqrt(r^2 - y^2) - (r - 3)) over y in -2..2
/// (y = 2 sin t). Grown by 4.5 mm, the side covers the start, which stays 3 mm inside and says
/// so: the hole was placed in the air.
#[test]
fn a_start_in_the_air_beside_a_large_cylinder_moves_to_it_like_beside_a_small_one() {
    for r in [10.0_f64, 1000.0] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "r", "expression": format!("{r} mm")}));
        run(&mut s, "solid.cylinder", json!({"radius": "r", "height": 2.0 * r, "body_name": "C"}));
        let before = volume(&mut s);
        let reply = run(&mut s, "solid.hole", json!({"position": [r + 1.5, 0, r], "direction": [-1, 0, 0], "depth": 3, "diameter": 4, "name": "H"}));
        let note = reply["note"].as_str().unwrap_or_default();
        assert!(note.contains("Start moved 1.5 mm") && note.contains("first face"), "r={r}: {reply}");
        if r < 100.0 {
            let n = 20_000;
            let step = std::f64::consts::PI / n as f64;
            let expected: f64 = (0..n)
                .map(|i| {
                    let t = -std::f64::consts::FRAC_PI_2 + (i as f64 + 0.5) * step;
                    let y = 2.0 * t.det_sin();
                    2.0 * 2.0 * t.det_cos() * ((r * r - y * y).sqrt() - (r - 3.0)) * 2.0 * t.det_cos() * step
                })
                .sum();
            let removed = before - volume(&mut s);
            assert!((removed - expected).abs() < 1e-3, "r={r}: removed {removed} mm^3, expected {expected}");
        }
        assert!(!solid_at(&s, r - 2.99, 0.0, r) && solid_at(&s, r - 3.01, 0.0, r), "r={r}: the bore ends at x = r - 3");
        change(&mut s, "r", &format!("{} mm", r + 4.5));
        assert!(said(&s, "H").contains("the hole's start is inside the body"), "r={r}: {}", said(&s, "H"));
    }
}

/// An axis entering a 0.1 mm sheet at its top edge enters it there however long the sheet is:
/// down (-1, 0, -1) from 9.5 mm out and 9.5 mm over the edge x = len, z = t, the start moves the
/// 9.5 sqrt(2) = 13.435029 mm to the edge, on a sheet 40, 400 and (0.5 mm thick) 2000 long. On the
/// axis 0.03 mm past the edge, inside the sheet, the hole has taken the material.
#[test]
fn an_axis_entering_a_thin_sheet_at_an_edge_moves_to_it_on_a_long_sheet_too() {
    for (len, t, depth) in [(40.0_f64, 0.1_f64, 0.06), (400.0, 0.1, 0.06), (2000.0, 0.5, 0.3)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": len, "width": 40, "height": t, "corner": [0, 0, 0], "body_name": "S"}));
        let reply = s.execute(
            "solid.hole",
            &json!({"position": [len + 9.5, 20, t + 9.5], "direction": [-1, 0, -1], "depth": depth, "diameter": 4, "name": "H"}),
        );
        let note = reply.as_ref().map(|r| r["note"].as_str().unwrap_or_default().to_owned()).map_err(|e| e.to_string());
        assert!(note.as_ref().is_ok_and(|n| n.contains("Start moved 13.435029 mm")), "len={len}: {note:?}");
        assert_eq!(said(&s, "H"), "", "len={len}");
        let past = 0.03 / 2.0_f64.sqrt();
        assert!(!solid_at(&s, len - past, 20.0, t - past), "len={len}: the hole cuts the sheet past the edge");
    }
}

/// A start over a sphere's pole, on the axis through it: the axis enters the sphere straight on at
/// the pole (0, 0, 20), as 1e-9 mm off it. From z = 25 the start moves 5 mm, from z = 20.5 0.5 mm.
/// The radius-1 bore, 2 deep from the pole, removes the cap over z = 18 within radius 1: the
/// integral of 2 pi rho (sqrt(400 - rho^2) - 18) over rho in 0..1,
/// 2 pi / 3 (8000 - 399^1.5) - 18 pi = 6.2439 mm^3.
#[test]
fn an_axis_through_a_spheres_pole_moves_to_the_pole() {
    let expected = 2.0 * pi() / 3.0 * (8000.0 - 399.0_f64.det_powf(1.5)) - 18.0 * pi();
    for (x, z, moved) in [(0.0, 25.0, "Start moved 5 mm"), (0.0, 20.5, "Start moved 0.5 mm"), (1e-9, 25.0, "Start moved 5 mm")] {
        let mut s = crate::session();
        run(&mut s, "solid.sphere", json!({"radius": 20, "center": [0, 0, 0], "body_name": "S"}));
        let before = volume(&mut s);
        let reply = s.execute("solid.hole", &json!({"position": [x, 0, z], "direction": [0, 0, -1], "depth": 2, "diameter": 2, "name": "H"}));
        let note = reply.as_ref().map(|r| r["note"].as_str().unwrap_or_default().to_owned()).map_err(|e| e.to_string());
        assert!(note.as_ref().is_ok_and(|n| n.contains(moved)), "({x}, {z}): {note:?}");
        let removed = before - volume(&mut s);
        assert!((removed - expected).abs() < 1e-3, "({x}, {z}): removed {removed} mm^3, expected {expected}");
    }
}

/// A start in the plane of an L-shaped top face, in its notch: the face's outline does not hold it
/// (the hull of its corners does), so it is on no face. Without a direction it is refused; down
/// the axis through the notch meets no face, so it is refused too. Over the mouth of a through
/// bore (radius 2, pi 4 10 = 125.66 mm^3) in the same face a start still counts as on the face,
/// and a wider hole there cuts.
#[test]
fn a_start_in_the_notch_of_an_l_shaped_face_is_not_on_the_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "L"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "corner": [20, 20, -5], "operation": "cut"}));
    let v0 = volume(&mut s);
    exactly(v0, 40.0 * 40.0 * 10.0 - 20.0 * 20.0 * 10.0);
    for p in [json!({"position": [30, 30, 10], "diameter": 4}), json!({"position": [30, 30, 10], "direction": [0, 0, -1], "depth": 3, "diameter": 4})]
    {
        let e = s.execute("solid.hole", &p).map(|r| r.to_string()).map_err(|e| e.to_string());
        assert!(e.as_ref().is_err_and(|e| e.contains("is not on a face of a body")), "{p}: {e:?}");
    }
    exactly(volume(&mut s), v0);
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": 4}));
    let v1 = volume(&mut s);
    exactly(v0 - v1, pi() * 4.0 * 10.0);
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": 8, "depth": 2}));
    assert!(volume(&mut s) < v1, "the wider hole cuts round the bore");
}

/// Whether a start is on a face is decided where the bodies are placed, not where their
/// component's definition puts them. Part's 40 x 40 x 10 Plate, moved 100 mm along x: with the
/// design active, (20, 20, 10), where the Plate's top would be unmoved, is in the air, so a hole
/// there is refused and nothing is cut, and (120, 20, 10) on the moved top drills pi 2^2 3. With
/// Part active and a 20 mm Tall block of the design at the origin, (120, 20, 20) is 10 mm over the
/// moved Plate, in the air: it is refused, though in Part's frame it is (20, 20, 20), the top of
/// the Tall block in the design's.
#[test]
fn a_start_is_on_a_face_where_a_moved_components_body_is_placed() {
    for tall in [false, true] {
        let mut s = crate::session();
        if tall {
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "Tall"}));
        }
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
        if !tall {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        let v0 = volume(&mut s);
        let air = if tall { json!([120, 20, 20]) } else { json!([20, 20, 10]) };
        let e = s.execute("solid.hole", &json!({"position": air, "diameter": 4, "depth": 3})).map(|r| r.to_string()).map_err(|e| e.to_string());
        assert!(e.as_ref().is_err_and(|e| e.contains("is not on a face of a body")), "tall={tall}: {e:?}");
        exactly(volume(&mut s), v0);
        if !tall {
            run(&mut s, "solid.hole", json!({"position": [120, 20, 10], "diameter": 4, "depth": 3}));
            exactly(v0 - volume(&mut s), pi() * 4.0 * 3.0);
        }
    }
}

/// Whether a start is on a face is decided on the exact surface by fixed lengths, the same for
/// every part size: swept over parts 10 to 5000 across, a plate's top, a cylinder's side, a
/// cone's side and a sphere, each drilled square into the face by a Ø4 × 3 hole from a start `d`
/// off the face:
/// - 1e-7 off either way is within the model's tolerance, on the face: it starts there silently;
/// - inside a convex curved face by 1e-4 or 1e-2 mm (within the 0.025 mm band a pick on its
///   display facets lies in) it starts on the exact surface and its note says it moved `d`;
///   inside the plate by as little it is in the material and refused, and so it is beside a
///   face that bends away from the material, whose facet chords lie in the air: a bore of R5 or
///   R20 in a block, and the inner side of a torus (a saddle), while the torus's outer side,
///   convex, takes the band;
/// - inside by 0.5 or 3 mm it is in the material and refused, whatever the size or the face;
/// - in the air by 1e-3 or 3 mm it is not taken by the band: it moves along the axis to the face
///   and its note says how far.
///
/// Every hole that is made starts on the exact surface and its bore ends 3 deep from there.
#[test]
fn a_start_is_on_a_face_by_the_same_fixed_lengths_at_every_size() {
    let (c25, s25) = (25f64.to_radians().det_cos(), 25f64.to_radians().det_sin());
    // (kind, the commands that make the solid, a point on the face, the unit direction square
    // into the material there, whether the face is convex towards the material there)
    let mut cases: Vec<(String, Vec<Value>, Vec3, Vec3, bool)> = Vec::new();
    for size in [10.0_f64, 200.0, 1000.0, 5000.0] {
        let half = size / 2.0;
        let kinds: [(&str, Value, Vec3, Vec3); 4] = [
            (
                "plane",
                json!({"cmd": "solid.box", "length": size, "width": size, "height": size, "corner": [0, 0, 0]}),
                Vec3::new(half, half, size),
                Vec3::new(0.0, 0.0, -1.0),
            ),
            ("cylinder", json!({"cmd": "solid.cylinder", "radius": half, "height": size}), Vec3::new(half, 0.0, half), Vec3::new(-1.0, 0.0, 0.0)),
            // Radius size/2 at z = 0 to size/4 at z = size: radius 3 size/8 at mid-height. The
            // axis is square to the cone's axis, so a start `d` along it from the side is `d`
            // from where the axis meets the side.
            (
                "cone",
                json!({"cmd": "solid.cone", "radius": half, "top_radius": size / 4.0, "height": size}),
                Vec3::new(3.0 * size / 8.0, 0.0, half),
                Vec3::new(-1.0, 0.0, 0.0),
            ),
            (
                "sphere",
                json!({"cmd": "solid.sphere", "radius": half, "center": [0, 0, 0]}),
                Vec3::new(c25, 0.0, s25) * half,
                Vec3::new(-c25, 0.0, -s25),
            ),
        ];
        for (kind, solid, face, dir) in kinds {
            cases.push((format!("{kind} {size} across"), vec![solid], face, dir, kind != "plane"));
        }
    }
    // A bore in a block 100 x 100 x 40: the block with a cylinder 60 tall cut from it.
    for r in [5.0_f64, 20.0] {
        let block = json!({"cmd": "solid.box", "length": 100, "width": 100, "height": 40, "corner": [-50, -50, 0], "body_name": "Block"});
        let tool = json!({"cmd": "solid.cylinder", "radius": r, "height": 60, "base": [0, 0, -10], "body_name": "Tool"});
        let cut = json!({"cmd": "solid.combine", "target": "Block", "tools": ["Tool"], "operation": "cut"});
        cases.push((format!("bore R{r}"), vec![block, tool, cut], Vec3::new(r, 0.0, 20.0), Vec3::new(1.0, 0.0, 0.0), false));
    }
    // A torus R20 r5 about z: its inner side bends away from the material round the ring (a
    // saddle), its outer side round the material both ways.
    let torus = json!({"cmd": "solid.torus", "major": 20, "minor": 5});
    cases.push(("torus inner side".into(), vec![torus.clone()], Vec3::new(15.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), false));
    cases.push(("torus outer side".into(), vec![torus], Vec3::new(25.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), true));
    for (kind, solids, face, dir, convex) in &cases {
        for (off, expect) in [
            (1e-7, "on"),
            (-1e-7, "on"),
            (1e-4, if *convex { "moved" } else { "in" }),
            (1e-2, if *convex { "moved" } else { "in" }),
            (0.5, "in"),
            (3.0, "in"),
            (-1e-3, "moved"),
            (-3.0, "moved"),
        ] {
            let what = format!("{kind}, start {off} mm inside");
            let mut s = crate::session();
            for solid in solids {
                let mut solid = solid.clone();
                let cmd = solid.as_object_mut().and_then(|o| o.remove("cmd")).unwrap();
                run(&mut s, cmd.as_str().unwrap(), solid);
            }
            let start = *face + *dir * off;
            let hole = json!({"position": [start.x, start.y, start.z], "direction": [dir.x, dir.y, dir.z], "diameter": 4, "depth": 3, "name": "H"});
            match s.execute("solid.hole", &hole) {
                Err(e) => {
                    assert_eq!(expect, "in", "{what}: refused: {e}");
                    assert!(e.to_string().contains("is not on a face of a body"), "{what}: {e}");
                }
                Ok(reply) => {
                    assert_ne!(expect, "in", "{what}: accepted ({reply}), so a start in the material was taken onto the face");
                    assert_eq!(said(&s, "H"), "", "{what}");
                    let note = reply["note"].as_str().unwrap_or_default();
                    if expect == "on" {
                        assert!(note.is_empty(), "{what}: {reply}");
                    } else {
                        assert!(note.contains(&format!("Start moved {} mm", off.abs())), "{what}: {reply}");
                    }
                    let (empty, solid) = (*face + *dir * 2.99, *face + *dir * 3.01);
                    assert!(!solid_at(&s, empty.x, empty.y, empty.z) && solid_at(&s, solid.x, solid.y, solid.z), "{what}: the bore ends 3 deep");
                    run(&mut s, "timeline.suppress", json!({"feature": "H"}));
                    let f = s.doc.find_feature("H").unwrap().clone();
                    let at = solidcraft_doc::hole_start(&s.model.state(), &f, start, *dir);
                    assert!(at.dist(*face) < 1e-6, "{what}: the hole starts at {at:?}, not on the face at {face:?}");
                }
            }
        }
    }
}

/// A pocket 4 x 4 x 2 cut from the top (z = 0) of a 10 x 10 x 10 block (z -10..0), then a drilled
/// hole d1.5, depth 2.3, tip 118 degrees at (0, 0, z0) pointing down; the volume it removes.
fn pocket_hole_removed(z0: f64, extra: Value) -> (f64, Value) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, -10], "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "pk"}));
    run(&mut s, "sketch.line", json!({"points": [[-2, -2], [2, -2], [2, 2], [-2, 2], [-2, -2]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "pk", "operation": "cut", "distance": 2, "direction": "negative", "name": "pocket"}));
    let before = volume(&mut s);
    let mut params = json!({"position": [0, 0, z0], "direction": [0, 0, -1], "diameter": 1.5, "type": "drilled", "depth": 2.3, "tip_angle": "118 deg", "name": "h"});
    if let (Some(p), Some(e)) = (params.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    let reply = run(&mut s, "solid.hole", params);
    (before - volume(&mut s), reply)
}

/// The case from the hole-start-over-an-opening report, with default options: a start in the
/// plane of the top face, over the pocket's mouth, starts there, not on the floor. From z = 0 the
/// drill passes 2 mm of air to the floor, then cuts 0.3 mm of the d1.5 bore and the 118 degree
/// tip: pi r^2 0.3 + pi r^2 (r / tan 59 degrees) / 3 with r = 0.75 (0.795595850 mm3). Before the
/// fix it started on the floor and removed pi r^2 2.3 + tip (4.329887586 mm3).
#[test]
fn a_hole_over_a_pockets_mouth_starts_in_the_plane_of_the_face_not_on_the_floor() {
    let r = 0.75_f64;
    let tip = pi() * r * r * (r / 59.0_f64.to_radians().det_tan()) / 3.0;
    let from_position = pi() * r * r * 0.3 + tip;
    let (removed, reply) = pocket_hole_removed(0.0, json!({}));
    assert!((removed - from_position).abs() < 1e-6, "removed {removed}, expected {from_position}");
    assert!(reply["note"].is_null(), "{reply}");
}

/// `from_position` gives the same hole over the mouth, and a hole on the floor is the full one.
#[test]
fn a_hole_from_its_position_over_a_pockets_mouth_and_one_on_the_floor_are_unchanged() {
    let r = 0.75_f64;
    let tip = pi() * r * r * (r / 59.0_f64.to_radians().det_tan()) / 3.0;
    let (removed, _) = pocket_hole_removed(0.0, json!({"from_position": true}));
    assert!((removed - (pi() * r * r * 0.3 + tip)).abs() < 1e-6, "{removed}");
    let (removed, _) = pocket_hole_removed(-2.0, json!({}));
    assert!((removed - (pi() * r * r * 2.3 + tip)).abs() < 1e-6, "{removed}");
}

/// A start truly in the air above the top face (z = 1) still moves down along the axis to the
/// first face it meets: over the mouth that is the floor at z = -2, 3 mm below, and it says so.
#[test]
fn a_hole_in_the_air_above_a_pockets_mouth_still_snaps_to_the_first_face() {
    let r = 0.75_f64;
    let tip = pi() * r * r * (r / 59.0_f64.to_radians().det_tan()) / 3.0;
    let (removed, reply) = pocket_hole_removed(1.0, json!({}));
    assert!((removed - (pi() * r * r * 2.3 + tip)).abs() < 1e-6, "{removed}");
    let note = reply["note"].as_str().expect("the snap is reported");
    assert!(note.contains("3 mm") && note.contains("first face"), "{note}");
}

/// A start in the plane of the top face but outside its outer loop (past the block's edge) keeps
/// today's behaviour: it is not on a face, and it is refused.
#[test]
fn a_hole_in_the_plane_of_a_face_but_outside_its_outline_is_not_on_the_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, -10], "body_name": "B"}));
    let params = json!({"position": [8, 0, 0], "direction": [0, 0, -1], "diameter": 1.5, "type": "drilled", "depth": 2.3, "name": "h"});
    let before = volume(&mut s);
    let outcome = s.execute("solid.hole", &params);
    match outcome {
        Err(e) => assert!(e.to_string().contains("not on a face"), "{e}"),
        Ok(v) => assert!(v["note"].is_null() && (before - volume(&mut s)).abs() < 1e-9, "{v}"),
    }
}

/// A 20 x 20 x 10 plate (top face at z = 10) with a Ø4 hole at (10, 10) drilled straight down,
/// `extra` set over its parameters: the plate and the hole's feature (#21556).
fn plate_with_hole(extra: Value) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Plate"}));
    let mut p = json!({"position": [10, 10, 10], "diameter": 4, "name": "Hole"});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(&mut s, "solid.hole", p);
    s
}

/// The volume the hole of [`plate_with_hole`] took out of the plate.
fn removed_by(s: &mut Session) -> f64 {
    4000.0 - volume(s)
}

/// A hole's depth is measured from the face it enters unless `measure_from` says `position`: the
/// default and `entry_face` drill alike, and the hole saves nothing for the default (#21556).
#[test]
fn a_hole_measures_its_depth_from_the_entry_face_by_default() {
    let area = std::f64::consts::PI * 4.0;
    let mut plain = plate_with_hole(json!({"depth": 4}));
    assert!((removed_by(&mut plain) - area * 4.0).abs() < 0.05, "{}", removed_by(&mut plain));
    let mut named = plate_with_hole(json!({"depth": 4, "measure_from": "entry_face"}));
    assert!((removed_by(&mut named) - area * 4.0).abs() < 0.05, "{}", removed_by(&mut named));
    for s in [&plain, &named] {
        let kind = serde_json::to_value(&s.doc.find_feature("Hole").unwrap().kind).unwrap();
        assert!(kind.get("measure_from").is_none(), "the default is not saved: {kind}");
    }
    // A position on the face measures the same from the position: nothing to count off.
    let mut on_face = plate_with_hole(json!({"depth": 4, "measure_from": "position"}));
    assert!((removed_by(&mut on_face) - area * 4.0).abs() < 0.05, "{}", removed_by(&mut on_face));
    let kind = serde_json::to_value(&on_face.doc.find_feature("Hole").unwrap().kind).unwrap();
    assert_eq!(kind["measure_from"], json!("position"), "{kind}");
}

/// Measured from a position above the face, the hole reaches that much less far into the plate;
/// from one inside the plate, that much further.
#[test]
fn a_hole_measured_from_its_position_counts_its_depth_from_there() {
    let area = std::f64::consts::PI * 4.0;
    // 3 mm above the face: 5 from there is 2 into the plate.
    let mut above = plate_with_hole(json!({"position": [10, 10, 13], "direction": [0, 0, -1], "depth": 5, "measure_from": "position"}));
    assert_eq!(said(&above, "Hole"), "");
    assert!((removed_by(&mut above) - area * 2.0).abs() < 0.05, "{}", removed_by(&mut above));
    assert!(solid_at(&above, 10.0, 10.0, 7.5) && !solid_at(&above, 10.0, 10.0, 8.5), "the hole ends 2 mm below the face");
    // 2 mm inside the plate: 3 from there is 5 from the face.
    let mut below = plate_with_hole(json!({"position": [10, 10, 8], "direction": [0, 0, -1], "depth": 3, "measure_from": "position"}));
    assert_eq!(said(&below, "Hole"), "");
    assert!((removed_by(&mut below) - area * 5.0).abs() < 0.05, "{}", removed_by(&mut below));
    assert!(!solid_at(&below, 10.0, 10.0, 5.5) && solid_at(&below, 10.0, 10.0, 4.5), "the hole ends 5 mm below the face");
}

/// A counterbore's depth is measured from the same place as the hole's.
#[test]
fn a_counterbore_measured_from_its_position_counts_its_depth_from_there() {
    let area = std::f64::consts::PI;
    // 1 mm above the face: the 3 mm counterbore is 2 deep and the 6 mm hole 5 deep.
    let mut s = plate_with_hole(json!({
        "position": [10, 10, 11], "direction": [0, 0, -1], "depth": 6, "type": "counterbore", "cb_diameter": 8, "cb_depth": 3,
        "measure_from": "position"
    }));
    assert_eq!(said(&s, "Hole"), "");
    let expected = area * 16.0 * 2.0 + area * 4.0 * 3.0;
    assert!((removed_by(&mut s) - expected).abs() < 0.05, "{} against {expected}", removed_by(&mut s));
}

/// A depth that ends at or above the face the hole enters drills nothing, and says why; a start in
/// the air above the face, measured from the entry face, moves 3 mm down the axis to the face and
/// says so; `measure_from` takes two values.
#[test]
fn an_air_start_snaps_to_the_entry_face_and_a_position_depth_ending_above_it_is_refused() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Plate"}));
    let high = json!({"position": [10, 10, 15], "direction": [0, 0, -1], "diameter": 4, "depth": 4, "measure_from": "position", "name": "Hole"});
    let text = match s.execute("solid.hole", &high) {
        Err(e) => e.to_string(),
        Ok(_) => said(&s, "Hole"),
    };
    assert!(text.contains("ends at or above the face it enters"), "{text}");
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Plate"}));
    let off_face = json!({"position": [10, 10, 13], "direction": [0, 0, -1], "diameter": 4, "depth": 5});
    // The start at z = 13 is 3 mm over the plate's top (z = 10): it moves 3 mm to the face, the
    // note says so, and the Ø4 bore, 5 deep from the face, removes pi * 2^2 * 5 = 62.831853 mm^3.
    let reply = run(&mut s, "solid.hole", off_face);
    assert!(reply["note"].as_str().is_some_and(|n| n.contains("Start moved 3 mm")), "{reply}");
    assert!((removed_by(&mut s) - std::f64::consts::PI * 4.0 * 5.0).abs() < 1e-5, "{}", removed_by(&mut s));
    let wrong = json!({"position": [10, 10, 10], "diameter": 4, "depth": 5, "measure_from": "face"});
    let e = s.execute("solid.hole", &wrong).unwrap_err().to_string();
    assert!(e.contains("measure_from"), "{e}");
    // Reference edges put the centre on the face's plane: not with a position off it.
    let referenced = json!({
        "position": [10, 10, 10], "diameter": 4, "depth": 5, "measure_from": "position",
        "references": [{"edge": [0, 10, 10], "distance": 5}, {"edge": [10, 0, 10], "distance": 5}]
    });
    let e = s.execute("solid.hole", &referenced).unwrap_err().to_string();
    assert!(e.contains("references"), "{e}");
}

/// The note about a start that moved to the face names the distance in the design's length unit: 3 mm is 0.11811024 in
/// in an inch design, which says no millimetres, and a millimetre design says 3 mm as before. Every reply that carries
/// the note says it so: the hole command's, `timeline.inspect` of the hole and the hole's row in `document.inspect`.
#[test]
fn the_note_about_a_moved_start_names_its_distance_in_the_designs_unit() {
    let notes = |units: &str| {
        let mut s = crate::session();
        s.doc_mut().units = units.into();
        run(&mut s, "solid.box", json!({"length": "20 mm", "width": "20 mm", "height": "10 mm", "name": "Plate"}));
        let off_face = json!({"position": ["10 mm", "10 mm", "13 mm"], "direction": [0, 0, -1], "diameter": "4 mm", "depth": "5 mm", "name": "Hole"});
        let text = |v: &serde_json::Value| v["note"].as_str().unwrap_or_default().to_string();
        let reply = text(&run(&mut s, "solid.hole", off_face));
        let inspected = text(&run(&mut s, "timeline.inspect", json!({"feature": "Hole"})));
        let document = run(&mut s, "document.inspect", json!({}));
        let row = document["timeline"].as_array().and_then(|rows| rows.iter().find(|r| r["name"] == "Hole")).map(text).unwrap_or_default();
        [reply, inspected, row]
    };
    let in_mm = "Start moved 3 mm to the first face along the axis.".to_string();
    let in_inches = "Start moved 0.11811024 in to the first face along the axis.".to_string();
    assert_eq!(notes("mm"), [in_mm.clone(), in_mm.clone(), in_mm]);
    assert_eq!(notes("in"), [in_inches.clone(), in_inches.clone(), in_inches]);
}

/// Editing a hole measured from its position, the Hole window sends back the entry it shows as
/// the position: the hole keeps its position and so its depth (#21556).
#[test]
fn redefining_a_hole_measured_from_its_position_keeps_its_depth() {
    let mut s = plate_with_hole(json!({"position": [10, 10, 13], "direction": [0, 0, -1], "depth": 5, "measure_from": "position"}));
    let area = std::f64::consts::PI * 9.0;
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Hole", "command": "solid.hole", "params": {"position": [10, 10, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 5}}),
    );
    assert_eq!(said(&s, "Hole"), "");
    assert!((removed_by(&mut s) - area * 2.0).abs() < 0.05, "{}", removed_by(&mut s));
    let kind = serde_json::to_value(&s.doc.find_feature("Hole").unwrap().kind).unwrap();
    assert_eq!(kind["measure_from"], json!("position"), "{kind}");
}

/// The copies of a hole measured from its position each count from where their own position is.
#[test]
fn a_pattern_of_a_hole_measured_from_its_position_copies_its_depth() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "name": "Plate"}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [8, 10, 13], "direction": [0, 0, -1], "diameter": 4, "depth": 5, "measure_from": "position", "name": "Hole"
        }),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "Row"}));
    let removed = 8000.0 - volume(&mut s);
    let expected = 3.0 * std::f64::consts::PI * 4.0 * 2.0;
    assert!((removed - expected).abs() < 0.1, "{removed} against {expected}");
}

/// A 40 x 30 Block, `Height` (10 mm) high, in the component Cover, and beside it a Plate of the
/// component Base, `plate` mm high, at the same coordinates in its own component (#46521).
fn block_beside_a_plate(plate: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "Height", "expression": "10 mm"}));
    run(&mut s, "component.create", json!({"name": "Base", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": plate, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Cover", "activate": true, "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "Height", "operation": "new", "body_name": "Block"}));
    s
}

/// A 3 mm hole in the top of the Block at (5, 5), and its copies at (15, 5) and (25, 5).
fn drill_a_row(s: &mut Session, extra: Value) {
    let mut hole = json!({"position": [5, 5, 10], "diameter": 3, "targets": ["Block"], "name": "Hole"});
    hole.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    run(s, "solid.hole", hole);
    run(s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "name": "Row"}));
}

/// The Block holds `want` mm³, and no feature says anything.
fn block_is(s: &mut Session, want: f64, what: &str) {
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{what}: {:?}", s.model.results);
    let got = body_volume(s, "Block");
    assert!((got - want).abs() < 1e-3, "{what}: the Block holds {got}, not {want}");
}

/// #46521: when the Block's height changes, the copies of its hole go to its top with the hole,
/// whatever body another component has at the same coordinates. They were drilled from that body's
/// top, closed inside the Block, or from where the hole was picked.
#[test]
fn copies_of_a_hole_follow_its_face_beside_another_components_body() {
    let bore = std::f64::consts::PI * 1.5 * 1.5;
    for plate in [9.0, 10.0, 12.0, 30.0] {
        for height in [20.0, 8.0] {
            for (depth, deep) in [(json!({"depth": 6}), 6.0), (json!({}), height)] {
                let mut s = block_beside_a_plate(plate);
                drill_a_row(&mut s, depth);
                change(&mut s, "Height", &format!("{height} mm"));
                block_is(&mut s, 1200.0 * height - 3.0 * bore * deep, &format!("Plate {plate}, Height {height}, {deep} deep"));
                assert!((body_volume(&mut s, "Plate") - 1200.0 * plate).abs() < 1e-6, "the Plate is not drilled");
            }
            let mut s = block_beside_a_plate(plate);
            run(&mut s, "solid.hole", json!({"position": [5, 5, 10], "diameter": 3, "depth": 6, "targets": ["Block"], "name": "Hole"}));
            run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
            change(&mut s, "Height", &format!("{height} mm"));
            block_is(&mut s, 1200.0 * height - 2.0 * bore * 6.0, &format!("mirror: Plate {plate}, Height {height}"));
        }
    }
}

/// #46521: the copies are of the hole where its faces are now, in a part alone as well. A slot
/// that comes to lie where the hole was picked (z 10 to 12 of 20) doesn't take their start: from
/// the top, 9 deep, a copy crosses 1 of the slot's 2 and takes 8 of material. A hole down to a ledge
/// 4 under the top is 4 deep in each copy.
#[test]
fn copies_of_a_hole_start_and_end_where_its_faces_are_now() {
    let bore = std::f64::consts::PI * 1.5 * 1.5;
    let block = || {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "Height", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "Height", "body_name": "Block"}));
        s
    };
    let mut s = block();
    run(&mut s, "solid.box", json!({"corner": [12, -1, "Height / 2"], "length": 30, "width": 32, "height": 2, "operation": "cut"}));
    drill_a_row(&mut s, json!({"depth": 9}));
    change(&mut s, "Height", "20 mm");
    block_is(&mut s, 24_000.0 - 28.0 * 30.0 * 2.0 - bore * (9.0 + 2.0 * 8.0), "over a slot");
    assert!(!solid_at(&s, 15.0, 5.0, 19.5) && solid_at(&s, 15.0, 5.0, 9.5), "the copy starts at the top, not in the slot");
    // The dots that turn a copy of a new pattern on and off lie at the top too (x 17 and 29, over
    // the slot and clear of the copies made).
    let row = json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 12});
    let dots = s.pattern_marker_info("solid.pattern.rectangular", &row).unwrap().markers;
    assert_eq!(dots.len(), 2, "the copies have one each, the hole none: {dots:?}");
    assert!(dots.iter().all(|dot| (dot.positions[0].z - 20.0).abs() < 1e-9), "{dots:?}");
    let mut s = block();
    run(&mut s, "solid.box", json!({"corner": [32, -1, "Height - 4"], "length": 30, "width": 32, "height": 30, "operation": "cut"}));
    drill_a_row(&mut s, json!({"to": [36, 20, 6]}));
    change(&mut s, "Height", "20 mm");
    block_is(&mut s, 24_000.0 - 8.0 * 30.0 * 4.0 - 3.0 * bore * 4.0, "down to the ledge");
}

/// #46521: the copy a mirror makes across the middle of a channel goes to its other wall when the
/// channel gets wider or narrower (walls 2 thick, a hole through each).
#[test]
fn the_mirrored_hole_of_a_channel_stays_in_its_other_wall() {
    for width in [50.0, 35.0] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "Width", "expression": "40 mm"}));
        run(&mut s, "solid.box", json!({"length": "Width", "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"corner": [2, -1, 2], "length": "Width - 4", "width": 32, "height": 30, "operation": "cut"}));
        run(&mut s, "solid.hole", json!({"position": [40, 15, 12], "direction": [-1, 0, 0], "diameter": 3, "depth": 2, "name": "Hole"}));
        run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": {"origin": ["Width / 2", 0, 0], "normal": [1, 0, 0]}}));
        change(&mut s, "Width", &format!("{width} mm"));
        let channel = width * 30.0 * 20.0 - (width - 4.0) * 30.0 * 18.0;
        block_is(&mut s, channel - 2.0 * std::f64::consts::PI * 1.5 * 1.5 * 2.0, &format!("Width {width}"));
        assert!(!solid_at(&s, 1.0, 15.0, 12.0) && !solid_at(&s, width - 1.0, 15.0, 12.0), "Width {width}: a hole in each wall");
    }
}

/// #46521: a copy away from the hole's own face starts on the body it cuts: on a step 4 under that
/// face, with the Plate's top 2 above the step or level with the hole's face, and on a boss 5 high
/// over the spot, with the Plate's top at the spot.
#[test]
fn copies_of_a_hole_on_a_step_or_under_a_boss_start_on_the_part_they_cut() {
    let bore = std::f64::consts::PI * 1.5 * 1.5;
    for (plate, height) in [(8.0, 10.0), (10.0, 10.0), (20.0, 20.0)] {
        let mut s = block_beside_a_plate(plate);
        run(&mut s, "solid.box", json!({"corner": [12, -1, "Height - 4"], "length": 30, "width": 32, "height": 10, "operation": "cut"}));
        drill_a_row(&mut s, json!({"depth": 5}));
        change(&mut s, "Height", &format!("{height} mm"));
        block_is(&mut s, 1200.0 * height - 28.0 * 30.0 * 4.0 - 3.0 * bore * 5.0, &format!("a step: Plate {plate}, Height {height}"));
    }
    let mut s = block_beside_a_plate(10.0);
    run(&mut s, "solid.box", json!({"corner": [12, 0, 10], "length": 20, "width": 30, "height": 5, "operation": "join"}));
    drill_a_row(&mut s, json!({"depth": 6}));
    block_is(&mut s, 15_000.0 - 3.0 * bore * 6.0, "a boss");
    assert!(!solid_at(&s, 15.0, 5.0, 14.5), "the copy is open at the top of the boss");
}

/// A hole placed on another component's face, to drill through the gap into its own body, counts
/// its depth from that face (#17358), and so do its copies: 8 down from the Plate's top at z 16
/// reaches 2 into the Block, whose top is at z 10.
#[test]
fn copies_of_a_hole_on_another_components_face_start_on_that_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.create", json!({"name": "Lid"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 12], "length": 40, "width": 40, "height": 4, "operation": "new", "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.hole", json!({"position": [5, 5, 16], "diameter": 3, "depth": 8, "participants": ["Block"], "name": "Hole"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10}));
    block_is(&mut s, 16_000.0 - 3.0 * std::f64::consts::PI * 1.5 * 1.5 * 2.0, "from the Plate's top");
}

/// A hole mirrored twice onto the same place drills one bore there, 4 deep, not 8 (#6307): onto
/// the body of another component, which the hole itself doesn't cut, and where the hole's own
/// body has been joined into another one since (#46521).
#[test]
fn a_hole_mirrored_twice_onto_another_or_a_joined_body_keeps_its_depth() {
    let bore = std::f64::consts::PI * 1.5 * 1.5 * 4.0;
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Base", "activate": true}));
    run(&mut s, "solid.box", json!({"corner": [-40, 0, 0], "length": 39, "width": 30, "height": 10, "body_name": "Left"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Cover", "activate": true, "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [1, 0, 0], "length": 39, "width": 30, "height": 10, "operation": "new", "body_name": "Right"}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": 3, "depth": 4, "name": "Hole"}));
    run(&mut s, "component.activate", json!({"component": "Base"}));
    for times in 1..=2 {
        run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": "YZ"}));
        for body in ["Left", "Right"] {
            let got = 11_700.0 - body_volume(&mut s, body);
            assert!((got - bore).abs() < 1e-3, "{body}, mirrored {times} times: {got} removed, not {bore}");
        }
    }
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-40, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Left"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "Right"}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": 3, "depth": 4, "targets": ["Right"], "name": "Hole"}));
    run(&mut s, "solid.combine", json!({"target": "Left", "tools": ["Right"], "operation": "join"}));
    for times in 1..=2 {
        run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": {"origin": [15, 0, 0], "normal": [1, 0, 0]}}));
        let got = 24_000.0 - volume(&mut s);
        assert!((got - 2.0 * bore).abs() < 1e-3, "joined, mirrored {times} times: {got} removed, not {}", 2.0 * bore);
    }
}

/// A drilled hole whose direction points out of a revolved tube's outer face is mirrored into
/// that face, for every angle of the plane the tube was turned from. The tube is bore radius 8,
/// outer radius 17, z from 0 to -10. The hole is diameter 3, depth 12, tip 118 deg, at
/// (0, -17, -5), direction (0, -1, 0).
#[test]
fn an_outward_hole_direction_on_a_revolved_tube_is_mirrored_into_the_face() {
    let (ro, ri, r) = (17.0_f64, 8.0_f64, 1.5_f64);
    // Over the disc x² + (z+5)² <= r² (it lies inside z in [-10, 0]), the wall's length along
    // the axis at x; x = r sin t. That is
    // V = 4 ∫_0^1.5 (√(17²−x²) − √(8²−x²)) √(1.5²−x²) dx.
    let n = 20_000;
    let step = std::f64::consts::PI / n as f64;
    let v: f64 = (0..n)
        .map(|i| {
            let t = -std::f64::consts::FRAC_PI_2 + (i as f64 + 0.5) * step;
            let x = r * t.det_sin();
            let wall = (ro * ro - x * x).sqrt() - (ri * ri - x * x).sqrt();
            2.0 * r * t.det_cos() * wall * r * t.det_cos() * step
        })
        .sum();
    // The 118 deg tip cone has height h = 1.5/tan(59 deg) and volume π·1.5²·h/3. That cone
    // starts at depth 12, and the inner wall is only 9 mm in, so the cone lies in the bore and
    // removes nothing (cone term 0).
    // drilled depth is the equivalent length of a radius-1.5 cylinder equal to the wall
    // intersection (9.01875 mm). Removed = π·1.5² · drilled_depth + 0.
    let drilled_depth = v / (std::f64::consts::PI * r * r);
    let removed = std::f64::consts::PI * r * r * drilled_depth;
    let tube = std::f64::consts::PI * (ro * ro - ri * ri) * 10.0;
    let remaining = tube - removed;
    let mut bad = String::new();
    for seam in [0.0_f64, 1.0, 30.0, 120.0, 200.0] {
        let mut s = crate::session();
        let rad = seam.to_radians();
        let (c, sn) = (rad.det_cos(), rad.det_sin());
        run(
            &mut s,
            "sketch.create",
            json!({"plane": {"origin": [0.0, 0.0, 0.0], "x_dir": [0.0, 0.0, -1.0], "y_dir": [c, sn, 0.0]}, "name": "Profile"}),
        );
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0.0, 8.0], "p1": [10.0, 17.0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.revolve",
            json!({
                "sketch": "Profile",
                "axis": {"origin": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, -1.0]},
                "angle": "360 deg",
                "operation": "new",
                "body_name": "Main",
            }),
        );
        run(
            &mut s,
            "solid.hole",
            json!({
                "position": [0.0, -17.0, -5.0],
                "direction": [0.0, -1.0, 0.0],
                "diameter": 3,
                "type": "drilled",
                "depth": 12,
                "tip_angle": "118 deg",
                "name": "Hole",
            }),
        );
        // The outward direction is mirrored only in a design saved before this change.
        let mut s = saved_before_this_change(&s);
        let vol = volume(&mut s);
        let msg = said(&s, "Hole");
        if (vol - remaining).abs() >= 1e-3 || msg.contains("the hole removes no material") {
            bad.push_str(&format!("S = {seam}: volume {vol}, expected {remaining}; {msg}\n"));
        }
    }
    assert!(bad.is_empty(), "{bad}");
}

/// A hole at a cone's apex, where the cone has no normal, with a block whose side face holds the
/// apex, is as valid as it is without the block: the faces that have a normal decide, and the
/// apex never refuses the hole. A cone of radius 5 and height 10 (apex (0, 0, 10)), volume
/// pi 5^2 10 / 3 = 261.80; a block "Under" 10 x 2 x 2 from (-10, -1, 9), volume 40, whose x = 0
/// face (normal +X) holds the apex; together 301.80. The hole is diameter 1, depth 2 at the apex.
/// Along +X (out of the block's face, so mirrored in), along -X and with no direction it enters
/// the block: the block loses the cylinder pi 0.5^2 2 = 1.5708 and the cone the half of its tip in
/// that cylinder, on the block's side of x = 0. With h down from the apex the cone there is
/// x^2 + y^2 < h^2 / 4 and the cylinder y^2 + h^2 < 1 / 4, whose half integrates to 0.015033:
/// 301.7994 - 1.5708 - 0.0150 = 300.2136. The tip's other half stands above the face the hole
/// starts on, in a body the hole does not enter, and stays.
/// Along +Z the block's face is edge-on (its normal is square to the direction), so the
/// direction is kept: the cone is not touched and the block loses the half of the cylinder
/// that lies in x < 0 between z = 10 and its top at z = 11, pi 0.5^2 1 / 2 = 0.393.
///
/// By hand for +Z: the block spans x -10..0 and z 9..11; the hole is radius 0.5 from z 10 to 12 on
/// x = 0, so the block loses half a cylinder of height 1, pi 0.25 / 2 = 0.3927, giving 301.80 -
/// 0.39 = 301.41. The 300.53 that main gives came from a tilted mesh-facet normal off the cone.
#[test]
fn a_hole_at_a_cone_apex_beside_another_bodys_face_is_accepted() {
    for dir in [Some([1.0, 0.0, 0.0]), Some([-1.0, 0.0, 0.0]), None, Some([0.0, 0.0, 1.0])] {
        let mut s = crate::session();
        run(&mut s, "solid.cone", json!({"radius": 5, "top_radius": 0, "height": 10, "body_name": "Cone"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 2, "height": 2, "corner": [-10, -1, 9], "body_name": "Under"}));
        let mut hole = json!({"position": [0, 0, 10], "diameter": 1, "depth": 2, "name": "H"});
        if let Some(d) = dir {
            hole["direction"] = json!(d);
        }
        let before = [body_volume(&mut s, "Cone"), body_volume(&mut s, "Under")];
        run(&mut s, "solid.hole", hole);
        // An outward direction is mirrored only in a design saved before this change.
        let mut s = saved_before_this_change(&s);
        let cut = [before[0] - body_volume(&mut s, "Cone"), before[1] - body_volume(&mut s, "Under")];
        if dir == Some([0.0, 0.0, 1.0]) {
            assert!(cut[0].abs() < 1e-6, "+Z leaves the cone alone: {cut:?}");
            assert!((cut[1] - std::f64::consts::PI * 0.125).abs() < 1e-3, "+Z cut {cut:?}");
        } else {
            assert!((cut[1] - std::f64::consts::PI * 0.25 * 2.0).abs() < 1e-3, "the block loses the cylinder, direction {dir:?}: {cut:?}");
            assert!((cut[0] - 0.015033).abs() < 1e-5, "the cone loses half its tip, direction {dir:?}: {cut:?}");
            assert!((volume(&mut s) - 300.2136).abs() < 1e-3, "301.7994 - 1.5708 - 0.0150, direction {dir:?}");
        }
    }
}

// An explicit direction that points away from the face is kept in a design made now: the hole
// drills where it says, and one that removes nothing says so. A design saved before this change
// (any format, up to the last folded one, without `format_pending` naming it) still mirrors such
// a direction into the face, so it keeps the result it had.
//
// The part is a 20 x 20 x 10 box (volume 4000 mm³, top at z = 10). The hole is diameter 4
// (radius 2), depth 5, at (10, 10, 10.01).

const BOX_VOLUME: f64 = 4000.0;

/// The last folded format when this change was written (the newest `v<N>` folder of the design
/// formats then): a design saved before the change has this number or a lower one. It stays true
/// after a release folds the change, which lands in a later number.
const LAST_FORMAT_WITHOUT_THE_CHANGE: u32 = 76;

/// An old design's format: well before that one.
const OLD_FORMAT: u32 = 17;

fn box_with_hole_going(direction: [f64; 3]) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Part"}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10.01], "direction": direction, "diameter": 4, "depth": 5, "name": "Hole"}));
    s
}

/// The file as a build that had not made this change saved it: tagged `format`, and without the
/// `format_pending` list a build with pending changes writes (a file keeping it would tell the
/// reader which changes it already has).
fn saved_as(file: &Value, format: u32) -> Session {
    let mut file = file.clone();
    file["format"] = json!(solidcraft_doc::format::format_string(format));
    file.as_object_mut().unwrap().remove("format_pending");
    crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap())
}

fn saved_before_this_change(s: &Session) -> Session {
    saved_as(&serde_json::from_str(&s.doc.to_json()).unwrap(), LAST_FORMAT_WITHOUT_THE_CHANGE)
}

fn reopened(s: &Session) -> Session {
    crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// What the drill removes when the away-pointing direction is mirrored into the face: the hole
/// is a cylinder of radius 2 and depth 5 whose start is 0.01 above the top face. The kernel
/// treats that 0.01 as lying in the face's plane (within its tolerance), so the bore starts on
/// the face and cuts the full 5 mm into the part: pi * 2^2 * 5 = 62.83 mm³.
fn bore() -> f64 {
    pi() * 2.0 * 2.0 * 5.0
}

#[test]
fn an_explicit_direction_away_from_the_face_drills_nothing_and_says_so() {
    let mut s = box_with_hole_going([0.0, 0.0, 1.0]);
    assert!((volume(&mut s) - BOX_VOLUME).abs() < 1e-6, "the hole drilled into the part: {}", volume(&mut s));
    assert!(said(&s, "Hole").contains("no material"), "{}", said(&s, "Hole"));
    let mut back = reopened(&s);
    assert!((volume(&mut back) - BOX_VOLUME).abs() < 1e-6, "reopened: {}", volume(&mut back));
    assert!(said(&back, "Hole").contains("no material"), "reopened: {}", said(&back, "Hole"));
    // A design made now marks no hole.
    let file = s.doc.to_json();
    assert!(!file.contains("mirror_outward"), "{file}");
}

/// A tilted direction away from the face is kept too. The bore starts on the face as a disc square
/// to its axis, tilted 16.7 deg (tan = 0.3) from the face, so it dips under the face in a wedge:
/// 2/3 r^3 tan = 2/3 * 8 * 0.3 = 1.6 mm³ is all it removes, not the 62.83 of the mirrored bore.
#[test]
fn a_tilted_direction_away_from_the_face_removes_only_the_wedge_under_its_start() {
    let mut s = box_with_hole_going([0.3, 0.0, 1.0]);
    let wedge = 2.0 / 3.0 * 8.0 * 0.3;
    let cut = BOX_VOLUME - volume(&mut s);
    assert!((cut - wedge).abs() < 0.02, "removed {cut}, expected {wedge}");
    let mut back = reopened(&s);
    assert!((BOX_VOLUME - volume(&mut back) - cut).abs() < 1e-6);
}

/// A design saved before this change, whatever its format, still mirrors the direction into the
/// face, and keeps doing so when saved and opened again.
#[test]
fn a_design_saved_before_this_change_still_mirrors_an_away_pointing_direction_into_the_face() {
    for format in [LAST_FORMAT_WITHOUT_THE_CHANGE, OLD_FORMAT] {
        for dir in [[0.0, 0.0, 1.0], [0.3, 0.0, 1.0]] {
            let made_now: Value = serde_json::from_str(&box_with_hole_going(dir).doc.to_json()).unwrap();
            let mut old = saved_as(&made_now, format);
            let cut = BOX_VOLUME - volume(&mut old);
            if dir[0] == 0.0 {
                assert!((cut - bore()).abs() < 0.05, "format {format}, direction {dir:?}: removed {cut}, expected {}", bore());
            } else {
                assert!(cut > 0.0, "format {format}, direction {dir:?}: removed {cut}");
            }
            assert_eq!(said(&old, "Hole"), "", "format {format}, direction {dir:?}");
            // Saved in this build and opened again, it keeps that result.
            let mut back = reopened(&old);
            assert!((BOX_VOLUME - volume(&mut back) - cut).abs() < 1e-6, "format {format}, direction {dir:?} reopened");
            let mut twice = reopened(&back);
            assert!((BOX_VOLUME - volume(&mut twice) - cut).abs() < 1e-6, "format {format}, direction {dir:?} reopened twice");
            assert_eq!(said(&twice, "Hole"), "", "format {format}, direction {dir:?} reopened twice");
        }
    }
}

/// A hole that carries the flag keeps it through Edit Hole.
#[test]
fn editing_a_hole_saved_before_this_change_keeps_its_mirroring() {
    let made_now: Value = serde_json::from_str(&box_with_hole_going([0.0, 0.0, 1.0]).doc.to_json()).unwrap();
    let mut old = saved_as(&made_now, LAST_FORMAT_WITHOUT_THE_CHANGE);
    run(&mut old, "timeline.edit", json!({"feature": "Hole", "set": {"diameter": 6}}));
    let cut = BOX_VOLUME - volume(&mut old);
    let expected = pi() * 3.0 * 3.0 * 5.0;
    assert!((cut - expected).abs() < 0.05, "removed {cut}, expected {expected}");
    assert!(old.doc.to_json().contains("mirror_outward"));
}

#[test]
fn a_direction_into_the_part_drills_the_same_in_every_design() {
    let mut s = box_with_hole_going([0.0, 0.0, -1.0]);
    let cut = BOX_VOLUME - volume(&mut s);
    assert!((cut - bore()).abs() < 0.05, "removed {cut}, expected {}", bore());
    assert_eq!(said(&s, "Hole"), "");
    let mut old = saved_before_this_change(&s);
    assert!((BOX_VOLUME - volume(&mut old) - cut).abs() < 1e-6);
    let mut back = reopened(&s);
    assert!((BOX_VOLUME - volume(&mut back) - cut).abs() < 1e-6);
}

/// A tapped hole of the box's top face: M6 with its 5 mm drill, 5 mm deep, from 0.01 above the face.
fn tapped_hole_going(direction: [f64; 3], modeled: bool) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Part"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 10, 10.01], "direction": direction, "diameter": 5, "depth": 5, "thread": "M6", "modeled": modeled, "name": "Hole"}),
    );
    s
}

/// A tapped hole sent away from the part removes nothing and says so, as the same hole without a
/// thread does: no wall exists to thread, and that is not an error. Its control pointing into the
/// part drills the 5 mm drill, pi * 2.5^2 * 5 = 98.175 mm³, and threads it, cosmetically or modelled.
#[test]
fn a_tapped_hole_pointing_away_from_the_face_removes_nothing_like_an_untapped_one() {
    for modeled in [false, true] {
        let mut s = tapped_hole_going([0.0, 0.0, 1.0], modeled);
        let said = said(&s, "Hole");
        assert!(said.contains("the hole removes no material") && !said.contains("cylindrical"), "modelled {modeled}: {said}");
        assert!((volume(&mut s) - BOX_VOLUME).abs() < 1e-6, "modelled {modeled}: {}", volume(&mut s));
        let mut back = reopened(&s);
        assert!((volume(&mut back) - BOX_VOLUME).abs() < 1e-6, "modelled {modeled} reopened");
        assert!(!self::said(&back, "Hole").contains("cylindrical"), "modelled {modeled} reopened: {}", self::said(&back, "Hole"));
        let mut into = tapped_hole_going([0.0, 0.0, -1.0], modeled);
        let cut = BOX_VOLUME - volume(&mut into);
        let expected = pi() * 2.5 * 2.5 * 5.0;
        assert!(self::said(&into, "Hole").is_empty() && cut > 0.0, "modelled {modeled}: {}", self::said(&into, "Hole"));
        if !modeled {
            assert!((cut - expected).abs() < 0.05, "removed {cut}, expected {expected}");
        }
    }
}

/// Where material is removed, the thread is never skipped: 50 mm of thread in a 5 mm hole threads
/// the whole wall and says so (#30844).
#[test]
fn a_tapped_hole_that_removes_material_threads_its_whole_wall_when_the_thread_runs_past_it() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Part"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [10, 10, 10.01], "direction": [0, 0, -1], "diameter": 5, "depth": 5, "thread": "M6", "thread_depth": 50, "name": "Hole"}),
    );
    let warning = said(&s, "Hole");
    assert!(warning.contains("thread depth 50 mm is longer than the") && warning.contains("threaded along the whole wall"), "{warning}");
    assert_eq!(s.model.state().threads.len(), 1);
}

/// The copies of a tapped hole pointing away remove nothing either, and the row says no error; a
/// redefine of it into the part drills 98.175 mm³, and back away removes nothing again.
#[test]
fn a_pattern_and_a_redefine_of_a_tapped_away_hole_behave_as_the_hole_does() {
    let mut s = tapped_hole_going([0.0, 0.0, 1.0], false);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 6, "name": "Row"}));
    assert!(!said(&s, "Row").contains("cylindrical") && !said(&s, "Hole").contains("cylindrical"), "{} {}", said(&s, "Row"), said(&s, "Hole"));
    assert!((volume(&mut s) - BOX_VOLUME).abs() < 1e-6, "{}", volume(&mut s));
    let mut s = tapped_hole_going([0.0, 0.0, 1.0], false);
    let hole = |direction: [f64; 3]| {
        json!({"feature": "Hole", "command": "solid.hole", "params": {
            "position": [10, 10, 10.01], "direction": direction, "diameter": 5, "depth": 5, "thread": "M6", "name": "Hole"}})
    };
    run(&mut s, "timeline.redefine", hole([0.0, 0.0, -1.0]));
    let cut = BOX_VOLUME - volume(&mut s);
    assert!((cut - pi() * 2.5 * 2.5 * 5.0).abs() < 0.05, "into: removed {cut}");
    assert!(!said(&s, "Hole").contains("cylindrical"), "{}", said(&s, "Hole"));
    run(&mut s, "timeline.redefine", hole([0.0, 0.0, 1.0]));
    assert!((volume(&mut s) - BOX_VOLUME).abs() < 1e-6, "away again: {}", volume(&mut s));
    assert!(said(&s, "Hole").contains("no material") && !said(&s, "Hole").contains("cylindrical"), "{}", said(&s, "Hole"));
}

fn saved_away_hole() -> Session {
    let made_now: Value = serde_json::from_str(&box_with_hole_going([0.0, 0.0, 1.0]).doc.to_json()).unwrap();
    saved_as(&made_now, LAST_FORMAT_WITHOUT_THE_CHANGE)
}

fn redefined_with(s: &mut Session, direction: [f64; 3], diameter: f64) {
    let params = json!({"position": [10, 10, 10.01], "direction": direction, "diameter": diameter, "depth": 5, "name": "Hole"});
    run(s, "timeline.redefine", json!({"feature": "Hole", "command": "solid.hole", "params": params}));
}

/// A hole saved before this change, redefined with the direction it stores, stays as drilled: the
/// +Z bore mirrored into the part, now r = 3: pi * 3^2 * 5 = 141.372 mm³, flag kept.
#[test]
fn redefining_a_saved_hole_with_its_own_direction_keeps_it_as_drilled() {
    let mut s = saved_away_hole();
    redefined_with(&mut s, [0.0, 0.0, 1.0], 6.0);
    let cut = BOX_VOLUME - volume(&mut s);
    assert!((cut - pi() * 9.0 * 5.0).abs() < 0.05, "removed {cut}");
    assert!(s.doc.to_json().contains("mirror_outward"));
    // The Hole window sends no direction of its own change: an edit that names none keeps it too.
    let params = json!({"position": [10, 10, 10.01], "diameter": 6, "depth": 5, "name": "Hole"});
    run(&mut s, "timeline.redefine", json!({"feature": "Hole", "command": "solid.hole", "params": params}));
    assert!(s.doc.to_json().contains("mirror_outward"));
}

/// The same hole redefined with a different direction takes the user's direction as given: tilted
/// 0.3 away from the face it removes only the wedge under its start, 2/3 r^3 tan = 2/3 * 8 * 0.3
/// = 1.6 mm³ (r = 2), not the mirrored bore, and no flag is saved.
#[test]
fn redefining_a_saved_hole_with_another_direction_uses_that_direction() {
    let mut s = saved_away_hole();
    redefined_with(&mut s, [0.3, 0.0, 1.0], 4.0);
    let cut = BOX_VOLUME - volume(&mut s);
    assert!((cut - 1.6).abs() < 0.02, "removed {cut}, expected 1.6");
    assert!(!s.doc.to_json().contains("mirror_outward"));
}

/// `timeline.edit` follows the same rule: a saved hole given another direction takes it (the 1.6 mm³
/// wedge of the tilted bore, 2/3 r^3 tan = 2/3 * 8 * 0.3, no flag); given its own direction it stays
/// as drilled (pi * 2^2 * 5 = 62.83 mm³, flag kept).
#[test]
fn editing_a_saved_hole_with_another_direction_uses_it_and_with_its_own_keeps_it() {
    let mut s = saved_away_hole();
    run(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"direction": [0, 0, 1]}}));
    assert!((BOX_VOLUME - volume(&mut s) - bore()).abs() < 0.05);
    assert!(s.doc.to_json().contains("mirror_outward"));
    run(&mut s, "timeline.edit", json!({"feature": "Hole", "set": {"direction": [0.3, 0, 1]}}));
    let cut = BOX_VOLUME - volume(&mut s);
    assert!((cut - 1.6).abs() < 0.02, "removed {cut}, expected 1.6");
    assert!(!s.doc.to_json().contains("mirror_outward"));
}

/// A hole whose stored direction can no longer be evaluated cannot be compared with a new one, so
/// the direction given now is a change: `mirror_outward` is dropped and the hole drills where it
/// is told. The part is the 20 x 20 x 10 box and the hole Ø4 x 5 at (10, 10, 10.01) of a design
/// saved before an explicit direction was kept, whose +Z direction leaves the face. That design
/// stores a direction naming a parameter it does not have, so the stored direction no longer
/// evaluates and the hole cannot be drilled at all. Given the tilted [0.3, 0, 1] the hole takes
/// that direction as given: only the wedge under its start, 2/3 r^3 tan = 2/3 * 8 * 0.3 = 1.6 mm³,
/// not the mirrored bore (pi * 2^2 * 5 = 62.83 mm³), and no flag is saved.
#[test]
fn a_direction_given_now_is_a_change_when_the_stored_direction_cannot_be_evaluated() {
    let unevaluable = || {
        let mut made_now: Value = serde_json::from_str(&box_with_hole_going([0.0, 0.0, 1.0]).doc.to_json()).unwrap();
        let hole = made_now["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Hole").unwrap();
        hole["direction"] = json!(["gone", 0.0, 1.0]);
        let old = saved_as(&made_now, LAST_FORMAT_WITHOUT_THE_CHANGE);
        assert!(old.doc.to_json().contains("mirror_outward"), "the saved design keeps mirroring");
        assert!(!said(&old, "Hole").is_empty(), "the hole is drilled without a direction it can evaluate");
        old
    };
    // `timeline.edit` takes the direction as given.
    let mut edited = unevaluable();
    run(&mut edited, "timeline.edit", json!({"feature": "Hole", "set": {"direction": [0.3, 0, 1]}}));
    let cut = BOX_VOLUME - volume(&mut edited);
    assert!((cut - 1.6).abs() < 0.02, "edit: removed {cut}, expected 1.6");
    assert!(!edited.doc.to_json().contains("mirror_outward"), "edit: the flag stays");
    // `timeline.redefine` too.
    let mut redefined = unevaluable();
    redefined_with(&mut redefined, [0.3, 0.0, 1.0], 4.0);
    let cut = BOX_VOLUME - volume(&mut redefined);
    assert!((cut - 1.6).abs() < 0.02, "redefine: removed {cut}, expected 1.6");
    assert!(!redefined.doc.to_json().contains("mirror_outward"), "redefine: the flag stays");
}

/// An away hole with no scope cuts a body found along its direction, as at the base: a second
/// body 10x10x5 at z 12..17 above the plate is drilled by a +Z hole from z 10.01, r = 2: it takes
/// pi * 4 * 3 = 37.70 mm³ (z 12..15); a hole naming the plate in `targets` cuts neither body.
#[test]
fn an_away_hole_cuts_another_body_only_when_it_is_not_scoped_to_the_plate() {
    let build = |targets: Option<&str>| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Part", "body_name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "center": [10, 10, 14.5], "operation": "new", "body_name": "Cap"}));
        let mut p = json!({"position": [10, 10, 10.01], "direction": [0, 0, 1], "diameter": 4, "depth": 5, "name": "Hole"});
        if let Some(t) = targets {
            p["targets"] = json!([t]);
        }
        run(&mut s, "solid.hole", p);
        s
    };
    let mut free = build(None);
    let mut scoped = build(Some("Part"));
    let whole = 4000.0 + 500.0;
    let taken = whole - volume(&mut free);
    assert!((taken - pi() * 4.0 * 3.0).abs() < 0.05, "unscoped removed {taken}");
    assert!((whole - volume(&mut scoped)).abs() < 1e-6, "scoped removed {}", whole - volume(&mut scoped));
}

/// An oblique counterbore or countersink entering a convex cylindrical face opens the entire
/// mouth, including the high side where the curved cylinder surface rises above the entry point
/// (#10696).
#[test]
fn oblique_counterbore_and_countersink_into_convex_cylinder_open_high_side() {
    let theta = 35.0_f64.to_radians();
    let (r_cyl, h_cyl) = (20.0_f64, 40.0_f64);
    let entry = Vec3::new(r_cyl * theta.det_cos(), r_cyl * theta.det_sin(), 20.0);

    // 1. Oblique counterbore: exact volume and air on the high (-Y) side of the rim.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": r_cyl, "height": h_cyl, "body_name": "Shaft"}));
    let base = body_volume(&mut s, "Shaft");
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [entry.x, entry.y, entry.z],
            "direction": [-1, 0, 0],
            "type": "counterbore",
            "diameter": 6,
            "cb_diameter": 14,
            "cb_depth": 10,
            "depth": 18,
            "name": "CB",
        }),
    );
    assert_eq!(said(&s, "CB"), "");
    assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty());
    let floor_x = entry.x - 10.0;
    let n = 10_000;
    let dy_step = 14.0 / n as f64;
    let cb_vol: f64 = (0..n)
        .map(|i| {
            let dy = -7.0 + (i as f64 + 0.5) * dy_step;
            let chord_z = 2.0 * (49.0 - dy * dy).sqrt();
            let x_surf = (r_cyl * r_cyl - (entry.y + dy).det_powi(2)).sqrt();
            chord_z * (x_surf - floor_x) * dy_step
        })
        .sum();
    let expected = cb_vol + pi() * 9.0 * 8.0;
    let cut = base - body_volume(&mut s, "Shaft");
    assert!((cut - expected).abs() < 0.05, "counterbore removed {cut} mm³, expected {expected} mm³");
    assert!(!solid_at(&s, 18.5, 5.0, 20.0) && !solid_at(&s, 19.0, 6.0, 20.0), "high side of counterbore mouth must be open");
    assert!(!solid_at(&s, 2.0, entry.y, 20.0) && solid_at(&s, -3.0, entry.y, 20.0));

    // 2. Oblique countersink: high (-Y) side of the rim opens cleanly as well.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": r_cyl, "height": h_cyl, "body_name": "Shaft"}));
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [entry.x, entry.y, entry.z],
            "direction": [-1, 0, 0],
            "type": "countersink",
            "diameter": 6,
            "cs_diameter": 14,
            "cs_angle": "90 deg",
            "depth": 18,
            "name": "CS",
        }),
    );
    assert_eq!(said(&s, "CS"), "");
    assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty());
    assert!(!solid_at(&s, 18.5, 5.0, 20.0) && !solid_at(&s, 19.0, 6.0, 20.0), "high side of countersink mouth must be open");
    assert!(!solid_at(&s, 2.0, entry.y, 20.0) && solid_at(&s, -3.0, entry.y, 20.0));
}

/// #10696 (concave cylinder bore): a radial hole or counterbore drilled outward from inside a
/// tube's bore opens the rising concave wall around the mouth cleanly without leaving `bore:top`
/// lips, and without cutting the opposite wall of the bore even on a long tube.
#[test]
fn radial_hole_and_counterbore_from_concave_tube_bore_open_mouth_lips() {
    let (r_out, r_in) = (15.0_f64, 5.0_f64);
    let make_tube = |s: &mut Session, height: f64| {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Rings"}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": r_in}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": r_out}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Rings", "distance": height, "body_name": "Tube"}));
    };

    // 1. Exact #10696 tube bore repro: R15 / Ø10 tube, Ø8 radial hole from bore wall.
    let mut s = crate::session();
    make_tube(&mut s, 30.0);
    let base = body_volume(&mut s, "Tube");
    run(&mut s, "solid.hole", json!({"position": [5, 0, 15], "direction": [1, 0, 0], "diameter": 8, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    assert!(s.model.state().body("Tube").unwrap().body.validity().is_empty());
    let n = 20_000;
    let dy_step = 8.0 / n as f64;
    let expected: f64 = (0..n)
        .map(|i| {
            let y = -4.0 + (i as f64 + 0.5) * dy_step;
            let chord_z = 2.0 * (16.0 - y * y).sqrt();
            let len_x = (r_out * r_out - y * y).sqrt() - (r_in * r_in - y * y).sqrt();
            chord_z * len_x * dy_step
        })
        .sum();
    let cut = base - body_volume(&mut s, "Tube");
    assert!((cut - expected).abs() < 0.05, "removed {cut} mm³, expected {expected} mm³");
    for (x, y, z) in [(4.5, 3.8, 15.0), (4.5, -3.8, 15.0), (4.5, 0.0, 18.8), (4.5, 0.0, 11.2)] {
        assert!(!solid_at(&s, x, y, z), "mouth lip remained at ({x}, {y}, {z})");
    }
    assert!(solid_at(&s, -10.0, 0.0, 15.0), "opposite wall of tube stays solid");

    // 2. Concave counterbore from inside the bore: rim lips open cleanly.
    let mut s = crate::session();
    make_tube(&mut s, 30.0);
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [5, 0, 15],
            "direction": [1, 0, 0],
            "type": "counterbore",
            "diameter": 4,
            "cb_diameter": 8,
            "cb_depth": 4,
            "depth": 10,
            "name": "CB",
        }),
    );
    assert_eq!(said(&s, "CB"), "");
    assert!(!solid_at(&s, 4.5, 3.8, 15.0) && !solid_at(&s, 4.5, -3.8, 15.0) && !solid_at(&s, 11.0, 0.0, 15.0));
    assert!(solid_at(&s, -10.0, 0.0, 15.0));

    // 3. Long tube (size * 0.01 + rise > 2 * R_in): run-on still protects the opposite bore wall.
    let mut s = crate::session();
    make_tube(&mut s, 900.0);
    run(&mut s, "solid.hole", json!({"position": [5, 0, 450], "direction": [1, 0, 0], "diameter": 8, "name": "Long"}));
    assert_eq!(said(&s, "Long"), "");
    assert!(!solid_at(&s, 4.5, 3.8, 450.0) && !solid_at(&s, 4.5, -3.8, 450.0));
    assert!(solid_at(&s, -5.5, 0.0, 450.0), "opposite wall of long tube must remain uncut");
}

/// #10696 (concave inside fillet): holes drilled into a stepped block's R5 inside fillet—both
/// along the fillet normal and straight down into the curved arc—open the mouth lips cleanly.
#[test]
fn holes_into_concave_inside_fillet_open_mouth_lips() {
    let make_bracket = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 10, "body_name": "Bracket"}));
        run(s, "solid.box", json!({"corner": [0, 0, 10], "length": 15, "width": 40, "height": 15, "operation": "join", "targets": ["Bracket"]}));
        run(s, "solid.fillet", json!({"edges": [[15, 20, 10]], "radius": 5, "body": "Bracket"}));
    };

    // 1. Ø6 hole along the 45° fillet normal (center of R5 arc is (20, z=15)).
    let mut s = crate::session();
    make_bracket(&mut s);
    let s2 = std::f64::consts::FRAC_1_SQRT_2;
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [20.0 - 5.0 * s2, 20.0, 15.0 - 5.0 * s2],
            "direction": [-s2, 0.0, -s2],
            "diameter": 6,
            "depth": 8,
            "name": "Norm",
        }),
    );
    assert_eq!(said(&s, "Norm"), "");
    assert!(s.model.state().body("Bracket").unwrap().body.validity().is_empty());
    for deg in [15.0_f64, 75.0] {
        let a = deg.to_radians();
        assert!(!solid_at(&s, 20.0 - 5.2 * a.det_sin(), 20.0, 15.0 - 5.2 * a.det_cos()), "fillet lip at {deg}° remained");
    }
    assert!(solid_at(&s, 10.0, 20.0, 5.0));

    // 2. Ø4 hole straight down into the fillet at 30° from vertical (high lip on -X side).
    let mut s = crate::session();
    make_bracket(&mut s);
    let a30 = 30.0_f64.to_radians();
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [20.0 - 5.0 * a30.det_sin(), 20.0, 15.0 - 5.0 * a30.det_cos()],
            "direction": [0, 0, -1],
            "diameter": 4,
            "depth": 8,
            "name": "Down",
        }),
    );
    assert_eq!(said(&s, "Down"), "");
    assert!(s.model.state().body("Bracket").unwrap().body.validity().is_empty());
    assert!(!solid_at(&s, 15.7, 20.0, 12.1), "high side lip of fillet mouth must be open");
    assert!(!solid_at(&s, 17.5, 20.0, 5.0) && solid_at(&s, 17.5, 20.0, 1.0));
}

/// An overhanging flange above a curved entry face—whether a separate body or an upper arm of the
/// same body—is kept uncut while the hole opens the curved entry face cleanly.
#[test]
fn overhanging_flange_above_curved_entry_face_stays_uncut() {
    // 1. Separate flange inside a concave tube bore above the radial hole mouth, within the
    // default run-on column of a tall tube (`low = 2.4 mm > rise = 2.0 mm`).
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rings"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Rings", "distance": 400, "body_name": "Tube"}));
    run(&mut s, "solid.box", json!({"corner": [1.5, -10, 180], "length": 1.1, "width": 20, "height": 40, "operation": "new", "body_name": "Flange"}));
    let flange_vol = body_volume(&mut s, "Flange");
    run(&mut s, "solid.hole", json!({"position": [5, 0, 200], "direction": [1, 0, 0], "diameter": 8, "targets": ["Tube", "Flange"], "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    near(body_volume(&mut s, "Flange"), flange_vol);
    assert!(!solid_at(&s, 4.5, 3.8, 200.0) && !solid_at(&s, 4.5, -3.8, 200.0));

    // 2. Same-body C-bracket: R5 inside fillet on the lower arm, overhanging flange at z = 21..26
    // above it, wide enough that the default run-on column reaches the upper flange.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-10, -250, 0], "length": 30, "width": 500, "height": 15, "body_name": "Bracket"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-10, -250, 15], "length": 10, "width": 500, "height": 11, "operation": "join", "targets": ["Bracket"]}),
    );
    run(&mut s, "solid.box", json!({"corner": [0, -250, 21], "length": 20, "width": 500, "height": 5, "operation": "join", "targets": ["Bracket"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 15]], "radius": 5, "body": "Bracket"}));
    let a30 = 30.0_f64.to_radians();
    run(
        &mut s,
        "solid.hole",
        json!({
            "position": [5.0 - 5.0 * a30.det_sin(), 0.0, 20.0 - 5.0 * a30.det_cos()],
            "direction": [0, 0, -1],
            "diameter": 4,
            "depth": 8,
            "name": "H",
        }),
    );
    assert_eq!(said(&s, "H"), "");
    assert!(s.model.state().body("Bracket").unwrap().body.validity().is_empty());
    assert!(!solid_at(&s, 0.7, 0.0, 17.1), "fillet mouth lip must be open");
    assert!(!solid_at(&s, 2.5, 0.0, 10.0));
    assert!(solid_at(&s, 2.5, 0.0, 23.0), "overhanging upper flange on same body must stay uncut");
}

/// When a radial hole from inside a bore is wide enough that its run-on column spans across to
/// the opposite bore wall while still connected around the bore perimeter, the opposite bore wall
/// stays uncut and the entry mouth lips open cleanly.
#[test]
fn opposite_bore_wall_sharing_entry_region_stays_uncut() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rings"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 15}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Rings", "distance": 600, "body_name": "Tube"}));
    run(&mut s, "solid.hole", json!({"position": [5, 0, 300], "direction": [1, 0, 0], "diameter": 10, "depth": 4, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    assert!(s.model.state().body("Tube").unwrap().body.validity().is_empty());
    assert!(!solid_at(&s, 3.0, 4.2, 300.0) && !solid_at(&s, 3.0, -4.2, 300.0), "entry lips must be open");
    assert!(!solid_at(&s, 7.0, 0.0, 300.0), "hole bore must be drilled into entry wall");
    assert!(solid_at(&s, -5.5, 0.0, 300.0), "opposite bore wall must stay uncut");
}

// A start in the air within a hair of the face behind an axis that points away from it starts on
// that face (the part is 20 x 20 x 10, top at z = 10; a Ø4 hole, radius 2, depth 5, at (10, 10)).

fn plate_with_cap() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Part", "body_name": "Part"}));
    // The cap spans z = 12 to 17 over x, y = 5 to 15: a face 2 above the plate, in the axis's way.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "center": [10, 10, 14.5], "operation": "new", "body_name": "Cap"}));
    s
}

/// 0.02 above the top face, the axis pointing up: the start moves down onto the face, 0.02 mm, and
/// says so; the hole keeps its direction and removes nothing from the plate. Tilted 0.3 from the
/// axis it removes only the wedge under its start, 2/3 r^3 tan = 2/3 * 8 * 0.3 = 1.6 mm³, which is
/// the value of a start exactly on the face, so the start did move onto it.
#[test]
fn an_air_start_within_the_band_behind_a_face_snaps_onto_it_and_says_so() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "Part"}));
    let hole = |dir: [f64; 3], name: &str| json!({"position": [10, 10, 10.02], "direction": dir, "diameter": 4, "depth": 5, "name": name});
    let reply = run(&mut s, "solid.hole", hole([0.0, 0.0, 1.0], "Up"));
    assert!(reply["note"].as_str().unwrap_or_default().contains("Start moved 0.02 mm"), "{reply}");
    assert!(said(&s, "Up").contains("no material"), "{}", said(&s, "Up"));
    assert!((volume(&mut s) - BOX_VOLUME).abs() < 1e-6, "removed {}", BOX_VOLUME - volume(&mut s));
    run(&mut s, "timeline.suppress", json!({"feature": "Up"}));
    run(&mut s, "solid.hole", hole([0.3, 0.0, 1.0], "Tilted"));
    let wedge = 2.0 / 3.0 * 8.0 * 0.3;
    assert!((BOX_VOLUME - volume(&mut s) - wedge).abs() < 0.02, "removed {}", BOX_VOLUME - volume(&mut s));
}

/// The face behind the start, within the band, is the one the hole starts on, not a nearer-looking
/// face further ahead: with a cap 2 above the plate, the bore starts on the plate at z = 10, runs
/// through the air to the cap's underside at z = 12 and cuts it 3 deep (z = 12 to 15):
/// pi * 2^2 * 3 = 37.70 mm³, the plate keeps all of its volume. Past the band (0.1 above, so the
/// start is in the air by intent) it starts on the first face its axis enters, the cap's underside
/// 1.9 further, and cuts it the full 5: pi * 2^2 * 5 = 62.83 mm³.
#[test]
fn a_face_behind_within_the_band_wins_over_a_face_ahead_and_past_it_does_not() {
    let whole = 4000.0 + 500.0;
    let mut near = plate_with_cap();
    run(&mut near, "solid.hole", json!({"position": [10, 10, 10.02], "direction": [0, 0, 1], "diameter": 4, "depth": 5, "name": "Hole"}));
    let taken = whole - volume(&mut near);
    assert!((taken - pi() * 4.0 * 3.0).abs() < 0.05, "within the band removed {taken}");
    assert!(solid_at(&near, 10.0, 10.0, 9.0), "the plate is not drilled");
    let mut far = plate_with_cap();
    let reply = run(&mut far, "solid.hole", json!({"position": [10, 10, 10.1], "direction": [0, 0, 1], "diameter": 4, "depth": 5, "name": "Hole"}));
    let taken = whole - volume(&mut far);
    assert!((taken - pi() * 4.0 * 5.0).abs() < 0.05, "past the band removed {taken}");
    assert!(reply["note"].as_str().unwrap_or_default().contains("Start moved 1.9 mm"), "{reply}");
}

/// A hole saved before a direction was kept (`mirror_outward`) whose start is in the air mirrors
/// the direction into the face behind it, and builds without an error or a warning, as it did:
/// down from the plate's top, pi * 2^2 * 5 = 62.83 mm³ out of the plate, the cap above untouched.
#[test]
fn a_saved_hole_with_an_air_start_mirrors_into_the_face_behind_it_and_builds_silently() {
    let mut now = plate_with_cap();
    run(&mut now, "solid.hole", json!({"position": [10, 10, 10.01], "direction": [0, 0, 1], "diameter": 4, "depth": 5, "name": "Hole"}));
    let made_now: Value = serde_json::from_str(&now.doc.to_json()).unwrap();
    let mut old = saved_as(&made_now, LAST_FORMAT_WITHOUT_THE_CHANGE);
    assert_eq!(said(&old, "Hole"), "");
    let taken = 4000.0 + 500.0 - volume(&mut old);
    assert!((taken - pi() * 4.0 * 5.0).abs() < 0.05, "removed {taken}");
    assert!(!solid_at(&old, 10.0, 10.0, 7.5), "the bore is in the plate");
    assert!(solid_at(&old, 10.0, 10.0, 14.5), "the cap above is whole");
}

/// An edit that names no direction keeps the one a saved (`mirror_outward`) hole stores: it stays
/// as drilled, pi * 3^2 * 5 = 141.37 mm³ at the new Ø6, flag kept. A hole made now has no such
/// flag and no old drilling to keep: an edit that names no direction is a new hole with the
/// default direction, which from a start in the air is refused as creating it is, and the hole
/// stays as it was.
#[test]
fn an_edit_naming_no_direction_keeps_the_stored_one_only_for_a_saved_hole() {
    let params = json!({"position": [10, 10, 10.01], "diameter": 6, "depth": 5, "name": "Hole"});
    let mut saved = saved_away_hole();
    run(&mut saved, "timeline.redefine", json!({"feature": "Hole", "command": "solid.hole", "params": params.clone()}));
    assert!((BOX_VOLUME - volume(&mut saved) - pi() * 9.0 * 5.0).abs() < 0.05, "removed {}", BOX_VOLUME - volume(&mut saved));
    assert!(saved.doc.to_json().contains("mirror_outward"));
    let mut now = box_with_hole_going([0.0, 0.0, 1.0]);
    let e = now.execute("timeline.redefine", &json!({"feature": "Hole", "command": "solid.hole", "params": params})).unwrap_err().to_string();
    assert!(e.contains("is not on a face of a body"), "{e}");
    assert!((volume(&mut now) - BOX_VOLUME).abs() < 1e-6, "the refused edit changed the hole");
}

/// A tapped hole's bare `diameter` is in the design's unit, as the hole keeps it: in an inch
/// design 0.1965 in (4.99 mm) is a drill an M6 thread takes, where the check read 0.1965 mm and
/// refused it as smaller than the thread's minor diameter.
#[test]
fn a_tapped_holes_bare_drill_is_checked_in_the_designs_unit() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 1, "corner": [0, 0, 0]}));
    let before = volume(&mut s);
    run(&mut s, "solid.hole", json!({"position": [50, 50, 25.4], "thread": "M6", "depth": 0.8, "diameter": 0.1965}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    // A 4.99 mm drill 0.8 in (20.32 mm) deep removes more than a 4.9 mm cylinder that deep.
    let removed = before - volume(&mut s);
    assert!(removed > std::f64::consts::PI * 2.45 * 2.45 * 20.32, "removed {removed} mm³");
}

/// A pick on the display facets of an inside curved face (a bore) lies slightly in the air on the
/// open side of the exact surface; within the 0.025 mm curved-face band it is accepted without an
/// explicit `direction`, moves onto the exact bore face, and reports how far it moved, while a
/// point further into the air (or in the air beside a flat or convex face) is still refused.
#[test]
fn a_hole_picked_on_a_concave_bore_facet_snaps_onto_the_face_and_drills() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "name": "Base", "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"height": 60, "diameter": 40, "base": [50, 0, 40], "axis": "Y", "operation": "cut", "targets": ["Base"]}));
    let before = volume(&mut s);
    // 0.02 mm off the Ø40 bore on the open side (issue #32415 repro): accepted and drilled.
    let bore_hole = json!({
        "type": "drilled", "diameter": "6 mm", "depth": "12 mm",
        "position": [59.99, 30, 22.696812], "tip_angle": "118 deg", "name": "BoreHole",
    });
    let reply = run(&mut s, "solid.hole", bore_hole);
    assert!(reply["note"].as_str().is_some_and(|n| n.contains("Start moved 0.02 mm")), "{reply}");
    assert_eq!(said(&s, "BoreHole"), "");
    assert!(before - volume(&mut s) > 250.0, "expected Ø6 x 12 mm drilled hole to remove material");
    // 0.5 mm into the air inside the same bore is past CURVED_FACE_BAND and remains refused.
    let far_hole = json!({
        "type": "drilled", "diameter": "6 mm", "depth": "12 mm",
        "position": [59.75, 30, 23.1125], "tip_angle": "118 deg",
    });
    let far = s.execute("solid.hole", &far_hole).unwrap_err().to_string();
    assert!(far.contains("is not on a face of a body"), "{far}");
    // 0.02 mm in the air outside a convex cylinder (whose chords lie inside the material) remains refused.
    let mut convex = crate::session();
    run(&mut convex, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Part"}));
    let out = convex
        .execute("solid.hole", &json!({"type": "drilled", "diameter": "6 mm", "depth": "8 mm", "position": [20.02, 0, 20]}))
        .unwrap_err()
        .to_string();
    assert!(out.contains("is not on a face of a body"), "{out}");
}

/// What a Hole says in the Hole window and in its command's reply when it goes right through.
fn remarked(s: &Session, feature: &str) -> String {
    let id = s.doc.find_feature(feature).unwrap().id;
    s.model.result(id).unwrap().hole_past_body_note().unwrap_or_default().to_string()
}

/// A blind hole whose depth runs past the far side of the part is a through hole, and builds as one
/// with the volume of one. Its command's reply says so, with the depth and the thickness; the
/// finished hole carries no warning. A depth short of the thickness, one equal to it, a hole with no depth (through
/// all), and a tapped hole or a counterbore that stops inside the part say nothing.
#[test]
fn a_blind_hole_deeper_than_the_part_says_it_goes_through() {
    let kinds = [
        ("simple", json!({"diameter": 6})),
        ("counterbore", json!({"type": "counterbore", "diameter": 6, "cb_diameter": 12, "cb_depth": 3})),
        ("tapped", json!({"diameter": 5, "thread": "M6"})),
    ];
    for (kind, extra) in kinds {
        for (depth, through) in [(5.0, false), (9.99, false), (10.0, false), (10.5, true), (50.0, true)] {
            let mut s = crate::session();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            let before = volume(&mut s);
            let mut params = extra.clone();
            params["position"] = json!([10, 15, 10]);
            params["depth"] = json!(depth);
            params["name"] = json!("H");
            let reply = run(&mut s, "solid.hole", params);
            let what = format!("{kind} depth={depth}: {}", remarked(&s, "H"));
            // Nothing is wrong with the finished hole, and the reply says what the result keeps.
            assert_eq!(said(&s, "H"), "", "{what}");
            assert_eq!(reply["warning"].as_str().unwrap_or_default(), remarked(&s, "H"), "{what}");
            if through {
                assert!(remarked(&s, "H").contains(&format!("the hole is {depth} mm deep but `Plate` ends 10 mm from where it starts")), "{what}");
            } else {
                assert_eq!(remarked(&s, "H"), "", "{what}");
            }
            if kind == "simple" {
                // The cut is the one it always was: a 6 mm bore as far as the plate goes.
                let want = std::f64::consts::PI * 9.0 * f64::min(depth, 10.0);
                assert!((before - volume(&mut s) - want).abs() < 1e-6, "{what}");
            }
            run(&mut s, "edit.undo", json!({}));
            assert!((volume(&mut s) - before).abs() < 1e-9, "{what}");
        }
    }
    // Through all has no depth to be past.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "diameter": 6, "name": "H"}));
    assert_eq!(remarked(&s, "H"), "");
    // Two spots past the part: one note counts them.
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "HP"}));
    run(&mut s, "sketch.point", json!({"point": [20, 8], "id": "a"}));
    run(&mut s, "sketch.point", json!({"point": [30, 22], "id": "b"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "HP", "points": ["a", "b"], "diameter": 3, "depth": 20, "name": "H2"}));
    assert!(remarked(&s, "H2").contains("2 of 2 holes are 20 mm deep but `Plate` ends 10 mm from where the first starts"), "{}", remarked(&s, "H2"));
    // An inch design: the depth and the thickness are read in its unit and told in millimetres.
    let mut inch = crate::session();
    run(&mut inch, "document.units", json!({"units": "in"}));
    run(&mut inch, "solid.box", json!({"length": 4, "width": 4, "height": 1, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut inch, "solid.hole", json!({"position": [50, 50, 25.4], "diameter": 0.25, "depth": 0.5, "name": "Short"}));
    assert_eq!(remarked(&inch, "Short"), "");
    run(&mut inch, "solid.hole", json!({"position": [80, 80, 25.4], "diameter": 0.25, "depth": 2, "name": "Long"}));
    assert!(remarked(&inch, "Long").contains("ends 25.4 mm from where it starts"), "{}", remarked(&inch, "Long"));
}

/// The note about a blind hole that goes right through names the body the cut takes material from:
/// a hole that names `Boss`, which a Combine edited afterwards joins into `Base`, drills `Base`.
#[test]
fn the_through_note_of_a_blind_hole_names_the_body_a_joined_target_is_part_of() {
    let mut s = crate::session();
    let cube =
        |name: &str, corner: [f64; 3]| json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new", "body_name": name});
    run(&mut s, "solid.box", cube("Base", [0.0, 0.0, 0.0]));
    run(&mut s, "solid.box", cube("Boss", [10.0, 0.0, 0.0]));
    run(&mut s, "solid.box", cube("Extra", [0.0, 10.0, 0.0]));
    run(&mut s, "solid.combine", json!({"target": "Base", "tools": ["Extra"], "operation": "join", "name": "Joined"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Spot"}));
    run(&mut s, "sketch.point", json!({"point": [15, 5], "id": "p"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Spot", "points": ["p"], "diameter": 4, "depth": 30, "targets": ["Boss"], "name": "Joined hole"}));
    assert!(
        remarked(&s, "Joined hole").contains("the hole is 30 mm deep but `Boss` ends 10 mm from where it starts"),
        "{}",
        remarked(&s, "Joined hole")
    );
    run(&mut s, "timeline.edit", json!({"feature": "Joined", "set": {"tools": ["Extra", "Boss"]}}));
    assert!(
        remarked(&s, "Joined hole").contains("the hole is 30 mm deep but `Base` ends 10 mm from where it starts"),
        "{}",
        remarked(&s, "Joined hole")
    );
}

/// A depth counted from the hole's position is counted from the face the hole enters, as the cut
/// counts it: from a position 5 mm above a 10 mm plate, 12 mm cuts 7 mm and 16 mm cuts 11 mm.
#[test]
fn the_through_note_of_a_blind_hole_measured_from_its_position_counts_from_the_entry_face() {
    for (depth, through) in [(12.0, false), (15.0, false), (16.0, true)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        let hole = json!({"position": [10, 15, 15], "direction": [0, 0, -1], "diameter": 6, "depth": depth, "measure_from": "position", "name": "H"});
        run(&mut s, "solid.hole", hole);
        let note = remarked(&s, "H");
        if through {
            assert!(note.contains("the hole is 11 mm deep but `Plate` ends 10 mm from where it starts"), "{depth}: {note}");
        } else {
            assert_eq!(note, "", "{depth}: {note}");
        }
    }
}

/// A hole feature with more spots than the note looks at (200) gives a lower bound, not a count
/// of the whole feature: 201 spots through a 10 mm plate are "at least 200 of 201".
#[test]
fn the_through_note_of_a_feature_with_many_spots_is_a_lower_bound() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 120, "width": 60, "height": 10, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "Grid"}));
    let ids: Vec<String> = (0..201).map(|i| format!("p{i}")).collect();
    for (i, id) in ids.iter().enumerate() {
        run(&mut s, "sketch.point", json!({"point": [5.0 + 5.0 * (i % 22) as f64, 5.0 + 5.0 * (i / 22) as f64], "id": id}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Grid", "points": ids, "diameter": 2, "depth": 20, "name": "Many"}));
    assert!(
        remarked(&s, "Many").contains("at least 200 of 201 holes are 20 mm deep but `Plate` ends 10 mm from where the first starts"),
        "{}",
        remarked(&s, "Many")
    );
}

/// How near the start a face is no exit is sized by the body the hole cuts, not by another body
/// on the same axis: a foil 0.5 mm thick, with a body a million times larger below it.
#[test]
fn the_through_note_of_a_blind_hole_in_a_thin_body_ignores_a_huge_body_on_its_axis() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 0.5, "body_name": "Foil"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 2e6, "width": 2e6, "height": 1e6, "corner": [-1e6, -1e6, -3e6], "operation": "new", "body_name": "Big"}),
    );
    run(&mut s, "solid.hole", json!({"position": [10, 10, 0.5], "diameter": 4, "depth": 5, "targets": ["Foil"], "name": "Foil hole"}));
    assert!(remarked(&s, "Foil hole").contains("the hole is 5 mm deep but `Foil` ends 0.5 mm from where it starts"), "{}", remarked(&s, "Foil hole"));
}

/// A hole typed onto a partial revolve's round wall drills along the wall's normal, also where the
/// point lies in the plane of the revolve's end face. A turn of 270 deg ends in the plane x = 0, and
/// (0, 2, 5) is the middle of the outer wall there; a turn of 300 deg ends in the plane at 300 deg,
/// which holds the wall's point at 120 deg. The point was taken for "on that flat face", and the hole
/// drilled sideways along its normal and cut half what it cuts anywhere else on the wall.
#[test]
fn a_hole_typed_where_a_partial_revolves_wall_meets_its_end_planes_drills_into_the_wall() {
    let removed = |angle: &str, at: [f64; 3], direction: Option<[f64; 3]>| -> f64 {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [5, 4]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Y", "angle": angle, "operation": "new", "body_name": "Ring"}));
        let before = volume(&mut s);
        let mut hole = json!({"position": at, "diameter": 1.2, "depth": 1, "name": "Hole"});
        if let Some(d) = direction {
            hole["direction"] = json!(d);
        }
        run(&mut s, "solid.hole", hole);
        before - volume(&mut s)
    };
    for (angle, deg) in [("270 deg", 90.0_f64), ("300 deg", 120.0)] {
        let (c, sn) = (deg.to_radians().det_cos(), deg.to_radians().det_sin());
        let at = [5.0 * c, 2.0, 5.0 * sn];
        let into_wall = removed(angle, at, Some([-c, 0.0, -sn]));
        let typed = removed(angle, at, None);
        assert!(into_wall > 1.1, "{angle}: the reference hole removes {into_wall} mm3");
        assert!((typed - into_wall).abs() < 1e-6, "{angle}: a hole typed at {at:?} removes {typed} mm3, along the wall's normal {into_wall} mm3");
    }
}

/// A place picked before a change of the design goes by the name of its face: the hole starts
/// straight across from it on the face as it is then (#41261). The place alone is off the part.
#[test]
fn a_hole_made_after_its_face_moved_finds_it_by_name() {
    // `body`'s face and edge at the points, by name.
    let named = |s: &Session, body: &str, face: Vec3, edge: Vec3| {
        let st = s.model.state();
        let b = st.body(body).unwrap();
        let (edge, _) = b.body.nearest_edge(edge, 1e-6).unwrap().unwrap();
        (naming::face_name_at_body(b, face).unwrap(), naming::edge_names(b)[edge].clone())
    };
    let start = |s: &Session| match s.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Hole { position, .. }) => position.0,
        other => panic!("a hole: {other:?}"),
    };
    let mut s = crate::session();
    for (name, value) in [("high", "10 mm"), ("long", "40 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": value}));
    }
    run(&mut s, "solid.box", json!({"length": "long", "width": 40, "height": "high", "body_name": "Plate"}));
    let (top, right) = named(&s, "Plate", Vec3::new(20.0, 20.0, 10.0), Vec3::new(40.0, 20.0, 10.0));
    let place = json!({"point": [20, 20, 10], "face": top, "body": "Plate"});
    change(&mut s, "high", "14 mm");
    let refused = s.execute("solid.hole", &json!({"position": [20, 20, 10], "diameter": 6})).unwrap_err().to_string();
    assert!(refused.contains("is not on a face of a body"), "{refused}");
    let cut = |deep: f64| 40.0 * 40.0 * 14.0 - std::f64::consts::PI * 9.0 * deep;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    for (hole, deep) in
        [(json!({"position": place, "diameter": 6}), 14.0), (json!({"position": place, "diameter": 6, "direction": [0, 0, -1], "depth": 5}), 5.0)]
    {
        run(&mut s, "solid.hole", hole);
        assert!(start(&s).dist(Vec3::new(20.0, 20.0, 14.0)) < 1e-9, "{:?}", start(&s));
        assert!(near(volume(&mut s), cut(deep)), "{} for {}", volume(&mut s), cut(deep));
        run(&mut s, "edit.undo", json!({}));
    }

    // Measured from an edge that moves too, and in an edit, whose own hole is not in the way.
    change(&mut s, "long", "50 mm");
    let edge = json!({"point": [40, 20, 10], "edge": right, "body": "Plate"});
    let by_edge = json!({"position": place, "diameter": 6, "references": [{"edge": edge, "distance": 20}], "name": "Hole"});
    run(&mut s, "solid.hole", by_edge.clone());
    assert!(start(&s).dist(Vec3::new(30.0, 20.0, 14.0)) < 1e-9, "{:?}", start(&s));
    change(&mut s, "high", "20 mm");
    run(&mut s, "timeline.redefine", json!({"feature": "Hole", "command": "solid.hole", "params": by_edge}));
    assert!(start(&s).dist(Vec3::new(30.0, 20.0, 20.0)) < 1e-9, "{:?}", start(&s));

    // Never sideways: a face that has left the place, one that is gone and a place without its
    // body are refused, and change nothing.
    run(&mut s, "timeline.delete", json!({"feature": "Hole"}));
    change(&mut s, "long", "15 mm");
    let before = s.doc.clone();
    for (position, why) in [
        (place.clone(), "is not under the hole's place now"),
        (json!({"point": [20, 20, 10], "face": "F99:top", "body": "Plate"}), "`Plate` has no face `F99:top` now"),
        (json!({"point": [20, 20, 10], "face": top, "body": "Gone"}), "there is no body `Gone`"),
        (json!({"point": [20, 20, 10], "face": top}), "it needs `body`"),
        (edge, "starts at a place on a face"),
    ] {
        let refused = s.execute("solid.hole", &json!({"position": position, "diameter": 6})).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
    }
    assert_eq!(*before, *s.doc);
}

/// On a round wall the hole goes out along the wall's own normal, and drilled to a named face,
/// edge or corner of another body it ends where that is now.
#[test]
fn a_hole_made_after_a_change_follows_a_round_wall_and_what_it_is_drilled_to() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": "20 mm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": "wide", "height": 30, "body_name": "Post"}));
    let turn = 4f64.to_radians();
    let out = |r: f64| Vec3::new(r * turn.det_cos(), r * turn.det_sin(), 15.0);
    let wall = naming::face_name_at_body(s.model.state().body("Post").unwrap(), out(10.0)).unwrap();
    let at = out(10.0);
    change(&mut s, "wide", "28 mm");
    run(&mut s, "solid.hole", json!({"position": {"point": [at.x, at.y, at.z], "face": wall, "body": "Post"}, "diameter": 3, "depth": 5}));
    let Some(solidcraft_doc::FeatureKind::Hole { position, .. }) = s.doc.features.last().map(|f| &f.kind) else { panic!("a hole") };
    assert!(position.0.dist(out(14.0)) < 1e-6, "{position:?}");

    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "low", "expression": "4 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": "low", "corner": [60, 0, 0], "body_name": "Shelf"}));
    let st = s.model.state();
    let shelf = st.body("Shelf").unwrap();
    let (edge, corner) = (Vec3::new(70.0, 0.0, 4.0), Vec3::new(60.0, 0.0, 4.0));
    let (side, _) = shelf.body.nearest_edge(edge, 1e-6).unwrap().unwrap();
    let ends = [
        json!({"point": [70, 10, 4], "face": naming::face_name_at_body(shelf, Vec3::new(70.0, 10.0, 4.0)).unwrap(), "body": "Shelf"}),
        json!({"point": [70, 0, 4], "edge": naming::edge_names(shelf)[side], "body": "Shelf"}),
        json!({"point": [60, 0, 4], "vertex": naming::vertex_names(shelf)[naming::vertex_index_at(shelf, corner).unwrap()], "body": "Shelf"}),
    ];
    change(&mut s, "low", "8 mm");
    for to in ends {
        run(&mut s, "solid.hole", json!({"position": [20, 20, 20], "diameter": 6, "to": to, "targets": ["Plate"]}));
        // From 20 mm down to 8 mm, beside the shelf of 8 mm.
        let left = 32_000.0 + 3200.0 - std::f64::consts::PI * 9.0 * 12.0;
        assert!((volume(&mut s) - left).abs() < 1e-3, "{to}: {} for {left}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
    }
}

/// A 60 × 40 × 20 mm block with a 10 mm hole at `(x, y)` on its top, with the options `extra`.
fn drilled_block(x: f64, y: f64, extra: Value) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    let mut hole = json!({"position": [x, y, 20], "diameter": 10, "name": "H"});
    hole.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    run(&mut s, "solid.hole", hole);
    s
}

/// #12378: a hole asked to leave a least wall says what is left where it is less, by the exact
/// distance. Every number is read off the block: the hole's radius is 5 mm, its axis `x` from the
/// face x = 0. A wall of the very size asked for is enough, and the cut is the same with and
/// without the check.
#[test]
fn a_hole_says_what_wall_is_left_when_it_is_less_than_asked() {
    let beside = |mm: &str, asked: &str| format!("the wall beside the hole is {mm} mm, and {asked} mm was asked for");
    for (x, extra, want) in [
        (8.0, json!({"min_wall": 4}), beside("3", "4")),
        (8.0, json!({"min_wall": 3}), String::new()),
        (30.0, json!({"min_wall": 4}), String::new()),
        // a counterbore of radius 7 stands 1 mm from the face
        (8.0, json!({"min_wall": 3, "type": "counterbore", "cb_diameter": 14, "cb_depth": 6}), beside("1", "3")),
        (3.0, json!({"min_wall": 3}), "the hole breaks out through its side, and 3 mm was asked for".into()),
        // blind and flat, 5 mm short of the bottom
        (30.0, json!({"min_wall": 6, "depth": 15}), "the floor under the hole is 5 mm, and 6 mm was asked for".into()),
        (30.0, json!({"min_wall": 5, "depth": 15}), String::new()),
        // both at once
        (
            8.0,
            json!({"min_wall": 6, "depth": 15}),
            "the wall beside the hole is 3 mm, the floor under the hole is 5 mm, and 6 mm was asked for".into(),
        ),
    ] {
        let mut s = drilled_block(x, 20.0, extra.clone());
        assert_eq!(said(&s, "H"), want, "x {x}, {extra}");
        let checked = volume(&mut s);
        let mut plain = extra.clone();
        plain.as_object_mut().unwrap().remove("min_wall");
        assert_eq!(volume(&mut drilled_block(x, 20.0, plain)), checked, "x {x}, {extra}: the cut");
    }
}

/// #12378 with #36051: the wall is measured from the hole as it is cut, its print allowance included,
/// also in a counterbore that a screw's head sizes. The hole of 10 mm drilled at 11 leaves 2.5 mm to
/// the face 8 mm from its axis; the head of an ISO 4762 M3 takes 6.5 mm, cut at 6.7, so 4.35 mm from
/// the face it leaves 1 mm, near and far. A recess with a size of its own stays as given.
#[test]
fn the_least_wall_counts_the_print_allowance() {
    let beside = |mm: &str| format!("the wall beside the hole is {mm} mm, and 3 mm was asked for");
    let wide = drilled_block(8.0, 20.0, json!({"min_wall": 3, "allowance": "1 mm"}));
    assert_eq!(said(&wide, "H"), beside("2.5"));
    let screw = json!({"position": [4.35, 20, 20], "clearance": "M3", "head": "ISO 4762", "allowance": "0.2 mm", "min_wall": 3, "name": "H"});
    for (more, want) in [(json!({}), "1"), (json!({"far": "same"}), "1"), (json!({"cb_diameter": 7.7, "cb_depth": 3}), "0.5")] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
        let mut hole = screw.clone();
        hole.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(&mut s, "solid.hole", hole);
        assert_eq!(said(&s, "H"), beside(want), "{more}");
    }
}

/// The wall follows the design: a parameter moves the hole, and the least wall itself may be one.
/// A slot cut beside it is a wall too, a pilot hole on its own axis is not.
#[test]
fn the_least_wall_follows_parameters_and_other_cuts() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "from_edge", "expression": "8 mm"}));
    run(&mut s, "parameters.add", json!({"name": "wall", "expression": "4 mm"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": ["from_edge", 20, 20], "diameter": 10, "min_wall": "wall", "name": "H"}));
    assert!(said(&s, "H").contains("the wall beside the hole is 3 mm, and 4 mm was asked for"), "{}", said(&s, "H"));
    change(&mut s, "from_edge", "9 mm");
    assert_eq!(said(&s, "H"), "");
    change(&mut s, "wall", "4.5 mm");
    assert!(said(&s, "H").contains("is 4 mm, and 4.5 mm"), "{}", said(&s, "H"));

    // the slot's near side is at x = 37, the hole's wall at x = 35
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    run(&mut s, "solid.box", json!({"corner": [37, 5, 0], "length": 6, "width": 30, "height": 20, "operation": "cut"}));
    run(&mut s, "solid.hole", json!({"position": [30, 20, 20], "diameter": 10, "min_wall": 3, "name": "H"}));
    assert!(said(&s, "H").contains("the wall beside the hole is 2 mm"), "{}", said(&s, "H"));

    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [30, 20, 20], "diameter": 4, "name": "Pilot"}));
    run(&mut s, "solid.hole", json!({"position": [30, 20, 20], "diameter": 10, "min_wall": 3, "name": "H"}));
    assert_eq!(said(&s, "H"), "", "the pilot hole is bored away");
}

/// The floor is measured from the drill point, and a shaft bored across the block is a wall beside the
/// hole. Under a hole 15 mm deep with a point of 118°, 5 / tan 59° = 3.0043 mm high, 1.9957 mm of the
/// 20 are left; the bore of radius 3 across the block at x = 40, half way down, comes to x = 37, 2 mm
/// from the hole's wall. At x = 42 it leaves 4.
#[test]
fn the_least_wall_counts_the_drill_point_and_a_shaft_across_the_hole() {
    let beside = "the wall beside the hole is 2 mm";
    let floor = "the floor under the hole is 1.995 mm";
    let asked = "and 4 mm was asked for";
    for (shaft, extra, want) in [
        (None, json!({"depth": 15, "tip_angle": 118}), format!("{floor}, {asked}")),
        (Some(40.0), json!({}), format!("{beside}, {asked}")),
        (Some(42.0), json!({}), String::new()),
        (Some(40.0), json!({"depth": 15, "tip_angle": 118}), format!("{beside}, {floor}, {asked}")),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
        if let Some(x) = shaft {
            run(&mut s, "solid.cylinder", json!({"base": [x, 0, 10], "axis": [0, 1, 0], "radius": 3, "height": 40, "operation": "cut"}));
        }
        let mut hole = json!({"position": [30, 20, 20], "diameter": 10, "min_wall": 4, "name": "H"});
        hole.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "solid.hole", hole);
        assert_eq!(said(&s, "H"), want, "shaft {shaft:?}, {extra}");
    }
}

/// Two holes of one feature, 12 mm apart: 2 mm stand between them, and both are counted. A third
/// one far off leaves enough. Holes that meet say so.
#[test]
fn the_least_wall_is_kept_between_the_holes_of_one_feature() {
    for (second, want) in [
        (32.0, "2 of 3 holes: the wall between two of the holes is 2 mm, and 3 mm was asked for"),
        (28.0, "2 of 3 holes: two of the holes run into each other, and 3 mm was asked for"),
        (33.0, ""),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
        let ids = points_sketch(&mut s, 20.0, &[[20.0, 10.0], [second, 10.0], [50.0, 30.0]]);
        drill(&mut s, &ids, json!({"min_wall": 3}));
        assert_eq!(said(&s, "H"), want, "second hole at x = {second}");
    }
}

/// The cases of the review of #42435, on the block of 60 x 40 x 20 mm.
/// - Two plates of 9 mm with 2 mm of air between them, joined at one end: each has the 2 mm wall between holes 12 mm
///   apart, though half way down the holes there is air.
/// - A countersink 12 mm wide 4 mm from the face x = 0 comes out through that face, while its
///   hole of 5 mm leaves 1.5 mm; 7 mm from it the countersink leaves 1 mm.
/// - A modelled M6 thread is bored wider than its 5 mm drill, and the drill point stays where the
///   drill's is: 2.5 / tan 59 deg = 1.50215 mm past 18 mm, so 0.4978 mm of the 20 are left.
/// - A slot across the block, 7.5 mm from the axis and its top 6.9 mm down, is 1.03 mm from the edge
///   of a counterbore of 14 x 6 mm (0.5 across, 0.9 down). A bridge layer of 0.6 mm comes nearer than
///   the 1 mm asked for (0.5 and 0.3), one of 0.02 mm does not (0.5 and 0.88).
#[test]
fn the_least_wall_sees_plates_countersinks_drill_points_and_bridges() {
    let block = || {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
        s
    };
    let slot = |s: &mut Session, corner: Value, size: [f64; 3]| {
        run(s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "cut"}));
    };
    let mut s = block();
    slot(&mut s, json!([-1, -1, 9]), [56.0, 42.0, 2.0]);
    let ids = points_sketch(&mut s, 20.0, &[[20.0, 20.0], [32.0, 20.0]]);
    drill(&mut s, &ids, json!({"min_wall": 3}));
    assert_eq!(said(&s, "H"), "2 of 2 holes: the wall between two of the holes is 2 mm, and 3 mm was asked for");

    let sink = |x: f64| json!({"position": [x, 20, 20], "diameter": 5, "type": "countersink", "cs_diameter": 12, "cs_angle": "90 deg", "min_wall": 1.2, "name": "H"});
    for (x, want) in
        [(4.0, "the hole breaks out through its side, and 1.2 mm was asked for"), (7.0, "the wall beside the hole is 1 mm, and 1.2 mm was asked for")]
    {
        let mut s = block();
        run(&mut s, "solid.hole", sink(x));
        assert_eq!(said(&s, "H"), want, "countersink at x = {x}");
    }

    let thread = json!({"position": [30, 20, 20], "diameter": 5, "depth": 18, "type": "drilled", "tip_angle": "118 deg", "thread": "M6", "modeled": true, "min_wall": 0.51, "name": "H"});
    let mut s = block();
    run(&mut s, "solid.hole", thread);
    let floor = said(&s, "H");
    assert!(floor.contains("the floor under the hole is 0.497 mm, and 0.51 mm was asked for"), "{floor}");

    let bridged = |bridge: Option<f64>| {
        let mut s = block();
        slot(&mut s, json!([37.5, -1, 9.1]), [4.0, 42.0, 4.0]);
        let mut hole =
            json!({"position": [30, 20, 20], "diameter": 8, "type": "counterbore", "cb_diameter": 14, "cb_depth": 6, "min_wall": 1, "name": "H"});
        if let Some(layer) = bridge {
            hole["bridge"] = json!(layer);
        }
        run(&mut s, "solid.hole", hole);
        said(&s, "H")
    };
    assert_eq!(bridged(None), "");
    assert_eq!(bridged(Some(0.02)), "", "a thin layer");
    assert_eq!(bridged(Some(0.6)), "something may be nearer to the bridge layers under the counterbore, and 1 mm was asked for");
}

/// More places where a wall is told from a gap, each read off the part:
/// - Holes of 10 mm at x = 20 and 32 have 2 mm between them, but a slit from 25.4 to 25.6 parts the
///   block there: no wall is shared, and the first hole's own is 0.4 mm.
/// - A countersink of 12 mm on the far side of a block, 4 mm from its side, breaks out through that
///   side as one on the near side does; 7 mm from it, it leaves 1 mm.
/// - The block is a stair: the second hole starts 10 mm lower, 9 mm beside the first. The far
///   counterbore of the first starts 14 mm down, the near one of the second ends 13 mm down, both
///   with 4 mm of radius: 1 mm across and 1 mm down, so 1.414 mm.
#[test]
fn the_least_wall_sees_slits_far_countersinks_and_slanted_gaps() {
    let block = |size: [f64; 3]| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2]}));
        s
    };
    let cut = |s: &mut Session, corner: Value, size: [f64; 3]| {
        run(s, "solid.box", json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "cut"}));
    };
    let mut s = block([60.0, 40.0, 20.0]);
    cut(&mut s, json!([25.4, -1, -1]), [0.2, 42.0, 22.0]);
    let ids = points_sketch(&mut s, 20.0, &[[20.0, 20.0], [32.0, 20.0]]);
    drill(&mut s, &ids, json!({"min_wall": 3}));
    assert_eq!(said(&s, "H"), "2 of 2 holes: the wall beside the hole is 0.4 mm, and 3 mm was asked for");

    for (x, want) in
        [(4.0, "the hole breaks out through its side, and 1.2 mm was asked for"), (7.0, "the wall beside the hole is 1 mm, and 1.2 mm was asked for")]
    {
        let mut s = block([60.0, 40.0, 20.0]);
        let far = json!({"type": "countersink", "cs_diameter": 12, "cs_angle": "90 deg"});
        run(&mut s, "solid.hole", json!({"position": [x, 20, 20], "diameter": 5, "far": far, "min_wall": 1.2, "name": "H"}));
        assert_eq!(said(&s, "H"), want, "far countersink at x = {x}");
    }

    let mut s = block([49.0, 40.0, 28.0]);
    cut(&mut s, json!([24.5, -1, 18]), [30.0, 42.0, 11.0]);
    cut(&mut s, json!([-1, -1, -1]), [25.5, 42.0, 9.0]);
    let ids = points_sketch(&mut s, 28.0, &[[20.0, 20.0], [29.0, 20.0]]);
    let far = json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 6});
    drill(&mut s, &ids, json!({"diameter": 4, "type": "counterbore", "cb_diameter": 8, "cb_depth": 3, "far": far, "min_wall": 2}));
    let stair = said(&s, "H");
    assert!(stair.contains("the wall between two of the holes is 1.414 mm"), "{stair}");
}

/// A hole drilled To a point of the curved face it comes out through has no floor, also in a
/// component that was moved: the check looks for that face where the cut does. The point is at
/// z = 10, the hole comes out at z = 6: taken for the hole's end, it would leave a floor of 2.4 mm.
#[test]
fn a_hole_to_a_curved_face_of_a_moved_component_leaves_no_floor() {
    for (moved, inside) in [(false, false), (true, false), (true, true)] {
        let mut s = crate::session();
        if moved {
            run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        }
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 42, "base": [30, -1, -10], "axis": [0, 1, 0], "operation": "cut"}));
        if moved {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
        }
        if moved && !inside {
            run(&mut s, "component.activate", json!({"component": "root"}));
        }
        let x = if moved { 100.0 } else { 0.0 };
        run(&mut s, "solid.hole", json!({"position": [42.0 + x, 20, 20], "to": [30.0 + x, 20, 10], "diameter": 4, "min_wall": 5, "name": "H"}));
        assert_eq!(said(&s, "H"), "", "moved={moved}, in the component={inside}");
    }
}

/// A least wall that is no length over 0 is refused, and the design stays as it was.
#[test]
fn a_least_wall_has_to_be_a_length_over_zero() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    let before = s.doc.to_json();
    for wall in [json!(0), json!(-1), json!("-2 mm"), json!(true), json!("30 deg"), json!("nothing")] {
        let refused = s.execute("solid.hole", &json!({"position": [30, 20, 20], "diameter": 10, "min_wall": wall}));
        let refused = refused.expect_err(&format!("min_wall {wall}")).to_string();
        assert!(refused.contains("min_wall"), "{wall}: {refused}");
        assert_eq!(s.doc.to_json(), before, "{wall}");
    }
}

/// #12378: what the hole meets away from its axis and past its bore is found too: a hole whose
/// axis runs beside the block and cuts into its side, a drill point that comes out under a bore
/// that does not, a bore of 0.4 mm that crosses the hole's wall between the lines it is looked at
/// along, and the wall at a tapped hole's drill of today when its thread is a text parameter.
#[test]
fn the_least_wall_sees_past_the_axis_and_the_bore() {
    let mut s =
        drilled_block(-1.0, 20.0, json!({"position": [-1, 20, 20.1], "from_position": true, "direction": [0, 0, -1], "depth": 15, "min_wall": 2}));
    assert_eq!(said(&s, "H"), "the hole breaks out through its side, and 2 mm was asked for");
    // It did cut: a segment of the circle, over the depth in the block.
    assert!(volume(&mut s) < 48_000.0 - 100.0);

    // The drill point is 3 / tan 59 deg = 1.8026 mm high.
    let pointed = |depth: f64| json!({"diameter": 6, "type": "drilled", "tip_angle": "118 deg", "depth": depth, "min_wall": 2});
    assert_eq!(said(&drilled_block(30.0, 20.0, pointed(19.0)), "H"), "the hole breaks out through its floor, and 2 mm was asked for");
    let left = said(&drilled_block(30.0, 20.0, pointed(17.0)), "H");
    assert!(left.starts_with("the floor under the hole is 1.197 mm"), "{left}");
    // A pocket's floor passed on the way is not the hole's: 9 mm are left under its point.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    run(&mut s, "solid.box", json!({"corner": [20, -1, 14], "length": 20, "width": 42, "height": 3, "operation": "cut"}));
    run(&mut s, "solid.hole", json!({"position": [30, 20, 20], "diameter": 6, "depth": 11, "min_wall": 2, "name": "H"}));
    assert_eq!(said(&s, "H"), "");

    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    run(&mut s, "solid.cylinder", json!({"base": [31, 20.975, 12], "axis": "X", "radius": 0.2, "height": 29, "operation": "cut"}));
    run(&mut s, "solid.hole", json!({"position": [30, 20, 20], "diameter": 10, "min_wall": 1, "name": "H"}));
    assert_eq!(said(&s, "H"), "the hole breaks out through its side, and 1 mm was asked for");

    // Tap drills: 5 mm for M6, 6.8 mm for M8, so 2.5 and 1.6 mm to the face at x = 0.
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "bolt", "expression": "M6", "unit": "text"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [5, 20, 20], "thread": "bolt", "min_wall": 2, "name": "H"}));
    assert_eq!(said(&s, "H"), "");
    change(&mut s, "bolt", "M8");
    assert!(said(&s, "H").contains("the wall beside the hole is 1.6 mm, and 2 mm was asked for"), "{}", said(&s, "H"));
}
