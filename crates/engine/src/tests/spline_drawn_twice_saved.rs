use super::*;

/// #39699, drawing B: `extrude-spline-drawn-twice-0.70.0.sc`, saved by the 0.70.0 release CLI. A
/// rectangle of 1034.9 x 1021.374 mm with a spline drawn across it twice, at most 0.01 mm apart, all
/// of it extruded by 1 mm. 0.70.0 lost the area on one side of the splines, 0.76.0 refuses it.
///
/// The design opens as saved, the rebuild says that it came out differently, and Undo shows the
/// rebuilt one: the whole rectangle, 1,057,019.9526 mm³.
#[test]
fn a_rectangle_0_70_0_saved_without_one_side_of_its_splines_rebuilds_whole() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-spline-drawn-twice-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 378_777.178;
    measured(&mut s, saved, 1e-2, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-2, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 1_034.9 * 1_021.374, 1e-4, "rebuilt");
}
