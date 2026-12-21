use super::*;

/// The blend sheet `Body3`'s area and the least and greatest `x` of its box.
fn blend(s: &mut Session) -> (f64, f64, f64) {
    let m = run(s, "inspect.measure", json!({"bodies": ["Body3"]}));
    let b = &m["bodies"][0];
    let x = |end: &str| b["bbox"][end][0].as_f64().unwrap();
    (b["area_mm2"].as_f64().unwrap(), x("min"), x("max"))
}

/// `surface-blend-over-the-sheet-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): a flat sheet `[0, 20]²` at z = 0 (`Body1`), another `[-15, 5] x [0, 20]` at z = 10
/// (`Body2`), and a Surface Blend with no `align` from the first's x = 20 edge to the second's
/// x = 5 edge (`Blend`, `Body3`). 0.69.0 left the first sheet along the direction from its chain's
/// middle to the other's, (-15, 0, 10), which projects to -x: back over the sheet, so its blend
/// stays within x 5 to 20 (362.6088 mm²).
///
/// The blend now leaves each sheet outward across its edge, the first along +x, so it reaches past
/// x = 20. A surface blend saves no result family, so the unaligned blend's salt
/// (`surface_blend_outward_salt`) rebuilds it once on open: the open shows it as saved, says it came
/// out differently and keeps the saved one; Undo shows the outward blend.
#[test]
fn an_unaligned_surface_blend_0_69_0_saved_rebuilds_outward_and_says_so() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-blend-over-the-sheet-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    let saved = blend(&mut s);
    assert!((saved.0 - 362.6088091630182).abs() < 1e-6 && saved.1 > 5.0 - 1e-6 && saved.2 < 20.0 + 1e-6, "as 0.69.0 saved it: {saved:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = blend(&mut s);
    assert!(rebuilt.2 > 20.0 + 0.1 && rebuilt.1 > 5.0 - 1e-6, "outward from both sheets: {rebuilt:?} ({saved:?} saved; said {said})");
}
