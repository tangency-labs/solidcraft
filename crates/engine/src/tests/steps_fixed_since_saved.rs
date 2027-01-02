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
#[test]
fn two_pipes_0_70_0_saved_parting_from_one_circle_far_out_open_the_same() {
    let mut s = opened("pipes-parting-from-a-circle-far-out-0.70.0.sc");
    let same = |(volume, faces): (f64, u64)| rel(volume, 14.565_061_292_665) < 1e-9 && faces == 4;
    let shown = measured(&mut s, "volume_mm3");
    assert!(same(shown), "shown as 0.70.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    let now = measured(&mut s, "volume_mm3");
    assert!(same(now), "the rebuild: {now:?}");
}

/// `notched-post-one-stretch-rounded-0.70.0.sc`, saved by SolidCraft 0.70.0: a post of radius 4, 12 high,
/// two notches 1.4 wide cutting its rim into two stretches, the short one rounded 0.3 and the top then
/// moved up by 1 (#38796). 0.70.0 rounded the long stretch too: 14 faces. Opened, it is shown and kept
/// as saved, and Undo shows the post with one round, 13 faces. Its volume is the
/// post's less the notches' and the round's, as `offset_over_features.rs` derives it.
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
    assert!(is(now, 631.418_593, 13), "the rebuild: {now:?}");
}

/// `square-side-past-its-corner-0.76.0.sc`, saved by SolidCraft 0.76.0, extrudes by 5 a square of
/// side 10 whose top side ends on its left side, 0.00003 short of the left side's end (#44850).
/// SolidCraft 0.76.0 joined the two ends and put the corner between them, at (0, 10.000015): the
/// design holds a block of (100 + 10 × 0.000015 / 2) × 5 = 500.000375 mm³. The corner now is
/// where the top side ends on the left one, and the block is the square's, 10 × 10 × 5 = 500 mm³.
/// That is within the saved block's tolerance of it: the design is first shown as saved, then the
/// rebuild takes its place and nothing is said. Extruded 6 deep, the block is 10 × 10 × 6 = 600 mm³.
#[test]
fn a_square_0_76_0_whose_side_runs_past_its_corner_is_rebuilt_as_the_square() {
    let mut s = opened("square-side-past-its-corner-0.76.0.sc");
    let is = |(volume, faces): (f64, u64), want: f64| rel(volume, want) < 1e-9 && faces == 6;
    let shown = measured(&mut s, "volume_mm3");
    assert!(is(shown, 500.000375), "shown as 0.76.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let now = measured(&mut s, "volume_mm3");
    assert!(is(now, 500.0), "the rebuild: {now:?}");
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "6"}}));
    let deeper = measured(&mut s, "volume_mm3");
    assert!(is(deeper, 600.0), "6 deep: {deeper:?}");
}

/// `floor-short-of-a-round-wall-0.79.0.sc`, saved by SolidCraft 0.79.0: a floor 50 wide and 8 deep and a
/// half-round wall of radius 20, 15 high, that stands on it, trimmed against each other with Extend and
/// Stitch (#37039). 0.79.0 left the floor 12 short of the wall in the middle: as drawn, cut by the wall,
/// it is 8 √336 + 400 asin(0.4). Opened, it is shown and kept as saved, and Undo shows the floor up to
/// the wall, the half disc of 200 π. The wall is 15 · 20 π either way.
#[test]
fn a_floor_0_79_0_left_short_of_the_wall_on_it_comes_to_it_when_the_step_runs_again() {
    let mut s = opened("floor-short-of-a-round-wall-0.79.0.sc");
    let wall = 300.0 * std::f64::consts::PI;
    let is = |(area, faces): (f64, u64), floor: f64| rel(area, floor + wall) < 1e-6 && faces == 2;
    let as_drawn = 8.0 * 336.0_f64.sqrt() + 400.0 * 0.4_f64.det_asin();
    let shown = measured(&mut s, "area_mm2");
    assert!(is(shown, as_drawn), "shown as 0.79.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Floor came out differently") && said.contains("Undo"), "{said}");
    let kept = measured(&mut s, "area_mm2");
    assert!(is(kept, as_drawn), "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    let now = measured(&mut s, "area_mm2");
    assert!(is(now, 200.0 * std::f64::consts::PI), "the rebuild: {now:?}");
}
