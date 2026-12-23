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
