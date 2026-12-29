use super::*;

/// #43334: `trim-shallow-dip-keeps-strip-0.76.0.sc`, saved by the 0.76.0 release CLI. A sheet whose
/// cubic edge is `x = 100 - 100 t`, `y = 100 - 20 t² + 100 t³` is trimmed by the plane y = 99.95 and
/// keeps what lies below. 0.76.0 found only one of the two places where the edge crosses the plane,
/// so the strip beside the dip stayed on.
///
/// The sheet below the plane holds `200 * 99.95` less the dip, `100 ∫ (20 t² - 100 t³ - 0.05) dt`
/// between the crossings t = 0.0596968283 and t = 0.1854637680: 19,989.443856 mm². The design opens
/// as saved, the rebuild says that it came out differently, and Undo shows the rebuilt one.
#[test]
fn a_trim_0_76_0_saved_with_a_strip_left_on_rebuilds_without_it() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["area_mm2"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/trim-shallow-dip-keeps-strip-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 19_994.632_262;
    measured(&mut s, saved, 1e-5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 19_989.443_856_093, 1e-4, "rebuilt");
}
