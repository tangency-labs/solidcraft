use super::*;

/// #43956: a folded sheet cut at a slant and thickened, as 0.77.0 saved it: one wall ran on past the fold and
/// added 0.1332 mm3. It is shown and kept as saved, and Undo shows the wall ending at the fold. The volume is
/// worked out by hand in `thicken_a_slanted_sheet_with_a_fold_beside_a_slight_turn`.
#[test]
fn a_thickened_sheet_saved_by_0_77_0_shows_its_wall_ending_at_the_fold_after_undo() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({"body": "W"}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thicken-slanted-trim-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 1_527.553_064;
    measured(&mut s, saved, 1e-5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 1_527.419_829, 1e-5, "rebuilt");
}
