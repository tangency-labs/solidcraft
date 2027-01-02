//! A Mutual Trim that extends a trimmed tube, saved by 0.74.0: made again on open, the same (#34042).
use super::*;

/// `mutual-trim-extends-tube-0.74.0.sc`, saved by the SolidCraft 0.74.0 release: a tube of radius 10,
/// 20 high, its seam at 0 degrees, trimmed to 30 to 200 degrees, then trimmed with an upright sheet at
/// 25 degrees (5 to 18 from the axis), both extended: the tube runs on to 25 degrees, 10 · 175° · 20 mm²,
/// and the sheet ends on it, (10 - 5) · 20 mm². 0.74.0 tagged the trim with split's number 265; the
/// straightest paths a moved edge is carried on by are read otherwise at a seam and at the lines
/// between a tube's quarters, so this build's is another and the trim is made again. It is the same
/// within the tolerance: the open says nothing and leaves nothing unsaved.
#[test]
fn a_trim_that_extends_a_tube_saved_by_0_74_0_is_made_again_the_same() {
    use solidcraft_kernel::result_versions::{Family, version};
    assert_ne!(version(Family::Split), 265, "0.74.0's split number: its saved trim is made again");
    let area = |s: &mut Session, name: &str| -> f64 {
        let m = run(s, "inspect.measure", json!({}));
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap();
        body["area_mm2"].as_f64().unwrap()
    };
    let tube = 200.0 * 175.0_f64.to_radians();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mutual-trim-extends-tube-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let check = |s: &mut Session, when: &str| {
        let (t, v) = (area(s, "T"), area(s, "V"));
        assert!(rel(t, tube) < 1e-7 && rel(v, 100.0) < 1e-7, "{when}: {t}, {v}");
    };
    check(&mut s, "as saved");
    // the trim is what waits, and what is built: its result is another one than the saved model's
    assert!(s.recheck.is_some(), "0.74.0's trim is made again beside the saved one");
    let body = |s: &Session, name: &str| s.model.state().body(name).unwrap().body.clone();
    let saved = ["T", "V"].map(|name| body(&s, name));
    let said = s.settle_recheck(true);
    assert!(s.recheck.is_none(), "taken");
    for (name, was) in ["T", "V"].iter().zip(&saved) {
        assert!(!body(&s, name).same_shape(was), "{name} is still the body read from the file");
    }
    assert!(said.is_empty() && !s.is_dirty(), "the same within the tolerance: {said:?}");
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    check(&mut s, "made again");
}
