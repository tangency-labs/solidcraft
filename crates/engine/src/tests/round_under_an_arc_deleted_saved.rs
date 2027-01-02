use super::*;

/// `round-under-an-arc-deleted-0.72.0.sc` (#38590), saved by the 0.72.0 release: a block
/// 80 x 20 x 50 with a pocket whose curved top came from a split by a longer sheet, the round of 5
/// between that top and the end wall taken off with Delete Face, and a box 6 x 6 x 9 made later.
/// 0.72.0 left an edge there with a tolerance over 1 mm: once a feature before it changed, the
/// block could not be measured any more. The design opens as saved, without a note, and measures
/// after the round's radius is changed too.
///
/// The pocket is 16 deep. Its section is the area under the arc (radius 130, axis through x = 40,
/// z = -92) from x = 4 to 76 above z = 4, with t = x - 40 the integral of sqrt(130^2 - t^2) from
/// -36 to 36, less 96 x 72.
#[test]
fn a_round_under_an_arc_deleted_in_0_72_0_measures_after_its_radius_is_changed() {
    let under_arc = 36.0 * (130.0_f64 * 130.0 - 36.0 * 36.0).sqrt() + 130.0 * 130.0 * cad_geom::det::asin(36.0 / 130.0);
    let want = 80.0 * 20.0 * 50.0 - 16.0 * (under_arc - 96.0 * 72.0) + 6.0 * 6.0 * 9.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-under-an-arc-deleted-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "opens as saved, without a note: {said}");
    assert!((volume(&mut opened) - want).abs() < 1e-3, "as saved: {} against {want}", volume(&mut opened));
    for radius in [1.0, 3.0] {
        run(&mut opened, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": radius}}));
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "radius {radius}: {:?}", opened.model.results);
        assert_eq!(opened.model.state().bodies.len(), 2, "radius {radius}");
        let got = volume(&mut opened);
        assert!((got - want).abs() < 1e-3, "radius {radius}: {got} against {want}");
    }
}
