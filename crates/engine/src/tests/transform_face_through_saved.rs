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

/// The wall of #39008, 16 x 10 with sides 12 high and an arc of radius 9 on top: the area above
/// the sides is `81 asin(8/9) - 8 sqrt(17)`.
fn round_topped_wall(s: &mut Session) -> f64 {
    let rise = 9.0 - 17f64.sqrt();
    run(s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
    run(s, "sketch.line", json!({"points": [[-8, 12], [-8, 0], [8, 0], [8, 12]]}));
    run(s, "sketch.arc.three_point", json!({"start": [8, 12], "through": [0, 12.0 + rise], "end": [-8, 12]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Q", "distance": 10, "body_name": "Wall"}));
    10.0 * (16.0 * 12.0 + 81.0 * (8.0_f64 / 9.0).det_asin() - 8.0 * 17f64.sqrt())
}

/// A round top moved up by more than `sqrt(17)`, the height of its ends over the arc's centre,
/// stays between the walls (#39008): each step adds 160 mm³ a millimetre. It came out as most of a
/// cylinder 18 wide on a wall 16 wide. A second move finds the moved top and takes it back.
#[test]
fn a_round_top_moved_far_up_stays_as_wide_as_its_wall() {
    for up in [4.0, 5.0, 12.0, 40.0] {
        let mut s = Session::default();
        let before = round_topped_wall(&mut s);
        let top = 21.0 - 17f64.sqrt();
        run(&mut s, "solid.transform_face", json!({"body": "Wall", "face": [0, top, 5], "translate": [0, up, 0]}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{up}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), before + 160.0 * up) < 1e-9, "{up}: {} not {}", volume(&mut s), before + 160.0 * up);
        // the moved face is still picked by a later feature: moved back down, the part is as before
        run(&mut s, "solid.transform_face", json!({"body": "Wall", "face": [0, top + up, 5], "translate": [0, -up, 0]}));
        assert!(rel(volume(&mut s), before) < 1e-9, "{up} and back: {} not {before}", volume(&mut s));
    }
}

/// A spline top that bulges out past both walls (18 wide on a wall 16 wide) and crosses their planes
/// again higher up, moved down (#39008). Past half that height, the upper crossings of the moved top
/// are nearer to the old edges than its own: the wall took those and lost the bulge, 117.56 mm³
/// too little for 5 mm. Each move takes the wall's section times the step.
#[test]
fn a_round_top_wider_than_its_wall_keeps_its_bulge_when_moved_down() {
    for down in [1.0, 5.0, 7.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
        run(&mut s, "sketch.line", json!({"points": [[-8, 60], [-8, 0], [8, 0], [8, 60]]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[8, 60], [9, 66], [0, 72], [-9, 66], [-8, 60]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 10, "body_name": "Wall"}));
        let before = volume(&mut s);
        run(&mut s, "solid.transform_face", json!({"body": "Wall", "face": [0, 72, 5], "translate": [0, -down, 0]}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{down}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), before - 160.0 * down) < 1e-9, "{down}: {} not {}", volume(&mut s), before - 160.0 * down);
    }
}

/// The part of the review of #39008's fix: a shallow ball top on a block about 18 x 18 x 27, tilted
/// about its apex. 0.73.0 builds it; with the ball moved by the shift of its centre alone, 16.7
/// sideways at 20 degrees, its pole left the top and the move was refused; at 11 to 15 degrees, the
/// pole just outside, with an error that first ended the search for another way. The volumes are
/// the ball's height integrated over the block's outline.
#[test]
fn a_ball_top_is_tilted_about_its_apex() {
    let top = 27.010_771_659_387_69;
    for (angle, want) in [
        (5, 8_509.356_549_756),
        (10, 8_505.057_439_201),
        (12, 8_502.456_136_779),
        (14, 8_499.303_264_501),
        (20, 8_486.049_058_259),
        (45, 8_289.196_939_080),
    ] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-9.004645701102978, -8.93075160438223, 0], "length": 18.009291402205957, "width": 17.86150320876446, "height": top, "body_name": "B"}),
        );
        run(
            &mut s,
            "solid.sphere",
            json!({"center": [0, 0, -21.853545909563646], "radius": 48.864317568951336, "operation": "intersect", "targets": ["B"]}),
        );
        run(
            &mut s,
            "solid.transform_face",
            json!({"body": "B", "face": [0, 0, top], "translate": [0, 0, 0], "origin": [0, 0, top], "axis": [1, 0, 0], "angle": format!("{angle} deg")}),
        );
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{angle}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), want) < 1e-9, "{angle}: {} not {want}", volume(&mut s));
    }
}

/// The same with a pin of radius 9 under a ball of radius 48, its top and a hollow end.
#[test]
fn a_pins_ball_end_is_tilted_about_its_apex() {
    let cases = [
        ("intersect", 27.0, -48.0, 27, [(10, 6_759.225_666_136), (15, 6_754.660_834_767), (20, 6_747.741_545_290)]),
        ("cut", 20.0, 48.0, 22, [(10, 5_200.817_566_080), (15, 5_205.382_397_450), (20, 5_212.301_686_926)]),
    ];
    for (operation, apex, centre, height, tilts) in cases {
        for (angle, want) in tilts {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius": 9, "height": height, "body_name": "B"}));
            run(&mut s, "solid.sphere", json!({"center": [0, 0, apex + centre], "radius": 48, "operation": operation, "targets": ["B"]}));
            run(
                &mut s,
                "solid.transform_face",
                json!({"body": "B", "face": [0, 0, apex], "translate": [0, 0, 0], "origin": [0, 0, apex], "axis": [1, 0, 0], "angle": format!("{angle} deg")}),
            );
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{operation} {angle}: {:?}", s.model.results);
            assert!(rel(volume(&mut s), want) < 1e-9, "{operation} {angle}: {} not {want}", volume(&mut s));
        }
    }
}

/// A pin's or a block's round top, or the dish in a pin's end, turned over about a line through its
/// middle (#39008's review): the body ends in the side of the moved ball that the face was turned to, a
/// round top in a dish and a dish in a round top. It ended past the ball instead, 24721.921 mm³ for
/// the first, or was refused. By hand: that side's height over
/// the outline. 0.73.0 builds the first two; where a surface's seam or pole is in the way it refuses, as
/// for the last two, and a refusal leaves the body as it was.
#[test]
fn a_round_top_turned_over_ends_the_body_in_its_other_side() {
    // half the cylinder's top over a width of 16: 2 (8 sqrt(16^2 - 8^2) / 2 + 16^2 asin(1/2) / 2)
    let arch = 8.0 * 192.0_f64.sqrt() + 256.0 * PI / 6.0;
    // the ball's cap over a pin of radius 10: the ball of radius 20 less its height of sqrt(300) there
    let dome = 2.0 * PI / 3.0 * (8000.0 - 300.0 * 300.0_f64.sqrt());
    for (shape, axis, degrees, want, builds) in [
        ("round", [1, 0, 0], 180, PI * 100.0 * 60.0 - dome, true),
        ("dish", [1, 0, 0], 180, PI * 100.0 * 10.0 + dome, true),
        // (the ball's lower side summed over the pin's outline)
        ("round", [0, 1, 0], 170, 12_992.541_714_904_9, false),
        ("cylinder", [1, 0, 0], 180, 16.0 * (16.0 * 40.0 - arch), false),
    ] {
        let mut s = Session::default();
        // a round top is what is left of the pin or block under a box with the ball or cylinder cut out
        let (top, above) = match shape {
            "dish" => (30, None),
            "round" => (40, Some(20)),
            _ => (24, Some(8)),
        };
        let height = if shape == "dish" { 50 } else { top };
        if shape == "cylinder" {
            run(&mut s, "solid.box", json!({"corner": [-8, -8, 0], "length": 16, "width": 16, "height": top, "body_name": "B"}));
        } else {
            run(&mut s, "solid.cylinder", json!({"radius": 10, "height": height, "body_name": "B"}));
        }
        let from = if above.is_some() { "T" } else { "B" };
        if let Some(z) = above {
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-50, -50, z], "length": 100, "width": 100, "height": 25, "operation": "new", "body_name": "T"}),
            );
        }
        if shape == "cylinder" {
            run(
                &mut s,
                "solid.cylinder",
                json!({"base": [-150, 0, 8], "axis": [1, 0, 0], "radius": 16, "height": 300, "operation": "cut", "targets": [from]}),
            );
        } else {
            let centre = above.unwrap_or(50);
            run(&mut s, "solid.sphere", json!({"center": [0, 0, centre], "radius": 20, "operation": "cut", "targets": [from]}));
        }
        if above.is_some() {
            run(&mut s, "solid.combine", json!({"target": "B", "tools": ["T"], "operation": "cut"}));
        }
        let before = volume(&mut s);
        let turn =
            json!({"body": "B", "face": [0, 0, top], "translate": [0, 0, 0], "origin": [0, 0, top], "axis": axis, "angle": format!("{degrees} deg")});
        let turned = s.execute("solid.transform_face", &turn);
        let what = format!("{shape}, {degrees} degrees about {axis:?}");
        assert!(turned.is_ok() || !builds, "{what}: {turned:?}");
        let want = if turned.is_ok() { want } else { before };
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-9, "{what}: {got} not {want}");
    }
}

/// A block 24 high under a cylinder's round top, `length` x `width`, the cylinder along `axis` with
/// its top line at 24.
fn block_under_a_cylinder(length: f64, width: f64, radius: f64, axis: [f64; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-length / 2.0, -width / 2.0, 0], "length": length, "width": width, "height": 24, "body_name": "B"}));
    let [x, y, z] = axis;
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": radius, "height": 120, "base": [-60.0 * x, -60.0 * y, 24.0 - radius - 60.0 * z], "axis": axis, "operation": "intersect", "targets": ["B"]}),
    );
    s
}

/// The same with a cylinder's round top (#39008), rolled about its top line: 0.73.0 builds these, and
/// with the cylinder shifted alone its seam came to lie on the top, which was refused. Across the
/// block the height is `h + sqrt(r^2 - (y - m)^2)`, `m` and `h` the axis after the roll.
#[test]
fn a_cylinder_top_is_rolled_about_its_top_line() {
    for (width, r, degrees) in [(16.0, 16.0, -20.0), (16.0, 18.0, -30.0), (20.0, 15.0, -10.0), (24.0, 20.0, -20.0), (16.0, 16.0, 20.0)] {
        let mut s = block_under_a_cylinder(20.0, width, r, [1.0, 0.0, 0.0]);
        run(
            &mut s,
            "solid.transform_face",
            json!({"body": "B", "face": [0, 0, 24], "translate": [0, 0, 0], "origin": [0, 0, 24], "axis": [1, 0, 0], "angle": format!("{degrees} deg")}),
        );
        let what = format!("{width} wide, radius {r}, {degrees} degrees");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results);
        let turn = degrees / 180.0 * PI;
        let (m, h) = (r * cad_geom::det::sin(turn), 24.0 - r * cad_geom::det::cos(turn));
        let area = |y: f64| h * y + ((y - m) * (r * r - (y - m) * (y - m)).sqrt() + r * r * ((y - m) / r).det_asin()) / 2.0;
        let want = 20.0 * (area(width / 2.0) - area(-width / 2.0));
        assert!(rel(volume(&mut s), want) < 1e-9, "{what}: {} not {want}", volume(&mut s));
    }
}

/// A round top of radius 18 that runs across a 16 x 16 block from corner to corner, moved sideways
/// so far that the cylinder's own seam lies across one of the block's upright edges. The cylinder
/// ended there, and a flat of its own took off the corner without a message: 5715.749 mm³ and a
/// seventh face, where the part has 5717.173 (0.73.0, and `main` of 26 December 2026). Now the move is
/// refused and the block stays as it was. Moved the other way, which gives the same part turned
/// round, the seam is not in the way and the corner is the cylinder's.
#[test]
fn a_round_top_moved_past_its_seam_does_not_lose_a_corner() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let faces = |s: &mut Session| {
        let faces = run(s, "model.faces", json!({"body": "B"}));
        faces.as_array().or_else(|| faces["faces"].as_array()).unwrap().len()
    };
    for (x, y, want) in [(1.0, -1.0, Some(5_969.505_849_594)), (4.0, -4.0, None), (-4.0, 4.0, Some(5_717.172_838_130))] {
        let mut s = block_under_a_cylinder(16.0, 16.0, 18.0, [half, half, 0.0]);
        let before = volume(&mut s);
        let moved = s.execute("solid.transform_face", &json!({"body": "B", "face": [0, 0, 24], "translate": [x, y, 0]}));
        assert_eq!(moved.is_err(), want.is_none(), "({x}, {y}): {moved:?}");
        assert_eq!(faces(&mut s), 6, "({x}, {y})");
        let want = want.unwrap_or(before);
        assert!(rel(volume(&mut s), want) < 1e-9, "({x}, {y}): {} not {want}", volume(&mut s));
    }
}

/// `transform-face-round-top-bulb-0.71.0.sc`, saved by SolidCraft 0.71.0 (`solidcraft-cli run
/// --save`): that wall with its top moved up 5, which 0.71.0 made 111.232 mm³ too large, the two
/// parts of the cylinder outside the walls (#39008). It opens as saved, the rebuild says the wall
/// came out differently, and Undo shows the right one.
#[test]
fn a_round_top_0_71_0_made_wider_than_its_wall_is_right_after_undo() {
    let mut fresh = Session::default();
    let right = round_topped_wall(&mut fresh) + 800.0;
    // the circle's two parts beyond x = 8 and x = -8
    let beyond = 20.0 * (81.0 * (8.0_f64 / 9.0).det_acos() - 8.0 * 17f64.sqrt());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-round-top-bulb-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), right + beyond) < 1e-6, "shown as 0.71.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Wall came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), right + beyond) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), right) < 1e-9, "the rebuild: {} not {right}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `transform-face-leaves-round-0.70.0.sc`, saved by SolidCraft 0.70.0: a 30 x 30 x 10 block, a
/// boss of radius 3 up to 6 above its top, a fillet of 0.8 round the boss's foot, and a Transform
/// Face that moves the top 3 up. 0.70.0 left the fillet behind, in a pit 3 deep between the boss
/// and the circle where the fillet ended, radius 3.8 (#37981). Opened, it is shown as saved; the
/// rebuild says the block came out differently and keeps the saved one, and Undo shows the fillet
/// on the moved top: 900 x 13 and the boss's 9 pi x 3 above it, and the fillet, `(1 - pi/4) 0.8^2`
/// turned about the axis at its centroid, `0.8 (10 - 3 pi) / (12 - 3 pi)` outside the boss.
#[test]
fn a_fillet_0_70_0_left_behind_a_moved_top_follows_it_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-leaves-round-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let out = 3.0 + 0.8 * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let follows = 11700.0 + 27.0 * PI + (1.0 - PI / 4.0) * 0.64 * 2.0 * PI * out;
    let pit = 3.0 * PI * (3.8 * 3.8 - 9.0);
    assert!(rel(volume(&mut s), follows - pit) < 1e-9, "shown as 0.70.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), follows - pit) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), follows) < 1e-9, "the rebuild: {} not {follows}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `transform-face-in-leaves-fillet-0.74.0.sc`, saved by SolidCraft 0.74.0 (`solidcraft-cli run
/// --save`): an 80 x 20 x 24 block with a rib 6 wide, 8 out and 10 high on its side, a fillet of 2
/// at one foot of the rib, and a Transform Face that moves that wall of the rib 1 in. 0.74.0 left
/// the fillet where it was, with a step 1 wide, 2 high and 10 long between it and the wall
/// (#42585). Opened, it is shown as saved; the rebuild says the body came out differently and keeps
/// the saved one, and Undo shows the fillet at the foot of the moved wall: the block, the rib 5
/// wide, and the fillet, `(1 - pi/4) 2^2` along 10.
#[test]
fn a_fillet_0_74_0_left_behind_a_rib_s_wall_moved_in_follows_it_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-in-leaves-fillet-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let follows = 80.0 * 20.0 * 24.0 + 5.0 * 8.0 * 10.0 + (4.0 - PI) * 10.0;
    let step = 1.0 * 2.0 * 10.0;
    assert!(rel(volume(&mut s), follows + step) < 1e-9, "shown as 0.74.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), follows + step) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), follows) < 1e-9, "the rebuild: {} not {follows}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `transform-face-fillet-cut-free-0.75.0.sc`, saved by SolidCraft 0.75.0: a plate with an L-shaped
/// rib on it, a foot fillet of 0.461131 all round the rib, two slots that cut a piece of that fillet
/// free of the plate at the rib's inside corner, and a Transform Face that moves the plate's face
/// 0.03 out. 0.75.0 moved the plate and the pieces of fillet beside it and left the free piece where
/// it was, so the part is short of the same part built with the plate 0.03 thicker by that piece's
/// section times 0.03 (#43159 review). Opened, it is shown as saved; the rebuild refuses the move,
/// says the body came out differently and keeps the saved one, and Undo shows the part before the
/// move.
#[test]
fn a_plate_0_75_0_moved_out_without_a_piece_of_fillet_slots_cut_free_is_refused_when_rebuilt() {
    // the part with the plate `thick` thick, its fillet on the plate's face at x = `thick`
    let part = |thick: f64| {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, -16.942752, -14.913993], "length": thick, "width": 33.885504, "height": 29.827986, "body_name": "P", "operation": "new"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [1.939801, -9, -1.995925], "length": 8.937717, "width": 15, "height": 3.99185, "body_name": "P", "operation": "join"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [1.939801, 2.008149, -1.995925], "length": 8.937717, "width": 3.991851, "height": 10.995925, "body_name": "P", "operation": "join"}),
        );
        let feet = json!([[thick, -5, 1.995925], [thick, 2.008149, 6], [thick, -5, -1.995925], [thick, 6, 4]]);
        run(&mut s, "solid.fillet", json!({"edges": feet, "radius": 0.461131}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [1.512184, -2, -2.457057], "length": 20.242852, "width": 3.5, "height": 4.914114, "body_name": "P", "operation": "cut"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [1.512184, 0.411385, 2.272604], "length": 20.242852, "width": 1.362987, "height": 27.555383, "body_name": "P", "operation": "cut"}),
        );
        volume(&mut s)
    };
    let (before, thicker) = (part(3.879601), part(3.909601));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-fillet-cut-free-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(saved > before && saved < thicker - 1e-3, "shown as 0.75.0 saved it: {saved}, between {before} and {thicker}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), before) < 1e-9, "the part before the move: {} not {before}", volume(&mut s));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains("transform face: the face can't be moved by this amount")), "{refused:?}");
}

/// `transform-face-half-ball-off-a-hole-0.80.0.sc`, saved by SolidCraft 0.80.0 (`solidcraft-cli run
/// --save`): a 30 x 30 x 12 block with a boss on its top, turned about the line y = 0 from the
/// outline (-9, 0), an arc of radius 4 about (-5, 0) to (-5, 4), (5, 4), (8, 0); a hole of radius 0.3
/// from below at x = -7, up to 0.5 above the top inside the boss; and a Transform Face that moves the
/// boss's half-ball end 5 along x. 0.80.0 closed the top over the place the end left and kept the
/// hole's wall running on through it, to its end in the air, with no message (#46472). Opened, the
/// part is shown as saved; the rebuild refuses the move, says the body came out differently and keeps
/// the saved one, and Undo shows the part before the move: the block, the half of the turned solid
/// above the top (a quarter ball, 64 pi / 3, half the cylinder of length 10, 80 pi, and half the
/// cone, 8 pi), less the hole, 0.09 pi for each unit of its height of 12.5 in the part.
#[test]
fn a_half_ball_0_80_0_moved_off_a_hole_that_ends_under_it_is_refused_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-half-ball-off-a-hole-0.80.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 11_014.282_798_913_606;
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.80.0 saved it: {} not {saved}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {} not {saved}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let before = 10_800.0 + std::f64::consts::PI * (64.0 / 3.0 + 80.0 + 8.0 - 0.09 * 12.5);
    assert!(rel(volume(&mut s), before) < 1e-9, "the part before the move: {} not {before}", volume(&mut s));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains("transform face: the face can't be moved by this amount")), "{refused:?}");
}

/// #42585: the side a rib stands on moved 1 in takes the fillet at the rib's foot along, as its wall
/// moved in does: the block 19 deep, the rib 9 out, and the fillet, `(1 - pi/4) 2^2` along 10.
#[test]
fn the_side_under_a_rib_moved_in_takes_the_fillet_at_its_foot_along() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-40, -20, 0], "length": 80, "width": 20, "height": 24, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [-3, -1, 0], "length": 6, "width": 9, "height": 10, "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[3, 0, 5]], "radius": 2}));
    run(&mut s, "solid.transform_face", json!({"body": "P", "face": [-30, 0, 12], "translate": [0, -1, 0]}));
    let want = 80.0 * 19.0 * 24.0 + 6.0 * 9.0 * 10.0 + (4.0 - PI) * 10.0;
    assert!(rel(volume(&mut s), want) < 1e-9, "{} not {want}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #37981, #42585: only a fillet in an inside corner of a flat face moved straight out or in
/// follows it. What else a move beside a round gives is as in 0.70.0, for the designs that hold it.
/// A boss's top moved in leaves the round on its rim standing, a wall as thick as the round and as
/// high as the move; and a block's top moved up with a fillet round its boss's foot and a round on
/// an outside edge takes the fillet along and leaves the round, below a step as wide as the round.
#[test]
fn a_round_on_an_outside_edge_stays_where_a_face_moves_beside_it() {
    let part = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-15, -15, -10], "length": 30, "width": 30, "height": 10, "body_name": "A"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, -2], "axis": [0, 0, 1], "radius": 3, "height": 8, "operation": "join", "targets": ["A"]}),
        );
        s
    };
    let corner = |r: f64| (1.0 - PI / 4.0) * r * r;
    let centroid = |r: f64| r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    for (r, d) in [(0.8, 0.3), (0.8, 2.0), (1.5, 2.0)] {
        let mut s = part();
        run(&mut s, "solid.fillet", json!({"edges": [[0, 3, 6]], "radius": r}));
        run(&mut s, "solid.transform_face", json!({"face": [0, 0, 6], "translate": [0, 0, -d]}));
        let wall = PI * (9.0 - (3.0 - r) * (3.0 - r)) * d;
        let want = 9000.0 + 9.0 * PI * (6.0 - d) - corner(r) * 2.0 * PI * (3.0 - centroid(r)) + wall;
        assert!(rel(volume(&mut s), want) < 1e-9, "round {r}, top moved in {d}: {} not {want}", volume(&mut s));
    }
    let (r, d) = (0.8, 3.0);
    let mut s = part();
    run(&mut s, "solid.fillet", json!({"edges": [[0, 3, 0]], "radius": r}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 0]], "radius": r}));
    run(&mut s, "solid.transform_face", json!({"face": [-10, 0, 0], "translate": [0, 0, d]}));
    let want = 900.0 * (10.0 + d) + 9.0 * PI * (6.0 - d) + corner(r) * (2.0 * PI * (3.0 + centroid(r)) - 30.0) - 30.0 * r * d;
    assert!(rel(volume(&mut s), want) < 1e-9, "the fillet follows and the round stays: {} not {want}", volume(&mut s));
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
/// --save --allow-errors`): the box above with its corner 1e-7 up, and the Offset Face "Taller" by 2,
/// which 0.69.0 refused. It opens as saved, the box still 8 tall: 1600, and 1e-7 / 4 * 200 = 5e-6 under
/// the raised corner. The rebuild makes it 10 tall, the 2000 mm³ box, and shows it, the note naming the
/// step that builds now; Undo shows it as saved.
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
    crate::tests::rebuilt_then_undone(&mut s, &said, "P");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!((volume(&mut s) - 2000.0).abs() <= 2.1e-5, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #38382: a fillet round a boss's foot follows the block's top moved up where a notch or a slot
/// cuts through it, whole or, with the slot, the half beside the picked half of the top. It stayed
/// behind in a pit as deep as the move, 26602.3043 and 25261.6241, with no error. The block is
/// 40 x 30 x 20, the boss of radius 4 and 8 high, the fillet 1. The move adds twice the area that
/// goes up, the top outside the boss: 1200 - 16 pi less the notch's 12 - 3.305784 outside the boss
/// (3 x 4, less the integral of sqrt(16 - y^2) - 3 over |y| < 2), or half of 1200 - 80 -
/// (16 pi - 15.831735) for the slot (2 wide, 15.831735 of it across the boss). The volumes before,
/// 24368.477807 and 24200.298012, are the block and the boss less the cut, and the fillet: 1 - cos s
/// high at radius 5 - sin s, over the part of that circle the cut leaves (the kernel's own test,
/// `a_flat_face_moved_out_takes_the_cut_fillet_in_its_corner_along`, integrates it).
#[test]
fn a_cut_fillet_follows_the_flat_it_stands_on_when_that_moves_out() {
    let notch = json!({"corner": [3, -2, -1], "length": 3, "width": 4, "height": 30, "operation": "cut"});
    let slot = json!({"corner": [-30, -1, -1], "length": 60, "width": 2, "height": 40, "operation": "cut"});
    for (what, cut, before, after) in
        [("notch", notch, 24_368.477_806_850_6, 26_650.558_409_215_4), ("slot", slot, 24_200.298_012_095_1, 25_285.864_264_494_6)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -15, -20], "length": 40, "width": 30, "height": 20, "operation": "new"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -3], "axis": [0, 0, 1], "radius": 4, "height": 11, "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 4, 0]], "radius": 1}));
        run(&mut s, "solid.box", cut);
        assert!(rel(volume(&mut s), before) < 1e-9, "{what}: {} not {before}", volume(&mut s));
        run(&mut s, "solid.transform_face", json!({"face": [-17, -12, 0], "translate": [0, 0, 2]}));
        assert!(rel(volume(&mut s), after) < 1e-9, "{what}, moved: {} not {after}", volume(&mut s));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results);
    }
}

/// `transform-face-leaves-cut-round-0.69.0.sc`, saved by SolidCraft 0.69.0: the block with the notch
/// of [`a_cut_fillet_follows_the_flat_it_stands_on_when_that_moves_out`] and its Transform Face
/// that moves the top 2 up. 0.69.0 left the fillet behind in a pit 2 deep (#38382): the ring
/// between the circles of radius 4 and 5, 9 pi, less the notch's part of it. That part is the
/// integral of `sqrt(25 - y^2) - sqrt(16 - y^2)` over |y| < 2, 4.147288902, so the pit is
/// 48.254090 and 26650.558409 - 48.254090 = 26602.304319 was saved. The design opens as saved, the
/// note says that Block came out differently, and Undo shows the fillet on the moved top.
#[test]
fn a_cut_fillet_0_69_0_left_behind_a_moved_top_follows_it_after_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-leaves-cut-round-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let follows = 26_650.558_409_215_4;
    let saved = follows - 2.0 * (9.0 * PI - 4.147_288_901_75);
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.69.0 saved it: {} not {saved}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {} not {saved}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), follows) < 1e-9, "the rebuild: {} not {follows}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #41375: the leaning notch is 4.5 wide, with left wall L(z) = 2.625 + z/16, so its
/// area inside the boss is C - 4L(z), C = integral[-2,2] sqrt(16-y²) dy = 15.30578364.
/// At z = 2 the block loses 18 * 4 = 72, the boss above loses integral[2,8](C - 4L(z)) dz
/// = 6C - 70.5, and the surviving fillet has volume F (derived below). Thus
/// 26400 - 72 + 96π - 6C + 70.5 + F = 26613.0584092154. Before the move:
/// 24000 - 36 + 128π - (8C - 92) + F = 24340.4778068506.
/// For the upright 4 x 4 notch the moved block loses 48, the boss 6(C - 12), and the outer
/// chamfer stays on z = y + 14.2: its leg grows from 0.8 to 2.8, removing 40 * 2.8² / 2
/// = 156.8. Total 26481.7584092154. The kernel area test integrates F from the section
/// height 1 - cos(s), radius 5 - sin(s), remaining angle 2π - 2 asin(2/r); neither value
/// comes from a measured body. Both cut walls that end on the fillet are upright y = ±2.
#[test]
fn a_cut_fillet_follows_the_top_beside_a_leaning_cut_or_an_outer_chamfer() {
    for (chamfer, before, after) in [(false, 24_340.477_806_850_6, 26_613.058_409_215_4), (true, 24_351.677_806_850_6, 26_481.758_409_215_4)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -15, -20], "length": 40, "width": 30, "height": 20, "operation": "new"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -3], "axis": [0, 0, 1], "radius": 4, "height": 11, "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 4, 0]], "radius": 1}));
        if chamfer {
            run(&mut s, "solid.box", json!({"corner": [3, -2, -1], "length": 4, "width": 4, "height": 40, "operation": "cut"}));
            run(&mut s, "solid.chamfer", json!({"edges": [[0, -15, 0]], "distance": 0.8}));
        } else {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Notch"}));
            run(&mut s, "sketch.line", json!({"points": [[2.5, -2], [7, -2], [9, 30], [4.5, 30]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Notch", "distance": 4, "direction": "symmetric", "operation": "cut"}));
        }
        assert!(rel(volume(&mut s), before) < 1e-9, "chamfer {chamfer}, before: {} not {before}", volume(&mut s));
        run(&mut s, "solid.transform_face", json!({"face": [-17, -12, 0], "translate": [0, 0, 2]}));
        assert!(rel(volume(&mut s), after) < 1e-9, "chamfer {chamfer}, after: {} not {after}", volume(&mut s));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "chamfer {chamfer}: {:?}", s.model.results);
    }
}

/// `transform-face-leaves-cut-round-beside-leaning-cut-0.73.0.sc`, saved by SolidCraft 0.73.0: the
/// block with the leaning notch of
/// [`a_cut_fillet_follows_the_top_beside_a_leaning_cut_or_an_outer_chamfer`] and its Transform Face.
/// 0.73.0 left the fillet behind in a pit 2 deep, the ring less the notch's part of it as above:
/// 48.254090 off 26613.058409. The design opens as saved, the note says that Body1 came out
/// differently, and Undo shows the fillet on the moved top.
#[test]
fn a_cut_fillet_0_73_0_left_behind_beside_a_leaning_cut_follows_the_top_after_undo() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-face-leaves-cut-round-beside-leaning-cut-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let follows = 26_613.058_409_215_4;
    let saved = follows - 2.0 * (9.0 * PI - 4.147_288_901_75);
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as 0.73.0 saved it: {} not {saved}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {} not {saved}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), follows) < 1e-9, "the rebuild: {} not {follows}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
