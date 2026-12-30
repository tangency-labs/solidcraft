use super::*;

/// #45201: a chamfer that filled the hole across two faces of its band, as 0.77.0 saved it. It is shown and
/// kept as saved, and Undo shows the plate with the hole. Both volumes are worked out by hand in
/// `a_hole_or_pin_across_two_faces_of_a_blend_s_band_is_kept` (solidcore-ops' `blend_chamfer_corner.rs`).
#[test]
fn a_chamfer_that_filled_a_hole_at_a_joint_saved_by_0_77_0_shows_the_hole_after_undo() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-filled-hole-at-joint-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 9_081.223_925;
    measured(&mut s, saved, 1e-4, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-4, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 9_080.645_905, 1e-4, "rebuilt");
}
