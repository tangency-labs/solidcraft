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

/// A block 30 long and 12 deep under a wall 10 long, `wall` degrees from the floor, over it.
fn leaning(s: &mut Session, wall: f64) {
    let lean = wall.to_radians();
    let top = [-10.0 * lean.det_cos(), 10.0 * lean.det_sin()];
    run(s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
    run(s, "sketch.line", json!({"points": [[-25, -12], [25, -12], [25, top[1]], top, [0, 0], [-25, 0]], "closed": true}));
    run(s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "B"}));
}

/// Walls leaning over a floor, and a hole right through the floor whose cut ends above it, so it
/// nicks the wall too: a chamfer along the wall's foot runs over the hole and keeps it open. The
/// chamfer adds its own triangle less the hole's column through it. While the first is built,
/// material reaches below the floor and is trimmed off again, which is no reason to refuse it.
#[test]
fn a_chamfer_over_a_hole_that_nicks_the_wall_is_built() {
    // the wall's angle, the chamfer, the hole's radius and how far its middle is from the foot,
    // and how high its cut ends
    for (wall, d, r, off, end) in [(50.0, 2.0, 0.5, 1.25, 1.0), (50.0, 2.5, 0.5, 1.25, 1.0), (70.0, 2.5, 0.8, 1.1, 1.0), (70.0, 2.5, 0.5, 0.98, 2.0)]
    {
        let mut s = Session::default();
        leaning(&mut s, wall);
        run(&mut s, "solid.cylinder", json!({"radius": r, "height": 14.0 + end, "base": [12, -off, -14], "axis": [0, 0, 1], "operation": "cut"}));
        let before = volume(&mut s);
        run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": d}));
        let lean = f64::to_radians(wall);
        // the hole's column in strips across it, each `y` from the foot: up to the wall, or to the
        // chamfer, whichever is lower
        let strips = 20_000_u32;
        let column: f64 = (0..strips)
            .map(|i| {
                let across = r * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
                let y = off - across;
                let height = (y * lean.det_tan()).min((d - y) * lean.det_sin() / (1.0 - lean.det_cos())).max(0.0);
                2.0 * (r * r - across * across).sqrt() * height * 2.0 * r / f64::from(strips)
            })
            .sum();
        let added = volume(&mut s) - before;
        let expected = 0.5 * d * d * lean.det_sin() * 30.0 - column;
        assert!((added - expected).abs() < 1e-4, "{wall}, {d}, {off}: {added} against {expected}");
    }
}

/// Low tubes under a wall leaning 50° over them, their bores closed 0.5 below the floor. The bore's
/// cut ends 1 above the tube, so it nicks the wall, in the second by a sliver. The chamfer covers
/// the tube, its bore and the nick: the part is the chamfered one with no tube. Taken for a hole to
/// keep, the nick left an empty space as wide as the tube inside the part (3.12 and 3.11 mm³).
#[test]
fn a_chamfer_over_a_tube_whose_bore_nicks_the_wall_leaves_no_space() {
    for (d, r, bore, h, off) in [(3.0, 0.9, 0.4, 0.5, 1.3), (3.54, 0.87, 0.38, 0.23, 1.17)] {
        let chamfered = |tube: bool| {
            let mut s = Session::default();
            leaning(&mut s, 50.0);
            if tube {
                run(
                    &mut s,
                    "solid.cylinder",
                    json!({"radius": r, "height": 1.0 + h, "base": [12, -off, -1], "axis": [0, 0, 1], "operation": "join"}),
                );
                run(
                    &mut s,
                    "solid.cylinder",
                    json!({"radius": bore, "height": 1.5 + h, "base": [12, -off, -0.5], "axis": [0, 0, 1], "operation": "cut"}),
                );
            }
            run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": d}));
            volume(&mut s)
        };
        let (built, plain) = (chamfered(true), chamfered(false));
        assert!((built - plain).abs() < 1e-6, "{d}: {built} against {plain}");
    }
}

/// A tube 0.5 high at a square wall's foot, under a chamfer of 3 that covers its bore's mouth and
/// all of its top but the far side. It is never left with an empty space over it: the part has the
/// chamfer, the sliver of the tube that stands out of it, and the bore, closed under the chamfer or
/// run on up through it.
#[test]
fn a_chamfer_over_part_of_a_low_tube_leaves_no_space_over_it() {
    let mut s = Session::default();
    leaning(&mut s, 90.0);
    let block = volume(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 0.9, "height": 1.5, "base": [12, -1.8, -1], "axis": [0, 0, 1], "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.4, "height": 3.5, "base": [12, -1.8, -3], "axis": [0, 0, 1], "operation": "cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": 3}));
    // the sliver: what of the tube's top lies past the chamfer's slope, `t` past its height there
    let strips = 20_000_u32;
    let wide = 0.4 / f64::from(strips);
    let sliver: f64 = (0..strips)
        .map(|i| {
            let t = (f64::from(i) + 0.5) * wide;
            // (past the chamfer's own foot at 3 the tube does not reach: 1.8 + 0.9 = 2.7)
            let y = 2.5 + t;
            if y >= 2.7 { 0.0 } else { 2.0 * (0.81 - (y - 1.8) * (y - 1.8)).max(0.0).sqrt() * t * wide }
        })
        .sum();
    let bore = PI * 0.16;
    let chamfered = block + 0.5 * 9.0 * 30.0 + sliver;
    let built = volume(&mut s);
    // below the floor and in the tube 3.5, and on through the chamfer to its slope, 1.2 high there
    let (closed, open) = (chamfered - bore * 3.5, chamfered - bore * 4.2);
    assert!((built - closed).abs() < 1e-4 || (built - open).abs() < 1e-4, "{built}: closed {closed}, open {open}");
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

/// `chamfer-over-hole-nicking-wall-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the block under a wall leaning 50° over its floor, a hole of radius 0.5 right through
/// the floor 1.25 from the wall's foot, whose cut ends 1 above the floor and nicks the wall, and a
/// chamfer of 2.5, with the hole open through it. Opened and rebuilt, it stays the part that was
/// saved: 24545.17288, as `a_chamfer_over_a_hole_that_nicks_the_wall_is_built` works it out.
#[test]
fn a_chamfer_0_69_0_built_over_a_hole_that_nicks_the_wall_rebuilds_unchanged() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-over-hole-nicking-wall-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 24545.17288).abs() < 1e-4, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!((volume(&mut s) - 24545.17288).abs() < 1e-4, "rebuilt: {}", volume(&mut s));
}

/// A bored boss half sunk in a wall that leans away: the slanted side of the bore that comes out of
/// the wall looks up like a pocket's floor, and is not one. The chamfer is as on the part without
/// the boss, and the boss with its open bore stands in it.
#[test]
fn a_chamfer_beside_a_bored_boss_sunk_in_a_leaning_wall_is_built() {
    let boss = |s: &mut Session| {
        run(s, "solid.cylinder", json!({"radius": 0.64, "height": 5.6, "base": [12, 1.286, -1], "axis": [0, 0, 1], "operation": "join"}));
        run(s, "solid.cylinder", json!({"radius": 0.41, "height": 34.3, "base": [12, 1.286, -2.3], "axis": [0, 0, 1], "operation": "cut"}));
    };
    let chamfer = |s: &mut Session| {
        run(s, "solid.chamfer", json!({"edges": [[3, 0, 0], [27, 0, 0]], "distance": 2.3}));
    };
    let (mut s, mut after) = (Session::default(), Session::default());
    leaning(&mut s, 112.0);
    leaning(&mut after, 112.0);
    boss(&mut s);
    chamfer(&mut s);
    chamfer(&mut after);
    boss(&mut after);
    let (built, expected) = (volume(&mut s), volume(&mut after));
    assert!((built - expected).abs() < 1e-4, "{built} against {expected}");
}

/// A blind hole drilled straight up into a wall that leans over the floor at 45 degrees, 1 from the
/// foot, wholly under a chamfer of 3: straight down its axis it meets the floor, so it cannot come
/// out of the chamfer. It is covered, and the part is the chamfered one without the hole. It once
/// was left as a closed space inside.
#[test]
fn a_chamfer_over_a_blind_hole_up_into_the_wall_leaves_no_space() {
    let part = |hole: bool| {
        let mut s = Session::default();
        leaning(&mut s, 45.0);
        if hole {
            run(&mut s, "solid.cylinder", json!({"radius": 0.25, "height": 2.9, "base": [12, -1, 0.1], "axis": [0, 0, 1], "operation": "cut"}));
        }
        run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": 3}));
        volume(&mut s)
    };
    let (built, expected) = (part(true), part(false));
    assert!((built - expected).abs() < 1e-6, "{built} against {expected}");
}

/// A blind hole of radius 0.5 up into a wall leaning 30° over the floor, from 0.45 above the floor to
/// 1.866, over a rib 0.4 high or the bare floor, under a chamfer of 3 or 2 that covers its mouth: the
/// part is the chamfer alone, as before #36808. The hole starts higher than the lower side of its
/// mouth, so it has a ledge there that faces up. Taken for the hole's end, the ledge had an empty
/// space left in the part, in a second shell under the chamfer of 3.
#[test]
fn a_chamfer_over_a_blind_hole_with_a_ledge_at_its_mouth_leaves_no_space() {
    for (distance, alone) in [(3, 22467.01905), (2, 22429.51905)] {
        for rib in [true, false] {
            let mut s = Session::default();
            leaning(&mut s, 30.0);
            if rib {
                run(&mut s, "solid.box", json!({"corner": [8, -1.5, -1], "length": 8, "width": 1, "height": 1.4, "operation": "join"}));
            }
            run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 1.416, "base": [12, -1, 0.45], "axis": [0, 0, 1], "operation": "cut"}));
            run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": distance}));
            let m = s.execute("inspect.measure", &json!({})).unwrap();
            let body = &m["bodies"][0];
            assert_eq!(body["kernel"]["shells"].as_u64(), Some(1), "{distance}, rib {rib}");
            let built = volume(&mut s);
            assert!((built - alone).abs() < 1e-4, "{distance}, rib {rib}: {built} against {alone}");
        }
    }
}

/// A blind hole 3 deep in the floor under a wall that leans over it, wholly under the chamfer. Straight
/// up from its mouth it meets the wall inside the chamfer, so it has no way out: the part is the
/// chamfered one without the hole, in one shell, as before #36808. Kept, it was left as a closed space.
/// So is a hole whose cut goes on `over` the floor and nicks the wall: the nick has no way out either.
/// A hole through the floor in the same place stays open below, and is kept.
#[test]
fn a_chamfer_over_a_blind_hole_in_the_floor_under_a_leaning_wall_leaves_no_space() {
    for (angle, off, radius, distance) in [(30.0, 0.54, 0.4, 2.5), (45.0, 0.9, 0.4, 3.0), (86.0, 0.15, 0.1, 4.0)] {
        for square in [false, true] {
            let part = |deep: Option<f64>, over: f64| {
                let mut s = Session::default();
                leaning(&mut s, angle);
                if let Some(deep) = deep {
                    if square {
                        let hole = json!({"corner": [12.0 - radius, -off - radius, -deep], "length": 2.0 * radius, "width": 2.0 * radius, "height": deep + over, "operation": "cut"});
                        run(&mut s, "solid.box", hole);
                    } else {
                        run(
                            &mut s,
                            "solid.cylinder",
                            json!({"radius": radius, "height": deep + over, "base": [12, -off, -deep], "axis": [0, 0, 1], "operation": "cut"}),
                        );
                    }
                }
                run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": distance}));
                let m = s.execute("inspect.measure", &json!({})).unwrap();
                assert_eq!(m["bodies"][0]["kernel"]["shells"].as_u64(), Some(1), "{angle}, {deep:?}, square {square}");
                volume(&mut s)
            };
            let (alone, blind, through) = (part(None, 0.0), part(Some(3.0), 0.0), part(Some(14.0), 0.0));
            assert!((blind - alone).abs() < 1e-6, "{angle}, square {square}: {blind} against {alone}");
            for over in [0.5, 1.0] {
                let nicked = part(Some(3.0), over);
                assert!((nicked - alone).abs() < 1e-6, "{angle}, square {square}, over by {over}: {nicked} against {alone}");
            }
            let across = radius * radius * if square { 4.0 } else { PI };
            let kept = across * (12.0 + off * f64::to_radians(angle).det_tan());
            assert!((alone - through - kept).abs() < 1e-6, "{angle}, square {square}: {through}, less {kept}");
        }
    }
}

/// A blind hole of radius 0.25 straight up into a wall that leans over the floor at 45 degrees, 1.75
/// from the foot and closed at height 3, beside a chamfer of 2. The chamfer ends 2 up the wall and the
/// hole's mouth starts at 2.12, so it stays clear, though straight down from it the chamfer is in the
/// way. The part is the chamfered one less the hole, 1.25 long on its axis: 24095.4818, as 0.69.0,
/// 0.70.0 and main built it. It was once refused, for losing the hole.
#[test]
fn a_chamfer_that_ends_short_of_a_blind_hole_up_into_the_wall_is_built() {
    let part = |hole: bool| {
        let mut s = Session::default();
        leaning(&mut s, 45.0);
        if hole {
            run(&mut s, "solid.cylinder", json!({"radius": 0.25, "height": 2.9, "base": [12, -1.75, 0.1], "axis": [0, 0, 1], "operation": "cut"}));
        }
        run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": 2}));
        volume(&mut s)
    };
    let (built, expected) = (part(true), part(false) - PI * 0.0625 * 1.25);
    assert!((built - expected).abs() < 1e-6, "{built} against {expected}");
    assert!((built - 24095.4818).abs() < 1e-4, "{built}");
}

/// A hole 4 deep in the floor, 0.4 from the foot of a wall that leans over it at 70 degrees, whose cut
/// goes on 1 above the floor and nicks the wall. It lies wholly under a chamfer of 2 and runs on up
/// through it: the chamfer adds its triangle less what of that lies over the hole, below the wall and
/// below the chamfer. Covering the hole, as one that ends at the floor is, would fill it.
#[test]
fn a_chamfer_over_a_hole_down_from_a_leaning_wall_keeps_it() {
    let mut s = Session::default();
    leaning(&mut s, 70.0);
    run(&mut s, "solid.cylinder", json!({"radius": 0.3, "height": 5, "base": [12, -0.4, -4], "axis": [0, 0, 1], "operation": "cut"}));
    let before = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[3, 0, 0]], "distance": 2}));
    let (sin, cos) = (70_f64.to_radians().det_sin(), 70_f64.to_radians().det_cos());
    let strips = 20_000_u32;
    let over_hole: f64 = (0..strips)
        .map(|i| {
            let across = 0.3 * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
            let y = 0.4 + across;
            let height = (y * sin / cos).min((2.0 - y) * sin / (1.0 - cos));
            height * 2.0 * (0.09 - across * across).sqrt() * 0.6 / f64::from(strips)
        })
        .sum();
    let (built, expected) = (volume(&mut s), before + 30.0 * 2.0 * sin - over_hole);
    assert!((built - expected).abs() < 1e-5, "{built} against {expected}");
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
