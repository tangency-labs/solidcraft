use super::*;

/// #43332: a chamfer beside a flat on a tapered shaft, as 0.77.0 saved it: only the 2.7 mm3 corner that it
/// should cut off was left. It is shown and kept as saved, and Undo shows the shaft without that corner.
/// The volume is worked out by hand in `a_chamfer_beside_a_flat_on_a_tapered_shaft_keeps_the_shaft`.
#[test]
fn a_chamfer_that_kept_the_corner_saved_by_0_77_0_shows_the_shaft_after_undo() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-kept-the-corner-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 2.717_166_2;
    measured(&mut s, saved, 1e-5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 1_579.493_932, 2e-3, "rebuilt");
}
