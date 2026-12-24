use super::*;
use solidcraft_derive::json;

/// A block with a wall that leans over its floor, and a tube on the floor beside the wall's foot
/// whose tip pokes out of a fillet of 3.672 there, with two bores right through the part. The
/// fillet would lose the tip and says so. Until it did, it was built with the wall carried on past
/// its foot instead, which filled both bores from there up to the floor: 1.03 mm³ of it below the
/// floor, where a fillet adds nothing.
#[test]
fn a_fillet_over_a_tube_leaves_nothing_in_its_bores() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [0, 0], [0, 22], [-5.2, 22], [-10, 10], [-30, 10]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
    let tube = |s: &mut Session| {
        run(s, "solid.cylinder", json!({"radius": 0.628, "height": 1.0544, "base": [8.7405, -11.8487, 9], "axis": [0, 0, 1], "operation": "join"}));
        for x in [8.4265, 9.0545] {
            run(s, "solid.cylinder", json!({"radius": 0.1884, "height": 65, "base": [x, -11.8487, -5], "axis": [0, 0, 1], "operation": "cut"}));
        }
    };
    tube(&mut s);
    let before = volume(&mut s);
    let said = s.execute("solid.fillet", &json!({"edges": [[3, -10, 10]], "radius": 3.672})).unwrap_err().to_string();
    assert!(said.contains("boss inside its band"), "{said}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
}

/// A wall leaning 50° over a floor, and a hole right through the floor whose cut ends 1 above it,
/// so it nicks the wall too. A chamfer of 2 along the wall's foot runs over the hole and keeps it
/// open: the chamfer adds its own triangle less the hole's column through it. While it is built,
/// material reaches below the floor and is trimmed off again, which is no reason to refuse it.
#[test]
fn a_chamfer_over_a_hole_that_nicks_the_wall_is_built() {
    let mut s = Session::default();
    let lean = 50_f64.to_radians();
    let top = [-10.0 * lean.det_cos(), 10.0 * lean.det_sin()];
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-25, -12], [25, -12], [25, top[1]], top, [0, 0], [-25, 0]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "B"}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 15, "base": [12, -1.25, -14], "axis": [0, 0, 1], "operation": "cut"}));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": 2}));
    // the hole's column in strips across it, each `y` from the foot: up to the wall, or to the
    // chamfer, whichever is lower
    let strips = 20_000_u32;
    let column: f64 = (0..strips)
        .map(|i| {
            let across = (f64::from(i) + 0.5) / f64::from(strips) - 0.5;
            let y = 1.25 - across;
            let height = (y * lean.det_tan()).min((2.0 - y) * lean.det_sin() / (1.0 - lean.det_cos()));
            2.0 * (0.25 - across * across).sqrt() * height / f64::from(strips)
        })
        .sum();
    let added = volume(&mut s) - before;
    let expected = 0.5 * 2.0 * 2.0 * lean.det_sin() * 30.0 - column;
    assert!((added - expected).abs() < 1e-4, "{added} against {expected}");
}

/// `chamfer-filled-tube-bore-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`):
/// the block under a wall that leans over its floor, with a tube of radius 0.5 standing 0.2 above
/// the floor, a bore of radius 0.25 from 5 below the floor up through the wall, and a chamfer of
/// 3, which filled the bore under the floor with no error. Opened, it is shown as saved. The
/// rebuild says it came out differently and keeps the saved one. Undo shows the rebuild: the
/// chamfer refused, and the part as it was before it.
#[test]
fn a_chamfer_0_70_0_filled_a_bore_with_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-filled-tube-bore-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    // the block and its wall, 444 mm² in section, with the tube and less the bore: 5 of it below
    // the floor, 0.2 in the tube, and from where it meets the wall (3 up for each 1 out, at its
    // axis) to the top
    let (bore, tube) = (PI * 0.0625, PI * 0.25 * 0.2);
    let before = 444.0 * 40.0 + tube - bore * (5.0 + 0.2 + 12.0 - 3.0);
    assert!(saved - before > 150.0, "saved with its chamfer: {saved} against {before}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert_eq!(errors.len(), 1, "the chamfer is refused: {errors:?}");
    let rebuilt = volume(&mut s);
    assert!((rebuilt - before).abs() < 1e-5, "{rebuilt} against {before}");
}

/// A block 40 x 30 x 10 with a wall 10 thick along one side, a hole cut into the floor from 0.4193
/// below it and a pin 0.393 above it, both under a round of 4 along the wall's foot: the pin ends
/// below the round's lowest point over it (0.895 above the floor), so the part is the block and
/// wall, plus the round's `(1 - pi/4) 16` along 40, less the hole: its disc below the floor, and
/// above it the column up to the round, `4 - sqrt(16 - u^2)` high at `u` from the round's contact
/// line, summed in strips across the hole.
fn holed_part_with_a_round() -> f64 {
    let (r, centre) = (1.3317_f64, 14.0 - 12.4932);
    let strips = 20_000_u32;
    let above: f64 = (0..strips)
        .map(|i| {
            let t = r * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
            let u = centre + t;
            let height = 4.0 - (16.0 - u * u).sqrt();
            2.0 * (r * r - t * t).sqrt() * height * 2.0 * r / f64::from(strips)
        })
        .sum();
    12000.0 + 4800.0 + (1.0 - PI / 4.0) * 16.0 * 40.0 - PI * r * r * (10.0 - 9.5807) - above
}

/// The round was built with the flat face carried on, and what it adds was kept over the face's
/// outline alone, which the pin's foot is a hole in: above the pin it was missing, 1.440 mm³,
/// with no error (#38278).
#[test]
fn a_round_past_a_hole_runs_on_over_a_short_pin() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, -12.4932, 9.5807], "radius": 1.3317, "height": 20, "axis": "Z", "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [25.0815, -10.8572, 9], "radius": 0.6212, "height": 1.393, "axis": "Z", "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 4}));
    let (got, expected) = (volume(&mut s), holed_part_with_a_round());
    assert!((got - expected).abs() < 1e-4, "{got} against {expected}");
}

/// `fillet-hole-and-pin-lost-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// the part above, whose round 0.69.0 built with the hole filled in, as much material as with
/// neither hole nor pin. Opened, it is shown as saved. The rebuild says it came out differently
/// and keeps the saved one. Undo shows the rebuild: the hole open and the pin under the round.
#[test]
fn a_round_0_69_0_filled_a_hole_with_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-hole-and-pin-lost-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    let plain = 12000.0 + 4800.0 + (1.0 - PI / 4.0) * 16.0 * 40.0;
    assert!((saved - plain).abs() < 1e-5, "{saved} against {plain}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (rebuilt, expected) = (volume(&mut s), holed_part_with_a_round());
    assert!((rebuilt - expected).abs() < 1e-4, "{rebuilt} against {expected}");
}

/// A floor 60 x 30 x 10 under a wall 10 thick and 14 high, a hole of radius 0.86 right through the
/// floor, and a pin of radius 1 standing 0.25 above it, both inside a round of 4.5 along the
/// wall's foot (the hole reaches 3.16 from the wall and the pin 2.3). With `cone`, a cone of radius
/// 0.6 stands beside them 4 from the wall, 2.5 high and 0.3 at its top, and pokes out of the round.
fn floor_with_a_hole_and_a_pin(s: &mut Session, cone: bool) {
    run(s, "solid.box", json!({"corner": [0, -30, 0], "length": 60, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
    run(s, "solid.box", json!({"corner": [0, -10, 10], "length": 60, "width": 10, "height": 14, "operation": "join"}));
    run(s, "solid.cylinder", json!({"base": [50, -12.3, -2], "radius": 0.86, "height": 30, "axis": [0, 0, 1], "operation": "cut"}));
    run(s, "solid.cylinder", json!({"base": [17, -11.3, 9], "radius": 1, "height": 1.25, "axis": [0, 0, 1], "operation": "join"}));
    if cone {
        run(s, "solid.cone", json!({"base": [35, -14, 10], "axis": [0, 0, 1], "radius": 0.6, "top_radius": 0.3, "height": 2.5, "operation": "join"}));
    }
}

/// That part with its round, whatever stands under the round and is covered by it. The round is
/// `4.5 - sqrt(20.25 - u^2)` high at `u` from its contact line, which runs 4.5 from the wall.
///
/// - Floor and wall: 60 x 30 x 10 + 60 x 10 x 14 = 26400.
/// - The round: (1 - pi/4) 20.25 x 60 = 260.7412.
/// - Less the hole: pi 0.86^2 x 10 = 23.2352 in the floor and 1.4078 above it, up to the round.
/// - The cone above the round: 1.6073.
///
/// So 26636.0982, and 26637.7056 with the cone. The pin, 0.25 high, stands where the round is
/// 0.574 high or more. The outline with the pin's foot open lost what lies over the pin, 3.4519.
fn floor_with_its_round(cone: bool) -> f64 {
    let round = |u: f64| if u > 0.0 { 4.5 - (20.25 - u * u).sqrt() } else { 0.0 };
    let strips = 20_000_u32;
    let above_hole: f64 = (0..strips)
        .map(|i| {
            let t = 0.86 * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
            2.0 * (0.86 * 0.86 - t * t).sqrt() * round(2.2 + t) * 2.0 * 0.86 / f64::from(strips)
        })
        .sum();
    // the cone in rings and turns about its axis, which stands 0.5 inside the contact line
    let (rings, turns) = (600_u32, 600_u32);
    let mut above_round = 0.0;
    for i in 0..rings {
        let from_axis = 0.6 * (f64::from(i) + 0.5) / f64::from(rings);
        let height = 2.5_f64.min((0.6 - from_axis) / 0.3 * 2.5);
        for j in 0..turns {
            let turn = 2.0 * PI * (f64::from(j) + 0.5) / f64::from(turns);
            let clear = (height - round(0.5 + from_axis * turn.det_sin())).max(0.0);
            above_round += clear * from_axis * (0.6 / f64::from(rings)) * (2.0 * PI / f64::from(turns));
        }
    }
    26400.0 + (1.0 - PI / 4.0) * 20.25 * 60.0 - PI * 0.86 * 0.86 * 10.0 - above_hole + if cone { above_round } else { 0.0 }
}

/// A step on the pin, radius 0.5 and 0.3 high, is under the round as well: the round runs on over
/// both. The shoulder round the step is a face of two loops, for which the pin was once taken for
/// a bored one, and with the cone's foot closed beside it the round was built 3.45 mm³ too small,
/// with no error (#38278). It runs on over a pin with a round of 0.1 at its foot as well: without the
/// cone, 0.70.0 built that part 4.69 mm³ too small, a hollow as wide as the foot's round.
#[test]
fn a_round_past_a_hole_runs_on_over_a_stepped_pin() {
    for (cone, by_hand) in [(true, 26637.7056), (false, 26636.0982)] {
        let expected = floor_with_its_round(cone);
        assert!((expected - by_hand).abs() < 1e-4, "{expected} against {by_hand}");
        for stepped in [true, false] {
            let mut s = Session::default();
            floor_with_a_hole_and_a_pin(&mut s, cone);
            if stepped {
                run(
                    &mut s,
                    "solid.cylinder",
                    json!({"base": [17, -11.3, 10.25], "radius": 0.5, "height": 0.3, "axis": [0, 0, 1], "operation": "join"}),
                );
            } else {
                run(&mut s, "solid.fillet", json!({"edges": [[17, -12.3, 10]], "radius": 0.1}));
            }
            run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 4.5}));
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-3, "cone {cone}, stepped {stepped}: {got} against {expected}");
        }
    }
}

/// The pin bored from its top to 0.1 above the floor: its foot is not closed, for the bore would
/// be filled, so the round would have a hollow above it. With the cone's foot closed beside it,
/// nothing else stops the round, so it is refused with that reason and the part stays as it was.
#[test]
fn a_round_over_a_bored_pin_beside_a_plain_one_is_refused() {
    let mut s = Session::default();
    floor_with_a_hole_and_a_pin(&mut s, true);
    run(&mut s, "solid.cylinder", json!({"base": [17, -11.3, 10.1], "radius": 0.5, "height": 1, "axis": [0, 0, 1], "operation": "cut"}));
    let before = volume(&mut s);
    let said = s.execute("solid.fillet", &json!({"edges": [[3, -10, 10]], "radius": 4.5})).unwrap_err().to_string();
    assert!(said.contains("would leave a hollow above that boss"), "{said}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
}

/// A bored pin that stands out of the round is no reason to refuse it: radius 0.6 and 8 high, on
/// the round's contact line, its bore of radius 0.3 ending 0.15 above the floor, where the round is
/// 0.04 high at most. A plain pin of radius 1 and 3 high stands clear of the round, so its foot is
/// closed and the bored one's is not. Floor, wall, round and hole are 26636.0982, the pins add
/// 3 pi, and pi 0.36 x 8 less the bore's pi 0.09 x 7.85, less 0.0057 of it that lies in the round:
/// 26652.3456, as 0.70.0 built it.
#[test]
fn a_round_beside_a_bored_pin_that_stands_out_of_it_is_built() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 60, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 60, "width": 10, "height": 14, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [50, -12.3, -2], "radius": 0.86, "height": 30, "axis": [0, 0, 1], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [17, -14.5, 9], "radius": 0.6, "height": 9, "axis": [0, 0, 1], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [17, -14.5, 10.15], "radius": 0.3, "height": 20, "axis": [0, 0, 1], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [35, -22, 9], "radius": 1, "height": 4, "axis": [0, 0, 1], "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 4.5}));
    let got = volume(&mut s);
    assert!((got - 26652.3456).abs() < 1e-3, "{got}");
}
