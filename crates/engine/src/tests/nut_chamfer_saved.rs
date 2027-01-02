use super::*;

/// #36333: SolidCraft 0.69.0 saved `hex-prism-nut-chamfer-0.69.0.sc` from the issue's
/// `prism-axis-at-origin.json`: the hexagonal prism, 16 across its flats and 12 long along X,
/// less a cone ring revolved about the X axis through the origin that cuts its six corners at
/// one end. 0.69.0 built it (2655.983705552186 mm³ by its CLI when saving the fixture), but on
/// one of the four flats that lie 2.386e-10 inside the ring's rim it put the cut's vertex at a
/// crossing of the rim, (0, -6.928172, -4.000054), 6.2e-5 from the touch at the chord's
/// midpoint (0, -6.928203, -4.000000) where it put the other three (docs/booleans.md §6, a
/// line a hair inside a circle touches it there). This build reads every flat as that touch
/// (the boolean family's pending result version, `boolean-line-a-hair-inside-a-rim.txt`), so
/// the saved cut is rebuilt once on open and that one corner moves. It slides along the flat, the
/// end face and the cone that meet there, by far less than the 0.002 mm within which a corner that
/// stays on its faces is the same corner (#38479), so the design opens without a word and with the
/// body as built now. The volume is the
/// closed form 2655.983705552185 of `solidcore-ops`'s `hex_prism_less_cone_ring_volume`
/// either way (the lens between the crossings is 2.4e-10 deep).
#[test]
fn a_nut_chamfer_saved_by_0_69_0_reopens_with_its_one_crossing_moved_to_the_touch() {
    let want = 2_655.983_705_552_185;
    let volume = |s: &mut Session, what: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{what}: {m}");
        let v = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!(rel(v, want) < 1e-9, "{what}: {v} vs {want}");
    };
    // How far the body's nearest corner is from `p`.
    let off = |s: &Session, p: [f64; 3]| {
        let state = s.model.state();
        let body = &state.body("Body1").unwrap().body;
        let corners = (0..body.vertex_count()).filter_map(|i| body.vertex_point(i));
        corners.map(|q| (q.x - p[0]).det_hypot(q.y - p[1]).det_hypot(q.z - p[2])).fold(f64::INFINITY, f64::min)
    };
    let (crossing, touch) = ([0.0, -6.928_172, -4.000_054], [0.0, -4.0 * 3.0_f64.sqrt(), -4.0]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hex-prism-nut-chamfer-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    volume(&mut opened, "shown as 0.69.0 saved it");
    assert!(off(&opened, crossing) < 1e-6, "0.69.0's corner is at the crossing");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "the corner slid along its faces, which is no other shape: {said:?}");
    assert!(opened.doc.features.iter().all(|f| !f.name.contains("Saved Model")), "no feature keeps the saved body");
    assert!(off(&opened, touch) < 1e-6 && off(&opened, crossing) > 5e-5, "the corner is at the touch now");
    volume(&mut opened, "after the rebuild");
}
