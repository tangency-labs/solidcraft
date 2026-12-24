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
/// front, which cuts it off. SolidCraft 0.70.0 built the first two; main refused them for the
/// material behind the wall's plane. In the last two the rounds touch 0.003 and 0.001 behind that
/// plane, and 0.70.0 built them 14.9 and 2.9 mm³ short: it read the foot's round against the wall
/// there, not against the round it touches, and carried the wall on instead.
#[test]
fn both_edges_of_a_low_step_are_rounded_where_the_rounds_meet() {
    for (w, h, r) in [(1.742_f64, 7.558_f64, 4.355_f64), (2.409, 6.598, 4.818), (1.107, 4.857, 2.595), (0.278, 2.067, 1.079)] {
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

/// A low step with a hole of radius 0.17 down through its wall, both long edges of the wall rounded
/// by 7.307 at once. The top edge's round leaves 0.421 of the flat wall. The round at the foot would
/// fill part of the hole, so it isn't built with the floor carried on. Nor is it with the wall
/// carried on: that kept only the 0.421 beside the flat wall and lost 72.3 mm³ with no message.
#[test]
fn a_step_s_foot_is_not_rounded_only_as_high_as_its_flat_wall() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "body_name": "A"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 8.114, 10], "length": 30, "width": 11.886, "height": 7.728, "operation": "join", "targets": ["A"]}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 0.17, "height": 60, "base": [17, 8.728, -20], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
    );
    let before = volume(&mut s);
    let said = s.execute("solid.fillet", &json!({"edges": [[5, 8.114, 10], [5, 8.114, 17.728]], "radius": 7.307})).unwrap_err().to_string();
    assert!(said.contains("larger than the faces beside its edges allow"), "{said}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
}

/// `fillet-filled-slot-behind-step-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --save`): a low step with a slot 5.664 long and 0.393 wide down from 0.977 above the floor,
/// 0.55 behind the wall, and both long edges of the wall rounded by 8.378 at once. The top edge's
/// round leaves 0.18 of the flat wall, and the slot lies beside that round. The round at the foot
/// filled 6.19 mm³ of it with no error: the check for that looked only as deep behind the wall as
/// the top round ends. Opened, it is shown as saved, and the rebuild says it came out differently.
/// Undo shows the rebuild: the fillet refused, and the part with its slot open.
#[test]
fn a_slot_beside_a_step_s_top_round_is_not_filled() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-filled-slot-behind-step-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    // the block and the step, less the slot from its floor to the step's top
    let before = 30.0 * 20.0 * 10.0 + 30.0 * 18.027 * 8.558 - 5.664 * 0.393 * (18.558 - 10.977);
    assert!(before - saved > 300.0, "saved with its fillet: {saved} against {before}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert_eq!(errors.len(), 1, "the fillet is refused: {errors:?}");
    let rebuilt = volume(&mut s);
    assert!((rebuilt - before).abs() < 1e-6, "{rebuilt} against {before}");
}

/// The same step with its top sloped along the wall, 5.23 high at one end and 8.371 at the other,
/// both long edges of the wall rounded by 3.598: the round at the foot rolls on over the top edge's
/// round, which rises along it. 10323.685 mm³ is the volume under a ball of that radius rolled along
/// the step's foot, summed over a grid of 2800 by 600 (its own error is under 0.1). SolidCraft 0.70.0
/// carried the wall on, kept the round only as high as its flat part, and was 30 mm³ short.
#[test]
fn a_sloped_step_s_foot_is_rounded_onto_the_round_above_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-0.921, 0, 0], "length": 20.921, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [30, 10], [30, 18.371], [0, 15.23]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 20, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 5, 10], [0, 5, 15.7535]], "radius": 3.598}));
    let built = volume(&mut s);
    assert!((built - 10_323.685).abs() < 0.15, "{built}");
}

/// A hole of radius 0.294 down through a low step 0.361 behind its wall, both long edges of the wall
/// rounded by 6.252. The round at the foot can't be built with the floor carried on, and with the
/// wall carried on it was kept only beside the wall's flat part, 25.4 mm³ too much with no message.
/// It is refused, and the part stays as it was.
#[test]
fn a_hole_beside_a_step_s_top_round_does_not_cut_the_foot_s_round_off() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "body_name": "A"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 7.451, 10], "length": 30, "width": 12.549, "height": 8.243, "operation": "join", "targets": ["A"]}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 0.294, "height": 60, "base": [17, 8.106, -20], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
    );
    let before = volume(&mut s);
    assert!(s.execute("solid.fillet", &json!({"edges": [[5, 7.451, 10], [5, 7.451, 18.243]], "radius": 6.252})).is_err());
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
}
