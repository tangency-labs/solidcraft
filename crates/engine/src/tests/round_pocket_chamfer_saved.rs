use super::*;

/// #44916: a pocket 17 long whose two long sides are arcs of radius 5 about (±20, 9), under a block's top
/// at 12 and down to 7, its end's top edge chamfered by 1.5, as 0.77.0 saved it: the chamfer had turned
/// both round sides into spline faces. The shape is the same, so the open says nothing and leaves
/// nothing unsaved, and the rebuild shows both sides as the cylinders they are.
///
/// By hand, with `F` the integral of `sqrt(25 - x^2)` and `x` the height over the arcs' centers:
/// the pocket's section is `200 - 2 (F(3) - F(-2))` = 152.459400, and the chamfer, `x - 1.5` deep
/// from 1.5 up to 3, takes 35.299778.
#[test]
fn round_sides_beside_a_chamfer_saved_as_splines_by_0_77_0_are_cylinders_again() {
    let kinds = |s: &mut Session| {
        ["plane", "cylinder", "spline"]
            .map(|kind| run(s, "model.select", json!({"kind": "face", "type": kind}))["matches"].as_array().map_or(0, Vec::len))
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-pocket-chamfer-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(kinds(&mut s), [9, 0, 2], "as saved");
    let want = 17_340.890_426;
    assert!((volume(&mut s) - want).abs() < 1e-3, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same shape: {said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(kinds(&mut s), [9, 2, 0], "rebuilt");
    assert!((volume(&mut s) - want).abs() < 1e-3, "rebuilt: {}", volume(&mut s));
}
