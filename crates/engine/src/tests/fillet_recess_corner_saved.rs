use super::*;

/// #42385: `recess-corner-0.77.0.sc`, saved by the 0.77.0 release CLI. A plate of 40 x 40 x 4 with a recess of
/// 30 x 30 x 3 that is open on two sides, and one Fillet of 3 mm, set to reduce its radius to fit, on the
/// recess's two rims and the upright edge between them. 0.77.0 took 2.999 mm. The search for a radius that
/// fits goes on as it did, so the design is shown, checked, and worked out again with that same shape.
///
/// By hand, at `r` = 2.999: 6,400 - 2,700 = 3,700 mm^3. The upright edge gains `(1 - pi/4) r^2 3`, the rims
/// lose `(1 - pi/4) r^2` along `2 (30 - r)`, and the round between them takes
/// `(pi/2) r^3 (3/2 - pi/2 + 1/3)` (Pappus): 3,590.436 mm^3 stay.
#[test]
fn a_fillet_0_77_0_reduced_to_fit_a_recess_corner_keeps_its_shape() {
    let measured = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - 3_590.436_096).abs() < 1e-5, "{when}: {found}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/recess-corner-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    measured(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, "worked out again");
}
