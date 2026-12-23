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
