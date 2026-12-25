use super::*;

/// `g2-setback-corner-0.69.0.sc`, saved by 0.69.0: a 20 mm cube with three edges at one corner
/// rounded 4, the corner filled with the curvature-continuous patch set back 7, and a flat side
/// moved out by 2. The patch's energy columns now come from the nets' linear map (the blend
/// family's pending result version, `blend-setback-g2-fill-energy-columns.txt`), which moves it
/// by rounding only. Opened, the block is shown as saved and rebuilt once as the same solid, so
/// nothing is said and nothing is unsaved, and the step after the round still finds its face.
#[test]
fn a_g2_setback_corner_saved_by_0_69_0_reopens_as_the_same_solid() {
    let saved_volume = 8593.605639569096;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/g2-setback-corner-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-7, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-7, "rebuilt: {}", volume(&mut opened));
    assert_eq!(run(&mut opened, "inspect.measure", json!({}))["bodies"][0]["faces"], 10);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
