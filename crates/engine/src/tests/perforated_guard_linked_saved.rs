use super::*;

/// #42640: `perforated-guard-assembly-0.74.0.sc`, saved by SolidCraft 0.74.0, links
/// `perforated-guard-0.74.0.sc` beside it, an 80 x 60 x 2 steel sheet with 42 holes of diameter 4
/// that its solid leaves out (`sheet.perforate`, pitch 10, staggered). 0.74.0 weighed the linked
/// sheet as a plate without the holes: 9600 mm³, 75.36 g at 7.85 g/cm³.
///
/// The assembly opens as it was saved, weighing that, with nothing to save. Update Links takes the
/// holes from the linked design, 42 of π 2² 2 = 8π mm³: 9600 − 336π mm³ (67.074 g), as one undo step.
#[test]
fn a_perforated_sheet_linked_by_0_74_0_weighs_its_holes_after_update_links() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    let dir = std::env::temp_dir().join(format!("solidcraft-perforated-guard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["perforated-guard-0.74.0.sc", "perforated-guard-assembly-0.74.0.sc"] {
        std::fs::copy(fixtures.join(name), dir.join(name)).unwrap();
    }
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": dir.join("perforated-guard-assembly-0.74.0.sc")}));
    let sheet = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let b = &m["bodies"][0];
        assert_eq!(b["name"], "Sheet", "{m}");
        (b["volume_mm3"].as_f64().unwrap(), b["mass_g"].as_f64().unwrap())
    };
    let (volume, grams) = sheet(&mut s);
    assert!(rel(volume, 9600.0) < 1e-9 && rel(grams, 75.36) < 1e-9, "as saved: {volume} mm³, {grams} g");
    assert!(!s.is_dirty(), "opening changes nothing");

    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    let perforated = 9600.0 - 336.0 * PI;
    let (volume, grams) = sheet(&mut s);
    assert!(rel(volume, perforated) < 1e-9 && rel(grams, 7.85e-3 * perforated) < 1e-9, "updated: {volume} mm³, {grams} g");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(sheet(&mut s).0, 9600.0) < 1e-9, "one undo step");
    let _ = std::fs::remove_dir_all(dir);
}
