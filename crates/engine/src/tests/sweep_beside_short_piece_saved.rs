use super::*;

/// #42999: `sweep-notch-beside-short-piece-0.76.0.sc`, saved by the 0.76.0 release CLI. A profile of
/// 20 x 10 mm swept along (0, 0), (40, 0), (40, 5), (70, 35). On the inner side of the first turn the
/// 5 mm piece has no length left, and 0.76.0 cut a notch there.
///
/// Without it the area seen from above is `s²/2 + (L - s + √2 (s + t)) w - (√2 - 1) w²` for L = 40,
/// s = 5, t = 30, w = 20, which is `12.5 + 1100 + 300 √2`. The design opens as saved, the rebuild
/// says that it came out differently, and Undo shows the rebuilt one.
#[test]
fn a_sweep_0_76_0_saved_with_a_notch_rebuilds_without_it() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-notch-beside-short-piece-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 15_254.888_155;
    measured(&mut s, saved, 1e-5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 10.0 * (12.5 + 1100.0 + 300.0 * std::f64::consts::SQRT_2), 1e-5, "rebuilt");
}
