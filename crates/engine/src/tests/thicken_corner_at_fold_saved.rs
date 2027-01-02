use super::*;

/// #45140: a folded sheet with a turn of 0.3 degrees, cut at a slant and thickened, as 0.77.0 saved it: the corner at
/// the end of the fold was cut off, 0.2727 mm3 of material. It is shown and kept as saved, and Undo shows the corner.
/// The volume is worked out by hand: each wall between the miters at its ends, square to itself at the trim.
#[test]
fn a_thickened_sheet_saved_by_0_77_0_shows_its_corner_at_the_fold_after_undo() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({"body": "W"}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thicken-corner-at-fold-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 3_469.281_286;
    measured(&mut s, saved, 1e-5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 3_469.554_028, 1e-5, "rebuilt");
}
