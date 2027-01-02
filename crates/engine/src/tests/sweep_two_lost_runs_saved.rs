use super::*;

/// #45145: a rectangle 20 wide and 10 high swept along (0, 0), (40, 0), (45, 5), (50, 5), (50, 50), as 0.77.0 saved
/// it, with a notch in the inner side of the corner. It is shown and kept as saved, and Undo shows the closed
/// corner. By hand: with its corner at (50, 0) the strip is an L of 50 · 20 + 30 · 20 = 1600, and the path cuts
/// 5 · 5 / 2 + 5 · 5 = 37.5 off it there, so 10 · 1562.5.
#[test]
fn a_sweep_past_two_short_runs_saved_by_0_77_0_closes_its_corner_after_undo() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-two-lost-runs-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 15_526.966;
    measured(&mut s, saved, 1e-3, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-3, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 15_625.0, 1e-6, "rebuilt");
}
