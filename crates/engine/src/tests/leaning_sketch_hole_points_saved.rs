use super::*;

/// #42629: `leaning-sketch-hole-points-0.74.0.sc`, saved by SolidCraft 0.74.0, is a plate of 80 x 30 x 10 with a hole of
/// diameter 8 right through it at each of the points (0, 0) and (0, -64) of a sketch on its top face. The sketch's
/// normal points into the plate and its plane leans: its second axis is (1, 0, t) with t = 3e-6, so the second point
/// lies 64 t = 1.92e-4 under the face, inside the plate. 0.74.0 let that point turn both holes up, out of the plate:
/// the one at the first point, on the face, went into the air. The design holds the plate less one hole,
/// 24000 - 160 pi.
///
/// The design opens like that and says that Plate came out differently. After Undo both holes go down through the
/// plate along the normal (t, 0, -1). A level section of such a drill of radius 4 is an ellipse of area
/// 16 pi sqrt(1 + t²), so each takes 160 pi sqrt(1 + t²) from the plate.
#[test]
fn a_hole_0_74_0_left_out_at_the_point_on_the_face_of_a_leaning_sketch_is_drilled_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-sketch-hole-points-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let plate = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "Plate" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = plate(&mut s);
    assert!(rel(saved, 24_000.0 - 160.0 * PI) < 1e-9, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    let kept = plate(&mut s);
    assert!(rel(kept, saved) < 1e-9, "kept as saved: {kept} against {saved}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let rebuilt = plate(&mut s);
    let t = 3e-6_f64;
    assert!(rel(rebuilt, 24_000.0 - 320.0 * PI * (1.0 + t * t).sqrt()) < 1e-9, "{rebuilt}");
    let classes = run(&mut s, "inspect.classify_points", json!({"body": "Plate", "points": [[32, 15, 5], [-32, 15, 5]]}));
    assert!(classes["results"].as_array().unwrap().iter().all(|r| r["class"] == "outside"), "{classes}");
}

/// #42629: `leaning-sketch-flipped-hole-points-0.70.0.sc`, saved by SolidCraft 0.70.0, has the same plate and points
/// and a hole of diameter 8 through it at both, with Flip on. Its sketch's second axis is (1, 0, t) with t = 1e-3, so
/// the second point lies 64 t / sqrt(1 + t²) = 0.064 under the face. That point turned the holes up, and Flip turned
/// them down again, into the plate: both holes, each 160 pi sqrt(1 + t²), as above.
///
/// A hole an older build saved with Flip on keeps choosing its side as it did. The design rebuilds as saved and says
/// nothing, and a box 20 x 30 x 5 cut from the top between the holes, 3000, is built on both of them. A new size
/// with Flip on at the same points keeps the older choice too: two holes of diameter 6, each 90 pi sqrt(1 + t²).
#[test]
fn a_flipped_hole_0_70_0_saved_with_both_holes_keeps_them_in_a_later_step() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-sketch-flipped-hole-points-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let plate = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "Plate" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let t = 1e-3_f64;
    let holes = |r: f64| 2.0 * PI * r * r * 10.0 * (1.0 + t * t).sqrt();
    let saved = plate(&mut s);
    assert!(rel(saved, 24_000.0 - holes(4.0)) < 1e-9, "shown as saved: {saved}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "rebuilt as saved: {said:?}");
    let slot = json!({"length": 20, "width": 30, "height": 5, "corner": [-10, 0, 5], "operation": "cut", "targets": ["Plate"], "name": "Slot"});
    run(&mut s, "solid.box", slot);
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Box1", "Points", "Holes", "Slot"]);
    let after = plate(&mut s);
    assert!(rel(after, 24_000.0 - 3_000.0 - holes(4.0)) < 1e-9, "{after}");
    let classes = run(&mut s, "inspect.classify_points", json!({"body": "Plate", "points": [[32, 15, 5], [-32, 15, 5]]}));
    assert!(classes["results"].as_array().unwrap().iter().all(|r| r["class"] == "outside"), "{classes}");
    let size = json!({"sketch": "Points", "points": ["p1", "p2"], "diameter": 6, "flip": true});
    run(&mut s, "timeline.redefine", json!({"feature": "Holes", "command": "solid.hole", "params": size}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let edited = plate(&mut s);
    assert!(rel(edited, 24_000.0 - 3_000.0 - holes(3.0)) < 1e-9, "{edited}");
}
