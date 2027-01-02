use super::*;
use solidcraft_derive::json;

/// The feature `name`'s error, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// `delete-face-chamfered-hole-wall-refused-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --save`): a 40 x 30 x 20 plate (`Pad`), a hole of radius 10 through it at
/// (20, 15) (`Hole`), its top rim chamfered 1 (`Bevel`) and a Delete Face on the hole's wall
/// (`Delete`), which 0.69.0 refused ("to remove a tangent chain of rounds..."). Its model was
/// saved up to the chamfer: the plate less the hole and the chamfer's ring, the frustum from
/// radius 10 to 11 over 1 less the cylinder of radius 10 over 1, 24000 - 2000π - (331/3 - 100)π.
/// Opened, that is shown at once with the refusal on `Delete`. The rebuild beside the window runs
/// the chamfer's cone on to its apex now: the 45° cone from radius 11 at the top reaches its apex
/// 11 down, so the plate keeps a conical pit, 24000 - π · 11² · 11 / 3. It says so and shows that
/// plate; Undo shows the saved one (`Plate Saved Model`), and the
/// chamfered plate before the Delete Face is the one 0.69.0 saved.
#[test]
fn a_chamfered_holes_wall_delete_0_69_0_refused_runs_the_cone_to_its_apex_when_opened() {
    use std::f64::consts::PI;
    let chamfered = 24000.0 - 2000.0 * PI - (331.0 / 3.0 - 100.0) * PI;
    let pit = 24000.0 - PI * 121.0 * 11.0 / 3.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-chamfered-hole-wall-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert!(error_of(&s, "Delete").is_some_and(|e| e.contains("tangent chain")), "0.69.0 refused it: {:?}", error_of(&s, "Delete"));
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Plate");
    assert!(s.doc.find_feature("Plate Saved Model").is_some(), "{said}");
    assert_eq!(error_of(&s, "Delete"), None, "the Delete Face builds now");
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "Undo: as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(error_of(&s, "Delete"), None);
    assert!(rel(volume(&mut s), pit) < 1e-6, "the rebuild's pit: {} vs {pit}", volume(&mut s));
    run(&mut s, "timeline.roll_to", json!({"feature": "Bevel"}));
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "the chamfered plate is as saved: {}", volume(&mut s));
}

/// `delete-face-cone-past-floor-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): a 40 x 30 x 5 plate, a hole of radius 10 and 4 deep in its top, its rim chamfered 1,
/// and a Delete Face on the hole's wall and floor. 0.69.0 closed the chamfer's cone at its apex,
/// 6 below the plate, and saved that with no error: 6000 - π · 11² · 11 / 3 (#36310). Opened,
/// it is shown as saved; the rebuild trims the cone by the underside (radius 6 there, so
/// 6000 - 5π (11² + 11 · 6 + 6²) / 3), says the plate came out differently and keeps the saved
/// one, and Undo shows the right plate.
#[test]
fn a_blind_holes_cone_0_69_0_ran_through_the_underside_is_trimmed_when_opened() {
    use std::f64::consts::PI;
    let through = 6000.0 - PI * 1331.0 / 3.0;
    let trimmed = 6000.0 - 5.0 * PI * 223.0 / 3.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-cone-past-floor-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), through) < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), through) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), trimmed) < 1e-6, "the rebuild: {} vs {trimmed}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `delete-face-sloping-end-round-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --allow-errors --save`): a 100 x 80 x 10 plate (`Plate`), a block of 60 x 30 x 20 on it (`Block`),
/// its two 30 wide ends drafted about the plate's top to slope in by 15 over its height (`Slope`), its
/// whole foot rounded 5 (`Foot`) and a Delete Face on the round under the end at +x (`Unround`), which
/// 0.69.0 refused with "status 1001" (#38553). The block is the one of
/// `one_round_under_a_sloping_end_of_a_block_comes_off`, whose comment derives the volumes: 109687.5 -
/// 656.25π with the two long rounds alone, and 1925/3 - 656.25 atan(4/3) more for each end's round.
/// Opened, the four rounds are shown as saved with the refusal on `Unround`; the rebuild takes the one
/// round off and is shown, the note naming `Unround`, and Undo shows the part as saved.
#[test]
fn a_round_under_a_sloping_end_0_69_0_refused_to_delete_comes_off_when_opened() {
    let end = 1_925.0 / 3.0 - 656.25 * cad_geom::det::atan(4.0 / 3.0);
    let healed = 109_687.5 - 656.25 * std::f64::consts::PI + end;
    let rounded = healed + end;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-sloping-end-round-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(error_of(&s, "Unround").is_some_and(|e| e.contains("status 1001")), "0.69.0 refused it: {:?}", error_of(&s, "Unround"));
    assert!(rel(volume(&mut s), rounded) < 1e-8, "shown as 0.69.0 saved it: {} vs {rounded}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "P");
    assert!(rel(volume(&mut s), rounded) < 1e-8, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(error_of(&s, "Unround"), None);
    assert!(rel(volume(&mut s), healed) < 1e-8, "the rebuild: {} vs {healed}", volume(&mut s));
}

/// `delete-face-hole-into-the-boss-then-drilled-0.71.0.sc`, saved by SolidCraft 0.71.0
/// (`solidcraft-cli run --save`): a 100 x 100 x 8 plate, a boss of radius 16 and 4 high on it, a
/// hole of radius 2 from below that ends inside the boss, 2 over the plate's top, a Delete Face on
/// the boss's side and top, and a hole of radius 5 through the plate beside it. 0.71.0 closed the
/// top over the hole from below, whose wall and floor stand out of it, and saved that with no error:
/// 80000 - 40 pi, less 200 pi of the second hole (#39189). Opened, the plate is as it was saved.
/// The rebuild refuses the Delete Face and says why, and drills the plate with its boss: 80000 and
/// 1024 pi of the boss, less 40 pi and 200 pi.
#[test]
fn a_boss_deleted_over_a_hole_from_below_by_0_71_0_opens_as_saved_and_says_why_it_is_refused() {
    use std::f64::consts::PI;
    let saved = 80000.0 - 240.0 * PI;
    let bossed = 80000.0 + 1024.0 * PI - 240.0 * PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-hole-into-the-boss-then-drilled-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-6, "shown as 0.71.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(rel(volume(&mut s), saved) < 1e-6, "kept as saved: {} ({said})", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let refused: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(refused.iter().any(|e| e.contains("ends among the faces taken off")), "{refused:?}, said {said}");
    assert!(rel(volume(&mut s), bossed) < 1e-6, "the rebuild: {} vs {bossed}", volume(&mut s));
}

/// #38543: `delete-face-boss-round-a-hole-refused-0.70.0.sc`, saved by SolidCraft 0.70.0
/// (`solidcraft-cli run --allow-errors --save`): a 100 x 100 x 8 plate with a boss of radius 16 and
/// height 4 at (50, 50), a hole of radius 10 through both at (`X`, 50), and a Delete Face on the
/// boss's side and top. That built with the hole beside the boss, at X = 80. Then X was set to 50,
/// where the hole runs through the boss: 0.70.0 refused the Delete Face and saved the part with its
/// boss, 80000 + 4 · 256π - 12 · 100π. Opened, that is shown at once. The rebuild takes the boss off
/// and keeps the hole, 80000 - 800π, and says that the plate is shown as rebuilt. Undo shows it as it
/// was saved.
#[test]
fn a_boss_round_a_hole_0_70_0_would_not_delete_comes_off_when_opened() {
    use std::f64::consts::PI;
    let bossed = 80000.0 + 1024.0 * PI - 1200.0 * PI;
    let plain = 80000.0 - 800.0 * PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-boss-round-a-hole-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(s.model.results.iter().any(|r| r.error.is_some()), "0.70.0 refused the Delete Face");
    assert!(rel(volume(&mut s), bossed) < 1e-6, "shown as 0.70.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains(" failed when this design was saved") && said.contains("Plate is shown as rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), plain) < 1e-6, "the rebuild: {} vs {plain}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), bossed) < 1e-6, "as it was saved: {}", volume(&mut s));
}
