use super::*;
use solidcraft_derive::json;

/// A block with a wall that leans over its floor, and a tube on the floor beside the wall's foot
/// whose tip pokes 0.0544 out of the floor, with two bores right through the part. A fillet of
/// 3.672 along the foot runs over the tube, up to 0.226 high there. The part is the one with the
/// fillet made first and the tube and its bores after it: the tube's tip stays whole, the fillet
/// fills the space above the tip where it is higher, and both bores stay open. Built with the wall
/// carried on past its foot, the fillet once filled both bores from there up to the floor, 1.03 mm³
/// of it, and after that it left the 0.037 mm³ above the tip empty.
///
/// By hand: the fillet adds its section times its length, less what of that lies in the tube, up to
/// the tube's tip, and less what of it lies over the bores.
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
    // the fill inside a circle of radius `about` round a point as far from the foot as the tube's
    // axis, above `from` over the floor, in strips along the wall, each `y` from the foot
    let strips = 20_000_u32;
    let over = |about: f64, from: f64| -> f64 {
        (0..strips)
            .map(|i| {
                let across = about * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
                let y = 1.8487 + across;
                let height = if y < reach { r - (r * r - (reach - y) * (reach - y)).sqrt() } else { 0.0 };
                let width = 2.0 * (about * about - across * across).sqrt();
                (height - from).max(0.0) * width * 2.0 * about / f64::from(strips)
            })
            .sum()
    };
    let above = |about: f64| over(about, tip) - 2.0 * over(bore, tip);
    let expected = before + 40.0 * section - over(tube, 0.0) + above(tube);
    let filleted = volume(&mut s);
    assert!((filleted - expected).abs() < 1e-5, "{filleted} against {expected}");

    // only what is inside a column of 0.6 around the tube's axis, which holds both bores: the tube
    // up to its own top and the fill above it, less the bores, so nothing in them
    run(&mut s, "solid.cylinder", json!({"radius": 0.6, "height": 13, "base": [8.7405, -11.8487, -1], "axis": [0, 0, 1], "operation": "intersect"}));
    let (inside, column) = (volume(&mut s), (PI * 0.36 - bores) * (10.0 + tip) + above(0.6));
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

/// #38286: a G2 fillet of 1.656 along the foot of a leaning wall, beside a plain hole of radius
/// 0.441 right through the floor and a larger one. It was refused while the fallback of a dropped
/// curve had to stay inside its surface's domain. The volume is 0.70.0's, which is also what the
/// fillet made first and the holes after it give.
#[test]
fn a_g2_fillet_beside_a_plain_hole_is_built() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 0], [0, 0], [0, 22], [-8.95013603768891, 22], [-10, 10], [-30, 10]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, -20, -5], "axis": [0, 0, 1], "radius": 2.657649590442057, "height": 47, "operation": "cut"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [15.72719781723696, -10.574786306446178, -5], "axis": [0, 0, 1], "radius": 0.4410502256943252, "height": 17.505735867791564, "operation": "cut"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 1.6556407605483192, "type": "curvature"}));
    let v = volume(&mut s);
    assert!((v - 16_338.962_711).abs() < 1e-4, "{v}");
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["bodies"][0]["faces"], 11);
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
/// tube at the wall's foot adds what it adds there without that round: the tip stays whole, the space
/// above it is filled up to the fillet, and both bores stay open.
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
    // the fill inside a circle of radius `about` round a point as far from the foot as the tube's
    // axis, above `from` over the floor, in strips along the wall, each `y` from the foot
    let strips = 20_000_u32;
    let over = |about: f64, from: f64| -> f64 {
        (0..strips)
            .map(|i| {
                let across = about * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
                let y = 1.8487 + across;
                let height = if y < reach { r - (r * r - (reach - y) * (reach - y)).sqrt() } else { 0.0 };
                let width = 2.0 * (about * about - across * across).sqrt();
                (height - from).max(0.0) * width * 2.0 * about / f64::from(strips)
            })
            .sum()
    };
    let above = |about: f64| over(about, tip) - 2.0 * over(bore, tip);
    let expected = before + 40.0 * section - over(tube, 0.0) + above(tube);
    let filleted = volume(&mut s);
    assert!((filleted - expected).abs() < 1e-5, "{filleted} against {expected}");

    // inside a column of 0.6 around the tube's axis, which holds both bores: the tube up to its own
    // top and the fill above it, less the bores
    run(&mut s, "solid.cylinder", json!({"radius": 0.6, "height": 13, "base": [8.7405, -11.8487, -1], "axis": [0, 0, 1], "operation": "intersect"}));
    let (inside, column) = (volume(&mut s), (PI * 0.36 - bores) * (10.0 + tip) + above(0.6));
    assert!((inside - column).abs() < 1e-6, "{inside} against {column}");
}

/// A block 30 x 20 x 10 with a step 7.728 high on it, its wall 8.114 from the front, and, where
/// `hole` says so, a hole of radius 0.17 right down through it with its axis that far from the front.
fn low_step(hole: Option<f64>) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "body_name": "A"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 8.114, 10], "length": 30, "width": 11.886, "height": 7.728, "operation": "join", "targets": ["A"]}),
    );
    if let Some(y) = hole {
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 0.17, "height": 60, "base": [17, y, -20], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
        );
    }
    s
}

/// The volume of [`low_step`] with its hole down through the step, before any fillet: the hole is
/// 10 + 7.728 long.
fn drilled_low_step() -> f64 {
    30.0 * (20.0 * 10.0 + 11.886 * 7.728) - PI * 0.17 * 0.17 * 17.728
}

/// Both long edges of [`low_step`] rounded by 7.307, which is more than half the step's height: the
/// top edge's round takes the wall away from 0.421 above the floor, and the round at its foot rolls
/// on over that round. Without a hole, and with one that comes out through the top round or the
/// step's top, the part is its section times its length, less the hole's column.
#[test]
fn both_rounds_of_a_low_step_are_whole_beside_a_hole() {
    // the circles' centres are 2 r apart, and they touch halfway: the height over `y`, from the
    // front, is the floor, the foot's round, the top's round, and the step's top in turn
    let r = 7.307_f64;
    let (top_y, top_z, foot_z) = (8.114 + r, 17.728 - r, 10.0 + r);
    let foot_y = top_y - (4.0 * r * r - (foot_z - top_z) * (foot_z - top_z)).sqrt();
    let height = |y: f64| {
        if y < foot_y {
            10.0
        } else if y < (foot_y + top_y) / 2.0 {
            foot_z - (r * r - (y - foot_y) * (y - foot_y)).sqrt()
        } else if y < top_y {
            top_z + (r * r - (top_y - y) * (top_y - y)).sqrt()
        } else {
            17.728
        }
    };
    let strips = 200_000_u32;
    let middle = |i: u32| (f64::from(i) + 0.5) / f64::from(strips);
    let section: f64 = (0..strips).map(|i| height(20.0 * middle(i)) * 20.0 / f64::from(strips)).sum();
    assert!((30.0 * section - 8555.8037).abs() < 1e-4, "{section}");
    for hole in [None, Some(9.6), Some(14.0)] {
        let column: f64 = hole.map_or(0.0, |y| {
            (0..strips)
                .map(|i| {
                    let across = 0.17 * (2.0 * middle(i) - 1.0);
                    height(y + across) * 2.0 * (0.17 * 0.17 - across * across).sqrt() * 0.34 / f64::from(strips)
                })
                .sum()
        });
        let mut s = low_step(hole);
        run(&mut s, "solid.fillet", json!({"edges": [[5, 8.114, 10], [5, 8.114, 17.728]], "radius": 7.307}));
        let (built, expected) = (volume(&mut s), 30.0 * section - column);
        assert!((built - expected).abs() < 1e-4, "{hole:?}: {built} against {expected}");
    }
}

/// #38511: [`low_step`] with its hole's mouth where the foot's round rolls on over the top one.
/// Built with the floor carried on, the foot's round fills the hole from the floor's height up.
/// Built with the wall carried on instead, it stopped where the flat wall does, 0.421 above the
/// floor, and 72.304 mm³ of the 8554.584 were missing with no message. Neither is the part asked
/// for (the section less the hole's column), so the fillet is refused and the part stays as it was.
#[test]
fn a_low_step_s_rounds_over_a_hole_are_refused_not_cut_short() {
    let mut s = low_step(Some(8.728));
    let before = drilled_low_step();
    assert!((volume(&mut s) - before).abs() < 1e-5);
    let made = s.execute("solid.fillet", &json!({"edges": [[5, 8.114, 10], [5, 8.114, 17.728]], "radius": 7.307}));
    assert!(made.is_err(), "built with {} mm³", volume(&mut s));
    assert!((volume(&mut s) - before).abs() < 1e-5, "the part is as it was: {}", volume(&mut s));
}

/// `fillet-low-step-bore-filled-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the part of the test above, whose fillet filled the hole from the floor's height up,
/// so that only its 10 below the floor are open. Opened, it is shown as saved. The rebuild says it
/// came out differently and keeps the saved one. Undo shows the rebuild: the fillet refused, and
/// the part as it was before it.
#[test]
fn a_low_step_0_69_0_filled_a_hole_in_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-step-bore-filled-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // 8555.8037 is the part without its hole, by the section in the test above that
    let saved = 8555.8037 - PI * 0.17 * 0.17 * 10.0;
    assert!((volume(&mut s) - saved).abs() < 1e-4, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-4, "kept: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert_eq!(errors.len(), 1, "the fillet is refused: {errors:?}");
    assert!((volume(&mut s) - drilled_low_step()).abs() < 1e-5, "{}", volume(&mut s));
}

/// The foot of a wall that leans over the floor by 130 degrees, rounded over a bore square to the
/// wall with its axis `d` up the wall from the foot. The floor carried on fills the bore behind the
/// wall, so the wall is carried on instead: the round is whole but for the bore, which was taken
/// for a round cut short, and the fillet was refused.
///
/// By hand, in the section with u up the wall from the foot and the round's circle touching the wall
/// at its reach `r / tan(65 degrees)`: the round adds 30 (reach r - r^2 (pi - 130 degrees) / 2), less
/// the bore's column through it, the integral over the bore's circle of
/// `r - sqrt(r^2 - (reach - u)^2)`, zero past the reach, by the midpoint rule.
#[test]
fn a_leaning_wall_s_foot_is_rounded_over_a_bore_through_the_wall() {
    let turn = 130.0_f64.to_radians();
    let (cos, sin) = (turn.det_cos(), turn.det_sin());
    for (r, bore, d) in [(6.0_f64, 0.5_f64, 1.5_f64), (6.0, 0.5, 2.0), (6.0, 1.0, 1.5), (10.0, 0.5, 1.5), (10.0, 0.5, 2.0), (10.0, 1.0, 1.5)] {
        let top = [-22.0 * cos, 22.0 * sin];
        let far = top[0] + 12.0;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
        let outline = [[-40.0, -12.0], [far, -12.0], [far, top[1]], top, [0.0, 0.0], [-40.0, 0.0]];
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "B"}));
        // from 3 behind the wall out along its normal
        let base = [8.0, -d * cos + 3.0 * sin, d * sin + 3.0 * cos];
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": bore, "height": 48, "base": base, "axis": [0, -sin, -cos], "operation": "cut", "targets": ["B"]}),
        );
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[3, 0, 0]], "radius": r}));
        let reach = r / (turn / 2.0).det_tan();
        let steps = 20_000_u32;
        let column: f64 = (0..steps)
            .map(|i| {
                let a = PI * (f64::from(i) + 0.5) / f64::from(steps);
                let short = (reach - (d - bore * a.det_cos())).max(0.0);
                (r - (r * r - short * short).sqrt()) * 2.0 * (bore * a.det_sin()).det_powi(2) * PI / f64::from(steps)
            })
            .sum();
        let expected = before + 30.0 * (reach * r - r * r * (PI - turn) / 2.0) - column;
        let built = volume(&mut s);
        assert!((built - expected).abs() < 1e-5, "{r} {bore} {d}: {built} against {expected}");
    }
}

/// `fillet-leaning-wall-bore-0.71.0.sc`, saved by SolidCraft 0.71.0 (`solidcraft-cli run --save`): the
/// part of the test above with a round of 6 over a bore of radius 0.5, 2 up the wall. Opened, it is
/// shown as saved, and the rebuild makes the same part, where the fillet could not be rebuilt.
#[test]
fn a_leaning_wall_s_round_over_a_bore_saved_by_0_71_0_is_rebuilt_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-leaning-wall-bore-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // by the sums of the test above, with the sketch's top corners at the 6 decimals they are saved with
    let saved = 33_482.773_019;
    assert!((volume(&mut s) - saved).abs() < 1e-4, "shown as 0.71.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{said}");
    // made again from its sketch on
    run(&mut s, "timeline.compute_all", json!({}));
    assert!((volume(&mut s) - saved).abs() < 1e-4, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Both long edges of a low step, rounded in one Fillet with a hole or slot beside the wall. The two
/// rounds meet on the wall, and the part is the plain step's section all along it, less the hole's
/// column up to that section. Rounding one side first gave another volume here, with no message.
///
/// By hand, with the wall at `w` and `h` high over the floor, and the radius `r`: the top round's
/// axis is `r` behind the wall and `r` under the top. The foot's round touches the floor and the top
/// round, so its axis is `sqrt((2 r)^2 - (2 r - h)^2)` in front of the other one and `r` over the
/// floor, and the two arcs meet halfway. The section and the hole's column are summed over y by the
/// midpoint rule.
#[test]
fn both_rounds_of_a_low_step_in_one_fillet_keep_their_volume_beside_a_hole() {
    // h, r, w, then the hole: half its width, its length along x (none: it is round), its middle in
    // y, and its lower end
    let steps = [
        (5.402_f64, 4.767_f64, 6.141_f64, 0.321_f64, None, 10.59_f64, -20.0_f64),
        (5.319, 3.44, 4.026, 0.266, None, 7.242, 9.347),
        (2.431, 1.975, 2.464, 0.379, None, 4.163, 9.577),
        (2.805, 1.848, 1.569, 0.663, Some(1.857_f64), 3.036, 9.645),
        (5.139, 4.405, 6.007, 0.561, Some(0.958), 10.288, 9.51),
    ];
    for (h, r, w, half, length, middle, low) in steps {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [0, w, 10], "length": 30, "width": 20.0 - w, "height": h, "operation": "join", "targets": ["A"]}));
        match length {
            None => run(
                &mut s,
                "solid.cylinder",
                json!({"radius": half, "height": 60, "base": [17, middle, low], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
            ),
            Some(length) => run(
                &mut s,
                "solid.box",
                json!({"corner": [10, middle - half, low], "length": length, "width": 2.0 * half, "height": 60, "operation": "cut", "targets": ["A"]}),
            ),
        };
        run(&mut s, "solid.fillet", json!({"edges": [[5, w, 10], [5, w, 10.0 + h]], "radius": r}));

        let top = w + r;
        let foot = top - (4.0 * r * r - (2.0 * r - h) * (2.0 * r - h)).sqrt();
        let arc = |y: f64| (r * r - y * y).max(0.0).sqrt();
        let over_floor = |y: f64| {
            if y >= top {
                h
            } else if y >= f64::midpoint(foot, top) {
                h - r + arc(top - y)
            } else if y > foot {
                r - arc(y - foot)
            } else {
                0.0
            }
        };
        let sum = |from: f64, to: f64, of: &dyn Fn(f64) -> f64| -> f64 {
            let steps = 20_000_u32;
            let step = (to - from) / f64::from(steps);
            (0..steps).map(|i| of(from + (f64::from(i) + 0.5) * step) * step).sum()
        };
        let section = 200.0 + sum(0.0, top, &over_floor) + (20.0 - top) * h;
        let column = sum(middle - half, middle + half, &|y| {
            let across = length.unwrap_or_else(|| 2.0 * (half * half - (y - middle) * (y - middle)).max(0.0).sqrt());
            across * (10.0 + over_floor(y) - low.max(0.0))
        });
        let (built, expected) = (volume(&mut s), 30.0 * section - column);
        assert!((built - expected).abs() < 1e-3, "{h} {r} {w}: {built} against {expected}");
    }
}

/// A wall lower than the round at its foot, with holes square to it: the wall leans over the floor
/// by `turn` degrees and is `high` long up from the foot, and each hole is a radius, how far up the
/// wall its axis is and how far along it.
struct LowWall<'a> {
    turn: f64,
    high: f64,
    round: f64,
    holes: &'a [[f64; 3]],
}

/// The part of #39498, saved by SolidCraft 0.71.0 as `fillet-low-wall-hole-ledge-0.71.0.sc`.
const LOW_WALL: LowWall<'static> =
    LowWall { turn: 120.0, high: 2.886_751_345_948_129, round: 10.0, holes: &[[0.306_385_493_277_781_75, 2.286_653_4, 19.0]] };

impl LowWall<'_> {
    /// The wall's top edge, across and up.
    fn top(&self) -> [f64; 2] {
        let turn = self.turn.to_radians();
        [-self.high * turn.det_cos(), self.high * turn.det_sin()]
    }

    /// The part with its holes 3 deep, and no fillet.
    fn drilled(&self) -> Session {
        let turn = self.turn.to_radians();
        let (cos, sin) = (turn.det_cos(), turn.det_sin());
        let top = self.top();
        let far = top[0].max(0.0) + 12.0;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
        let outline = [[-40.0, -12.0], [far, -12.0], [far, top[1]], top, [0.0, 0.0], [-40.0, 0.0]];
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "B"}));
        for &[radius, up, along] in self.holes {
            let base = [along, -up * cos + 3.0 * sin, up * sin + 3.0 * cos];
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": radius, "height": 48, "base": base, "axis": [0, -sin, -cos], "operation": "cut", "targets": ["B"]}),
            );
        }
        s
    }

    /// What the round adds, by hand. In the section its circle lies on the floor and touches the
    /// wall's top edge, so its centre is `round` up and `sqrt(round^2 - (round - height)^2)` before
    /// that edge. The round adds the quadrilateral of the point where it touches the floor, the
    /// foot, the top edge and the centre, less the circle's sector between the two points it
    /// touches, times 30. Of that, each hole takes its column: from the wall to the circle, summed
    /// over the hole in strips across the wall.
    fn added(&self) -> f64 {
        let turn = self.turn.to_radians();
        let (cos, sin) = (turn.det_cos(), turn.det_sin());
        let (r, [across, height]) = (self.round, self.top());
        let centre = across - (r * r - (r - height) * (r - height)).sqrt();
        let sector = r * r * ((r - height) / r).det_acos() / 2.0;
        let section = (across * r - centre * height - centre * r) / 2.0 - sector;
        let strips = 20_000_u32;
        let holes: f64 = self
            .holes
            .iter()
            .map(|&[radius, up, _]| {
                (0..strips)
                    .map(|i| {
                        let a = PI * (f64::from(i) + 0.5) / f64::from(strips);
                        let u = up - radius * a.det_cos();
                        // from the wall there to the centre, along the wall's normal and in all
                        let [y, z] = [centre + u * cos, r - u * sin];
                        let ahead = -y * sin - z * cos;
                        let to_the_round = ahead - (ahead * ahead - (y * y + z * z - r * r)).sqrt();
                        to_the_round * 2.0 * (radius * a.det_sin()).det_powi(2) * PI / f64::from(strips)
                    })
                    .sum::<f64>()
            })
            .sum();
        30.0 * section - holes
    }
}

/// #39498: a wall lower than its foot's round. Without a hole the round rolls on over the wall's top
/// edge. A hole in the wall made it run on as if the wall did, and end in a ledge at the wall's top:
/// 148.886 mm³ of round instead of 101.902 in the first part here. The hole now changes nothing but
/// its own column.
#[test]
fn a_hole_in_a_low_wall_does_not_change_its_foot_s_round() {
    for part in [
        LOW_WALL,
        LowWall { turn: 90.0, high: 6.0, round: 10.0, holes: &[[1.0, 3.0, 12.0]] },
        LowWall { turn: 110.0, high: 4.0, round: 8.0, holes: &[[0.5, 1.0, 5.0], [0.7, 2.9, 15.0], [0.3, 2.0, 25.0]] },
        LowWall { turn: 135.0, high: 2.0, round: 6.0, holes: &[[0.4, 1.0, 12.0]] },
    ] {
        let mut s = part.drilled();
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[2, 0, 0]], "radius": part.round}));
        let added = volume(&mut s) - before;
        assert!((added - part.added()).abs() < 1e-4, "{} degrees: {added} against {}", part.turn, part.added());
    }
}

/// #39498 with a hole wider at its mouth: a countersink, a chamfered rim, and counterbores shallow
/// and deep. What the round adds is open straight out of the mouth, so it is what it adds over a
/// plain hole as wide as the mouth.
#[test]
fn a_hole_wider_at_its_mouth_in_a_low_wall_is_open_to_that_width() {
    for (turn, wide, deep, cone) in
        [(90.0, 1.7, 0.7, true), (110.0, 1.15, 0.15, true), (90.0, 1.6, 0.1, false), (110.0, 1.6, 0.2, false), (90.0, 1.6, 1.5, false)]
    {
        let part = LowWall { turn, high: 6.0, round: 10.0, holes: &[[1.0, 3.0, 12.0]] };
        let (sin, cos) = (turn.to_radians().det_sin(), turn.to_radians().det_cos());
        let base = [12.0, -3.0 * cos + deep * sin, 3.0 * sin + deep * cos];
        let mut s = part.drilled();
        widen_mouth(&mut s, base, [0.0, -sin, -cos], [1.0, wide, deep], cone);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[2, 0, 0]], "radius": 10}));
        let added = volume(&mut s) - before;
        let mouth = [[wide, 3.0, 12.0]];
        let plain = LowWall { holes: &mouth, ..part }.added();
        assert!((added - plain).abs() < 1e-4, "{turn} degrees, {wide} wide, {deep} deep: {added} against {plain}");
    }
}

/// Widens a hole of radius `r` to `wide` over the last `deep` of its way out along `axis`, from
/// `base` on its axis: a cone, or a counterbore.
fn widen_mouth(s: &mut Session, base: [f64; 3], axis: [f64; 3], [r, wide, deep]: [f64; 3], cone: bool) {
    if cone {
        let cone = json!({"base": base, "axis": axis, "radius": r, "top_radius": wide, "height": deep, "operation": "cut", "targets": ["B"]});
        run(s, "solid.cone", cone);
    } else {
        let bore = json!({"base": base, "axis": axis, "radius": wide, "height": deep + 40.0, "operation": "cut", "targets": ["B"]});
        run(s, "solid.cylinder", bore);
    }
}

/// #39498 with the hole in the floor under the round: plain, countersunk (the part of the review:
/// 0.71.0 and 0.72.0 build it right) and counterbored. The round stands `r - sqrt(r^2 - y^2)` over
/// the floor `y` from where it touches it, and each hole takes that over its mouth, summed in strips.
#[test]
fn a_hole_in_the_floor_under_a_low_wall_s_round_is_open_to_its_mouth() {
    let r: f64 = 11.477;
    let part = LowWall { turn: 90.0, high: 6.097, round: r, holes: &[] };
    let contact = (r * r - (r - part.high) * (r - part.high)).sqrt();
    let at = 0.5 * contact;
    for (wide, deep, cone) in [(1.198, 0.0, false), (2.3, 1.102, true), (2.0, 0.1, false), (2.0, 2.0, false)] {
        let mut s = part.drilled();
        let bore = json!({"radius": 1.198, "height": 48, "base": [12, -at, -13], "axis": [0, 0, 1], "operation": "cut", "targets": ["B"]});
        run(&mut s, "solid.cylinder", bore);
        if deep > 0.0 {
            widen_mouth(&mut s, [12.0, -at, -deep], [0.0, 0.0, 1.0], [1.198, wide, deep], cone);
        }
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[2, 0, 0]], "radius": r}));
        let added = volume(&mut s) - before;
        let strips = 20_000_u32;
        let column: f64 = (0..strips)
            .map(|i| {
                let a = PI * (f64::from(i) + 0.5) / f64::from(strips);
                let y = contact - at - wide * a.det_cos();
                (r - (r * r - y * y).sqrt()) * 2.0 * (wide * a.det_sin()).det_powi(2) * PI / f64::from(strips)
            })
            .sum();
        let expected = part.added() - column;
        assert!((added - expected).abs() < 1e-4, "{wide} wide, {deep} deep: {added} against {expected}");
    }
}

/// [`LOW_WALL`] saved by SolidCraft 0.71.0 (`solidcraft-cli run --save`), its round with the ledge.
/// Opened, it is shown as saved, and the rebuild says it came out differently and keeps the saved
/// one. Undo shows the rebuild: the round over the wall's top edge.
#[test]
fn a_ledge_0_71_0_left_over_a_hole_in_a_low_wall_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-wall-hole-ledge-0.71.0.sc");
    let drilled = volume(&mut LOW_WALL.drilled());
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - drilled - 148.886).abs() < 1e-3, "as saved: {}", volume(&mut s) - drilled);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - drilled - 148.886).abs() < 1e-3, "kept: {}", volume(&mut s) - drilled);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let added = volume(&mut s) - drilled;
    assert!((added - LOW_WALL.added()).abs() < 1e-3, "{added} against {}", LOW_WALL.added());
}

/// The part of #39580: a wall that leans over the floor by 135 degrees and is 3.892 long, with a
/// hole of radius 0.964 square to it, and a chamfer of 8.354 on the wall's foot, longer than the wall.
fn low_wall_chamfered(chamfered: bool) -> Session {
    let chamfer = json!({"edges": [[2, 0, 0]], "distance": 8.354_408_082_430_478});
    low_wall(if chamfered { &["hole", "chamfer"] } else { &["hole"] }, &chamfer)
}

/// The low wall of [`low_wall_chamfered`] with the steps `steps` in turn, its hole or `chamfer`.
fn low_wall(steps: &[&str], chamfer: &serde_json::Value) -> Session {
    let mut s = Session::default();
    let top = 2.752_345_528_833_103_6;
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    let outline = [[-60.0, -12.0], [12.0 + top, -12.0], [12.0 + top, top], [top, top], [0.0, 0.0], [-60.0, 0.0]];
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "B"}));
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let base = [15.0, 3.834_301_201_226_921_3, -0.408_339_485_892_363_9];
    let hole = json!({"radius": 0.963_629_768_102_755_5, "height": 48, "base": base, "axis": [0, -half, half], "operation": "cut", "targets": ["B"]});
    for step in steps {
        match *step {
            "hole" => run(&mut s, "solid.cylinder", hole.clone()),
            _ => run(&mut s, "solid.chamfer", chamfer.clone()),
        };
    }
    s
}

/// What the chamfer of [`low_wall_chamfered`] adds, by hand: the section is the triangle of the foot
/// and the chamfer's two contacts, cut off at the wall's top. Of that times 30 the hole takes its
/// column: from the wall to the chamfer or to the level of the wall's top, whichever is nearer,
/// summed over the hole in strips across the wall.
fn low_wall_chamfer_adds() -> f64 {
    let (d, top, lean) = (8.354_408_082_430_478_f64, 2.752_345_528_833_103_6, std::f64::consts::FRAC_1_SQRT_2);
    // the triangle's height at the wall's far contact, and what is left of it over the wall's top
    let high = d * lean;
    let section = d * high / 2.0 * (1.0 - (1.0 - top / high).det_powi(2));
    let (radius, up) = (0.963_629_768_102_755_5_f64, (3.834_301_201_226_921_3 - 0.408_339_485_892_363_9) * lean);
    let slope = (PI / 8.0).det_tan();
    let strips = 20_000_u32;
    let hole: f64 = (0..strips)
        .map(|i| {
            let a = PI * (f64::from(i) + 0.5) / f64::from(strips);
            let u = up - radius * a.det_cos();
            let long = ((d - u) * slope).min((top - u * lean) / lean);
            long * 2.0 * (radius * a.det_sin()).det_powi(2) * PI / f64::from(strips)
        })
        .sum();
    30.0 * section - hole
}

/// #39580: a chamfer longer than the wall it is on is cut off level with the wall's top. A hole in
/// the wall made it run on as if the wall did, and end square to it: 609.430 mm³ instead of
/// 524.840.
#[test]
fn a_hole_in_a_low_wall_does_not_change_its_foot_s_chamfer() {
    let added = volume(&mut low_wall_chamfered(true)) - volume(&mut low_wall_chamfered(false));
    assert!((added - low_wall_chamfer_adds()).abs() < 1e-4, "{added} against {}", low_wall_chamfer_adds());
}

/// The part of [`low_wall_chamfered`] saved by SolidCraft 0.71.0 (`solidcraft-cli run --save`), its
/// chamfer with the square end. Opened, it is shown as saved, and the rebuild says it came out
/// differently and keeps the saved one. Undo shows the rebuild: the chamfer level with the wall's top.
#[test]
fn a_square_ended_chamfer_0_71_0_left_over_a_hole_in_a_low_wall_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-low-wall-hole-square-end-0.71.0.sc");
    let drilled = volume(&mut low_wall_chamfered(false));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - drilled - 609.430).abs() < 1e-3, "as saved: {}", volume(&mut s) - drilled);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - drilled - 609.430).abs() < 1e-3, "kept: {}", volume(&mut s) - drilled);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let added = volume(&mut s) - drilled;
    assert!((added - low_wall_chamfer_adds()).abs() < 1e-3, "{added} against {}", low_wall_chamfer_adds());
}

/// #39580 with two distances, and with a distance and an angle, either way round: the chamfer over
/// the hole is the one made before the hole, which is cut through it after.
#[test]
fn a_hole_in_a_low_wall_does_not_change_an_unequal_chamfer_at_its_foot() {
    for flip in [false, true] {
        for chamfer in [
            json!({"edges": [[2, 0, 0]], "distance": 8.354, "distance2": 6.5, "flip": flip}),
            json!({"edges": [[2, 0, 0]], "distance": 7.0, "angle": "25 deg", "flip": flip}),
        ] {
            let after = volume(&mut low_wall(&["hole", "chamfer"], &chamfer));
            let before = volume(&mut low_wall(&["chamfer", "hole"], &chamfer));
            assert!((after - before).abs() < 1e-4, "{chamfer:?}: {after} against {before}");
        }
    }
}

/// A wall 5.07 long that leans over the floor by 139.561 degrees, 40 wide, with two holes square to
/// it: a countersunk one whose mouth cuts the wall's top edge, and a counterbored one beside it.
/// `blend` is made on the wall's foot after the holes, or before them (`first`): then each hole is
/// cut through it straight out from its mouth.
fn countersunk_over_the_top(id: &str, blend: &serde_json::Value, first: bool) -> f64 {
    let mut s = Session::default();
    let top = [3.858_761_637_540_225, 3.288_595_235_757_645_3];
    let n = [-0.648_638_113_561_665_7, 0.761_096_969_929_038_4];
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    let outline = [[-60.0, -22.0], [top[0] + 12.0, -22.0], [top[0] + 12.0, top[1]], top, [0.0, 0.0], [-60.0, 0.0]];
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
    if first {
        run(&mut s, id, blend.clone());
    }
    // [along the edge, up the wall, radius, at the mouth, depth of the wide part, of the hole]
    for (cone, [x, up, r, wide, wide_deep, deep]) in
        [(true, [4.874, 2.754, 1.969, 2.699, 0.73, 1.781]), (false, [18.166, 3.299, 0.819, 1.287, 0.527, 3.38])]
    {
        let at = |out: f64| [x, up * n[1] + out * n[0], -up * n[0] + out * n[1]];
        let axis = [0.0, n[0], n[1]];
        let cut = |radius: f64, from: f64, height: f64| json!({"radius": radius, "height": height, "base": at(from), "axis": axis, "operation": "cut", "targets": ["B"]});
        run(&mut s, "solid.cylinder", cut(r, -deep, deep));
        if cone {
            let mut mouth = cut(r, -wide_deep, wide_deep);
            mouth["top_radius"] = json!(wide);
            run(&mut s, "solid.cone", mouth);
        } else {
            run(&mut s, "solid.cylinder", cut(wide, -wide_deep, wide_deep));
        }
        if first {
            run(&mut s, "solid.cylinder", cut(wide, 0.0, 30.0));
        }
    }
    if !first {
        run(&mut s, id, blend.clone());
    }
    volume(&mut s)
}

/// #39498: a countersink that cuts a wall's top edge does not make the wall shorter than the round at
/// its foot (the contact line is 4.631 up a wall of 5.07). Taken for a low wall, with a second hole
/// in it, its round came out 2.75 mm³ too small.
#[test]
fn a_countersink_over_a_wall_s_top_does_not_change_the_round_at_its_foot() {
    let radius = 4.631 * (139.561_f64.to_radians() / 2.0).det_tan();
    let round = json!({"edges": [[2, 0, 0]], "radius": radius});
    let (after, before) = (countersunk_over_the_top("solid.fillet", &round, false), countersunk_over_the_top("solid.fillet", &round, true));
    assert!((after - before).abs() < 1e-3, "{after} against {before}");
}

/// #39580: nor the chamfer there, 4.631 long, which came out 8.35 mm³ too small.
#[test]
fn a_countersink_over_a_wall_s_top_does_not_change_the_chamfer_at_its_foot() {
    let chamfer = json!({"edges": [[2, 0, 0]], "distance": 4.631});
    let after = countersunk_over_the_top("solid.chamfer", &chamfer, false);
    let before = countersunk_over_the_top("solid.chamfer", &chamfer, true);
    assert!((after - before).abs() < 1e-3, "{after} against {before}");
}

/// #39498: a wall with a round top, 24 high in the middle and with one straight edge, its foot, is no
/// low wall: a hole at an angle to it stays as it is and its foot is rounded by 3.4. The same with
/// the round face as the floor. The round made before the hole gives the same part.
#[test]
fn a_face_with_one_straight_edge_is_as_long_as_its_arc() {
    for floor in [false, true] {
        // across and up change places for the floor
        let at = |[x, y, z]: [f64; 3]| if floor { [x, z, y] } else { [x, y, z] };
        let part = |hole_first: bool| {
            let mut s = Session::default();
            let [length, width, height] = at([27.712_812_921, 48.0, 11.0]);
            let plate =
                json!({"corner": at([0.0, -40.0, -11.0]), "length": length, "width": width, "height": height, "operation": "new", "body_name": "P"});
            run(&mut s, "solid.box", plate);
            let disc = json!({"base": at([13.856_406_461, 8.0, 8.0]), "radius": 16, "height": 8, "axis": at([0.0, -1.0, 0.0]), "operation": "join", "targets": ["P"]});
            run(&mut s, "solid.cylinder", disc);
            let hole = json!({"base": at([20.0, 56.381_557_247, 24.521_208_6]), "radius": 1.2, "height": 120, "axis": at([0.0, -0.939_692_621, -0.342_020_143]), "operation": "cut", "targets": ["P"]});
            let round = json!({"edges": [[2.217_025_034, 0, 0]], "radius": 3.4});
            let steps = [("solid.cylinder", hole), ("solid.fillet", round)];
            for (id, params) in if hole_first { steps.to_vec() } else { steps.into_iter().rev().collect() } {
                run(&mut s, id, params);
            }
            volume(&mut s)
        };
        let (after, before) = (part(true), part(false));
        assert!((after - before).abs() < 1e-3, "floor {floor}: {after} against {before}");
        assert!((after - 19_702.311).abs() < 1e-2, "floor {floor}: {after}");
    }
}

/// What the blend `id` adds at the foot of a lip 6 high and 3 thick on a plate 1200 long is what it
/// adds without a hole, less the hole's column: with a recess 0.3 deep in the lip, and with a hole
/// through it. Both were refused as too shallow, which was measured by the plate.
fn holes_in_a_lip_on_a_long_plate(id: &str, blend: &serde_json::Value) {
    for from in [0.3, 5.0] {
        let part = |hole_first: bool| {
            let mut s = Session::default();
            let plate = json!({"corner": [0, -60, -20], "length": 1200, "width": 60, "height": 20, "operation": "new", "body_name": "B"});
            run(&mut s, "solid.box", plate);
            let lip = json!({"corner": [0, 0, -20], "length": 1200, "width": 3, "height": 26, "operation": "join", "targets": ["B"]});
            run(&mut s, "solid.box", lip);
            let hole = json!({"base": [600, from, 3], "radius": 2, "height": 60, "axis": [0, -1, 0], "operation": "cut", "targets": ["B"]});
            let steps = if hole_first { [("solid.cylinder", hole), (id, blend.clone())] } else { [(id, blend.clone()), ("solid.cylinder", hole)] };
            for (id, params) in steps {
                run(&mut s, id, params);
            }
            volume(&mut s)
        };
        let (after, before) = (part(true), part(false));
        assert!((after - before).abs() < 1e-3, "{from} deep: {after} against {before}");
    }
}

/// #39498: how shallow a hole may be goes by the hole and the round, not by how large the part is.
#[test]
fn a_shallow_hole_in_a_lip_on_a_long_plate_does_not_change_its_foot_s_round() {
    holes_in_a_lip_on_a_long_plate("solid.fillet", &json!({"edges": [[2, 0, 0]], "radius": 10}));
}

/// #39580: nor the chamfer there.
#[test]
fn a_shallow_hole_in_a_lip_on_a_long_plate_does_not_change_its_foot_s_chamfer() {
    holes_in_a_lip_on_a_long_plate("solid.chamfer", &json!({"edges": [[2, 0, 0]], "distance": 7.27}));
}

/// #39580: a shallow hole that leans 1 degree in a wall lower than its chamfer, up the wall and along
/// the edge. The chamfer filled it whole and said nothing. It is open as it is where it is
/// drilled after the chamfer; one that leans 4 degrees, which has no opening, is refused.
#[test]
fn a_chamfer_over_a_leaning_hole_does_not_fill_it() {
    let first = (
        json!([[-60, -20], [4.925_093, -20], [4.925_093, 4.369_363], [0, 4.369_363], [0, 0], [-60, 0]]),
        json!({"base": [123.491_5, 0.131_205, 2.106_403], "axis": [0, -0.999_848, -0.017_452], "radius": 0.836_199, "height": 60, "operation": "cut", "targets": ["B"]}),
        json!({"edges": [[6.7359, 0, 0]], "distance": 5.463_782}),
    );
    let last = (
        json!([[-60, -20], [1.971_403, -20], [1.971_403, 4.873_552], [0, 4.873_552], [0, 0], [-60, 0]]),
        json!({"base": [97.349_225, 0.044_419, 3.873_123], "axis": [0.017_452, -0.999_848, 0], "radius": 0.533_774, "height": 60, "operation": "cut", "targets": ["B"]}),
        json!({"edges": [[5.31, 0, 0]], "distance": 6.076_359, "angle": "23.3411 deg", "flip": true}),
    );
    // the first one's hole at 4 degrees, too far from square for an opening of its own
    let (section, mut hole, chamfer) = first.clone();
    hole["axis"] = json!([0, -0.997_564, -0.069_756]);
    let far = (section, hole, chamfer);
    for ((section, hole, chamfer), refused) in [(first, false), (last, false), (far, true)] {
        let wall = || {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
            run(&mut s, "sketch.line", json!({"points": section, "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 224.53, "operation": "new", "body_name": "B"}));
            s
        };
        let mut s = wall();
        run(&mut s, "solid.chamfer", chamfer.clone());
        let whole = volume(&mut s);
        run(&mut s, "solid.cylinder", hole.clone());
        let right = volume(&mut s);
        assert!(right < whole - 0.5);
        let mut s = wall();
        run(&mut s, "solid.cylinder", hole);
        let before = volume(&mut s);
        let made = s.execute("solid.chamfer", &chamfer);
        assert_eq!(made.is_err(), refused, "{made:?}");
        let after = volume(&mut s);
        let expected = if refused { before } else { right };
        assert!((after - expected).abs() < 1e-3, "{after} against {expected}");
    }
}

/// #39498: the opening the round has over a hole that leans by 0.3 degrees runs along the hole's axis,
/// not straight out of the wall (0.195 mm³ apart here), however shallow the hole is.
#[test]
fn the_opening_over_a_hole_that_leans_a_little_runs_along_its_axis() {
    let axis = [0.0, -0.999_986_292_247_427, -0.005_235_963_831_42];
    for deep in [0.262, 0.06] {
        let part = |hole_first: bool| {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
            let section = json!([[-60, -22], [3.963_051, -22], [3.963_051, 6.663_187], [0, 6.663_187], [0, 0], [-60, 0]]);
            run(&mut s, "sketch.line", json!({"points": section, "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 600, "operation": "new", "body_name": "B"}));
            let base = [308.892_169, -axis[1] * deep, 1.882_538 - axis[2] * deep];
            let hole = json!({"base": base, "axis": axis, "radius": 1.350_005, "height": 60, "operation": "cut", "targets": ["B"]});
            let round = json!({"edges": [[18, 0, 0]], "radius": 10.447_371});
            let steps =
                if hole_first { [("solid.cylinder", hole), ("solid.fillet", round)] } else { [("solid.fillet", round), ("solid.cylinder", hole)] };
            for (id, params) in steps {
                run(&mut s, id, params);
            }
            volume(&mut s)
        };
        let (after, before) = (part(true), part(false));
        assert!((after - before).abs() < 1e-3, "{deep} deep: {after} against {before}");
    }
}

/// #39580: and so does a chamfer's opening over a hole that leans by 0.3 degrees (0.173 mm³ apart here).
#[test]
fn a_chamfer_s_opening_over_a_hole_that_leans_a_little_runs_along_its_axis() {
    let part = |hole_first: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
        let section = json!([[-60, -20], [1.522_226, -20], [1.522_226, 5.367_94], [0, 5.367_94], [0, 0], [-60, 0]]);
        run(&mut s, "sketch.line", json!({"points": section, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 537.41, "operation": "new", "body_name": "B"}));
        let hole = json!({"base": [295.575_5, 0.678_631, 2.412_815], "axis": [0, -0.999_986, 0.005_236], "radius": 1.459_44, "height": 60.678_64, "operation": "cut", "targets": ["B"]});
        let chamfer = json!({"edges": [[16.122_3, 0, 0]], "distance": 7.365_978});
        let steps =
            if hole_first { [("solid.cylinder", hole), ("solid.chamfer", chamfer)] } else { [("solid.chamfer", chamfer), ("solid.cylinder", hole)] };
        for (id, params) in steps {
            run(&mut s, id, params);
        }
        volume(&mut s)
    };
    let (after, before) = (part(true), part(false));
    assert!((after - before).abs() < 1e-3, "{after} against {before}");
}

/// #39498, #39580: a countersunk hole that leans by half a degree, in a wall lower than the round or
/// chamfer at its foot. The opening runs along the hole's axis from the countersink's rim, which lies on
/// the wall and so is not square to the axis. It started from a circle square to it, which left a
/// ledge up to a few hundredths of a millimetre wide round the rim. The part is the one with the hole
/// made last, by volume and by area.
#[test]
fn the_opening_over_a_leaning_countersunk_hole_has_no_ledge() {
    let section = json!([[-60, -22], [4, -22], [4, 6], [0, 6], [0, 0], [-60, 0]]);
    let lean = 0.5_f64.to_radians();
    let (sin, cos) = (lean.det_sin(), lean.det_cos());
    let round = ("solid.fillet", json!({"edges": [[3, 0, 0]], "radius": 9}));
    let chamfer = ("solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": 8}));
    for axis in [[0.0, -cos, sin], [sin, -cos, 0.0]] {
        for blend in [&round, &chamfer] {
            let part = |hole_first: bool| {
                let mut s = Session::default();
                run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
                run(&mut s, "sketch.line", json!({"points": section, "closed": true}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 100, "operation": "new", "body_name": "B"}));
                if !hole_first {
                    run(&mut s, blend.0, blend.1.clone());
                }
                // the hole, its countersink 0.5 deep, and the space over that
                let down = |deep: f64| [50.0 - axis[0] * deep, -axis[1] * deep, 2.5 - axis[2] * deep];
                let hole = json!({"base": down(2.0), "axis": axis, "radius": 1, "height": 40, "operation": "cut", "targets": ["B"]});
                run(&mut s, "solid.cylinder", hole);
                widen_mouth(&mut s, down(0.5), axis, [1.0, 1.5, 0.5], true);
                let over = json!({"base": down(0.0), "axis": axis, "radius": 1.5, "height": 40, "operation": "cut", "targets": ["B"]});
                run(&mut s, "solid.cylinder", over);
                if hole_first {
                    run(&mut s, blend.0, blend.1.clone());
                }
                let body = run(&mut s, "inspect.measure", json!({}))["bodies"][0].clone();
                (body["volume_mm3"].as_f64().unwrap(), body["area_mm2"].as_f64().unwrap())
            };
            let (after, before) = (part(true), part(false));
            assert!((after.0 - before.0).abs() < 1e-3, "{} {axis:?}: volume {} against {}", blend.0, after.0, before.0);
            assert!((after.1 - before.1).abs() < 1e-3, "{} {axis:?}: area {} against {}", blend.0, after.1, before.1);
        }
    }
}

/// `steps` (commands with their parameters) on a new design, and its volume.
fn built(steps: &[(&str, serde_json::Value)]) -> Result<f64> {
    let mut s = Session::default();
    for (id, params) in steps {
        s.execute(id, params)?;
    }
    Ok(volume(&mut s))
}

/// A cylinder along z: its middle and lower end `at`, `radius`, `height`, on the body `B`.
fn upright(at: [f64; 3], radius: f64, height: f64, operation: &str) -> (&'static str, serde_json::Value) {
    ("solid.cylinder", json!({"base": at, "axis": [0, 0, 1], "radius": radius, "height": height, "operation": operation, "targets": ["B"]}))
}

/// A `blend` (`solid.fillet`, `solid.chamfer`) of 9 mm at the foot of a wall 6 mm high, over `holes` in the floor (the middle in x and y,
/// the radius and the lower end of each) that the foot of a `boss` 0.5 mm high covers in part, and the
/// boss's own bore: the part as made with the blend last, and as it should be: the blend, the holes less
/// what the boss covers of them, the boss and its bore.
fn blend_beside_a_boss_over(blend: &'static str, holes: &[[f64; 4]], boss: [f64; 3], bore: Option<[f64; 4]>) -> (f64, f64) {
    let bare = [
        ("solid.box", json!({"corner": [0, -40, -20], "length": 60, "width": 60, "height": 20, "operation": "new", "body_name": "B"})),
        ("solid.box", json!({"corner": [0, 0, -20], "length": 60, "width": 20, "height": 26, "operation": "join", "targets": ["B"]})),
    ];
    let size = if blend == "solid.fillet" { "radius" } else { "distance" };
    let round = (blend, json!({"edges": [[2, 0, 0]], size: 9}));
    let [x, y, r] = boss;
    let stands = upright([x, y, -1.0], r, 1.5, "join");
    let bored = bore.map(|[x, y, r, from]| upright([x, y, from], r, 80.0, "cut"));
    let mut made = bare.to_vec();
    made.extend(holes.iter().map(|&[x, y, r, from]| upright([x, y, from], r, 40.0 - from, "cut")));
    made.push(stands.clone());
    made.extend(bored.clone());
    made.push(round.clone());
    let mut right = bare.to_vec();
    right.push(round);
    for (i, &[x, y, r, from]) in holes.iter().enumerate() {
        let name = format!("T{i}");
        right.push((
            "solid.cylinder",
            json!({"base": [x, y, from], "axis": [0, 0, 1], "radius": r, "height": 40.0 - from, "operation": "new", "body_name": name}),
        ));
        let [x, y, r] = boss;
        right.push((
            "solid.cylinder",
            json!({"base": [x, y, -1], "axis": [0, 0, 1], "radius": r, "height": 80, "operation": "cut", "targets": [name]}),
        ));
        right.push(("solid.combine", json!({"target": "B", "tools": [name], "operation": "cut"})));
    }
    right.push(stands);
    right.extend(bored);
    (built(&made).unwrap(), built(&right).unwrap())
}

/// #39498, #39580: where the foot of a boss covers part of a hole in the floor, the round or chamfer is open
/// over what is left of the hole, and not over the boss too.
#[test]
fn a_blend_over_a_hole_that_a_boss_covers_in_part_is_open_over_the_rest_alone() {
    let through = [30.0, -3.0, 1.0, -30.0];
    let boss = [31.0, -3.0, 1.0];
    for blend in ["solid.fillet", "solid.chamfer"] {
        for (what, holes, boss, bore) in [
            ("through", vec![through], boss, None),
            ("deeper than the boss", vec![[30.0, -3.0, 1.0, -3.0]], boss, None),
            ("less deep than the boss", vec![[30.0, -3.0, 1.0, -0.5]], boss, None),
            ("a boss with a bore", vec![through], boss, Some([31.2, -3.0, 0.4, -30.0])),
            ("two holes", vec![[30.0, -3.0, 0.9, -30.0], [32.4, -3.0, 0.9, -30.0]], [31.2, -3.0, 0.8], None),
        ] {
            let (made, right) = blend_beside_a_boss_over(blend, &holes, boss, bore);
            assert!((made - right).abs() < 1e-3, "{blend}, {what}: {made} against {right}");
        }
    }
}

/// #39580: a chamfer over such a hole doesn't fill a pocket in the boss without a word (0.2 to 3.1 mm³ too
/// much on parts like this): it is right or refused.
#[test]
fn a_chamfer_over_a_hole_beside_a_boss_with_a_pocket_does_not_fill_the_pocket() {
    let part = |pocket: bool| {
        let mut steps = vec![
            ("solid.box", json!({"corner": [0, -40, -20], "length": 60, "width": 60, "height": 20, "operation": "new", "body_name": "B"})),
            ("solid.box", json!({"corner": [0, 0, -20], "length": 60, "width": 20, "height": 26, "operation": "join", "targets": ["B"]})),
            upright([30.0, -3.0, -30.0], 1.0, 70.0, "cut"),
            upright([31.0, -3.0, -1.0], 1.0, 1.5, "join"),
        ];
        if pocket {
            steps.push(upright([31.2, -3.0, 0.2], 0.4, 80.0, "cut"));
        }
        steps.push(("solid.chamfer", json!({"edges": [[2, 0, 0]], "distance": 9})));
        built(&steps)
    };
    match part(true) {
        Ok(with) => {
            // the chamfer is 6 high where the pocket is: the pocket, from 0.2 up, goes through it all
            let less = part(false).unwrap() - with;
            let least = std::f64::consts::PI * 0.16 * 0.3;
            assert!(less > least, "{less} less with the pocket, at least {least}");
        }
        Err(e) => assert!(e.to_string().contains("would fill the hole in the boss"), "{e}"),
    }
}

/// The steps of a block with a wall of the outline `section` `length` long, a slot in its floor (its
/// middle, direction and lower end as `frame`, half its length and width), and a boss with a bore beside it.
fn slot_beside_a_boss(
    (section, length): (serde_json::Value, f64),
    (base, x_dir, y_dir, axis): ([f64; 3], [f64; 3], [f64; 3], [f64; 3]),
    [half, r]: [f64; 2],
    boss: [(&'static str, serde_json::Value); 2],
    round: serde_json::Value,
) -> Vec<(&'static str, serde_json::Value)> {
    let end = |way: f64| -> Vec<f64> { base.iter().zip(x_dir).map(|(b, x)| b + way * half * x).collect() };
    let mut steps = vec![
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"})),
        ("sketch.line", json!({"points": section, "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "distance": length, "operation": "new", "body_name": "B"})),
        ("sketch.create", json!({"plane": {"origin": base, "x_dir": x_dir, "y_dir": y_dir}, "name": "H"})),
        ("sketch.line", json!({"points": [[-half, -r], [half, -r], [half, r], [-half, r]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "H", "distance": 61, "operation": "cut", "targets": ["B"]})),
    ];
    for way in [1.0, -1.0] {
        steps.push(("solid.cylinder", json!({"base": end(way), "axis": axis, "radius": r, "height": 61, "operation": "cut", "targets": ["B"]})));
    }
    steps.extend(boss);
    steps.push(("solid.fillet", round));
    steps
}

/// #39498: a slot that a boss with a bore covers in part, 1.158 mm deep. The volume is that of the round
/// made on the bare block, less the slot beside the boss, with the boss and its bore after it.
#[test]
fn a_round_over_a_slot_that_a_boss_covers_in_part_is_built() {
    let section = json!([
        [-60, -22],
        [12.111_201_408_713_383, -22],
        [12.111_201_408_713_383, 7.556_067_483_721_565],
        [0, 7.556_067_483_721_565],
        [0, 0],
        [-60, 0]
    ]);
    let steps = slot_beside_a_boss(
        (section, 600.0),
        ([241.416_035_201_442_67, -4.434_843_963_653_379, -1.157_910_744_792_986], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        [1.681_821_523_937_652_8, 0.961_040_870_821_515_9],
        [
            upright([241.416_035_201_442_67, -2.320_484_731_543_62, -1.0], 1.239_554_525_908_145, 1.299_290_107_635_080_7, "join"),
            upright([241.416_035_201_442_67, -2.320_484_731_543_62, -1.512_953_497_458_020_5], 0.924_489_312_510_527_6, 60.0, "cut"),
        ],
        json!({"edges": [[18, 0, 0]], "radius": 11.009_736_471_675_662}),
    );
    let volume = built(&steps).unwrap();
    assert!((volume - 1_019_442.618).abs() < 2e-3, "{volume}");
}

/// #39498: a slot that leans by 0.3 degrees, with a boss over part of it, is not opened too wide (1.15 mm³
/// too much was missing): the round is right or refused.
#[test]
fn a_round_over_a_leaning_slot_that_a_boss_covers_in_part_is_never_wrong() {
    let section = json!([
        [-60, -22],
        [22.920_765_417_449_193, -22],
        [22.920_765_417_449_193, 5.515_759_562_300_731],
        [5.647_311_765_723_927, 5.515_759_562_300_731],
        [0, 0],
        [-60, 0]
    ]);
    let steps = slot_beside_a_boss(
        (section, 225.0),
        (
            [104.290_943_829_770_06, -1.694_735_154_873_305, -0.941_375_590_909_910_6],
            [0.999_995_564_647_180_5, 1.282_595_258_453_014_5e-5, -0.002_978_342_065_909_908],
            [0.0, 0.999_990_727_559_119_7, 0.004_306_366_888_964_003],
            [0.002_978_369_682_666_710_3, -0.004_306_347_788_707_48, 0.999_986_292_247_426_7],
        ),
        [0.837_437_792_000_143, 0.478_535_881_142_938_93],
        [
            upright([104.910_071_671_889_61, -1.340_079_405_609_258_6, -1.0], 0.651_023_592_690_751_3, 2.091_901_438_694_497_6, "join"),
            upright([104.910_071_671_889_61, -1.340_079_405_609_258_6, -9.0], 0.309_987_889_061_870_64, 60.0, "cut"),
        ],
        json!({"edges": [[6.75, 0, 0]], "radius": 38.412_447_833_899_03}),
    );
    if let Ok(volume) = built(&steps) {
        assert!((volume - 439_840.144).abs() < 1e-2, "{volume}");
    }
}

/// #39498: a boss that tapers is wider below the floor than at it, so the hole beside it there is not the
/// round's opening (the round came out 0.34 mm³ too heavy): refused, not built a little wrong.
#[test]
fn a_round_over_a_hole_that_a_tapered_boss_covers_in_part_is_refused() {
    let (x, y) = ([0.877_582_561_890_372_8, 0.479_425_538_604_203], [-0.479_425_538_604_203, 0.877_582_561_890_372_8]);
    let steps = [
        ("solid.box", json!({"corner": [0, -266, -106.4], "length": 399, "width": 266, "height": 106.4, "operation": "new", "body_name": "B"})),
        ("solid.box", json!({"corner": [0, 0, -106.4], "length": 399, "width": 106.4, "height": 159.6, "operation": "join", "targets": ["B"]})),
        ("sketch.create", json!({"plane": {"origin": [199.5, -35.91, -33.25], "x_dir": [x[0], x[1], 0], "y_dir": [y[0], y[1], 0]}, "name": "H"})),
        ("sketch.line", json!({"points": [[-8.645, -6.65], [8.645, -6.65], [8.645, 6.65], [-8.645, 6.65]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "H", "distance": 200, "operation": "cut", "targets": ["B"]})),
        (
            "solid.cone",
            json!({"base": [206.017, -35.91, -13.3], "axis": [0, 0, 1], "radius": 11.97, "top_radius": 9.576, "height": 17.29, "operation": "join", "targets": ["B"]}),
        ),
    ];
    let mut s = Session::default();
    for (id, params) in &steps {
        run(&mut s, id, params.clone());
    }
    let round = s.execute("solid.fillet", &json!({"edges": [[13.3, 0, 0]], "radius": 79.8}));
    assert!(round.is_err(), "{}", volume(&mut s));
}

/// #39498: a design saved by 0.73.0 with the round open over the boss too opens with the body it was saved
/// with and says that it came out differently, also where the hole leans by 0.3 degrees.
#[test]
fn a_round_0_73_0_left_open_over_a_boss_beside_a_hole_says_so_when_opened() {
    for (saved, open, right) in [
        ("fillet-open-over-a-boss-beside-a-hole-0.73.0.sc", 79_957.532, 79_961.907_9),
        ("fillet-open-over-a-boss-beside-a-leaning-hole-0.73.0.sc", 79_957.265_4, 79_960.061_3),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(saved);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!((volume(&mut s) - open).abs() < 1e-3, "{saved} as saved: {}", volume(&mut s));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{saved}: {said}");
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - right).abs() < 1e-3, "{saved}: {}", volume(&mut s));
    }
}

/// #39498, #39580: a round hole that leans by up to 1.1 degrees, with the foot of a boss over part of it, is open
/// along its axis over the rest: the round or chamfer of 9 mm over it is the one made first, less the hole outside
/// the boss, with the boss and its bore on it.
#[test]
fn a_blend_over_a_leaning_hole_that_a_boss_covers_in_part_is_open_along_its_axis() {
    let bare = [
        ("solid.box", json!({"corner": [0, -40, -20], "length": 60, "width": 60, "height": 20, "operation": "new", "body_name": "B"})),
        ("solid.box", json!({"corner": [0, 0, -20], "length": 60, "width": 20, "height": 26, "operation": "join", "targets": ["B"]})),
    ];
    let round = ("solid.fillet", json!({"edges": [[2, 0, 0]], "radius": 9}));
    let chamfer = ("solid.chamfer", json!({"edges": [[2, 0, 0]], "distance": 9}));
    for (degrees, turn, deep, bore) in [(0.3_f64, 0.0_f64, 30.0, None), (0.5, 2.0, 30.0, Some(0.4)), (0.5, 4.5, 2.5, None), (1.1, 5.0, 0.6, None)] {
        let lean = degrees.to_radians();
        let axis = [lean.det_sin() * turn.det_cos(), lean.det_sin() * turn.det_sin(), lean.det_cos()];
        let base = [30.0 - deep * axis[0], -3.0 - deep * axis[1], -deep * axis[2]];
        let hole = |operation: &str| {
            let mut hole = json!({"base": base, "axis": axis, "radius": 1, "height": deep + 40.0, "operation": operation});
            if operation == "new" {
                hole["body_name"] = json!("T");
            } else {
                hole["targets"] = json!(["B"]);
            }
            ("solid.cylinder", hole)
        };
        let mut stands = vec![upright([31.2, -3.4, -1.0], 0.9, 1.5, "join")];
        stands.extend(bore.map(|r| upright([31.3, -3.4, -9.0], r, 80.0, "cut")));
        let covered = json!({"base": [31.2, -3.4, -1], "axis": [0, 0, 1], "radius": 0.9, "height": 80, "operation": "cut", "targets": ["T"]});
        for blend in [&round, &chamfer] {
            let made = [&bare[..], &[hole("cut")], &stands, std::slice::from_ref(blend)].concat();
            let less = [
                blend.clone(),
                hole("new"),
                ("solid.cylinder", covered.clone()),
                ("solid.combine", json!({"target": "B", "tools": ["T"], "operation": "cut"})),
            ];
            let right = [&bare[..], &less, &stands].concat();
            let (made, right) = (built(&made).unwrap(), built(&right).unwrap());
            assert!((made - right).abs() < 1e-3, "{}, {degrees} degrees, {deep} deep, bore {bore:?}: {made} against {right}", blend.0);
        }
    }
}

/// #39498: two rounds over a hole that leans by 0.5 degrees and that a bored boss covers in part, 1.05 and
/// 0.90 mm³ too light before, and refused only after 8 s where the opening could not follow the hole.
#[test]
fn a_round_over_a_leaning_hole_beside_a_bored_boss_is_built() {
    let up = |base: [f64; 3], radius: f64, height: f64, operation: &str, body: &str| {
        ("solid.cylinder", json!({"base": base, "axis": [0, 0, 1], "radius": radius, "height": height, "operation": operation, "targets": [body]}))
    };
    for (wall, hole, boss, bore, radius) in [
        (
            [14.890_955, 6.889_925, 2.890_955],
            ([18.932_221, -4.861_088, -29.998_858], [-0.005_442_441, 0.006_821_456, 0.999_961_923], 0.911_409),
            ([17.372_529, -5.023_123, -1.0], 1.063_993, 2.081_568),
            (0.540_784, 0.530_103),
            21.283_692_789_7,
        ),
        (
            [12.0, 4.746_963, 0.0],
            ([20.515_853, -1.804_719, -29.998_858], [0.005_167_45, -0.007_032_061, 0.999_961_923], 0.719_122),
            ([20.778_687, -1.895_727, -1.0], 0.840_942, 1.391_211),
            (0.195_605, 0.613_658),
            5.262_686,
        ),
    ] {
        let [end, top, back] = wall;
        let bare = [
            ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"})),
            ("sketch.line", json!({"points": [[-60, -22], [end, -22], [end, top], [back, top], [0, 0], [-60, 0]], "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 40, "operation": "new", "body_name": "B"})),
        ];
        let round = [("solid.fillet", json!({"edges": [[1.2, 0, 0]], "radius": radius}))];
        let (base, axis, r) = hole;
        let cut = [("solid.cylinder", json!({"base": base, "axis": axis, "radius": r, "height": 90, "operation": "cut", "targets": ["B"]}))];
        let ([x, y, z], wide, high) = boss;
        let stands = [up([x, y, z], wide, high, "join", "B"), up([x, y, bore.0], bore.1, 70.0, "cut", "B")];
        let less = [
            ("solid.cylinder", json!({"base": base, "axis": axis, "radius": r, "height": 90, "operation": "new", "body_name": "T"})),
            up([x, y, z], wide, 200.0, "cut", "T"),
            ("solid.combine", json!({"target": "B", "tools": ["T"], "operation": "cut"})),
        ];
        let made = built(&[&bare[..], &cut, &stands, &round].concat()).unwrap();
        let right = built(&[&bare[..], &round, &less, &stands].concat()).unwrap();
        assert!((made - right).abs() < 1e-2, "radius {radius}: {made} against {right}");
    }
}

/// #39498: the same for two parts whose opening the first way of cutting can't make: in the first the
/// boss's bore crosses the hole 3 mm down, and the second came out open over the boss too, 0.854 mm³ too
/// light.
#[test]
fn a_round_over_a_leaning_hole_is_not_open_over_the_boss_beside_it() {
    let part = |[wide, top, radius]: [f64; 3],
                (base, axis, r): ([f64; 3], [f64; 3], f64),
                (x, y, wider, tall): (f64, f64, f64, f64),
                bore: Option<f64>| {
        let bare = [
            ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S"})),
            ("sketch.line", json!({"points": [[-60, -22], [12, -22], [12, top], [0, top], [0, 0], [-60, 0]], "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": wide, "operation": "new", "body_name": "B"})),
        ];
        let round = [("solid.fillet", json!({"edges": [[0.03 * wide, 0, 0]], "radius": radius}))];
        let hole = |operation: &str| {
            let body = if operation == "new" { json!({"body_name": "T"}) } else { json!({"targets": ["B"]}) };
            let mut hole = json!({"base": base, "axis": axis, "radius": r, "height": 90, "operation": operation});
            hole.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
            [("solid.cylinder", hole)]
        };
        let mut stands = vec![upright([x, y, -1.0], wider, tall, "join")];
        stands.extend(bore.map(|r| upright([x, y, -9.0], r, 70.0, "cut")));
        let less = [
            ("solid.cylinder", json!({"base": [x, y, -1], "axis": [0, 0, 1], "radius": wider, "height": 200, "operation": "cut", "targets": ["T"]})),
            ("solid.combine", json!({"target": "B", "tools": ["T"], "operation": "cut"})),
        ];
        let made = built(&[&bare[..], &hole("cut"), &stands, &round].concat()).unwrap();
        (made, built(&[&bare[..], &round, &hole("new"), &less, &stands].concat()).unwrap())
    };
    let (made, right) = part(
        [100.0, 8.174_761_408_705_095, 9.479_595_177_884_203],
        (
            [52.282_591_484_418_54, -5.862_693_661_662_109, -29.998_857_691_925_14],
            [-0.004_261_876_735_100_151, 0.007_615_039_625_582_554, 0.999_961_923_064_171_3],
            0.847_905_194_516_963_1,
        ),
        (52.408_838_059_720_466, -5.208_388_202_331_052, 0.714_266_519_948_818_4, 2.595_361_849_834_221_7),
        Some(0.338_753_757_237_504),
    );
    assert!((made - right).abs() < 1e-2, "{made} against {right}");
    let (made, right) = part(
        [40.0, 4.599_922_135_232_532, 5.100_363_617_143_162],
        (
            [22.419_329_035_423_683, -1.184_709_527_296_397, -29.998_857_691_925_14],
            [0.008_673_733_844_521_58, -0.000_958_521_256_301_239_3, 0.999_961_923_064_171_3],
            0.578_085_044_935_442_9,
        ),
        (23.356_552_814_355_858, -1.166_510_878_331_441_7, 0.425_737_154_280_274_7, 1.363_472_031_179_442_4),
        None,
    );
    assert!((made - right).abs() < 1e-2, "{made} against {right}");
}
