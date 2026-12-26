use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #36836: a 64 x 20 x 20 block, two bottom edges notched 5 x 5 up to 4 before one end, shelled
/// by 2, half of that end, with the top open. By hand 25600 - 2 * 60 * 25 = 22600, less a cavity
/// of 60 * 16 * 18 - 2 * 60 * 5 * 5 = 14280. It was refused.
#[test]
fn a_shell_wall_of_half_the_narrow_end_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-64, -10, 0], "length": 64, "width": 20, "height": 20}));
    for y in [-10, 5] {
        run(&mut s, "solid.box", json!({"corner": [-64, y, 0], "length": 60, "width": 5, "height": 5, "operation": "cut"}));
    }
    run(&mut s, "solid.shell", json!({"faces": [[-30, 0, 20]], "thickness": 2}));
    let got = volume(&mut s);
    assert!((got - 8320.0).abs() < 1e-6, "{got}");
}

/// `shell-lost-hollow-0.69.0.sc` and `shell-lost-hollow-0.70.0.sc`, saved by SolidCraft 0.69.0 and
/// 0.70.0 (`solidcraft-cli run --save`): a 24 x 16 x 14 block with a slot 2 high under its top and a
/// small cut across the slot's corner, shelled by 2 with the top open. Both left the hollow above
/// the slot (20 * 12 * 2) solid: 4770 - 944 = 3826. Opened, it is shown as saved and said to come
/// out differently; undo shows the rebuild, with that hollow.
#[test]
fn a_shell_left_part_solid_says_so_when_opened() {
    for version in ["0.69.0", "0.70.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/shell-lost-hollow-{version}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let got = volume(&mut s);
        assert!((got - 3826.0).abs() < 1e-6, "{version}, as saved: {got}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Slotted") && said.contains("came out differently"), "{version}: {said}");
        let got = volume(&mut s);
        assert!((got - 3826.0).abs() < 1e-6, "{version}, kept: {got}");
        run(&mut s, "edit.undo", json!({}));
        let got = volume(&mut s);
        assert!((got - 3346.0).abs() < 1e-6, "{version}, rebuilt: {got}");
    }
}

/// A 22 x 24 x 11 block with a closed hollow of 10 x 6 x 3 and a slot of 2 x 11 x 2 from the back
/// that touches it along one edge only (x = 14, z = 6), the top open. With a wall of 2, half the
/// slot's height above the bottom, the shell lost the walls round the closed hollow and said nothing:
/// 2896 left. It is right or refused; a wall a hundredth thinner or thicker is right.
///
/// The volumes left are by hand: the block less its two cuts, less the block moved in by the wall
/// where neither cut, moved out by the wall, reaches. For 2 that is 5584 - 1992 = 3592.
#[test]
fn a_shell_keeps_the_walls_of_a_closed_hollow_that_touches_a_slot() {
    for (wall, right) in [(1.99, 3574.3592), (2.0, 3592.0), (2.01, 3605.5052)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 22, "width": 24, "height": 11}));
        run(&mut s, "solid.box", json!({"corner": [4, 11, 6], "length": 10, "width": 6, "height": 3, "operation": "cut"}));
        run(&mut s, "solid.box", json!({"corner": [14, 13, 4], "length": 2, "width": 11, "height": 2, "operation": "cut"}));
        let shell = json!({"faces": [[11.4, 12.4, 11]], "thickness": wall});
        match s.execute("solid.shell", &shell) {
            Ok(_) => {
                let got = volume(&mut s);
                assert!((got - right).abs() < 1e-3, "{wall}: {got}, right {right}");
            }
            Err(e) => assert!(wall == 2.0, "{wall}: refused: {e}"),
        }
    }
}

/// A 33 x 27 x 9 block with a closed hollow of 3 x 4 x 1 whose corner (7, 4, 5) is also a corner of
/// a pocket from the top, shelled with the top open (#38713). The walls round the closed hollow
/// were lost without a word, at 2 only once such a wall built at all: 3474 left. The shell is right
/// or refused.
///
/// The volumes left are by hand, as above. For 2 that is 7943 - 4261 = 3682.
#[test]
fn a_shell_keeps_the_walls_of_a_closed_hollow_that_touches_a_pocket_at_a_corner() {
    for (wall, right) in [(1.99, 3665.5808), (2.0, 3682.0), (2.01, 3696.0964)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 33, "width": 27, "height": 9}));
        run(&mut s, "solid.box", json!({"corner": [4, 4, 4], "length": 3, "width": 4, "height": 1, "operation": "cut"}));
        run(&mut s, "solid.box", json!({"corner": [7, 0, 5], "length": 4, "width": 4, "height": 6, "operation": "cut"}));
        if s.execute("solid.shell", &json!({"faces": [[22, 17.5, 9]], "thickness": wall})).is_ok() {
            let got = volume(&mut s);
            assert!((got - right).abs() < 1e-3, "{wall}: {got}, right {right}");
        }
    }
}

/// A 24 x 24 x 18 block with a slot of 8 x 5 x 8 from the top, the edge of the slot's floor at
/// y = 5 rounded by 0.5, shelled with the side at y = 24 open. With a wall of 2.5, half the 5 before
/// the slot, the hollow's narrow edge under the round was cut off without a word: 5765.744 left.
/// The shell is right or refused.
///
/// By hand for 2.5: the body is 10368 - 320 + 8 * (0.25 - pi / 16) = 10048.429. The hollow is
/// 19 * 21.5 * 13 = 5310.5, less the slot moved out by the wall, 13 * 10 * 8 = 1040, plus the corner
/// its round of radius 3 leaves, 13 * (9 - 9 * pi / 4) = 25.108.
#[test]
fn a_shell_under_a_round_beside_a_wall_of_half_the_width_is_whole() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 24, "width": 24, "height": 18}));
    run(&mut s, "solid.box", json!({"corner": [9, 5, 10], "length": 8, "width": 5, "height": 11, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[13, 5, 10]], "radius": 0.5}));
    if s.execute("solid.shell", &json!({"faces": [[12, 24, 5]], "thickness": 2.5})).is_ok() {
        let got = volume(&mut s);
        assert!((got - 5752.821).abs() < 1e-2, "{got}");
    }
}

/// A 21 x 27 x 22 block with a pocket of 17 x 10 x 10 from the bottom, its edge at (4, 25) rounded by
/// 0.5, shelled by 2 with the top open. The hollow between the round's inset and that of the side
/// x = 0, half the 4 there away, is a wedge from nothing to 0.05 wide, and it stayed solid without a
/// word: 4994.5365 left. The shell is right or refused.
///
/// By hand: the body is 12474 - 1700 + 10 * 0.25 * (1 - pi / 4) = 10774.5365. The hollow is
/// 17 * 23 * 20 - 17 * 12 * 10 = 5780, plus the wedge beside the round of radius 2.5, 0.0838.
#[test]
fn a_shell_keeps_the_thin_hollow_beside_a_round() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 21, "width": 27, "height": 22}));
    run(&mut s, "solid.box", json!({"corner": [4, 15, 0], "length": 17, "width": 10, "height": 10, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[4, 25, 5]], "radius": 0.5}));
    if s.execute("solid.shell", &json!({"faces": [[10, 10, 22]], "thickness": 2})).is_ok() {
        let got = volume(&mut s);
        assert!((got - 4994.4527).abs() < 1e-3, "{got}");
    }
}

/// A 29 x 24 x 14 block with a slot of 24 x 6 x 4 and a closed hollow of 1 x 1 x 1 that touches it at
/// one corner, twice the wall under the open top, shelled by 2. The hollow of the shell came to 1 from
/// the closed one instead of 2: 5087 left. The shell is right or refused.
///
/// By hand: the body is 9744 - 576 - 1 = 9167. The hollow is 25 * 20 * 12 = 6000, less the slot moved
/// out by the wall, 24 * 10 * 8 = 1920, and what the closed one moved out, 5 * 5 * 5, has outside
/// that, 125 - 4 * 4 * 4 = 61: 4019.
#[test]
fn a_shell_keeps_the_whole_wall_round_a_small_hollow_at_a_slots_corner() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 29, "width": 24, "height": 14}));
    run(&mut s, "solid.box", json!({"corner": [24, 7, 9], "length": 1, "width": 1, "height": 1, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-1, 8, 5], "length": 25, "width": 6, "height": 4, "operation": "cut"}));
    if s.execute("solid.shell", &json!({"faces": [[12, 19, 14]], "thickness": 2})).is_ok() {
        let got = volume(&mut s);
        assert!((got - 5148.0).abs() < 1e-6, "{got}");
    }
}

/// A block with two turned slots, one of them blind, that part its hollow in two, shelled 1.5 with
/// the top open. Cut where the insets cross again, the shell loses a wall of the blind slot; without
/// those cuts it keeps every wall but leaves the larger part of the hollow solid: 14480.9, where
/// 5878 is right: the block's 16019.2 less the outlines moved in by the wall, layer by layer. It is
/// right or refused.
#[test]
fn a_shell_made_again_for_a_lost_wall_does_not_leave_hollow_solid() {
    let mut s = Session::default();
    let corner = json!([-18.3955, -14.514, 0]);
    run(&mut s, "solid.box", json!({"corner": corner, "length": 36.791, "width": 29.028, "height": 16.984, "body_name": "A"}));
    run(&mut s, "solid.fillet", json!({"edges": [[18.3955, -14.514, 8.492]], "radius": 2.215}));
    let slots = [("T0", [18.97, 3.208], 35.271, [3.495145, -10.508136, 8.247]), ("T1", [19.534, 5.002], 140.171, [-5.812978, -4.034892, -1.0])];
    for (name, [length, width], angle, at) in slots {
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-length / 2.0, -width / 2.0, 0], "length": length, "width": width, "height": 19.984, "operation": "new", "body_name": name}),
        );
        run(&mut s, "solid.move", json!({"bodies": [name], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": angle, "translate": at}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": [name], "operation": "cut"}));
    }
    let open = json!({"body": "A", "faces": [[17.0665, -13.185, 16.984]], "thickness": 1.5});
    if s.execute("solid.shell", &open).is_ok() {
        let got = volume(&mut s);
        assert!((got - 5878.0).abs() < 3.0, "{got}");
    }
}

/// A shell made only by the last way to make one, which looks for hollow left solid. A place in the
/// sharp corner between two walls stays solid in a right shell too, and must not count. One with a
/// wall of half the width beside such corners is right or refused.
///
/// The first is a block with a round and two turned slots that cross, open at the round and the top:
/// its 4868.3443 less the outlines moved in by the wall, layer by layer. The second is a block with
/// four pockets and a wall of half the width between two of them: 4282 of its cells of 1 mm lie less
/// than the wall behind a face.
#[test]
fn a_right_shell_with_sharp_corners_is_not_taken_for_one_left_solid() {
    let mut s = Session::default();
    let corner = json!([-12.657, -10.8215, 0]);
    run(&mut s, "solid.box", json!({"corner": corner, "length": 25.314, "width": 21.643, "height": 11.748, "body_name": "A"}));
    run(&mut s, "solid.fillet", json!({"edges": [[12.657, -10.8215, 5.874]], "radius": 8.135}));
    let slots = [("T0", [12.772, 6.324], 66.835, [5.94879, 2.099371, -1.0]), ("T1", [12.304, 7.349], 23.225, [6.860094, -0.367931, -1.0])];
    for (name, [length, width], angle, at) in slots {
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-length / 2.0, -width / 2.0, 0], "length": length, "width": width, "height": 14.748, "operation": "new", "body_name": name}),
        );
        run(&mut s, "solid.move", json!({"bodies": [name], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": angle, "translate": at}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": [name], "operation": "cut"}));
    }
    let open = json!([[10.274_313_664_952_565, -8.438_813_664_952_566, 5.874], [7.776, -5.9405, 11.748]]);
    run(&mut s, "solid.shell", json!({"body": "A", "faces": open, "thickness": 2.0}));
    let got = volume(&mut s);
    assert!((got - 2866.873).abs() < 2e-3, "{got}");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 28, "width": 21, "height": 13, "body_name": "A"}));
    for (corner, [length, width, height]) in
        [([12, 3, 4], [13, 10, 4]), ([7, 13, -1], [9, 12, 6]), ([11, 11, -3], [13, 4, 4]), ([23, 17, -1], [3, 10, 3])]
    {
        run(&mut s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "cut", "targets": ["A"]}));
    }
    if s.execute("solid.shell", &json!({"body": "A", "faces": [[0.5, 0.5, 13]], "thickness": 2})).is_ok() {
        let got = volume(&mut s);
        assert!((got - 4282.0).abs() < 1e-6, "{got}");
    }
}
