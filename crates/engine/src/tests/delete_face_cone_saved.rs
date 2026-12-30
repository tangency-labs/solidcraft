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
/// 11 down, so the plate keeps a conical pit, 24000 - π · 11² · 11 / 3. It says the plate came out
/// differently and keeps the saved one (`Plate Saved Model`); Undo shows the rebuild, and the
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
    assert!(said.contains("Plate came out differently"), "{said}");
    assert!(s.doc.find_feature("Plate Saved Model").is_some(), "{said}");
    assert_eq!(error_of(&s, "Delete"), None, "the Delete Face builds now");
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error_of(&s, "Delete"), None);
    assert!(rel(volume(&mut s), pit) < 1e-6, "the rebuild's pit: {} vs {pit}", volume(&mut s));
    run(&mut s, "timeline.roll_to", json!({"feature": "Bevel"}));
    assert!(rel(volume(&mut s), chamfered) < 1e-6, "the chamfered plate is as saved: {}", volume(&mut s));
}

/// `delete-face-filled-over-a-chamfer-0.76.0-scx.sc`, saved by a build on scx 0.4.0 before decision 245
/// (`solidcraft-cli run --save`): the 40 x 30 x 20 plate with a hole of radius 10, its top rim
/// chamfered 1, a Delete Face on the hole's wall alone, and a block 10 x 10 x 5 beside it. That
/// version took the chamfer along unasked and filled the hole: 24000. Now the chamfer is never taken
/// along (decision 245). Opened, the plate stays as it was saved, a message says so, and it stays
/// through an edit of the block. The rebuild is never the filled plate: either the step is refused and
/// names the chamfer's cone, which leaves the chamfered plate, or, where scx carries the cone on to its
/// tip (PF11984), it is the plate with a pit 11 deep, 24000 - 1331 pi / 3.
#[test]
fn a_hole_filled_over_its_chamfer_stays_as_saved_and_is_never_filled_again() {
    use std::f64::consts::PI;
    let chamfered = 24000.0 - 2000.0 * PI - (331.0 / 3.0 - 100.0) * PI;
    let of = |s: &mut Session, name: &str| {
        let all = run(s, "inspect.measure", json!({}));
        let found: Vec<f64> =
            all["bodies"].as_array().unwrap().iter().filter(|b| b["name"] == name).filter_map(|b| b["volume_mm3"].as_f64()).collect();
        assert_eq!(found.len(), 1, "one {name}: {all}");
        found[0]
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-filled-over-a-chamfer-0.76.0-scx.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(of(&mut s, "Plate"), 24000.0) < 1e-6, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    // A step whose work the kept plate still has is said so.
    let refused = said.contains("DeleteFace1 can't be rebuilt in this version");
    if refused {
        assert!(said.contains("the conical face at") && said.contains("Select it too if it should go"), "{said}");
    } else {
        assert!(said.contains("Plate came out differently"), "{said}");
    }
    assert!(rel(of(&mut s, "Plate"), 24000.0) < 1e-6, "kept as saved");
    let block = json!({"corner": [60, 0, 0], "length": 10, "width": 10, "height": 8, "body_name": "Block"});
    run(&mut s, "timeline.redefine", json!({"feature": 5, "command": "solid.box", "params": block}));
    assert!(rel(of(&mut s, "Block"), 800.0) < 1e-6, "the block follows its edit");
    assert!(rel(of(&mut s, "Plate"), 24000.0) < 1e-6, "kept through an edit elsewhere");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let error = error_of(&s, "DeleteFace1");
    assert_eq!(error.as_ref().is_some_and(|e| e.contains("the conical face at")), refused, "{error:?}");
    let want = if refused { chamfered } else { 24000.0 - 1331.0 * PI / 3.0 };
    let got = of(&mut s, "Plate");
    assert!(rel(got, want) < 1e-6, "the rebuild, refused {refused}: {got} against {want}");
}

/// The same file with each step's result numbers set to this build's opens as one this build saved: no step
/// is made again. A rebuild would not give the filled plate, so the plate would come out differently and be
/// said; nothing is said, and no body is kept beside the timeline.
#[test]
fn a_design_with_this_builds_numbers_opens_without_a_rebuild() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-filled-over-a-chamfer-0.76.0-scx.sc");
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": crate::tests::retagged(&path, dir.path())}));
    assert_eq!(s.model.last_recomputed, 0, "opening evaluated features again");
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    assert!(s.doc.find_feature("Plate Saved Model").is_none());
    assert_eq!(error_of(&s, "DeleteFace1"), None);
    let all = run(&mut s, "inspect.measure", json!({}));
    let plate = all["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Plate").and_then(|b| b["volume_mm3"].as_f64()).unwrap();
    assert!(rel(plate, 24000.0) < 1e-6, "as saved: {plate}");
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

/// `delete-face-sloping-end-round-refused-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --allow-errors --save`): a 100 x 80 x 10 plate (`Plate`), a block of
/// 60 x 30 x 20 on it (`Block`), its two 30 wide ends drafted about the plate's top to slope in
/// by 15 over its height (`Slope`), its whole foot rounded 5 (`Foot`) and a Delete Face on the
/// round under the end at +x (`Unround`), which 0.69.0 refused with "status 1001" (#38553).
/// The block is the one of `one_round_under_a_sloping_end_of_a_block_comes_off`, whose comment
/// derives the volumes: 109687.5 - 656.25π with the two long rounds alone, and
/// 1925/3 - 656.25 atan(4/3) more for each end's round. Opened, the four rounds are shown as
/// saved with the refusal on `Unround`; the rebuild takes the one round off, says the part came
/// out differently and keeps the saved one, and Undo shows the rebuild.
#[test]
fn a_round_under_a_sloping_end_0_69_0_refused_to_delete_comes_off_when_opened() {
    let end = 1_925.0 / 3.0 - 656.25 * solidcraft_math::det::atan(4.0 / 3.0);
    let healed = 109_687.5 - 656.25 * std::f64::consts::PI + end;
    let rounded = healed + end;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-sloping-end-round-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(error_of(&s, "Unround").is_some_and(|e| e.contains("status 1001")), "0.69.0 refused it: {:?}", error_of(&s, "Unround"));
    assert!(rel(volume(&mut s), rounded) < 1e-8, "shown as 0.69.0 saved it: {} vs {rounded}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!(rel(volume(&mut s), rounded) < 1e-8, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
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
///
/// Test change: main's looks for its kernel's reason, that the hole ends among the faces taken off. scx's
/// is that the plate's top, carried on under the boss, would run through the hole; the refusal is the same.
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
    assert!(refused.iter().any(|e| e.contains("would run its neighbouring faces through the rest of the part")), "{refused:?}, said {said}");
    assert!(rel(volume(&mut s), bossed) < 1e-6, "the rebuild: {} vs {bossed}", volume(&mut s));
}
