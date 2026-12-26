use super::*;

/// #37903: `chamfer-foot-of-v-topped-wall-0.69.0.sc`, saved by SolidCraft 0.69.0: a 20 x 20 x 2
/// plate and on it a wall 4 thick and 20 long, its top dipping from 14 at its ends to 8 in the
/// middle and its sides leaning out by 0.0001 up to there, with a 7 mm chamfer along its foot.
/// The plate is 800 and the wall above it 4 (20 x 8 + 20 x 6 / 2) = 880, and the lean adds
/// 0.0036 at most. The chamfer adds 7 x 7 / 2 x 20 = 490, and at most 0.0049 for the lean.
/// 0.69.0 cut from the chamfer what stands past the plane of each slope of the top beside the
/// other: 7 - (8 - 0.6 y) high at a distance y from the middle, from y = 5 / 3 to 10, a corner
/// 5 x 5 x 8.3333 / 6 = 34.7222 at each end. It opens as saved and says so; Undo takes the
/// whole chamfer.
#[test]
fn a_chamfer_at_the_foot_of_a_v_topped_wall_saved_by_0_69_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-foot-of-v-topped-wall-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let whole = 800.0 + 880.0 + 490.0;
    let saved = whole - 2.0 * (5.0 * 5.0 * 25.0 / 3.0 / 6.0);
    assert!((volume(&mut s) - saved).abs() < 0.01, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 0.01, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - whole).abs() < 0.01, "rebuilt: {}", volume(&mut s));
}
