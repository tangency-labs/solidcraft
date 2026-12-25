use super::*;

/// #40529: `fold-patterned-after-align-0.72.0.sc`, saved by SolidCraft 0.72.0 (`solidcraft-cli run
/// --save`), is a 100 x 60 sheet folded up along x = 35, aligned 10 mm along X, and the fold then
/// patterned 20 mm along X. The copy belongs 20 mm from the fold as it is after the Align; 0.72.0 put
/// it 20 mm from where the fold was drawn, so the file keeps a part that starts 10 mm too early.
///
/// The design opens as saved, the note says Part came out differently, and Undo shows the copy where it
/// belongs: the start moves by the Align's 10 mm and the far end, which no fold touches, stays at 110.
#[test]
fn a_fold_copied_after_an_align_by_0_72_0_lands_on_the_aligned_sheet_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fold-patterned-after-align-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let along_x = |s: &Session| {
        let b = s.model.state().body("Part").unwrap().body.exact_bounds().unwrap();
        (b.min.x, b.max.x)
    };
    let saved = along_x(&s);
    assert!((saved.1 - 110.0).abs() < 1e-4, "shown as saved: {saved:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let built = along_x(&s);
    assert!((built.0 - saved.0 - 10.0).abs() < 1e-4 && (built.1 - 110.0).abs() < 1e-4, "after Undo: {built:?}, saved {saved:?}");
}
