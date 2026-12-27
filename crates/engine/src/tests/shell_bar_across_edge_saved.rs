use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// Opens `file`, which SolidCraft 0.73.0 saved with the volume `saved`: it is shown so, and the
/// recheck says that `body` came out differently. Undo shows the rebuild, which has to have no
/// failed step and the volume `right`.
#[track_caller]
fn opens_as_saved_and_rebuilds(file: &str, body: &str, saved: f64, right: f64) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    let got = volume(&mut s);
    assert!((got - saved).abs() < 1e-3, "{file} as saved: {got}, want {saved}; said: {said}");
    assert!(said.contains(&format!("{body} came out differently")), "{file}: {said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
    let got = volume(&mut s);
    assert!((got - right).abs() < 1e-3, "{file} rebuilt: {got}, want {right}");
}

/// #40560: a 40 mm block joined with a bar of radius 10 and length 60 that crosses its edge, the
/// bar's axis 6√2 off the edge, shelled by 2 mm and saved by SolidCraft 0.73.0, which left the bar
/// solid.
///
/// The block is 40³, the bar π·10²·60. They share a wedge that opens at 90 degrees from the edge:
/// `∫ 4 (v - a) √(100 - v²) dv` from `a = 6√2` to 10, 13.249221. The two hollows are the block less
/// its walls, 36³, and the bar less its walls, π·8²·56, and do not meet: the edge of the first is
/// 8√2 off the bar's axis. So 24920.838630 is left, and 11259.467 more with the bar's hollow
/// missing.
#[test]
fn a_shell_0_73_0_left_the_bar_solid_in_says_so_when_opened_and_rebuilds_hollow() {
    opens_as_saved_and_rebuilds("shell-bar-across-edge-0.73.0.sc", "P", 36_180.306_700, 24_920.838_630);
}

/// The same with an Offset Face after the Shell, which moves the wall of the block's hollow at
/// x = 38 in by 0.6 mm. In the rebuilt Shell, which has more faces, it has to find that wall again:
/// 36² · 0.6 = 777.6 more than above.
#[test]
fn an_offset_face_after_that_shell_finds_its_wall_in_the_rebuilt_one() {
    opens_as_saved_and_rebuilds("shell-bar-across-edge-then-offset-face-0.73.0.sc", "P", 36_957.906_700, 25_698.438_630);
}

/// #42125: a 60 × 40 × 20 mm block with a pocket 20 × 10 × 12 mm in its top, joined with a boss of
/// radius 2.5 from z = 19 to 23 that stands over the pocket's edge y = 25, its axis at y = 23,
/// shelled by 1.5 mm open at y = 0 and saved by SolidCraft 0.73.0, which left the boss solid.
///
/// The boss's own hollow is a cylinder of radius 1 from z = 20.5 to 21.5, π = 3.141593 mm³ (the rest
/// by hand in `check_boss_over_a_pocket`, solidcore-ops).
#[test]
fn a_shell_0_73_0_left_a_boss_over_a_pocket_solid_in_says_so_and_rebuilds_hollow() {
    opens_as_saved_and_rebuilds("shell-boss-over-pocket-edge-0.73.0.sc", "B", 11_959.017_934, 11_955.876_342);
}

/// The same with an Offset Face after the Shell, which moves the wall of the hollow at x = 1.5 in by
/// 0.6 mm. In the rebuilt Shell, which has more faces, it has to find that wall again: 38.5 · 17 · 0.6 =
/// 392.7 more than above.
#[test]
fn an_offset_face_after_the_shell_of_a_boss_over_a_pocket_finds_its_wall_again() {
    opens_as_saved_and_rebuilds("shell-boss-over-pocket-edge-then-offset-face-0.73.0.sc", "B", 12_351.717_934, 12_348.576_342);
}
