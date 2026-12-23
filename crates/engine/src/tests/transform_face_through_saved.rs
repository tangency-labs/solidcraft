use super::*;
use solidcraft_derive::json;

/// `transform-face-floor-past-underside-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli
/// run --save`): a 60 x 50 x 20 block, a 14 x 10 pocket in it with its floor at z 5, and a
/// Transform Face that moves the floor 5.5 down, through the underside. 0.69.0 left the pocket
/// hanging below the block and saved that with no error: 60000 - 14 x 10 x 20.5 = 57130 (#36367).
/// Opened, it is shown as saved; the rebuild makes the through hole, 60000 - 14 x 10 x 20 = 57200,
/// says the block came out differently and keeps the saved one, and Undo shows the through hole.
#[test]
fn a_pocket_floor_0_69_0_moved_through_the_underside_is_a_through_hole_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-floor-past-underside-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 57130.0) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), 57130.0) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), 57200.0) < 1e-9, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Offset Face on a pocket's floor that breaks through into a pocket below, on a body with a
/// separate cube beside the block (#37077): the cube stays wherever it stands. The block is
/// 60 x 50 x 20 less the 10 x 10 pocket down to z 2 and the 8 x 6 x 3 one from below, which
/// overlap in 4 x 3 x 1; the cube is 5 a side: 60000 - 1800 - 144 + 12 + 125 = 58193. Where the
/// two pockets' overlap closed inside the merge, the block's material was taken for the outside,
/// and the cube at x 80, which no ray from it finds the block from, went with it.
#[test]
fn a_pocket_floor_that_breaks_through_keeps_a_separate_piece() {
    for at in [-20.0, 80.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 50, "height": 20, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [16, 15, 8], "length": 10, "width": 10, "height": 30, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.box", json!({"corner": [22, 12, -1], "length": 8, "width": 6, "height": 4, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.box", json!({"corner": [at, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "join", "targets": ["P"]}));
        assert!(rel(volume(&mut s), 58781.0) < 1e-9, "before, cube at {at}: {}", volume(&mut s));
        run(&mut s, "solid.offset_face", json!({"faces": [[18, 22, 8]], "distance": -6, "body": "P"}));
        assert!(rel(volume(&mut s), 58193.0) < 1e-9, "cube at {at}: {}", volume(&mut s));
    }
}

/// `offset-face-loses-a-piece-0.69.0.sc`, saved by SolidCraft 0.69.0: the part of
/// [`a_pocket_floor_that_breaks_through_keeps_a_separate_piece`] with its cube at x 80, which
/// 0.69.0 lost, 58193 - 125 = 58068. It opens as saved, the rebuild says it came out
/// differently, and Undo shows the part with its cube.
#[test]
fn a_piece_0_69_0_lost_beside_a_moved_floor_is_back_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-loses-a-piece-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 58068.0) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), 58068.0) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), 58193.0) < 1e-9, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `transform-face-hollow-left-0.69.0.sc`, saved by SolidCraft 0.69.0: the block with a pocket, a
/// bore through the pocket's floor and a ball-shaped hollow of radius 0.45 under it, and a
/// Transform Face that turns the floor and moves it past the hollow. 0.69.0 lost the block and
/// saved the hollow, filled, as the part: 4/3 pi 0.45^3 (#36753). Opened, it is shown as saved;
/// the rebuild refuses the step, says the block came out differently and keeps the saved one, and
/// Undo shows the block as it was before the step: 60000 less the pocket, 13.86 x 11.39 x 15.64,
/// the ball, and the bore (radius 0.91 over 50) outside the pocket. Over the pocket's 11.39 the
/// bore has only the part of its circle that is below z 4.36 or past the wall at x 30.3: the
/// circle less the piece above 0.33 and before 0.51 of its centre, 0.62701432155.
#[test]
fn a_block_0_69_0_lost_to_its_hollow_is_back_when_the_step_runs_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-hollow-left-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let ball = 4.0 / 3.0 * std::f64::consts::PI * 0.45 * 0.45 * 0.45;
    assert!(rel(volume(&mut s), ball) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), ball) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let bore = std::f64::consts::PI * 0.91 * 0.91 * 50.0 - 0.627_014_321_55 * 11.39;
    let block = 60000.0 - 13.86 * 11.39 * 15.64 - bore - ball;
    assert!(rel(volume(&mut s), block) < 1e-9, "the block: {} not {block}", volume(&mut s));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains("not a manifold solid")), "{refused:?}");
}
