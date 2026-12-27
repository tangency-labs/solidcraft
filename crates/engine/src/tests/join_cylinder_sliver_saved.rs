use super::*;

/// #37662: `join-cylinder-sliver-0.72.1.sc`, saved by SolidCraft 0.72.1: three quarters of a
/// cylinder of radius 5.48 joined to a cylinder of radius 34.11, both 1.2 mm high and 0.72 mm of it
/// side by side, that overlap by 0.000087 mm where a flat side ends. 0.72.1 kept two slivers there,
/// between the line the walls cross in and that side's edge, and has 10 faces. The join has 8 now,
/// without them. The volume is the same, by hand: 1.2 (3/4 pi 5.48² + pi 34.11²) less what the two
/// share, 2.4e-6 mm³. The design opens with the saved body, says that it came out differently, and
/// Undo shows the one with 8 faces.
#[test]
fn a_join_saved_by_0_72_1_with_slivers_at_a_hair_overlap_opens() {
    let whole = 1.2 * PI * (0.75 * 5.48 * 5.48 + 34.11 * 34.11) - 2.4e-6;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-cylinder-sliver-0.72.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let measured = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{m}");
        (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["kernel"]["faces"].as_u64().unwrap())
    };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = measured(&mut s);
    assert!((saved.0 - whole).abs() < 1e-6 && saved.1 == 10, "as 0.72.1 saved it: {saved:?} against {whole}");
    // The body stays as it was saved, a message says so, and Undo shows the rebuilt one.
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("10 faces saved, 8 rebuilt"), "{said}");
    let kept = measured(&mut s);
    assert!((kept.0 - whole).abs() < 1e-6 && kept.1 == 10, "kept as saved: {kept:?} against {whole}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = measured(&mut s);
    assert!((rebuilt.0 - whole).abs() < 1e-6 && rebuilt.1 == 8, "rebuilt: {rebuilt:?} against {whole}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// tangency-labs/solidcore#3745: `rod-in-ring-hair-off-axis-0.75.0.sc`, saved by SolidCraft 0.75.0:
/// a ring of radii 31.75 and 12.7, 12.7 long, joined to a rod of radius 12.7 and length 152.4 whose
/// axis is 0.000015 mm off the bore's. 0.75.0 kept two slivers along the lines the two walls cross
/// in, and has 9 faces. The join has 7 now: the ring's outside and two ends, the rod's wall and two
/// caps, and the half of the bore the rod stands clear of. The volume is the same, by hand:
/// pi (31.75² - 12.7²) 12.7 + pi 12.7² 152.4 less the crescent of the rod in the ring, 2 · 12.7 ·
/// 0.000015 · 12.7. The design opens with the saved body, says that it came out differently, and
/// Undo shows the one with 7 faces.
#[test]
fn a_rod_joined_to_a_ring_a_hair_off_its_axis_by_0_75_0_opens() {
    let (outer, r, thick, long, off) = (31.75, 12.7, 12.7, 152.4, 1.5e-5);
    let whole = PI * (outer * outer - r * r) * thick + PI * r * r * long - 2.0 * r * off * thick;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rod-in-ring-hair-off-axis-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let measured = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{m}");
        let kernel = &m["bodies"][0]["kernel"];
        let counts = ["faces", "edges", "vertices"].map(|c| kernel[c].as_u64().unwrap());
        (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), counts)
    };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = measured(&mut s);
    assert!((saved.0 - whole).abs() < 1e-6 && saved.1 == [9, 21, 12], "as 0.75.0 saved it: {saved:?} against {whole}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Ring came out differently") && said.contains("9 faces saved, 7 rebuilt"), "{said}");
    let kept = measured(&mut s);
    assert!((kept.0 - whole).abs() < 1e-6 && kept.1 == [9, 21, 12], "kept as saved: {kept:?} against {whole}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = measured(&mut s);
    assert!((rebuilt.0 - whole).abs() < 1e-6 && rebuilt.1 == [7, 15, 10], "rebuilt: {rebuilt:?} against {whole}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
