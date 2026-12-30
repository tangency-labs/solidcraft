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

/// What a chamfer of `d` along a wall's foot, 40 long, adds over a tube whose bore stays open: the wall leans
/// over the floor, 3 up for each 1 out, and the tube, of radius 0.5 with a bore of 0.25, stands 0.2 above
/// the floor, its axis 1 from the foot. The chamfer's wedge less the bore's column through it and the ring
/// that was there.
fn chamfer_over_a_tube(d: f64) -> f64 {
    let slope = 3.0 / 10.0_f64.sqrt();
    let strips = 20_000_u32;
    // what the chamfer's wedge holds above `floor` within `r` of the tube's axis, in strips across it
    let column = |r: f64, floor: f64| -> f64 {
        (0..strips)
            .map(|i| {
                let across = r * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
                let y = 1.0 - across;
                let top = (3.0 * y).min((d - y) * d * slope / (d - d / 10.0_f64.sqrt()));
                2.0 * (r * r - across * across).sqrt() * (top - floor).max(0.0) * 2.0 * r / f64::from(strips)
            })
            .sum()
    };
    let own = (column(0.5, 0.0) - column(0.25, 0.0)) - (column(0.5, 0.2) - column(0.25, 0.2));
    0.5 * d * d * slope * 40.0 - column(0.25, 0.0) - own
}

/// A block under a wall that leans over its floor, 3 up for each 1 out, and a tube of radius 0.5 standing 0.2
/// above the floor, 1 from the wall's foot, with a bore of radius 0.25 through the part. A chamfer along
/// the foot covers the tube's ring and leaves the bore open (behaviour decision 170), or it is refused.
/// Built with the floor carried on under it, which closes the bore's mouth, it left the ring out and
/// came out short with nothing said: 168.866 mm³ for 170.127 at 3.
#[test]
fn a_chamfer_over_a_tube_is_never_built_short() {
    for d in [3.0, 4.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[-20, -5], [15, -5], [15, 12], [-4, 12], [0, 0], [-20, 0]], "closed": true}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
        run(&mut s, "solid.cylinder", json!({"base": [20, -1, -1], "axis": [0, 0, 1], "radius": 0.5, "height": 1.2, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [20, -1, -5], "axis": [0, 0, 1], "radius": 0.25, "height": 30, "operation": "cut"}));
        let before = volume(&mut s);
        let want = chamfer_over_a_tube(d);
        match s.execute("solid.chamfer", &json!({"edges": [[5, 0, 0]], "distance": d})) {
            Ok(_) => assert!((volume(&mut s) - before - want).abs() < 1e-4, "{d}: {} for {want}", volume(&mut s) - before),
            Err(_) => assert!((volume(&mut s) - before).abs() < 1e-9, "{d}: the part is as it was"),
        }
    }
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
/// rebuild says it came out differently and keeps the saved one. Undo shows the rebuild.
///
/// Test change: the rebuilt chamfer was refused, and is built since scx c1155d612a (PF8899): it covers
/// the tube's ring and leaves the bore open (behaviour decision 170), by [`chamfer_over_a_tube`].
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
    assert!(errors.is_empty(), "the chamfer is built: {errors:?}");
    let (rebuilt, want) = (volume(&mut s), before + chamfer_over_a_tube(3.0));
    assert!((rebuilt - want).abs() < 1e-4, "{rebuilt} against {want}");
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

/// The volume of a block 30 x 20 x 10 with a step on it, 30 long, `h` high and `w` back from the block's front, both
/// long edges of the step's wall rounded by `r`, `r` being more than `w`: the floor is too narrow for the foot's ball
/// to touch, so it rests on the floor's front edge and touches the wall's plane, its centre `w - r` along and
/// `sqrt(r² - (w - r)²)` up. The top's ball touches the step's top and the wall; where that would lie lower on the wall
/// than the foot's, it touches the foot's ball instead, 2 `r` from its centre, and the rounds meet halfway between them.
fn low_step_with_its_foot_at_rest(w: f64, h: f64, r: f64) -> f64 {
    let square = |x: f64| x * x;
    let (foot, up) = (w - r, (square(r) - square(w - r)).sqrt());
    let meet = up > h - r;
    let top = if meet { foot + (square(2.0 * r) - square(h - r - up)).sqrt() } else { w + r };
    let (foot_ends, top_starts) = if meet { ((up + h - r) / 2.0, (up + h - r) / 2.0) } else { (up, h - r) };
    // the section over the floor in strips up the wall: where its front is, from the block's front
    let strips = 200_000_u32;
    let section: f64 = (0..strips)
        .map(|i| {
            let z = h * (f64::from(i) + 0.5) / f64::from(strips);
            let front = if z < foot_ends {
                foot + (square(r) - square(z - up)).sqrt()
            } else if z < top_starts {
                w
            } else {
                top - (square(r) - square(z - (h - r))).sqrt()
            };
            (20.0 - front) * h / f64::from(strips)
        })
        .sum();
    30.0 * (200.0 + section)
}

/// A low step whose wall is `h` high and stands `w` back from the block's front, both its long edges rounded by `r` at
/// once: the rounds meet on the wall, and the foot's is wider than its floor. It rests on the floor's front edge, as it
/// does alone, the top's round moves to meet it, and the fillet says so.
///
/// Test change (behaviour decision 267, scx D165 and PF10632): main builds the foot's round past the block's front,
/// which cuts it off: 10111.3153 and 9425.8233 mm³ for 10073.1105 and 9452.9901.
#[test]
fn both_edges_of_a_low_step_are_rounded_where_the_rounds_meet() {
    for (w, h, r) in [(1.742_f64, 7.558_f64, 4.355_f64), (2.409, 6.598, 4.818)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [0, w, 10], "length": 30, "width": 20.0 - w, "height": h, "operation": "join", "targets": ["A"]}));
        let made = run(&mut s, "solid.fillet", json!({"edges": [[5, w, 10], [5, w, 10.0 + h]], "radius": r}));
        let said = made["warning"].as_str().unwrap_or_default();
        assert!(said.contains(&format!("is {w} mm wide")) && said.contains("so that round kept its place"), "{w}: {made}");
        let (built, expected) = (volume(&mut s), low_step_with_its_foot_at_rest(w, h, r));
        assert!((built - expected).abs() < 1e-3, "{built} against {expected}");
    }
}

/// `low-step-rounds-0.77.0.sc`, saved by SolidCraft 0.77.0, and `low-step-rounds-0.77.0-scx-0.4.0.sc`, saved by a build
/// on scx 0.4.0 (both `solidcraft-cli run --save`): the two steps above, First and Second (50 further along x), with
/// the foot's round cut off at the block's front. The bodies stay as saved and the design says they came out
/// differently; Undo shows the rebuild, whose fillets say what they did (behaviour decision 267). The second has a
/// Third, 100 along, like First but 9 high, so that its rounds don't meet: scx 0.4.0 cut its foot's round off too. Its
/// fillet is built as SolidCraft 0.77.0 builds it now and has nothing to say, so only the opening tells of the change.
#[test]
fn low_steps_saved_with_the_foot_s_round_cut_off_are_kept_and_said() {
    let steps = [
        ("First", 1.742, 7.558, 4.355, 10_111.315_336),
        ("Second", 2.409, 6.598, 4.818, 9_425.823_258),
        ("Third", 1.742, 9.0, 4.355, 10_907.896_802),
    ];
    for (file, steps) in [("low-step-rounds-0.77.0.sc", &steps[..2]), ("low-step-rounds-0.77.0-scx-0.4.0.sc", &steps[..])] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let of = |s: &mut Session, body: &str| run(s, "inspect.measure", json!({"bodies": [body]}))["total"]["volume_mm3"].as_f64().unwrap();
        let said = s.settle_recheck(true).join(" ");
        for &(body, _, _, _, saved) in steps {
            assert!(said.contains(&format!("{body} came out differently")), "{file}: {said}");
            assert!((of(&mut s, body) - saved).abs() < 1e-5, "{file}: {body} is kept as saved");
        }
        run(&mut s, "edit.undo", json!({}));
        for &(body, w, h, r, _) in steps {
            let (built, expected) = (of(&mut s, body), low_step_with_its_foot_at_rest(w, h, r));
            assert!((built - expected).abs() < 1e-3, "{file}: {body} {built} against {expected}");
            let name = format!("{body} Rounds");
            let warning = s.model.results.iter().find(|r| r.name == name).and_then(|r| r.warning.clone()).unwrap_or_default();
            assert_eq!(warning.contains("so that round kept its place"), body != "Third", "{file}: {name}: {warning}");
        }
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
/// for (the section less the hole's column).
///
/// Test change (PF11545): main refuses the fillet. scx builds the part asked for, with the hole open.
#[test]
fn a_low_step_s_rounds_over_a_hole_are_refused_not_cut_short() {
    let mut s = low_step(Some(8.728));
    let before = drilled_low_step();
    assert!((volume(&mut s) - before).abs() < 1e-5);
    run(&mut s, "solid.fillet", json!({"edges": [[5, 8.114, 10], [5, 8.114, 17.728]], "radius": 7.307}));
    let right = rolled_low_step([20.0, 8.114, 7.728], [17.0, 8.728, 0.17], 7.307);
    assert!((volume(&mut s) - right).abs() < 1e-4, "{} against {right}", volume(&mut s));
}

/// The volume of a block 30 long and `width` wide from z = -10 up to `height` over its underside at
/// each `y`, less the column of a hole through it all at `y` of `radius`. The strips are a multiple of three,
/// so that a wall a third of the width in stands on the border of two: inside one it was 0.0032 mm³ off.
fn drilled_section(width: f64, height: impl Fn(f64) -> f64, [y, radius]: [f64; 2]) -> f64 {
    let strips = 300_000_u32;
    let part = |i: u32| (f64::from(i) + 0.5) / f64::from(strips);
    let section: f64 = (0..strips).map(|i| height(width * part(i)) * width / f64::from(strips)).sum();
    let column: f64 = (0..strips)
        .map(|i| {
            let across = radius * (2.0 * part(i) - 1.0);
            height(y + across) * 2.0 * (radius * radius - across * across).sqrt() * 2.0 * radius / f64::from(strips)
        })
        .sum();
    30.0 * section - column
}

/// The volume of [`step_with_hole`] with both long edges of its step rounded by `r`, more than half
/// its height, by hand: the section times the length, less the hole's column. The two circles'
/// centres are 2 r apart and they touch halfway.
fn rolled_low_step([width, wall, high]: [f64; 3], [_, y, radius]: [f64; 3], r: f64) -> f64 {
    let top_y = wall + r;
    let foot_y = top_y - (4.0 * r * r - (2.0 * r - high) * (2.0 * r - high)).sqrt();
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
    drilled_section(width, height, [y, radius])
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
/// 6.545 mm³ too little.
///
/// Test change (PF11545): main refuses these fillets. scx builds the part asked for, with both edges
/// picked at once and with the top one rounded before.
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
        let right = rolled_low_step(step, hole, r);
        run(&mut s, "solid.fillet", json!({"edges": [foot, top], "radius": r}));
        assert!((volume(&mut s) - right).abs() < 1e-4, "{step:?}, {hole:?}: {} against {right}", volume(&mut s));

        let mut s = step_with_hole(step, hole);
        for edge in [top, foot] {
            run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": r}));
        }
        assert!((volume(&mut s) - right).abs() < 1e-4, "{step:?}, {hole:?}, the top first: {} against {right}", volume(&mut s));
    }
}

/// Two low steps whose hole's mouth reaches over the line where the rounds touch, and the first part of
/// the test above with its hole 0.8 from the wall instead of 0.848: the rounds are built whole, with
/// both edges picked at once and with the top one rounded before, by hand ([`rolled_low_step`]).
#[test]
fn a_low_step_s_rounds_past_a_hole_are_whole() {
    for (step, hole, r) in [
        ([13.958055, 7.800868, 2.912008], [18.147398, 8.152621612, 0.073098], 2.672721_f64),
        ([9.25858, 5.237359, 2.461561], [14.922623, 5.381040663, 0.041934], 1.870414),
        ([20.0, 8.114, 7.728], [17.0, 9.514, 0.6], 7.307),
    ] {
        let [_, wall, high] = step;
        let expected = rolled_low_step(step, hole, r);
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

/// The same with the floor for the wall: a step cut out of a block, its floor 5 deep and rounded by 3
/// at the front, so that a round of 4 at the wall's foot rolls on over that round. A hole comes up
/// through the front round, and the foot's round was kept only as far as the flat floor, 15.4 mm³ too
/// much of it, with no message.
///
/// By hand: the round's ball touches the wall at y = 5 and the front round, whose circle is 3 about
/// (3, -3): its centre is at y = 1, 7 from (3, -3), and they touch 3 of those 7 along, at y = 15 / 7.
///
/// Test change (PF11546): main refuses the round. scx builds the part asked for, with the hole open.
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
    run(&mut s, "solid.fillet", json!({"edges": [[15, 5, 0]], "radius": 4}));
    let centre = 45.0_f64.sqrt() - 3.0;
    let height = |y: f64| {
        10.0 + if y < 15.0 / 7.0 {
            (9.0 - (3.0 - y) * (3.0 - y)).sqrt() - 3.0
        } else if y < 5.0 {
            centre - (16.0 - (y - 1.0) * (y - 1.0)).sqrt()
        } else {
            8.0
        }
    };
    let right = drilled_section(15.0, height, [2.0, 0.3]);
    assert!((volume(&mut s) - right).abs() < 1e-4, "{} against {right}", volume(&mut s));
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

/// The section a chamfer of distance `d` adds there: `d` out over the floor, to (-d, 0), and `d` along
/// the wall, 5 of it flat and the rest round the top round, to (3 - 3 cos u, 5 + 3 sin u) with
/// u = (d - 5) / 3, both from the wall's foot. The polygon from the first over (3, 0) and the axis
/// (3, 5) to the second, less the top round's sector and the 3 x 5 under its axis.
fn rolled_chamfer_section(d: f64) -> f64 {
    let u = (d - 5.0) / 3.0;
    let (x, z) = (3.0 - 3.0 * u.det_cos(), 5.0 + 3.0 * u.det_sin());
    let polygon = (15.0 + 3.0 * z - 5.0 * x + z * d) / 2.0;
    polygon - 9.0 * u / 2.0 - 15.0
}

/// The radius of the ball whose feet lie `chord` apart there, found by halving: a chord round that wide is
/// its round.
fn rolled_chord_radius(chord: f64) -> f64 {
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
    low
}

/// The section a chord round `chord` wide adds there.
fn rolled_chord_section(chord: f64) -> f64 {
    rolled_round_section(rolled_chord_radius(chord))
}

/// The section curve of a curvature round of radius `r` there, as points (out from the wall, up from the
/// floor) from the floor to the top round. By its definition it runs between the feet `F` of the ball of that
/// radius: `(1-t)^3 (F_0 + e_0 V_0 + e_0^2 K_0) + t^3 (F_1 + e_1 V_1 + e_1^2 K_1)` over `(1-t)^3 + t^3`, with
/// `e_0 = -t / (1 - w + w t)` and `e_1 = (t - 1) / (1 - w t)`. `V` is how a foot moves as the radius grows, by
/// `r` of it, and `K` the bend of the face under it: none on the floor, `V^2 / 6` towards the axis of the top
/// round of 3. `w` is the weight at which the curve between two planes at the feet's angle has the
/// area under the ball's arc (`curvature_added_area` in solidcore-ops' `tests/tangent_rollover.rs`).
fn rolled_curvature_curve(r: f64) -> Vec<[f64; 2]> {
    let curve = |f: [[f64; 2]; 2], v: [[f64; 2]; 2], k: [[f64; 2]; 2], w: f64, n: u32| -> Vec<[f64; 2]> {
        let at = |i: u32| {
            let t = f64::from(i) / f64::from(n);
            let (p, q) = ((1.0 - t) * (1.0 - t) * (1.0 - t), t * t * t);
            let e = [-t / (1.0 - w + w * t), (t - 1.0) / (1.0 - w * t)];
            let end = |i: usize, j: usize| f[i][j] + e[i] * v[i][j] + e[i] * e[i] * k[i][j];
            [0, 1].map(|j| (p * end(0, j) + q * end(1, j)) / (p + q))
        };
        (0..=n).map(at).collect()
    };
    let feet = |r: f64| {
        let (c, u) = rolled_ball(r);
        [[c, 0.0], [3.0 * u.det_cos() - 3.0, 5.0 + 3.0 * u.det_sin()]]
    };
    let (f, more, less) = (feet(r), feet(r * 1.0001), feet(r * 0.9999));
    let v = [0, 1].map(|i| [0, 1].map(|j| (more[i][j] - less[i][j]) / 2e-4));
    let bend = (v[1][0] * v[1][0] + v[1][1] * v[1][1]) / 18.0;
    let k = [[0.0, 0.0], [(-3.0 - f[1][0]) * bend, (5.0 - f[1][1]) * bend]];
    // the weight, between two planes whose feet the ball's centre sees at the same angle
    let (_, up) = rolled_ball(r);
    let half = (PI / 2.0 - up) / 2.0;
    let (sin, cos) = (half.det_sin(), half.det_cos());
    let radius = cos / sin;
    let (under_arc, planes) = (radius - half * radius * radius, [[-cos, sin], [cos, sin]]);
    let under = |w: f64| {
        let points = curve(planes, planes, [[0.0; 2]; 2], w, 2000);
        points.windows(2).map(|p| p[0][0] * p[1][1] - p[1][0] * p[0][1]).sum::<f64>().abs() / 2.0
    };
    let (mut low, mut high) = (-3.0, 0.999);
    for _ in 0..60 {
        let w = 0.5 * (low + high);
        if under(w) > under_arc {
            low = w;
        } else {
            high = w;
        }
    }
    curve(f, v, k, low, 40_000)
}

/// #38792: a curvature round and a chord round at the foot of a low step, past the flat part of its
/// wall, roll on over the top round as the constant round does, and so do they, that round and a chamfer
/// on a step that is longer than the plate at both ends, where nothing goes on past the plate's ends.
/// They were built only as high as the flat wall, with a ledge there, 0.1 to 94 mm³ away from the shape
/// asked for. The curvature round's sections are its curve summed up: 8.972401 mm² at 5.75 and 11.340823 at
/// 6.75 (`curvature_added_area` in solidcore-ops' `tests/tangent_rollover.rs` has the formula).
///
/// Test change: main puts a chamfer's feet where the ball of that radius touches. Here its distance is
/// measured along each face, on from the flat wall into the round (behaviour decision 99):
/// [`rolled_chamfer_section`] times 30 is 390.0228 mm³ at 5.1 and 631.9595 at 6.75.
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
/// round of 10 that rolls on up to 5 + 3 / 13 * 5 = 6.15. Whichever of the two bodies is made first, and mirrored
/// too, the round is built whole and leaves the hole open: its ball's centre is 9 before the wall and 10 up, 13 from
/// the top round's axis, and the hole takes what of it stands in the way. A curvature round and a chamfer that
/// large, which have no place there without the hole either, are refused, and the part stays as it was.
///
/// Test change (behaviour decision 266): main refuses the round as well. With the hole made after it, it is this body.
#[test]
fn a_foot_s_blend_a_hole_stops_is_refused_however_the_part_was_made() {
    // between the round's front, 9 before the wall and 10 up, and the wall, flat to 5 and then on the top's round
    let front = |z: f64| -9.0 + (100.0 - (z - 10.0) * (z - 10.0)).sqrt();
    let wall = |z: f64| if z < 5.0 { 0.0 } else { 3.0 - (9.0 - (z - 5.0) * (z - 5.0)).sqrt() };
    let sum = |from: f64, to: f64, f: &dyn Fn(f64) -> f64| -> f64 {
        let n = 200_000_u32;
        (0..n).map(|i| f(from + (to - from) * (f64::from(i) + 0.5) / f64::from(n))).sum::<f64>() * (to - from) / f64::from(n)
    };
    let round = 30.0 * (sum(0.0, 5.0, &|z| wall(z) - front(z)) + sum(5.0, 5.0 + 15.0 / 13.0, &|z| wall(z) - front(z)));
    // the hole through it, `y` behind the wall, from the top's round up to the new one
    let hole = sum(0.01, 0.05, &|y| {
        let across = 2.0 * (0.02_f64 * 0.02 - (y - 0.03) * (y - 0.03)).max(0.0).sqrt();
        across * ((10.0 - (100.0 - (y + 9.0) * (y + 9.0)).sqrt()) - (5.0 + (9.0 - (3.0 - y) * (3.0 - y)).sqrt()))
    });
    let expected = round - hole;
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
                ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 10, "type": "curvature"})),
                ("solid.chamfer", json!({"edges": [[5, 0, 0]], "distance": 10})),
            ] {
                let what = format!("{command} {params}, mirrored {mirrored}, the step first {step_first}");
                assert!(s.execute(command, &params).is_err(), "{what}: adds {}", volume(&mut s) - before);
                assert!((volume(&mut s) - before).abs() < 1e-9, "{what}: the part is as it was");
            }
            run(&mut s, "solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 10}));
            let added = volume(&mut s) - before;
            assert!((added - expected).abs() < 1e-5, "mirrored {mirrored}, the step first {step_first}: adds {added} against {expected}");
        }
    }
}

/// A low step, its wall flat up to 5, with a hole of radius 0.4 through it 3 up. A round of the foot rolls
/// on over the top round as it does without the hole, and the hole goes on through what it adds
/// (#39498): it adds its own section times the 30 along the foot, less the hole's column, which is as long at
/// each height as the round's section curve stands out from the wall there. For the plain round and the
/// chord round that curve is the ball's arc, `c - sqrt(r^2 - (r - z)^2)` out at the height z, and for the
/// curvature round [`rolled_curvature_curve`].
///
/// Test change: main refuses the curvature round and the chord round here
/// (`only_a_plain_fillet_rolls_on_over_a_hole_in_a_low_step_s_wall`), which it had built as the plain one cut
/// off at the end of the flat wall. They are built whole, with the hole open (behaviour decision 222).
#[test]
fn every_fillet_rolls_on_over_a_hole_in_a_low_step_s_wall_and_leaves_it_open() {
    // how wide the hole is at the height `z`
    let wide = |z: f64| 2.0 * (0.16 - (z - 3.0) * (z - 3.0)).max(0.0).sqrt();
    let n = 200_000;
    let ball = |r: f64| {
        let (c, _) = rolled_ball(r);
        let column: f64 = (0..n)
            .map(|i| {
                let z = 2.6 + 0.8 * (f64::from(i) + 0.5) / f64::from(n);
                (c - (r * r - (r - z) * (r - z)).sqrt()) * wide(z) * 0.8 / f64::from(n)
            })
            .sum();
        30.0 * rolled_round_section(r) - column
    };
    let curvature = |r: f64| {
        // the wall stands back from its foot by this at the height `z`, on the top round
        let back = |z: f64| if z < 5.0 { 0.0 } else { 3.0 - (9.0 - (z - 5.0) * (z - 5.0)).sqrt() };
        rolled_curvature_curve(r)
            .windows(2)
            .map(|p| {
                let (out, z, rise) = ((p[0][0] + p[1][0]) / 2.0, (p[0][1] + p[1][1]) / 2.0, p[1][1] - p[0][1]);
                (30.0 * (out + back(z)) - out * wide(z)) * rise
            })
            .sum::<f64>()
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -14, -10], "length": 30, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 16, "height": 8, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[15, 0, 8]], "radius": 3}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.4, "height": 30, "base": [17, -2, 3], "axis": [0, 1, 0], "operation": "cut", "targets": ["A"]}));
    let before = volume(&mut s);
    for past in [5.0015, 5.025, 5.1, 6.75] {
        let chord = past * 2.0_f64.sqrt();
        for (params, by_hand) in [
            (json!({"radius": past}), ball(past)),
            (json!({"radius": chord, "type": "chord"}), ball(rolled_chord_radius(chord))),
            (json!({"radius": past, "type": "curvature"}), curvature(past)),
        ] {
            let what = params.to_string();
            let mut params = params;
            params["edges"] = json!([[5, 0, 0]]);
            run(&mut s, "solid.fillet", params);
            let added = volume(&mut s) - before;
            assert!((added - by_hand).abs() < 1e-3, "{what}: adds {added} against {by_hand}");
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

/// The same step longer than the plate, and a pin or a block 20 high on the floor beside it. A chamfer
/// that rolls on over the top round takes away what stands out of it: the pin was gone from the part,
/// with no message, where the chamfer cut off at the end of the flat wall had kept it. It is refused, as
/// the rounds beside such a pin are, and the part stays as it was, 20 high.
#[test]
fn a_chamfer_at_the_foot_of_a_low_step_takes_no_pin_away() {
    for stands in [json!({"radius": 1}), json!({"radius": 0.3}), json!({"length": 4, "width": 2})] {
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
                let chamfer = json!({"edges": [[5, 14, 0]], "distance": distance});
                assert!(s.execute("solid.chamfer", &chamfer).is_err(), "{what}: adds {}", volume(&mut s) - before);
                assert!((volume(&mut s) - before).abs() < 1e-9, "{what}: the part is as it was");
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
/// came out differently and keeps the saved one. Undo shows the rebuild.
///
/// Test change (PF11545): main's rebuild refuses the fillet. scx's has the hole open.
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
    assert!(errors.is_empty(), "{errors:?}");
    let right = rolled_low_step([20.0, 8.114, 7.728], [17.0, 8.728, 0.17], 7.307);
    assert!((volume(&mut s) - right).abs() < 1e-4, "{} against {right}", volume(&mut s));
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

/// A fillet or chamfer at the foot of a low step that runs past the end of the flat wall rolls on over
/// a hole in the wall and leaves it open: the hole first or the blend first is the same part (#42428).
///
/// Test change (decision 222): main refuses the blend where the hole is there first, and says to make the
/// hole after it. Here both build. The fillet's volume is [`blended_step_by_hand`]'s. The chamfer of 5.5
/// has its size along both faces (decision 99): [`rolled_chamfer_section`] times 30, less the hole's
/// column out to the straight line from 5.5 out on the plate to the top round.
#[test]
fn a_blend_a_hole_in_a_low_wall_stops_says_to_make_the_hole_after_it() {
    let chamfer = |distance2: f64| ("solid.chamfer", json!({"edges": [[5, 0, 0]], "distance": 5.5, "distance2": distance2}));
    let fillet = |kind: &str, size: f64| ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": size, "type": kind}));
    let (ball, chord) = blended_step_by_hand(0.0, 5.5, false);
    // the line ends 0.5 along the round of 3 above the wall's flat 5; the hole's column to it is the hole's
    // area times how far out the line is at the hole's middle, for it is straight
    let (back, high) = (3.0 - 3.0 * (0.5_f64 / 3.0).det_cos(), 5.0 + 3.0 * (0.5_f64 / 3.0).det_sin());
    let out = 5.5 - 3.0 / high * (5.5 + back);
    let bare = 9000.0 + 30.0 * (128.0 - 9.0 * (1.0 - PI / 4.0)) - PI * 0.16 * 16.0;
    let straight = bare + 30.0 * rolled_chamfer_section(5.5) - PI * 0.16 * out;
    let second =
        ("solid.cylinder", json!({"radius": 0.4, "height": 40, "base": [9, -13, 3], "axis": [0, 1, 0], "operation": "cut", "targets": ["B"]}));
    for (blend, right) in [
        (chamfer(5.5), Some(straight)),
        (chamfer(5.4), None),
        (fillet("constant", 5.5), Some(ball)),
        (fillet("curvature", 5.5), None),
        (fillet("chord", chord), Some(ball)),
    ] {
        let made = |steps: &[(&'static str, serde_json::Value)]| {
            built(&[step_with_a_flat_wall(0.0, false), steps.to_vec()].concat()).unwrap_or_else(|e| panic!("{blend:?}: {e}"))
        };
        let (before, after) = (made(&[through_the_wall(), blend.clone()]), made(&[blend.clone(), through_the_wall()]));
        assert!((before - after).abs() < 1e-6, "{blend:?}: the hole first {before}, after {after}");
        if let Some(right) = right {
            assert!((before - right).abs() < 1e-3, "{blend:?}: {before} against {right}");
        }
        let (before, after) =
            (made(&[through_the_wall(), second.clone(), blend.clone()]), made(&[blend.clone(), through_the_wall(), second.clone()]));
        assert!((before - after).abs() < 1e-6, "{blend:?}: two holes first {before}, after {after}");
    }
}

/// The same on a step that runs past its plate at both ends: refused, and told to make the hole after it,
/// which builds (#42428).
#[test]
fn a_blend_a_hole_stops_on_a_step_past_its_plate_says_to_make_the_hole_after_it() {
    let (_, chord) = blended_step_by_hand(0.0, 5.5, false);
    for (what, blend, straight) in [
        ("chamfer", ("solid.chamfer", json!({"edges": [[5, 0, 0]], "distance": 5.5})), true),
        ("fillet", ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": 5.5, "type": "constant"})), false),
        ("fillet", ("solid.fillet", json!({"edges": [[5, 0, 0]], "radius": chord, "type": "chord"})), false),
    ] {
        let refused = built(&[step_with_a_flat_wall(3.0, true), vec![blend.clone()]].concat()).unwrap_err().to_string();
        assert!(refused.contains("the hole at (17.000, 0.000, 3.000) is in the way"), "{blend:?}: {refused}");
        assert!(refused.contains(&format!("make the hole after the {what}")), "{blend:?}: {refused}");
        let after = built(&[step_with_a_flat_wall(3.0, false), vec![blend.clone(), through_the_wall()]].concat())
            .unwrap_or_else(|e| panic!("{blend:?}: {e}"));
        let (right, _) = blended_step_by_hand(3.0, 5.5, straight);
        assert!((after - right).abs() < 1e-3, "{blend:?}: {after} against {right}");
    }
}

/// Where no hole is in the way of such a blend, its refusal is the one it was: a pin on the plate is no
/// hole, nor is the gap under a step that runs past its plate. Such a step has no chamfer of 5.001 mm with
/// or without a hole: nobody is told to make the hole after it, and no size is named, for the 3.399 mm under it is not the largest.
#[test]
fn a_blend_past_a_low_wall_names_no_hole_that_is_not_in_its_way() {
    let pin = ("solid.cylinder", json!({"radius": 0.5, "height": 20, "base": [17, -3, 0], "axis": [0, 0, 1], "operation": "join", "targets": ["B"]}));
    let chamfer = |d: f64| ("solid.chamfer", json!({"edges": [[5, 0, 0]], "distance": d}));
    let refusal = |steps: &[(&str, serde_json::Value)]| built(steps).unwrap_err().to_string();
    for steps in [vec![pin, chamfer(5.5)], vec![chamfer(5.001)]] {
        let refused = refusal(&[step_with_a_flat_wall(3.0, false), steps].concat());
        assert!(!refused.contains("hole") && refused.contains("the largest distance that fits is 5 mm"), "{refused}");
    }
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
