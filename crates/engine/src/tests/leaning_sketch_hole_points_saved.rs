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
