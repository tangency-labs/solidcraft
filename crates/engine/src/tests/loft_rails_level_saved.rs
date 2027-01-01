use super::*;

/// #42907: `loft-rails-level-0.76.0.sc`, saved by the 0.76.0 release CLI. Squares of 200 and 120 mm,
/// 400 mm apart, sized along two straight rails that come level partway up. One rail keeps the left
/// side in its plane, and 0.76.0 sized the sections across it by a distance that passes through zero.
///
/// Turned as a whole, each section has the area `4 |r|² / (X² + Y²)`, for the distance `r` between
/// the rails and `(X, Y)` between the guided points on a square of half width 1. Its integral over
/// the height, derived in solidcore's `tests/loft_rails.rs`, is the volume below; the skin runs
/// through sections in between, hence the tolerance. The design opens as saved, the rebuild says
/// that it came out differently, and Undo shows the rebuilt one.
#[test]
fn a_loft_0_76_0_saved_too_large_rebuilds_inside_its_box() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-rails-level-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 31_873_379.324_5;
    measured(&mut s, saved, 0.1, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 0.1, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 6_783_413.5, 400.0, "rebuilt");
}
