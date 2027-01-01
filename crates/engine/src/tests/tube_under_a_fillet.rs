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
/// chamfer now builds cleanly with the vertical bore kept open all the way through the floor,
/// tube, chamfer, and leaning wall (exact closed-form volume).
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
    assert!(errors.is_empty(), "the chamfer now builds with the bore open: {errors:?}");
    let rebuilt = sound_volume(&s, "Tube");
    // Exact volume of block + equal 3 mm chamfer along 40 mm (540 / sqrt(10)), less the vertical
    // r = 0.25 bore from z = 5 to z = 22 (the 0.2 mm tube lies wholly inside the chamfer).
    let root10 = 10.0_f64.sqrt();
    let yw = -10.0 - 3.0 / root10;
    let zw = 10.0 + 9.0 / root10;
    let strips = 20_000_u32;
    let r = 0.25_f64;
    let bore_removed: f64 = (0..strips)
        .map(|i| {
            let dy = -r + 2.0 * r * (f64::from(i) + 0.5) / f64::from(strips);
            let y = -11.0 + dy;
            let z_wall = 10.0 + 3.0 * (-10.0 - y);
            let z_top = if y <= yw { 10.0 + (y + 13.0) / (yw + 13.0) * (zw - 10.0) } else { z_wall };
            let chord = 2.0 * (r * r - dy * dy).max(0.0).sqrt();
            chord * ((z_top - 5.0) + (22.0 - z_wall)) * (2.0 * r / f64::from(strips))
        })
        .sum();
    let exact = 444.0 * 40.0 + 540.0 / root10 - bore_removed;
    assert!((rebuilt - exact).abs() < 1e-4, "rebuilt {rebuilt:.6} vs exact {exact:.6} (saved {saved:.6})");
    // Verify the bore stays open from below the floor all the way through the chamfer and wall.
    let state = s.world_state().unwrap();
    let body = &state.body("Tube").unwrap().body;
    for z in [7.5, 10.1, 11.5, 16.0] {
        assert_eq!(body.classify_point(Vec3::new(14.0, -11.0, z)), Ok(solidcraft_kernel::PointClass::Outside), "bore must stay open at z = {z}");
    }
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

/// A block 30 long, `width` wide and 10 high below z = 0, with a step `high` on it from `wall` to its
/// back, and a hole of `radius` along z through it all at `x`, `y`.
fn step_with_hole([width, wall, high]: [f64; 3], [x, y, radius]: [f64; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, -10], "length": 30, "width": width, "height": 10, "body_name": "A"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, wall, 0], "length": 30, "width": width - wall, "height": high, "operation": "join", "targets": ["A"]}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": radius, "height": 80, "base": [x, y, -30], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
    );
    s
}

/// #38792: both long edges of a low step rounded, the hole's mouth where the foot's round touches the
/// top one. The hole stops the round, and with the floor carried on it stops it too. With the wall
/// carried on instead, the round was kept only as high as the flat wall, `high` less `r`: 72.312 and
/// 6.545 mm³ too little. None is the part asked for, so the fillet is refused and the part stays as it
/// was, with both edges picked at once and with the top one rounded before.
#[test]
fn a_low_step_s_rounds_the_hole_stops_are_refused_not_cut_short() {
    for (step, hole, r) in [
        ([20.0, 8.114, 7.728], [17.0, 9.562, 0.6], 7.307),
        ([20.0, 8.114, 7.728], [17.0, 8.914, 0.3], 7.307),
        // the first step of the next test, its hole 0.11 nearer the wall
        ([13.958055, 7.800868, 2.912008], [18.147398, 8.042974612, 0.073098], 2.672721),
    ] {
        let [width, wall, high] = step;
        let (foot, top) = ([2.0, wall, 0.0], [2.0, wall, high]);
        let before = 30.0 * (width * 10.0 + (width - wall) * high) - PI * hole[2] * hole[2] * (10.0 + high);
        let mut s = step_with_hole(step, hole);
        assert!((volume(&mut s) - before).abs() < 1e-5, "{step:?}");
        let made = s.execute("solid.fillet", &json!({"edges": [foot, top], "radius": r}));
        assert!(made.is_err(), "{step:?}, {hole:?}: built with {} mm³", volume(&mut s));
        assert!((volume(&mut s) - before).abs() < 1e-5, "{step:?}: the part is as it was");

        run(&mut s, "solid.fillet", json!({"edges": [top], "radius": r}));
        let rounded = volume(&mut s);
        let made = s.execute("solid.fillet", &json!({"edges": [foot], "radius": r}));
        assert!(made.is_err(), "{step:?}, {hole:?}: the foot alone built with {} mm³", volume(&mut s));
        assert!((volume(&mut s) - rounded).abs() < 1e-9, "{step:?}: the part is as it was");
    }
}

/// Two low steps whose hole's mouth reaches over the line where the rounds touch, and the first part of
/// the test above with its hole 0.8 from the wall instead of 0.848: the rounds are built whole, with
/// both edges picked at once and with the top one rounded before. By hand: the section times the
/// length, less the hole's column. The two circles' centres are 2 r apart and they touch halfway.
#[test]
fn a_low_step_s_rounds_past_a_hole_are_whole() {
    for (step, hole, r) in [
        ([13.958055, 7.800868, 2.912008], [18.147398, 8.152621612, 0.073098], 2.672721_f64),
        ([9.25858, 5.237359, 2.461561], [14.922623, 5.381040663, 0.041934], 1.870414),
        ([20.0, 8.114, 7.728], [17.0, 9.514, 0.6], 7.307),
    ] {
        let [width, wall, high] = step;
        let top_y = wall + r;
        let foot_y = top_y - (4.0 * r * r - (2.0 * r - high) * (2.0 * r - high)).sqrt();
        // over the block's underside
        let height = |y: f64| {
            10.0 + if y < foot_y {
                0.0
            } else if y < (foot_y + top_y) / 2.0 {
                r - (r * r - (y - foot_y) * (y - foot_y)).sqrt()
            } else if y < top_y {
                high - r + (r * r - (top_y - y) * (top_y - y)).sqrt()
            } else {
                high
            }
        };
        let strips = 200_000_u32;
        let part = |i: u32| (f64::from(i) + 0.5) / f64::from(strips);
        let section: f64 = (0..strips).map(|i| height(width * part(i)) * width / f64::from(strips)).sum();
        let column: f64 = (0..strips)
            .map(|i| {
                let across = hole[2] * (2.0 * part(i) - 1.0);
                height(hole[1] + across) * 2.0 * (hole[2] * hole[2] - across * across).sqrt() * 2.0 * hole[2] / f64::from(strips)
            })
            .sum();
        let expected = 30.0 * section - column;
        let (foot, top) = ([2.0, wall, 0.0], [2.0, wall, high]);
        for picks in [vec![vec![foot, top]], vec![vec![top], vec![foot]]] {
            let mut s = step_with_hole(step, hole);
            for edges in &picks {
                run(&mut s, "solid.fillet", json!({"edges": edges, "radius": r}));
            }
            let built = volume(&mut s);
            assert!((built - expected).abs() < 1e-4, "{step:?}, {picks:?}: {built} against {expected}");
        }
    }
}

/// The second part of #38739: a step 4.6 high on a 30 x 20 x 10 block, its wall 9.89 from the front, and
/// a blind hole of radius 0.22 in the wall, 1.75 up and 4.6 deep. It is not rounded yet.
fn low_step_with_a_blind_hole(drilled: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, 9.89, 10], "length": 30, "width": 10.11, "height": 4.6, "operation": "join", "targets": ["P"]}));
    if drilled {
        drill_the_blind_hole(&mut s);
    }
    s
}

fn drill_the_blind_hole(s: &mut Session) {
    run(
        s,
        "solid.cylinder",
        json!({"radius": 0.22, "height": 14.49, "base": [15, 0, 11.75], "axis": [0, 1, 0], "operation": "cut", "targets": ["P"]}),
    );
}

/// [`low_step_with_a_blind_hole`] by hand, before any fillet.
fn blind_hole_volume() -> f64 {
    30.0 * (200.0 + 10.11 * 4.6) - PI * 0.22 * 0.22 * 4.6
}

/// #38739: with both long edges of a low step rounded by 4.28, the hole in its wall comes out in the
/// top round, and the foot's round, which rolls on over that one, closed it with no message. The
/// fillet is refused and names the hole, both edges at once or one after the other, and the part
/// stays as it was. With the hole cut last the part builds: the section times its length, less the
/// hole's column from the rounds to its floor, integrated over its height.
#[test]
fn a_low_step_s_rounds_do_not_close_a_hole_that_comes_out_in_the_top_one() {
    let (foot, top) = ([5.0, 9.89, 10.0], [5.0, 9.89, 14.6]);
    let refused = |s: &mut Session, edges: &[[f64; 3]], hole: &str| {
        let before = volume(s);
        let said = s.execute("solid.fillet", &json!({"edges": edges, "radius": 4.28})).map_err(|e| e.to_string()).expect_err("the hole is closed");
        assert!(said.contains(hole) && said.contains("make the hole after the fillet"), "{said}");
        assert!((volume(s) - before).abs() < 1e-9, "the part is as it was: {}", volume(s));
    };
    let mut s = low_step_with_a_blind_hole(true);
    assert!((volume(&mut s) - blind_hole_volume()).abs() < 1e-4, "{}", volume(&mut s));
    refused(&mut s, &[foot, top], "the hole at (15.000, 9.890, 11.750)");
    run(&mut s, "solid.fillet", json!({"edges": [top], "radius": 4.28}));
    // its mouth is now where the top round is over the wall
    refused(&mut s, &[foot], "the hole at (15.000, 10.143, 11.750)");

    let mut s = low_step_with_a_blind_hole(false);
    run(&mut s, "solid.fillet", json!({"edges": [foot, top], "radius": 4.28}));
    drill_the_blind_hole(&mut s);
    assert!((volume(&mut s) - 7327.499).abs() < 1e-3, "drilled last: {}", volume(&mut s));
}

/// A hole in a face the round runs on into, clear of the round, is in nobody's way: a block with an
/// upright edge rounded by 6 and a hole of radius 1.2 square into that round, whose top edge is
/// rounded by 3 down to 0.8 above the hole. The fillet takes away what it does without the hole.
#[test]
fn a_hole_beside_a_round_in_the_face_it_runs_on_into_is_no_reason_to_refuse() {
    let block = |drilled: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 6}));
        if drilled {
            let hole = json!({"radius": 1.2, "height": 12, "base": [-4, -4, 15], "axis": [1, 1, 0], "operation": "cut", "targets": ["P"]});
            run(&mut s, "solid.cylinder", hole);
        }
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 20]], "radius": 3}));
        before - volume(&mut s)
    };
    let (plain, drilled) = (block(false), block(true));
    // along the straight front edge alone, 34 of it, the round takes 9 (1 - pi / 4) off the section
    assert!(plain > 34.0 * 9.0 * (1.0 - PI / 4.0), "{plain}");
    assert!((plain - drilled).abs() < 1e-6, "{plain} without the hole, {drilled} with it");
}

/// A hole in the floor before the step is no hole in the way of the round rolled on over the top one:
/// both rounds build beside it, the hole's column cut from them. The volume is the section times its
/// length less that column, integrated apart from the kernel.
#[test]
fn a_low_step_s_rounds_beside_a_hole_in_the_floor_build() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 10], [7.935, 10], [7.935, 17.273], [30, 17.273], [30, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "operation": "new", "body_name": "P"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 1.331, "height": 60, "base": [23.422, 5.457, 5.336], "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}),
    );
    for edge in [[2.0, 7.935, 17.273], [2.0, 7.935, 10.0]] {
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 3.999}));
    }
    assert!((volume(&mut s) - 13782.816584).abs() < 1e-5, "{}", volume(&mut s));
}

/// The foot's round given by its chord, over a hole in the wall. 4.10118 mm from contact to contact is a
/// ball of 2.9 mm, which ends 0.1 mm short of the top round, so it builds, the hole open through it: the
/// flat volume, less the top round, plus the foot's, less the hole's column integrated apart from the
/// kernel.
#[test]
fn a_low_step_s_chord_round_that_ends_short_of_the_top_one_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, 12, 10], "length": 40, "width": 18, "height": 8, "operation": "join", "targets": ["P"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 1.2, "height": 60, "base": [25, -5, 11.5], "axis": [0, 1, 0], "operation": "cut", "targets": ["P"]}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[3, 12, 18]], "radius": 5}));
    run(&mut s, "solid.fillet", json!({"edges": [[3, 12, 10]], "type": "chord", "radius": 4.10118}));
    assert!((volume(&mut s) - 17534.072894).abs() < 1e-3, "{}", volume(&mut s));
}

/// The same with the floor for the wall: a tread 5.36 wide before a wall, its front edge rounded by 4.55, and a blind
/// hole in the tread that comes out partly in that round. The round at the wall's foot closed it.
/// It is refused; with the hole cut last the part builds.
#[test]
fn a_narrow_tread_s_round_over_a_hole_in_it_is_refused() {
    let hole = json!({"radius": 0.33, "height": 5, "base": [15, 3.37, 4], "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]});
    let tread = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 13.36, "height": 8, "operation": "new", "body_name": "P"}));
        run(s, "solid.box", json!({"corner": [0, 5.36, 8], "length": 30, "width": 8, "height": 14, "operation": "join", "targets": ["P"]}));
    };
    let (front, foot) = (json!({"edges": [[5, 0, 8]], "radius": 4.55}), json!({"edges": [[5, 5.36, 8]], "radius": 5.04}));
    let mut s = Session::default();
    tread(&mut s);
    run(&mut s, "solid.cylinder", hole.clone());
    run(&mut s, "solid.fillet", front.clone());
    let before = volume(&mut s);
    let said = s.execute("solid.fillet", &foot).map_err(|e| e.to_string()).expect_err("the hole is closed");
    assert!(said.contains("the hole at (15.000, 3.370, 7.831)") && said.contains("make the hole after the fillet"), "{said}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was: {}", volume(&mut s));

    let mut s = Session::default();
    tread(&mut s);
    run(&mut s, "solid.fillet", front);
    run(&mut s, "solid.fillet", foot);
    let whole = volume(&mut s);
    run(&mut s, "solid.cylinder", hole);
    assert!(volume(&mut s) < whole - 1.0, "the hole is there: {} of {whole}", volume(&mut s));
}

/// A round at the foot that runs only 0.01 past the flat tread still builds over the hole in it, as
/// in 0.70.0: it ends 0.00001 above the tread there. By hand: the two boxes, the two rounds, and the
/// hole's column from its floor up to the round.
#[test]
fn a_round_that_just_passes_the_tread_s_flat_part_builds_over_a_hole() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 13.29, "height": 8, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, 5.29, 8], "length": 30, "width": 8, "height": 14, "operation": "join", "targets": ["P"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 0.37, "height": 5, "base": [15, 4.22, 4], "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[5, 0, 8]], "radius": 0.46}));
    run(&mut s, "solid.fillet", json!({"edges": [[5, 5.29, 8]], "radius": 4.84}));
    let got = volume(&mut s);
    assert!((got - 6_696.550).abs() < 5e-3, "{got}");
}

/// [`low_step_with_a_blind_hole`] and its fillet, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`)
/// with the hole closed. Opened, it is shown as saved, and the rebuild says it came out differently
/// and keeps the saved one. Undo shows the rebuild: the fillet refused, and the part before it.
#[test]
fn a_low_step_0_70_0_closed_a_hole_in_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-low-step-hole-closed-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 7328.1768).abs() < 1e-3, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - 7328.1768).abs() < 1e-3, "kept: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert_eq!(errors.len(), 1, "the fillet is refused: {errors:?}");
    assert!((volume(&mut s) - blind_hole_volume()).abs() < 1e-4, "{}", volume(&mut s));
}

/// The same with the floor for the wall: a step cut out of a block, its floor 5 deep and rounded by 3
/// at the front, so that a round of 4 at the wall's foot rolls on over that round. A hole comes up
/// through the front round, and the foot's round was kept only as far as the flat floor, 15.4 mm³ too
/// much of it, with no message. It is refused, and the part stays as it was.
#[test]
fn a_foot_s_round_a_hole_in_the_floor_s_front_stops_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, -10], "length": 30, "width": 15, "height": 18, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 5, "height": 8, "operation": "cut", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 0]], "radius": 3}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 0.3, "height": 80, "base": [17, 2, -30], "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
    );
    let before = volume(&mut s);
    let made = s.execute("solid.fillet", &json!({"edges": [[15, 5, 0]], "radius": 4}));
    assert!(made.is_err(), "built with {} mm³", volume(&mut s));
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
}

/// A 30 x 26 x 10 plate below z = 0 with an 8 high step on it from y = 14 to its back and from x =
/// `from` to `to`, the step's top edge rounded by 3: its wall is flat up to z = 5.
fn step_with_a_round_top([from, to]: [f64; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, -10], "length": 30, "width": 26, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [from, 14, 0], "length": to - from, "width": 12, "height": 8, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 14, 8]], "radius": 3}));
    let expected = 30.0 * 26.0 * 10.0 + (to - from) * (12.0 * 8.0 - 9.0 * (1.0 - PI / 4.0));
    assert!((volume(&mut s) - expected).abs() < 1e-5, "{} against {expected}", volume(&mut s));
    s
}

/// The ball of radius `r` at the foot of [`step_with_a_round_top`], past the flat wall: how far its
/// centre stands from the wall, c, and the angle u its contact on the top round lies above that
/// round's axis. It touches the floor and the top round, whose axis is 3 behind the wall and 5 up: the
/// centres are r + 3 apart, r - 5 of it in height.
fn rolled_ball(r: f64) -> (f64, f64) {
    let u = ((r - 5.0) / (r + 3.0)).det_asin();
    (((r + 3.0) * (r + 3.0) - (r - 5.0) * (r - 5.0)).sqrt() - 3.0, u)
}

/// The section a round of radius `r` adds there: the trapezium between the floor and the line of the
/// two centres, c + 3 wide, r and 5 high, less the ball's sector of angle pi / 2 - u, the top round's
/// of angle u, and the 3 x 5 of the step under its axis.
fn rolled_round_section(r: f64) -> f64 {
    let (c, u) = rolled_ball(r);
    (c + 3.0) * (r + 5.0) / 2.0 - r * r * (PI / 2.0 - u) / 2.0 - 9.0 * u / 2.0 - 15.0
}

/// The section a chamfer of distance `d` adds there: it runs between the feet of the same ball, (-c, 0)
/// and (3 - 3 cos u, 5 + 3 sin u) from the wall's foot. The polygon from the first over (3, 0) and the
/// axis (3, 5) to the second, less the top round's sector and the 3 x 5 under its axis.
fn rolled_chamfer_section(d: f64) -> f64 {
    let (c, u) = rolled_ball(d);
    let (x, z) = (3.0 - 3.0 * u.det_cos(), 5.0 + 3.0 * u.det_sin());
    let polygon = (15.0 + 3.0 * z - 5.0 * x + z * c) / 2.0;
    polygon - 9.0 * u / 2.0 - 15.0
}

/// The section a chord round `chord` wide adds there: the round of the ball whose feet lie that far
/// apart, found by halving.
fn rolled_chord_section(chord: f64) -> f64 {
    let (mut low, mut high) = (5.0, 20.0);
    for _ in 0..100 {
        let r = 0.5 * (low + high);
        let (c, u) = rolled_ball(r);
        let (x, z) = (3.0 - 3.0 * u.det_cos() + c, 5.0 + 3.0 * u.det_sin());
        if x * x + z * z < chord * chord {
            low = r;
        } else {
            high = r;
        }
    }
    rolled_round_section(low)
}

/// #38792: a curvature round and a chord round at the foot of a low step, past the flat part of its
/// wall, roll on over the top round as the constant round does, and so do they, that round and a chamfer
/// on a step that is longer than the plate at both ends, where nothing goes on past the plate's ends.
/// They were built only as high as the flat wall, with a ledge there, 0.1 to 94 mm³ away from the shape
/// asked for. The curvature round's sections are its curve summed up: 8.972401 mm² at 5.75 and 11.340823 at
/// 6.75 (`curvature_added_area` in solidcore-ops' `tests/tangent_rollover.rs` has the formula).
#[test]
fn blends_at_the_foot_of_a_low_step_roll_on_over_its_top_round() {
    for ends in [[0.0, 30.0], [-3.0, 33.0]] {
        for (command, params, section) in [
            ("solid.fillet", json!({"radius": 5.1}), rolled_round_section(5.1)),
            ("solid.fillet", json!({"radius": 6.75}), rolled_round_section(6.75)),
            ("solid.chamfer", json!({"distance": 5.1}), rolled_chamfer_section(5.1)),
            ("solid.chamfer", json!({"distance": 6.75}), rolled_chamfer_section(6.75)),
            ("solid.fillet", json!({"radius": 5.75, "type": "curvature"}), 8.972401),
            ("solid.fillet", json!({"radius": 6.75, "type": "curvature"}), 11.340823),
            ("solid.fillet", json!({"radius": 8.1317, "type": "chord"}), rolled_chord_section(8.1317)),
            ("solid.fillet", json!({"radius": 9.5459, "type": "chord"}), rolled_chord_section(9.5459)),
        ] {
            let mut s = step_with_a_round_top(ends);
            let before = volume(&mut s);
            let what = format!("{command} {params}, the step from {ends:?}");
            let mut params = params;
            params["edges"] = json!([[15, 14, 0]]);
            run(&mut s, command, params);
            let (added, expected) = (volume(&mut s) - before, 30.0 * section);
            assert!((added - expected).abs() < 1e-3, "{what}: adds {added} against {expected}");
        }
    }
}

/// The part above, its step longer than the plate and its top round reached by a hole of radius 0.02
/// with its axis 0.03 behind the wall: it comes out 5 + 3 - sqrt(9 - 2.97^2) = 5.42 up, on the way of a
/// round or chamfer of 10 that rolls on up to 5 + 3 / 13 * 5 = 6.15. Whichever of the two bodies is
/// made first, and mirrored too, that is refused and the part stays as it was: the direction the
/// foot's edge is kept in decided whether it was, or was cut off at the end of the flat wall instead,
/// with a ledge and no message.
#[test]
fn a_foot_s_blend_a_hole_stops_is_refused_however_the_part_was_made() {
    for mirrored in [false, true] {
        for step_first in [false, true] {
            let y = |from: f64, to: f64| if mirrored { [-to, -from] } else { [from, to] };
            // each body from x to x, its section [y, y], [z, z]: extruded, for a box's edges run the same way in both
            let plate = ([0.0, 30.0], y(-14.0, 16.0), [-10.0, 0.0]);
            let step = ([-3.0, 33.0], y(0.0, 16.0), [0.0, 8.0]);
            let mut s = Session::default();
            for (i, ([start, end], [y0, y1], [z0, z1])) in (if step_first { [step, plate] } else { [plate, step] }).into_iter().enumerate() {
                run(
                    &mut s,
                    "sketch.create",
                    json!({"name": format!("S{i}"), "plane": {"origin": [start, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}),
                );
                let corners = [[y0, z0], [y1, z0], [y1, z1], [y0, z1]];
                for (from, to) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
                    run(&mut s, "sketch.line", json!({"points": [from, to]}));
                }
                run(&mut s, "sketch.finish", json!({}));
                let mut extrude = json!({"sketch": format!("S{i}"), "profiles": "all", "distance": end - start});
                if i == 0 {
                    extrude["operation"] = json!("new_body");
                    extrude["body_name"] = json!("A");
                } else {
                    extrude["operation"] = json!("join");
                    extrude["targets"] = json!(["A"]);
                }
                run(&mut s, "solid.extrude", extrude);
            }
            run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 8]], "radius": 3}));
            let base = [17.0, if mirrored { -0.03 } else { 0.03 }, -20.0];
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 0.02, "height": 60, "base": base, "axis": [0, 0, 1], "operation": "cut", "targets": ["A"]}),
            );
            let before = volume(&mut s);
            for (command, params) in [
                ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 10})),
                ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 10, "type": "curvature"})),
                ("solid.chamfer", json!({"edges": [[5, 0, 0]], "distance": 10})),
            ] {
                let what = format!("{command} {params}, mirrored {mirrored}, the step first {step_first}");
                assert!(s.execute(command, &params).is_err(), "{what}: adds {}", volume(&mut s) - before);
                assert!((volume(&mut s) - before).abs() < 1e-9, "{what}: the part is as it was");
            }
        }
    }
}

/// A low step, its wall flat up to 5, with a hole of radius 0.4 through it 3 up. A round of the foot rolls
/// on over the top round as it does without the hole, and is open over the hole's mouth (#39498): it adds
/// [`rolled_round_section`] times the 30 along the foot, less the hole's column, which reaches at each
/// height z from the wall to the ball, `c - sqrt(r^2 - (r - z)^2)`. The curvature round and the chord round
/// past the flat are other rounds from the foot on (just past it the curvature one adds 52 mm^3 more), but
/// came out as the plain one cut off at the end of the flat wall, with no message. They are refused.
#[test]
fn only_a_plain_fillet_rolls_on_over_a_hole_in_a_low_step_s_wall() {
    let n = 200_000;
    let by_hand = |r: f64| {
        let (c, _) = rolled_ball(r);
        let column: f64 = (0..n)
            .map(|i| {
                let z = 2.6 + 0.8 * (f64::from(i) + 0.5) / f64::from(n);
                let wide = 2.0 * (0.16 - (z - 3.0) * (z - 3.0)).max(0.0).sqrt();
                (c - (r * r - (r - z) * (r - z)).sqrt()) * wide * 0.8 / f64::from(n)
            })
            .sum();
        30.0 * rolled_round_section(r) - column
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -14, -10], "length": 30, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 16, "height": 8, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 8]], "radius": 3}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.4, "height": 30, "base": [17, -2, 3], "axis": [0, 1, 0], "operation": "cut", "targets": ["A"]}));
    let before = volume(&mut s);
    for past in [5.0015, 5.025, 5.1, 6.75] {
        for (kind, size) in [("curvature", past), ("chord", past * 2.0_f64.sqrt())] {
            let refused = s.execute("solid.fillet", &json!({"edges": [[5, 0, 0]], "radius": size, "type": kind})).is_err();
            assert!(refused, "{kind} {size}: adds {}", volume(&mut s) - before);
            assert!((volume(&mut s) - before).abs() < 1e-9, "{kind} {size}: the part is as it was");
        }
        run(&mut s, "solid.fillet", json!({"edges": [[5, 0, 0]], "radius": past}));
        let added = volume(&mut s) - before;
        assert!((added - by_hand(past)).abs() < 1e-3, "{past}: adds {added} against {}", by_hand(past));
        run(&mut s, "edit.undo", json!({}));
    }
}

/// The same step longer than the plate, and a pin or a block 20 high on the floor beside it. A chamfer
/// that rolls on over the top round fills the corner and leaves what stands out of it as it was (#43467):
/// once the pin was gone from the part, with no message, and later the chamfer was refused.
///
/// By hand: the chamfer adds its section times the plate's 30, less what it buries of the pin. Its front is
/// flat between the ball's two contacts, c before the wall on the floor and `deep` behind it, `high` up, so
/// over the pin's middle, 3 before the wall, it is `(c - 3) / (c + deep) * high` high, and it buries that
/// times the pin's area. Above the step and the chamfer, from 9 up, all 11 of the pin still stand.
#[test]
fn a_chamfer_at_the_foot_of_a_low_step_keeps_the_pin_beside_it() {
    for (stands, area) in [(json!({"radius": 1}), PI), (json!({"radius": 0.3}), 0.09 * PI), (json!({"length": 4, "width": 2}), 8.0)] {
        for ends in [[-3.0, 33.0], [0.0, 33.0]] {
            let mut s = step_with_a_round_top(ends);
            let round = stands.get("radius").is_some();
            let mut params = stands.clone();
            params["height"] = json!(20);
            params["operation"] = json!("join");
            if round {
                params["base"] = json!([15, 11, 0]);
                params["axis"] = json!([0, 0, 1]);
            } else {
                params["corner"] = json!([13, 10, 0]);
            }
            run(&mut s, if round { "solid.cylinder" } else { "solid.box" }, params);
            let before = volume(&mut s);
            for distance in [5.1, 5.75, 6.75] {
                let what = format!("{distance} beside {stands}, the step from {ends:?}");
                let (c, u) = rolled_ball(distance);
                let (deep, high) = (3.0 - 3.0 * u.det_cos(), 5.0 + 3.0 * u.det_sin());
                let expected = 30.0 * rolled_chamfer_section(distance) - area * (c - 3.0) / (c + deep) * high;
                run(&mut s, "solid.chamfer", json!({"edges": [[5, 14, 0]], "distance": distance}));
                let added = volume(&mut s) - before;
                assert!((added - expected).abs() < 1e-5, "{what}: adds {added} against {expected}");
                let above = json!({"corner": [0, 0, 9], "length": 30, "width": 26, "height": 30, "operation": "intersect", "targets": ["A"]});
                run(&mut s, "solid.box", above);
                let stands_out = volume(&mut s);
                assert!((stands_out - 11.0 * area).abs() < 1e-6, "{what}: {stands_out} of the pin above 9");
                run(&mut s, "edit.undo", json!({}));
                run(&mut s, "edit.undo", json!({}));
                assert!((volume(&mut s) - before).abs() < 1e-9, "{what}: undone");
            }
        }
    }
}

/// A step 5 high with a sharp top beside a plate 30 long, running on past it to x = 60, where a tower
/// from x = 35 on stands 3 higher and has its top edge rounded 3: the wall ends 5 up in the tower's round
/// too, but not beside the plate. So a fillet of 5.75 at the plate's foot is kept up to the step's top, as
/// without the tower. By hand, the chord fillet of the ball of radius r = 5.75 (r * sqrt 2 wide) adds the
/// integral over the 5 up of `r - sqrt(r^2 - (r - z)^2)`; the curvature one as much as without the tower.
#[test]
fn a_tower_further_along_a_step_changes_no_fillet_at_its_foot() {
    let r = 5.75_f64;
    // the ball's segment between the heights 0 and 5, from its centre r up and r out
    let arc = |z: f64| (z * (r * r - z * z).sqrt() + r * r * (z / r).det_asin()) / 2.0;
    let chord = 30.0 * (5.0 * r - (arc(r) - arc(r - 5.0)));
    let mut curvature = Vec::new();
    for tower in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -14, -10], "length": 30, "width": 30, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [-3, 0, 0], "length": 63, "width": 16, "height": 5, "operation": "join", "targets": ["A"]}));
        if tower {
            run(&mut s, "solid.box", json!({"corner": [35, 0, 5], "length": 25, "width": 16, "height": 3, "operation": "join", "targets": ["A"]}));
            run(&mut s, "solid.fillet", json!({"edges": [[50, 0, 8]], "radius": 3}));
        }
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 0]], "radius": r * 2.0_f64.sqrt(), "type": "chord"}));
        let added = volume(&mut s) - before;
        assert!((added - chord).abs() < 1e-3, "tower {tower}: the chord fillet adds {added} against {chord}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 0]], "radius": r, "type": "curvature"}));
        curvature.push(volume(&mut s) - before);
    }
    assert!((curvature[0] - curvature[1]).abs() < 1e-5, "{curvature:?}");
}

/// A curvature fillet at the foot of a step longer than the plate, and a later Press Pull of 1 on the
/// step's flat wall past the plate, 3 wide and 5 high there: 15 mm³. At 5.1, just past the flat, the
/// fillet's body is put together from parts and carries no history of its faces, at 5.75 it does. The
/// later feature finds its face as the radius goes from the one to the other and back.
#[test]
fn a_later_feature_keeps_its_face_as_a_low_step_s_fillet_grows() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "5.1"}));
    run(&mut s, "solid.box", json!({"corner": [0, -14, -10], "length": 30, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [-3, 0, 0], "length": 36, "width": 16, "height": 8, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 8]], "radius": 3}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 0]], "radius": "R", "type": "curvature"}));
    let mut filleted = Vec::new();
    for r in ["5.1", "5.75", "5.1"] {
        run(&mut s, "parameters.change", json!({"name": "R", "expression": r}));
        filleted.push(volume(&mut s));
    }
    run(&mut s, "solid.press_pull", json!({"face": [31.5, 0, 2], "distance": 1, "body": "A"}));
    for (r, filleted) in ["5.1", "5.75", "5.1"].into_iter().zip(filleted) {
        run(&mut s, "parameters.change", json!({"name": "R", "expression": r}));
        let added = volume(&mut s) - filleted;
        assert!((added - 15.0).abs() < 1e-3, "at {r}: {added}");
    }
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

/// #41502: a fillet at the foot of a 6 mm low wall rolls onto the wall's sharp top edge whether
/// the wall face is whole, split along its length below the top (once at z = 4.2, or twice at
/// z = 2.0 and z = 4.2), the floor is split along its length (once, twice, combined with a wall
/// split, or between the rolled and unrolled reach at y = -8.7), or there is a hole in the wall
/// (below the split, above it, or crossing the split). Without the fix a split wall or floor
/// either built a 123.532 mm³ ledge at the wall's top or was refused.
#[test]
fn a_split_low_wall_s_foot_round_keeps_no_ledge_with_or_without_a_hole() {
    let run_case = |wall_splits: &[f64], floor_splits: &[f64], hole_z: Option<f64>| -> f64 {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -60, -20], "length": 40, "width": 68, "height": 20, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, -20], "length": 40, "width": 8, "height": 26, "operation": "join", "targets": ["P"]}));
        for &z in wall_splits {
            // pick the wall piece spanning z
            run(
                &mut s,
                "solid.split_face",
                json!({"faces": [[2.0, 0.0, z]], "body": "P", "plane": {"origin": [0.0, 0.0, z], "normal": [0.0, 0.0, 1.0]}}),
            );
        }
        for &y in floor_splits {
            // pick the floor piece spanning y
            run(
                &mut s,
                "solid.split_face",
                json!({"faces": [[2.0, y, 0.0]], "body": "P", "plane": {"origin": [0.0, y, 0.0], "normal": [0.0, 1.0, 0.0]}}),
            );
        }
        if let Some(hz) = hole_z {
            run(
                &mut s,
                "solid.cylinder",
                json!({"base": [20.0, 10.0, hz], "axis": [0, -1, 0], "radius": 1.0, "height": 20.0, "operation": "cut", "targets": ["P"]}),
            );
        }
        run(&mut s, "solid.fillet", json!({"edges": [[2, 0, 0]], "radius": 9}));
        volume(&mut s)
    };

    // Analytic closed-form volume for r = 9 on wall height h = 6 (length 40):
    // base + wall = 56320; circle of radius 9 tangent to floor z = 0 through top rim (0, 6)
    let r = 9.0_f64;
    let h = 6.0_f64;
    let yc = (r * r - (r - h) * (r - h)).sqrt();
    let expected = 56_320.0 + 40.0 * (yc * r - 0.5 * r * r * ((r - h) / r).det_acos() - 0.5 * yc * (r - h));
    assert!((expected - 56_871.430_156).abs() < 1e-5, "{expected}");

    for (wall_splits, floor_splits) in [
        (&[][..], &[][..]),
        (&[4.2][..], &[][..]),
        (&[2.0, 4.2][..], &[][..]),
        (&[][..], &[-4.0][..]),
        (&[][..], &[-2.0, -5.0][..]),
        (&[][..], &[-2.0, -8.4553][..]),
        (&[][..], &[-2.0, -8.4848][..]),
        (&[][..], &[-2.0, -8.4858][..]),
        (&[][..], &[-2.0, -8.4953][..]),
        (&[][..], &[-2.0, -8.5553][..]),
        (&[4.2][..], &[-4.0][..]),
        (&[][..], &[-8.7][..]),
    ] {
        let got = run_case(wall_splits, floor_splits, None);
        assert!((got - expected).abs() < 1e-4, "wall_splits={wall_splits:?} floor_splits={floor_splits:?}: {got} against {expected}");
    }

    // With a hole of radius 1.0 in the wall: below the split (z = 2.5), crossing it (z = 4.2),
    // and above a lower split (z = 4.5 with split at 2.0). Each must match the unsplit wall with
    // the same hole.
    for (splits, hz) in [(&[4.2][..], 2.5), (&[4.2][..], 4.2), (&[2.0][..], 4.5)] {
        let whole = run_case(&[], &[], Some(hz));
        let split = run_case(splits, &[], Some(hz));
        assert!((split - whole).abs() < 1e-4, "splits={splits:?} hole_z={hz}: {split} against {whole}");
    }

    // Floor split directly on (or within the narrow tolerance band of) the line where the rolled
    // fillet ends: wall 2 + R5 (splits -2, -4 -> 40896.352 mm³) and wall 6 + R9 (splits -sqrt(72)/2,
    // -sqrt(72) -> 42951.430 mm³) build the exact rolled solid, and no offset near that line ever
    // silently falls back to a flat ledge.
    for &(h, r) in &[(2.0_f64, 5.0_f64), (6.0, 9.0)] {
        let d = (r * r - (r - h) * (r - h)).sqrt();
        let expected_sized = 40.0 * 50.0 * 20.0 + 40.0 * 10.0 * h + 40.0 * (d * r - 0.5 * r * r * ((r - h) / r).det_acos() - 0.5 * d * (r - h));
        for dy in [-7e-5_f64, -4e-5, -2e-5, -1e-5, 0.0, 1e-5, 2e-5, 4e-5, 5e-5, 7e-5] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -40, -20], "length": 40, "width": 50, "height": 20, "operation": "new", "body_name": "P"}));
            run(
                &mut s,
                "solid.box",
                json!({"corner": [0, 0, -20], "length": 40, "width": 10, "height": 20.0 + h, "operation": "join", "targets": ["P"]}),
            );
            for y in [-0.5 * d, -d + dy] {
                run(
                    &mut s,
                    "solid.split_face",
                    json!({"faces": [[3.0, y, 0.0]], "body": "P", "plane": {"origin": [0.0, y, 0.0], "normal": [0.0, 1.0, 0.0]}}),
                );
            }
            s.execute("solid.fillet", &json!({"edges": [[3, 0, 0]], "radius": r})).unwrap_or_else(|e| panic!("h={h} r={r} dy={dy}: {e}"));
            let got = volume(&mut s);
            assert!((got - expected_sized).abs() < 1e-3, "h={h} r={r} dy={dy}: {got} against {expected_sized}");
        }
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

/// The part of #41435: a floor and a wall 7.2969 high that leans 1.7119 over it, 40 long. A round at its
/// foot fits on the wall up to a radius of 5.94014.
fn leaning_low_wall() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    let outline = [[-12.0, -5.0], [16.77, -5.0], [16.77, 0.0], [0.0, 0.0], [1.7119, 7.2969], [-12.0, 7.2969]];
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "operation": "new", "body_name": "P"}));
    s
}

/// What a round of radius `r`, too large for the wall of [`leaning_low_wall`], adds, by hand: its circle
/// lies on the floor and touches the wall's top edge, so its centre is `r` up and `r` from that edge.
/// The quadrilateral of the foot, the floor's contact, the centre and the edge, less the sector.
fn rolled_onto_the_leaning_wall(r: f64) -> f64 {
    let (x, h) = (1.7119, 7.2969);
    let ahead = (r * r - (h - r) * (h - r)).sqrt();
    let centre = x + ahead;
    let turned = PI / 2.0 + ((h - r) / r).det_asin();
    40.0 * (0.5 * (centre * r + centre * h - x * r) - 0.5 * r * r * turned)
}

/// #41435: a round only just too large for a leaning wall ended beside the wall's top edge, 0.004 to 0.099
/// mm³ too large, from 5.96 on with a ledge less than 0.001 wide between the two. It ends on the edge
/// from the first radius that does not fit on the wall, and leaves no face of the wall or a ledge.
#[test]
fn a_round_just_too_large_for_a_leaning_wall_ends_on_its_top_edge() {
    for r in [5.941, 5.945, 5.95, 5.96, 5.98, 5.99, 6.05] {
        let mut s = leaning_low_wall();
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[0, -20, 0]], "radius": r}));
        let (added, expected) = (volume(&mut s) - before, rolled_onto_the_leaning_wall(r));
        assert!((added - expected).abs() < 1e-6, "{r}: {added} against {expected}");
    }
}

/// [`leaning_low_wall`] with a round of 5.98 saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`), its
/// ledge beside the wall's top edge. Opened, it is shown as saved, and the rebuild says it came out differently and
/// keeps the saved one. Undo shows the rebuild.
#[test]
fn a_round_0_73_0_ended_beside_a_wall_s_top_edge_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-just-too-large-for-its-wall-0.73.0.sc");
    let wall = volume(&mut leaning_low_wall());
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 10_022.924).abs() < 1e-3, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - 10_022.924).abs() < 1e-3, "kept: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let expected = wall + rolled_onto_the_leaning_wall(5.98);
    assert!((volume(&mut s) - expected).abs() < 1e-6, "{} against {expected}", volume(&mut s));
}

/// The body with the section `outline` in x and z, `length` long, its corner at the origin the foot of a
/// wall (#41855): as drawn, mirrored in x, or turned by 33 degrees about that foot.
fn leaning_wedge(outline: &[[f64; 2]], length: f64, placed: &str) -> Session {
    let mut s = Session::default();
    let sign = if placed == "mirrored" { -1.0 } else { 1.0 };
    let outline: Vec<[f64; 2]> = outline.iter().map(|[x, z]| [sign * x, *z]).collect();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": length, "operation": "new", "body_name": "P"}));
    if placed == "turned" {
        run(&mut s, "solid.move", json!({"bodies": ["P"], "axis": [0, 1, 0], "origin": [0, 0, 0], "angle": 33}));
    }
    s
}

/// The section of #41855's second part: a wall that leans 2 over the floor, 3.5 high, and ends there in a
/// wedge of `wedge` degrees.
fn wedge_section(wedge: f64) -> [[f64; 2]; 6] {
    let slope = 3.5_f64.det_atan2(2.0) - wedge.to_radians();
    [[-10.0, -30.0], [12.0, -30.0], [12.0, 0.0], [0.0, 0.0], [2.0, 3.5], [-10.0, 3.5 - 12.0 * slope.det_tan()]]
}

/// #41855: a round at the foot of a leaning wall that ends in a thin wedge, its ball too large for the wall,
/// was built as if the wall went on and cut off at its top: 196.811 for 124.367 mm³ on the first part, with no
/// message. The ball rolls on the top edge (`x`, `h`), whatever the wedge behind it.
///
/// By hand: the ball's circle touches the floor and passes that edge, so its centre is `r` up and `s` on from
/// the edge, `s² = r² - (r - h)² = h (2 r - h)`. The section is the quadrilateral of the foot, the floor's
/// contact at `x + s`, the centre and the edge, less the sector of `acos((r - h) / r)`:
/// `((x + s) h + s r - r² acos((r - h) / r)) / 2`. That is 124.367369 and, for every wedge, 158.898242.
///
/// A ball of 2 fits on the second part's wall: with the faces open by `a`, `tan a = 3.5 / 2`, its contacts are
/// `2 / tan(a / 2) = 3.446` from the foot, less than the wall's 4.031. It adds
/// `r² (1 / tan(a / 2) - (π - a) / 2)` along the edge.
#[test]
fn a_ball_too_large_for_a_leaning_wall_with_a_thin_top_rolls_on_its_top_edge() {
    let rolled = |[x, h]: [f64; 2], r: f64| {
        let s = (h * (2.0 * r - h)).sqrt();
        0.5 * ((x + s) * h + s * r - r * r * ((r - h) / r).det_acos())
    };
    let first = [[-5.846_606, -11.605_35], [8.142_39, -11.605_35], [8.142_39, 0.0], [0.0, 0.0], [1.530_756, 2.881_161], [-5.846_606, -7.295_929]];
    let open = 3.5_f64.det_atan2(2.0);
    let fits = 4.0 * (1.0 / (open / 2.0).det_tan() - (PI - open) / 2.0);
    let mut cases = vec![(first, 24.845_149, 3.868_45, 24.845_149 * rolled([1.530_756, 2.881_161], 3.868_45))];
    assert!((cases[0].3 - 124.367_369).abs() < 1e-6 && (20.0 * rolled([2.0, 3.5], 5.0) - 158.898_242).abs() < 1e-6);
    for wedge in [5.0, 8.0, 10.7, 17.0, 20.0, 35.0] {
        cases.push((wedge_section(wedge), 20.0, 5.0, 20.0 * rolled([2.0, 3.5], 5.0)));
        cases.push((wedge_section(wedge), 20.0, 2.0, 20.0 * fits));
    }
    for (outline, length, r, expected) in cases {
        for placed in ["as drawn", "mirrored", "turned"] {
            let mut s = leaning_wedge(&outline, length, placed);
            let before = volume(&mut s);
            let foot = [0.0, -length / 2.0, 0.0];
            run(&mut s, "solid.fillet", json!({"edges": [foot], "radius": r}));
            let added = volume(&mut s) - before;
            assert!((added - expected).abs() < 1e-4, "{outline:?} {placed}, {r}: {added} against {expected}");
        }
    }
}

/// The round of 5 of the test above on the second part with a wedge of 8 degrees, beside what stands in the
/// way of the check for its ledge (#41855). By hand, with the ball's centre `(c, 5) = (6.769696, 5)` from the
/// foot and 158.898242 the whole round:
///
/// - a hole of radius 0.6 down through the floor, 3.6 from the foot and so clear of the wall, whose top is 2
///   from it: the round is open over it, less `5 - (5² - (c - x)²)^½` over the hole's circle;
/// - a hole of radius 0.4 square to the wall, 1.5 up it, at the edge's middle. The ball's centre lies
///   `(2 c + 3.5 · 5) / 4.0311 = 7.700` up the wall, more than 5 past the hole, so a line out of the hole meets
///   the floor and not the ball, `(3.5 / 2) u` from the wall at `u` up it. Over the circle that is
///   `1.75 · 1.5 · π 0.4²`. The hole is longer across than the wedge is thick there, so the round may be refused,
///   but never built another way;
/// - the wall runs on past the floor's end and is twice as high there, so no face square to the edge ends the
///   round on the wall. It may be refused, but where it is built it is the whole one.
#[test]
fn a_ball_on_a_thin_top_edge_beside_a_hole_or_a_higher_wall_leaves_no_ledge() {
    let (r, whole) = (5.0_f64, 158.898_242);
    let c = 2.0 + (r * r - 1.5 * 1.5).sqrt();
    let fillet = json!({"edges": [[0, -4, 0]], "radius": r});
    let part = || leaning_wedge(&wedge_section(8.0), 20.0, "as drawn");

    let mut s = part();
    let bore = json!({"radius": 0.6, "height": 32, "base": [3.6, -10, -31], "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]});
    run(&mut s, "solid.cylinder", bore);
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", fillet.clone());
    let strips = 20_000_u32;
    let over: f64 = (0..strips)
        .map(|i| {
            let a = PI * (f64::from(i) + 0.5) / f64::from(strips);
            let short = c - (3.6 - 0.6 * a.det_cos());
            (r - (r * r - short * short).sqrt()) * 2.0 * (0.6 * a.det_sin()).det_powi(2) * PI / f64::from(strips)
        })
        .sum();
    let (added, expected) = (volume(&mut s) - before, whole - over);
    assert!((added - expected).abs() < 1e-4, "a hole in the floor: {added} against {expected}");

    let mut s = part();
    let long = 2.0_f64.det_hypot(3.5);
    let (up, out) = ([2.0 / long, 3.5 / long], [3.5 / long, -2.0 / long]);
    let base = [1.5 * up[0] + 0.5 * out[0], -10.0, 1.5 * up[1] + 0.5 * out[1]];
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 0.4, "height": 30, "base": base, "axis": [-out[0], 0, -out[1]], "operation": "cut", "targets": ["P"]}),
    );
    let before = volume(&mut s);
    let made = s.execute("solid.fillet", &fillet);
    let (added, expected) = (volume(&mut s) - before, if made.is_ok() { whole - 1.75 * 1.5 * PI * 0.16 } else { 0.0 });
    let made = made.err().map(|e| e.to_string());
    assert!((added - expected).abs() < 1e-4, "a hole in the wall, {made:?}: {added} against {expected}");
    assert!(made.as_ref().is_none_or(|e| e.contains("larger than the faces")), "a hole in the wall: {made:?}");

    let mut s = part();
    let slope = 3.5_f64.det_atan2(2.0) - 8.0_f64.to_radians();
    let higher = [[-10.0, -30.0], [0.0, -30.0], [0.0, 0.0], [4.0, 7.0], [-10.0, 7.0 - 14.0 * slope.det_tan()]];
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "H"}));
    run(&mut s, "sketch.line", json!({"points": higher, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": 6, "operation": "join", "targets": ["P"]}));
    let before = volume(&mut s);
    let made = s.execute("solid.fillet", &fillet);
    let (added, expected) = (volume(&mut s) - before, if made.is_ok() { whole } else { 0.0 });
    let made = made.err().map(|e| e.to_string());
    assert!((added - expected).abs() < 1e-4, "a higher wall past the floor's end, {made:?}: {added} against {expected}");
    assert!(made.as_ref().is_none_or(|e| e.contains("larger than the faces")), "a higher wall past the floor's end: {made:?}");

    // An arm 0.4 thick on a foot 8 from the edge reaches into the round, 0.7 over the floor. The round is
    // refused for it, on a block of 1 m too, where all of the arm is 1 part in 10⁸ of the body.
    for block in [None, Some(1000.0)] {
        let mut s = part();
        let mut join = |size: [f64; 3], corner: [f64; 3]| {
            run(
                &mut s,
                "solid.box",
                json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "operation": "join", "targets": ["P"]}),
            );
        };
        if let Some(b) = block {
            join([b, b, b], [-0.5 * b, -10.0 - 0.5 * b, -30.0 - b]);
        }
        join([5.5, 4.0, 0.4], [3.5, -12.0, 0.7]);
        join([1.0, 4.0, 1.1], [8.0, -12.0, 0.0]);
        let before = volume(&mut s);
        let refused = s.execute("solid.fillet", &fillet).unwrap_err().to_string();
        assert!(refused.contains("larger than the faces"), "an arm in the way, {block:?}: {refused}");
        assert!((volume(&mut s) - before).abs() < 1e-4, "an arm in the way, {block:?}");
    }
}

/// A rib 3 high on a plate's side, 2.5 beside a slot 4.4 wide that ends `above` its top (#43680).
fn rib_beside_a_slot(above: f64) -> Session {
    let mut s = Session::default();
    let mut bar = |name: &str, y: f64, [x0, x1]: [f64; 2], [z0, z1]: [f64; 2], extrude: serde_json::Value| {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": name}));
        run(&mut s, "sketch.line", json!({"points": [[x0, z0], [x1, z0], [x1, z1], [x0, z1]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", extrude);
    };
    bar("Plate", 0.0, [-15.0, 25.0], [0.0, 9.0], json!({"sketch": "Plate", "distance": 12, "operation": "new", "body_name": "P"}));
    bar("Slot", 3.0, [2.5, 6.9], [-1.0, 5.0 + above], json!({"sketch": "Slot", "distance": 8, "operation": "cut", "targets": ["P"]}));
    bar("Rib", 8.0, [-4.0, 0.0], [2.0, 5.0], json!({"sketch": "Rib", "distance": 8.5, "operation": "join", "targets": ["P"]}));
    s
}

/// What a round of radius `r`, more than the 2.5 to the slot, adds at the foot of [`rib_beside_a_slot`], by
/// hand: its circle touches the rib and the slot's near edge, so its centre is `r` from the rib and `up`
/// over the plate's side. The 2.5 x `up` under it less the part of its disc there.
fn round_ending_on_the_slot(r: f64) -> f64 {
    let past = r - 2.5;
    let up = (r * r - past * past).sqrt();
    let disc = 0.5 * (r * r * (PI / 2.0 - (past / r).det_asin()) - past * up);
    3.0 * (2.5 * up - disc)
}

/// #43680: beside a slot that ends just above a rib's top, or whose far side is less than two radii from the
/// rib, a round at the rib's foot was built on the plate as if there were no slot, and cut off at the slot: 7.742
/// for 6.648 mm³ at a radius of 3.5, with no message.
#[test]
fn a_foot_round_beside_a_slot_ends_on_the_slots_near_edge() {
    for (above, r) in [(0.001, 3.1), (0.02, 3.1), (0.05, 3.1), (0.09, 3.1), (0.2, 3.1), (1.0, 3.4), (1.0, 3.5), (1.0, 3.6), (1.0, 4.4)] {
        let mut s = rib_beside_a_slot(above);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 3.5]], "radius": r}));
        let (added, expected) = (volume(&mut s) - before, round_ending_on_the_slot(r));
        assert!((added - expected).abs() < 1e-5, "{above} above, {r}: {added} against {expected}");
    }
}

/// [`rib_beside_a_slot`], the slot 1 above the rib, with a round of 3.6 saved by SolidCraft 0.76.0
/// (`solidcraft-cli run --save`), 1.291 mm³ too large. Opened, it is shown as saved, and the rebuild says it came
/// out differently and keeps the saved one. Undo shows the rebuild.
#[test]
fn a_foot_round_0_76_0_built_over_a_slot_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-foot-beside-a-slot-0.76.0.sc");
    let plain = volume(&mut rib_beside_a_slot(1.0));
    let saved = plain + 8.156_18;
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - saved).abs() < 1e-3, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-3, "kept: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let expected = plain + round_ending_on_the_slot(3.6);
    assert!((volume(&mut s) - expected).abs() < 1e-5, "{} against {expected}", volume(&mut s));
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

/// The round of 9 mm at the foot of a wall 6 mm high, over `holes` in the floor (the middle in x and y,
/// the radius and the lower end of each) that the foot of a `boss` 0.5 mm high covers in part, and the
/// boss's own bore: the part as made with the round last, and as it should be: the round, the holes less
/// what the boss covers of them, the boss and its bore.
fn round_beside_a_boss_over(holes: &[[f64; 4]], boss: [f64; 3], bore: Option<[f64; 4]>) -> (f64, f64) {
    let bare = [
        ("solid.box", json!({"corner": [0, -40, -20], "length": 60, "width": 60, "height": 20, "operation": "new", "body_name": "B"})),
        ("solid.box", json!({"corner": [0, 0, -20], "length": 60, "width": 20, "height": 26, "operation": "join", "targets": ["B"]})),
    ];
    let round = ("solid.fillet", json!({"edges": [[2, 0, 0]], "radius": 9}));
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

/// #39498: where the foot of a boss covers part of a hole in the floor, the round is open over what is
/// left of the hole, and not over the boss too.
#[test]
fn a_round_over_a_hole_that_a_boss_covers_in_part_is_open_over_the_rest_alone() {
    let through = [30.0, -3.0, 1.0, -30.0];
    let boss = [31.0, -3.0, 1.0];
    for (what, holes, boss, bore) in [
        ("through", vec![through], boss, None),
        ("deeper than the boss", vec![[30.0, -3.0, 1.0, -3.0]], boss, None),
        ("less deep than the boss", vec![[30.0, -3.0, 1.0, -0.5]], boss, None),
        ("a boss with a bore", vec![through], boss, Some([31.2, -3.0, 0.4, -30.0])),
        ("two holes", vec![[30.0, -3.0, 0.9, -30.0], [32.4, -3.0, 0.9, -30.0]], [31.2, -3.0, 0.8], None),
    ] {
        let (made, right) = round_beside_a_boss_over(&holes, boss, bore);
        assert!((made - right).abs() < 1e-3, "{what}: {made} against {right}");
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

/// #39498: a round hole that leans by up to 1.1 degrees, with the foot of a boss over part of it, is open
/// along its axis over the rest: the round of 9 mm over it is the round made first, less the hole outside
/// the boss, with the boss and its bore on it.
#[test]
fn a_round_over_a_leaning_hole_that_a_boss_covers_in_part_is_open_along_its_axis() {
    let bare = [
        ("solid.box", json!({"corner": [0, -40, -20], "length": 60, "width": 60, "height": 20, "operation": "new", "body_name": "B"})),
        ("solid.box", json!({"corner": [0, 0, -20], "length": 60, "width": 20, "height": 26, "operation": "join", "targets": ["B"]})),
    ];
    let round = ("solid.fillet", json!({"edges": [[2, 0, 0]], "radius": 9}));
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
        let made = [&bare[..], &[hole("cut")], &stands, std::slice::from_ref(&round)].concat();
        let covered = json!({"base": [31.2, -3.4, -1], "axis": [0, 0, 1], "radius": 0.9, "height": 80, "operation": "cut", "targets": ["T"]});
        let less =
            [round.clone(), hole("new"), ("solid.cylinder", covered), ("solid.combine", json!({"target": "B", "tools": ["T"], "operation": "cut"}))];
        let right = [&bare[..], &less, &stands].concat();
        let (made, right) = (built(&made).unwrap(), built(&right).unwrap());
        assert!((made - right).abs() < 1e-3, "{degrees} degrees, {deep} deep, bore {bore:?}: {made} against {right}");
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

/// A 30 by 30 plate 10 mm thick, a step 8 mm high on it whose upper edge is rounded with 3 mm, so that
/// its wall is flat up to 5 mm, and with `hole` a hole of 0.8 mm diameter through the wall, 3 mm above the
/// plate. `past`: how far the step runs past the plate at each side.
fn step_with_a_flat_wall(past: f64, hole: bool) -> Vec<(&'static str, serde_json::Value)> {
    let mut steps = vec![
        ("solid.box", json!({"corner": [0, -14, -10], "length": 30, "width": 30, "height": 10, "body_name": "B"})),
        ("solid.box", json!({"corner": [-past, 0, 0], "length": 30.0 + 2.0 * past, "width": 16, "height": 8, "operation": "join", "targets": ["B"]})),
        ("solid.fillet", json!({"edges": [[15, 0, 8]], "radius": 3})),
    ];
    steps.extend(hole.then(through_the_wall));
    steps
}

/// The hole of [`step_with_a_flat_wall`].
fn through_the_wall() -> (&'static str, serde_json::Value) {
    ("solid.cylinder", json!({"radius": 0.4, "height": 40, "base": [17, -13, 3], "axis": [0, 1, 0], "operation": "cut", "targets": ["B"]}))
}

/// The volume of [`step_with_a_flat_wall`] with the hole and a blend at the step's foot, by hand, and the
/// blend's width from contact to contact: a ball of `r` touches the plate and the round of 3 mm above the
/// wall, the section is bounded by the ball or by the straight line between the two contacts, and the
/// hole goes on through it.
fn blended_step_by_hand(past: f64, r: f64, straight: bool) -> (f64, f64) {
    let foot = ((r + 3.0) * (r + 3.0) - (r - 5.0) * (r - 5.0)).sqrt() - 3.0;
    let turn = ((r - 5.0) / (r + 3.0)).det_asin();
    let (deep, high) = (3.0 - 3.0 * turn.det_cos(), 5.0 + 3.0 * turn.det_sin());
    let top = |y: f64| if straight { (y + foot) / (deep + foot) * high } else { r - (r * r - (y + foot) * (y + foot)).max(0.0).sqrt() };
    let strips = 100_000_u32;
    let middles = |span: f64| (0..strips).map(move |i| span * (f64::from(i) + 0.5) / f64::from(strips));
    let before: f64 = middles(foot).map(|y| top(y - foot)).sum::<f64>() * foot / f64::from(strips);
    // over the round of 3 mm, which starts upright: strips of t with y = t * t
    let root = deep.sqrt();
    let over: f64 = middles(root).map(|t| (top(t * t) - 5.0 - (9.0 - (3.0 - t * t) * (3.0 - t * t)).max(0.0).sqrt()) * 2.0 * t).sum::<f64>() * root
        / f64::from(strips);
    let hole: f64 = middles(0.8)
        .map(|s| {
            let z = 2.6 + s;
            let front = if straight { z / high * (deep + foot) } else { (r * r - (r - z) * (r - z)).sqrt() };
            (foot - front) * 2.0 * (0.16 - (s - 0.4) * (s - 0.4)).max(0.0).sqrt()
        })
        .sum::<f64>()
        * 0.8
        / f64::from(strips);
    let part = 9000.0 + (30.0 + 2.0 * past) * (128.0 - 9.0 * (1.0 - PI / 4.0)) - PI * 0.16 * 16.0;
    (part + 30.0 * (before + over) - hole, ((deep + foot) * (deep + foot) + high * high).sqrt())
}

/// A fillet or chamfer at the foot of a low step that runs past the end of the flat wall is refused
/// where a hole in the wall is in its way. The refusal says so, for every kind, and names no size: the
/// chamfer once said the largest that fits is 3.399 mm, the largest under the hole, though 4.995 mm
/// builds (#42428). What it says to do is done here: the blend first and the hole after it builds.
#[test]
fn a_blend_a_hole_in_a_low_wall_stops_says_to_make_the_hole_after_it() {
    let chamfer = |more: serde_json::Value| {
        let mut p = json!({"edges": [[5, 0, 0]], "distance": 5.5});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ("solid.chamfer", p)
    };
    let fillet = |kind: &str, size: f64| ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": size, "type": kind}));
    // the chord fillet as wide as the ball of 5.5 mm is from contact to contact
    let (_, chord) = blended_step_by_hand(0.0, 5.5, false);
    // whether the section is straight, where it is known by hand
    for (past, what, blend, straight) in [
        (0.0, "chamfer", chamfer(json!({})), Some(true)),
        (3.0, "chamfer", chamfer(json!({})), Some(true)),
        (0.0, "chamfer", chamfer(json!({"distance2": 5.4})), None),
        (0.0, "fillet", fillet("curvature", 5.5), None),
        (0.0, "fillet", fillet("chord", chord), Some(false)),
        (3.0, "fillet", fillet("constant", 5.5), Some(false)),
        (3.0, "fillet", fillet("chord", chord), Some(false)),
    ] {
        let refused = built(&[step_with_a_flat_wall(past, true), vec![blend.clone()]].concat()).unwrap_err().to_string();
        assert!(refused.contains("the hole at (17.000, 0.000, 3.000) is in the way"), "{past} {blend:?}: {refused}");
        assert!(refused.contains(&format!("make the hole after the {what}")), "{past} {blend:?}: {refused}");
        for size in ["that fits", "it builds at", "limits the"] {
            assert!(!refused.contains(size), "{past} {blend:?}: {refused}");
        }
        let after = built(&[step_with_a_flat_wall(past, false), vec![blend.clone(), through_the_wall()]].concat())
            .unwrap_or_else(|e| panic!("{past} {blend:?}: {e}"));
        if let Some(straight) = straight {
            let (right, _) = blended_step_by_hand(past, 5.5, straight);
            assert!((after - right).abs() < 1e-3, "{past} {blend:?}: {after} against {right}");
        }
    }
    // so for a hole that widens to its mouth
    let widened = (
        "solid.cone",
        json!({"radius": 0.8, "top_radius": 0.4, "height": 0.4, "base": [17, 0, 3], "axis": [0, 1, 0], "operation": "cut", "targets": ["B"]}),
    );
    let refused = built(&[step_with_a_flat_wall(0.0, true), vec![widened, chamfer(json!({}))]].concat()).unwrap_err().to_string();
    assert!(refused.contains("the hole at (17.000, 0.000, 3.000) is in the way"), "{refused}");
    // and for two holes, which it counts
    let second =
        ("solid.cylinder", json!({"radius": 0.4, "height": 40, "base": [9, -13, 3], "axis": [0, 1, 0], "operation": "cut", "targets": ["B"]}));
    let refused = built(&[step_with_a_flat_wall(0.0, true), vec![second, chamfer(json!({}))]].concat()).unwrap_err().to_string();
    assert!(refused.contains("builds without the 2 holes near its edge") && refused.contains("make them after the chamfer"), "{refused}");
    // under the end of the flat wall the chamfer is built over the hole, at a size the old words ruled out
    let mut under = chamfer(json!({}));
    under.1["distance"] = json!(4.995);
    built(&[step_with_a_flat_wall(0.0, true), vec![under]].concat()).unwrap();
}

/// Where no hole is in the way of such a blend, its refusal is the one it was: the gap under a step that
/// runs past its plate is no hole. Such a step has no chamfer of 5.001 mm with
/// or without a hole: nobody is told to make the hole after it, and no size is named, for the 3.399 mm under it is not the largest.
#[test]
fn a_blend_past_a_low_wall_names_no_hole_that_is_not_in_its_way() {
    let chamfer = |d: f64| ("solid.chamfer", json!({"edges": [[5, 0, 0]], "distance": d}));
    let refusal = |steps: &[(&str, serde_json::Value)]| built(steps).unwrap_err().to_string();
    let refused = refusal(&[step_with_a_flat_wall(3.0, false), vec![chamfer(5.001)]].concat());
    assert!(!refused.contains("hole") && refused.contains("the largest distance that fits is 5 mm"), "{refused}");
    let refused = refusal(&[step_with_a_flat_wall(3.0, true), vec![chamfer(5.001)]].concat());
    assert!(refused.ends_with("the chamfer does not build at this size beside the hole at (17.000, 0.000, 3.000)"), "{refused}");
    // a pin 1 in radius that touches the end of the plate's flat, 5 in front of the step, stops both of
    // these, not the hole in the wall 7 mm beside it
    let front = ("solid.fillet", json!({"edges": [[15, -14, 0]], "radius": 9}));
    let pin = ("solid.cylinder", json!({"radius": 1, "height": 5, "base": [24, -4, -1], "axis": [0, 0, 1], "operation": "join", "targets": ["B"]}));
    for blend in [chamfer(5.5), ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 5.5}))] {
        let mut steps = step_with_a_flat_wall(0.0, false);
        steps.extend([front.clone(), pin.clone(), through_the_wall(), blend]);
        let refused = refusal(&steps);
        assert!(refused.contains("larger than the faces beside its edges allow") && refused.contains("limited by the face"), "{refused}");
        assert!(!refused.contains("the hole at") && !refused.contains("that fits") && !refused.contains("geometry limits"), "{refused}");
    }
}

/// #43090: [`step_with_a_round_top`] longer than its plate, with a boss 1 high beside the step's foot, on
/// the floor or on the wall, and a blind hole in its top. A round past the flat wall covers the boss: the
/// hole goes on up through it, or the round is refused for it. It was filled, with no message, by a round
/// built between the plate's ends. Without the hole the round covers the boss as before.
///
/// By hand: the plate, the step 36 long and the round's section times the plate's 30, less the hole from
/// 0.5 over the face the boss stands on up to the ball. The curvature round is held to the part with the
/// round made first.
#[test]
fn a_round_past_a_low_step_s_flat_fills_no_hole_in_a_boss_beside_it() {
    let (bore, off) = (0.25_f64, 1.5_f64);
    let before = 30.0 * 26.0 * 10.0 + 36.0 * (12.0 * 8.0 - 9.0 * (1.0 - PI / 4.0));
    for (on, base, mouth, axis) in
        [("the floor", [15.0, 14.0 - off, -1.0], [15.0, 14.0 - off, 0.5], [0, 0, 1]), ("the wall", [15.0, 15.0, off], [15.0, 13.5, off], [0, -1, 0])]
    {
        for r in [5.75, 6.75] {
            let (c, _) = rolled_ball(r);
            // the hole's column in strips across it, each `at` from the foot
            let strips = 20_000_u32;
            let column: f64 = (0..strips)
                .map(|i| {
                    let across = bore * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
                    let at = off + across;
                    let height = if on == "the floor" { r - (r * r - (at - c) * (at - c)).sqrt() } else { c - (r * r - (at - r) * (at - r)).sqrt() };
                    (height - 0.5) * 2.0 * (bore * bore - across * across).sqrt() * 2.0 * bore / f64::from(strips)
                })
                .sum();
            let whole = before + 30.0 * rolled_round_section(r);
            for kind in ["constant", "curvature"] {
                let what = format!("{kind} {r}, the boss on {on}");
                let boss =
                    |s: &mut Session| run(s, "solid.cylinder", json!({"base": base, "axis": axis, "radius": 0.5, "height": 2, "operation": "join"}));
                let hole = |s: &mut Session| {
                    run(s, "solid.cylinder", json!({"base": mouth, "axis": axis, "radius": bore, "height": 30, "operation": "cut"}))
                };
                let round = json!({"edges": [[15, 14, 0]], "radius": r, "type": kind});

                let mut s = step_with_a_round_top([-3.0, 33.0]);
                boss(&mut s);
                run(&mut s, "solid.fillet", round.clone());
                let covered = volume(&mut s);
                let mut s = step_with_a_round_top([-3.0, 33.0]);
                run(&mut s, "solid.fillet", round.clone());
                let plain = volume(&mut s);
                assert!((covered - plain).abs() < 1e-5, "{what}: {covered} over a boss with no hole, against {plain}");
                boss(&mut s);
                hole(&mut s);
                let right = volume(&mut s);
                if kind == "constant" {
                    assert!((plain - whole).abs() < 1e-5, "{what}: {plain} against {whole}");
                    assert!((right - (whole - column)).abs() < 1e-4, "{what}: {right} against {}", whole - column);
                }

                let mut s = step_with_a_round_top([-3.0, 33.0]);
                boss(&mut s);
                hole(&mut s);
                let asked = volume(&mut s);
                match s.execute("solid.fillet", &round) {
                    Ok(_) => {
                        let made = volume(&mut s);
                        assert!((made - right).abs() < 1e-4, "{what}: {made} against {right}");
                    }
                    Err(e) => {
                        let e = e.to_string();
                        // the one says which hole is lost, the other (#42428) also what to do about it
                        let named = e.contains("would remove the hole inside its band")
                            || e.contains("is in the way of the fillet") && e.contains("make the hole after the fillet");
                        assert!(named, "{what}: {e}");
                        assert!((volume(&mut s) - asked).abs() < 1e-9, "{what}: the part is as it was");
                    }
                }
            }
        }
    }
}

/// A step with a short tube inside a fillet of 5 at its foot, the tube's hole ending level with the
/// floor, and a slot further along whose near side the fillet runs over (#43900, #44189).
///
/// The slot with upright sides keeps the fillet, and the tube's hole stays open. By hand: the step
/// less the slot, plus the fillet's section times 40, less what of it lies over the slot (from 4.5 to
/// 5 off the wall) and over the hole. The tube itself is inside the fillet. Beside a slot whose sides
/// lean out the fillet is refused, and the part stays as it was: it was built with upright ends over
/// the slot, 0.225 mm³ too large.
#[test]
fn a_fillet_over_a_short_tube_beside_a_slot_keeps_the_hole_or_is_refused() {
    let part = |leaning: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [10, -11.5, 9], "radius": 0.5, "height": 1.4, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [10, -11.5, 10], "radius": 0.25, "height": 30, "operation": "cut"}));
        if leaning {
            let plane = json!({"origin": [0, -12, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
            run(&mut s, "sketch.create", json!({"plane": plane, "name": "S"}));
            run(&mut s, "sketch.line", json!({"points": [[24, 6], [27, 6], [28.6, 10], [22.4, 10]], "closed": true}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 5, "operation": "cut"}));
        } else {
            run(&mut s, "solid.box", json!({"corner": [24, -17, 6], "length": 3, "width": 2.5, "height": 40, "operation": "cut"}));
        }
        s
    };
    let fillet = json!({"edges": [[3, -10, 10]], "radius": 5});

    let mut s = part(false);
    run(&mut s, "solid.fillet", fillet.clone());
    // how high the fillet stands at `y` off the wall
    let high = |y: f64| 5.0 - (25.0 - (5.0 - y) * (5.0 - y)).sqrt();
    let strips = 20_000_u32;
    let hole: f64 = (0..strips)
        .map(|i| {
            let across = 0.25 * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
            high(1.5 + across) * 2.0 * (0.0625 - across * across).sqrt() * 0.5 / f64::from(strips)
        })
        .sum();
    let over_the_slot = 3.0 * (2.5 - 0.5 * (0.5 * 24.75_f64.sqrt() + 25.0 * 0.1_f64.det_asin()));
    let want = 16_800.0 - 30.0 + 40.0 * 25.0 * (1.0 - PI / 4.0) - over_the_slot - hole;
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-5, "{got} against {want}");

    let mut s = part(true);
    let before = volume(&mut s);
    let refused = s.execute("solid.fillet", &fillet).expect_err("the ends would stand upright");
    assert!(refused.to_string().contains("would remove the hole inside its band"), "{refused}");
    assert!((volume(&mut s) - before).abs() < 1e-9);
}

/// #45474: a hole through a leaning wall continues straight along its own walls through a foot
/// fillet or chamfer, rather than bending square to the leaning wall. Both orders (hole first vs
/// blend first) produce the same volume and face count across lean angles (over and away),
/// radii, chamfers, square holes, and obround slots.
#[test]
fn a_hole_through_a_leaning_wall_continues_straight_through_its_foot_blend() {
    #[derive(Clone, Copy)]
    enum HoleKind {
        Round,
        Square,
        Slot,
    }
    let measure = |s: &mut Session| -> (f64, u64) {
        let vol = sound_volume(s, "P");
        let m = run(s, "inspect.measure", json!({}));
        let faces = m["bodies"][0]["faces"].as_u64().unwrap();
        (vol, faces)
    };
    let build = |top_y: f64, hole: HoleKind, blend_cmd: &str, blend_params: &serde_json::Value, hole_first: bool| -> (f64, u64) {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "A"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 18], [top_y, 18], [15, 10], [0, 10], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 30, "operation": "new", "body_name": "P"}));
        let cut_hole = |s: &mut Session| {
            let before_cut = sound_volume(s, "P");
            match hole {
                HoleKind::Round => {
                    run(
                        s,
                        "solid.cylinder",
                        json!({"base": [15, -20, 12], "axis": [0, 1, 0], "radius": 1, "height": 60, "operation": "cut", "targets": ["P"]}),
                    );
                }
                HoleKind::Square => {
                    run(
                        s,
                        "solid.box",
                        json!({"corner": [14, -20, 11], "length": 2, "width": 60, "height": 2, "operation": "cut", "targets": ["P"]}),
                    );
                }
                HoleKind::Slot => {
                    // x_dir = +X, y_dir = +Z has normal -Y, so starting at Y = 40 extrudes across Y = 40..-20.
                    run(s, "sketch.create", json!({"plane": {"origin": [0, 40, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "H"}));
                    run(s, "sketch.slot.overall", json!({"p0": [13.2, 12], "p1": [16.8, 12], "width": 1.6}));
                    run(s, "sketch.finish", json!({}));
                    run(s, "solid.extrude", json!({"sketch": "H", "distance": 60, "operation": "cut", "targets": ["P"]}));
                }
            }
            let after_cut = sound_volume(s, "P");
            assert!(after_cut < before_cut - 1.0, "hole cut must remove material: before={before_cut:.3}, after={after_cut:.3}");
        };
        if hole_first {
            cut_hole(&mut s);
            run(&mut s, blend_cmd, blend_params.clone());
        } else {
            run(&mut s, blend_cmd, blend_params.clone());
            cut_hole(&mut s);
        }
        measure(&mut s)
    };

    let fillet = |r: f64| ("solid.fillet", json!({"edges": [[28, 15, 10]], "radius": r, "body": "P"}));
    let chamfer = |d: f64| ("solid.chamfer", json!({"edges": [[28, 15, 10]], "distance": d, "body": "P"}));

    let cases: &[(&str, f64, HoleKind, (&str, serde_json::Value), Option<(f64, u64)>)] = &[
        ("14deg-over-r5", 13.0, HoleKind::Round, fillet(5.0), Some((13_064.832, 10))),
        ("14deg-over-r4", 13.0, HoleKind::Round, fillet(4.0), None),
        ("14deg-over-r3", 13.0, HoleKind::Round, fillet(3.0), None),
        ("14deg-over-square-r5", 13.0, HoleKind::Square, fillet(5.0), None),
        ("14deg-over-slot-r5", 13.0, HoleKind::Slot, fillet(5.0), None),
        ("14deg-over-chamfer4", 13.0, HoleKind::Round, chamfer(4.0), None),
        ("7deg-over-r5", 14.0, HoleKind::Round, fillet(5.0), None),
        ("27deg-over-r5", 11.0, HoleKind::Round, fillet(5.0), None),
        ("upright-r5", 15.0, HoleKind::Round, fillet(5.0), Some((12_710.528, 10))),
        ("7deg-away-r5", 16.0, HoleKind::Round, fillet(5.0), None),
        ("14deg-away-r5", 17.0, HoleKind::Round, fillet(5.0), None),
        ("27deg-away-r5", 19.0, HoleKind::Round, fillet(5.0), None),
    ];
    for (label, top_y, hole, (cmd, params), exact) in cases {
        let (got_v, got_f) = build(*top_y, *hole, cmd, params, true);
        let (want_v, want_f) = build(*top_y, *hole, cmd, params, false);
        assert!((got_v - want_v).abs() < 1e-4, "{label}: hole-first volume {got_v:.6} vs truth {want_v:.6} (diff {:+.6})", got_v - want_v);
        assert_eq!(got_f, want_f, "{label}: hole-first faces {got_f} vs truth {want_f}");
        if let Some((ev, ef)) = exact {
            assert!((got_v - ev).abs() < 2e-3, "{label}: {got_v:.6} vs {ev:.6}");
            assert_eq!(got_f, *ef, "{label}: faces {got_f} vs {ef}");
        }
    }
}

/// #41569 / #43742: a 35 mm round at the foot of a 34 mm rib (wall split at 10 mm) beside a
/// slot 25 mm away stops at the slot's near edge (6,647.72 mm³) with a whole floor, and is
/// refused cleanly (rather than carrying the floor over the slot and leaving a 7,727.87 mm³
/// ridge) when the floor is also split at 15 mm or when the rib is too short (20 mm) for the
/// round on the slot's edge.
#[test]
fn a_foot_round_beside_a_slot_with_split_wall_stops_at_the_slot_or_refuses() {
    let build = |rib_h: f64, split_floor: Option<f64>, right_first: bool| -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "A"}));
        run(&mut s, "sketch.line", json!({"points": [[-200, 0], [200, 0], [200, 90], [-200, 90]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 120, "operation": "new", "body_name": "P"}));
        let mut slots = [
            ("S0", json!([[25.0, -10], [69.0, -10], [69.0, 60], [25.0, 60]])),
            ("S1", json!([[-109.0, -10], [-65.0, -10], [-65.0, 60], [-109.0, 60]])),
        ];
        if !right_first {
            slots.reverse();
        }
        for (name, pts) in slots {
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": name}));
            run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 80, "operation": "cut", "targets": ["P"]}));
        }
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, rib_h, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[-40, 20], [0, 20], [0, 50], [-40, 50]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": rib_h + 5.0, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.split_face", json!({"faces": [[0, 5.0, 35.0]], "body": "P", "plane": {"origin": [0, 10, 0], "normal": [0, 1, 0]}}));
        if let Some(sx) = split_floor {
            run(
                &mut s,
                "solid.split_face",
                json!({"faces": [[sx * 0.5, 0.0, 35.0]], "body": "P", "plane": {"origin": [sx, 0, 0], "normal": [1, 0, 0]}}),
            );
        }
        s
    };

    let (wall, r) = (25.0_f64, 35.0_f64);
    let past = r - wall;
    let up = (r * r - past * past).sqrt();
    let disc = 0.5 * (r * r * (PI / 2.0 - (past / r).det_asin()) - past * up);
    let want = 30.0 * (wall * up - disc);

    for right_first in [true, false] {
        for rib_h in [34.0, 80.0] {
            let mut s = build(rib_h, None, right_first);
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 35.0]], "radius": r}));
            let added = volume(&mut s) - before;
            assert!((added - want).abs() < 1e-2, "rib_h={rib_h} right_first={right_first}: added={added:.4} want={want:.4}");
        }
    }

    // With the floor also split at 15 mm (as main refuses), the round must be refused cleanly
    // rather than carrying the floor over the slot and leaving a 7,727.87 mm³ ridge.
    for (label, rib_h, split_floor) in [("rib34 wall10 floor15", 34.0, Some(15.0)), ("rib20 wall10 floor15", 20.0, Some(15.0))] {
        let mut s = build(rib_h, split_floor, true);
        let before = volume(&mut s);
        let res = s.execute("solid.fillet", &json!({"edges": [[0, 0, 35.0]], "radius": r}));
        assert!(res.is_err(), "{label}: expected refusal, got added={:.4}", volume(&mut s) - before);
    }

    // #41569 review cases: a rib 80 mm high with wall split twice (4 and 16 mm) beside a slot
    // 20 mm away, rounded R30 (by hand 6,127.00 mm³). Whole floor builds exact; floor split at
    // 12 mm either builds exact or refuses cleanly (never the 7,499.58 mm³ ridge over the slot).
    for (label, split_floor) in [("rib80 wall4+16 whole floor", None), ("rib80 wall4+16 floor12", Some(12.0))] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "A"}));
        run(&mut s, "sketch.line", json!({"points": [[-200, 0], [200, 0], [200, 46], [-200, 46]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 60, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 15, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S0"}));
        run(&mut s, "sketch.line", json!({"points": [[20, -1], [50.0, -1], [50.0, 42.2], [20, 42.2]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 40, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 15, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S1"}));
        run(&mut s, "sketch.line", json!({"points": [[-54.0, -1], [-24, -1], [-24, 42.2], [-54.0, 42.2]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 40, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 80, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[-4, 2], [0, 2], [0, 42], [-4, 42]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": 80.5, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.split_face", json!({"faces": [[0, 8.0, 22.0]], "body": "P", "plane": {"origin": [0, 16.0, 0], "normal": [0, 1, 0]}}));
        run(&mut s, "solid.split_face", json!({"faces": [[0, 2.0, 22.0]], "body": "P", "plane": {"origin": [0, 4.0, 0], "normal": [0, 1, 0]}}));
        if let Some(sx) = split_floor {
            run(
                &mut s,
                "solid.split_face",
                json!({"faces": [[sx * 0.5, 0, 22.0]], "body": "P", "plane": {"origin": [sx, 0, 0], "normal": [1, 0, 0]}}),
            );
        }
        let before = volume(&mut s);
        let (w, r80) = (20.0_f64, 30.0_f64);
        let p = r80 - w;
        let u = (r80 * r80 - p * p).sqrt();
        let d = 0.5 * (r80 * r80 * (PI / 2.0 - (p / r80).det_asin()) - p * u);
        let want80 = 40.0 * (w * u - d);
        match s.execute("solid.fillet", &json!({"edges": [[0, 0, 22.0]], "radius": r80})) {
            Ok(_) => {
                let added = volume(&mut s) - before;
                assert!((added - want80).abs() < 1e-2, "{label}: added={added:.4} want={want80:.4}");
            }
            Err(_) => {
                assert!(split_floor.is_some(), "{label}: whole floor must build exact {want80:.4}");
                assert!((volume(&mut s) - before).abs() < 1e-9, "{label}: body changed on refusal");
            }
        }
    }

    // #41569 review case (whole floor, 22/103): rib 5.1726 mm long and 8 mm high, wall split at
    // 0.5749 and 1.9344 mm, slot at 2.5389 mm, round of 3.8955 mm (by hand 13.079 mm³). Must
    // either build exact or refuse cleanly (never the 16.282 mm³ ridge over the slot).
    {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "A"}));
        run(&mut s, "sketch.line", json!({"points": [[-40, 0], [40, 0], [40, 12], [-40, 12]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 12, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 3, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S0"}));
        run(&mut s, "sketch.line", json!({"points": [[2.5389, -1], [8.0, -1], [8.0, 9.0], [2.5389, 9.0]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 8, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[-2, 2], [0, 2], [0, 2.0 + 5.1726], [-2, 2.0 + 5.1726]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": 8.5, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.split_face", json!({"faces": [[0, 1.0, 4.5]], "body": "P", "plane": {"origin": [0, 1.9344, 0], "normal": [0, 1, 0]}}));
        run(&mut s, "solid.split_face", json!({"faces": [[0, 0.3, 4.5]], "body": "P", "plane": {"origin": [0, 0.5749, 0], "normal": [0, 1, 0]}}));
        let before = volume(&mut s);
        let (w, r_s) = (2.5389_f64, 3.8955_f64);
        let p = r_s - w;
        let u = (r_s * r_s - p * p).sqrt();
        let d = 0.5 * (r_s * r_s * (PI / 2.0 - (p / r_s).det_asin()) - p * u);
        let want_s = 5.1726 * (w * u - d);
        match s.execute("solid.fillet", &json!({"edges": [[0, 0, 4.5]], "radius": r_s})) {
            Ok(_) => {
                let added = volume(&mut s) - before;
                assert!((added - want_s).abs() < 1e-3, "rib8 wall0.57+1.93: added={added:.4} want={want_s:.4}");
            }
            Err(_) => {
                assert!((volume(&mut s) - before).abs() < 1e-9, "rib8 wall0.57+1.93: body changed on refusal");
            }
        }
    }

    // #41569 review case 1 (256 low-rib split-floor cases): rib 1 mm high, 4 mm long, slot 3 mm
    // away, floor split at 0.5 mm, round of 4 mm. The round rolls onto the rib's top and ends on
    // the floor at sqrt(4^2 - 3^2) = 2.646 mm < 3 mm, never reaching the slot (by hand 3.330 mm³).
    {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "A"}));
        run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0], [20, 10], [-20, 10]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 12, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 3, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S0"}));
        run(&mut s, "sketch.line", json!({"points": [[3, -1], [6, -1], [6, 6.2], [3, 6.2]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 8, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 3, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S1"}));
        run(&mut s, "sketch.line", json!({"points": [[-10, -1], [-7, -1], [-7, 6.2], [-10, 6.2]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 8, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 1, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[-4, 2], [0, 2], [0, 6], [-4, 6]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": 1.5, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.split_face", json!({"faces": [[0.25, 0, 4.0]], "body": "P", "plane": {"origin": [0.5, 0, 0], "normal": [1, 0, 0]}}));
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 4.0]], "radius": 4}));
        let added = volume(&mut s) - before;
        let (h, r_low) = (1.0_f64, 4.0_f64);
        let p = r_low - h;
        let u = (r_low * r_low - p * p).sqrt();
        let d = 0.5 * (r_low * r_low * (PI / 2.0 - (p / r_low).det_asin()) - p * u);
        let want_low = 4.0 * (h * u - d);
        assert!((added - want_low).abs() < 1e-3, "low rib split floor: added={added:.4} want={want_low:.4}");
    }

    // #41569 review case 2: rib 11 mm high and 5 mm long, wall split at 1 mm, slot 12 mm away,
    // round of 16 mm (reaches both the rib's top and the slot at once; by hand 207.479 mm³).
    // Must either build exact or refuse cleanly (never the 222.294 mm³ ridge).
    {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "A"}));
        run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0], [20, 11], [-20, 11]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 12, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 3, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S0"}));
        run(&mut s, "sketch.line", json!({"points": [[12, -1], [15, -1], [15, 8], [12, 8]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 8, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 3, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S1"}));
        run(&mut s, "sketch.line", json!({"points": [[-19, -1], [-16, -1], [-16, 8], [-19, 8]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 8, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 11, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
        run(&mut s, "sketch.line", json!({"points": [[-4, 2], [0, 2], [0, 7], [-4, 7]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "R", "distance": 11.5, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.split_face", json!({"faces": [[0, 0.5, 4.5]], "body": "P", "plane": {"origin": [0, 1, 0], "normal": [0, 1, 0]}}));
        let before = volume(&mut s);
        // Closed-form area of a ball of radius 16 resting on both (0, 11) and (12, 0):
        // chord = sqrt(11^2 + 12^2) = sqrt(265), half-angle = asin(sqrt(265) / 32),
        // area = 0.5 * 11 * 12 - (16^2 * half_angle - 0.5 * sqrt(265) * sqrt(16^2 - 265/4)) = 41.4958 mm^2 -> * 5 = 207.479 mm^3.
        let chord = (11.0_f64 * 11.0 + 12.0 * 12.0).sqrt();
        let half_angle = (chord / 32.0).det_asin();
        let seg = 256.0 * half_angle - 0.5 * chord * (256.0 - 0.25 * chord * chord).sqrt();
        let want_both = 5.0 * (0.5 * 11.0 * 12.0 - seg);
        match s.execute("solid.fillet", &json!({"edges": [[0, 0, 4.5]], "radius": 16})) {
            Ok(_) => {
                let added = volume(&mut s) - before;
                assert!((added - want_both).abs() < 1e-2, "rib11 split1 slot12 r16: added={added:.4} want={want_both:.4}");
            }
            Err(_) => {
                assert!((volume(&mut s) - before).abs() < 1e-9, "rib11 split1 slot12 r16: body changed on refusal");
            }
        }
    }
}

/// An opening in the floor beside the wall of [`step`], seen from above: it starts `near` off
/// the wall and ends `far` off it, `wide[0]` wide and from `widens` off the wall on `wide[1]` wide, its
/// outer corners rounded `round`. For each mm up its sides along the wall stand `out[0]` further out,
/// and those across from the wall `out[1]`.
struct Opening {
    near: f64,
    far: f64,
    wide: [f64; 2],
    widens: f64,
    round: f64,
    out: [f64; 2],
}

impl Opening {
    /// Its area nearer to the wall than `to`, with its sides carried on up to `z` over the floor.
    fn within(&self, to: f64, z: f64) -> f64 {
        let (aside, back) = (self.out[0] * z, self.out[1] * z);
        // (the wall beside it stays whole; no round corner gets that far here)
        let near = (self.near - back).max(0.0);
        let widens = (self.widens - back).clamp(near, self.far + back);
        let to = to.clamp(near, self.far + back);
        let sides = (self.wide[0] + 2.0 * aside) * (to.min(widens) - near) + (self.wide[1] + 2.0 * aside) * (to - widens).max(0.0);
        // what each of the two round corners by the wall leaves of its square, up to `to`
        let r = if self.round > 0.0 { self.round + aside } else { 0.0 };
        let left = (r - (to - near)).max(0.0);
        let corner =
            if r > 0.0 { r * (r - left) - 0.5 * (r * r * (0.5 * PI - (left / r).det_asin()) - left * (r * r - left * left).sqrt()) } else { 0.0 };
        sides - 2.0 * corner
    }

    /// What it leaves open of a blend at the wall's foot, `section`: the blend's height, how far off the
    /// wall it reaches there, and how fast the height goes up with the share from 0 to 1 that it is given.
    fn leaves_open(&self, section: impl Fn(f64) -> [f64; 3]) -> f64 {
        let strips = 20_000_u32;
        (0..strips)
            .map(|i| {
                let [z, reach, up] = section((f64::from(i) + 0.5) / f64::from(strips));
                self.within(reach, z) * up / f64::from(strips)
            })
            .sum()
    }
}

/// The section of a round of `r` for [`Opening::leaves_open`], by the share of the angle its arc turns
/// through: a quarter, or at a wall only `high` high, where the ball rolls on the wall's top edge, less.
fn round_section(r: f64, high: f64) -> impl Fn(f64) -> [f64; 3] {
    let turn = (1.0 - high.min(r) / r).det_acos();
    let off = r * turn.det_sin();
    move |share| {
        let (sin, cos) = (turn * share).det_sin_cos();
        [r * (1.0 - cos), off - r * sin, r * sin * turn]
    }
}

/// The section of a chamfer that takes `floor` along the floor and `wall` up the wall.
fn chamfer_section(floor: f64, wall: f64) -> impl Fn(f64) -> [f64; 3] {
    move |share| [wall * share, floor * (1.0 - share), wall]
}

/// A floor 30 deep and 10 thick with a wall 12 high and 10 thick on it, 40 long.
fn step(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
    run(s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
}

/// The part of [`step`] with the pocket `outline` cut `deep` into the floor, its walls drafted `taper` degrees. `outline`: its corners, each
/// rounded `round`.
fn stepped_over(outline: &[[f64; 2]], round: f64, deep: f64, taper: f64) -> Session {
    let mut s = Session::default();
    step(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"}));
    if round > 0.0 {
        let n = outline.len();
        let towards = |a: [f64; 2], b: [f64; 2]| {
            let (x, y) = (b[0] - a[0], b[1] - a[1]);
            let long = (x * x + y * y).sqrt();
            [round * x / long, round * y / long]
        };
        let corner = |i: usize| {
            let at = outline[i % n];
            let (back, on) = (towards(at, outline[(i + n - 1) % n]), towards(at, outline[(i + 1) % n]));
            let mid = 1.0 - 0.5_f64.sqrt();
            let point = |a: f64, b: f64| [at[0] + a * back[0] + b * on[0], at[1] + a * back[1] + b * on[1]];
            [point(1.0, 0.0), point(mid, mid), point(0.0, 1.0)]
        };
        for i in 0..n {
            let [start, through, end] = corner(i);
            run(&mut s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end}));
            run(&mut s, "sketch.line", json!({"points": [end, corner(i + 1)[0]]}));
        }
    } else {
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    }
    run(&mut s, "solid.extrude", json!({"sketch": "S", "operation": "cut", "distance": -deep, "taper": taper}));
    s
}

/// A Fillet or a Chamfer at a step's foot over an opening in the floor whose walls lean: the opening goes
/// on up through it with its walls at their lean, whatever its shape (#44952). It came out with the
/// walls carried on upright, and so with the wrong volume, without a message.
///
/// By hand: the part before the blend, plus the blend's section times 40, less what the opening leaves
/// open of it ([`Opening::leaves_open`]). The opening's walls are the faces it had, and the blend is one
/// more. Only in the pocket shallower than the blend does the near wall get as far as the step, 5.55 over
/// the floor: there it parts the chamfer, 6 high, in two. It leaves the round at 4.1 and, where that runs
/// up steeply along the step, comes into it again at 5.42: a notch with three walls of its own.
#[test]
fn a_foot_blend_over_an_opening_of_any_shape_ends_on_its_leaning_walls() {
    let lean = |taper: f64| -(taper.to_radians().det_tan());
    let bent = [[14.0, -20.0], [24.0, -20.0], [24.0, -15.0], [18.0, -15.0], [18.0, -11.0], [14.0, -11.0]];
    let square = [[14.0, -20.0], [24.0, -20.0], [24.0, -11.0], [14.0, -11.0]];
    let under = [[14.0, -14.0], [24.0, -14.0], [24.0, -11.0], [14.0, -11.0]];
    let narrow = [[8.31, -20.36], [14.14, -20.36], [14.14, -11.18], [8.31, -11.18]];
    let shape =
        |near: f64, far: f64, wide: [f64; 2], widens: f64, round: f64, taper: f64| Opening { near, far, wide, widens, round, out: [lean(taper); 2] };
    let mut parts: Vec<(&str, Session, Opening, f64, &[(bool, u64)])> = Vec::new();
    // the slot of the issue, wholly under a fillet: only its sides along the wall lean
    let mut slot = Session::default();
    step(&mut slot);
    run(&mut slot, "sketch.create", json!({"plane": {"origin": [0, -11, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut slot, "sketch.line", json!({"points": [[16, 6], [22, 6], [23, 10], [15, 10]], "closed": true}));
    run(&mut slot, "solid.extrude", json!({"sketch": "S", "distance": 2, "operation": "cut"}));
    parts.push((
        "a slot under the blend",
        slot,
        Opening { near: 1.0, far: 3.0, wide: [8.0; 2], widens: 1.0, round: 0.0, out: [0.25, 0.0] },
        5.0,
        &[(false, 1)],
    ));
    parts.push(("a pocket under the blend", stepped_over(&under, 0.0, 4.0, -10.0), shape(1.0, 4.0, [10.0; 2], 1.0, 0.0, -10.0), 5.0, &[(false, 1)]));
    for (what, deep, taper) in [("a bent pocket", 2.0, -10.0), ("a deep bent pocket", 6.0, -10.0), ("a bent pocket, its walls leaning in", 6.0, 5.0)]
    {
        parts.push((what, stepped_over(&bent, 0.0, deep, taper), shape(1.0, 10.0, [4.0, 10.0], 5.0, 0.0, taper), 5.0, &[(false, 1), (true, 1)]));
    }
    for (what, deep, taper) in [("round corners", 3.0, -10.0), ("round corners, the walls leaning in", 6.0, 8.0)] {
        parts.push((what, stepped_over(&square, 1.5, deep, taper), shape(1.0, 10.0, [10.0; 2], 1.0, 1.5, taper), 5.0, &[(false, 1), (true, 1)]));
    }
    parts.push((
        "a pocket shallower than the blend",
        stepped_over(&narrow, 0.0, 4.83, -12.0),
        shape(1.18, 10.36, [5.83; 2], 1.18, 0.0, -12.0),
        6.0,
        &[(false, 4), (true, 2)],
    ));
    let faces = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["faces"].as_u64().unwrap();
    let mut wrong = Vec::new();
    for (what, mut s, opening, size, chamfers) in parts {
        let (before, had) = (volume(&mut s), faces(&mut s));
        for &(chamfer, new) in chamfers {
            let (command, blend, section) = if chamfer {
                ("solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": size}), 0.5 * size * size)
            } else {
                ("solid.fillet", json!({"edges": [[3, -10, 10]], "radius": size}), size * size * (1.0 - PI / 4.0))
            };
            run(&mut s, command, blend);
            let want = before + 40.0 * section
                - if chamfer { opening.leaves_open(chamfer_section(size, size)) } else { opening.leaves_open(round_section(size, size)) };
            let (got, now) = (volume(&mut s), faces(&mut s));
            if (got - want).abs() > 1e-5 || now != had + new {
                wrong.push(format!("{what}, {command}: {got} mm³ against {want}, {now} faces from {had}"));
            }
            run(&mut s, "edit.undo", json!({}));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same at a wall 4 high, lower than the round of 5: it rolls on the wall's top edge. And a chamfer
/// that takes 3 along the floor and 6 up the wall, by its two distances and by its angle: the opening goes
/// on up through all of it, twice as high as the distance along the floor.
///
/// By hand as above. The round's section there is the area under its arc from the wall to where it
/// touches the floor.
#[test]
fn a_foot_blend_of_another_height_over_a_bent_pocket_ends_on_its_leaning_walls() {
    let bent = [[14.0, -20.0], [24.0, -20.0], [24.0, -15.0], [18.0, -15.0], [18.0, -11.0], [14.0, -11.0]];
    let lean = 10.0_f64.to_radians().det_tan();
    let pocket = Opening { near: 1.0, far: 10.0, wide: [4.0, 10.0], widens: 5.0, round: 0.0, out: [lean; 2] };
    let under = |section: &dyn Fn(f64) -> [f64; 3]| -> f64 {
        let strips = 20_000_u32;
        (0..strips)
            .map(|i| {
                let [_, reach, up] = section((f64::from(i) + 0.5) / f64::from(strips));
                reach * up / f64::from(strips)
            })
            .sum()
    };
    let tall = || stepped_over(&bent, 0.0, 2.0, -10.0);
    let mut cut_down = tall();
    run(&mut cut_down, "solid.box", json!({"corner": [-1, -11, 14], "length": 42, "width": 12, "height": 20, "operation": "cut"}));
    let low = round_section(5.0, 4.0);
    let steep = chamfer_section(3.0, 6.0);
    let by_angle = json!({"edges": [[3, -10, 10]], "distance": 3, "angle": format!("{} deg", 2.0_f64.det_atan().to_degrees())});
    let by_two = json!({"edges": [[3, -10, 10]], "distance": 3, "distance2": 6});
    let parts: [(&str, Session, &str, serde_json::Value, &dyn Fn(f64) -> [f64; 3]); 3] = [
        ("a low wall", cut_down, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 5}), &low),
        ("an angle", tall(), "solid.chamfer", by_angle, &steep),
        ("two distances", tall(), "solid.chamfer", by_two, &steep),
    ];
    for (what, mut s, command, blend, section) in parts {
        let before = volume(&mut s);
        run(&mut s, command, blend);
        let want = before + 40.0 * under(section) - pocket.leaves_open(section);
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-5, "{what}: {got} against {want}");
    }
}

/// A bent pocket whose walls lean in, so that its arm of 4 mm would run out 14.2 over the floor, under a
/// fillet of 5: the walls go on up through it, and as far up in a part that is turned 45 degrees in
/// space, whose fillet fills a box that reaches higher over the floor than that.
#[test]
fn a_foot_fillet_over_a_narrowing_pocket_is_the_same_in_a_turned_part() {
    let bent = [[14.0, -20.0], [24.0, -20.0], [24.0, -15.0], [18.0, -15.0], [18.0, -11.0], [14.0, -11.0]];
    let lean = -(8.0_f64.to_radians().det_tan());
    let pocket = Opening { near: 1.0, far: 10.0, wide: [4.0, 10.0], widens: 5.0, round: 0.0, out: [lean; 2] };
    let half = 0.5_f64.sqrt();
    for (turned, foot) in [(false, [3.0, -10.0, 10.0]), (true, [13.0 * half, -10.0, 7.0 * half])] {
        let mut s = stepped_over(&bent, 0.0, 6.0, 8.0);
        let before = volume(&mut s);
        if turned {
            run(&mut s, "solid.move", json!({"bodies": ["P"], "axis": [0, 1, 0], "origin": [0, 0, 0], "angle": "45 deg"}));
        }
        run(&mut s, "solid.fillet", json!({"edges": [foot], "radius": 5}));
        let want = before + 1000.0 * (1.0 - PI / 4.0) - pocket.leaves_open(round_section(5.0, 5.0));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-5, "turned {turned}: {got} against {want}");
    }
}

/// Over a pocket with straight walls and a chamfer round its mouth the blend stays open straight up
/// from the mouth, as over a countersink (#40756): it is the chamfer that leans there, not the walls.
#[test]
fn a_foot_blend_over_a_pocket_with_a_chamfered_mouth_is_open_straight_over_it() {
    let bent = [[15.0, -19.0], [23.0, -19.0], [23.0, -16.0], [17.0, -16.0], [17.0, -12.0], [15.0, -12.0]];
    let mut s = stepped_over(&bent, 0.0, 6.0, 0.0);
    run(
        &mut s,
        "solid.chamfer",
        json!({"edges": [[19, -19, 10], [23, -17, 10], [20, -16, 10], [17, -14, 10], [16, -12, 10], [15, -14, 10]], "distance": 1}),
    );
    let before = volume(&mut s);
    let mouth = Opening { near: 1.0, far: 10.0, wide: [4.0, 10.0], widens: 5.0, round: 0.0, out: [0.0; 2] };
    run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 5}));
    let want = before + 1000.0 * (1.0 - PI / 4.0) - mouth.leaves_open(round_section(5.0, 5.0));
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-5, "{got} against {want}");
}

/// The steps of a plate 20 x 24 x 3 under z 0 with a rib along x on it, 4 thick (y 10 to 14) and
/// `height` high.
fn rib(height: f64) -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("solid.box", json!({"corner": [0, 0, -3], "length": 20, "width": 24, "height": 3, "operation": "new", "body_name": "B"})),
        ("solid.box", json!({"corner": [0, 10, 0], "length": 20, "width": 4, "height": height, "operation": "join", "targets": ["B"]})),
    ]
}

/// A hole of radius `r` along y, its axis at `x` and `z`, from `from` on for `length`.
fn across_the_rib([x, z, r]: [f64; 3], from: f64, length: f64) -> (&'static str, serde_json::Value) {
    ("solid.cylinder", json!({"radius": r, "height": length, "base": [x, from, z], "axis": [0, 1, 0], "operation": "cut", "targets": ["B"]}))
}

/// What a hole of radius `q`, its axis `z` up a wall `height` high, takes out of a round of radius `r`
/// at the wall's foot: the round stands `c - sqrt(r^2 - (r - z)^2)` before the wall, `c` the distance
/// of its axis (`r`, or for a lower wall what takes it through the wall's top edge). Summed over the
/// hole's strips at even angles.
fn column_in_a_foot_round([z, q]: [f64; 2], r: f64, height: f64) -> f64 {
    let before = |z: f64| (r * r - (r - z) * (r - z)).sqrt();
    let c = before(height.min(r));
    let strips = 20_000_u32;
    let step = PI / f64::from(strips);
    (0..strips)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            (c - before(z - q * a.det_cos())) * 2.0 * (q * a.det_sin()).det_powi(2) * step
        })
        .sum()
}

/// Both sides of a rib rounded in one Fillet, with holes through the rib that both rounds cover: each
/// hole stays open through both. The part is the rib rounded without them, less each hole through the
/// rib and its column through the two rounds. The fillet used to fill such a hole from side to side,
/// with no message.
#[test]
fn a_hole_through_a_rib_stays_open_with_both_sides_rounded_in_one_fillet() {
    for (height, r, holes) in [
        (9.0, 4.0, vec![[10.0, 1.5, 0.5]]),
        (9.0, 4.0, vec![[10.0, 3.0, 0.9]]),
        (9.0, 4.0, vec![[5.0, 1.5, 0.5], [12.0, 2.0, 1.0]]),
        // the rib lower than the rounds
        (3.0, 4.0, vec![[10.0, 1.5, 0.5]]),
    ] {
        let round = ("solid.fillet", json!({"edges": [[3, 10, 0], [3, 14, 0]], "radius": r}));
        let drilled: Vec<_> = holes.iter().map(|&hole| across_the_rib(hole, 5.0, 14.0)).collect();
        let bare = rib(height);
        let whole = built(&[&bare[..], std::slice::from_ref(&round)].concat()).unwrap();
        let taken: f64 = holes.iter().map(|&[_, z, q]| PI * q * q * 4.0 + 2.0 * column_in_a_foot_round([z, q], r, height)).sum();
        let made = built(&[&bare[..], &drilled, &[round]].concat()).unwrap();
        assert!((made - (whole - taken)).abs() < 1e-4, "{height} {r} {holes:?}: {made} against {}", whole - taken);
    }
}

/// `fillet-both-sides-filled-a-through-hole-0.74.0.sc`, saved by SolidCraft 0.74.0 (`solidcraft-cli run
/// --save`): the first part of the test above, whose one Fillet filled the hole. Opened, it is shown as
/// saved and said to come out differently, and Undo shows the hole.
#[test]
fn a_through_hole_0_74_0_filled_with_two_rounds_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-both-sides-filled-a-through-hole-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let filled = 20.0 * 24.0 * 3.0 + 20.0 * 4.0 * 9.0 + 2.0 * 20.0 * (1.0 - PI / 4.0) * 16.0;
    assert!((volume(&mut s) - filled).abs() < 1e-3, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let open = filled - PI * 0.25 * 4.0 - 2.0 * column_in_a_foot_round([1.5, 0.5], 4.0, 9.0);
    assert!((volume(&mut s) - open).abs() < 1e-3, "{} against {open}", volume(&mut s));
}
