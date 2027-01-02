use super::*;

/// SolidCraft 0.80.0 imported a ball of radius 5 with a flat 2.5 from its centre towards +x. The
/// file's seam runs from the flat's rim to the pole (0, 0, 5), and 0.80.0 took the sphere's face for
/// the small cap that was cut off: 81.8123 mm3, as its CLI measured it when saving the design. This
/// build reads the large side (`exchange-sphere-short-seam.txt`), so the saved import is kept as
/// saved, and Undo shows the ball less its cap (#43226).
///
/// By hand: the cap is `h = 2.5` high and holds `pi h^2 (15 - h) / 3 = 625 pi / 24`, which leaves
/// `500 pi / 3 - 625 pi / 24 = 3375 pi / 24`.
#[test]
fn a_ball_with_a_short_seam_imported_by_0_80_0_says_it_came_out_differently() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/step-ball-short-seam-0.80.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 81.81230868723425_f64;
    measured(&mut s, saved, 1e-6, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 3375.0 * PI / 24.0, 1e-4, "rebuilt");
}
