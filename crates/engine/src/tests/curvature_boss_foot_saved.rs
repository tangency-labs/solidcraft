use super::*;

/// `curvature-round-at-boss-foot-0.69.0.sc`, saved by 0.69.0: a 50 x 50 x 10 plate with a round
/// boss of radius 10, its foot rounded 6 curvature-continuously, and the boss's top moved up by
/// 2. The section's equal-area thumbweight now takes its integral by Gauss-Legendre (the blend and
/// offset families' pending result versions, `*-gn-section-area-by-gauss.txt`), which moves the
/// round by rounding only. Opened, the part is shown as saved and rebuilt once as the same solid,
/// so nothing is said and nothing is unsaved, and the step after the round still finds its face.
#[test]
fn a_curvature_round_at_a_boss_foot_saved_by_0_69_0_reopens_as_the_same_solid() {
    let saved_volume = 32461.32747754777;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-round-at-boss-foot-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-7, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-7, "rebuilt: {}", volume(&mut opened));
    assert_eq!(run(&mut opened, "inspect.measure", json!({}))["bodies"][0]["faces"], 9);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
