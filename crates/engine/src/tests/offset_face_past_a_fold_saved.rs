use super::*;
use solidcraft_derive::json;

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `wall-past-a-fold-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): a block
/// between z = 60 and a floor that folds along a line through (20, 0), its wall from (20, 0) to
/// (30, -25) moved 3 mm in, past the end of the fold. Then five flat holes of 2 by 3 deep, in the
/// moved wall, the wall beside it, both halves of the floor and the top. The corner was closed on
/// the wrong half of the fold, 0.791 too small (#42393).
///
/// By hand, the block over the plan with the wall moved: 93519.834334 moved 3 in and 94119.236627
/// moved 2.5 in, less 5 x 3 pi for the holes. All of them are where they were.
#[test]
fn a_wall_moved_past_a_fold_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/wall-past-a-fold-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-5;
    let holes = 15.0 * std::f64::consts::PI;
    let saved = volume(&mut s);
    assert!(near(saved, 93_471.919_359), "shown as 0.69.0 saved it at first: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(near(kept, saved), "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!(near(rebuilt, 93_519.834_334 - holes), "rebuilt: {rebuilt}");
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": "-2.5"}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let edited = volume(&mut s);
    assert!(near(edited, 94_119.236_627 - holes), "moved 2.5 in: {edited}");
}

/// `wall-into-its-rib-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`): a block 30
/// high with a slanted side, x = 20 + y / 2, and a rib over x from 16 to 19, 5 long and 4 high, on its
/// front wall. That wall is moved 4 mm out, so that its corner slides into the rib. Then two flat holes
/// of 2 by 3 deep, in the moved wall and in the top. The block was 4 too small (#42393).
///
/// By hand, moved 4 out: a section of 1276 and 4 x 4 of the rib outside it, 38296. Moved 3 out: a
/// section of 1257.75 and 6.25 x 4 of the rib, 37757.5. Less 2 x 3 pi for the holes.
#[test]
fn a_wall_moved_into_its_own_rib_by_0_75_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/wall-into-its-rib-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-5;
    let holes = 6.0 * std::f64::consts::PI;
    let saved = volume(&mut s);
    assert!(near(saved, 38_292.0 - holes), "shown as 0.75.0 saved it at first: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(near(kept, saved), "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!(near(rebuilt, 38_296.0 - holes), "rebuilt: {rebuilt}");
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": "3"}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let edited = volume(&mut s);
    assert!(near(edited, 37_757.5 - holes), "moved 3 out: {edited}");
}

/// `right-wall-with-a-hole-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run --save`): a wall 60
/// long and 60 high beside a top that folds at its corner, moved 2 mm out, which comes out right there.
/// Then a hole of 1 by 2 deep in the top, right beside the fold. That hole stays when the move is
/// edited: the moved body keeps the names of its faces (#42393).
///
/// By hand, moved 1.8 out: 0.2 x 60 x 60 less.
#[test]
fn a_hole_beside_a_wall_that_0_76_0_moved_right_stays_when_the_move_is_edited() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/right-wall-with-a-hole-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": "1.8"}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let edited = volume(&mut s);
    assert!((saved - edited - 720.0).abs() < 1e-5, "moved 1.8 out: {edited}, saved {saved}");
}

/// `fillet-on-a-wrong-corner-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run --save`): a wall
/// moved 1.5 mm in past the end of a fold in the top, closed on the wrong half there, and a fillet of
/// 0.3 on its top edge. The right corner has other edges there (#42393).
///
/// The design opens as it was saved. The fillet is not put on another edge: once the move is edited it
/// says that it needs its edge picked again.
#[test]
fn a_fillet_on_a_corner_that_0_76_0_closed_wrong_opens_as_saved_and_asks_for_its_edge_when_edited() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-on-a-wrong-corner-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-5;
    let saved = volume(&mut s);
    assert!(near(saved, 88_482.309_992), "shown as 0.76.0 saved it: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Fillet1 can't be rebuilt in this version"), "{said}");
    let kept = volume(&mut s);
    assert!(near(kept, saved), "kept as saved: {kept}");
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": "-1.4"}}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect();
    assert!(errors.len() == 1 && errors[0].contains("Fillet1") && errors[0].contains("reselect it"), "{errors:?}");
}
