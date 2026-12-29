use super::*;
use solidcraft_derive::json;

/// A step 40 long: its floor 20 deep at z 10, its wall 12 up at y -10. A hole 3 wide and 2.7 deep
/// through the floor starts 3.8 from the wall, across the far side of a blend 4 wide, so the blend
/// is built with the floor carried on past it.
fn step(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "S"}));
    run(s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
    run(s, "solid.box", json!({"corner": [25, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
}

/// What the chamfer of 4 adds to [`step`]: `4^2 / 2` over 40, less what stands over the hole's 0.2
/// inside it.
const CHAMFER: f64 = 320.0 - 3.0 * 0.2 * 0.2 / 2.0;

/// How high over the floor the chamfer stands on a line that leaves the floor `off` from the wall
/// and runs `lean` towards it for each unit up: `t = 4 - (off - lean t)`.
fn height_on(off: f64, lean: f64) -> f64 {
    (4.0 - off) / (1.0 - lean)
}

/// A cylinder of `radius` cut through the whole part along (0, `lean`, 1), through the floor at
/// (`x`, -10 - `off`, 10).
fn slanted(s: &mut Session, [x, off, lean]: [f64; 3], radius: f64) {
    let base = [x, -10.0 - off - 30.0 * lean, -20.0];
    run(s, "solid.cylinder", json!({"radius": radius, "height": 200, "base": base, "axis": [0, lean, 1], "operation": "cut"}));
}

fn chamfered(s: &mut Session) -> f64 {
    let before = volume(s);
    run(s, "solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": 4}));
    volume(s) - before
}

/// A hole through the floor at an angle stays open through a chamfer over it along its own way.
/// The part of it in the chamfer is a cylinder between two planes: its section square to its axis
/// times the axis' length between them. Up to 0.72.0 the opening went straight up from the hole's
/// mouth, with no message. The same with a short pin beside the hole, which the chamfer covers.
#[test]
fn a_chamfer_leaves_a_hole_at_an_angle_open_along_its_own_way() {
    for (off, lean, radius, pin) in [(2.0, 0.3, 0.4, false), (2.2, -0.5, 0.5, false), (1.8, 0.2, 0.3, true), (2.0, -0.3, 0.4, true)] {
        let mut s = Session::default();
        step(&mut s);
        let mut covered = 0.0;
        if pin {
            run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 2.5, "base": [18, -11.1, 9], "axis": [0, 0, 1], "operation": "join"}));
            covered = PI * 0.25 * 1.5;
        }
        slanted(&mut s, [8.0, off, lean], radius);
        let open = PI * radius * radius * height_on(off, lean) * (1.0 + lean * lean).sqrt();
        let (added, want) = (chamfered(&mut s), CHAMFER - covered - open);
        assert!((added - want).abs() < 1e-5, "{off} {lean} {radius} {pin}: {added} against {want}");
    }
}

/// The same through a short pin: its bore runs on through the chamfer at its angle, and no shaft as
/// wide as the pin is left above it.
#[test]
fn a_chamfer_over_a_pin_leaves_its_bore_at_an_angle_open() {
    let mut s = Session::default();
    step(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 0.7, "height": 2.2, "base": [10, -11.5, 9], "axis": [0, 0, 1], "operation": "join"}));
    slanted(&mut s, [10.0, 1.5, 0.1], 0.25);
    // the pin stands 1.2 over the floor, its bore through its top
    let along = (1.0 + 0.1_f64 * 0.1).sqrt();
    let covered = PI * (0.49 * 1.2 - 0.0625 * 1.2 * along);
    let open = PI * 0.0625 * height_on(1.5, 0.1) * along;
    let (added, want) = (chamfered(&mut s), CHAMFER - covered - open);
    assert!((added - want).abs() < 1e-5, "{added} against {want}");
}

/// A slot with flat walls at an angle, 6 long. In the chamfer its section is what the walls, which
/// start 1 and 2 from the step's wall and run 0.4 away from it for each unit up, cut from the
/// chamfer's triangle: each cuts off a triangle of base `b` and height `b / 1.4`, `b` = 3 and 2.
#[test]
fn a_chamfer_leaves_a_slot_at_an_angle_open_along_its_own_way() {
    let mut s = Session::default();
    step(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [6, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Q"}));
    let at = |off: f64, z: f64| [-10.0 - off - 0.4 * (z - 10.0), z];
    run(&mut s, "sketch.line", json!({"points": [at(2.0, -2.0), at(1.0, -2.0), at(1.0, 30.0), at(2.0, 30.0)], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 6, "operation": "cut"}));
    let (added, want) = (chamfered(&mut s), CHAMFER - 6.0 * (9.0 - 4.0) / 2.8);
    assert!((added - want).abs() < 1e-5, "{added} against {want}");
}

/// The part of `a_bore_at_an_angle_to_the_wall_takes_nothing_out_of_the_chamfer`, a tube whose tip
/// runs into a wall that leans over it, in three sizes. The first was refused up to 0.72.0, the
/// others came out 0.695 and 0.971 mm³ too small with no message. Each is the chamfer made first
/// and the tube and holes after it.
#[test]
fn a_chamfer_over_a_tube_into_a_leaning_wall_is_whole_in_every_size() {
    for size in [1.0, 1.25, 1.5] {
        let made = [false, true].map(|chamfer_first| {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
            run(&mut s, "sketch.line", json!({"points": [[-30, 0], [0, 0], [0, 22], [-14.2, 22], [-10, 10], [-30, 10]], "closed": true}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
            let chamfer = json!({"edges": [[3, -10, 10]], "distance": 2.793});
            if chamfer_first {
                run(&mut s, "solid.chamfer", chamfer.clone());
            }
            for (radius, height, base, operation) in [
                (0.306 * size, 1.6272, [13.8278, -10.4703, 9.0], "join"),
                (0.153 * size, 49.74912, [13.8278, -10.4703, 10.25088], "cut"),
                (0.933, 60.0, [29.8551, -13.6731, -5.0], "cut"),
            ] {
                run(&mut s, "solid.cylinder", json!({"radius": radius, "height": height, "base": base, "axis": [0, 0, 1], "operation": operation}));
            }
            if !chamfer_first {
                run(&mut s, "solid.chamfer", chamfer);
            }
            volume(&mut s)
        });
        assert!((made[0] - made[1]).abs() < 1e-5, "{size}: {made:?}");
    }
}

/// A round over a hole at an angle, and a chamfer over one whose axis leans both ways and whose
/// round wall the kernel holds as a spline: each is the blend made first and the holes after it.
#[test]
fn a_blend_over_a_hole_at_an_angle_is_the_blend_made_first() {
    for (what, command, params, hole) in [
        ("round", "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 4}), ([8.0, -21.0, -20.0], [0.0, 0.3, 1.0], 0.4)),
        (
            "spline wall",
            "solid.chamfer",
            json!({"edges": [[3, -10, 10]], "distance": 2.5}),
            ([-2.198716, -4.165979, -20.0], [0.463621, -0.205644, 0.861839], 0.4069),
        ),
    ] {
        let made = [false, true].map(|blend_first| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "S"}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
            if blend_first {
                run(&mut s, command, params.clone());
            }
            run(&mut s, "solid.box", json!({"corner": [30, -16.5, 6], "length": 3, "width": 4.2, "height": 40, "operation": "cut"}));
            let (base, axis, radius) = hole;
            run(&mut s, "solid.cylinder", json!({"radius": radius, "height": 60, "base": base, "axis": axis, "operation": "cut"}));
            if !blend_first {
                run(&mut s, command, params.clone());
            }
            volume(&mut s)
        });
        assert!((made[0] - made[1]).abs() < 1e-5, "{what}: {made:?}");
    }
}

/// `chamfer-` and `fillet-over-a-hole-at-an-angle-0.72.0.sc`, saved by SolidCraft 0.72.0: [`step`]
/// with a hole of radius 0.4 that leans 0.3 towards the wall for each unit up, and a chamfer or a
/// round of 4 over it. 0.72.0 left the opening straight over the hole's mouth. Opened, the design is
/// kept as saved and says that it came out differently; Undo shows the rebuilt one, which is the
/// blend made first and the holes after it.
#[test]
fn a_blend_0_72_0_opened_straight_over_a_leaning_hole_is_kept_as_saved_and_right_when_rebuilt() {
    let params = [json!({"edges": [[3, -10, 10]], "distance": 4}), json!({"edges": [[3, -10, 10]], "radius": 4})];
    for ((name, command, saved), params) in
        [("chamfer", "solid.chamfer", 17078.443694), ("fillet", "solid.fillet", 16896.611783)].into_iter().zip(params)
    {
        let mut first = Session::default();
        run(&mut first, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "S"}));
        run(&mut first, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
        run(&mut first, command, params);
        run(&mut first, "solid.box", json!({"corner": [25, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
        slanted(&mut first, [8.0, 2.0, 0.3], 0.4);
        let whole = volume(&mut first);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}-over-a-hole-at-an-angle-0.72.0.sc"));
        solidcraft_kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            let reply = run(&mut s, "doc.open", json!({"path": path})).to_string();
            assert!(reply.contains("S came out differently"), "{name}: {reply}");
            let kept = volume(&mut s);
            assert!((kept - saved).abs() < 1e-4, "{name}, as saved: {kept}");
            run(&mut s, "edit.undo", json!({}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{name}: a step failed");
            let rebuilt = volume(&mut s);
            assert!((rebuilt - whole).abs() < 1e-5, "{name}, rebuilt: {rebuilt} against {whole}");
        });
    }
}

/// A round at the edge of an oval hole at an angle, whose way is not known, builds as it does with
/// the round made first: it ends beside the first hole's mouth, and lies over the second's edge by
/// 0.03, where it is thinner than 0.0002.
#[test]
fn a_round_that_only_grazes_an_oval_hole_at_an_angle_builds() {
    let clear =
        ([17.988351, -2.010735, -16.778755], [0.969628, 0.0, 0.244585], [-0.095521, 0.920585, 0.37868], [0.4315, 0.286], -15.8579, 2.6164, 3.3579);
    let grazed = (
        [18.336430264584262, -4.00873858475156, -18.517033178623418],
        [0.9999167601488386, 0.0, -0.01290243285004621],
        [0.004003300016934552, 0.9506469043276038, 0.31024899174907555],
        [0.4993, 0.2366],
        -15.5981,
        2.865,
        3.0981,
    );
    for (origin, x_dir, y_dir, [major, minor], from, depth, radius) in [clear, grazed] {
        let round = json!({"edges": [[3, -10, 10]], "radius": radius});
        let made = [false, true].map(|round_first| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "S"}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
            if round_first {
                run(&mut s, "solid.fillet", round.clone());
            }
            run(&mut s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": x_dir, "y_dir": y_dir}, "name": "Q"}));
            run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [major, 0], "minor_radius": minor}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 60, "operation": "cut"}));
            run(&mut s, "solid.box", json!({"corner": [30, from, 6], "length": 3, "width": depth, "height": 40, "operation": "cut"}));
            if !round_first {
                run(&mut s, "solid.fillet", round.clone());
            }
            volume(&mut s)
        });
        assert!((made[0] - made[1]).abs() < 1e-5, "{radius}: {made:?}");
    }
}

/// A chamfer at the foot of a wall that leans over it covers a low boss with a blind hole in it. The
/// hole, 0.2 in radius from 0.4 over the floor, goes on up through the chamfer and the wall, which
/// has material all the way from there to its top 10 over the floor. Up to 0.73.0 it was refused.
#[test]
fn a_chamfer_over_a_low_boss_leaves_its_blind_hole_open_into_a_leaning_wall() {
    let made = [false, true].map(|bored| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[-20, 0], [0, 0], [0, 20], [-13.6, 20], [-10, 10], [-20, 10]], "closed": true}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 20, "body_name": "B"}));
        run(&mut s, "solid.cylinder", json!({"radius": 0.3, "height": 2.2, "base": [10, -10.6, 9], "axis": [0, 0, 1], "operation": "join"}));
        if bored {
            run(&mut s, "solid.cylinder", json!({"radius": 0.2, "height": 50, "base": [10, -10.6, 10.4], "axis": [0, 0, 1], "operation": "cut"}));
        }
        run(&mut s, "solid.chamfer", json!({"edges": [[1, -10, 10]], "distance": 3.3}));
        volume(&mut s)
    });
    let open = PI * 0.04 * 9.6;
    assert!((made[0] - made[1] - open).abs() < 1e-5, "{made:?} against {open}");
}

/// An oval hole at an angle can't be cut along its way through a chamfer, so the chamfer is open
/// straight over the hole's mouth, whatever the hole leans (`lean` towards the wall for each unit
/// up) and wherever its rim ends (`high` inside the far side of a chamfer of 4).
#[test]
fn a_chamfer_over_an_oval_hole_at_an_angle_is_open_straight_over_its_mouth() {
    for (high, lean) in [(0.25, 0.027_f64), (0.25, 0.03), (0.25, -0.03), (0.1, 0.035), (0.25, 0.22)] {
        let long = (1.0 + lean * lean).sqrt();
        let [major, minor] = [0.8, 0.5];
        let reach = minor * long;
        let mut s = Session::default();
        step(&mut s);
        let base = [10.0, -14.0 + high - reach - 30.0 * lean, -20.0];
        run(&mut s, "sketch.create", json!({"plane": {"origin": base, "x_dir": [1, 0, 0], "y_dir": [0, 1.0 / long, -lean / long]}, "name": "Q"}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [major, 0], "minor_radius": minor}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 60, "operation": "cut"}));
        // what stands over the mouth, in 10,000 strips along the wall
        let strip = high / 10_000.0;
        let open: f64 = (0..10_000)
            .map(|i| {
                let up = (f64::from(i) + 0.5) * strip;
                let at = (reach - high + up) / reach;
                2.0 * major * (1.0 - at * at).sqrt() * up * strip
            })
            .sum();
        let (added, want) = (chamfered(&mut s), CHAMFER - open);
        assert!((added - want).abs() < 1e-5, "{high} {lean}: {added} against {want}");
    }
}

/// An oval hole at an angle whose mouth ends 0.05 short of a chamfer, on a part 100 and 200 long: the
/// chamfer does not touch it, however far aside the hole has moved further down in a longer part.
#[test]
fn a_chamfer_clear_of_an_oval_hole_at_an_angle_builds_on_a_long_part() {
    for length in [100, 200] {
        let chamfer = json!({"edges": [[3, -10, 10]], "distance": 2.5});
        let made = [false, true].map(|chamfer_first| {
            let mut s = Session::default();
            run(
                &mut s,
                "solid.box",
                json!({"corner": [0, -30, 0], "length": length, "width": 30, "height": 10, "operation": "new", "body_name": "S"}),
            );
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": length, "width": 10, "height": 12, "operation": "join"}));
            if chamfer_first {
                run(&mut s, "solid.chamfer", chamfer.clone());
            }
            run(
                &mut s,
                "solid.box",
                json!({"corner": [30.6449, -13.9742, 7.5558], "length": 2.9592, "width": 2.0009, "height": 40, "operation": "cut"}),
            );
            run(
                &mut s,
                "sketch.create",
                json!({"plane": {"origin": [19.4435, -0.137925, -20], "x_dir": [1, 0, 0], "y_dir": [0, 0.920198, 0.391452]}, "name": "Q"}),
            );
            run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [0.3693, 0], "minor_radius": 0.322}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 90, "operation": "cut"}));
            if !chamfer_first {
                run(&mut s, "solid.chamfer", chamfer.clone());
            }
            volume(&mut s)
        });
        assert!((made[0] - made[1]).abs() < 1e-5, "{length}: {made:?}");
    }
}

/// An oval hole at an angle through a short pin that a chamfer covers is never filled, however long
/// the part and however far aside the hole has moved below the face. Its way isn't known, so the
/// chamfer leaves the whole pin open: over a foot of radius 0.7 whose middle is 2 from the wall, where
/// the chamfer is 2 high.
#[test]
fn a_chamfer_over_a_pin_with_an_oval_hole_at_an_angle_leaves_the_pin_open_on_a_long_part_too() {
    for length in [40, 100, 300] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": length, "width": 30, "height": 10, "operation": "new", "body_name": "S"}));
        run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": length, "width": 10, "height": 12, "operation": "join"}));
        run(&mut s, "solid.box", json!({"corner": [25, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
        run(&mut s, "solid.cylinder", json!({"radius": 0.7, "height": 1.4, "base": [10, -12, 9], "axis": [0, 0, 1], "operation": "join"}));
        // along (0.6, 0, 0.8), through the middle of the pin's foot
        run(&mut s, "sketch.create", json!({"plane": {"origin": [-8, -12, -14], "x_dir": [0.8, 0, -0.6], "y_dir": [0, 1, 0]}, "name": "Q"}));
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [0.3, 0], "minor_radius": 0.2}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 60, "operation": "cut"}));
        // 8 for each unit along the wall, less what stands over the 0.2 of the cut-out inside it
        let want = 8.0 * f64::from(length) - 3.0 * 0.2 * 0.2 / 2.0 - PI * 0.49 * 2.0;
        let added = chamfered(&mut s);
        assert!((added - want).abs() < 1e-5, "{length}: {added} against {want}");
    }
}

/// A block that stands on the floor over half of a round hole at an angle: the chamfer that covers
/// both builds, open straight over the block and the other half of the hole's mouth. The mouth is 0.5
/// wide each way along the wall, the block 1 by 1.6, and the middle of both is 2 from the wall, where
/// the chamfer is 2 high.
#[test]
fn a_chamfer_over_a_block_that_covers_half_of_a_hole_at_an_angle_builds() {
    for lean in [0.035_f64, 0.18] {
        let mut s = Session::default();
        step(&mut s);
        slanted(&mut s, [10.0, 2.0, lean], 0.5);
        run(&mut s, "solid.box", json!({"corner": [10, -12.8, 10], "length": 1, "width": 1.6, "height": 0.5, "operation": "join"}));
        let half = 0.5 * PI * 0.25 * (1.0 + lean * lean).sqrt();
        let (added, want) = (chamfered(&mut s), CHAMFER - 2.0 * (1.6 + half));
        assert!((added - want).abs() < 1e-5, "{lean}: {added} against {want}");
    }
}

/// The same with a thin pin that stands in the hole, clear of its rim on the floor: it grows out of
/// the hole's wall further down. The chamfer is open straight over the whole mouth, 1 wide each way
/// along the wall, and the pin in it.
#[test]
fn a_chamfer_over_a_pin_that_stands_in_a_hole_at_an_angle_builds() {
    for lean in [0.2_f64, -0.2] {
        let mut s = Session::default();
        step(&mut s);
        slanted(&mut s, [10.0, 2.0, lean], 1.0);
        run(&mut s, "solid.cylinder", json!({"radius": 0.3, "height": 7.5, "base": [10, -12, 3], "axis": [0, 0, 1], "operation": "join"}));
        let open = PI * (1.0 + lean * lean).sqrt() * 2.0;
        let (added, want) = (chamfered(&mut s), CHAMFER - open);
        assert!((added - want).abs() < 1e-5, "{lean}: {added} against {want}");
    }
}

/// A blind hole at an angle that runs on into a wall 9 high, under a chamfer of 14 that reaches past
/// the wall's top. Alone it stays open along its own way, as with the chamfer made first. With a pin
/// that stands in its mouth on the floor the chamfer is refused: cut along that way the opening would
/// take out what belongs over the pin.
#[test]
fn a_hole_at_an_angle_from_the_floor_into_the_wall_is_not_cut_through_a_pin_in_it() {
    let part = |chamfer_first: bool, pin: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -60, -22], "length": 100, "width": 72, "height": 22, "operation": "new", "body_name": "S"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 12, "height": 9, "operation": "join"}));
        let chamfer = json!({"edges": [[3, 0, 0]], "distance": 14});
        if chamfer_first {
            run(&mut s, "solid.chamfer", chamfer.clone());
        }
        run(&mut s, "solid.cylinder", json!({"radius": 0.8, "height": 60, "base": [47, -1.85, -1], "axis": [0.15, 0.45, 1], "operation": "cut"}));
        if pin {
            run(&mut s, "solid.cylinder", json!({"radius": 0.45, "height": 1.3, "base": [47.15, -1.55, -1], "axis": [0, 0, 1], "operation": "join"}));
        }
        if !chamfer_first {
            s.execute("solid.chamfer", &chamfer).ok()?;
        }
        Some(volume(&mut s))
    };
    let (made, want) = (part(false, false).unwrap(), part(true, false).unwrap());
    assert!((made - want).abs() < 1e-5, "{made} against {want}");
    assert!(part(false, true).is_none(), "built through the pin");
}
