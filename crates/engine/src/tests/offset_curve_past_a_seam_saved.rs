//! An Offset Curve on a cylinder that ends just past its seam, saved by 0.74.0 on the seam (#34042).
use super::*;

/// `offset-curve-past-a-seam-0.74.0.sc`, saved by the SolidCraft 0.74.0 release: a cylinder of radius 10,
/// its seam at 0 degrees, and an Offset Curve 2.61807 mm along it from its ruling at 15 degrees, within
/// 1e-6 mm. The seam is 10 · 15° = 2.617994 mm away, so the offset is the ruling 7.61e-5 mm past it;
/// 0.74.0 left it on the seam. It tagged the sketch with number 47, which this build's is not: the
/// curve is made again on open, where it belongs. (Only bodies are compared, so nothing is said.)
#[test]
fn an_offset_curve_past_a_seam_saved_by_0_74_0_is_made_again_where_it_belongs() {
    use solidcraft_kernel::result_versions::{Family, version};
    assert_ne!(version(Family::Sketch), 47, "0.74.0's sketch number: its saved curve is made again");
    let past = 2.61807 - 10.0 * 15.0_f64.to_radians();
    let across = |s: &Session| -> Vec<f64> {
        let id = s.doc.find_feature("Off").unwrap().id;
        let state = s.model.state();
        let wire = &state.sketch(id).unwrap().sketch.wires[0];
        assert!(wire.pts.len() > 1 && wire.pts.iter().all(|p| p.x > 9.999), "{:?}", wire.pts);
        wire.pts.iter().map(|p| p.y).collect()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-past-a-seam-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(across(&s).iter().all(|y| y.abs() < 1e-9), "as saved, on the seam: {:?}", across(&s));
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    // (the arc past the seam is its own height, to 1e-15)
    assert!(across(&s).iter().all(|y| (y + past).abs() < 1e-6), "made again, {past} past it: {:?}", across(&s));
}
