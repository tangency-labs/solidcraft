use super::*;

/// #40382: `join-on-a-creased-bulge-0.72.0.sc`, saved by the 0.72.0 release CLI: the lens of
/// `a_tool_that_meets_only_a_faces_bulge_is_not_passed_over` with the box joined that meets only its
/// bulge. 0.72.0 passed the face over and kept both bodies whole in one, 42.437828 + 8.8 mm³, the
/// common 0.681747 counted twice. It opens as saved and says that it came out differently; Undo
/// shows the join, 50.556081 mm³.
#[test]
fn a_join_on_a_bulge_saved_by_0_72_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-on-a-creased-bulge-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - 51.237828).abs() < 1e-5, "shown as 0.72.0 saved it: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    // (the bound is worked out at that test)
    assert!((rebuilt - 50.556081).abs() < 2e-4, "rebuilt: {rebuilt}");
}
