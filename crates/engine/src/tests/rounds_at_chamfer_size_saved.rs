use super::*;

/// #35578: `rounds-at-chamfer-size-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save --allow-errors`), is a 30 x 25 x 15 box with a 2 mm chamfer along one bottom edge and the two
/// edges that meet the chamfer at a corner rounded 1 mm, the radius then changed to 2 mm. 0.69.0 refused
/// two rounds as large as the chamfer, so the file keeps the box with its chamfer and no rounds.
///
/// Neither volume is read from a build. The box less its chamfer is `30 * 25 * 15 - 2 * 25`, 11200. The
/// rounds run 13 and 28 mm outside the corner and take off `41 * 4 (1 - pi / 4)`, and they meet on the
/// plane x = z over the corner's triangle, where they take off `6 sqrt(3) - 4 / 3 - 8 pi / 3`: 11164.123908
/// is left.
///
/// The design opens as saved, then shows the rounds, the note naming the step that builds now, and Undo
/// shows it as saved.
#[test]
fn two_rounds_as_large_as_the_chamfer_they_meet_refused_by_0_69_0_build_when_opened() {
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().unwrap().len(), 1, "{m}");
        assert_eq!(m["bodies"][0]["closed"], true, "{m}");
        m["bodies"][0]["volume_mm3"].as_f64().unwrap()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rounds-at-chamfer-size-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - 11200.0).abs() < 1e-3, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "B");
    run(&mut s, "edit.redo", json!({}));
    let built = volume(&mut s);
    assert!((built - 11164.123908).abs() < 1e-3, "after Undo: {built}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "a feature still says it failed");
}
