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

/// A part of #38739: a block 30 x 20 x 10 with a step on it, `wall` from the front and `high`, and a
/// blind hole of `radius` in the step's wall, its axis `up` above the floor and its floor at `depth`
/// from the front. Both long edges of the step are to be rounded by `round`.
struct HoleInTheWall {
    wall: f64,
    high: f64,
    radius: f64,
    up: f64,
    depth: f64,
    round: f64,
    /// The part with the rounds made first and the hole cut after them: the section times its
    /// length, less the hole's column from the rounds to its floor, integrated over its height.
    right: f64,
    /// The design 0.70.0 saved, and what it holds.
    saved: (&'static str, f64),
}

/// The two parts of #38739. In the first, 0.70.0 left a flat ledge 0.54 wide between the rounds, 2
/// above the floor, where the top round begins; in the second it closed the hole, which comes out
/// in the top round.
const HOLES_IN_THE_WALL: [HoleInTheWall; 2] = [
    HoleInTheWall {
        wall: 8.0,
        high: 6.0,
        radius: 0.5,
        up: 1.0,
        depth: 13.0,
        round: 4.0,
        right: 8132.324,
        saved: ("fillet-low-step-hole-ledge-0.70.0.sc", 8144.5742),
    },
    HoleInTheWall {
        wall: 9.89,
        high: 4.6,
        radius: 0.22,
        up: 1.75,
        depth: 14.49,
        round: 4.28,
        right: 7327.499,
        saved: ("fillet-low-step-hole-closed-0.70.0.sc", 7328.1768),
    },
];

impl HoleInTheWall {
    fn step(&self) -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "P"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, self.wall, 10], "length": 30, "width": 20.0 - self.wall, "height": self.high, "operation": "join", "targets": ["P"]}),
        );
        s
    }

    fn drill(&self, s: &mut Session) {
        run(
            s,
            "solid.cylinder",
            json!({"radius": self.radius, "height": self.depth, "base": [15, 0, 10.0 + self.up], "axis": [0, 1, 0], "operation": "cut", "targets": ["P"]}),
        );
    }

    fn foot(&self) -> [f64; 3] {
        [5.0, self.wall, 10.0]
    }

    fn top(&self) -> [f64; 3] {
        [5.0, self.wall, 10.0 + self.high]
    }

    /// The step with its hole and no fillet.
    fn drilled(&self) -> f64 {
        30.0 * (200.0 + (20.0 - self.wall) * self.high) - PI * self.radius * self.radius * (self.depth - self.wall)
    }
}

/// #38739: the round at the foot rolls on over the top one, and the hole's mouth is under it.
/// Neither a ledge between the two rounds nor a closed hole is the part asked for: the fillet is
/// refused, both edges at once or one after the other, and the part stays as it was. The other way
/// round, the hole cut after the rounds, builds.
#[test]
fn a_low_step_s_rounds_over_a_hole_in_its_wall_are_refused() {
    for part in &HOLES_IN_THE_WALL {
        let name = part.saved.0;
        let mut s = part.step();
        part.drill(&mut s);
        assert!((volume(&mut s) - part.drilled()).abs() < 1e-4, "{name}: {}", volume(&mut s));
        let made = s.execute("solid.fillet", &json!({"edges": [part.foot(), part.top()], "radius": part.round}));
        assert!(made.is_err(), "{name}: built with {} mm³", volume(&mut s));
        assert!((volume(&mut s) - part.drilled()).abs() < 1e-4, "{name}: the part is as it was: {}", volume(&mut s));

        run(&mut s, "solid.fillet", json!({"edges": [part.top()], "radius": part.round}));
        let rounded = volume(&mut s);
        let made = s.execute("solid.fillet", &json!({"edges": [part.foot()], "radius": part.round})).map_err(|e| e.to_string());
        let said = made.expect_err(name);
        assert!(said.contains("remove the hole") && said.contains("make the hole after the round"), "{name}: {said}");
        assert!((volume(&mut s) - rounded).abs() < 1e-9, "{name}: the part is as it was: {}", volume(&mut s));

        let mut s = part.step();
        run(&mut s, "solid.fillet", json!({"edges": [part.foot(), part.top()], "radius": part.round}));
        part.drill(&mut s);
        assert!((volume(&mut s) - part.right).abs() < 1e-3, "{name}, drilled last: {}", volume(&mut s));
    }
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
/// kernel. A chord of 5.65685 mm on the issue's step is its ball of 4 mm, and is refused as that is.
#[test]
fn a_low_step_s_chord_round_counts_as_its_ball_does() {
    let step = |size: [f64; 3], wall: f64, height: f64, top: f64, hole: &Value| {
        let mut s = Session::default();
        let [length, width, base] = size;
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 0, 0], "length": length, "width": width, "height": base, "operation": "new", "body_name": "P"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, wall, base], "length": length, "width": width - wall, "height": height, "operation": "join", "targets": ["P"]}),
        );
        run(&mut s, "solid.cylinder", hole.clone());
        run(&mut s, "solid.fillet", json!({"edges": [[3, wall, base + height]], "radius": top}));
        s
    };
    let hole = json!({"radius": 1.2, "height": 60, "base": [25, -5, 11.5], "axis": [0, 1, 0], "operation": "cut", "targets": ["P"]});
    let mut s = step([40.0, 30.0, 10.0], 12.0, 8.0, 5.0, &hole);
    run(&mut s, "solid.fillet", json!({"edges": [[3, 12, 10]], "type": "chord", "radius": 4.10118}));
    assert!((volume(&mut s) - 17534.072894).abs() < 1e-3, "{}", volume(&mut s));

    let hole = json!({"radius": 0.5, "height": 7, "base": [15, 6, 11], "axis": [0, 1, 0], "operation": "cut", "targets": ["P"]});
    let mut s = step([30.0, 20.0, 10.0], 8.0, 6.0, 4.0, &hole);
    let before = volume(&mut s);
    assert!(s.execute("solid.fillet", &json!({"edges": [[3, 8, 10]], "type": "chord", "radius": 5.65685})).is_err());
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part stays as it was");
}

/// The same on its side: a tread 5.36 wide before a wall, its front edge rounded by 4.55, and a blind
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
    let made = s.execute("solid.fillet", &foot);
    assert!(made.is_err(), "built with {} mm³", volume(&mut s));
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

/// The two parts saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`), with the ledge and with
/// the closed hole. Opened, each is shown as saved. The rebuild says it came out differently and
/// keeps the saved one. Undo shows the rebuild: the fillet refused, and the part as it was before
/// it.
#[test]
fn low_steps_0_70_0_rounded_over_a_hole_say_so_when_opened() {
    for part in &HOLES_IN_THE_WALL {
        let (name, saved) = part.saved;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!((volume(&mut s) - saved).abs() < 1e-3, "{name} as saved: {}", volume(&mut s));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{name}: {said}");
        assert!((volume(&mut s) - saved).abs() < 1e-3, "{name} kept: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
        let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert_eq!(errors.len(), 1, "{name}: the fillet is refused: {errors:?}");
        assert!((volume(&mut s) - part.drilled()).abs() < 1e-4, "{name}: {}", volume(&mut s));
    }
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
