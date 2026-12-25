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

/// `transform-face-nested-piece-lost-0.69.0.sc`, saved by SolidCraft 0.69.0: the block of
/// [`a_block_0_69_0_lost_to_its_hollow_is_back_when_the_step_runs_again`], with no ball, inside the
/// closed hollow (80 x 70 x 40) of a 120 x 110 x 80 box, joined to it, and a Transform Face that
/// turns the pocket's floor 3 degrees and moves it 1 down. 0.69.0 lost the block and saved the box
/// with its hollow filled, 1 056 000 (#37118). Opened, it is shown as saved; the rebuild refuses
/// the step and keeps the saved body, and Undo shows the box and the block as before the step.
#[test]
fn a_block_0_69_0_lost_inside_another_pieces_hollow_is_back_when_the_step_runs_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-nested-piece-lost-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let filled = 120.0 * 110.0 * 80.0;
    assert!(rel(volume(&mut s), filled) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), filled) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let bore = std::f64::consts::PI * 0.91 * 0.91 * 50.0 - 0.627_014_321_55 * 11.39;
    let whole = filled - 80.0 * 70.0 * 40.0 + 60000.0 - 13.86 * 11.39 * 15.64 - bore;
    assert!(rel(volume(&mut s), whole) < 1e-9, "the box and the block: {} not {whole}", volume(&mut s));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains("transform face: the face can't be moved by this amount")), "{refused:?}");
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

/// Shell 1 mm, open at the top, of a block with a pocket from above and one from below whose walls
/// meet inside it, and a separate 6 mm cube (#37077): the block was left solid. The block's
/// inside, 58 x 48 x 19, loses each pocket grown by the wall (`above` and `below`, which share
/// `both`), and the cube is hollowed to 4 a side.
#[test]
fn a_shell_beside_a_separate_piece_hollows_the_block_too() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 50, "height": 20, "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [20, 70, 0], "length": 6, "width": 6, "height": 6, "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.box", json!({"corner": [30.64, 17, 11.3], "length": 8.46, "width": 6.23, "height": 40, "operation": "cut", "targets": ["P"]}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [34.18, 12.46, -5], "length": 7.66, "width": 10.45, "height": 15.49, "operation": "cut", "targets": ["P"]}),
    );
    let block = 60000.0 - 8.46 * 6.23 * 8.7 - 7.66 * 10.45 * 10.49;
    assert!(rel(volume(&mut s), block + 216.0) < 1e-9, "before: {}", volume(&mut s));
    run(&mut s, "solid.shell", json!({"faces": [[1, 1, 20]], "thickness": 1, "body": "P"}));
    let (above, below, both) = (10.46 * 8.23 * 9.7, 9.66 * 12.45 * 10.49, 6.92 * 7.91 * 1.19);
    let want = block - (58.0 * 48.0 * 19.0 - above - below + both) + 216.0 - 64.0;
    assert!(rel(volume(&mut s), want) < 1e-9, "{} not {want}", volume(&mut s));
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
    assert!(matches!(refused[..], [e] if e.contains("the face can't be moved by this amount")), "{refused:?}");
}

/// `cone-flat-left-0.69.0.sc`, saved by SolidCraft 0.69.0: a cone r 25 to 10 over 50 with everything
/// past y = 5 cut away, and an Offset Face that raises its top 17. The top's radius is then 4.9, so
/// it no longer reaches the flat, and 0.69.0 saved a solid of 36935.312 with no error, where the
/// taller cone cut the same way has 36841.639 (#38495). Opened, it is shown as saved; the
/// rebuild refuses the step, naming the (10 - 5) / 0.3 where the top leaves the flat, and keeps
/// the saved body, and Undo shows the cone as it was before the step. That is the cone less the
/// flat's segments, (pi (25^3 - 10^3) / 3 - G(25) + G(10)) / 0.3 with, for q = (R^2 - 25)^0.5,
/// G(R) = R^3 acos(5 / R) / 3 - 10 R q / 3 + 125 ln((R + q) / 5) / 3: 34145.866386356.
#[test]
fn a_cones_top_0_69_0_raised_past_its_flat_is_refused_with_the_room_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-flat-left-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 36935.312).abs() < 1e-3, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Cone came out differently") && said.contains("Undo"), "{said}");
    assert!((volume(&mut s) - 36935.312).abs() < 1e-3, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), 34_145.866_386_356) < 1e-9, "the cone before the step: {}", volume(&mut s));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains("keep the distance below 16.666667 mm")), "{refused:?}");
}

/// A 20 x 10 x 8 box whose top is given a freeform net with one corner `raised`.
fn box_with_freeform_top(raised: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 8, "operation": "new", "body_name": "P"}));
    let moves = json!([{"at": [1, 1], "by": [0, 0, raised]}]);
    run(&mut s, "surface.edit_face", json!({"face": [10, 5, 8], "body": "P", "moves": moves, "freeform": true}));
    s
}

/// Offset Face on a freeform top that is flat within the tolerance (#37916) moves it as a plane:
/// 2 out makes the box 10 tall, 20 * 10 * 10 = 2000, and 2 in 6 tall, 1200. The top is nowhere
/// more than the raise off that plane, so the volume is within 200 mm² times it. These were
/// refused with "moved no face onto its new surface". A corner 1e-5 up is not taken for a plane
/// and moved before too: its bilinear top adds a quarter of the raise over 200 mm², 0.0005.
#[test]
fn a_freeform_top_flat_within_the_tolerance_is_offset_like_a_plane() {
    for raised in [1e-7, 1e-6] {
        for (d, want) in [(2.0, 2000.0), (-2.0, 1200.0)] {
            let mut s = box_with_freeform_top(raised);
            run(&mut s, "solid.offset_face", json!({"faces": [[10, 5, 8]], "distance": d}));
            let got = volume(&mut s);
            assert!((got - want).abs() <= 200.0 * raised + 1e-6, "{raised:e} by {d}: {got} against {want}");
        }
    }
    let mut s = box_with_freeform_top(1e-5);
    run(&mut s, "solid.offset_face", json!({"faces": [[10, 5, 8]], "distance": 2}));
    let got = volume(&mut s);
    assert!((got - 2000.0005).abs() < 1e-5, "{got}");
}

/// `offset-face-flat-freeform-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save --allow-errors`): the box above with its corner 1e-7 up, and the Offset Face "Taller" by
/// 2, which 0.69.0 refused. It opens as saved, the box still 8 tall: 1600, and 1e-7 / 4 * 200 =
/// 5e-6 under the raised corner. The rebuild makes it 10 tall, says it came out differently and
/// keeps the saved one, and Undo shows the 2000 mm³ box.
#[test]
fn a_flat_freeform_face_0_69_0_refused_to_offset_moves_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-flat-freeform-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains("moved no face onto its new surface")), "{refused:?}");
    let saved = 1_600.000_005;
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - 2000.0).abs() <= 2.1e-5, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
