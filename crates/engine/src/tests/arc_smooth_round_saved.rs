use super::*;

/// #42139: `arc-smooth-round-0.77.0.sc`, saved by the 0.77.0 release CLI. A half disc of radius 24 and
/// height 16 with a smooth round along the arc of its top, of radii 1.5, 4, 1.5, 4 and 1.5 at 0, 0.2,
/// 0.5, 0.8 and 1 of its length. 0.77.0 fitted the radius across those points and missed it between them.
///
/// Between two points the radius is the cubic with their radii and, at each, the slope between its
/// neighbours. The material kept is what the rolling balls cover: in the plane through the axis at each
/// angle, the furthest any ball of radius `r` centred `r` inside the wall and the top reaches. The
/// integral of that over the half turn gives the volume below. The design opens as saved, the rebuild
/// says that it came out differently, and Undo shows the rebuilt one.
#[test]
fn a_smooth_round_on_an_arc_0_77_0_saved_gets_its_radii() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/arc-smooth-round-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 14_337.156_365_6;
    measured(&mut s, saved, 1e-5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 14_340.209_2, 1e-3, "rebuilt");
}
