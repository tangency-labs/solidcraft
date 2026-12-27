use super::*;
use solidcraft_derive::json;

/// `file` of the fixtures, opened as a window opens it.
fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The `what` and the faces of the design's one body.
fn measured(s: &mut Session, what: &str) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0][what].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap())
}

/// `pipes-parting-from-a-circle-far-out-0.70.0.sc`, saved by SolidCraft 0.70.0: what a quarter bend
/// and a straight pipe of one radius have in common, both starting on the same circle, moved 1.4 m
/// from the origin (#38458). The curve they part along now ends otherwise on that circle, and only
/// the last digits of the body change: opened, it is as it was saved with nothing said, and so it
/// is when the steps run again.
///
/// Test change (r45, behaviour decision 97): the end of that curve has moved by more than the comparison allows. So the
/// saved body is kept and that is said, and Undo shows the rebuild. Both have the same volume.
#[test]
fn two_pipes_0_70_0_saved_parting_from_one_circle_far_out_open_the_same() {
    let mut s = opened("pipes-parting-from-a-circle-far-out-0.70.0.sc");
    let same = |(volume, faces): (f64, u64)| rel(volume, 14.565_061_292_665) < 1e-9 && faces == 4;
    let shown = measured(&mut s, "volume_mm3");
    assert!(same(shown), "shown as 0.70.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Bend came out differently") && said.contains("its edge through"), "{said}");
    let kept = measured(&mut s, "volume_mm3");
    assert!(same(kept), "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.compute_all", json!({}));
    let now = measured(&mut s, "volume_mm3");
    assert!(same(now), "the rebuild: {now:?}");
}

/// `notched-post-one-stretch-rounded-0.70.0.sc`, saved by SolidCraft 0.70.0: a post of radius 4, 12 high,
/// two notches 1.4 wide cutting its rim into two stretches, the short one rounded 0.3 and the top then
/// moved up by 1 (#38796). 0.70.0 rounded the long stretch too: 14 faces. Opened, it is shown and kept
/// as saved, and Undo shows the post with one round, 12 faces. Its volume is the
/// post's less the notches' and the round's, as `offset_over_features.rs` derives it.
///
/// Test change (scx's face count): the round one has 12 faces, by hand: the wall, the top and the
/// bottom, each notch's floor, back and two sides (it runs out through the top), and the one round.
/// solidcore's 13 has one of them in two pieces.
#[test]
fn a_notched_post_0_70_0_rounded_on_both_stretches_has_one_round_when_the_step_runs_again() {
    let mut s = opened("notched-post-one-stretch-rounded-0.70.0.sc");
    let is = |(volume, faces): (f64, u64), want: f64, count: u64| (volume - want).abs() < 1e-4 && faces == count;
    let saved = 631.087_813_090;
    let shown = measured(&mut s, "volume_mm3");
    assert!(is(shown, saved, 14), "shown as 0.70.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("Undo"), "{said}");
    let kept = measured(&mut s, "volume_mm3");
    assert!(is(kept, saved, 14), "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    let now = measured(&mut s, "volume_mm3");
    assert!(is(now, 631.418_593, 12), "the rebuild: {now:?}");
}
