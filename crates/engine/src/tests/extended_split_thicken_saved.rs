use super::*;

/// #35387: `extended-split-thicken-0.69.0.sc`, saved by SolidCraft 0.69.0, is a quarter cylinder sheet
/// `QC` (radius 10, 20 high) extended 5 in Tangent mode at its straight side (0, 10), split along that
/// old edge and thickened 1. The design was built 15 long and then set to 5, where 0.69.0 refused
/// Thicken ("a surface its analytic form does not match") and could not measure the sheet either.
///
/// It opens with that error, and the rebuild beside the window builds it. By hand: the sheet is
/// 5π · 20 + 5 · 20 = 100π + 100 mm², and the solid 1 outside it 20 · (π / 4)(11² − 10²) + 100 =
/// 105π + 100 mm³.
#[test]
fn an_extended_split_sheet_0_69_0_refused_to_thicken_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extended-split-thicken-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    let saved = errors(&s);
    assert!(saved.len() == 1 && saved[0].contains("analytic form"), "refused by 0.69.0: {saved:?}");

    let said = s.settle_recheck(true).join(" ");
    assert_eq!(errors(&s), Vec::<String>::new(), "built by this one: {said}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let pi = std::f64::consts::PI;
    let solids: Vec<f64> = bodies.iter().filter_map(|b| b["volume_mm3"].as_f64()).collect();
    assert!(solids.len() == 1 && rel(solids[0], 105.0 * pi + 100.0) < 1e-7, "one solid: {said} {m}");
    let sheet = bodies.iter().find(|b| b["name"] == "QC").and_then(|b| b["area_mm2"].as_f64());
    assert!(sheet.is_some_and(|a| rel(a, 100.0 * pi + 100.0) < 1e-7), "the sheet: {said} {m}");
}
