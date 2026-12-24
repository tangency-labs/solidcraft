use super::*;
use solidcraft_derive::json;

/// A block with a wall that leans over its floor, and a tube on the floor beside the wall's foot
/// whose tip pokes 0.0544 out of the floor, with two bores right through the part. A fillet of
/// 3.672 along the foot runs over the tube. The tube keeps its own shape there: its tip stays
/// whole, nothing lies on top of it, and both bores stay open. Built with the wall carried on past
/// its foot, the fillet once filled both bores from there up to the floor, 1.03 mm³ of it.
///
/// By hand: the fillet adds its section times its length, less what of that lies inside the tube's
/// outer circle.
#[test]
fn a_fillet_over_a_tube_leaves_nothing_in_its_bores() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [0, 0], [0, 22], [-5.2, 22], [-10, 10], [-30, 10]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
    let (tube, bore, tip) = (0.628_f64, 0.1884_f64, 0.0544);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": tube, "height": 1.0 + tip, "base": [8.7405, -11.8487, 9], "axis": [0, 0, 1], "operation": "join"}),
    );
    for x in [8.4265, 9.0545] {
        run(&mut s, "solid.cylinder", json!({"radius": bore, "height": 65, "base": [x, -11.8487, -5], "axis": [0, 0, 1], "operation": "cut"}));
    }
    // the block's section by its corners is 391.2 mm², and the bores run from its underside to the
    // tube's top
    let bores = 2.0 * PI * bore * bore;
    let before = 391.2 * 40.0 + PI * tube * tube * tip - bores * (10.0 + tip);
    let built = volume(&mut s);
    assert!((built - before).abs() < 1e-5, "{built} against {before}");

    run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 3.672}));
    // the wall goes 4.8 out for each 12 up: `turn` is what the fillet's arc turns through, and
    // `reach` is how far from the foot it touches the floor
    let r = 3.672_f64;
    let slope = (4.8_f64 * 4.8 + 12.0 * 12.0).sqrt();
    let turn = (4.8 / slope).det_acos();
    let reach = r * (12.0 / slope) / (1.0 + 4.8 / slope);
    let section = reach * r - r * r * turn / 2.0;
    // the fill over the tube, in strips along the wall, each `y` from the foot
    let strips = 20_000_u32;
    let over_tube: f64 = (0..strips)
        .map(|i| {
            let across = tube * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
            let y = 1.8487 + across;
            let height = r - (r * r - (reach - y) * (reach - y)).sqrt();
            height * 2.0 * (tube * tube - across * across).sqrt() * 2.0 * tube / f64::from(strips)
        })
        .sum();
    let expected = before + 40.0 * section - over_tube;
    let filleted = volume(&mut s);
    assert!((filleted - expected).abs() < 1e-5, "{filleted} against {expected}");

    // only what is inside a column of 0.6 around the tube's axis, which holds both bores: the tube
    // up to its own top less the bores, so nothing in them, nothing on the tip, and none of it gone
    run(&mut s, "solid.cylinder", json!({"radius": 0.6, "height": 13, "base": [8.7405, -11.8487, -1], "axis": [0, 0, 1], "operation": "intersect"}));
    let (inside, column) = (volume(&mut s), (PI * 0.36 - bores) * (10.0 + tip));
    assert!((inside - column).abs() < 1e-6, "{inside} against {column}");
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

/// The step's wall is `h` high and stands `w` back from the block's front, and both its long edges
/// are rounded by `r` at once, 2 `r` being more than `h`: the top edge's round takes the wall's
/// upper part away, and the round at its foot rolls onto that round, behind the wall's plane. The
/// two circles touch halfway up, their centres 2 `r` apart. The foot's round runs past the block's
/// front, which cuts it off. SolidCraft 0.70.0 built these; main refused them for the material
/// behind the wall's plane.
#[test]
fn both_edges_of_a_low_step_are_rounded_where_the_rounds_meet() {
    for (w, h, r) in [(1.742_f64, 7.558_f64, 4.355_f64), (2.409, 6.598, 4.818)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [0, w, 10], "length": 30, "width": 20.0 - w, "height": h, "operation": "join", "targets": ["A"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[5, w, 10], [5, w, 10.0 + h]], "radius": r}));
        // the section over the floor in strips up the wall: where its front is, `y` from the
        // block's front
        let square = |x: f64| x * x;
        let top = w + r;
        let foot = top - (square(2.0 * r) - square(h - 2.0 * r)).sqrt();
        let strips = 200_000_u32;
        let section: f64 = (0..strips)
            .map(|i| {
                let z = h * (f64::from(i) + 0.5) / f64::from(strips);
                let front = if z < h / 2.0 { foot + (square(r) - square(z - r)).sqrt() } else { top - (square(r) - square(z - (h - r))).sqrt() };
                (20.0 - front.max(0.0)) * h / f64::from(strips)
            })
            .sum();
        let expected = 30.0 * (200.0 + section);
        let built = volume(&mut s);
        assert!((built - expected).abs() < 1e-3, "{built} against {expected}");
    }
}

/// The part of [`a_fillet_over_a_tube_leaves_nothing_in_its_bores`] with the wall's top edge
/// rounded by 3 first, so that the wall runs on into a face that turns back. The fillet over the
/// tube at the wall's foot adds what it adds there without that round: the tip stays whole and both
/// bores stay open.
#[test]
fn a_round_on_the_wall_s_top_does_not_let_the_bores_be_filled() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [0, 0], [0, 22], [-5.2, 22], [-10, 10], [-30, 10]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, -5.2, 22]], "radius": 3}));
    let (tube, bore, tip) = (0.628_f64, 0.1884_f64, 0.0544);
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": tube, "height": 1.0 + tip, "base": [8.7405, -11.8487, 9], "axis": [0, 0, 1], "operation": "join"}),
    );
    for x in [8.4265, 9.0545] {
        run(&mut s, "solid.cylinder", json!({"radius": bore, "height": 65, "base": [x, -11.8487, -5], "axis": [0, 0, 1], "operation": "cut"}));
    }
    // the wall goes 4.8 out for each 12 up, so the round at its top and the fillet at its foot turn
    // through the same angle, `turn`, and touch the two faces `half` times their radius from the edge
    let slope = (4.8_f64 * 4.8 + 12.0 * 12.0).sqrt();
    let turn = (4.8 / slope).det_acos();
    let half = (12.0 / slope) / (1.0 + 4.8 / slope);
    let bores = 2.0 * PI * bore * bore;
    let before = (391.2 - 9.0 * (half - turn / 2.0)) * 40.0 + PI * tube * tube * tip - bores * (10.0 + tip);
    let built = volume(&mut s);
    assert!((built - before).abs() < 1e-5, "{built} against {before}");

    run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 3.672}));
    let r = 3.672_f64;
    let reach = r * half;
    let section = r * r * (half - turn / 2.0);
    // the fill over the tube, in strips along the wall, each `y` from the foot
    let strips = 20_000_u32;
    let over_tube: f64 = (0..strips)
        .map(|i| {
            let across = tube * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
            let y = 1.8487 + across;
            let height = r - (r * r - (reach - y) * (reach - y)).sqrt();
            height * 2.0 * (tube * tube - across * across).sqrt() * 2.0 * tube / f64::from(strips)
        })
        .sum();
    let expected = before + 40.0 * section - over_tube;
    let filleted = volume(&mut s);
    assert!((filleted - expected).abs() < 1e-5, "{filleted} against {expected}");

    // inside a column of 0.6 around the tube's axis, which holds both bores: the tube up to its own
    // top less the bores, and nothing else
    run(&mut s, "solid.cylinder", json!({"radius": 0.6, "height": 13, "base": [8.7405, -11.8487, -1], "axis": [0, 0, 1], "operation": "intersect"}));
    let (inside, column) = (volume(&mut s), (PI * 0.36 - bores) * (10.0 + tip));
    assert!((inside - column).abs() < 1e-6, "{inside} against {column}");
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

/// A 3.30788 chamfer along the wall's foot, past a hole, a plain pin and a pin with a blind bore that
/// ends on the floor, both pins clear of the chamfer. Another face of the part has no point inside it
/// that the kernel finds, and closing the plain pin's foot asked for a point of every face, so the
/// part was refused (#38278). By hand: floor and wall `60 (40 x 12 + 10 x 14)`, the chamfer
/// `60 d^2 / 2`, the hole `pi r^2` times the floor's 12 and the chamfer's height at its axis, the pins
/// `pi r^2 h` each, less the bore over the floor: 37546.5459, as 0.70.0 built it.
#[test]
fn a_chamfer_beside_a_pin_with_a_blind_bore_is_built() {
    let pi = std::f64::consts::PI;
    let (d, hole, axis) = (3.30788_f64, 0.601846216_f64, 1.948989236_f64);
    let (plain, bored, bore) = (1.053985_f64, 1.249013_f64, 0.6245065_f64);
    let expected = 60.0 * (40.0 * 12.0 + 10.0 * 14.0) + 30.0 * d * d - pi * hole * hole * (12.0 + d - axis)
        + pi * plain * plain * 4.542394
        + pi * (bored * bored - bore * bore) * 4.797069;
    assert!((expected - 37546.5459).abs() < 1e-3, "{expected}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, -12], "length": 60, "width": 30, "height": 12, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, -12], "length": 60, "width": 10, "height": 12, "operation": "join", "targets": ["P"]}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 10, "height": 14, "operation": "join", "targets": ["P"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [6, -axis, -20], "radius": hole, "height": 40, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}),
    );
    for (name, x, y, radius, height) in [("B0", 14.0, -4.589886206, plain, 5.542394), ("B2", 26.0, -5.319076388, bored, 5.797069)] {
        run(
            &mut s,
            "solid.box",
            json!({"corner": [x - 2.0, y - 2.2, -2], "length": 4, "width": 4.4, "height": 2, "operation": "new", "body_name": name}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [x, y, -1], "radius": radius, "height": height, "axis": [0, 0, 1], "operation": "join", "targets": [name]}),
        );
        if name == "B2" {
            run(
                &mut s,
                "solid.cylinder",
                json!({"base": [x, y, -0.492427811], "radius": bore, "height": 40, "axis": [0, 0, 1], "operation": "cut", "targets": [name]}),
            );
        }
        run(&mut s, "solid.combine", json!({"target": "P", "tools": [name], "operation": "join"}));
    }
    run(&mut s, "solid.chamfer", json!({"edges": [[1.2, 0, 0]], "distance": d}));
    let got = volume(&mut s);
    assert!((got - expected).abs() < 1e-3, "{got} against {expected}");
}
